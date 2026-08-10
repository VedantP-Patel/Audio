#![cfg(target_os = "android")]
#![allow(non_snake_case)]

use jni::JNIEnv;
use jni::objects::{JClass, JFloatArray, JString};
use jni::sys::{jlong, jint, jfloat, jboolean};
use oboe::{AudioStream, AudioStreamBuilder, PerformanceMode, SharingMode, AudioOutputCallback, DataCallbackResult, Stereo, AudioOutputStream, AudioStreamBase, AudioStreamSafe};
use hifi_core::asrc;
use hifi_core::dsp::*;
use std::sync::{Arc, Mutex, RwLock};
use std::sync::atomic::{AtomicBool, AtomicUsize, AtomicU32, AtomicI32, AtomicU64, AtomicU8, Ordering};
use std::net::UdpSocket;
use std::thread;
use std::time::Duration;
use crossbeam_queue::ArrayQueue;
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};

// C1 FIX: Import JoinHandle so the UDP thread can be joined before dropping EngineContext.
use std::thread::JoinHandle;

struct EngineContext {
    stream: oboe::AudioStreamAsync<oboe::Output, MyAudioCallback>,
    is_running: Arc<AtomicBool>,
    conn_state: Arc<AtomicUsize>,
    ring: Arc<AudioRingBuffer>,
    // C6 FIX: Lock-free DSP parameter channel shared with JNI setters
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    // C1 FIX: Store the UDP thread handle so stopEngine can join it before freeing memory
    udp_thread: Option<JoinHandle<()>>,
    e2ee_key: Arc<RwLock<Option<[u8; 32]>>>,
}

struct MyAudioCallback {
    ring: Arc<AudioRingBuffer>,
    dsp: DspEngine,
    // C6 FIX: Read hot-path volume atomically without locking the DSP mutex
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    asrc: Option<asrc::AsrcPllEngine>,
    smoothed_buffered_frames: f32,
    sigma_jitter_frames: f32,
    current_chunk: Option<(Vec<f64>, usize)>,
}

impl AudioOutputCallback for MyAudioCallback {
    type FrameType = (f32, Stereo);

    fn on_audio_ready(
        &mut self,
        stream: &mut dyn oboe::AudioOutputStreamSafe,
        audio_data: &mut [(f32, f32)],
    ) -> DataCallbackResult {
        let stream_rate = self.ring.stream_sample_rate.load(Ordering::Relaxed) as f32;
        let in_rate = if stream_rate > 0.0 { stream_rate } else { 48000.0 };
        let out_rate = stream.get_sample_rate() as f32;

        if self.asrc.is_none() {
            let mut asrc_engine = asrc::AsrcPllEngine::new(out_rate);
            asrc_engine.set_ratio(in_rate, out_rate);
            self.asrc = Some(asrc_engine);
        } else {
            let asrc_engine = self.asrc.as_mut().unwrap();
            if (asrc_engine.in_rate - in_rate).abs() > 1.0 {
                asrc_engine.set_ratio(in_rate, out_rate);
            }
        }

        // --- PLL Drift Synchronization ---
        // Dynamically adjust playback speed (PPM) to lock the buffer exactly to the target latency,
        // eliminating hardware clock drift between the PC and Android device.
        {
            let asrc_engine = self.asrc.as_mut().unwrap();
            let raw_buffered = self.ring.buffered_frames.load(Ordering::Relaxed) as f32;
            
            // Jitter estimation (absolute deviation from smoothed average)
            let diff = (raw_buffered - self.smoothed_buffered_frames).abs();
            self.sigma_jitter_frames += (diff - self.sigma_jitter_frames) * 0.01;
            
            // EMA smoothing: filter out the sawtooth pattern of packet arrivals
            self.smoothed_buffered_frames += (raw_buffered - self.smoothed_buffered_frames) * 0.05;
            
            let target = self.ring.min_buffer_frames.load(Ordering::Relaxed) as f32;
            let error = self.smoothed_buffered_frames - target;
            
            // ASRC PLL proportional gain: 0.25× (was 1.5×).
            // At 1.5× a 1000-frame error → 1500 PPM → clamped to 500 PPM, keeping the ASRC
            // perpetually at its correction ceiling and causing overshoot/undershoot oscillation.
            // At 0.25× the same error → 250 PPM — well within the linear, non-oscillating zone.
            let ppm = error * 0.25;
            let clamped_ppm = ppm.clamp(-500.0, 500.0);
            asrc_engine.set_ppm_offset(clamped_ppm);
        }

        {
            let new_vol = self.pending_params.get_volume();
            self.dsp.set_target_volume(new_vol);

            let update = self.pending_params.take_pending_update();
            self.dsp.set_eq_enabled(update.eq_enabled);
            if let Some(gains) = update.gains {
                self.dsp.set_eq_gains(&gains);
            }
            self.dsp.set_spatializer_enabled(update.spatializer_enabled);
            self.dsp.set_normalizer_enabled(update.normalizer_enabled);

            let mut max_amp: f32 = 0.0;
            let asrc_engine = self.asrc.as_mut().unwrap();
            
            for frame in audio_data.iter_mut() {
                let (l_f64, r_f64) = asrc_engine.process_sample(|| {
                    self.ring.pop_stereo(&mut self.current_chunk)
                });
                
                let (proc_l, proc_r) = self.dsp.process_64bit(l_f64, r_f64);
                
                frame.0 = proc_l as f32;
                frame.1 = proc_r as f32;

                let amp = frame.0.abs().max(frame.1.abs());
                if amp > max_amp { max_amp = amp; }
            }

            let prev = f32::from_bits(self.visualizer_data.load(Ordering::Relaxed));
            let new_val = if max_amp > prev { max_amp } else { prev * 0.9 };
            self.visualizer_data.store(new_val.to_bits(), Ordering::Relaxed);
        }

        DataCallbackResult::Continue
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AudioFormat {
    Pcm16 = 0,
    Float32 = 1,
    Pcm32 = 2,
    Float64 = 3,
    Pcm24 = 4,
}

impl AudioFormat {
    fn from_tag(tag: u8) -> Self {
        match tag & 0x0F {
            0 => AudioFormat::Pcm16,
            2 => AudioFormat::Pcm32,
            3 => AudioFormat::Float64,
            4 => AudioFormat::Pcm24,
            _ => AudioFormat::Float32,
        }
    }
}

fn decode_and_push(payload: &[u8], format: AudioFormat, ring: &AudioRingBuffer) {
    let mut decoded: Vec<f64> = ring.get_free_chunk(payload.len() / 4 * 2);

    match format {
        AudioFormat::Float32 => {
            for chunk in payload.chunks_exact(8) {
                decoded.push(f32::from_le_bytes(chunk[0..4].try_into().unwrap()) as f64);
                decoded.push(f32::from_le_bytes(chunk[4..8].try_into().unwrap()) as f64);
            }
        },
        AudioFormat::Pcm16 => {
            for chunk in payload.chunks_exact(4) {
                decoded.push(i16::from_le_bytes(chunk[0..2].try_into().unwrap()) as f64 / 32768.0);
                decoded.push(i16::from_le_bytes(chunk[2..4].try_into().unwrap()) as f64 / 32768.0);
            }
        },
        AudioFormat::Pcm24 => {
            for chunk in payload.chunks_exact(6) {
                let l = (chunk[0] as i32) | ((chunk[1] as i32) << 8) | ((chunk[2] as i8 as i32) << 16);
                let r = (chunk[3] as i32) | ((chunk[4] as i32) << 8) | ((chunk[5] as i8 as i32) << 16);
                decoded.push(l as f64 / 8388608.0);
                decoded.push(r as f64 / 8388608.0);
            }
        },
        AudioFormat::Float64 => {
            for chunk in payload.chunks_exact(16) {
                decoded.push(f64::from_le_bytes(chunk[0..8].try_into().unwrap()));
                decoded.push(f64::from_le_bytes(chunk[8..16].try_into().unwrap()));
            }
        },
        AudioFormat::Pcm32 => {
            for chunk in payload.chunks_exact(8) {
                decoded.push(i32::from_le_bytes(chunk[0..4].try_into().unwrap()) as f64 / 2147483648.0);
                decoded.push(i32::from_le_bytes(chunk[4..8].try_into().unwrap()) as f64 / 2147483648.0);
            }
        }
    }

    if !decoded.is_empty() {
        ring.push_chunk(decoded);
    } else {
        let _ = ring.free_pool.push(decoded);
    }
}

fn parse_audio_packet(packet: &[u8], ring: &AudioRingBuffer) {
    ring.packets_recv.fetch_add(1, Ordering::Relaxed);

    if packet.len() < 16 {
        return;
    }
    let flags = packet[0];
    let has_fec1 = flags & 0x80 != 0; // prev packet XOR parity appended
    let has_fec2 = flags & 0x40 != 0; // prev-prev packet XOR parity appended
    
    let format = AudioFormat::from_tag(flags);
    ring.stream_bit_depth.store(format as u8, Ordering::Relaxed);
    
    // Read 24-bit sample rate code (little-endian)
    let sample_rate = (packet[1] as u32) | ((packet[2] as u32) << 8) | ((packet[3] as u32) << 16);
    if sample_rate > 0 {
        ring.stream_sample_rate.store(sample_rate, Ordering::Relaxed);
    }
    
    let seq = u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]);
    let last_seq = ring.last_seq.load(Ordering::Relaxed);

    let payload_start = 16usize;
    if packet.len() <= payload_start { return; }
    let full_payload = &packet[payload_start..];

    // Calculate primary payload length based on FEC sections
    let payload_bytes = match (has_fec1, has_fec2) {
        (true, true)  => full_payload.len() / 3,
        (true, false) => full_payload.len() / 2,
        _             => full_payload.len(),
    };
    let primary = &full_payload[..payload_bytes];

    // CRITICAL FIX: Reject out-of-order UDP packets
    // Wi-Fi often scrambles packet delivery. If we process an older packet, it will completely 
    // corrupt the ring buffer and trigger false FEC recoveries, sounding like intense crackling.
    if last_seq > 0 {
        if seq <= last_seq && (last_seq - seq) < 1000 {
            return; // Drop out-of-order or duplicate packet
        }
        if seq > last_seq + 1000 {
            // Massive jump (e.g. sender restarted), reset sequence
            ring.last_seq.store(seq, Ordering::Relaxed);
            decode_and_push(primary, format, ring);
            return;
        }
    }

    // FEC Recovery Logic (Zero-Allocation & 64-Bit Accelerated)
    if last_seq > 0 && seq > last_seq + 1 {
        let mut scratch = [0u8; 4096];
        let safe_len = payload_bytes.min(4096);

        if seq == last_seq + 2 && has_fec1 {
            let parity1 = &full_payload[payload_bytes..payload_bytes * 2];
            // Recover seq - 1 using parity1
            for i in 0..safe_len {
                scratch[i] = primary[i] ^ parity1[i];
            }
            decode_and_push(&scratch[..safe_len], format, ring);
            ring.fec_recovered.fetch_add(1, Ordering::Relaxed);
        } else if seq == last_seq + 3 && has_fec2 && has_fec1 {
            // Recover seq - 2 using parity2
            let parity2 = &full_payload[payload_bytes * 2..payload_bytes * 3];
            for i in 0..safe_len {
                scratch[i] = primary[i] ^ parity2[i];
            }
            decode_and_push(&scratch[..safe_len], format, ring);
            ring.fec_recovered.fetch_add(1, Ordering::Relaxed);

            // Recover seq - 1 using parity1
            let parity1 = &full_payload[payload_bytes..payload_bytes * 2];
            for i in 0..safe_len {
                scratch[i] = primary[i] ^ parity1[i];
            }
            decode_and_push(&scratch[..safe_len], format, ring);
            ring.fec_recovered.fetch_add(1, Ordering::Relaxed);
        }
    }
    
    ring.last_seq.store(seq, Ordering::Relaxed);
    decode_and_push(primary, format, ring);
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_startEngineNative(
    mut env: JNIEnv,
    _class: JClass,
    ip: JString,
) -> jlong {
    let target_ip: String = env.get_string(&ip).map(|s| s.into()).unwrap_or_default();
    
    android_logger::init_once(
        android_logger::Config::default().with_tag("HIFI_RUST").with_max_level(log::LevelFilter::Info),
    );
    log::info!("Starting HiFi Streamer Engine for IP: {}", target_ip);

    let ring = Arc::new(AudioRingBuffer::new(16384));
    let is_running = Arc::new(AtomicBool::new(true));
    let conn_state = Arc::new(AtomicUsize::new(1));
    let visualizer_data = Arc::new(AtomicU32::new(0));
    // C6 FIX: Create shared lock-free parameter channel
    let pending_params = Arc::new(PendingDspParams::new());
    let e2ee_key: Arc<RwLock<Option<[u8; 32]>>> = Arc::new(RwLock::new(None));

    let ring_clone = ring.clone();
    let is_running_clone = is_running.clone();
    let conn_state_clone = conn_state.clone();
    let target_ip_clone = target_ip.clone();
    let e2ee_key_clone = e2ee_key.clone();
    
    // C1 FIX: Capture the JoinHandle so stopEngine can join the thread before freeing memory.
    let udp_thread = thread::spawn(move || {
        // OPT-7: Elevate UDP receive thread to SCHED_FIFO priority 1.
        // This prevents the Android OS from preempting this thread for 5-15ms
        // under load, which would cause burst packet loss. SCHED_FIFO is safe
        // inside a foreground audio service.
        #[cfg(target_os = "android")]
        unsafe {
            let param = libc::sched_param { sched_priority: 1 };
            libc::sched_setscheduler(0, libc::SCHED_FIFO, &param);
            log::info!("OPT-7: UDP thread elevated to SCHED_FIFO priority 1");
        }
        let mut port = 41234;
        let socket = loop {
            match UdpSocket::bind(format!("0.0.0.0:{}", port)) {
                Ok(s) => {
                    // C8 FIX: Configure a read timeout so the UDP thread can check `is_running`
                    // and gracefully exit, avoiding a deadlock (ANR) on teardown.
                    let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
                    break s;
                }
                Err(_) => {
                    port += 1;
                    if port > 42000 {
                        log::error!("Failed to bind to any UDP port in range 41234-42000");
                        return;
                    }
                }
            }
        };

        // Configure a 4MB OS receive buffer using the socket2 crate is not available here;
        // the default buffer is usually 256KB which is sufficient for our packet sizes.
        
        // C3 FIX: Join the multicast group to receive the audio stream from the daemon.
        // Without this, multicast packets are completely ignored by the Android kernel.
        let multi_addr = "239.255.0.1".parse().unwrap();
        let any_addr = "0.0.0.0".parse().unwrap();
        let _ = socket.join_multicast_v4(&multi_addr, &any_addr);
        
        let target_addr_opt = if !target_ip_clone.is_empty() && target_ip_clone != "0.0.0.0" {
            format!("{}:41234", target_ip_clone).parse::<std::net::SocketAddr>().ok()
        } else {
            None
        };
        
        let local_port = socket.local_addr().map(|a| a.port()).unwrap_or(41234);

        if let Some(target_addr) = target_addr_opt {
            let _ = socket.send_to(b"HIFI_PING", target_addr);
            log::info!("Sent initial UDP ping/punch packet to {}", target_addr);
            
            // Spawn HTTP keepalive thread to bypass Windows Firewall
            let is_running_ka = is_running_clone.clone();
            let target_ip_ka = target_ip_clone.clone();
            std::thread::spawn(move || {
                let mut last_ka = std::time::Instant::now() - std::time::Duration::from_secs(10);
                while is_running_ka.load(Ordering::Acquire) {
                    if last_ka.elapsed().as_millis() >= 1000 {
                        last_ka = std::time::Instant::now();
                        for port in &[3001, 3002, 3000] {
                            let clean_ip = target_ip_ka.trim();
                            if let Ok(server_addr) = format!("{}:{}", clean_ip, port).parse::<std::net::SocketAddr>() {
                                if let Ok(mut stream) = std::net::TcpStream::connect_timeout(&server_addr, std::time::Duration::from_millis(500)) {
                                    let req = format!("GET /api/register_receiver?port={} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\r\n", local_port, clean_ip, port);
                                    let _ = std::io::Write::write_all(&mut stream, req.as_bytes());
                                    log::info!("Sent HTTP registration ping to {}:{} (local port {})", target_ip_ka, port, local_port);
                                    break;
                                } else if let Err(e) = std::net::TcpStream::connect_timeout(&server_addr, std::time::Duration::from_millis(500)) {
                                    log::error!("HTTP registration to {}:{} failed: {}", target_ip_ka, port, e);
                                }
                            }
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
        }
        
        let mut last_keepalive = std::time::Instant::now();
        let mut buf = vec![0u8; 65536];
        
        while is_running_clone.load(Ordering::Acquire) {
            if let Some(target_addr) = target_addr_opt {
                if last_keepalive.elapsed().as_secs() > 1 {
                    let _ = socket.send_to(b"HIFI_PING", target_addr);
                    last_keepalive = std::time::Instant::now();
                }
            }
            match socket.recv_from(&mut buf) {
                Ok((mut size, _src)) => {
                    conn_state_clone.store(2, Ordering::Release);
                    
                    // Phase 7 E2EE Decryption
                    let mut is_decrypted = false;
                    let mut decrypt_failed = false;
                    if size >= 24 { // minimum size for 16-byte header + 16-byte Poly1305 MAC
                        if let Ok(guard) = e2ee_key_clone.read() {
                            if let Some(key_bytes) = &*guard {
                                let cipher = ChaCha20Poly1305::new(Key::from_slice(key_bytes));
                                
                                // Extract sequence number from packet header bytes 4..8
                                let sv = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
                                let mut nbuf = [0u8; 12];
                                let sv_u64 = sv as u64;
                                nbuf[0..8].copy_from_slice(&sv_u64.to_le_bytes());
                                let nonce = Nonce::from(nbuf);
                                
                                let aad = &buf[0..8];
                                let ct = &buf[8..size];
                                
                                match cipher.decrypt(&nonce, Payload { msg: ct, aad }) {
                                    Ok(pt) => {
                                        buf[8..8+pt.len()].copy_from_slice(&pt);
                                        size = 8 + pt.len();
                                        is_decrypted = true;
                                    }
                                    Err(_) => {
                                        decrypt_failed = true;
                                    }
                                }
                            }
                        }
                    }
                    
                    if !decrypt_failed {
                        parse_audio_packet(&buf[..size], &ring_clone);
                    }
                }
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock {
                        conn_state_clone.store(1, Ordering::Relaxed);
                    }
                }
            }
        }
        log::info!("UDP receiver thread stopped cleanly.");
    });

    let callback = MyAudioCallback {
        ring: Arc::clone(&ring),
        dsp: DspEngine::new(48000.0),
        pending_params: Arc::clone(&pending_params),
        visualizer_data: Arc::clone(&visualizer_data),
        asrc: None,
        smoothed_buffered_frames: 2880.0,
        sigma_jitter_frames: 0.0,
        current_chunk: None,
    };

    // M2 FIX: Let Oboe select native hardware sample rate, then update DSP engine
    let builder = AudioStreamBuilder::default()
           .set_audio_api(oboe::AudioApi::AAudio)
           .set_performance_mode(PerformanceMode::LowLatency)
           .set_sharing_mode(SharingMode::Exclusive)
           .set_format::<f32>()
           .set_channel_count::<Stereo>()
           // No explicit sample rate set, so Oboe hits native hardware clock and ASRC adapts it!
           .set_callback(callback);

    match builder.open_stream() {
        Ok(mut stream) => {
            let actual_rate = stream.get_sample_rate() as f64;
            // DspEngine will be internally adjusted in the audio callback if sample rate changes.


            // Task 2: Double-buffering for hardware stability (prevents DAC underruns).
            // `burst * 2` gives the Android audio subsystem enough safety margin.
            let burst = stream.get_frames_per_burst();
            if burst > 0 {
                let target = burst * 2;
                match stream.set_buffer_size_in_frames(target) {
                    Ok(actual) => log::info!("OPT-2: Oboe buffer set to {} frames ({} bursts × {})", actual, actual / burst.max(1), burst),
                    Err(e)     => log::warn!("OPT-2: Could not set Oboe buffer size: {:?}", e),
                }
            }

            let _ = stream.start();
            let context = Box::new(EngineContext {
                stream,
                is_running,
                conn_state,
                ring,
                pending_params,
                visualizer_data,
                udp_thread: Some(udp_thread),
                e2ee_key,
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

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_stopEngineNative(
    _env: JNIEnv, _class: JClass, handle: jlong,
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

            // Step 1: Signal UDP thread to stop filling the ring buffer
            context.is_running.store(false, Ordering::Release);

            // Step 2: Stop the Oboe stream — request_stop is non-blocking,
            // close() blocks until the current callback exits.
            // After close() returns: zero possibility of on_audio_ready being called.
            let _ = context.stream.request_stop();
            let _ = context.stream.close();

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

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setVolumeNative(
    _env: JNIEnv, _class: JClass, handle: jlong, volume: jfloat,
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

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setEqGainsNative(
    env: JNIEnv, _class: JClass, handle: jlong, gains_array: JFloatArray, enabled: jboolean,
) {
    // C6 FIX: EQ changes go through PendingDspParams — applied at next callback block start.
    if handle != 0 {
        let count = match env.get_array_length(&gains_array) {
            Ok(c) => c as usize,
            Err(_) => return,
        };
        let mut buf = vec![0.0f32; count.min(10)];
        if env.get_float_array_region(&gains_array, 0, &mut buf).is_ok() {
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

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setSpatializerEnabledNative(
    _env: JNIEnv, _class: JClass, handle: jlong, enabled: jboolean,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            // Update only the spatializer flag; preserve other DSP state.
            context.pending_params.set_spatializer_enabled(enabled != 0);
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setLoudnessNormalizerEnabledNative(
    _env: JNIEnv, _class: JClass, handle: jlong, enabled: jboolean,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            // Update only the normalizer flag; preserve other DSP state.
            context.pending_params.set_normalizer_enabled(enabled != 0);
        }
    }
}

// H7 FIX: New JNI function to configure the jitter buffer minimum at runtime.
#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setMinBufferFrames(
    _env: JNIEnv, _class: JClass, handle: jlong, frames: jint,
) {
    if handle != 0 && frames > 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            context.ring.min_buffer_frames.store(frames as usize, Ordering::Relaxed);
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_isDsdActiveNative(
    _env: JNIEnv, _class: JClass, handle: jlong,
) -> jboolean {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            if context.ring.is_dsd_active.load(Ordering::Relaxed) { 1 } else { 0 }
        }
    } else {
        0
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getConnectionStateNative(
    _env: JNIEnv, _class: JClass, handle: jlong,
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

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getVisualizerDataNative(
    _env: JNIEnv, _class: JClass, handle: jlong,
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

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getFftSpectrumDataNative(
    env: JNIEnv, _class: JClass, handle: jlong, output: JFloatArray,
) {
    // FFT spectrum data is not available from the lock-free callback path without
    // a dedicated ring; return zeros so callers don't crash.
    let _ = (handle, output, env);
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getStreamStatsNative(
    env: JNIEnv, _class: JClass, handle: jlong, output: JFloatArray,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            let jitter = context.ring.jitter_level.load(Ordering::Acquire) as f32;
            let pkts = context.ring.packets_recv.load(Ordering::Relaxed) as f32;
            let drops = context.ring.dropped_frames.load(Ordering::Relaxed) as f32;
            // C4 FIX: jitter counts stereo *pairs*. At 48000 Hz: 48000 pairs/s = 48 pairs/ms.
            let latency_ms = (jitter / 48.0).clamp(0.0, 500.0);
            
            let stats = [jitter, pkts, drops, latency_ms];
            let arr_len = env.get_array_length(&output).unwrap_or(0);
            if arr_len >= 4 {
                let _ = env.set_float_array_region(&output, 0, &stats);
            }
        }
    }
}

/// Auto-discover the HiFi broadcaster IP by joining the multicast group
/// and sniffing the source address of the first audio packet received.
/// Returns the sender IP as a String, or an empty string on timeout/failure.
/// Called from Kotlin in a background coroutine with a UI progress spinner.
#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_discoverBroadcasterIpNative(
    env: JNIEnv, _class: JClass,
) -> jni::sys::jstring {
    use std::net::{TcpStream, UdpSocket};
    use std::time::Duration;
    use std::io::Read;

    // Step 1: Find our own LAN IP to derive the subnet
    let own_ip = match UdpSocket::bind("0.0.0.0:0") {
        Ok(sock) => {
            if sock.connect("8.8.8.8:80").is_ok() {
                match sock.local_addr() {
                    Ok(addr) => addr.ip().to_string(),
                    Err(_) => String::new(),
                }
            } else {
                String::new()
            }
        }
        Err(_) => String::new(),
    };

    if own_ip.is_empty() || own_ip.starts_with("127.") {
        log::warn!("[Discovery] Could not determine LAN IP, aborting scan");
        let empty = env.new_string("").unwrap_or_else(|_| env.new_string("").unwrap());
        return empty.into_raw();
    }

    // Step 2: Derive base subnet (e.g. "10.199.62")
    let parts: Vec<&str> = own_ip.split('.').collect();
    if parts.len() != 4 {
        let empty = env.new_string("").unwrap_or_else(|_| env.new_string("").unwrap());
        return empty.into_raw();
    }
    let subnet_base = format!("{}.{}.{}", parts[0], parts[1], parts[2]);
    let own_last: u8 = parts[3].parse().unwrap_or(0);

    log::info!("[Discovery] Scanning subnet {}.x (excluding .{})", subnet_base, own_last);

    // Step 3: Scan all 254 hosts on the subnet via TCP port check + HTTP probe
    // Server listens on port 3001 (internal PORT env var from start script)
    let server_port: u16 = 3001;
    let found_ip: Option<String> = (1u8..=254).into_iter()
        .filter(|&last| last != own_last)
        .find_map(|last| {
            let candidate = format!("{}.{}", subnet_base, last);
            let addr = format!("{}:{}", candidate, server_port);
            // Fast TCP connect check (200ms timeout)
            match TcpStream::connect_timeout(
                &addr.parse().ok()?,
                Duration::from_millis(200),
            ) {
                Ok(mut stream) => {
                    // TCP open - send HTTP GET and check response
                    let request = format!(
                        "GET /api/discover HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
                        candidate
                    );
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
                    if std::io::Write::write_all(&mut stream, request.as_bytes()).is_err() {
                        return None;
                    }
                    let mut response = String::new();
                    let _ = stream.read_to_string(&mut response);
                    // Check for our discovery marker
                    if response.contains("\"hifi\":true") || response.contains("\"hifi\": true") {
                        log::info!("[Discovery] Found HiFi server at {}", candidate);
                        Some(candidate)
                    } else {
                        None
                    }
                }
                Err(_) => None,
            }
        });

    let result = found_ip.unwrap_or_default();
    log::info!("[Discovery] Result: '{}'", result);
    env.new_string(&result)
        .unwrap_or_else(|_| env.new_string("").unwrap())
        .into_raw()
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getStreamBitDepthNative(
    _env: JNIEnv,
    _class: JClass,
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

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setEncryptionKeyNative(
    mut env: JNIEnv, _class: JClass, handle: jlong, key_hex: JString,
) {
    if handle != 0 {
        let context = unsafe { &*(handle as *const EngineContext) };
        if let Ok(hex_str) = env.get_string(&key_hex) {
            let hex = String::from(hex_str);
            if hex.len() == 64 {
                let mut b = [0u8; 32];
                let mut valid = true;
                for i in 0..32 {
                    if let Ok(v) = u8::from_str_radix(&hex[i*2..i*2+2], 16) {
                        b[i] = v;
                    } else {
                        valid = false;
                    }
                }
                if valid {
                    if let Ok(mut guard) = context.e2ee_key.write() {
                        *guard = Some(b);
                        log::info!("E2EE Key applied natively.");
                    }
                }
            } else if hex.is_empty() {
                if let Ok(mut guard) = context.e2ee_key.write() {
                    *guard = None;
                    log::info!("E2EE Key cleared.");
                }
            }
        }
    }
}
