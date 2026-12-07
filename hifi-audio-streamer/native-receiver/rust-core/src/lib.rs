#![cfg(target_os = "android")]
#![allow(non_snake_case)]
// A panic here is worse than a crash: most of this crate runs either on the Oboe
// callback thread — where there is no unwinding and the host app dies from inside an
// audio callback with no log — or across the JNI boundary, where unwinding past
// `extern "C"` is undefined behaviour rather than a Rust abort. Every removed
// `.unwrap()` in here degrades instead: a poisoned cipher lock drops the packet, a
// failed socket clone fails session start, and a JNI string failure returns null.
#![deny(clippy::unwrap_used)]

use hifi_core::codec::{FlacDecoderWrapper, OpusDecoderWrapper};
use hifi_core::dsp::{AudioRingBuffer, DspEngine, PendingDspParams};
use hifi_core::net::{host_of, join_host_port};
use hifi_core::packet::DuplicateFilter;
use jni::JNIEnv;
use jni::objects::{JClass, JFloatArray, JString};
use jni::sys::{jboolean, jfloat, jint, jlong};
use oboe::{
    AudioOutputCallback, AudioStream, AudioStreamBase, AudioStreamBuilder, AudioStreamSafe,
    DataCallbackResult, PerformanceMode, SharingMode, Stereo,
};

use std::io::Read;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;

// C1 FIX: Import JoinHandle so the UDP thread can be joined before dropping EngineContext.
use std::thread::JoinHandle;

/// The receiver's E2EE state: the room key, plus the per-session cipher last
/// derived from it (CRYPTO-02 — the AEAD key depends on the sender's SSRC, so the
/// receive side cannot build one until a packet arrives). `None` means the stream
/// is unencrypted. Shared behind an `RwLock` because the JNI setter replaces it
/// while the UDP and TCP receive threads use it per packet.
///
/// The receive threads take the *write* lock, since deriving updates the cache.
/// That is a single uncontended atomic at ~840 packets a second, against an AEAD
/// call three orders of magnitude more expensive; the alternative — a per-thread
/// cache keyed on `key_epoch` — buys nothing measurable and duplicates state that
/// must not drift.
type E2eeCipher = Option<hifi_core::packet::RoomCipher>;

struct EngineContext {
    stream: Option<oboe::AudioStreamAsync<oboe::Output, MyAudioCallback>>,
    is_running: Arc<AtomicBool>,
    conn_state: Arc<AtomicUsize>,
    ring: Arc<AudioRingBuffer>,
    // C6 FIX: Lock-free DSP parameter channel shared with JNI setters
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    /// Latest 32-band spectrum, written by the audio callback and read by
    /// `getFftSpectrumDataNative`.
    spectrum_bands: Arc<SpectrumBands>,
    // C1 FIX: Store the UDP thread handle so stopEngine can join it before freeing memory
    udp_thread: Option<JoinHandle<()>>,
    e2ee_cipher: Arc<RwLock<E2eeCipher>>,
    /// Bumped every time the key changes. The receive threads own their own
    /// anti-replay windows and cannot be reached from the JNI setter, so they
    /// compare this against a cached copy and forget the stream when it moves —
    /// a new key means a new sender, whose sequence counter starts at zero
    /// again, and the old high-water mark would reject its every packet.
    key_epoch: Arc<AtomicU32>,
    /// Packets dropped because they were sealed and this receiver holds no key.
    ///
    /// Since `FORMAT_FLAG_ENCRYPTED` the alternative to dropping is decoding
    /// ciphertext as samples, which is full-scale noise, so dropping is correct —
    /// but it turns "you forgot the room key" into silence, indistinguishable from
    /// a stream that never arrived. This counter is what lets the UI tell the
    /// difference and ask for the key instead of showing a working connection with
    /// no sound.
    sealed_without_key: Arc<AtomicU32>,
    /// TID of the Oboe callback thread, published by the first `on_audio_ready`
    /// call. Read back on shutdown so a logcat trace can tie audio-thread
    /// scheduling behaviour to a specific kernel task.
    audio_thread_id: Arc<AtomicI32>,
    /// A3/M5: kept here so `rebuildAudioStreamNative` hands the new callback the same
    /// pair the decoder thread is already serving. A fresh handoff would leave the
    /// builder serving a channel nobody reads, and the new callback's first EQ change
    /// would never be designed.
    asrc_handoff: Arc<hifi_core::asrc::AsrcHandoff>,
    eq_handoff: Arc<hifi_core::dsp::EqFirHandoff>,
    /// C3/U2: the reorder buffer's counters, republished as atomics so the status
    /// reader never takes the decoder's lock. See [`hifi_core::health::LinkStats`].
    link_stats: Arc<hifi_core::health::LinkStats>,
}

struct MyAudioCallback {
    ring: Arc<AudioRingBuffer>,
    dsp: DspEngine,
    asrc: hifi_core::asrc::AsrcPllEngine,
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    /// 32 log-spaced band energies, `f32` bit patterns, published from the audio
    /// callback and read by the UI poll at 30 Hz.
    ///
    /// One atomic per band rather than a lock: the reader can tear across bands
    /// (band 7 from this block, band 8 from the next), which is invisible in a bar
    /// display and costs the audio thread nothing but 32 relaxed stores per
    /// transformed block — roughly 47 times a second, not per frame.
    spectrum_bands: Arc<SpectrumBands>,
    audio_thread_id: Arc<AtomicI32>,
    /// A3/M5: filter tables are built on the decoder thread and installed here by
    /// pointer swap. The callback never allocates one and never frees one.
    asrc_handoff: Arc<hifi_core::asrc::AsrcHandoff>,
    eq_handoff: Arc<hifi_core::dsp::EqFirHandoff>,
    current_chunk: Option<(Vec<f64>, usize)>,
    /// C6/M7: this used to be `last_sample: (f64, f64)` — the whole of the receiver's
    /// loss concealment. It is now the AR model's per-consumer state, owned here for the
    /// same reason: concealment belongs to whoever is playing out, not to the shared ring.
    plc: hifi_core::plc::BurgConcealer,
    /// Keeps ASRC active once drift/sync engages so `ppm` crossing 0 <-> ±1 never
    /// clicks by jumping in/out of the resampler filter buffer.
    asrc_engaged: bool,
    was_bitperfect: bool,
    crossfade_rem: usize,
    fade_tail: (f32, f32),
    latency_sample_div: u16,
    latency_ema_us: i64,
}

/// Shared publication slot for [`MyAudioCallback::spectrum_bands`].
type SpectrumBands = [AtomicU32; 32];

impl AudioOutputCallback for MyAudioCallback {
    type FrameType = (f32, Stereo);

    fn on_audio_ready(
        &mut self,
        stream: &mut dyn oboe::AudioOutputStreamSafe,
        audio_data: &mut [(f32, f32)],
    ) -> DataCallbackResult {
        if self.audio_thread_id.load(Ordering::Relaxed) == 0 {
            self.audio_thread_id
                .store(unsafe { libc::gettid() } as i32, Ordering::Relaxed);
        }

        self.latency_sample_div = self.latency_sample_div.wrapping_add(1);
        if self.latency_sample_div == 3 || self.latency_sample_div % 250 == 1 {
            if let Ok(lat_ms) = stream.calculate_latency_millis() {
                if lat_ms.is_finite() && (0.5..=250.0).contains(&lat_ms) {
                    let raw_us = (lat_ms * 1000.0).round() as i64;
                    let smoothed_us = if self.latency_ema_us <= 0
                        || (raw_us - self.latency_ema_us).abs() > 15_000
                    {
                        raw_us
                    } else {
                        (self.latency_ema_us * 4 + raw_us) / 5
                    };
                    self.latency_ema_us = smoothed_us;
                    self.ring.set_output_latency_us(smoothed_us);
                    if self.latency_sample_div >= 3 {
                        self.ring.mark_latency_settled();
                    }
                }
            }
        } else if self.latency_sample_div == 50 && self.latency_ema_us <= 0 {
            self.ring.mark_latency_settled();
        }

        let hw_rate = stream.get_sample_rate() as f32;

        // A3/M5: open the span. `dequeue → render` measured a 412 ms maximum against a
        // 119 µs `bench` worst case, and a stamp of when the stage happened cannot say
        // whether the callback ran slowly or did not run at all. `enter` records the gap
        // since the previous exit; `exit` below records this callback's span and whether
        // a filter rebuild happened inside it. Disarmed this is one relaxed load.
        let diag = hifi_core::render_diag::global();
        let period_us = if hw_rate > 0.0 {
            (audio_data.len() as f32 * 1_000_000.0 / hw_rate) as u64
        } else {
            0
        };
        let diag_entry = diag.enter(hifi_core::dsp::get_time_us(), period_us);
        // Set by every branch below that can rebuild a filter table, so `exit` can say
        // whether the worst callback of a run was one of them. This is the flag that
        // convicts or clears the three setters.
        let mut rebuilt = false;

        let stream_rate = self.ring.stream_sample_rate.load(Ordering::Relaxed) as f32;

        // ASRC mode: FIR/PolyphaseSinc → HighQuality, IIR → FastLinear for low-latency
        // ASRC mode: HighResolution (1024-tap sinc, >140dB SNR) for Music, FastLinear for Movie/gaming, PolyphaseSinc (256-tap) for Flat
        let update = self.pending_params.take_pending_update();
        let asrc_mode = match update.audio_profile {
            hifi_core::dsp::AudioProfile::Movie => hifi_core::asrc::AsrcMode::FastLinear,
            _ => hifi_core::asrc::AsrcMode::PolyphaseSinc,
        };

        // A3/M5: this used to be `set_ratio` / `set_mode`, which allocate and build a
        // 64–1024-tap sinc table (256 KB for `PolyphaseSinc`) inside the callback. Now
        // the callback states the geometry it wants — three float comparisons and, only
        // on an actual change, a 16-byte push — and installs the finished table on a
        // later callback by swapping a pointer. The table it displaces is freed by the
        // decoder thread, because `free` takes the allocator's lock and this is the
        // audio thread.
        self.asrc.request_geometry(
            &self.asrc_handoff,
            hifi_core::asrc::TableGeometry {
                in_rate: stream_rate,
                out_rate: hw_rate,
                mode: asrc_mode,
            },
        );
        if self.asrc.adopt_prepared(&self.asrc_handoff) {
            rebuilt = true;
        }

        let ppm = self.ring.drift_correction.load(Ordering::Relaxed) as f32;
        self.asrc.set_ppm_offset(ppm);

        let new_vol = self.pending_params.get_volume();
        self.dsp.set_target_volume(new_vol);

        self.dsp.set_eq_enabled(update.eq_enabled);

        let new_eq_mode = if update.eq_mode == 1 {
            hifi_core::dsp::EqMode::FirPhaseLinear
        } else {
            hifi_core::dsp::EqMode::IirMinimumPhase
        };
        if self.dsp.eq_mode != new_eq_mode {
            self.dsp.eq_mode = new_eq_mode;
            // The taps in the engine still describe a valid filter, so the callback
            // that switches modes produces valid output; the curve for the new mode
            // arrives with the next gains update, now designed off-thread.
        }

        if let Some(gains) = update.gains {
            // A3/M5: `set_eq_gains` ran a 4096-point IFFT, a windowing pass and a
            // forward FFT — 500 µs to 2 ms on an A55 — right here. `request_eq_gains`
            // keeps the ten closed-form biquad designs (which are arithmetic, not
            // allocation) and posts the FIR design to the decoder thread.
            self.dsp.request_eq_gains(&self.eq_handoff, &gains);
        }
        if self.dsp.adopt_eq_design(&self.eq_handoff) {
            rebuilt = true;
        }

        self.dsp.set_spatializer_enabled(update.spatializer_enabled);
        self.dsp.set_normalizer_enabled(update.normalizer_enabled);
        self.dsp.set_audio_profile(update.audio_profile);

        let mut max_amp: f32 = 0.0;

        let dsp_neutral = !update.eq_enabled
            && !update.spatializer_enabled
            && !update.normalizer_enabled
            && (new_vol - 1.0).abs() < 0.001;
        let rate_match = (stream_rate - hw_rate).abs() < 1.0;
        let sync_idle = self.ring.group_playout_delay_us.load(Ordering::Relaxed) == 0;
        if !dsp_neutral || !rate_match || !sync_idle || ppm.abs() >= 1.0 {
            if !dsp_neutral || !rate_match || !sync_idle || ppm.abs() >= 1.0 {
                self.asrc_engaged = true;
            }
        }
        let is_bitperfect = dsp_neutral && rate_match && sync_idle && !self.asrc_engaged;
        if is_bitperfect != self.was_bitperfect {
            self.was_bitperfect = is_bitperfect;
            self.crossfade_rem = 128;
        }

        if is_bitperfect {
            for frame in audio_data.iter_mut() {
                let (l, r) = self.ring.pop_stereo(&mut self.current_chunk, &mut self.plc);
                let (mut out_l, mut out_r) = (l as f32, r as f32);
                if self.crossfade_rem > 0 {
                    let alpha = (129 - self.crossfade_rem) as f32 / 128.0;
                    out_l = self.fade_tail.0 * (1.0 - alpha) + out_l * alpha;
                    out_r = self.fade_tail.1 * (1.0 - alpha) + out_r * alpha;
                    self.crossfade_rem -= 1;
                }
                self.fade_tail = (out_l, out_r);
                frame.0 = out_l;
                frame.1 = out_r;
                let amp = out_l.abs().max(out_r.abs());
                if amp > max_amp {
                    max_amp = amp;
                }
            }
        } else {
            for frame in audio_data.iter_mut() {
                let (l_f64, r_f64) = self.asrc.process_sample(|| {
                    self.ring.pop_stereo(&mut self.current_chunk, &mut self.plc)
                });
                let (mut proc_l, mut proc_r) = self.dsp.process_32bit(l_f64 as f32, r_f64 as f32);
                if self.crossfade_rem > 0 {
                    let alpha = (129 - self.crossfade_rem) as f32 / 128.0;
                    proc_l = self.fade_tail.0 * (1.0 - alpha) + proc_l * alpha;
                    proc_r = self.fade_tail.1 * (1.0 - alpha) + proc_r * alpha;
                    self.crossfade_rem -= 1;
                }
                self.fade_tail = (proc_l, proc_r);
                frame.0 = proc_l;
                frame.1 = proc_r;

                let amp = proc_l.abs().max(proc_r.abs());
                if amp > max_amp {
                    max_amp = amp;
                }
            }
        }

        let prev = f32::from_bits(self.visualizer_data.load(Ordering::Relaxed));
        let new_val = if max_amp > prev { max_amp } else { prev * 0.9 };
        self.visualizer_data
            .store(new_val.to_bits(), Ordering::Relaxed);

        // RT-07: publish the spectrum the DSP just computed. `take_fft_spectrum`
        // returns `Some` only when a new 1024-sample block has been transformed —
        // at 48 kHz that is about once every 21 ms, so most callbacks skip this
        // entirely, and the analyser does not run at all while nothing collects
        // its output.
        if let Some(bands) = self.dsp.take_fft_spectrum() {
            for (slot, band) in self.spectrum_bands.iter().zip(bands) {
                slot.store(band.to_bits(), Ordering::Relaxed);
            }
        }

        // S1-1: closes `dequeue->render` — the ASRC, the DSP and the output copy this
        // callback just did. Read after the loop, so the sequence is the last chunk
        // consumed; a callback that drained several only reports the newest, which
        // samples the distribution rather than biasing it.
        //
        // This is the Oboe audio thread, so the ordering matters: the `is_armed`
        // relaxed load gates the clock read, and `stamp` itself is two atomic loads
        // and one relaxed store with no allocation and no lock.
        {
            let seq = self.ring.current_chunk_seq();
            if seq != hifi_core::dsp::AudioRingBuffer::UNTAGGED {
                let tracer = hifi_core::trace::global();
                if tracer.is_armed() {
                    tracer.stamp(
                        seq,
                        hifi_core::trace::Stage::Render,
                        hifi_core::dsp::get_time_us(),
                    );
                }
            }
        }

        // A3/M5: close the span. Placed after the trace stamp so it covers everything
        // the callback did, including the stamp itself.
        diag.exit(diag_entry, hifi_core::dsp::get_time_us(), rebuilt);

        DataCallbackResult::Continue
    }
}

// The former `decode_and_push` wrapper lived here. Both receive paths now hand
// whole datagrams to `hifi_core::packet::parse_audio_packet`, which owns format
// detection, FEC extraction and the decoder handoff, so a local one-line
// forwarder to `hifi_core::dsp::decode_and_push` had no callers left.

fn read_full(
    stream: &mut TcpStream,
    buf: &mut [u8],
    is_running: &AtomicBool,
) -> std::io::Result<()> {
    let mut total = 0;
    while total < buf.len() && is_running.load(Ordering::Relaxed) {
        match stream.read(&mut buf[total..]) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "EOF",
                ));
            }
            Ok(n) => total += n,
            // A read timeout is the normal way this loop notices `is_running`
            // went false: fall through to the `while` condition and re-check.
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => return Err(e),
        }
    }
    if !is_running.load(Ordering::Relaxed) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "Stopped",
        ));
    }
    Ok(())
}

/// Sleep for `total`, waking every 100 ms to re-check `is_running`.
///
/// A background thread whose interval is measured in tens of seconds cannot be
/// joined promptly if it sleeps that interval in one call — `stopEngine` would
/// have to wait out the remainder before the join returned. Slicing the sleep
/// bounds the wait at one slice.
fn sleep_interruptible(total: Duration, is_running: &AtomicBool) {
    const SLICE: Duration = Duration::from_millis(100);
    let mut remaining = total;
    while remaining > Duration::ZERO && is_running.load(Ordering::Relaxed) {
        let step = remaining.min(SLICE);
        thread::sleep(step);
        remaining -= step;
    }
}

/// Percent-encode everything that is not an unreserved URI character.
///
/// The PIN is interpolated into a hand-built HTTP request line, so a value
/// containing a space, `#`, or CR/LF would either corrupt the request or split
/// it into two — request smuggling from our own client. Keeping this to
/// unreserved characters is both correct and enough: real PINs are digits.
fn urlencode(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[usize::from(b >> 4)] as char);
            out.push(HEX[usize::from(b & 0x0F)] as char);
        }
    }
    out
}

/// Tune Oboe buffer size to 2× burst and seed `output_latency_us` immediately from
/// `calculate_latency_millis()` when available, falling back to buffer geometry until callback #3.
fn seed_initial_oboe_latency<S: oboe::AudioOutputStreamSafe + AudioStreamSafe>(
    stream: &mut S,
    ring: &AudioRingBuffer,
    log_tuning: bool,
) {
    let actual_rate = stream.get_sample_rate().max(8_000) as i64;
    let sharing_pad_us = if stream.get_sharing_mode() == SharingMode::Shared {
        4_000
    } else {
        0
    };
    let burst = stream.get_frames_per_burst();
    let mut fallback_us = (burst.max(1) as i64 * 2 * 1_000_000) / actual_rate + sharing_pad_us;
    if burst > 0 {
        let target = burst * 2;
        match stream.set_buffer_size_in_frames(target) {
            Ok(actual) => {
                fallback_us = (i64::from(actual) * 1_000_000) / actual_rate + sharing_pad_us;
                if log_tuning {
                    log::info!(
                        "OPT-2: Oboe buffer set to {} frames ({} burst × {}, {:?})",
                        actual,
                        actual / burst.max(1),
                        burst,
                        stream.get_sharing_mode()
                    );
                }
            }
            Err(e) => {
                fallback_us = (i64::from(target) * 1_000_000) / actual_rate + sharing_pad_us;
                if log_tuning {
                    log::warn!("OPT-2: Could not set Oboe buffer size: {:?}", e);
                }
            }
        }
    }
    if let Ok(lat_ms) = stream.calculate_latency_millis()
        && lat_ms.is_finite()
        && (0.5..=250.0).contains(&lat_ms)
    {
        ring.set_output_latency_us((lat_ms * 1000.0).round() as i64);
    } else {
        ring.set_output_latency_us(fallback_us);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_startEngineNative(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    ip: JString<'_>,
    pin: JString<'_>,
) -> jlong {
    let target_ip: String = env
        .get_string(&ip)
        .map_or_else(|_| String::new(), Into::into);
    // The session PIN. The server refuses to relay audio to a listener that did
    // not present a PIN belonging to a live room, so an empty string here means
    // this receiver will only ever hear the multicast group for its PIN.
    let session_pin: String = env
        .get_string(&pin)
        .map_or_else(|_| String::new(), String::from)
        .trim()
        .to_string();

    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("HIFI_RUST")
            .with_max_level(log::LevelFilter::Debug),
    );
    log::info!("Starting HiFi Streamer Engine for IP: {}", target_ip);

    let ring = Arc::new(AudioRingBuffer::new(16384));
    ring.arm_initial_resnap();
    let is_running = Arc::new(AtomicBool::new(true));
    let conn_state = Arc::new(AtomicUsize::new(1));
    let visualizer_data = Arc::new(AtomicU32::new(0));
    // `[AtomicU32; 32]` is not `Copy`, so it cannot be built with `[expr; 32]`;
    // `from_fn` is the array-of-atomics idiom.
    let spectrum_bands: Arc<SpectrumBands> = Arc::new(std::array::from_fn(|_| AtomicU32::new(0)));
    // C6 FIX: Create shared lock-free parameter channel
    let pending_params = Arc::new(PendingDspParams::new());
    let e2ee_cipher: Arc<RwLock<E2eeCipher>> = Arc::new(RwLock::new(None));
    let key_epoch = Arc::new(AtomicU32::new(0));
    let sealed_without_key = Arc::new(AtomicU32::new(0));
    // A3/M5: the two filter tables the audio callback used to rebuild in place. The
    // callback now names the geometry it wants and installs whatever is ready; the
    // builder thread below does the allocating, the sinc/FFT arithmetic, and the frees.
    let asrc_handoff = Arc::new(hifi_core::asrc::AsrcHandoff::new());
    let eq_handoff = Arc::new(hifi_core::dsp::EqFirHandoff::new());

    // C3/U2: the reorder buffer's loss counters, republished for the status reader.
    // Constructed here rather than inside the receive thread because the engine
    // handle has to hold the same instance the decoder writes — the reorder buffer
    // itself lives entirely inside that thread and is not reachable from the JNI
    // getters, which is why the counters are republished instead of read directly.
    let link_stats = Arc::new(hifi_core::health::LinkStats::new());
    let link_stats_clone = Arc::clone(&link_stats);

    let ring_clone = ring.clone();
    let is_running_clone = is_running.clone();
    let conn_state_clone = conn_state.clone();
    let target_ip_clone = target_ip.clone();
    let session_pin_clone = session_pin.clone();
    let e2ee_cipher_clone = e2ee_cipher.clone();
    let key_epoch_clone = key_epoch.clone();
    let sealed_without_key_clone = sealed_without_key.clone();
    let asrc_handoff_clone = asrc_handoff.clone();
    let eq_handoff_clone = eq_handoff.clone();

    // C1 FIX: Capture the JoinHandle so stopEngine can join the thread before freeing memory.
    let udp_thread = thread::spawn(move || {
        // OPT-7: Elevate UDP receive thread to SCHED_FIFO priority 1.
        // This prevents the Android OS from preempting this thread for 5-15ms
        // under load, which would cause burst packet loss. SCHED_FIFO is safe
        // inside a foreground audio service.
        #[cfg(target_os = "android")]
        unsafe {
            let param = libc::sched_param { sched_priority: 1 };
            libc::sched_setscheduler(0, libc::SCHED_FIFO, &raw const param);
            log::info!("OPT-7: UDP thread elevated to SCHED_FIFO priority 1");
        }
        let mut port = hifi_core::ports::DEFAULT_AUDIO;
        let scan_end = hifi_core::ports::AUDIO_SCAN_END;
        let (listener, udp_socket) = loop {
            match TcpListener::bind(format!("0.0.0.0:{}", port)) {
                Ok(l) => {
                    let _ = l.set_nonblocking(true); // check is_running
                    match UdpSocket::bind(format!("0.0.0.0:{}", port)) {
                        Ok(sock) => {
                            let _ = sock.set_nonblocking(true);
                            break (l, sock);
                        }
                        Err(e) => {
                            log::warn!(
                                "UDP bind failed on 0.0.0.0:{}, trying next port: {}",
                                port,
                                e
                            );
                            port += 1;
                            if port > scan_end {
                                log::error!(
                                    "Failed to bind to any TCP/UDP port in range {}-{}",
                                    hifi_core::ports::DEFAULT_AUDIO,
                                    scan_end
                                );
                                return;
                            }
                        }
                    }
                }
                Err(_) => {
                    port += 1;
                    if port > scan_end {
                        log::error!(
                            "Failed to bind to any TCP port in range {}-{}",
                            hifi_core::ports::DEFAULT_AUDIO,
                            scan_end
                        );
                        return;
                    }
                }
            }
        };

        #[cfg(target_os = "android")]
        unsafe {
            use std::os::unix::io::AsRawFd;
            let fd = udp_socket.as_raw_fd();
            let size: libc::c_int = 4 * 1024 * 1024; // 4MB UDP receive buffer to prevent packet drops during Wi-Fi bursts
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_RCVBUF,
                (&raw const size).cast::<libc::c_void>(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }

        log::info!("TCP/UDP Receiver listening on 0.0.0.0:{}", port);
        conn_state_clone.store(2, Ordering::Relaxed); // Listening

        let local_port = listener.local_addr().map_or(41234, |a| a.port());

        // Joined at the end of this closure rather than detached.
        //
        // AND-04: the handle used to be dropped on the floor, so every stop/start
        // cycle left this thread running — and because its steady-state interval is
        // 30 s, it went on POSTing `register_receiver` for a receiver whose socket
        // was already closed. The server therefore kept streaming to a dead port
        // for up to half a minute, and a reconnect raced the corpse of the previous
        // session for the same room.
        let keep_alive = if target_ip_clone.is_empty() {
            None
        } else {
            let target_ip_ka = target_ip_clone.clone();
            let is_running_ka = is_running_clone.clone();
            let pin_ka = session_pin_clone.clone();
            Some(std::thread::spawn(move || {
                // The PIN goes on the query string: `/api/register_receiver` is
                // what tells the server where to send audio, and it now refuses
                // registrations that do not carry a PIN for a live room.
                let pin_q = urlencode(&pin_ka);
                // Split once, outside the loop — this used to be recomputed for
                // each of the three ports on every pass.
                let clean_ip = host_of(&target_ip_ka);
                let mut initial_ka = 0;
                while is_running_ka.load(Ordering::Acquire) {
                    let ka_interval = if initial_ka < 3 { 300 } else { 30_000 };
                    for http_port in hifi_core::ports::CONTROL_HTTP_CANDIDATES {
                        // `join_host_port`, not `format!("{clean_ip}:{http_port}")`:
                        // an IPv6 literal has to be bracketed or the result does not
                        // parse, and the failure is silent — the receiver simply
                        // never registers.
                        let authority = join_host_port(clean_ip, http_port);
                        if let Ok(server_addr) = authority.parse::<std::net::SocketAddr>() {
                            if let Ok(mut stream) = std::net::TcpStream::connect_timeout(
                                &server_addr,
                                std::time::Duration::from_millis(300),
                            ) {
                                let req = format!(
                                    "GET /api/register_receiver?port={local_port}&pin={pin_q} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
                                );
                                let _ = std::io::Write::write_all(&mut stream, req.as_bytes());
                                break;
                            }
                        }
                    }
                    if initial_ka < 3 {
                        initial_ka += 1;
                    }
                    sleep_interruptible(Duration::from_millis(ka_interval), &is_running_ka);
                }
                log::info!("Keep-alive thread stopped cleanly.");
            }))
        };

        // B1/M1: 8 ms is a reorder window, not a playout delay — it is only ever waited
        // when a sequence number is actually missing, and it replaces the 50 ms
        // unconditional hold that used to stack on top of the audio ring's own target.
        // Three packet times at 2.67 ms: room for reordering and for one NACK
        // retransmit on a LAN. All deliberate delay now lives in the ring.
        let packet_jitter = Arc::new(std::sync::Mutex::new(
            hifi_core::jitter::PacketJitterBuffer::new(8, 1024),
        ));

        // C3/U2: the reorder buffer's loss counters, republished for the status
        // reader. Written from inside the lock the decoder already holds, so this
        // costs four relaxed stores per pop and the UI never contends with the
        // thread that has a packet deadline.
        let link_stats = link_stats_clone;

        // B4/S1-6: the decoder used to `sleep(1ms)` between polls, which is 1000 wakeups
        // a second to service ~375 packets and a mean 0.5 ms of added delay on every one
        // of them. The network thread signals here the moment a packet is inserted, so
        // the common case is a wake with work rather than a wake to look.
        //
        // The wait is still bounded, deliberately. Two things need servicing that no
        // signal can announce: the A3/M5 filter-table requests, which arrive from the
        // *audio* thread and must not touch a mutex or a condvar there, and a reorder gap
        // whose window expires with no further packet to wake us. A 5 ms ceiling covers
        // both — a user-visible EQ change is served in at most 5 ms, a gap is retried in
        // at most 5 ms — at a fifth of the old wakeup rate.
        let packet_signal = Arc::new((std::sync::Mutex::new(()), std::sync::Condvar::new()));

        // Decoder Thread — handle kept so it can be joined (AND-04). It exits
        // within one poll interval of `is_running` going false.
        let decoder_jitter = packet_jitter.clone();
        let decoder_link_stats = Arc::clone(&link_stats);
        let decoder_signal = Arc::clone(&packet_signal);
        let decoder_ring = ring_clone.clone();
        let decoder_running = is_running_clone.clone();
        // A3/M5: the decoder thread is also the filter-table builder. It is the only
        // non-realtime thread in the receiver that already polls at a millisecond
        // cadence, and a table the user is waiting on wants to be ready in
        // milliseconds, not at the next network event. Building here costs the decoder
        // one sinc table or one 4096-point design per *change* — never per callback.
        let decoder_asrc_handoff = Arc::clone(&asrc_handoff_clone);
        let decoder_eq_handoff = Arc::clone(&eq_handoff_clone);
        let decoder_thread = std::thread::spawn(move || {
            #[cfg(target_os = "android")]
            unsafe {
                let param = libc::sched_param { sched_priority: 1 };
                if libc::sched_setscheduler(0, libc::SCHED_FIFO, &raw const param) != 0 {
                    libc::setpriority(libc::PRIO_PROCESS, 0, -16);
                }
                log::info!("OPT-7: Decoder thread elevated to real-time priority");
            }
            let mut opus_decoder = OpusDecoderWrapper::new(48000).ok();
            let mut flac_decoder = FlacDecoderWrapper::new();
            let mut last_seq: Option<u64> = None;
            // A2: the userspace drop rate used to be invisible — packets deleted past
            // their deadline looked identical to network loss in every statistic the
            // project had, which is how a measured 29% loss on a lossless link went
            // unexplained. Report the three counters that distinguish them.
            let mut last_report = std::time::Instant::now();
            // A3/M5: owns the FFT plans and the design scratch, so a curve costs no
            // allocation after the first one. Built here rather than per request.
            let mut eq_designer = hifi_core::dsp::EqFirDesigner::new(
                hifi_core::dsp::DspEngine::EQ_FIR_TAPS,
                48_000.0,
            );
            while decoder_running.load(Ordering::Relaxed) {
                // A3/M5: build whatever the callback asked for and free whatever it
                // handed back. Both are no-ops on an empty queue — a pop of an empty
                // `ArrayQueue` — so this costs the loop two loads when nothing changed.
                let built_table = decoder_asrc_handoff.serve();
                let designed_curve = decoder_eq_handoff.serve(&mut eq_designer);
                let served = built_table || designed_curve;
                decoder_asrc_handoff.reclaim();
                decoder_eq_handoff.reclaim();
                let mut packet_opt = None;
                if let Ok(mut jitter) = decoder_jitter.lock() {
                    let current_time_us = hifi_core::dsp::get_time_us();
                    packet_opt = jitter.pop_next(current_time_us);
                    // C3/U2: republish while the lock is already held. The status
                    // reader is then a few relaxed loads with no coordination.
                    decoder_link_stats.publish(&jitter);
                    if last_report.elapsed() >= Duration::from_secs(5) {
                        last_report = std::time::Instant::now();
                        // B1: with no playout deadline here, "late" is not a category
                        // any more. What is left to report is real loss — gaps that
                        // outlasted the reorder window — and the dwell this buffer
                        // actually contributed, which should be within a packet time of
                        // zero unless the link is reordering.
                        log::info!(
                            "reorder: {} lost in {} gaps, {} resyncs, max dwell {:.1} ms (window {:.1} ms)",
                            jitter.lost_packets,
                            jitter.gap_skips,
                            jitter.discontinuities,
                            jitter.max_dwell_us as f64 / 1000.0,
                            jitter.reorder_window_us() as f64 / 1000.0
                        );
                        // A3/M5: same cadence, because the two are read together — a
                        // rise in loss with a large gap is the OS starving the
                        // callback, and with a large span it is the DSP.
                        let diag = hifi_core::render_diag::global();
                        if diag.is_armed() {
                            log::info!("{}", diag.snapshot().report_line());
                        }
                    }
                }
                if let Some((seq, payload, arrival_us)) = packet_opt {
                    hifi_core::packet::parse_audio_packet(
                        &payload,
                        &decoder_ring,
                        opus_decoder.as_mut(),
                        Some(&mut flac_decoder),
                        seq,
                        &mut last_seq,
                        arrival_us,
                    );
                } else if !served {
                    // A3/M5: a table was just built, so come straight back — the
                    // callback is running the old filter until this one is adopted.
                    //
                    // B4/S1-6: otherwise block until the network thread has something,
                    // with the bounded wait documented at `packet_signal`. The guard is
                    // dropped immediately; there is no state under this mutex, it exists
                    // only to satisfy the condvar contract.
                    let (lock, cv) = &*decoder_signal;
                    if let Ok(guard) = lock.lock() {
                        let _unused = cv.wait_timeout(guard, Duration::from_millis(5));
                    }
                }
            }
            log::info!("Decoder thread stopped cleanly.");
        });

        let udp_receiver = {
            // `.unwrap()` used to stand here. An fd-exhaustion failure at session
            // start would abort the whole process from a background thread rather
            // than fail the session, which on Android takes the host app with it.
            let Ok(udp_socket_for_thread) = udp_socket.try_clone() else {
                log::error!(
                    "Could not clone the UDP socket for the receive thread; aborting session start"
                );
                return;
            };
            let is_running_udp = is_running_clone.clone();
            let ring_udp = ring_clone.clone();
            let e2ee_cipher_udp = e2ee_cipher_clone.clone();
            let conn_state_udp = conn_state_clone.clone();
            let target_ip_udp = target_ip_clone.clone();
            let session_pin_udp = session_pin_clone.clone();
            let udp_jitter = packet_jitter.clone();
            let udp_signal = Arc::clone(&packet_signal);
            let key_epoch_udp = key_epoch_clone.clone();
            let sealed_udp = sealed_without_key_clone.clone();

            thread::spawn(move || {
                let _ = udp_socket_for_thread.set_nonblocking(false);
                let _ = udp_socket_for_thread.set_read_timeout(Some(Duration::from_millis(50)));
                let mut buf = [0u8; 16384];
                let mut dedup_filter = DuplicateFilter::new();
                let mut seen_key_epoch = key_epoch_udp.load(Ordering::Relaxed);
                let mut last_ping = std::time::Instant::now();
                let mut last_nack_time = std::time::Instant::now();
                let mut active_sender: Option<std::net::SocketAddr> = None;
                let mut initial_pings_sent = 0;
                // A1: the clock estimate is no longer whatever the last exchange
                // happened to say. See `hifi_core::clock` — one queued return leg used
                // to move the offset by half the queueing, and that error went straight
                // into the playout deadline and then into the too-late drop.
                let mut clock_sync = hifi_core::clock::ClockSync::default();

                // `target_ip` arrives in whatever shape the UI or discovery had it:
                // bare address, or address with a port. The old test for "does it
                // already carry a port" was `contains(':')`, which is true of every
                // IPv6 address in existence — so `fe80::1` was parsed verbatim as a
                // `SocketAddr`, failed for want of a port, and the receiver silently
                // never sent its discovery ping. Split properly and rebuild.
                let (fallback_host, fallback_port) =
                    hifi_core::net::split_host_port(&target_ip_udp);
                let parsed_fallback = join_host_port(
                    fallback_host,
                    fallback_port.unwrap_or(hifi_core::ports::DEFAULT_AUDIO),
                )
                .parse::<std::net::SocketAddr>()
                .ok();

                // `HIFI_PING` followed by the session PIN. The bare form still
                // parses on the server, but only a loopback peer is registered
                // without a PIN — over the network the suffix is what proves this
                // receiver belongs to the room whose audio it is asking for.
                let ping_msg = format!("HIFI_PING{session_pin_udp}").into_bytes();

                while is_running_udp.load(Ordering::Relaxed) {
                    // A1/C2: the settle phase fills the min-RTT window fast, then the
                    // steady rate is 1 s rather than 15 s. Three reasons it changed:
                    // selecting a minimum needs samples to select over; the drift term
                    // needs two selections at least a second apart to measure between;
                    // and a 15 s gap let the Wi-Fi radio enter power-save, which is the
                    // mechanism behind the measured cold-start dead window where a 2 s
                    // stream produced zero received packets. 32 bytes/s against a
                    // 375 packet/s audio stream is not a cost worth optimising.
                    let ping_interval = if initial_pings_sent < 6 {
                        40
                    } else if initial_pings_sent < 10 {
                        150
                    } else {
                        1000
                    };
                    if last_ping.elapsed().as_millis() >= ping_interval {
                        last_ping = std::time::Instant::now();
                        if initial_pings_sent < 10 {
                            initial_pings_sent += 1;
                        }

                        let ping_dest = active_sender.or(parsed_fallback);

                        if let Some(dest) = ping_dest {
                            let _ = udp_socket_for_thread.send_to(&ping_msg, dest);
                            let mut ping_buf = [0u8; 32];
                            ping_buf[0] = 0xFF;
                            ping_buf[1] = 0; // PING
                            let out_lat_ms =
                                (ring_udp.output_latency_us.load(Ordering::Relaxed).max(0) / 1000)
                                    as usize;
                            let target_ms = ring_udp
                                .target_buffer_ms
                                .load(Ordering::Relaxed)
                                .clamp(6, 35);
                            let required_budget_ms =
                                (out_lat_ms + target_ms + 4).clamp(14, 180) as u16;
                            ping_buf[2..4].copy_from_slice(&required_budget_ms.to_le_bytes());
                            ping_buf[4..6].copy_from_slice(&(target_ms as u16).to_le_bytes());

                            let t1 = hifi_core::dsp::get_time_us();
                            ping_buf[8..16].copy_from_slice(&t1.to_le_bytes());
                            let _ = udp_socket_for_thread.send_to(&ping_buf, dest);
                        }
                    }
                    if clock_sync.accepted >= 3 && clock_sync.is_settled() {
                        let now_us = hifi_core::dsp::get_time_us();
                        ring_udp.update_clock_offset(clock_sync.offset_us_at(now_us));
                    }

                    match udp_socket_for_thread.recv_from(&mut buf) {
                        Ok((len, addr)) => {
                            // S1-1: the arrival instant, taken before the PONG
                            // branch and before the decrypt, so `transmit->receive`
                            // is the wire and nothing this thread subsequently does.
                            // It is carried through the jitter buffer rather than
                            // re-read on the way out, because by then the packet has
                            // deliberately waited.
                            let recv_us = hifi_core::dsp::get_time_us();
                            if len == 32 && buf[0] == 0xFF && buf[1] == 1 {
                                // PONG
                                // The arrival instant already taken above. Reading
                                // the clock a second time here would put this
                                // thread's own dispatch into t4 and bias the offset
                                // estimate in one direction only.
                                let t4 = recv_us;
                                let mut t1_b = [0u8; 8];
                                t1_b.copy_from_slice(&buf[8..16]);
                                let t1 = u64::from_le_bytes(t1_b);
                                let mut t2_b = [0u8; 8];
                                t2_b.copy_from_slice(&buf[16..24]);
                                let t2 = u64::from_le_bytes(t2_b);
                                let mut t3_b = [0u8; 8];
                                t3_b.copy_from_slice(&buf[24..32]);
                                let t3 = u64::from_le_bytes(t3_b);

                                let offset_us =
                                    i64::midpoint(t2 as i64 - t1 as i64, t3 as i64 - t4 as i64);
                                // A1: `offset_us` above is what the old code applied
                                // directly. It is kept only to log the disagreement —
                                // on Wi-Fi the gap between a single exchange and the
                                // min-RTT selection is the error that was measured as
                                // ≈48 ms of latency and 29% userspace packet loss.
                                if let Some(selected) = clock_sync.observe(t1, t2, t3, t4) {
                                    if (selected - offset_us).abs() > 5_000 {
                                        log::debug!(
                                            "clock: rejected a {:.1} ms asymmetric exchange (selected {:.1} ms, best RTT {:.1} ms, drift {:.1} ppm)",
                                            offset_us as f64 / 1000.0,
                                            selected as f64 / 1000.0,
                                            clock_sync.best_rtt_us().unwrap_or(0) as f64 / 1000.0,
                                            clock_sync.drift_ppm(),
                                        );
                                    }
                                    if clock_sync.accepted >= 3 {
                                        ring_udp.update_clock_offset(selected);
                                    }
                                }
                                let group_delay_ms = u16::from_le_bytes([buf[4], buf[5]]);
                                ring_udp.set_group_playout_delay_ms(u64::from(group_delay_ms));
                                continue;
                            }

                            let payload = &mut buf[..len];
                            let Some(seq_64) = hifi_core::packet::sequence_from_header(payload)
                            else {
                                continue;
                            };
                            active_sender = Some(addr);
                            conn_state_udp.store(3, Ordering::Relaxed);

                            // Split out of the `if let` so the one failure the UI can
                            // act on — sealed room, no key — is counted separately
                            // from a wrong key or a tampered packet. Dropping is
                            // right either way, but only this case is fixed by asking
                            // the listener for the room key.
                            let decrypted = {
                                // S3-2: a *shared* lock. `decrypt` needs `&self` and
                                // the SSRC cache behind it is now interior-mutable,
                                // so nothing here needs to exclude the TCP path or
                                // the key-install path.
                                //
                                // `.read().unwrap()` used to stand here: a panic
                                // anywhere under the writer would poison the lock
                                // and this thread would then abort the process on
                                // its next packet. Drop the packet instead.
                                let Ok(cipher) = e2ee_cipher_udp.read() else {
                                    log::error!("E2EE cipher lock poisoned; dropping packet");
                                    continue;
                                };
                                let unopenable =
                                    cipher.is_none() && hifi_core::packet::claims_sealed(payload);
                                let out = hifi_core::packet::decrypt_packet_if_needed(
                                    payload, &cipher, seq_64,
                                );
                                if out.is_none() && unopenable {
                                    sealed_udp.fetch_add(1, Ordering::Relaxed);
                                }
                                out
                            };
                            if let Some(size) = decrypted {
                                // A re-key means a new sender, counting from zero
                                // again. Forget the window first, or the old
                                // high-water mark rejects the whole new stream.
                                let epoch = key_epoch_udp.load(Ordering::Relaxed);
                                if epoch != seen_key_epoch {
                                    seen_key_epoch = epoch;
                                    dedup_filter.reset();
                                }
                                // De-duplicate only *after* the tag has verified.
                                // The sequence number is authenticated associated
                                // data, so before this point it is attacker
                                // controlled: a single forged datagram claiming a
                                // far-future sequence used to advance the filter's
                                // high-water mark, after which every genuine packet
                                // behind it was discarded as a replay — a total
                                // audio cut from one unauthenticated packet.
                                if dedup_filter.is_duplicate(seq_64) {
                                    continue;
                                }

                                // RT-05: copy off the socket buffer *before* taking
                                // the lock, and send the NACKs *after* releasing it.
                                //
                                // This thread runs at `SCHED_FIFO` priority 1 (see
                                // OPT-7 above); the decoder thread that wants the
                                // same mutex runs at a normal nice level. Anything
                                // this thread does while holding the lock is time the
                                // decoder is blocked and cannot be preempted out of —
                                // textbook priority inversion. The two offenders were
                                // `to_vec()`, whose `malloc` can block on an
                                // allocator lock held by any other thread in the
                                // process, and a loop of `send_to` syscalls, which
                                // block in the kernel's qdisc precisely when the link
                                // is congested and NACKs are being generated.
                                let packet = payload[..size].to_vec();

                                // The scan is what the 50 ms limit is really for, so
                                // gate on it *before* locking, and stamp the clock
                                // whenever the scan runs rather than only when it
                                // finds something — otherwise a healthy stream
                                // re-scans the whole buffer under the lock on every
                                // packet, ~200 times a second, and only the rare
                                // lossy pass was ever rate limited.
                                let due_for_scan = last_nack_time.elapsed().as_millis() > 50;
                                let missing = {
                                    let Ok(mut jitter) = udp_jitter.lock() else {
                                        continue;
                                    };
                                    jitter.insert(seq_64, packet, recv_us);
                                    if due_for_scan {
                                        jitter.get_missing_sequences()
                                    } else {
                                        Vec::new()
                                    }
                                };
                                // B4/S1-6: wake the decoder now rather than let it find
                                // this packet on its next timed poll. Notified without
                                // holding the condvar's mutex: the only cost of a raced
                                // notify is that the decoder waits out its 5 ms bound
                                // once, and holding a second lock here would serialise
                                // the receive path against the decoder for no gain.
                                udp_signal.1.notify_one();
                                if due_for_scan {
                                    last_nack_time = std::time::Instant::now();
                                }

                                if !missing.is_empty() {
                                    let mut nack_addr = addr;
                                    // S3-3: derived from the port the sender
                                    // actually sent from, not the literal 41235
                                    // that used to stand here. With two receivers
                                    // on one host the second one binds 41235 for
                                    // *audio*, so the old code aimed its NACKs at
                                    // its own audio port on the sender's address —
                                    // retransmits never arrived and the sender
                                    // never saw a request.
                                    nack_addr.set_port(hifi_core::ports::rtcp_for(addr.port()));
                                    for nack in hifi_core::rtcp::NackPacket::from_missing_sequences(
                                        &missing,
                                    ) {
                                        let mut nack_buf = [0u8; 16];
                                        if nack.encode(&mut nack_buf) == 16 {
                                            let _ =
                                                udp_socket_for_thread.send_to(&nack_buf, nack_addr);
                                        }
                                    }
                                }
                            }
                        }
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut =>
                        {
                            // Non-blocking timeout, continue looping
                        }
                        Err(e) => {
                            log::warn!("UDP receive error: {}", e);
                            thread::sleep(Duration::from_millis(10));
                        }
                    }
                }
            })
        };

        while is_running_clone.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, addr)) => {
                    log::info!("TCP Sender connected from: {}", addr);
                    conn_state_clone.store(3, Ordering::Relaxed); // Connected
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                    let _ = stream.set_nodelay(true); // Disable Nagle's algorithm for low latency
                    let _ = stream.set_nonblocking(false); // Ensure blocking mode for read_timeout

                    #[cfg(target_os = "android")]
                    unsafe {
                        use std::os::unix::io::AsRawFd;
                        let fd = stream.as_raw_fd();
                        let size: libc::c_int = 32 * 1024; // 32KB receive buffer prevents multi-second queue buildup over USB
                        libc::setsockopt(
                            fd,
                            libc::SOL_SOCKET,
                            libc::SO_RCVBUF,
                            (&raw const size).cast::<libc::c_void>(),
                            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                        );
                    }

                    let mut len_buf = [0u8; 4];
                    let mut opus_decoder = OpusDecoderWrapper::new(48000).ok();
                    let mut flac_decoder = FlacDecoderWrapper::new();
                    let mut dedup_filter = DuplicateFilter::new();
                    let mut seen_key_epoch = key_epoch_clone.load(Ordering::Relaxed);
                    let mut last_seq: Option<u64> = None;
                    while is_running_clone.load(Ordering::Relaxed) {
                        if read_full(&mut stream, &mut len_buf, &is_running_clone).is_ok() {
                            let packet_len = u32::from_le_bytes(len_buf) as usize;
                            if packet_len > 16384 {
                                log::error!(
                                    "TCP frame length {} exceeds max allowed. Dropping connection.",
                                    packet_len
                                );
                                break;
                            }
                            if packet_len < 32 {
                                log::error!(
                                    "TCP frame length {} is too small. Dropping connection.",
                                    packet_len
                                );
                                break;
                            }

                            let mut tcp_buf = [0u8; 16384];
                            let payload = &mut tcp_buf[..packet_len];
                            if read_full(&mut stream, payload, &is_running_clone).is_ok() {
                                // S1-1: the TCP path has no jitter buffer between the
                                // socket and the decode, so the arrival instant is
                                // taken here and used directly. It is after the body
                                // read completes, which is the honest analogue of a
                                // datagram arriving whole.
                                let recv_us = hifi_core::dsp::get_time_us();
                                // The header carries the whole 48-bit counter now, so
                                // the sequence number is read rather than inferred —
                                // and a runt datagram is rejected instead of being
                                // indexed past its length.
                                let Some(seq_64) = hifi_core::packet::sequence_from_header(payload)
                                else {
                                    continue;
                                };
                                // Same split as the UDP path: "sealed room, no key" is
                                // the one drop reason the UI can do something about.
                                let decrypted = {
                                    // S3-2: shared, as on the UDP path. Poisoning
                                    // drops the packet rather than the process.
                                    let Ok(cipher) = e2ee_cipher_clone.read() else {
                                        log::error!(
                                            "E2EE cipher lock poisoned; dropping TCP packet"
                                        );
                                        continue;
                                    };
                                    let unopenable = cipher.is_none()
                                        && hifi_core::packet::claims_sealed(payload);
                                    let out = hifi_core::packet::decrypt_packet_if_needed(
                                        payload, &cipher, seq_64,
                                    );
                                    if out.is_none() && unopenable {
                                        sealed_without_key_clone.fetch_add(1, Ordering::Relaxed);
                                    }
                                    out
                                };
                                if let Some(size) = decrypted {
                                    // Re-key mid-connection: the sender restarts its
                                    // counter, so the window has to forget the old one.
                                    let epoch = key_epoch_clone.load(Ordering::Relaxed);
                                    if epoch != seen_key_epoch {
                                        seen_key_epoch = epoch;
                                        dedup_filter.reset();
                                    }
                                    // After the tag, not before: see the note on the
                                    // UDP path. An unauthenticated sequence number is
                                    // attacker controlled, and one forged far-future
                                    // value would poison the window against every
                                    // genuine packet that follows.
                                    if dedup_filter.is_duplicate(seq_64) {
                                        continue;
                                    }
                                    // TCP Backlog Trimmer: Discard stale buffer overflow (> target + 8ms) to prevent latency creeping up
                                    let target_ms =
                                        ring_clone.target_buffer_ms.load(Ordering::Relaxed);
                                    let sr = ring_clone
                                        .stream_sample_rate
                                        .load(Ordering::Relaxed)
                                        .max(8_000)
                                        as usize;
                                    let max_allowed = (target_ms * sr) / 1000 + (sr * 8) / 1000;
                                    ring_clone.trim_backlog(max_allowed);
                                    hifi_core::packet::parse_audio_packet(
                                        &payload[..size],
                                        &ring_clone,
                                        opus_decoder.as_mut(),
                                        Some(&mut flac_decoder),
                                        seq_64,
                                        &mut last_seq,
                                        recv_us,
                                    );
                                }
                            } else {
                                log::error!("TCP connection lost while reading payload");
                                break;
                            }
                        } else {
                            log::error!("TCP connection lost while reading header");
                            break;
                        }
                    }
                    conn_state_clone.store(2, Ordering::Relaxed); // Back to Listening
                    log::info!("TCP Sender disconnected. Waiting for new connection...");
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => {
                    log::error!("TCP listener accept error: {}", e);
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        // AND-04: every thread this closure spawned is joined here, so when
        // `stopEngine` joins `udp_thread` it is joining the whole receiver rather
        // than one of four threads that were sharing the `Arc`s it is about to
        // drop. Order matters only in that the decoder holds the jitter buffer the
        // UDP thread writes to, so the writer goes first.
        let _ = udp_receiver.join();
        let _ = decoder_thread.join();
        if let Some(keep_alive) = keep_alive {
            let _ = keep_alive.join();
        }
        log::info!("TCP/UDP receiver thread stopped cleanly.");
    });

    let callback = MyAudioCallback {
        ring: Arc::clone(&ring),
        dsp: DspEngine::new(48000.0),
        asrc: hifi_core::asrc::AsrcPllEngine::new(48000.0),
        pending_params: Arc::clone(&pending_params),
        visualizer_data: Arc::clone(&visualizer_data),
        spectrum_bands: Arc::clone(&spectrum_bands),
        audio_thread_id: Arc::new(AtomicI32::new(0)),
        asrc_handoff: Arc::clone(&asrc_handoff),
        eq_handoff: Arc::clone(&eq_handoff),
        current_chunk: None,
        plc: hifi_core::plc::BurgConcealer::new(),
        asrc_engaged: false,
        was_bitperfect: false,
        crossfade_rem: 0,
        fade_tail: (0.0, 0.0),
        latency_sample_div: 0,
        latency_ema_us: 0,
    };

    let audio_thread_id = callback.audio_thread_id.clone();

    // M2 FIX: Let Oboe select native hardware sample rate, then update DSP engine
    let builder = AudioStreamBuilder::default()
        .set_audio_api(oboe::AudioApi::AAudio)
        .set_performance_mode(PerformanceMode::LowLatency)
        .set_sharing_mode(SharingMode::Exclusive)
        .set_format::<f32>()
        .set_channel_count::<Stereo>()
        .set_usage(oboe::Usage::Game)
        .set_content_type(oboe::ContentType::Music)
        /* dynamic sample rate logic */
        .set_callback(callback);

    match builder.open_stream() {
        Ok(mut stream) => {
            seed_initial_oboe_latency(&mut stream, &ring, true);

            let _ = stream.start();
            let context = Box::new(EngineContext {
                stream: Some(stream),
                is_running,
                conn_state,
                ring,
                pending_params,
                visualizer_data,
                spectrum_bands,
                udp_thread: Some(udp_thread),
                e2ee_cipher,
                key_epoch,
                sealed_without_key,
                audio_thread_id,
                asrc_handoff,
                eq_handoff,
                link_stats,
            });
            Box::into_raw(context) as jlong
        }
        Err(e) => {
            log::error!("Failed to open Oboe stream: {:?}", e);
            // C1 FIX: If stream open fails, we still need to stop the UDP thread
            is_running.store(false, Ordering::Relaxed);
            let _ = udp_thread.join();
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_stopEngineNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    if handle != 0 {
        // DEFINITIVE CRASH FIX:
        // stream.pause() was not enough — on some Android audio HAL versions,
        // one more on_audio_ready callback can fire after pause() returns.
        // The ONLY guaranteed way to stop callbacks permanently is:
        //   1. request_stop()  — tells Oboe to stop the stream
        //   2. close()         — BLOCKS until the current callback (if any) finishes,
        //                        then tears down the stream completely
        // After close() returns, it is 100% guaranteed that on_audio_ready
        // will never be called again. Only then is it safe to free memory.
        unsafe {
            let mut context = Box::from_raw(handle as *mut EngineContext);

            // Published by the first on_audio_ready call. 0 means the callback
            // never ran, which is itself worth seeing in a bug report.
            log::info!(
                "Stopping engine (Oboe callback tid={})",
                context.audio_thread_id.load(Ordering::Relaxed)
            );

            // Step 1: Signal UDP thread to stop filling the ring buffer
            context.is_running.store(false, Ordering::Release);

            // Step 2: Stop the Oboe stream — request_stop is non-blocking,
            // close() blocks until the current callback exits.
            // After close() returns: zero possibility of on_audio_ready being called.
            if let Some(mut stream) = context.stream.take() {
                let _ = stream.request_stop();
                let _ = stream.close();
            }

            // Step 3: Now safe to do slow I/O on a background thread
            std::thread::spawn(move || {
                if let Some(udp_handle) = context.udp_thread.take() {
                    let _ = udp_handle.join();
                }
                // context dropped here — Arcs freed, all memory clean
            });
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setVolumeNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    volume: jfloat,
) {
    // C6 FIX: Volume is now written atomically via PendingDspParams, not via Mutex.
    // Zero lock contention with the audio callback.
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            context.pending_params.set_volume(volume);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setEqGainsNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    gains_array: JFloatArray<'_>,
    enabled: jboolean,
) {
    // C6 FIX: EQ changes go through PendingDspParams — applied at next callback block start.
    if handle != 0 {
        let count = match env.get_array_length(&gains_array) {
            Ok(c) => c as usize,
            Err(_) => return,
        };
        let mut buf = vec![0.0f32; count.min(10)];
        if env
            .get_float_array_region(&gains_array, 0, &mut buf)
            .is_ok()
        {
            unsafe {
                let context = &*(handle as *const EngineContext);
                let mut gains = [0.0f32; 10];
                gains[..buf.len()].copy_from_slice(&buf);
                // Write EQ gains + enabled flag atomically through the lock-free param channel.
                context.pending_params.set_eq_enabled(enabled != 0);
                context.pending_params.set_eq_gains(gains);
            }
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setDspModeNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    eq_mode: jint,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            context.pending_params.set_eq_mode(eq_mode as u8);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setAudioProfileNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    profile: jint,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            context.pending_params.set_audio_profile(profile as u8);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setSpatializerEnabledNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    enabled: jboolean,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            // Update only the spatializer flag; preserve other DSP state.
            context.pending_params.set_spatializer_enabled(enabled != 0);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setLoudnessNormalizerEnabledNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    enabled: jboolean,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            // Update only the normalizer flag; preserve other DSP state.
            context.pending_params.set_normalizer_enabled(enabled != 0);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_isDsdActiveNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            u8::from(context.ring.is_dsd_active.load(Ordering::Relaxed))
        }
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getConnectionStateNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jint {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            context.conn_state.load(Ordering::Relaxed) as jint
        }
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getVisualizerDataNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jfloat {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            f32::from_bits(context.visualizer_data.load(Ordering::Relaxed))
        }
    } else {
        0.0
    }
}

/// Copy the latest spectrum into a caller-supplied `FloatArray`.
///
/// RT-07: this was a no-op stub — `let _ = (handle, output, env);` — while
/// `MainActivity` polled it 30 times a second and the DSP paid for a 1024-point
/// FFT on the audio thread to produce the answer it discarded.
///
/// The array does not have to be 32 long. `MainActivity` passes 28, so the bands
/// are folded to whatever length arrives, taking the maximum over each group
/// rather than sampling one band and dropping the rest — a peak that lands in a
/// skipped band would otherwise vanish from the display.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getFftSpectrumDataNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    output: JFloatArray<'_>,
) {
    if handle == 0 {
        return;
    }
    let Ok(arr_len) = env.get_array_length(&output) else {
        return;
    };
    let out_len = arr_len.clamp(0, 32) as usize;
    if out_len == 0 {
        return;
    }

    let mut bands = [0.0f32; 32];
    unsafe {
        let context = &*(handle as *const EngineContext);
        for (dst, slot) in bands.iter_mut().zip(context.spectrum_bands.iter()) {
            *dst = f32::from_bits(slot.load(Ordering::Relaxed));
        }
    }

    let mut folded = [0.0f32; 32];
    for (i, dst) in folded[..out_len].iter_mut().enumerate() {
        let start = i * 32 / out_len;
        let end = ((i + 1) * 32 / out_len).max(start + 1).min(32);
        *dst = bands[start..end].iter().copied().fold(0.0f32, f32::max);
    }

    let _ = env.set_float_array_region(&output, 0, &folded[..out_len]);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getStreamStatsNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    output: JFloatArray<'_>,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            let jitter = context.ring.jitter_level.load(Ordering::Acquire) as f32;
            let pkts = context.ring.packets_recv.load(Ordering::Relaxed) as f32;
            let drops = context.ring.dropped_frames.load(Ordering::Relaxed) as f32;
            // C3/U2: was `jitter / 48.0` — a frames-per-millisecond constant that is
            // wrong at every rate except 48 kHz, so the one latency figure the phone
            // UI displayed read 50% low on a 96 kHz stream. The ring knows its own
            // rate; use it. `getStreamHealthJsonNative` is the readout that should
            // be used for anything but this legacy visualiser feed.
            let rate = context
                .ring
                .stream_sample_rate
                .load(Ordering::Relaxed)
                .max(1) as f32;
            let latency_ms = (jitter * 1000.0 / rate).clamp(0.0, 500.0);

            let stats = [jitter, pkts, drops, latency_ms];
            let arr_len = env.get_array_length(&output).unwrap_or(0);
            if arr_len >= 4 {
                let _ = env.set_float_array_region(&output, 0, &stats);
            }
        }
    }
}

/// C3/U2: everything the status strip shows, as one JSON object.
///
/// Lock-free and always on — no arming, no clearing, and no clock read on the audio
/// thread, which is why this exists alongside `getLatencyReportJsonNative` rather
/// than being folded into it. Returns `{}` for a dead handle, so the Kotlin side
/// distinguishes "no engine" from "engine with nothing to report".
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getStreamHealthJsonNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jni::sys::jstring {
    let json = if handle == 0 {
        "{}".to_string()
    } else {
        unsafe {
            let context = &*(handle as *const EngineContext);
            hifi_core::health::StreamHealth::snapshot(
                &context.ring,
                &context.link_stats,
                context.conn_state.load(Ordering::Relaxed),
            )
            .to_json()
        }
    };
    match env.new_string(&json) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setTargetBufferMs(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    ms: jint,
) {
    if handle == 0 {
        return;
    }
    unsafe {
        let context = &*(handle as *const EngineContext);
        let ms = ms as usize;
        context.ring.target_buffer_ms.store(ms, Ordering::Relaxed);
        log::info!("Set target_buffer_ms={} ms", ms);
    }
}

/// Auto-discover the HiFi broadcaster IP by joining the multicast group
/// and sniffing the source address of the first audio packet received.
/// Returns the sender IP as a String, or an empty string on timeout/failure.
/// Called from Kotlin in a background coroutine with a UI progress spinner.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_discoverBroadcasterIpNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jni::sys::jstring {
    let mut found_ip = String::new();

    // Phase 1: Try probing 127.0.0.1 (ADB Reverse Port Forwarding) for Zero-Lag Mode
    log::info!("[Discovery] Checking for USB Direct connection on 127.0.0.1...");
    let adb_probe =
        std::net::SocketAddr::from(([127, 0, 0, 1], hifi_core::ports::DEFAULT_CONTROL_HTTP));
    if std::net::TcpStream::connect_timeout(&adb_probe, std::time::Duration::from_millis(50))
        .is_ok()
    {
        log::info!("[Discovery] Found HiFi Broadcaster via ADB USB Tunnel at 127.0.0.1");
        return env
            .new_string("127.0.0.1")
            .map_or(std::ptr::null_mut(), jni::objects::JString::into_raw);
    }

    log::info!("[Discovery] Scanning for mDNS broadcasters...");
    // Collect local IPv4 /24 prefixes so multi-NIC hosts (WSL/Docker/VPN/Ethernet/Wi-Fi)
    // prioritize addresses on the phone's actual active wireless/hotspot subnet.
    let mut local_v4_prefixes: Vec<[u8; 3]> = Vec::new();
    unsafe {
        let mut ifaddrs_ptr: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&raw mut ifaddrs_ptr) == 0 && !ifaddrs_ptr.is_null() {
            let mut cur = ifaddrs_ptr;
            while !cur.is_null() {
                let ifa = &*cur;
                if !ifa.ifa_addr.is_null()
                    && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET
                    && (ifa.ifa_flags & (libc::IFF_LOOPBACK as u32)) == 0
                {
                    let sin = &*ifa.ifa_addr.cast::<libc::sockaddr_in>();
                    let octets = u32::from_be(sin.sin_addr.s_addr).to_be_bytes();
                    local_v4_prefixes.push([octets[0], octets[1], octets[2]]);
                }
                cur = ifa.ifa_next;
            }
            libc::freeifaddrs(ifaddrs_ptr);
        }
    }

    if let Ok(mdns) = mdns_sd::ServiceDaemon::new() {
        // S0-4: this site browsed for `_hifi-streamer._tcp.local.` while the server
        // registered `_hifistreamer._tcp.local.` — one hyphen apart, each with a
        // comment asserting they matched. The scan could only time out.
        let service_type = hifi_core::MDNS_SERVICE_TYPE;
        if let Ok(receiver) = mdns.browse(service_type) {
            let start_time = std::time::Instant::now();
            while start_time.elapsed().as_millis() < 2500 {
                if let Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) =
                    receiver.recv_timeout(std::time::Duration::from_millis(100))
                {
                    let mut candidates: Vec<(i32, std::net::IpAddr)> = Vec::new();
                    for addr in info.get_addresses() {
                        let ip = addr.to_ip_addr();
                        if ip.is_loopback() {
                            continue;
                        }
                        let score = match ip {
                            std::net::IpAddr::V4(v4) => {
                                let o = v4.octets();
                                if local_v4_prefixes.contains(&[o[0], o[1], o[2]]) {
                                    300
                                } else if v4.is_private() {
                                    200
                                } else {
                                    100
                                }
                            }
                            std::net::IpAddr::V6(v6) => {
                                if v6.is_unicast_link_local() {
                                    10
                                } else {
                                    50
                                }
                            }
                        };
                        candidates.push((score, ip));
                    }
                    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
                    for (_score, ip) in candidates {
                        let probe =
                            std::net::SocketAddr::new(ip, hifi_core::ports::DEFAULT_CONTROL_HTTP);
                        if std::net::TcpStream::connect_timeout(
                            &probe,
                            std::time::Duration::from_millis(150),
                        )
                        .is_ok()
                        {
                            found_ip = ip.to_string();
                            log::info!(
                                "[Discovery] Found reachable HiFi Broadcaster via mDNS at {}",
                                found_ip
                            );
                            break;
                        }
                    }
                    if !found_ip.is_empty() {
                        break;
                    }
                }
            }
        }
    }

    if found_ip.is_empty() {
        // Pre-connect UDP beacon sniff fallback: before an engine session binds 41234,
        // wait briefly for the 1 Hz `HIFI_BROADCASTER` subnet beacon on hotspot APs
        // that block multicast mDNS.
        if let Ok(sock) = std::net::UdpSocket::bind(("0.0.0.0", hifi_core::ports::DEFAULT_AUDIO)) {
            let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(1200)));
            let mut buf = [0u8; 64];
            if let Ok((len, src)) = sock.recv_from(&mut buf) {
                if len >= 16 && &buf[..16] == b"HIFI_BROADCASTER" {
                    found_ip = src.ip().to_string();
                    log::info!(
                        "[Discovery] Found HiFi Broadcaster via UDP beacon at {}",
                        found_ip
                    );
                }
            }
        }
    }

    if found_ip.is_empty() {
        log::warn!(
            "[Discovery] mDNS/beacon scan found no broadcaster; enter the sender's IP manually."
        );
    }

    env.new_string(&found_ip)
        .map_or(std::ptr::null_mut(), jni::objects::JString::into_raw)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getStreamBitDepthNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jint {
    if handle == 0 {
        return 0;
    }
    unsafe {
        let context = &*(handle as *const EngineContext);
        context.ring.stream_bit_depth.load(Ordering::Relaxed) as jint
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getStreamSampleRateNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jint {
    if handle == 0 {
        return 48000;
    }
    unsafe {
        let context = &*(handle as *const EngineContext);
        context.ring.stream_sample_rate.load(Ordering::Relaxed) as jint
    }
}

/// Install (or clear) the room key, reporting whether the string was usable.
///
/// The return value is new and matters: since [`FORMAT_FLAG_ENCRYPTED`] a
/// receiver holding no cipher *drops* sealed packets instead of decoding
/// ciphertext into full-scale noise, so a mistyped key is indistinguishable from
/// a dead stream unless the failure is reported. `false` means nothing was
/// installed and the previous key (if any) still stands.
///
/// An empty string clears the key and is a success.
///
/// [`FORMAT_FLAG_ENCRYPTED`]: hifi_core::packet::FORMAT_FLAG_ENCRYPTED
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setEncryptionKeyNative(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    key_hex: JString<'_>,
) -> jboolean {
    if handle == 0 {
        return 0;
    }
    let context = unsafe { &*(handle as *const EngineContext) };
    let Ok(hex_str) = env.get_string(&key_hex) else {
        return 0;
    };
    let owned = String::from(hex_str);
    let hex = owned.trim();

    if hex.is_empty() {
        if let Ok(mut guard) = context.e2ee_cipher.write() {
            *guard = None;
            log::info!("E2EE key & cipher cleared.");
        }
        context.key_epoch.fetch_add(1, Ordering::Release);
        return 1;
    }

    // Indexing by byte pair below is only sound on ASCII: `&hex[i*2..i*2+2]`
    // panics on a character boundary, and a panic here unwinds across the FFI
    // boundary. The previous loop also carried on after a bad digit rather than
    // stopping, so validity was effectively decided by the last pair alone.
    if hex.len() != 64 || !hex.is_ascii() {
        return 0;
    }
    let mut key = [0u8; 32];
    for (i, out) in key.iter_mut().enumerate() {
        match u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16) {
            Ok(v) => *out = v,
            Err(_) => return 0,
        }
    }
    let Ok(mut guard) = context.e2ee_cipher.write() else {
        return 0;
    };
    // One shared constructor, so the hex parsing and the per-session derivation
    // cannot drift between endpoints.
    *guard = Some(hifi_core::packet::RoomCipher::new(key));
    drop(guard);
    log::info!("E2EE key & cipher applied natively.");
    // Published after the cipher, so a receive thread that sees the new epoch is
    // guaranteed to already be using the new key.
    context.key_epoch.fetch_add(1, Ordering::Release);
    1
}

/// How many packets arrived sealed while this receiver held no room key.
///
/// Non-zero means the stream is up and encrypted and every packet of it is being
/// discarded, which is otherwise indistinguishable from silence: the UI polls
/// this to ask for the key rather than showing a connected engine with no sound.
/// Monotonic for the life of the engine; the caller watches for it to move.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getSealedWithoutKeyCountNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jint {
    if handle == 0 {
        return 0;
    }
    let context = unsafe { &*(handle as *const EngineContext) };
    // Saturating rather than wrapping: this is a "has it happened" signal, and a
    // count that wrapped back to 0 would read as "no, never".
    context
        .sealed_without_key
        .load(Ordering::Relaxed)
        .min(jint::MAX as u32) as jint
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_rebuildAudioStreamNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    handle: jlong,
    new_sample_rate: jint,
) {
    if handle == 0 {
        return;
    }
    unsafe {
        let context = &mut *(handle as *mut EngineContext);

        let sr = if new_sample_rate <= 0 {
            0
        } else {
            new_sample_rate
        };
        if sr > 0
            && let Some(ref stream) = context.stream
            && stream.get_sample_rate() == sr
        {
            log::info!("Keeping existing Oboe AudioStream (already {} Hz)", sr);
            return;
        }
        if let Some(mut stream) = context.stream.take() {
            let _ = stream.request_stop();
            let _ = stream.close();
        }
        log::info!("Rebuilding Oboe AudioStream with sample rate: {} Hz", sr);

        // `sr == 0` means "let Oboe pick the rate", which is a valid thing to ask
        // the builder for but not a valid rate to design filters against: the
        // biquad and FIR designs divide by it, and the DSP's rate is fixed at
        // construction rather than re-derived per callback. Fall back to 48 kHz for
        // the parts that need a number.
        let design_rate = if sr > 0 { sr as f64 } else { 48_000.0 };
        // Zero it before handing out the handle: the field records the *current*
        // callback thread, and the previous one has just been closed. Sharing the
        // `Arc` (rather than making a fresh one, as this used to) is what lets
        // `stopEngine` still report a TID after a rate change.
        context.audio_thread_id.store(0, Ordering::Relaxed);

        let callback = MyAudioCallback {
            ring: Arc::clone(&context.ring),
            dsp: DspEngine::new(design_rate),
            asrc: hifi_core::asrc::AsrcPllEngine::new(design_rate as f32),
            pending_params: Arc::clone(&context.pending_params),
            visualizer_data: Arc::clone(&context.visualizer_data),
            spectrum_bands: Arc::clone(&context.spectrum_bands),
            audio_thread_id: Arc::clone(&context.audio_thread_id),
            asrc_handoff: Arc::clone(&context.asrc_handoff),
            eq_handoff: Arc::clone(&context.eq_handoff),
            current_chunk: None,
            plc: hifi_core::plc::BurgConcealer::new(),
            asrc_engaged: false,
            was_bitperfect: false,
            crossfade_rem: 0,
            fade_tail: (0.0, 0.0),
            latency_sample_div: 0,
            latency_ema_us: 0,
        };

        let mut builder = AudioStreamBuilder::default()
            .set_audio_api(oboe::AudioApi::AAudio)
            .set_performance_mode(PerformanceMode::LowLatency)
            .set_sharing_mode(SharingMode::Exclusive)
            .set_format::<f32>()
            .set_channel_count::<Stereo>()
            .set_usage(oboe::Usage::Game)
            .set_content_type(oboe::ContentType::Music);

        if sr > 0 {
            builder = builder.set_sample_rate(sr);
        }

        context
            .ring
            .playback_started
            .store(false, Ordering::Relaxed);
        context.ring.arm_initial_resnap();

        match builder.set_callback(callback).open_stream() {
            Ok(mut new_stream) => {
                seed_initial_oboe_latency(&mut new_stream, &context.ring, false);
                let _ = new_stream.start();
                context.stream = Some(new_stream);
            }
            Err(e) => {
                log::error!("Failed to rebuild Oboe stream: {:?}", e);
            }
        }
    }
}

/// S1-1: the accumulated latency report, and the cursor into the trace ring that
/// says how much of it has already been folded in.
///
/// Process-global rather than hung off `EngineContext`, because `trace::global()` is
/// too: the stamp sites live in `hifi-core` and in the Oboe callback, and threading a
/// per-engine handle to all of them would mean passing a tracer into
/// `parse_audio_packet` and `pop_stereo`. A receiver runs one engine at a time, so
/// the distinction buys nothing.
///
/// The `Mutex` is only ever taken by the JNI reader thread — never by a stamp site,
/// which is why arming the trace stays lock-free on the audio path. The cursor lives
/// inside the same `Mutex` rather than beside it as an `AtomicU64`: it is only read
/// and written under the lock, and splitting them would allow two readers to drain
/// the same batch twice or skip one.
///
/// `LazyLock` rather than a `const`-initialised `Mutex`, because `Aggregator::new`
/// allocates one `Histogram` per leg. Nothing touches this until the app asks for a
/// report, so the initialisation cost never lands on a session that is not measuring.
static LATENCY_REPORT: std::sync::LazyLock<std::sync::Mutex<(hifi_core::trace::Aggregator, u64)>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new((hifi_core::trace::Aggregator::new(), 0)));

/// Arm or disarm the latency trace, clearing the accumulated report either way.
///
/// Clearing on *both* edges is deliberate: a report that spans a disarmed gap would
/// mix two measurement runs, and the whole point of the rig is that a number belongs
/// to a known configuration. Disarming also stops every stamp site paying for its
/// clock read.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setLatencyTraceEnabledNative(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    enabled: jboolean,
) {
    let on = enabled != 0;
    if let Ok(mut guard) = LATENCY_REPORT.lock() {
        guard.0.reset();
        guard.1 = 0;
    }
    hifi_core::trace::global().arm(on);
    // A3/M5: the callback diagnostic shares the trace's arm switch. Two switches would
    // mean a field report arriving with the stamps but not the gaps, which is exactly
    // the pair that could not be told apart in the first place.
    hifi_core::render_diag::global().arm(on);
    log::info!(
        "[Trace] latency trace {}",
        if on { "armed" } else { "disarmed" }
    );
}

/// Fold every settled trace record since the last call into the report and return it
/// as JSON.
///
/// Draining is destructive on the cursor but cumulative in the statistics: each call
/// reports the whole session so far, not the interval since the last poll. That is
/// what a p99 needs — a per-poll p99 over a handful of packets is noise — and the UI
/// can difference the packet count if it wants a rate.
///
/// Returns a null jstring on a poisoned lock or a failed allocation rather than
/// unwrapping: a panic unwinding across the JNI boundary is undefined behaviour, not
/// a Rust unwind, so there is no version of this that may abort.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getLatencyReportJsonNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jni::sys::jstring {
    let Ok(mut guard) = LATENCY_REPORT.lock() else {
        return std::ptr::null_mut();
    };
    let (aggregator, cursor) = &mut *guard;
    aggregator.drain(hifi_core::trace::global(), cursor);
    let json = aggregator.to_json();
    drop(guard);

    env.new_string(&json)
        .map_or(std::ptr::null_mut(), jni::objects::JString::into_raw)
}

/// The same report as a fixed-width table, for `adb logcat` and for a text view in
/// the app.
///
/// A separate export rather than a flag on the JSON one: the caller that wants a
/// table wants it *instead* of parsing, and a single entry point returning one of two
/// formats would have both callers branching on a mode they did not choose.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getLatencyReportTableNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jni::sys::jstring {
    let Ok(mut guard) = LATENCY_REPORT.lock() else {
        return std::ptr::null_mut();
    };
    let (aggregator, cursor) = &mut *guard;
    aggregator.drain(hifi_core::trace::global(), cursor);
    let table = aggregator.to_table();
    drop(guard);

    // A3/M5: the per-stage table says `dequeue → render` was 412 ms; this block says
    // whether the callback ran that long or was not run at all. They belong in one
    // report — separated, a reader has to correlate two timestamps by hand.
    let table = table + &hifi_core::render_diag::global().snapshot().to_table();

    env.new_string(&table)
        .map_or(std::ptr::null_mut(), jni::objects::JString::into_raw)
}
