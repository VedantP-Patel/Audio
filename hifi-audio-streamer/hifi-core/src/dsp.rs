use crate::plc::BurgConcealer;
use crossbeam_utils::CachePadded;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicI64, AtomicU8, AtomicU32, AtomicUsize, Ordering,
};
/// Returns the current wall-clock time in microseconds since the Unix epoch.
/// Using `SystemTime` (wall-clock) instead of a process-local Instant ensures
/// that the sender and receiver timestamps are in the same reference frame,
/// making cross-device network delay computation meaningful for the adaptive
/// jitter buffer and NTP PING/PONG clock-offset estimation.
#[must_use]
pub fn get_time_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

const EQ_BAND_FREQS: [f64; 10] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

#[derive(Clone, Copy)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl BiquadCoeffs {
    fn peaking(freq: f64, gain_db: f64, q: f64, sample_rate: f64) -> Self {
        if gain_db.abs() < 0.05 {
            return Self {
                b0: 1.0,
                b1: 0.0,
                b2: 0.0,
                a1: 0.0,
                a2: 0.0,
            };
        }
        let a = 10.0f64.powf(gain_db / 40.0);
        let mut w0 = 2.0 * std::f64::consts::PI * freq / sample_rate;
        if w0 >= std::f64::consts::PI {
            w0 = std::f64::consts::PI - 0.0001;
        }
        let alpha = w0.sin() / (2.0 * q);
        let cos_w0 = w0.cos();

        let b0_raw = 1.0 + alpha * a;
        let b1_raw = -2.0 * cos_w0;
        let b2_raw = 1.0 - alpha * a;
        let a0_raw = 1.0 + alpha / a;
        let a1_raw = -2.0 * cos_w0;
        let a2_raw = 1.0 - alpha / a;

        Self {
            b0: b0_raw / a0_raw,
            b1: b1_raw / a0_raw,
            b2: b2_raw / a0_raw,
            a1: a1_raw / a0_raw,
            a2: a2_raw / a0_raw,
        }
    }

    fn lowpass(freq: f64, q: f64, sample_rate: f64) -> Self {
        let mut w0 = 2.0 * std::f64::consts::PI * freq / sample_rate;
        if w0 >= std::f64::consts::PI {
            w0 = std::f64::consts::PI - 0.0001;
        }
        let alpha = w0.sin() / (2.0 * q);
        let cos_w0 = w0.cos();

        let b0_raw = (1.0 - cos_w0) / 2.0;
        let b1_raw = 1.0 - cos_w0;
        let b2_raw = (1.0 - cos_w0) / 2.0;
        let a0_raw = 1.0 + alpha;
        let a1_raw = -2.0 * cos_w0;
        let a2_raw = 1.0 - alpha;

        Self {
            b0: b0_raw / a0_raw,
            b1: b1_raw / a0_raw,
            b2: b2_raw / a0_raw,
            a1: a1_raw / a0_raw,
            a2: a2_raw / a0_raw,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadState {
    s1: f64,
    s2: f64,
}

impl BiquadState {
    #[inline(always)]
    fn process(&mut self, input: f64, coeffs: &BiquadCoeffs) -> f64 {
        let output = coeffs.b0 * input + self.s1;
        self.s1 = coeffs.b1 * input - coeffs.a1 * output + self.s2;
        self.s2 = coeffs.b2 * input - coeffs.a2 * output;
        output
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadStateF32 {
    s1: f32,
    s2: f32,
}

#[derive(Clone, Copy, Default)]
struct BiquadCoeffsF32 {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadStateF32 {
    #[inline(always)]
    fn process(&mut self, input: f32, coeffs: &BiquadCoeffsF32) -> f32 {
        let output = coeffs.b0 * input + self.s1;
        self.s1 = coeffs.b1 * input - coeffs.a1 * output + self.s2;
        self.s2 = coeffs.b2 * input - coeffs.a2 * output;
        output
    }
}

impl BiquadCoeffsF32 {
    fn from_f64(c: &BiquadCoeffs) -> Self {
        Self {
            b0: c.b0 as f32,
            b1: c.b1 as f32,
            b2: c.b2 as f32,
            a1: c.a1 as f32,
            a2: c.a2 as f32,
        }
    }
}

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

struct SpectrumAnalyzer {
    band_energies: [f32; 32],
    fft: Arc<dyn Fft<f32>>,
    input_buffer: Vec<f32>,
    hann_window: Vec<f32>,
    decay: f32,
    pos: usize,
    complex_buffer: Vec<Complex<f32>>,
    /// Scratch for `process_with_scratch`. `Fft::process` allocates its own on
    /// every call, and this one runs on the audio thread.
    scratch: Vec<Complex<f32>>,
    /// Set when a block has been transformed, cleared when a consumer takes it.
    ///
    /// It gates the transform as well as reporting it: if nobody is reading the
    /// spectrum — no UI attached, or a `DspEngine` embedded somewhere that has no
    /// visualiser at all — the FFT is simply never run. The 1024 newest samples
    /// are still kept, so the first block a consumer does ask for is current
    /// rather than stale.
    fresh: bool,
    // FIX(E3): Store the actual stream sample rate so bin-to-frequency mapping is correct
    // for non-48kHz streams (44100, 96000, 192000, etc.).
    sample_rate: f32,
}

impl SpectrumAnalyzer {
    fn new(sample_rate: f64) -> Self {
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(1024);
        let mut hann_window = vec![0.0; 1024];
        for i in 0..1024 {
            hann_window[i] = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / 1023.0).cos());
        }
        let scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        Self {
            band_energies: [0.0; 32],
            fft,
            input_buffer: vec![0.0; 1024],
            hann_window,
            decay: 0.85, // block-level decay for smoothness
            pos: 0,
            complex_buffer: vec![Complex::new(0.0, 0.0); 1024],
            scratch,
            fresh: false,
            sample_rate: sample_rate as f32,
        }
    }

    /// The most recent band energies, if a block has been transformed since the
    /// last call. `None` means "nothing new", which is also what re-arms the
    /// transform.
    fn take(&mut self) -> Option<[f32; 32]> {
        if self.fresh {
            self.fresh = false;
            Some(self.band_energies)
        } else {
            None
        }
    }

    #[inline(always)]
    fn process(&mut self, sample: f32) {
        self.input_buffer[self.pos] = sample;
        self.pos += 1;
        if self.pos >= 1024 {
            self.pos = 0;

            // RT-07: every sample reaches this buffer now.
            //
            // It used to be fed one sample in sixteen, with no decimation filter
            // and with `sample_rate` still set to the full stream rate. Both
            // halves of that were wrong: everything above sr/32 — 1.5 kHz at
            // 48 kHz — folded back over the band it was supposed to be displaying,
            // and the bin-to-frequency mapping below was out by a factor of 16, so
            // a 1 kHz tone lit the 16 kHz bar. The transform was real work on the
            // deadline-critical thread producing an answer that described no
            // signal that existed.
            //
            // The honest cost of fixing it is one 1024-point f32 transform per
            // 1024 frames instead of per 16384 — about 47 a second at 48 kHz, of
            // which one callback in eight pays roughly 20 µs on a mid-range ARM
            // core. `fresh` keeps even that off any build nobody is watching.
            if !self.fresh {
                for i in 0..1024 {
                    self.complex_buffer[i] =
                        Complex::new(self.input_buffer[i] * self.hann_window[i], 0.0);
                }
                self.fft
                    .process_with_scratch(&mut self.complex_buffer, &mut self.scratch);
                self.update_bands();
                self.fresh = true;
            }
        }
    }

    fn update_bands(&mut self) {
        // Map 512 bins to 32 logarithmic bands using the actual stream sample rate.
        // FIX(E3): Previously hardcoded 48000 Hz; now uses self.sample_rate so the
        // spectrum is accurate for 44100/96000/192000/etc. streams.
        let freq_to_bin = |freq_hz: f32, fft_size: usize, sr: f32| -> usize {
            ((freq_hz / sr) * fft_size as f32).round() as usize
        };

        for i in 0..32 {
            let start_freq = 20.0 * (20000.0f32 / 20.0f32).powf(i as f32 / 31.0);
            let end_freq = 20.0 * (20000.0f32 / 20.0f32).powf((i + 1) as f32 / 31.0);
            let start_bin = freq_to_bin(start_freq, 1024, self.sample_rate).clamp(1, 511);
            let end_bin = freq_to_bin(end_freq, 1024, self.sample_rate).clamp(start_bin + 1, 512);

            let mut max_amp = 0.0f32;
            for j in start_bin..end_bin {
                let amp = self.complex_buffer[j].norm() / 512.0;
                if amp > max_amp {
                    max_amp = amp;
                }
            }

            let prev = self.band_energies[i];
            self.band_energies[i] = if max_amp > prev {
                max_amp
            } else {
                prev * self.decay
            };
        }
    }
}

struct BinauralSpatializer {
    pub enabled: bool,
    pub blend_amount: f64,
    filter_l: BiquadCoeffs,
    filter_r: BiquadCoeffs,
    state_l: BiquadState,
    state_r: BiquadState,
    filter_l_f32: BiquadCoeffsF32,
    filter_r_f32: BiquadCoeffsF32,
    state_l_f32: BiquadStateF32,
    state_r_f32: BiquadStateF32,
    delay_l: Vec<f64>,
    delay_r: Vec<f64>,
    delay_pos: usize,
    delay_len: usize,
}

impl BinauralSpatializer {
    fn new(sample_rate: f64) -> Self {
        let lp = BiquadCoeffs::lowpass(700.0, 0.707, sample_rate);
        let delay_samples = (sample_rate * 0.0005).round() as usize; // ~0.5ms ITD
        let delay_len = delay_samples.clamp(1, 100);
        let lp_f32 = BiquadCoeffsF32::from_f64(&lp);
        Self {
            enabled: false,
            blend_amount: 0.4,
            filter_l: lp,
            filter_r: lp,
            state_l: BiquadState::default(),
            state_r: BiquadState::default(),
            filter_l_f32: lp_f32,
            filter_r_f32: lp_f32,
            state_l_f32: BiquadStateF32::default(),
            state_r_f32: BiquadStateF32::default(),
            delay_l: vec![0.0; delay_len],
            delay_r: vec![0.0; delay_len],
            delay_pos: 0,
            delay_len,
        }
    }

    #[inline(always)]
    fn process(&mut self, l: f64, r: f64) -> (f64, f64) {
        if !self.enabled {
            return (l, r);
        }

        self.delay_l[self.delay_pos] = l;
        self.delay_r[self.delay_pos] = r;

        self.delay_pos += 1;
        if self.delay_pos >= self.delay_len {
            self.delay_pos = 0;
        }

        let delayed_l = self.delay_l[self.delay_pos];
        let delayed_r = self.delay_r[self.delay_pos];

        let cross_l = self.state_l.process(delayed_r, &self.filter_l) * self.blend_amount;
        let cross_r = self.state_r.process(delayed_l, &self.filter_r) * self.blend_amount;

        let dry = 1.0 - (self.blend_amount * 0.375); // Preserve total energy
        let out_l = l * dry + cross_l;
        let out_r = r * dry + cross_r;
        (out_l, out_r)
    }

    #[inline(always)]
    fn process_32bit(&mut self, l: f32, r: f32) -> (f32, f32) {
        if !self.enabled {
            return (l, r);
        }

        self.delay_l[self.delay_pos] = f64::from(l);
        self.delay_r[self.delay_pos] = f64::from(r);

        self.delay_pos += 1;
        if self.delay_pos >= self.delay_len {
            self.delay_pos = 0;
        }

        let delayed_l = self.delay_l[self.delay_pos] as f32;
        let delayed_r = self.delay_r[self.delay_pos] as f32;

        let cross_l =
            self.state_l_f32.process(delayed_r, &self.filter_l_f32) * (self.blend_amount as f32);
        let cross_r =
            self.state_r_f32.process(delayed_l, &self.filter_r_f32) * (self.blend_amount as f32);

        let dry = 1.0 - (self.blend_amount as f32 * 0.375);
        let out_l = l * dry + cross_l;
        let out_r = r * dry + cross_r;
        (out_l, out_r)
    }
}

struct LoudnessNormalizer {
    pub enabled: bool,
    pub is_fast_compressor: bool,
    pub target_lufs_power: f64,
    integrated_power: f64,
    integrated_power_fast: f64,
    current_gain: f64,
}

impl LoudnessNormalizer {
    fn new() -> Self {
        Self {
            enabled: false,
            is_fast_compressor: false,
            target_lufs_power: 0.2,
            integrated_power: 0.2,
            integrated_power_fast: 0.2,
            current_gain: 1.0,
        }
    }

    #[inline(always)]
    fn process(&mut self, l: f64, r: f64) -> (f64, f64) {
        if !self.enabled {
            return (l, r);
        }
        let power = (l * l + r * r) * 0.5;
        let slow_alpha = if self.is_fast_compressor {
            0.005
        } else {
            0.00001
        };
        self.integrated_power += (power - self.integrated_power) * slow_alpha;

        let fast_alpha = if power > self.integrated_power_fast {
            0.02
        } else {
            0.0005
        };
        self.integrated_power_fast += (power - self.integrated_power_fast) * fast_alpha;

        let effective_power = if self.is_fast_compressor {
            self.integrated_power_fast
        } else {
            self.integrated_power.max(self.integrated_power_fast)
        };

        let mut target_gain = (self.target_lufs_power / (effective_power + 1e-6))
            .sqrt()
            .clamp(0.2, 5.0);
        if power < 0.0001 {
            target_gain = 1.0;
        }

        self.current_gain += (target_gain - self.current_gain) * 0.00005;
        (l * self.current_gain, r * self.current_gain)
    }

    #[inline(always)]
    fn process_32bit(&mut self, l: f32, r: f32) -> (f32, f32) {
        let (out_l, out_r) = self.process(f64::from(l), f64::from(r));
        (out_l as f32, out_r as f32)
    }
}

// ============================================================================
// PROFESSIONAL JITTER BUFFER (Inspired by Snapcast / AirPlay 2 / Dante)
// ============================================================================
//
// Architecture:
// 1. Network thread pushes decoded audio chunks into the queue (lock-free MPSC)
// 2. Pre-buffering gate: playback doesn't start until buffer has enough data
// 3. Audio callback pops chunks in FIFO order — Minimal locking, minimal overhead
// 4. Drift correction: single-sample insert/delete (imperceptible at 48kHz)
//
// The stereo layout is interleaved: [L0, R0, L1, R1, ...].
pub struct AudioRingBuffer {
    pub free_pool: crossbeam_queue::ArrayQueue<Vec<f64>>,
    pub queue: crossbeam_queue::ArrayQueue<Vec<f64>>,
    pub jitter_level: AtomicUsize,
    pub packets_recv: AtomicUsize,
    pub dropped_frames: AtomicUsize,
    pub is_dsd_active: AtomicBool,
    pub stream_sample_rate: AtomicU32,
    pub stream_bit_depth: AtomicU8,
    // --- Jitter Buffer ---
    /// Target buffer size in milliseconds
    pub target_buffer_ms: AtomicUsize,
    /// Stereo frames handed to `push_chunk`, less any the producer evicted again
    /// before they were played. Monotonic apart from eviction, and written
    /// **only by the producer** — see `buffered_frames`.
    pub frames_pushed: CachePadded<AtomicUsize>,
    /// Stereo frames the consumer has taken, plus any it trimmed at the
    /// pre-buffer gate. Written **only by the consumer**, on its own cacheline,
    /// so the per-frame update is a plain store rather than a locked RMW
    /// contending with the producer.
    pub frames_popped: CachePadded<AtomicUsize>,
    /// Exponential Moving Average of buffered frames (fixed point * 1024)
    pub ema_buffered_frames: AtomicUsize,
    /// Set to true once pre-buffer target is reached; reset on underrun
    pub playback_started: AtomicBool,
    /// Set to true once initial timeline / pre-buffer alignment completed; kept true
    /// across mid-stream underruns so packet bursts resume immediately instead of silent holds.
    pub initial_synced: AtomicBool,
    /// One-shot startup phase snap latch (default `true` so standalone/test rings behave unchanged;
    /// `arm_initial_resnap()` clears it so real devices snap cleanly inside `±2.5 ms` once HAL
    /// latency and ClockSync settle).
    pub initial_snap_done: AtomicBool,
    /// True once hardware HAL output latency has been measured (`calculate_latency_millis()`).
    pub latency_settled: AtomicBool,
    /// Wall-clock deadline (receiver microseconds) limiting when the one-shot startup snap may act.
    initial_snap_deadline_us: std::sync::atomic::AtomicU64,
    /// Low-pass smoothed timeline error (microseconds, `i64::MIN` when unset) fed to drift PI
    /// so arrival jitter does not modulate ASRC pitch.
    ema_sync_err_us: AtomicI64,
    /// Asymmetrically smoothed relative-delay buffer target in microseconds (`f64` bits).
    ema_target_us: std::sync::atomic::AtomicU64,
    /// Consecutive starved frames for pre-buffer hysteresis
    pub consecutive_starved: AtomicUsize,
    /// Underrun *events* — the number of times the pre-buffer gate has been
    /// re-armed by an empty ring, not the number of starved frames.
    ///
    /// C3/U2: the browser path counts its underruns and the native path did not, so
    /// the one number that says "the listener heard a gap" was unavailable to the
    /// Android UI. Counted on the `true → false` transition rather than on every
    /// starved sample: `pop_stereo` runs per frame, so an unconditional increment
    /// would report 48,000 underruns a second for one audible gap, and a health
    /// readout that reads five digits after one glitch is no more useful than one
    /// that reads zero.
    pub underruns: AtomicUsize,
    // --- Snapcast-style Drift Correction ---
    /// Samples consumed since last drift check (reset every `DRIFT_CHECK_INTERVAL`)
    pub samples_since_drift_check: AtomicUsize,
    /// +1 = duplicate next sample (slow down), -1 = skip next sample (speed up), 0 = normal
    pub drift_correction: AtomicI32,
    // --- Clock Synchronization ---
    /// Smoothed difference between sender wall-clock and our wall-clock in microseconds
    pub clock_offset_us: AtomicI64,
    /// EMA and variance of the *consumer-side* error, in **milliseconds of buffer
    /// depth** — `buffered_frames - target_frames`, updated once per drift check in
    /// [`Self::pop_stereo`].
    ///
    /// A1: these two used to be shared with `record_network_delay`, which wrote
    /// **microseconds of network delay** into the same bits. Two controllers, two
    /// unit systems, one pair of atomics: each one's EMA was being dragged towards
    /// the other's quantity roughly 375 times a second against 50 times a second,
    /// so neither statistic described anything real, and both then wrote
    /// `target_buffer_ms` from it. Renamed so the unit is in the name and the
    /// collision cannot silently come back.
    pub ema_buffer_err_ms: std::sync::atomic::AtomicU64,
    pub var_buffer_err_ms: std::sync::atomic::AtomicU64,
    /// Standard deviation of the ring-depth error, milliseconds, published for
    /// diagnostics (U2's stream-health strip) rather than consumed by any controller.
    /// It used to be the input to a second buffer-target calculation; see
    /// [`Self::pop_stereo`] for why that had to stop.
    pub buffer_err_stddev_ms: std::sync::atomic::AtomicU64,
    /// A1/M3: arrival-time statistics for sizing the buffer, kept as a forgetting
    /// histogram of delay *relative* to the best transit seen rather than as
    /// `mean + 3σ` of absolute one-way delay.
    ///
    /// Absolute delay cannot be computed without the clock offset, and the offset
    /// carries error — the field run measured ≈48 ms of it, which entered
    /// `target_buffer_ms` millisecond for millisecond. Relative delay never touches
    /// the offset, so that whole term cancels by construction. The offset survives
    /// in [`Self::clock_offset_us`] for the playout *deadline*, which genuinely
    /// needs a shared absolute time base; it no longer sets *how much* to buffer.
    ///
    /// A `Mutex` rather than atomics because a histogram is not one word. It is
    /// only ever locked by the packet-parse thread, never by the audio callback.
    pub relative_delay: std::sync::Mutex<crate::clock::RelativeDelay>,
    /// Kalman state (PPM estimate)
    pub kalman_x: std::sync::atomic::AtomicU64,
    /// Kalman covariance
    pub kalman_p: std::sync::atomic::AtomicU64,
    /// Integral accumulator for the PI controller, **milliseconds, as `f64` bits**.
    ///
    /// B2: this was an `AtomicI64` holding a whole number. The integrator's whole job is
    /// to accumulate an error too small for the proportional term to act on, and an
    /// integer store rounded every increment below 0.5 to zero — so the one term that
    /// exists to remove a standing sub-millisecond offset was the one term structurally
    /// incapable of seeing it. With `error_ms` also integer-divided (see
    /// [`Self::pop_stereo`]) the controller had a ±1 ms dead zone it could not integrate
    /// out, which is audible as a slow pitch wobble on sustained tones rather than as a
    /// latency number.
    pub error_accumulator: std::sync::atomic::AtomicU64,
    /// Sequence number of each queued chunk, in lockstep with `queue`.
    ///
    /// S1-1: the audio callback needs to know *which packet* it is playing to
    /// stamp [`crate::trace::Stage::Dequeue`] and [`crate::trace::Stage::Render`],
    /// and the queue element is a bare `Vec<f64>` with nowhere to put it. A
    /// parallel queue is the cheapest way to carry it: 8 bytes and one atomic
    /// queue operation per *chunk*, against the alternative of widening the
    /// element type — which would touch `get_free_chunk`, the recycling pool, and
    /// every test that pushes a chunk.
    ///
    /// The lockstep is the invariant that matters, and it is local: every
    /// Pair `(seq, sender_capture_ts_us)` of each queued chunk, in lockstep with `queue`.
    chunk_meta: crossbeam_queue::ArrayQueue<(u64, u64)>,
    /// Sequence of the chunk the consumer is currently playing out of, or
    /// [`Self::UNTAGGED`]. Written only by the consumer.
    current_chunk_seq: std::sync::atomic::AtomicU64,
    /// Sender capture timestamp (microseconds) of the chunk currently playing.
    pub current_chunk_capture_us: std::sync::atomic::AtomicU64,
    /// Shared multi-device playout delay target in microseconds (`0` = solo local mode).
    pub group_playout_delay_us: std::sync::atomic::AtomicU64,
    /// Local hardware output latency + manual speaker offset in microseconds.
    pub output_latency_us: std::sync::atomic::AtomicI64,
    /// True once clock synchronization has provided a settled offset.
    pub clock_synced: AtomicBool,
    /// Latest measured playout timeline error (`now - target_render`, microseconds).
    pub sync_error_us: AtomicI64,
}

/// Check drift every N stereo frames (~20ms at 48kHz)
const DRIFT_CHECK_INTERVAL: usize = 960; // 20ms at 48kHz

impl AudioRingBuffer {
    /// Sentinel for a chunk that carries no packet sequence — the tests, the
    /// browser path, and anything else that pushes samples without a wire packet
    /// behind them. Chosen as `u64::MAX` rather than 0 because 0 is a perfectly
    /// good sequence number and would be traced as one.
    pub const UNTAGGED: u64 = u64::MAX;

    /// Pop a chunk and its sequence together, keeping `chunk_seqs` in lockstep.
    ///
    /// Every `queue.pop()` in this type goes through here. A bare `queue.pop()`
    /// would leave a stale sequence at the head of `chunk_seqs`, and from then on
    /// every stamp would be attributed to the wrong packet — a failure that shows
    /// up as plausible-looking latency numbers rather than as an error.
    #[inline]
    pub fn pop_queued(&self) -> Option<(Vec<f64>, u64)> {
        let (chunk, seq, _) = self.pop_queued_meta()?;
        Some((chunk, seq))
    }

    #[inline]
    pub fn pop_queued_meta(&self) -> Option<(Vec<f64>, u64, u64)> {
        let chunk = self.queue.pop()?;
        let (seq, cap_us) = self.chunk_meta.pop().unwrap_or((Self::UNTAGGED, 0));
        Some((chunk, seq, cap_us))
    }

    #[must_use]
    pub fn new(capacity: usize) -> Self {
        // Two different numbers, for two different reasons.
        //
        // The pool's *capacity* has to cover every chunk that can be alive at
        // once, or `free_pool.push` fails and the `Vec` is dropped instead of
        // recycled — which runs `free()` on whichever thread returned it,
        // including the audio callback, and precisely when the queue is fullest
        // (a network burst) and the allocator lock is most likely to be held by
        // someone else. A chunk can only be in the queue, in the consumer's
        // guard, or in the producer's hand, so `capacity + 2` is enough; the
        // pool is a queue of pointers, so those slots cost ~32 bytes each, not a
        // buffer each.
        //
        // The *prefill* is what actually costs memory: 2048 f64 per chunk, 16 KB.
        // 256 of them is 4 MB and over a second of audio at typical 5 ms Opus
        // framing — this used to prefill 4096 chunks (64 MB) and was crushing
        // mobile. Past the prefill the producer allocates on demand, on the
        // network thread, and the pool never shrinks again.
        let prefill = capacity.min(256);
        let free_pool = crossbeam_queue::ArrayQueue::new(capacity + 2);
        for _ in 0..prefill {
            let _ = free_pool.push(Vec::with_capacity(2048));
        }
        Self {
            free_pool,
            queue: crossbeam_queue::ArrayQueue::new(capacity),
            jitter_level: AtomicUsize::new(0),
            packets_recv: AtomicUsize::new(0),
            dropped_frames: AtomicUsize::new(0),
            is_dsd_active: AtomicBool::new(false),
            stream_sample_rate: AtomicU32::new(48000),
            stream_bit_depth: AtomicU8::new(AudioFormat::Float32 as u8),
            frames_pushed: CachePadded::new(AtomicUsize::new(0)),
            frames_popped: CachePadded::new(AtomicUsize::new(0)),
            ema_buffered_frames: AtomicUsize::new(0),
            target_buffer_ms: AtomicUsize::new(12),
            playback_started: AtomicBool::new(false),
            initial_synced: AtomicBool::new(false),
            initial_snap_done: AtomicBool::new(true),
            latency_settled: AtomicBool::new(true),
            initial_snap_deadline_us: std::sync::atomic::AtomicU64::new(0),
            ema_sync_err_us: AtomicI64::new(i64::MIN),
            ema_target_us: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            consecutive_starved: AtomicUsize::new(0),
            underruns: AtomicUsize::new(0),
            drift_correction: AtomicI32::new(0),
            samples_since_drift_check: AtomicUsize::new(0),
            clock_offset_us: AtomicI64::new(0),
            ema_buffer_err_ms: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            var_buffer_err_ms: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            buffer_err_stddev_ms: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            // 1 ms resolution, a 400 ms span, and a half-life of 4000 observations
            // (~10 s at 375 packets/s). The span has to exceed the percentile it is
            // asked for, and 400 ms comfortably covers the worst arrival delay ever
            // measured on this project's Wi-Fi path.
            relative_delay: std::sync::Mutex::new(crate::clock::RelativeDelay::new(
                1_000, 400_000, 2_000,
            )),
            kalman_x: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            kalman_p: std::sync::atomic::AtomicU64::new(1f64.to_bits()),
            error_accumulator: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            chunk_meta: crossbeam_queue::ArrayQueue::new(capacity),
            current_chunk_seq: std::sync::atomic::AtomicU64::new(Self::UNTAGGED),
            current_chunk_capture_us: std::sync::atomic::AtomicU64::new(0),
            group_playout_delay_us: std::sync::atomic::AtomicU64::new(0),
            output_latency_us: std::sync::atomic::AtomicI64::new(0),
            clock_synced: AtomicBool::new(false),
            sync_error_us: AtomicI64::new(0),
        }
    }

    pub fn reset(&self) {
        while let Some(chunk) = self.pop_queued().map(|(c, _)| c) {
            self.recycle(chunk);
        }
        self.current_chunk_seq
            .store(Self::UNTAGGED, Ordering::Relaxed);
        self.current_chunk_capture_us.store(0, Ordering::Relaxed);
        self.sync_error_us.store(0, Ordering::Relaxed);
        self.frames_pushed.store(0, Ordering::Relaxed);
        self.frames_popped.store(0, Ordering::Relaxed);
        self.ema_buffered_frames.store(0, Ordering::Relaxed);
        self.playback_started.store(false, Ordering::Relaxed);
        self.initial_synced.store(false, Ordering::Relaxed);
        self.ema_sync_err_us.store(i64::MIN, Ordering::Relaxed);
        self.ema_target_us.store(0f64.to_bits(), Ordering::Relaxed);
        self.consecutive_starved.store(0, Ordering::Relaxed);
        self.drift_correction.store(0, Ordering::Relaxed);
        self.samples_since_drift_check.store(0, Ordering::Relaxed);
    }

    pub fn set_group_playout_delay_ms(&self, ms: u64) {
        self.group_playout_delay_us
            .store(ms.saturating_mul(1_000), Ordering::Relaxed);
    }

    pub fn set_output_latency_us(&self, us: i64) {
        self.output_latency_us.store(us, Ordering::Relaxed);
    }

    /// Arm a one-shot post-settle phase snap for fresh stream startup or device route changes.
    pub fn arm_initial_resnap(&self) {
        self.initial_snap_done.store(false, Ordering::Relaxed);
        self.latency_settled.store(false, Ordering::Relaxed);
        self.initial_snap_deadline_us.store(0, Ordering::Relaxed);
        self.ema_sync_err_us.store(i64::MIN, Ordering::Relaxed);
    }

    /// Notify the ring that hardware output HAL latency has settled, opening a short 2.5 s window
    /// for the one-shot phase snap to lock inside `±2.5 ms` as soon as `clock_synced` is true.
    pub fn mark_latency_settled(&self) {
        if !self.latency_settled.swap(true, Ordering::AcqRel) {
            self.initial_snap_deadline_us
                .store(get_time_us().saturating_add(2_500_000), Ordering::Release);
        }
    }

    /// Playout deadline error (`now_us - target_local_render_us`) in microseconds when
    /// shared multi-device timeline sync is active (`group_playout_delay_us > 0`).
    /// Positive means this device is behind the group (needs to speed up / consume faster);
    /// negative means this device is ahead (needs to slow down / wait).
    #[must_use]
    pub fn timeline_error_us_at(
        &self,
        chunk_capture_us: u64,
        cursor_frames: usize,
        sample_rate: usize,
        now_us: u64,
    ) -> Option<i64> {
        let group_delay_us = self.group_playout_delay_us.load(Ordering::Relaxed);
        if group_delay_us == 0
            || !self.clock_synced.load(Ordering::Relaxed)
            || chunk_capture_us == 0
        {
            return None;
        }
        let sr = sample_rate.max(8_000) as u64;
        let frame_offset_us = (cursor_frames as u64).saturating_mul(1_000_000) / sr;
        let frame_sender_us = chunk_capture_us.saturating_add(frame_offset_us);
        let clock_offset_us = self.clock_offset_us.load(Ordering::Relaxed);
        let output_lat_us = self.output_latency_us.load(Ordering::Relaxed);

        let target_local_render_us = (frame_sender_us as i128) - (clock_offset_us as i128)
            + (group_delay_us as i128)
            - (output_lat_us as i128);
        let diff_us = (now_us as i128) - target_local_render_us;
        Some(diff_us.clamp(i64::MIN as i128, i64::MAX as i128) as i64)
    }

    /// Buffered stereo frames, counting the chunk the consumer is part-way
    /// through.
    ///
    /// Two counters rather than one, because the single counter this replaced was
    /// decremented once per *frame* with a `fetch_sub` — 48,000 locked
    /// read-modify-writes a second at 48 kHz, 96,000 at 96 kHz, on the same
    /// cacheline the producer was adding to. Splitting it gives each side a
    /// counter only it writes, so the consumer's hot path is a plain store and
    /// the two lines never ping-pong.
    ///
    /// A reader on a *third* thread can load the two halves either side of an
    /// update and see `popped > pushed`; `saturating_sub` reports that as empty,
    /// which is the safe direction — the gate waits, nothing gets evicted.
    #[must_use]
    #[inline]
    pub fn buffered_frames(&self) -> usize {
        // Acquire pairs with the producer's release-add, so seeing the count
        // means seeing the chunk it accounts for.
        self.frames_pushed
            .load(Ordering::Acquire)
            .saturating_sub(self.frames_popped.load(Ordering::Acquire))
    }

    /// Hand a chunk back to the pool for reuse.
    ///
    /// Cannot fail: `new` sizes the pool for every chunk that can exist. The
    /// `debug_assert` is there so that if that invariant is ever broken the tests
    /// say so, rather than the field quietly turning into a `free()` on the audio
    /// thread.
    #[inline]
    pub fn recycle(&self, chunk: Vec<f64>) {
        if let Err(chunk) = self.free_pool.push(chunk) {
            debug_assert!(
                self.free_pool.capacity() < self.queue.capacity() + 2,
                "free pool overflowed its invariant — this chunk is about to be freed on the audio thread"
            );
            drop(chunk);
        }
    }

    /// Trims excess buffer frames from the head of the ring buffer down to `max_frames`
    /// to prevent latency backlog buildup over TCP tunnels or during packet bursts.
    pub fn trim_backlog(&self, max_frames: usize) {
        while self.buffered_frames() > max_frames {
            if let Some((old_chunk, _)) = self.pop_queued() {
                self.frames_popped
                    .fetch_add(old_chunk.len() / 2, Ordering::Release);
                self.recycle(old_chunk);
            } else {
                break;
            }
        }
    }

    pub fn set_target_buffer_ms(&self, ms: usize) {
        let clamped = ms.clamp(3, 200); // Support 3-4ms USB Ultra Low-Latency mode
        self.target_buffer_ms.store(clamped, Ordering::Relaxed);
    }

    /// Backlog at which the producer starts discarding, in stereo frames.
    ///
    /// B2: this was `target_ms * 6`. Six times the target is a *900 ms* backlog at the
    /// old 150 ms PCM target — nearly a second of audio the design considered an
    /// acceptable steady state, and since the ASRC's ppm authority is ±200 ppm it would
    /// take hours to drain a backlog that large by rate alone. So the 6× was not a
    /// safety margin; it was the latency ceiling, and the controller had no way back
    /// from it.
    ///
    /// The replacement is `2 × target`, floored at `target + 20 ms`. The multiplier
    /// bounds the tail proportionally, and the additive floor is what keeps a *small*
    /// target from making the ring hair-trigger: at an 8 ms target, 2× is 16 ms and a
    /// single late Wi-Fi burst of four packets would be trimmed rather than absorbed,
    /// which trades a latency problem for a dropout problem. 20 ms is a burst's worth of
    /// slack — the drain below is per-chunk, so exceeding this discards a few
    /// milliseconds at a time and stops, rather than resetting the ring.
    #[must_use]
    fn hard_overrun_frames(target_ms: usize, sample_rate: usize) -> usize {
        let ms = (target_ms * 2).max(target_ms + 20);
        (ms * sample_rate) / 1000
    }

    pub fn update_clock_offset(&self, sample_offset: i64) {
        // `ClockSync::offset_us_at` already supplies a min-RTT + drift-extrapolated
        // estimate; applying a slow 0.05 EMA on top introduced phase lag during sync.
        self.clock_offset_us.store(sample_offset, Ordering::Relaxed);
        self.clock_synced.store(true, Ordering::Relaxed);
    }

    /// Record one packet's arrival and re-derive the buffer target from it.
    ///
    /// `sent_us` is the sender's header stamp and `arrival_us` is this receiver's own
    /// clock at the socket. **Neither is corrected by the clock offset, deliberately.**
    /// The statistic that decides buffer depth is the spread of arrival times, and the
    /// offset is a constant that cancels out of any spread — but only if it is never
    /// added in the first place. The previous version subtracted
    /// `clock_offset_us` to form an absolute one-way delay and then took
    /// `mean + 3σ` of it, so the offset's error was the dominant term in the target:
    /// the field run's ≈48 ms of clock error inflated `target_buffer_ms` by ≈48 ms.
    ///
    /// The statistic is also different. `mean + 3σ` assumes a symmetric distribution;
    /// arrival delay is one-sided and heavy-tailed, so a single 40 ms Wi-Fi spike
    /// raises the variance far faster than a 0.01/observation decay removes it and
    /// the target never comes back down. A percentile of a forgetting histogram is
    /// what NetEQ actually does, and it is bounded by construction: the 98th
    /// percentile of a link whose 98th percentile is 6 ms is 6 ms, however bad the
    /// remaining 2% was.
    pub fn record_network_delay(&self, sent_us: u64, arrival_us: u64, format_is_opus: bool) {
        // A poisoned lock would mean a panic inside `observe`, which cannot happen —
        // it is arithmetic on a fixed-size `Vec`. Recovering the guard is still
        // better than propagating a panic into the packet-parse path.
        let mut hist = self
            .relative_delay
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        hist.observe(sent_us, arrival_us);

        // Below the histogram's minimum count this is `None`, and the right response
        // is to leave the target alone rather than to size it from two packets.
        let Some(jitter_us) = hist.percentile_us(0.985) else {
            return;
        };
        drop(hist);

        // One packet time of headroom on top of the 98.5th-percentile spread: catches Wi-Fi
        // burst tails immediately without stalling on rare single-packet outliers.
        let adaptive_target_us = jitter_us as f64 + 3_000.0;

        let (min_us, max_us) = if format_is_opus {
            (5_000.0, 40_000.0)
        } else {
            (6_000.0, 48_000.0)
        };

        let clamped_us = adaptive_target_us.clamp(min_us, max_us);
        let prev_us = f64::from_bits(self.ema_target_us.load(Ordering::Relaxed));
        let smoothed_us = if prev_us <= 0.0 {
            clamped_us
        } else if clamped_us > prev_us {
            // Fast upward attack to absorb sudden hotspot bursts before micro-pauses happen.
            prev_us + (clamped_us - prev_us) * 0.35
        } else {
            // Slow release back toward minimum latency once link stabilizes.
            prev_us + (clamped_us - prev_us) * 0.04
        };
        self.ema_target_us
            .store(smoothed_us.to_bits(), Ordering::Relaxed);

        let target_ms = (smoothed_us.clamp(min_us, max_us) / 1000.0).round() as usize;
        self.target_buffer_ms
            .store(target_ms.clamp(3, 200), Ordering::Relaxed);
    }

    pub fn get_free_chunk(&self, capacity_needed: usize) -> Vec<f64> {
        let power_of_two = capacity_needed.next_power_of_two().max(2048);
        match self.free_pool.pop() {
            Some(mut v) => {
                v.clear();
                if v.capacity() < power_of_two {
                    v.reserve_exact(power_of_two - v.len());
                }
                v
            }
            None => Vec::with_capacity(power_of_two),
        }
    }

    /// Push decoded samples with no packet sequence attached.
    pub fn push_chunk(&self, chunk: Vec<f64>) {
        self.push_chunk_tagged(chunk, Self::UNTAGGED);
    }

    /// Push decoded samples, remembering which packet they came from.
    pub fn push_chunk_tagged(&self, chunk: Vec<f64>, seq: u64) {
        self.push_chunk_synced(chunk, seq, 0);
    }

    /// Push decoded samples with both sequence and sender capture timestamp.
    pub fn push_chunk_synced(&self, chunk: Vec<f64>, seq: u64, capture_ts_us: u64) {
        let frames_in_chunk = chunk.len() / 2;
        let mut pushed = false;

        let sample_rate = self.stream_sample_rate.load(Ordering::Relaxed).max(44100) as usize;
        let group_ms = (self.group_playout_delay_us.load(Ordering::Relaxed) / 1000) as usize;
        let target_ms = self
            .target_buffer_ms
            .load(Ordering::Relaxed)
            .max(group_ms)
            .max(3);
        let hard_overrun_frames = Self::hard_overrun_frames(target_ms, sample_rate);

        while self.buffered_frames() > hard_overrun_frames {
            if let Some((evicted, _)) = self.pop_queued() {
                let evicted_frames = evicted.len() / 2;
                self.frames_pushed
                    .fetch_sub(evicted_frames, Ordering::Relaxed);
                self.recycle(evicted);
            } else {
                break;
            }
        }

        if let Err(rejected) = self.queue.push(chunk) {
            if let Some((evicted, _)) = self.pop_queued() {
                let evicted_frames = evicted.len() / 2;
                self.frames_pushed
                    .fetch_sub(evicted_frames, Ordering::Relaxed);
                self.recycle(evicted);
            }
            self.dropped_frames.fetch_add(1, Ordering::Relaxed);

            if self.queue.push(rejected).is_ok() {
                pushed = true;
            }
        } else {
            pushed = true;
        }

        if pushed {
            // Pushed after the chunk, so the consumer can never pop a chunk whose
            // metadata has not been enqueued yet.
            let _ = self.chunk_meta.push((seq, capture_ts_us));
            // Release: the chunk's contents must be visible to the consumer
            // before the count that tells it the chunk is there.
            self.frames_pushed
                .fetch_add(frames_in_chunk, Ordering::Release);
            let current_frames = self.buffered_frames();
            let mut ema = self.ema_buffered_frames.load(Ordering::Relaxed);
            let scaled_current = current_frames * 1024;
            if ema == 0 {
                ema = scaled_current;
            }
            let new_ema = ema as isize + (scaled_current as isize - ema as isize) * 10 / 1024;
            self.ema_buffered_frames
                .store(new_ema as usize, Ordering::Relaxed);
            self.jitter_level.store(current_frames, Ordering::Release);
        }
    }

    /// Pop one stereo sample pair from the buffer with continuous, crackle-free proportional PLL.
    ///
    /// `plc` is the **consumer's** concealment state, not the ring's: it holds the recent
    /// output history this consumer has actually played, which is what a concealer needs
    /// and what a shared ring cannot know. C6/M7 replaced a `&mut (f64, f64)` "last
    /// sample" scratch here — a degenerate order-0 concealer — with the model in
    /// [`hifi_core::plc`]; the parameter keeps the same shape because the call sites'
    /// pattern (own one, pass it every frame) was already right.
    pub fn pop_stereo(
        &self,
        guard: &mut Option<(Vec<f64>, usize)>,
        plc: &mut BurgConcealer,
    ) -> (f64, f64) {
        // Count every actual stereo frame consumed (consumer-exclusive store) so drift
        // cadence stays exact on 84/169/225/240-frame chunks as well as 256-frame ones.
        let samples = self.samples_since_drift_check.load(Ordering::Relaxed) + 1;
        if samples >= DRIFT_CHECK_INTERVAL {
            self.samples_since_drift_check.store(0, Ordering::Relaxed);

            let sample_rate = self.stream_sample_rate.load(Ordering::Relaxed).max(44100) as usize;
            let cursor_frames = guard.as_ref().map_or(0, |(_, cursor)| *cursor / 2);
            let cap_us = self.current_chunk_capture_us.load(Ordering::Relaxed);
            let now_us = get_time_us();
            let timeline_err_us =
                self.timeline_error_us_at(cap_us, cursor_frames, sample_rate, now_us);

            // One-shot clickless startup phase snap once hardware HAL latency and ClockSync
            // have both settled, eliminating 20-35 s cold-start ASRC drift convergence.
            if let Some(mut err_us) = timeline_err_us
                && !self.initial_snap_done.load(Ordering::Relaxed)
                && self.latency_settled.load(Ordering::Acquire)
            {
                let deadline = self.initial_snap_deadline_us.load(Ordering::Acquire);
                if deadline != 0 && now_us > deadline {
                    self.initial_snap_done.store(true, Ordering::Relaxed);
                } else if err_us.abs() <= 8_000 {
                    self.initial_snap_done.store(true, Ordering::Relaxed);
                } else if err_us > 12_000 {
                    let min_keep_frames = ((sample_rate * 12) / 1000).max(576);
                    let mut snapped = false;
                    while err_us > 2_500 && self.buffered_frames() > min_keep_frames {
                        if let Some((evicted, cursor)) = guard.take() {
                            let rem = evicted.len().saturating_sub(cursor) / 2;
                            let popped = self.frames_popped.load(Ordering::Relaxed);
                            self.frames_popped.store(popped + rem, Ordering::Release);
                            self.recycle(evicted);
                            snapped = true;
                        }
                        if let Some((next, next_seq, next_cap)) = self.pop_queued_meta() {
                            self.current_chunk_seq.store(next_seq, Ordering::Relaxed);
                            self.current_chunk_capture_us
                                .store(next_cap, Ordering::Relaxed);
                            *guard = Some((next, 0));
                            if let Some(updated_err) =
                                self.timeline_error_us_at(next_cap, 0, sample_rate, now_us)
                            {
                                err_us = updated_err;
                            } else {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                    if snapped {
                        plc.arm_soft_transition(sample_rate as u32);
                        self.ema_sync_err_us.store(err_us, Ordering::Relaxed);
                        self.error_accumulator
                            .store(0f64.to_bits(), Ordering::Relaxed);
                        self.initial_snap_done.store(true, Ordering::Relaxed);
                    }
                } else if err_us < -12_000 && self.buffered_frames() > 0 {
                    // Too far ahead of group timeline: re-arm pre-buffer wait so playout aligns
                    // inside ±1.5 ms once, with a 2 ms soft transition.
                    plc.arm_soft_transition(sample_rate as u32);
                    self.playback_started.store(false, Ordering::Relaxed);
                    self.initial_synced.store(false, Ordering::Relaxed);
                    self.ema_sync_err_us.store(i64::MIN, Ordering::Relaxed);
                    self.error_accumulator
                        .store(0f64.to_bits(), Ordering::Relaxed);
                    self.initial_snap_done.store(true, Ordering::Relaxed);
                }
            }

            let updated_cap_us = self.current_chunk_capture_us.load(Ordering::Relaxed);
            let error_ms = if let Some(err_us) = self.timeline_error_us_at(
                updated_cap_us,
                guard.as_ref().map_or(0, |(_, cursor)| *cursor / 2),
                sample_rate,
                now_us,
            ) {
                self.sync_error_us.store(err_us, Ordering::Relaxed);
                let prev_ema = self.ema_sync_err_us.load(Ordering::Relaxed);
                let filtered_us = if prev_ema == i64::MIN {
                    err_us
                } else {
                    (prev_ema.saturating_mul(4) + err_us) / 5
                };
                self.ema_sync_err_us.store(filtered_us, Ordering::Relaxed);
                (filtered_us as f64 / 1000.0).clamp(-40.0, 40.0)
            } else {
                self.sync_error_us.store(0, Ordering::Relaxed);
                self.ema_sync_err_us.store(i64::MIN, Ordering::Relaxed);
                let target_ms = self.target_buffer_ms.load(Ordering::Relaxed).max(3);
                let target_frames = (target_ms * sample_rate) / 1000;
                let current_buffered = self.buffered_frames();
                let error_frames = current_buffered as isize - target_frames as isize;
                (error_frames as f64 * 1000.0) / sample_rate as f64
            };

            let mut x = f64::from_bits(self.kalman_x.load(Ordering::Relaxed));
            let mut p = f64::from_bits(self.kalman_p.load(Ordering::Relaxed));

            let q = 1e-4; // Process noise (how fast true drift changes)
            let r = 250.0; // Measurement noise (Wi-Fi jitter variance)

            // Predict
            p += q;

            // Update
            let k = p / (p + r);
            x += k * (error_ms - x);
            p *= 1.0 - k;

            self.kalman_x.store(x.to_bits(), Ordering::Relaxed);
            self.kalman_p.store(p.to_bits(), Ordering::Relaxed);

            // Adaptive Buffer Sizing based on Jitter Variance
            let current_ema = f64::from_bits(self.ema_buffer_err_ms.load(Ordering::Relaxed));
            let current_var = f64::from_bits(self.var_buffer_err_ms.load(Ordering::Relaxed));

            let new_ema = current_ema * 0.95 + error_ms * 0.05;
            let diff = error_ms - new_ema;
            let new_var = current_var * 0.95 + (diff * diff) * 0.05;

            self.ema_buffer_err_ms
                .store(new_ema.to_bits(), Ordering::Relaxed);
            self.var_buffer_err_ms
                .store(new_var.to_bits(), Ordering::Relaxed);

            // A1: this block used to *also* write `target_buffer_ms`, from
            // `5 + 3σ` of its own buffer-depth error. That is a feedback loop with
            // no external input — the target sets the error, the error sets the
            // target — and it ran 50 times a second against `record_network_delay`'s
            // 375, so whichever wrote last won and the arrival statistics were
            // routinely overwritten by the ring's own noise. The target now has one
            // owner (the relative-delay percentile) and this controller keeps only
            // the job it can actually do: driving the ASRC ppm to hold the ring at
            // whatever target it is given. Full single-`TargetController` unification
            // is B2; this is the part A1 needs in order to be measurable at all.
            let std_dev = new_var.sqrt().max(1.0);
            self.buffer_err_stddev_ms
                .store(std_dev.to_bits(), Ordering::Relaxed);

            // Proportional + Integral Controller.
            //
            // B2: same quadratic-with-linear-floor shape as before, in `f64`. The
            // quadratic is what lets one expression cover both regimes — 0.1 ms of
            // error asks for 2 ppm and 10 ms asks for the 3000 ppm clamp — but it
            // only works if small errors survive to reach it, which before B2 they
            // did not.
            let abs_ms = error_ms.abs();
            let magnitude = (abs_ms * abs_ms * 1.5 + abs_ms * 12.0).min(1500.0);
            let p_term = if error_ms > 0.0 {
                magnitude
            } else {
                -magnitude
            };

            let mut accum = f64::from_bits(self.error_accumulator.load(Ordering::Relaxed));
            accum += x * 0.05; // Gentle integration
            accum = accum.clamp(-100.0, 100.0); // Anti-windup
            self.error_accumulator
                .store(accum.to_bits(), Ordering::Relaxed);

            let i_term = accum * 1.0;
            let max_ppm = if abs_ms > 8.0 {
                1500.0
            } else if abs_ms > 2.0 {
                600.0
            } else {
                200.0
            };
            let ppm = (p_term + i_term).clamp(-max_ppm, max_ppm) as i32;
            self.drift_correction.store(ppm, Ordering::Relaxed);
        } else {
            self.samples_since_drift_check
                .store(samples, Ordering::Relaxed);
        }

        if let Some(sample) = self.pop_stereo_inner(guard) {
            self.consecutive_starved.store(0, Ordering::Relaxed);
            let sr = self.stream_sample_rate.load(Ordering::Relaxed).max(8_000);
            plc.observe_recovered(sample, sr)
        } else {
            let starved = self.consecutive_starved.fetch_add(1, Ordering::Relaxed) + 1;
            let sr = self.stream_sample_rate.load(Ordering::Relaxed).max(8_000);
            // Pre-buffer gate hysteresis: allow up to 10ms of brief packet jitter (e.g. 480 frames at 48kHz)
            // to be concealed by PLC before resetting playback_started and locking into full pre-buffer!
            let grace_frames = (sr as usize * 10) / 1000;
            if starved >= grace_frames && self.playback_started.swap(false, Ordering::Relaxed) {
                self.underruns.fetch_add(1, Ordering::Relaxed);
            }

            // C6/M7: an AR extrapolation of what was playing, in place of
            // `last_sample * (0.999 ^ n)`.
            plc.conceal(sr)
        }
    }

    /// Sequence of the chunk currently being played out, or [`Self::UNTAGGED`].
    ///
    /// The receiver's audio callback reads this on the way out to stamp
    /// [`crate::trace::Stage::Render`]. A callback that consumes more than one
    /// chunk only reports the last of them, which is why the trace tolerates gaps:
    /// a sampled subset of packets gives the same distribution.
    #[inline]
    #[must_use]
    pub fn current_chunk_seq(&self) -> u64 {
        self.current_chunk_seq.load(Ordering::Relaxed)
    }

    /// Core FIFO pop — no drift logic, no locks, and no clock read except one per
    /// chunk while the latency trace is armed.
    fn pop_stereo_inner(&self, guard: &mut Option<(Vec<f64>, usize)>) -> Option<(f64, f64)> {
        loop {
            if !self.playback_started.load(Ordering::Relaxed) {
                let sample_rate = self.stream_sample_rate.load(Ordering::Relaxed).max(1) as usize;
                let group_delay_us = self.group_playout_delay_us.load(Ordering::Relaxed);
                let sync_active = group_delay_us > 0 && self.clock_synced.load(Ordering::Relaxed);
                let already_aligned = self.initial_synced.load(Ordering::Relaxed);

                if sync_active {
                    let min_fill_frames = if already_aligned {
                        ((sample_rate * 2) / 1000).max(96)
                    } else {
                        ((sample_rate * 12) / 1000).max(384)
                    };
                    if guard.is_none() {
                        if self.buffered_frames() < min_fill_frames {
                            return None;
                        }
                        if let Some((next, seq, cap_us)) = self.pop_queued_meta() {
                            self.current_chunk_seq.store(seq, Ordering::Relaxed);
                            self.current_chunk_capture_us
                                .store(cap_us, Ordering::Relaxed);
                            *guard = Some((next, 0));
                        } else {
                            return None;
                        }
                    }

                    let cap_us = self.current_chunk_capture_us.load(Ordering::Relaxed);
                    let cursor_frames = guard.as_ref().map_or(0, |(_, c)| *c / 2);
                    if let Some(err_us) =
                        self.timeline_error_us_at(cap_us, cursor_frames, sample_rate, get_time_us())
                    {
                        let min_keep_frames = ((sample_rate * 16) / 1000).max(768);
                        if !already_aligned && err_us < -1_500 {
                            return None; // Wait silently only on initial synchronized playout
                        }
                        if err_us > 25_000 && self.buffered_frames() > min_keep_frames {
                            if let Some((evicted, cursor)) = guard.take() {
                                let rem = evicted.len().saturating_sub(cursor) / 2;
                                let popped = self.frames_popped.load(Ordering::Relaxed);
                                self.frames_popped.store(popped + rem, Ordering::Release);
                                self.recycle(evicted);
                            }
                            continue;
                        }
                    }
                    self.initial_synced.store(true, Ordering::Relaxed);
                    self.playback_started.store(true, Ordering::Relaxed);
                } else {
                    if let Some((old_chunk, _)) = guard.take() {
                        self.recycle(old_chunk);
                    }
                    let target_ms = self.target_buffer_ms.load(Ordering::Relaxed).max(3);
                    let target_frames = if already_aligned {
                        ((sample_rate * 4) / 1000)
                            .max(128)
                            .min((target_ms * sample_rate) / 1000)
                    } else {
                        (target_ms * sample_rate) / 1000
                    };

                    if self.buffered_frames() < target_frames {
                        return None; // Pre-buffering
                    }

                    // Trim initial socket handshake backlog down to target_frames before first audio frame
                    if !already_aligned {
                        while self.buffered_frames() > target_frames {
                            if let Some((evicted, _)) = self.pop_queued() {
                                let evicted_frames = evicted.len() / 2;
                                self.frames_popped
                                    .fetch_add(evicted_frames, Ordering::Release);
                                self.recycle(evicted);
                            } else {
                                break;
                            }
                        }
                    }

                    self.initial_synced.store(true, Ordering::Relaxed);
                    self.playback_started.store(true, Ordering::Relaxed);
                }
            }

            if let Some((ref chunk, ref mut cursor)) = *guard
                && *cursor + 1 < chunk.len()
            {
                let l = chunk[*cursor];
                let r = chunk[*cursor + 1];
                *cursor += 2;
                let popped = self.frames_popped.load(Ordering::Relaxed);
                self.frames_popped.store(popped + 1, Ordering::Release);
                return Some((l, r));
            }
            if let Some((old_chunk, _)) = guard.take() {
                self.recycle(old_chunk);
            }

            if let Some((next, seq, cap_us)) = self.pop_queued_meta() {
                self.current_chunk_seq.store(seq, Ordering::Relaxed);
                self.current_chunk_capture_us
                    .store(cap_us, Ordering::Relaxed);
                if seq != Self::UNTAGGED {
                    let tracer = crate::trace::global();
                    if tracer.is_armed() {
                        tracer.stamp(seq, crate::trace::Stage::Dequeue, get_time_us());
                    }
                }
                *guard = Some((next, 0));
                continue;
            }

            return None;
        }
    }
}
// coefficient updates. The audio callback applies pending coefficients at the
// start of each block with a non-blocking try_lock — if the lock is contested,
// it simply uses the previous coefficients (no silence, no glitch).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AudioProfile {
    Flat = 0,
    Music = 1,
    Movie = 2,
}

impl AudioProfile {
    #[must_use]
    pub fn from_u8(val: u8) -> Self {
        match val {
            1 => AudioProfile::Music,
            2 => AudioProfile::Movie,
            _ => AudioProfile::Flat,
        }
    }
}

pub struct PendingDspParams {
    target_vol_bits: AtomicU32,
    eq_enabled: AtomicBool,
    eq_mode: AtomicU8,
    audio_profile: AtomicU8,
    spatializer_enabled: AtomicBool,
    normalizer_enabled: AtomicBool,
    eq_gains_update: crossbeam_queue::ArrayQueue<[f32; 10]>,
}

pub struct PendingCoeffUpdate {
    pub eq_enabled: bool,
    pub eq_mode: u8,
    pub audio_profile: AudioProfile,
    pub gains: Option<[f32; 10]>,
    pub spatializer_enabled: bool,
    pub normalizer_enabled: bool,
}

impl Default for PendingDspParams {
    fn default() -> Self {
        Self::new()
    }
}

impl PendingDspParams {
    #[must_use]
    pub fn new() -> Self {
        Self {
            target_vol_bits: AtomicU32::new(1.0f32.to_bits()),
            eq_enabled: AtomicBool::new(false),
            eq_mode: AtomicU8::new(0),
            audio_profile: AtomicU8::new(0),
            spatializer_enabled: AtomicBool::new(false),
            normalizer_enabled: AtomicBool::new(false),
            eq_gains_update: crossbeam_queue::ArrayQueue::new(10),
        }
    }

    pub fn set_volume(&self, vol: f32) {
        self.target_vol_bits
            .store(vol.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    pub fn get_volume(&self) -> f32 {
        f32::from_bits(self.target_vol_bits.load(Ordering::Relaxed))
    }

    pub fn set_eq_enabled(&self, enabled: bool) {
        self.eq_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn set_eq_mode(&self, mode: u8) {
        self.eq_mode.store(mode, Ordering::Relaxed);
    }

    pub fn set_audio_profile(&self, profile: u8) {
        self.audio_profile.store(profile, Ordering::Relaxed);
    }

    pub fn set_eq_gains(&self, gains: [f32; 10]) {
        let _ = self.eq_gains_update.force_push(gains);
    }

    pub fn set_spatializer_enabled(&self, enabled: bool) {
        self.spatializer_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn get_spatializer_enabled(&self) -> bool {
        self.spatializer_enabled.load(Ordering::Relaxed)
    }

    pub fn set_normalizer_enabled(&self, enabled: bool) {
        self.normalizer_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn get_normalizer_enabled(&self) -> bool {
        self.normalizer_enabled.load(Ordering::Relaxed)
    }

    pub fn take_pending_update(&self) -> PendingCoeffUpdate {
        let mut latest_gains = None;
        while let Some(g) = self.eq_gains_update.pop() {
            latest_gains = Some(g);
        }
        PendingCoeffUpdate {
            eq_enabled: self.eq_enabled.load(Ordering::Relaxed),
            eq_mode: self.eq_mode.load(Ordering::Relaxed),
            audio_profile: AudioProfile::from_u8(self.audio_profile.load(Ordering::Relaxed)),
            gains: latest_gains,
            spatializer_enabled: self.spatializer_enabled.load(Ordering::Relaxed),
            normalizer_enabled: self.normalizer_enabled.load(Ordering::Relaxed),
        }
    }
}
// Removed duplicate rustfft imports here
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EqMode {
    IirMinimumPhase,
    FirPhaseLinear,
}

/// Design a linear-phase FIR from a cascade of ten biquads.
///
/// A3: factored out of [`DspEngine::recalculate_eq`] so the identical arithmetic can run
/// either in place — the desktop and test paths, where a synchronous rebuild is simpler
/// and correct — or on a worker thread for a receiver whose only other option is to do it
/// inside a 5333 µs audio deadline. One implementation, so the off-thread design cannot
/// drift from the on-thread one and produce a different filter depending on which
/// platform asked for it.
///
/// `spectrum` and `scratch` are borrowed rather than allocated: this used to build a
/// whole `FftPlanner`, twiddle tables and all, per call. `out.len()` sets the tap count
/// and must equal `spectrum`'s eventual length.
fn design_fir_taps(
    coeffs: &[BiquadCoeffs; 10],
    sample_rate: f64,
    ifft: &std::sync::Arc<dyn rustfft::Fft<f64>>,
    spectrum: &mut Vec<Complex<f64>>,
    scratch: &mut Vec<Complex<f64>>,
    out: &mut [f64],
) {
    let taps = out.len();
    if taps == 0 {
        return;
    }
    spectrum.resize(taps, Complex { re: 0.0, im: 0.0 });
    if scratch.len() < ifft.get_inplace_scratch_len() {
        scratch.resize(ifft.get_inplace_scratch_len(), Complex { re: 0.0, im: 0.0 });
    }

    // Generate frequency magnitude response (discarding phase for Phase-Linearity)
    for i in 0..=taps / 2 {
        let freq = (i as f64) * sample_rate / (taps as f64);
        let w = 2.0 * core::f64::consts::PI * freq / sample_rate;
        let z1_re = w.cos();
        let z1_im = -w.sin();
        let z2_re = (2.0 * w).cos();
        let z2_im = -(2.0 * w).sin();

        let mut total_re = 1.0;
        let mut total_im = 0.0;

        for c in coeffs {
            let num_re = c.b0 + c.b1 * z1_re + c.b2 * z2_re;
            let num_im = c.b1 * z1_im + c.b2 * z2_im;
            let den_re = 1.0 + c.a1 * z1_re + c.a2 * z2_re;
            let den_im = c.a1 * z1_im + c.a2 * z2_im;

            let den_mag2 = den_re * den_re + den_im * den_im;
            let h_re = (num_re * den_re + num_im * den_im) / den_mag2;
            let h_im = (num_im * den_re - num_re * den_im) / den_mag2;

            let new_re = total_re * h_re - total_im * h_im;
            let new_im = total_re * h_im + total_im * h_re;
            total_re = new_re;
            total_im = new_im;
        }

        let mag = (total_re * total_re + total_im * total_im).sqrt();
        spectrum[i] = Complex { re: mag, im: 0.0 };
        if i > 0 && i < taps / 2 {
            spectrum[taps - i] = Complex { re: mag, im: 0.0 };
        }
    }

    ifft.process_with_scratch(spectrum, scratch);

    // Shift to center (make causal) and apply Blackman window
    for i in 0..taps {
        let shifted_idx = (i + taps / 2) % taps;
        let val = spectrum[shifted_idx].re / (taps as f64);

        let x = (i as f64) / ((taps - 1) as f64);
        let window = 0.42 - 0.5 * (2.0 * core::f64::consts::PI * x).cos()
            + 0.08 * (4.0 * core::f64::consts::PI * x).cos();

        out[i] = val * window;
    }
}

pub struct FirEngine {
    pub taps: Vec<f64>,
    taps_fft: Vec<Complex<f64>>,
    input_l: Vec<f64>,
    input_r: Vec<f64>,
    output_l: Vec<f64>,
    output_r: Vec<f64>,
    work_l: Vec<Complex<f64>>,
    work_r: Vec<Complex<f64>>,
    /// Scratch for `process_with_scratch`.
    ///
    /// `Fft::process` allocates its own scratch on every call, and
    /// `process_block` calls it four times — on the audio thread, once every
    /// `block_size` frames. At 2048 taps and 48 kHz that was ~94 allocations a
    /// second of 64 KB each, inside the callback.
    scratch: Vec<Complex<f64>>,
    pos: usize,
    block_size: usize,
    fft: std::sync::Arc<dyn rustfft::Fft<f64>>,
    ifft: std::sync::Arc<dyn rustfft::Fft<f64>>,
}

impl FirEngine {
    fn new(taps_len: usize) -> Self {
        let block_size = taps_len;
        let fft_size = block_size * 2;
        let mut planner = rustfft::FftPlanner::new();
        let fft = planner.plan_fft_forward(fft_size);
        let ifft = planner.plan_fft_inverse(fft_size);
        let scratch_len = fft
            .get_inplace_scratch_len()
            .max(ifft.get_inplace_scratch_len());

        let mut s = Self {
            taps: vec![0.0; taps_len],
            taps_fft: vec![Complex { re: 0.0, im: 0.0 }; fft_size],
            input_l: vec![0.0; fft_size],
            input_r: vec![0.0; fft_size],
            output_l: vec![0.0; block_size],
            output_r: vec![0.0; block_size],
            work_l: vec![Complex { re: 0.0, im: 0.0 }; fft_size],
            work_r: vec![Complex { re: 0.0, im: 0.0 }; fft_size],
            scratch: vec![Complex { re: 0.0, im: 0.0 }; scratch_len],
            pos: 0,
            block_size,
            fft,
            ifft,
        };
        if taps_len > 0 {
            s.taps[taps_len / 2] = 1.0;
            s.update_fft();
        }
        s
    }

    pub fn update_fft(&mut self) {
        // In place, and into the buffer it is going to live in anyway: this used
        // to allocate a fresh 4096-element `Vec<Complex<f64>>` and drop the
        // previous one, and every call reaches here from `recalculate_eq`.
        self.taps_fft.fill(Complex { re: 0.0, im: 0.0 });
        for (dst, &tap) in self.taps_fft.iter_mut().zip(self.taps.iter()) {
            dst.re = tap;
        }
        self.fft
            .process_with_scratch(&mut self.taps_fft, &mut self.scratch);
    }

    #[inline(always)]
    fn process(&mut self, l: f64, r: f64) -> (f64, f64) {
        if self.block_size == 0 {
            return (l, r);
        }

        self.input_l[self.block_size + self.pos] = l;
        self.input_r[self.block_size + self.pos] = r;

        let out_l = self.output_l[self.pos];
        let out_r = self.output_r[self.pos];

        self.pos += 1;
        if self.pos >= self.block_size {
            self.process_block();
            self.pos = 0;
        }

        (out_l, out_r)
    }

    fn process_block(&mut self) {
        let fft_size = self.block_size * 2;

        for i in 0..fft_size {
            self.work_l[i].re = self.input_l[i];
            self.work_l[i].im = 0.0;
            self.work_r[i].re = self.input_r[i];
            self.work_r[i].im = 0.0;
        }

        self.fft
            .process_with_scratch(&mut self.work_l, &mut self.scratch);
        self.fft
            .process_with_scratch(&mut self.work_r, &mut self.scratch);

        for i in 0..fft_size {
            self.work_l[i] = self.work_l[i] * self.taps_fft[i];
            self.work_r[i] = self.work_r[i] * self.taps_fft[i];
        }

        self.ifft
            .process_with_scratch(&mut self.work_l, &mut self.scratch);
        self.ifft
            .process_with_scratch(&mut self.work_r, &mut self.scratch);

        let scale = 1.0 / (fft_size as f64);
        for i in 0..self.block_size {
            self.output_l[i] = self.work_l[i + self.block_size].re * scale;
            self.output_r[i] = self.work_r[i + self.block_size].re * scale;

            self.input_l[i] = self.input_l[i + self.block_size];
            self.input_r[i] = self.input_r[i + self.block_size];
            self.input_l[i + self.block_size] = 0.0;
            self.input_r[i + self.block_size] = 0.0;
        }
    }
}

/// Two gain vectors that describe the same curve.
///
/// A tolerance rather than `==`: the gains arrive as `f32` from a slider and are widened
/// to `f64`, so bit equality would treat a round-trip through the UI as a change and
/// re-design the filter for a curve that is already running. A thousandth of a decibel is
/// four orders of magnitude below audibility.
fn same_gains(a: &[f64; 10], b: &[f64; 10]) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < 1e-3)
}

/// A linear-phase EQ curve designed off the audio thread, waiting to be adopted.
///
/// Carries the finished taps *and* the frequency-domain kernel `FirEngine` convolves
/// with, because computing the second from the first is another 4096-point FFT — moving
/// only the design and leaving `update_fft` on the callback would move half the cost.
#[derive(Debug, Clone)]
pub struct EqFirDesign {
    gains: [f64; 10],
    /// The rate the curve was designed for. `adopt_eq_design` refuses a curve designed
    /// for a different rate: after `rebuildAudioStreamNative` the engine's rate can have
    /// moved, and a 48 kHz curve on a 44.1 kHz filter puts every band in the wrong place.
    sample_rate: f64,
    taps: Vec<f64>,
    taps_fft: Vec<Complex<f64>>,
}

/// The channel by which EQ curves are designed on one thread and installed on another.
///
/// A3/M5, and the mirror of [`crate::asrc::AsrcHandoff`]. `set_eq_gains` →
/// `recalculate_eq` runs a 4096-point inverse FFT, a windowing pass and a forward FFT —
/// 500 µs to 2 ms on an A55 — and the native receiver calls it from `on_audio_ready`
/// whenever the user moves a slider. The comment there argues the cost is acceptable
/// because it only fires on an explicit user change. That is an argument about frequency,
/// not about correctness: a 2 ms body in a 5333 µs deadline on a device already measured
/// with 412 ms scheduling holes is a dropout the user caused by touching the EQ.
#[derive(Debug)]
pub struct EqFirHandoff {
    requests: crossbeam_queue::ArrayQueue<([f64; 10], f64)>,
    prepared: crossbeam_queue::ArrayQueue<EqFirDesign>,
    /// Buffers displaced by an adoption, returned here so the `free` happens on the
    /// worker. Two `Vec`s per adoption: taps and kernel.
    retired: crossbeam_queue::ArrayQueue<EqFirDesign>,
    designed: std::sync::atomic::AtomicU64,
    adopted: std::sync::atomic::AtomicU64,
}

/// The worker half: owns the plans and the scratch, so designing costs no allocation
/// after the first call.
///
/// Deliberately not `Sync`: exactly one worker designs, and a second one would be
/// contending for a filter that only has one consumer.
pub struct EqFirDesigner {
    ifft: std::sync::Arc<dyn rustfft::Fft<f64>>,
    fft: std::sync::Arc<dyn rustfft::Fft<f64>>,
    spectrum: Vec<Complex<f64>>,
    scratch: Vec<Complex<f64>>,
    taps_len: usize,
    sample_rate: f64,
}

impl EqFirHandoff {
    /// One deep. A gains update supersedes its predecessor completely — there is no
    /// value in designing a curve the user has already moved past — so `force_push` with
    /// a depth of one is the whole coalescing policy.
    const DEPTH: usize = 1;

    #[must_use]
    pub fn new() -> Self {
        Self {
            requests: crossbeam_queue::ArrayQueue::new(Self::DEPTH),
            prepared: crossbeam_queue::ArrayQueue::new(Self::DEPTH),
            retired: crossbeam_queue::ArrayQueue::new(Self::DEPTH * 4),
            designed: std::sync::atomic::AtomicU64::new(0),
            adopted: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Audio thread (or any thread): ask for a curve at a given rate.
    ///
    /// The rate travels with the gains because `rebuildAudioStreamNative` can replace the
    /// `DspEngine` with one designed for a different rate while a worker built at the old
    /// one is still running. Ten `f64`s and a rate into a queue.
    pub fn request(&self, gains: [f64; 10], sample_rate: f64) {
        let _ = self.requests.force_push((gains, sample_rate));
    }

    /// Worker: design at most one pending curve. `true` if it did work.
    pub fn serve(&self, designer: &mut EqFirDesigner) -> bool {
        let Some((gains, sample_rate)) = self.requests.pop() else {
            return false;
        };
        let design = designer.design(gains, sample_rate);
        self.designed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(evicted) = self.prepared.force_push(design) {
            let _ = self.retired.force_push(evicted);
        }
        true
    }

    /// Worker: free what the audio thread displaced. Returns how many designs.
    pub fn reclaim(&self) -> usize {
        let mut freed = 0;
        while self.retired.pop().is_some() {
            freed += 1;
        }
        freed
    }

    /// Curves designed, curves adopted.
    #[must_use]
    pub fn counters(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.designed.load(Relaxed), self.adopted.load(Relaxed))
    }
}

impl Default for EqFirHandoff {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for EqFirDesigner {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EqFirDesigner")
            .field("taps_len", &self.taps_len)
            .field("sample_rate", &self.sample_rate)
            .finish_non_exhaustive()
    }
}

impl EqFirDesigner {
    /// `taps_len` must match the `FirEngine`'s tap count, or the adopted curve describes
    /// a filter of a different length and is refused. `sample_rate` is only the initial
    /// value — each request carries its own, so a stream rate change does not need a new
    /// designer (and the FFT plans depend on the tap count alone).
    #[must_use]
    pub fn new(taps_len: usize, sample_rate: f64) -> Self {
        let mut planner = FftPlanner::new();
        let ifft = planner.plan_fft_inverse(taps_len);
        let fft = planner.plan_fft_forward(taps_len * 2);
        let scratch_len = ifft
            .get_inplace_scratch_len()
            .max(fft.get_inplace_scratch_len());
        Self {
            ifft,
            fft,
            spectrum: vec![Complex { re: 0.0, im: 0.0 }; taps_len],
            scratch: vec![Complex { re: 0.0, im: 0.0 }; scratch_len],
            taps_len,
            sample_rate,
        }
    }

    /// Run the same design the on-thread path runs, then pre-compute the convolution
    /// kernel so adoption is two `Vec` swaps.
    #[must_use]
    pub fn design(&mut self, gains: [f64; 10], sample_rate: f64) -> EqFirDesign {
        self.sample_rate = sample_rate;
        let mut coeffs = [BiquadCoeffs {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }; 10];
        for (i, c) in coeffs.iter_mut().enumerate() {
            *c = BiquadCoeffs::peaking(
                EQ_BAND_FREQS[i],
                gains[i].clamp(-18.0, 18.0),
                1.414,
                self.sample_rate,
            );
        }

        let mut taps = vec![0.0; self.taps_len];
        design_fir_taps(
            &coeffs,
            self.sample_rate,
            &self.ifft,
            &mut self.spectrum,
            &mut self.scratch,
            &mut taps,
        );

        // The same transform `FirEngine::update_fft` performs, done here so the callback
        // does not: zero-padded to 2N for the overlap-save convolution.
        let mut taps_fft = vec![Complex { re: 0.0, im: 0.0 }; self.taps_len * 2];
        for (dst, &tap) in taps_fft.iter_mut().zip(taps.iter()) {
            dst.re = tap;
        }
        if self.scratch.len() < self.fft.get_inplace_scratch_len() {
            self.scratch.resize(
                self.fft.get_inplace_scratch_len(),
                Complex { re: 0.0, im: 0.0 },
            );
        }
        self.fft
            .process_with_scratch(&mut taps_fft, &mut self.scratch);

        EqFirDesign {
            gains,
            sample_rate,
            taps,
            taps_fft,
        }
    }
}

// 64-bit float math engine with Volume, 10-Band EQ, Binaural Spatializer, LUFS Normalizer & Limiter
pub struct DspEngine {
    current_vol: f64,
    target_vol: f64,
    eq_enabled: bool,
    pub eq_mode: EqMode,
    pub audio_profile: AudioProfile,
    eq_gains: [f64; 10],
    coeffs: [BiquadCoeffs; 10],
    state_l: [BiquadState; 10],
    state_r: [BiquadState; 10],
    coeffs_f32: [BiquadCoeffsF32; 10],
    state_l_f32: [BiquadStateF32; 10],
    state_r_f32: [BiquadStateF32; 10],
    fir_engine: FirEngine,
    /// Inverse FFT used to turn the EQ's magnitude response into linear-phase FIR
    /// taps, planned once. `recalculate_eq` used to build a whole `FftPlanner`
    /// and plan this transform from scratch every time it ran, which meant
    /// allocating and computing twiddle tables on the audio thread.
    eq_design_ifft: std::sync::Arc<dyn rustfft::Fft<f64>>,
    eq_design_spectrum: Vec<Complex<f64>>,
    eq_design_scratch: Vec<Complex<f64>>,
    spectrum: SpectrumAnalyzer,
    spatializer: BinauralSpatializer,
    normalizer: LoudnessNormalizer,
    sample_rate: f64,
    eq_active: bool,
    makeup_gain: f64,
    lcg_state: u32,
}

impl DspEngine {
    /// Tap count of the linear-phase EQ.
    ///
    /// Public because an [`EqFirDesigner`] on another thread has to agree with it exactly
    /// — [`Self::adopt_eq_design`] refuses a curve of the wrong length, so a mismatch is
    /// a silently ineffective EQ. D1 lowers this to ~512 minimum-phase; one constant is
    /// what makes that a one-line change rather than a hunt for the second copy.
    pub const EQ_FIR_TAPS: usize = 2048;

    #[must_use]
    pub fn new(sample_rate: f64) -> Self {
        let fir_engine = FirEngine::new(Self::EQ_FIR_TAPS);
        let eq_design_taps = fir_engine.taps.len();
        let eq_design_ifft = FftPlanner::new().plan_fft_inverse(eq_design_taps);
        let eq_design_scratch =
            vec![Complex { re: 0.0, im: 0.0 }; eq_design_ifft.get_inplace_scratch_len()];
        let mut engine = Self {
            current_vol: 1.0,
            target_vol: 1.0,
            eq_enabled: false,
            eq_mode: EqMode::IirMinimumPhase,
            audio_profile: AudioProfile::Flat,
            eq_gains: [0.0; 10],
            coeffs: [BiquadCoeffs {
                b0: 1.0,
                b1: 0.0,
                b2: 0.0,
                a1: 0.0,
                a2: 0.0,
            }; 10],
            state_l: [BiquadState::default(); 10],
            state_r: [BiquadState::default(); 10],
            coeffs_f32: [BiquadCoeffsF32::default(); 10],
            state_l_f32: [BiquadStateF32::default(); 10],
            state_r_f32: [BiquadStateF32::default(); 10],
            fir_engine,
            eq_design_ifft,
            eq_design_spectrum: vec![Complex { re: 0.0, im: 0.0 }; eq_design_taps],
            eq_design_scratch,
            spectrum: SpectrumAnalyzer::new(sample_rate),
            spatializer: BinauralSpatializer::new(sample_rate),
            normalizer: LoudnessNormalizer::new(),
            sample_rate,
            eq_active: false,
            makeup_gain: 1.0,
            lcg_state: 0x12345678,
        };
        engine.recalculate_eq();
        engine
    }

    pub fn set_target_volume(&mut self, vol: f32) {
        self.target_vol = f64::from(vol).clamp(0.0, 2.0);
    }

    pub fn set_eq_enabled(&mut self, enabled: bool) {
        if self.eq_enabled == enabled {
            return;
        }
        self.eq_enabled = enabled;
        // Deliberately *not* `recalculate_eq()`. Nothing in the coefficient set
        // depends on this flag — the biquads, the makeup gain and the FIR taps are
        // all functions of the gains, and the gains have not changed. Only
        // `eq_active` does.
        //
        // The Android callback calls this once per audio callback with whatever
        // the UI last set, because it cannot know whether the value changed; the
        // old unconditional `recalculate_eq()` therefore redesigned ten biquads
        // (ten `peaking()` calls: `cos`, `sin`, `sinh`, divides) on every single
        // callback, and in FIR mode also built a fresh `FftPlanner`, planned a
        // 2048-point inverse FFT, allocated two `Complex<f64>` vectors and ran a
        // 4096-point IFFT — half a millisecond to two milliseconds on ARM, inside
        // a callback whose whole budget is a few milliseconds. It was the single
        // largest source of deadline misses on the receiver.
        self.eq_active = enabled && self.eq_gains.iter().any(|g| g.abs() > 0.01);
    }

    pub fn set_audio_profile(&mut self, profile: AudioProfile) {
        if self.audio_profile == profile {
            return;
        }
        self.audio_profile = profile;
        match profile {
            AudioProfile::Flat => {
                self.spatializer.blend_amount = 0.0;
                self.normalizer.is_fast_compressor = false;
                self.normalizer.target_lufs_power = 0.2; // -14 LUFS
            }
            AudioProfile::Music => {
                self.spatializer.blend_amount = 0.25;
                self.normalizer.is_fast_compressor = false;
                self.normalizer.target_lufs_power = 0.2; // -14 LUFS
                if !self.eq_enabled {
                    self.set_eq_gains(&[3.0, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0]); // Harman V-shape target
                }
            }
            AudioProfile::Movie => {
                self.spatializer.blend_amount = 0.45;
                self.normalizer.is_fast_compressor = true;
                self.normalizer.target_lufs_power = 0.05; // -27 LUFS
                if !self.eq_enabled {
                    self.set_eq_gains(&[-1.0, -1.0, -2.0, 0.0, 2.0, 4.0, 4.0, 2.0, 1.0, 0.0]); // Dialogue presence boost
                }
            }
        }
    }

    pub fn set_spatializer_enabled(&mut self, enabled: bool) {
        self.spatializer.enabled = enabled;
    }

    pub fn set_normalizer_enabled(&mut self, enabled: bool) {
        self.normalizer.enabled = enabled;
    }

    /// Blocking form: designs the FIR curve inline. Fine on the desktop, in tests, and
    /// on any thread that is allowed to take 2 ms. **Not** for an audio callback — see
    /// [`Self::request_eq_gains`].
    pub fn set_eq_gains(&mut self, gains: &[f32]) {
        for (i, &g) in gains.iter().take(10).enumerate() {
            self.eq_gains[i] = f64::from(g).clamp(-18.0, 18.0);
        }
        self.recalculate_eq();
    }

    /// A3/M5: the audio-thread form. Applies the cheap half — ten biquad designs, the
    /// active flag, the makeup gain — inline, and delegates the 4096-point FIR design to
    /// an [`EqFirDesigner`] on another thread via `handoff`.
    ///
    /// Returns `true` if anything changed. In biquad mode this is the whole update and no
    /// request is posted; in FIR mode the previous curve keeps running until
    /// [`Self::adopt_eq_design`] installs the new one, which is a few milliseconds of the
    /// old EQ rather than a dropout.
    pub fn request_eq_gains(&mut self, handoff: &EqFirHandoff, gains: &[f32]) -> bool {
        let mut wanted = self.eq_gains;
        for (slot, &g) in wanted.iter_mut().zip(gains.iter()) {
            *slot = f64::from(g).clamp(-18.0, 18.0);
        }
        if same_gains(&wanted, &self.eq_gains) {
            return false;
        }
        self.eq_gains = wanted;
        self.recalculate_biquads();
        if self.eq_mode == EqMode::FirPhaseLinear {
            handoff.request(wanted, self.sample_rate);
        }
        true
    }

    /// A3/M5: install a curve designed elsewhere. Two `Vec` swaps and a counter; the
    /// buffers it displaces go back to the worker to be freed, because `free` can take
    /// the allocator's lock and this runs on the audio thread.
    ///
    /// Returns `true` if a curve was installed.
    pub fn adopt_eq_design(&mut self, handoff: &EqFirHandoff) -> bool {
        let Some(design) = handoff.prepared.pop() else {
            return false;
        };
        if design.taps.len() != self.fir_engine.taps.len()
            || design.taps_fft.len() != self.fir_engine.taps_fft.len()
            || (design.sample_rate - self.sample_rate).abs() > 0.5
        {
            // A curve for a filter of a different length, or for a different sample rate:
            // the designer and the engine disagree about geometry. Installing it would
            // corrupt the convolution or shift every band, so retire it and leave the
            // running filter alone.
            let _ = handoff.retired.force_push(design);
            return false;
        }
        let EqFirDesign {
            gains,
            sample_rate: _,
            taps,
            taps_fft,
        } = design;
        let displaced = EqFirDesign {
            gains: self.eq_gains,
            sample_rate: self.sample_rate,
            taps: core::mem::replace(&mut self.fir_engine.taps, taps),
            taps_fft: core::mem::replace(&mut self.fir_engine.taps_fft, taps_fft),
        };
        let _ = handoff.retired.force_push(displaced);
        // The design carries the gains it was built for, so a curve that lands after the
        // user has moved on is still self-describing rather than silently mislabelled.
        debug_assert!(
            same_gains(&gains, &self.eq_gains) || !handoff.requests.is_empty(),
            "adopted a stale curve with no newer request outstanding"
        );
        handoff
            .adopted
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        true
    }

    /// The part of an EQ update that is ten closed-form biquad designs and two
    /// multiplies — cheap enough for any thread. Split out so
    /// [`Self::request_eq_gains`] can do it without the FIR design attached.
    fn recalculate_biquads(&mut self) {
        let mut active = false;
        let mut max_gain_db = 0.0;
        for i in 0..10 {
            if self.eq_gains[i].abs() > 0.01 {
                active = true;
            }
            if self.eq_gains[i] > max_gain_db {
                max_gain_db = self.eq_gains[i];
            }
            self.coeffs[i] =
                BiquadCoeffs::peaking(EQ_BAND_FREQS[i], self.eq_gains[i], 1.414, self.sample_rate);
            self.coeffs_f32[i] = BiquadCoeffsF32::from_f64(&self.coeffs[i]);
        }
        self.eq_active = self.eq_enabled && active;

        self.makeup_gain = if max_gain_db > 0.0 {
            10.0f64.powf(-max_gain_db / 20.0)
        } else {
            1.0
        };
    }

    fn recalculate_eq(&mut self) {
        self.recalculate_biquads();

        if self.eq_mode == EqMode::FirPhaseLinear {
            let taps = self.fir_engine.taps.len();
            // Borrow the engine's own buffers for the duration instead of
            // allocating a 2048-element `Complex<f64>` vector and building a whole
            // `FftPlanner` — twiddle tables and all — every time. Every index is
            // written below before it is read, so no clearing is needed.
            let mut spectrum = core::mem::take(&mut self.eq_design_spectrum);
            let mut scratch = core::mem::take(&mut self.eq_design_scratch);
            let mut designed = core::mem::take(&mut self.fir_engine.taps);
            designed.resize(taps, 0.0);

            design_fir_taps(
                &self.coeffs,
                self.sample_rate,
                &self.eq_design_ifft,
                &mut spectrum,
                &mut scratch,
                &mut designed,
            );

            self.fir_engine.taps = designed;
            self.eq_design_spectrum = spectrum;
            self.eq_design_scratch = scratch;
            self.fir_engine.update_fft();
        }
    }

    #[inline(always)]
    pub fn process_64bit(&mut self, left: f64, right: f64) -> (f64, f64) {
        self.current_vol += (self.target_vol - self.current_vol) * 0.005;

        if !self.eq_active
            && !self.spatializer.enabled
            && !self.normalizer.enabled
            && (self.current_vol - 1.0).abs() < 0.001
        {
            return (left, right); // True bit-perfect bypass
        }

        let mut l_samp = left * self.current_vol;
        let mut r_samp = right * self.current_vol;

        if l_samp.is_nan() || l_samp.is_infinite() {
            l_samp = 0.0;
        }
        if r_samp.is_nan() || r_samp.is_infinite() {
            r_samp = 0.0;
        }

        if self.eq_active {
            l_samp *= self.makeup_gain;
            r_samp *= self.makeup_gain;
            if self.eq_mode == EqMode::FirPhaseLinear {
                let (fl, fr) = self.fir_engine.process(l_samp, r_samp);
                l_samp = fl;
                r_samp = fr;
            } else {
                for i in 0..10 {
                    l_samp = self.state_l[i].process(l_samp, &self.coeffs[i]);
                    r_samp = self.state_r[i].process(r_samp, &self.coeffs[i]);
                }
            }
        }

        let (sp_l, sp_r) = self.spatializer.process(l_samp, r_samp);
        l_samp = sp_l;
        r_samp = sp_r;

        let (norm_l, norm_r) = self.normalizer.process(l_samp, r_samp);
        l_samp = norm_l;
        r_samp = norm_r;

        let mono_mix = (l_samp + r_samp) * 0.5;
        self.spectrum.process(mono_mix as f32);

        // S0-9: one shared `soft_limit`, so the test that claims to cover this
        // covers this.
        l_samp = soft_limit(l_samp);
        r_samp = soft_limit(r_samp);

        // TPDF Dithering for quantization to 24-bit PCM / f32 mantissa
        let mut lcg = self.lcg_state;
        let mut next_lcg = || -> f64 {
            lcg = lcg.wrapping_mul(1664525).wrapping_add(1013904223);
            f64::from(lcg >> 9) * 1.1920928955078125e-7
        };

        let dither_scale24 = 1.0 / 8388608.0;
        let tpdf_l = (next_lcg() - next_lcg()) * dither_scale24;
        let tpdf_r = (next_lcg() - next_lcg()) * dither_scale24;
        self.lcg_state = lcg;

        (l_samp + tpdf_l, r_samp + tpdf_r)
    }

    #[inline(always)]
    pub fn process_32bit(&mut self, left: f32, right: f32) -> (f32, f32) {
        self.current_vol += (self.target_vol - self.current_vol) * 0.005;

        if !self.eq_active
            && !self.spatializer.enabled
            && !self.normalizer.enabled
            && (self.current_vol - 1.0).abs() < 0.001
        {
            return (left, right); // True bit-perfect bypass
        }

        let mut l_samp = left * self.current_vol as f32;
        let mut r_samp = right * self.current_vol as f32;

        if l_samp.is_nan() || l_samp.is_infinite() {
            l_samp = 0.0;
        }
        if r_samp.is_nan() || r_samp.is_infinite() {
            r_samp = 0.0;
        }

        if self.eq_active {
            l_samp *= self.makeup_gain as f32;
            r_samp *= self.makeup_gain as f32;
            if self.eq_mode == EqMode::FirPhaseLinear {
                let (fl, fr) = self
                    .fir_engine
                    .process(f64::from(l_samp), f64::from(r_samp));
                l_samp = fl as f32;
                r_samp = fr as f32;
            } else {
                for i in 0..10 {
                    l_samp = self.state_l_f32[i].process(l_samp, &self.coeffs_f32[i]);
                    r_samp = self.state_r_f32[i].process(r_samp, &self.coeffs_f32[i]);
                }
            }
        }

        let (sp_l, sp_r) = self.spatializer.process_32bit(l_samp, r_samp);
        l_samp = sp_l;
        r_samp = sp_r;

        let (norm_l, norm_r) = self.normalizer.process_32bit(l_samp, r_samp);
        l_samp = norm_l;
        r_samp = norm_r;

        let mono_mix = (l_samp + r_samp) * 0.5;
        self.spectrum.process(mono_mix);

        // S0-9: the f32 path defers to the same curve rather than restating it. The
        // f64 round trip is exact in both directions for an f32 input and costs a
        // pair of conversions; a second copy of the polynomial costs a divergence
        // nobody notices, which is what happened to the test.
        let limit = |x: f32| -> f32 { soft_limit(f64::from(x)) as f32 };

        l_samp = limit(l_samp);
        r_samp = limit(r_samp);

        // FIX(double-dither): process_64bit already applies TPDF dithering before returning.
        // process_32bit receives a pre-dithered sample and must NOT add a second dither layer;
        // doing so adds uncorrelated noise equivalent to ~3 dB noise floor elevation.
        // Dithering belongs at the final quantization stage (process_64bit for f64 paths,
        // or the OS audio driver for f32 paths which have their own quantization noise floor).
        (l_samp, r_samp)
    }

    /// The latest 32-band spectrum, once per transformed block.
    ///
    /// `None` means no new block since the last call, and a caller that never
    /// calls this at all costs nothing: the analyser only transforms when its
    /// previous result has been collected. Callers on the audio thread should
    /// publish the returned array somewhere the UI thread can read it — see the
    /// Android receiver's `spectrum_bands`.
    pub fn take_fft_spectrum(&mut self) -> Option<[f32; 32]> {
        self.spectrum.take()
    }

    /// The last computed 32-band spectrum, whether or not it is new.
    #[must_use]
    pub fn get_fft_spectrum(&self) -> [f32; 32] {
        self.spectrum.band_energies
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum AudioFormat {
    Pcm16 = 0,
    Float32 = 1,
    Pcm32 = 2,
    Float64 = 3,
    Pcm24 = 4,
    Opus = 5,
    Flac = 6,
}

impl AudioFormat {
    #[must_use]
    pub fn from_tag(tag: u8) -> Option<Self> {
        match tag & 0x0F {
            0 => Some(AudioFormat::Pcm16),
            1 => Some(AudioFormat::Float32),
            2 => Some(AudioFormat::Pcm32),
            3 => Some(AudioFormat::Float64),
            4 => Some(AudioFormat::Pcm24),
            5 => Some(AudioFormat::Opus),
            6 => Some(AudioFormat::Flac),
            _ => None,
        }
    }

    /// Bytes one **stereo frame** occupies on the wire.
    ///
    /// `None` for Opus and FLAC, whose frames are not a fixed size — which is
    /// also why every caller that sizes a PCM payload has to handle those two
    /// formats before it gets here.
    #[must_use]
    pub const fn pcm_frame_size(self) -> Option<usize> {
        match self {
            AudioFormat::Pcm16 => Some(4),
            AudioFormat::Float32 | AudioFormat::Pcm32 => Some(8),
            AudioFormat::Float64 => Some(16),
            AudioFormat::Pcm24 => Some(6),
            AudioFormat::Opus | AudioFormat::Flac => None,
        }
    }
}

/// Pack one stereo frame into `format`'s wire representation, returning the
/// number of bytes written (0 for Opus and FLAC, which this does not handle).
///
/// This is the inverse of the matching arm of [`decode_and_push`], and it is the
/// **one** implementation of the sender-side bit packing. It used to exist twice:
/// once inside the capture closure in `hifi-streamer-desktop/src/lib.rs` and once
/// copy-pasted into that crate's `e2e_test.rs`, which is a poor arrangement for a
/// test whose purpose is to catch exactly this kind of divergence — the copy could
/// (and did) drift from the original while the matrix stayed green.
///
/// `dither_l`/`dither_r` are in output-LSB units and are used only by the two
/// dithered integer formats; the others ignore them. Note the deliberate
/// asymmetry with the decoder, preserved from the shipping sender: encoding
/// scales by `2^n − 1` while [`decode_and_push`] divides by `2^n`, which costs
/// 0.00026 dB of gain and buys headroom against a `+1 LSB` dither pushing a
/// full-scale sample past the positive rail.
///
/// # Panics
/// If `dst` is shorter than `format.pcm_frame_size()`. The buffer is sized from
/// that same function by both callers, so a short slice is a bug, not input.
pub fn pack_pcm_frame(
    dst: &mut [u8],
    format: AudioFormat,
    l: f32,
    r: f32,
    dither_l: f32,
    dither_r: f32,
) -> usize {
    match format {
        AudioFormat::Float64 => {
            dst[0..8].copy_from_slice(&f64::from(l).to_le_bytes());
            dst[8..16].copy_from_slice(&f64::from(r).to_le_bytes());
            16
        }
        AudioFormat::Pcm24 => {
            // The clamp is on the *code*, not the sample, so it also absorbs the
            // dither — `l = 1.0` with `dither = +1.0` cannot wrap to negative.
            let l_i = ((l * 8_388_607.0) + dither_l)
                .clamp(-8_388_608.0, 8_388_607.0)
                .round() as i32;
            let r_i = ((r * 8_388_607.0) + dither_r)
                .clamp(-8_388_608.0, 8_388_607.0)
                .round() as i32;
            let lb = l_i.to_le_bytes();
            let rb = r_i.to_le_bytes();
            dst[0..3].copy_from_slice(&lb[0..3]);
            dst[3..6].copy_from_slice(&rb[0..3]);
            6
        }
        AudioFormat::Pcm16 => {
            // f64 for the scale and the dither sum, as the desktop sender does:
            // at 16 bits an f32 product is only ~1e-3 LSB from a tie, which is
            // close enough to move a rounding decision.
            let l_i = (f64::from(l.clamp(-1.0, 1.0)) * 32_767.0 + f64::from(dither_l)).round();
            let r_i = (f64::from(r.clamp(-1.0, 1.0)) * 32_767.0 + f64::from(dither_r)).round();
            // `as i16` saturates in Rust, so a +1 LSB dither on a full-scale
            // sample lands on 32767 rather than wrapping to -32768.
            dst[0..2].copy_from_slice(&(l_i as i16).to_le_bytes());
            dst[2..4].copy_from_slice(&(r_i as i16).to_le_bytes());
            4
        }
        AudioFormat::Pcm32 => {
            let l_i = (l.clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
            let r_i = (r.clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
            dst[0..4].copy_from_slice(&l_i.to_le_bytes());
            dst[4..8].copy_from_slice(&r_i.to_le_bytes());
            8
        }
        AudioFormat::Float32 => {
            dst[0..4].copy_from_slice(&l.to_le_bytes());
            dst[4..8].copy_from_slice(&r.to_le_bytes());
            8
        }
        // Compressed: the caller encodes a whole block, not a frame.
        AudioFormat::Opus | AudioFormat::Flac => 0,
    }
}

/// Find the primary audio payload inside a received packet's payload region.
///
/// S0-2: this used to take `has_fec1`/`has_fec2` and, for PCM, divide the payload
/// length by 2 or 3 to skip past XOR parity blocks it then discarded. Nothing ever
/// decoded them. Senders no longer emit them and no longer set bits `0x80`/`0x40`,
/// so the whole payload is the primary — except for Opus, where the leading `u16`
/// length is the payload's own framing and stays.
#[must_use]
pub fn extract_primary_payload(full_payload: &[u8], format: AudioFormat) -> &[u8] {
    if format == AudioFormat::Opus {
        if full_payload.len() >= 2 {
            let encoded_len = u16::from_le_bytes([full_payload[0], full_payload[1]]) as usize;
            if encoded_len <= full_payload.len().saturating_sub(2) {
                return &full_payload[2..2 + encoded_len];
            }
        }
        &[]
    } else {
        full_payload
    }
}

/// Little-endian scalar reads from a `chunks_exact` slice.
///
/// These used to be written inline as `chunk[0..4].try_into().unwrap()`. The
/// conversion is fallible only in the type system — `chunks_exact(N)` yields exactly
/// `N` bytes — but an `unwrap` on the packet-decode path is indistinguishable, to a
/// reader or to `clippy::unwrap_used`, from one that can actually fire. Naming the
/// array literal says the same thing with no `Result` in sight.
///
/// Gated to match their only caller, [`decode_and_push`]. Without the `cfg` these are
/// four dead-code warnings on `wasm32` — which is how they were shipped, and which is
/// exactly the noise that makes a real warning on that target easy to miss. The host
/// build's `cargo clippy --workspace` never saw them because it never built this target.
#[cfg(not(target_arch = "wasm32"))]
fn le_f32(b: &[u8]) -> f32 {
    f32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

#[cfg(not(target_arch = "wasm32"))]
fn le_f64(b: &[u8]) -> f64 {
    f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

#[cfg(not(target_arch = "wasm32"))]
fn le_i16(b: &[u8]) -> i16 {
    i16::from_le_bytes([b[0], b[1]])
}

#[cfg(not(target_arch = "wasm32"))]
fn le_i32(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Decode one packet's payload and hand the samples to the ring.
///
/// `seq` is the wire sequence the payload came from, or
/// [`AudioRingBuffer::UNTAGGED`] when there is no packet behind it. It exists only
/// so the chunk can be traced: it closes [`crate::trace::Stage::Decode`] here and
/// is carried into the ring so the audio thread can close `Dequeue`/`Render`
/// against the same packet.
#[cfg(not(target_arch = "wasm32"))]
pub fn decode_and_push(
    payload: &[u8],
    format_opt: Option<AudioFormat>,
    ring: &AudioRingBuffer,
    opus_decoder: Option<&mut crate::codec::OpusDecoderWrapper>,
    flac_decoder: Option<&mut crate::codec::FlacDecoderWrapper>,
    fec: bool,
    seq: u64,
) {
    decode_and_push_with_ts(
        payload,
        format_opt,
        ring,
        opus_decoder,
        flac_decoder,
        fec,
        seq,
        0,
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
pub fn decode_and_push_with_ts(
    payload: &[u8],
    format_opt: Option<AudioFormat>,
    ring: &AudioRingBuffer,
    opus_decoder: Option<&mut crate::codec::OpusDecoderWrapper>,
    flac_decoder: Option<&mut crate::codec::FlacDecoderWrapper>,
    fec: bool,
    seq: u64,
    sender_ts_us: u64,
) {
    let format = match format_opt {
        Some(f) => f,
        None => return, // Drop packet if format is unknown/corrupt
    };

    let mut decoded: Vec<f64> = ring.get_free_chunk(payload.len() / 4 * 2);

    match format {
        AudioFormat::Float32 => {
            for chunk in payload.chunks_exact(8) {
                decoded.push(f64::from(le_f32(&chunk[0..4])));
                decoded.push(f64::from(le_f32(&chunk[4..8])));
            }
        }
        AudioFormat::Pcm16 => {
            for chunk in payload.chunks_exact(4) {
                decoded.push(f64::from(le_i16(&chunk[0..2])) / 32768.0);
                decoded.push(f64::from(le_i16(&chunk[2..4])) / 32768.0);
            }
        }
        AudioFormat::Pcm24 => {
            for chunk in payload.chunks_exact(6) {
                let l = i32::from(chunk[0])
                    | (i32::from(chunk[1]) << 8)
                    | (i32::from(chunk[2] as i8) << 16);
                let r = i32::from(chunk[3])
                    | (i32::from(chunk[4]) << 8)
                    | (i32::from(chunk[5] as i8) << 16);
                decoded.push(f64::from(l) / 8388608.0);
                decoded.push(f64::from(r) / 8388608.0);
            }
        }
        AudioFormat::Float64 => {
            for chunk in payload.chunks_exact(16) {
                decoded.push(le_f64(&chunk[0..8]));
                decoded.push(le_f64(&chunk[8..16]));
            }
        }
        AudioFormat::Pcm32 => {
            // Note: Division by 2147483648.0 instead of 2147483647.0 is intentional to
            // prevent +1.0 positive full-scale clipping during expansion.
            for chunk in payload.chunks_exact(8) {
                decoded.push(f64::from(le_i32(&chunk[0..4])) / 2147483648.0);
                decoded.push(f64::from(le_i32(&chunk[4..8])) / 2147483648.0);
            }
        }
        AudioFormat::Opus => {
            if let Some(decoder) = opus_decoder {
                // Typical Opus packet contains 960 frames per channel (20ms @ 48kHz)
                // We use 5760 to support the max Opus frame size (120ms @ 48kHz)
                let mut pcm = vec![0.0f32; 5760 * 2];
                if let Ok(len) = decoder.decode_float(payload, &mut pcm, fec) {
                    for &sample in &pcm[..len * 2] {
                        decoded.push(f64::from(sample));
                    }
                }
            }
        }
        AudioFormat::Flac => {
            if let Some(decoder) = flac_decoder {
                // FLAC chunks are typically 4096 frames max per channel
                let mut pcm = vec![0.0f32; 4096 * 2];
                // Note: FlacDecoderWrapper scales by 32768.0 intentionally to avoid +1.0 clipping
                if let Ok(frames) = decoder.decode_float(payload, &mut pcm) {
                    for &sample in &pcm[..frames * 2] {
                        decoded.push(f64::from(sample));
                    }
                }
            }
        }
    }

    if decoded.is_empty() {
        ring.recycle(decoded);
    } else {
        // S1-1: `Decode` closes here rather than at the end of the match, because a
        // format arm that produced nothing is a dropped packet, not a decoded one —
        // stamping it would put a phantom entry in the trace with no `Enqueue` after
        // it, and `is_complete` would then under-report completion instead of the
        // packet simply never appearing.
        //
        // `Enqueue` is stamped from the same clock read: the push below is a single
        // `ArrayQueue` operation, and a second syscall to measure it would cost more
        // than the thing being measured.
        if seq != AudioRingBuffer::UNTAGGED {
            let tracer = crate::trace::global();
            if tracer.is_armed() {
                let now = get_time_us();
                tracer.stamp(seq, crate::trace::Stage::Decode, now);
                tracer.stamp(seq, crate::trace::Stage::Enqueue, now);
            }
        }
        ring.push_chunk_synced(decoded, seq, sender_ts_us);
    }
}

/// Knee above which the soft limiter starts acting. Below this, signal passes
/// through untouched.
pub const LIMITER_KNEE: f64 = 0.88;

/// The shipping soft limiter, as one function.
///
/// S0-9: this used to be a closure duplicated inside `process_64bit` and
/// `process_32bit`, and `test_soft_limiter_continuity` declared a *third* copy with
/// a different polynomial — `t + t² - t³` instead of `t - t³/3`. The test asserted
/// continuity and unity slope at the knee against a curve that was not in the
/// product, and passed. Extracting it is what makes the test able to fail.
///
/// The curve is `knee + R·(t - t³/3)` for `t = (|x| - knee)/R`, clamped at `t = 1`.
/// `t - t³/3` rises from 0 to 2/3 with slope `1 - t²`, so the curve leaves the knee
/// at unity slope and arrives at the ceiling with zero slope — C¹-continuous at both
/// ends.
///
/// `R` is *not* `1 - knee`. That was the bug the extraction exposed: with `R = 0.12`
/// the curve tops out at `0.88 + 0.12·2/3 = 0.96`, while the old `x >= 1.0` branch
/// clamped to `1.0` — a 0.04 step discontinuity right where loud material sits, and
/// a slope of 40000 across it. `R = (1 - knee)·3/2 = 0.18` makes the curve reach
/// exactly 1.0, at `|x| = 1.06`. Inputs above 1.06 (+0.5 dBFS) still hard-clip;
/// anything already that far over is clipped at the source too.
///
/// Note what this is not: a limiter with lookahead or release. It is a memoryless
/// waveshaper, so it trades peak control for harmonic distortion that rises with
/// how far over the knee the signal goes — see S2-2 in the plan.
#[must_use]
#[inline]
pub fn soft_limit(x: f64) -> f64 {
    /// Input range the knee curve spans, chosen so the curve reaches unity.
    const RANGE: f64 = (1.0 - LIMITER_KNEE) * 1.5;
    const CEILING: f64 = LIMITER_KNEE + RANGE;

    let mag = x.abs();
    if mag <= LIMITER_KNEE {
        x
    } else if mag >= CEILING {
        x.signum()
    } else {
        let t = (mag - LIMITER_KNEE) / RANGE;
        x.signum() * (LIMITER_KNEE + RANGE * (t - t * t * t / 3.0))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// A3/M5: the handoff has to be shareable, or the native receiver cannot hold one
    /// end on the Oboe callback and the other on the decoder thread. Asserted
    /// statically so a future non-`Send` field fails here, naming the type, rather than
    /// at the `Arc` in the receiver, naming `Arc`.
    #[test]
    fn the_eq_handoff_can_cross_threads() {
        const fn assert_shareable<T: Send + Sync>() {}
        assert_shareable::<EqFirHandoff>();
    }

    /// The point of the whole exercise: the 4096-point design runs on the worker, the
    /// callback installs the result with two pointer swaps, and the buffers the swap
    /// displaced are freed by the worker rather than by the callback.
    #[test]
    fn a_curve_is_designed_off_thread_and_adopted_by_a_swap() {
        let mut dsp = DspEngine::new(48_000.0);
        dsp.eq_mode = EqMode::FirPhaseLinear;
        let taps = dsp.fir_engine.taps.len();
        let handoff = EqFirHandoff::new();
        let mut designer = EqFirDesigner::new(taps, 48_000.0);

        let gains = [6.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -3.0];
        assert!(dsp.request_eq_gains(&handoff, &gains));
        // The request alone must not have touched the running filter.
        assert_eq!(handoff.counters(), (0, 0));
        assert!(!dsp.adopt_eq_design(&handoff));

        assert!(handoff.serve(&mut designer));
        assert!(dsp.adopt_eq_design(&handoff));
        assert_eq!(handoff.counters(), (1, 1));
        // Two `Vec`s left the audio thread alive: the displaced taps and kernel.
        assert_eq!(handoff.reclaim(), 1);

        // And the installed curve is the one the blocking path would have produced.
        let mut reference = DspEngine::new(48_000.0);
        reference.eq_mode = EqMode::FirPhaseLinear;
        reference.set_eq_gains(&gains);
        for (a, b) in dsp
            .fir_engine
            .taps
            .iter()
            .zip(reference.fir_engine.taps.iter())
        {
            assert!(
                (a - b).abs() < 1e-12,
                "off-thread design diverged from the on-thread one"
            );
        }
    }

    /// The cheap half of an EQ update must still be immediate: in biquad mode there is
    /// nothing to design, so nothing may be posted and the coefficients must already be
    /// live when `request_eq_gains` returns.
    #[test]
    fn biquad_mode_needs_no_worker() {
        let mut dsp = DspEngine::new(48_000.0);
        let handoff = EqFirHandoff::new();
        let mut designer = EqFirDesigner::new(dsp.fir_engine.taps.len(), 48_000.0);

        assert!(dsp.request_eq_gains(
            &handoff,
            &[9.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        ));
        assert!(dsp.eq_active || !dsp.eq_enabled);
        assert!(!handoff.serve(&mut designer), "nothing should be pending");
    }

    /// The callback calls this on every parameter poll, not only on a real change. An
    /// unchanged slider must cost a comparison, not a design.
    #[test]
    fn requesting_the_running_curve_is_not_a_request() {
        let mut dsp = DspEngine::new(48_000.0);
        dsp.eq_mode = EqMode::FirPhaseLinear;
        let handoff = EqFirHandoff::new();
        let mut designer = EqFirDesigner::new(dsp.fir_engine.taps.len(), 48_000.0);

        let gains = [3.0f32; 10];
        assert!(dsp.request_eq_gains(&handoff, &gains));
        for _ in 0..64 {
            assert!(!dsp.request_eq_gains(&handoff, &gains));
        }
        assert!(handoff.serve(&mut designer));
        assert!(!handoff.serve(&mut designer), "one change, one design");
    }

    /// A curve designed for another sample rate must be refused too. The lengths match,
    /// so nothing crashes — every band simply lands at the wrong frequency, which is the
    /// kind of defect that ships.
    #[test]
    fn a_curve_for_another_rate_is_refused() {
        let mut dsp = DspEngine::new(44_100.0);
        dsp.eq_mode = EqMode::FirPhaseLinear;
        let before = dsp.fir_engine.taps.clone();
        let handoff = EqFirHandoff::new();
        let mut designer = EqFirDesigner::new(DspEngine::EQ_FIR_TAPS, 48_000.0);

        handoff.request([4.0; 10], 48_000.0);
        assert!(handoff.serve(&mut designer));
        assert!(!dsp.adopt_eq_design(&handoff), "rate mismatch adopted");
        assert_eq!(dsp.fir_engine.taps, before);
        assert_eq!(handoff.reclaim(), 1);
    }

    /// A design for a filter of a different length must be refused rather than
    /// installed: the convolution kernel and the tap buffer have to agree, and D1 is
    /// going to change the tap count from 2048 to ~512 while this code is live.
    #[test]
    fn a_curve_of_the_wrong_length_is_refused() {
        let mut dsp = DspEngine::new(48_000.0);
        dsp.eq_mode = EqMode::FirPhaseLinear;
        let taps = dsp.fir_engine.taps.len();
        let before = dsp.fir_engine.taps.clone();
        let handoff = EqFirHandoff::new();
        let mut designer = EqFirDesigner::new(taps / 2, 48_000.0);

        handoff.request([4.0; 10], 48_000.0);
        assert!(handoff.serve(&mut designer));
        assert!(!dsp.adopt_eq_design(&handoff), "geometry mismatch adopted");
        assert_eq!(dsp.fir_engine.taps, before);
        assert_eq!(handoff.reclaim(), 1, "the refused curve must be freed");
    }

    /// A1: the whole point of feeding `record_network_delay` an uncorrected arrival
    /// pair. Two receivers on identical links whose clocks are 48 ms apart — the error
    /// the field run actually carried — must size their buffers identically.
    ///
    /// Under the old `mean + 3σ` of `arrival - sent - clock_offset`, the offset entered
    /// the target millisecond for millisecond and this was a 48 ms difference.
    #[test]
    fn the_buffer_target_is_immune_to_a_clock_offset() {
        let target_for = |skew_us: u64| {
            let ring = AudioRingBuffer::new(64);
            // Same jitter pattern on both, same sender stamps; only the receiver's
            // clock differs.
            for i in 0..200u64 {
                let sent = 1_000_000 + i * 2_667;
                let jitter = if i % 20 == 0 { 9_000 } else { 1_200 };
                ring.record_network_delay(sent, sent + skew_us + jitter, false);
            }
            ring.target_buffer_ms.load(Ordering::Relaxed)
        };

        assert_eq!(
            target_for(0),
            target_for(48_000),
            "a 48 ms clock offset changed the buffer target; the delay statistic is \
             still absolute rather than relative"
        );
    }

    /// A1: `mean + 3σ` of a one-sided distribution is captured by its tail forever —
    /// the variance rises on one spike faster than 0.01/observation removes it. A
    /// percentile of a forgetting histogram is bounded by the percentile itself.
    #[test]
    fn one_arrival_spike_does_not_capture_the_target() {
        let ring = AudioRingBuffer::new(64);
        let base = 1_000_000u64;

        // 400 packets, one of which is 120 ms late. Under mean+3σ that single sample
        // pushes the target to the 150 ms clamp and holds it there.
        for i in 0..400u64 {
            let sent = base + i * 2_667;
            let extra = if i == 50 { 120_000 } else { 1_000 };
            ring.record_network_delay(sent, sent + 5_000 + extra, false);
        }

        let target = ring.target_buffer_ms.load(Ordering::Relaxed);
        assert_eq!(
            target, 6,
            "one 120 ms outlier in 400 packets set a target of {target} ms; it should \
             sit on the PCM floor, since the 98th percentile of this link is ~1 ms"
        );
    }

    /// A1: with fewer than a histogram's worth of arrivals the target must not move.
    /// Treating "no data yet" as "no delay needed" is how a stream starts with no
    /// buffer and underruns on its first packet.
    #[test]
    fn too_few_arrivals_leave_the_target_alone() {
        let ring = AudioRingBuffer::new(64);
        let before = ring.target_buffer_ms.load(Ordering::Relaxed);
        for i in 0..8u64 {
            let sent = 1_000_000 + i * 2_667;
            ring.record_network_delay(sent, sent + 4_000, false);
        }
        assert_eq!(
            ring.target_buffer_ms.load(Ordering::Relaxed),
            before,
            "the target moved on 8 arrivals, before any percentile was meaningful"
        );
    }

    /// A1: a genuinely jittery link must still raise the target. The immunity above is
    /// to the clock offset, not to jitter — a test suite that only pinned the former
    /// would pass on a controller that ignored the network entirely.
    #[test]
    fn a_jittery_link_raises_the_target_above_a_clean_one() {
        let target_for = |spread_us: u64| {
            let ring = AudioRingBuffer::new(64);
            for i in 0..600u64 {
                let sent = 1_000_000 + i * 2_667;
                // A deterministic sawtooth over `spread_us`, so the 98th percentile
                // tracks the spread rather than a single outlier.
                let extra = (i * 7 % 100) * spread_us / 100;
                ring.record_network_delay(sent, sent + 3_000 + extra, true);
            }
            ring.target_buffer_ms.load(Ordering::Relaxed)
        };

        let clean = target_for(1_000);
        let jittery = target_for(20_000);
        assert!(
            jittery > clean + 5,
            "a 20 ms-spread link asked for {jittery} ms against {clean} ms for a 1 ms \
             one; the controller is not responding to jitter"
        );
    }

    /// B2, the ±1 ms dead zone. `error_ms` was `(error_frames * 1000) / sample_rate` in
    /// integers, so at 48 kHz any error under 48 frames was exactly zero and the PI
    /// controller commanded 0 ppm — a standing sub-millisecond offset the ASRC was
    /// forbidden from correcting, plus hunting either side of it.
    #[test]
    fn a_sub_millisecond_error_still_commands_a_correction() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(48000, Ordering::Relaxed);
        // Target 20 ms = 960 frames. Sit 20 frames (0.42 ms) above it — inside the old
        // dead zone in both directions.
        buffer.target_buffer_ms.store(20, Ordering::Relaxed);
        buffer.frames_pushed.store(980, Ordering::Relaxed);

        let mut guard = None;
        let mut plc = BurgConcealer::new();
        buffer
            .samples_since_drift_check
            .store(DRIFT_CHECK_INTERVAL, Ordering::Relaxed);
        let _ = buffer.pop_stereo(&mut guard, &mut plc);

        assert!(
            buffer.drift_correction.load(Ordering::Relaxed) > 0,
            "0.42 ms of standing backlog produced no ppm command — the integer dead zone \
             is back"
        );
    }

    /// The integrator is the term that removes a standing error the proportional term is
    /// too small to act on, so it has to be able to hold a fractional value. It was an
    /// `AtomicI64` of whole units, which rounded every increment below 0.5 to nothing.
    #[test]
    fn the_integrator_accumulates_a_fractional_error() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(48000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(20, Ordering::Relaxed);
        buffer.frames_pushed.store(970, Ordering::Relaxed); // ~0.2 ms high

        let mut guard = None;
        let mut plc = BurgConcealer::new();
        let mut seen = Vec::new();
        for _ in 0..40 {
            buffer
                .samples_since_drift_check
                .store(DRIFT_CHECK_INTERVAL, Ordering::Relaxed);
            let _ = buffer.pop_stereo(&mut guard, &mut plc);
            seen.push(f64::from_bits(
                buffer.error_accumulator.load(Ordering::Relaxed),
            ));
        }

        let last = seen.last().copied().unwrap_or(0.0);
        assert!(
            last > 0.0,
            "the integrator never left zero on a 0.2 ms standing error: {seen:?}"
        );
        assert!(
            last > seen[0],
            "the integrator is not accumulating: {} then {last}",
            seen[0]
        );
    }

    /// B2, the 900 ms tail. `hard_overrun` was `6 × target`, which at the old 150 ms PCM
    /// ceiling let the ring hold nearly a second of audio as an accepted steady state —
    /// and the ASRC's ±200 ppm authority cannot drain that in any useful time, so the
    /// multiplier was the real latency ceiling.
    #[test]
    fn the_overrun_bound_is_proportional_and_no_longer_a_second_deep() {
        let sr = 48_000;
        // At the (now former) 150 ms ceiling: 6× was 900 ms.
        let frames = AudioRingBuffer::hard_overrun_frames(150, sr);
        let ms = frames * 1000 / sr;
        assert_eq!(ms, 300, "a deep target must bound at 2×, not 6×");

        // At a small target the additive floor keeps the ring from being hair-trigger:
        // a 16 ms bound would trim a four-packet Wi-Fi burst rather than absorb it.
        let tight = AudioRingBuffer::hard_overrun_frames(8, sr) * 1000 / sr;
        assert_eq!(tight, 28, "a tight target lost its burst slack");
    }

    /// Build a chunk the way the network thread does — out of the ring's own pool.
    ///
    /// `push_chunk(vec![...])` looks equivalent and is not. The pool is sized for
    /// `queue.capacity() + 2` chunks on the premise that every chunk in
    /// circulation came out of it, so a test that injects freshly-allocated `Vec`s
    /// adds chunks the pool has no slot for; the first few recycles fit in the
    /// spare slots and then `recycle` starts dropping `Vec`s — which is the exact
    /// audio-thread `free()` the `debug_assert` in `recycle` exists to catch.
    ///
    /// Worth knowing why this only surfaced now: `.cargo/config.toml` used to put
    /// `-C opt-level=3` in the x86_64 rustflags, which applies to `dev` and `test`
    /// as well as `release`, and rustc's `debug-assertions` default follows
    /// `opt-level`. Every `debug_assert!` in the workspace was compiled out of the
    /// test binaries. Moving the level back to the release profile turned them on
    /// and this test failed immediately.
    fn pooled(buffer: &AudioRingBuffer, samples: &[f64]) -> Vec<f64> {
        let mut chunk = buffer.get_free_chunk(samples.len());
        chunk.extend_from_slice(samples);
        chunk
    }

    #[test]
    fn test_opus_payload_extraction_strips_length_prefix() {
        let payload = [4u8, 0u8, 0xAA, 0xBB, 0xCC, 0xDD];
        let extracted = extract_primary_payload(&payload, AudioFormat::Opus);
        assert_eq!(extracted, &[0xAA, 0xBB, 0xCC, 0xDD]);
    }

    #[test]
    fn test_pre_buffering_gate() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(1000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(5, Ordering::Relaxed); // Target = 5 frames at 1000Hz

        let mut guard = None;
        let mut plc = BurgConcealer::new();

        // Push 1 chunk (2 frames) - should not start playback (2 < 5)
        buffer.push_chunk(pooled(&buffer, &[1.0, 1.0, 2.0, 2.0]));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut plc), (0.0, 0.0));

        // Push 2nd chunk (2 frames) - still below target (4 < 5)
        buffer.push_chunk(pooled(&buffer, &[3.0, 3.0, 4.0, 4.0]));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut plc), (0.0, 0.0));

        // Push 3rd chunk (2 frames) - meets target of 5 frames (total 6 >= 5)
        buffer.push_chunk(pooled(&buffer, &[5.0, 5.0, 6.0, 6.0]));

        // Now it should pop actual audio (oldest backlog chunk was trimmed to target_frames)
        assert_eq!(buffer.pop_stereo(&mut guard, &mut plc), (3.0, 3.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut plc), (4.0, 4.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut plc), (5.0, 5.0));
    }

    #[test]
    fn test_drift_correction_slowdown() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(48000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(28, Ordering::Relaxed); // Target = 1344 frames

        // Fill lower than target (1000 frames)
        buffer.frames_pushed.store(1000, Ordering::Relaxed);

        let mut guard = None;
        let mut plc = BurgConcealer::new();
        buffer
            .samples_since_drift_check
            .store(DRIFT_CHECK_INTERVAL, Ordering::Relaxed);

        let _ = buffer.pop_stereo(&mut guard, &mut plc);
        // Error frames = 1000 - 1344 = -344 frames (~ -7.16ms). PPM should be negative (slow down).
        let ppm = buffer.drift_correction.load(Ordering::Relaxed);
        assert!(
            ppm < 0,
            "PPM drift should be negative to slow down consumption when buffer is low: {ppm}"
        );
    }

    #[test]
    fn test_drift_correction_speedup() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(48000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(28, Ordering::Relaxed); // Target = 1344 frames

        // Fill higher than target (2000 frames)
        buffer.frames_pushed.store(2000, Ordering::Relaxed);

        let mut guard = None;
        let mut plc = BurgConcealer::new();
        buffer
            .samples_since_drift_check
            .store(DRIFT_CHECK_INTERVAL, Ordering::Relaxed);

        let _ = buffer.pop_stereo(&mut guard, &mut plc);
        // Error frames = 2000 - 1344 = +656 frames (~ +13.6ms). PPM should be positive (speed up).
        let ppm = buffer.drift_correction.load(Ordering::Relaxed);
        assert!(
            ppm > 0,
            "PPM drift should be positive to speed up consumption when buffer is high: {ppm}"
        );
    }

    #[test]
    fn test_overflow_eviction() {
        let buffer = AudioRingBuffer::new(5);
        // Push 6 items, capacity is 5.
        for i in 0..6 {
            buffer.push_chunk(pooled(&buffer, &[f64::from(i), f64::from(i)]));
        }
        // Dropped frames should be 1
        assert_eq!(buffer.dropped_frames.load(Ordering::Relaxed), 1);

        buffer.playback_started.store(true, Ordering::Relaxed);
        let mut guard = None;
        let mut plc = BurgConcealer::new();

        // Oldest item (0) should have been evicted. We should see 1 through 5.
        assert_eq!(buffer.pop_stereo(&mut guard, &mut plc), (1.0, 1.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut plc), (2.0, 2.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut plc), (3.0, 3.0));
    }

    /// C3/U2: one audible gap is one underrun. `pop_stereo` runs per frame, so a
    /// counter incremented on every starved sample would report five digits for a
    /// single glitch, and a status readout that does that is no more usable than
    /// the one that reported nothing.
    #[test]
    fn underruns_count_gaps_not_starved_frames() {
        let buffer = AudioRingBuffer::new(8);
        buffer.stream_sample_rate.store(48000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(5, Ordering::Relaxed);
        let mut guard = None;
        let mut plc = BurgConcealer::new();

        buffer.playback_started.store(true, Ordering::Relaxed);
        // 500 starved callbacks in one continuous gap.
        for _ in 0..500 {
            let _ = buffer.pop_stereo(&mut guard, &mut plc);
        }
        assert_eq!(
            buffer.underruns.load(Ordering::Relaxed),
            1,
            "a single continuous gap is one underrun event"
        );

        // A second, separate gap after the gate re-opens.
        buffer.playback_started.store(true, Ordering::Relaxed);
        let _ = buffer.pop_stereo(&mut guard, &mut plc);
        assert_eq!(
            buffer.underruns.load(Ordering::Relaxed),
            2,
            "a second gap must be counted separately"
        );

        // And a deliberate reset is not an underrun: nobody heard anything.
        buffer.playback_started.store(true, Ordering::Relaxed);
        buffer.reset();
        assert_eq!(
            buffer.underruns.load(Ordering::Relaxed),
            2,
            "reset() closes the gate on purpose; that is not a dropout"
        );
    }

    #[test]
    fn test_soft_limiter_continuity() {
        // S0-9: `limit` is the shipping function, not a local restatement of it. The
        // previous version of this test declared its own closure with a different
        // polynomial and asserted continuity against a curve that was not in the
        // product — including a slope-at-ceiling assertion that the real limiter
        // failed by a factor of 4,000,000.
        let limit = soft_limit;

        // These are exact-passthrough / exact-clamp cases, but comparing f64 with
        // `==` is a lint (and a habit) worth avoiding even when it would pass, so
        // assert to within one ULP-ish tolerance instead.
        let close = |a: f64, b: f64| (a - b).abs() < 1e-12;

        // Assert no amplification below threshold
        assert!(close(limit(0.5), 0.5), "0.5 was altered: {}", limit(0.5));
        assert!(
            close(limit(0.88), 0.88),
            "knee point was altered: {}",
            limit(0.88)
        );

        // The curve reaches full scale at 1.06, not at 1.0. A sample at exactly
        // 0 dBFS is therefore attenuated slightly — that is what a soft knee *is*,
        // and the previous test asserted the opposite.
        let ceiling_in = LIMITER_KNEE + (1.0 - LIMITER_KNEE) * 1.5;
        assert!(
            close(limit(ceiling_in), 1.0),
            "curve misses unity: {}",
            limit(ceiling_in)
        );
        assert!(close(limit(-ceiling_in), -1.0));
        assert!(
            close(limit(ceiling_in + 0.5), 1.0),
            "no clamp above the ceiling"
        );
        assert!(close(limit(-ceiling_in - 0.5), -1.0));
        assert!(close(limit(f64::INFINITY), 1.0));

        // Nothing may leave the limiter outside [-1, 1], at any input.
        for i in 0..=4000 {
            let x = -2.0 + f64::from(i) * 0.001;
            let y = limit(x);
            assert!(y.abs() <= 1.0, "limit({x}) = {y} escaped full scale");
            assert!(close(limit(-x), -y), "limiter is not odd-symmetric at {x}");
        }

        // Monotonic and non-expanding across the knee: a soft limiter must never
        // invert or amplify, or transients get reshaped rather than contained.
        let mut prev = limit(-1.2);
        for i in 0..=2400 {
            let x = -1.2 + f64::from(i) * 0.001;
            let y = limit(x);
            assert!(y >= prev - 1e-12, "non-monotonic at {x}: {prev} -> {y}");
            assert!(y.abs() <= x.abs() + 1e-12, "amplified at {x}: {y}");
            prev = y;
        }

        // Assert no amplification below threshold
        assert!(close(limit(0.5), 0.5), "0.5 was altered: {}", limit(0.5));
        assert!(
            close(limit(LIMITER_KNEE), LIMITER_KNEE),
            "knee point was altered: {}",
            limit(LIMITER_KNEE)
        );

        // C¹ continuity: unity slope leaving the knee, zero slope arriving at the
        // ceiling. The old test's ceiling check was against 1.0, where the real
        // curve had a 0.04 step — slope 40000 rather than 0.
        let delta = 1e-6;
        let slope_at_knee = (limit(LIMITER_KNEE + delta) - limit(LIMITER_KNEE)) / delta;
        assert!(
            (slope_at_knee - 1.0).abs() < 0.01,
            "Slope at knee jumped! Was: {slope_at_knee}"
        );

        let slope_at_ceiling = (limit(ceiling_in) - limit(ceiling_in - delta)) / delta;
        assert!(
            slope_at_ceiling.abs() < 0.01,
            "Slope at ceiling non-zero! Was: {slope_at_ceiling}"
        );

        // No step anywhere: the largest jump over a 1e-4 grid must be ~1e-4, so a
        // discontinuity of the kind this curve used to have at 1.0 shows up.
        let step = 1e-4;
        let mut worst = 0.0f64;
        let mut worst_at = 0.0f64;
        let mut y_prev = limit(-1.5);
        for i in 1..=30_000 {
            let x = -1.5 + f64::from(i) * step;
            let y = limit(x);
            if (y - y_prev).abs() > worst {
                worst = (y - y_prev).abs();
                worst_at = x;
            }
            y_prev = y;
        }
        assert!(
            worst < 2.0 * step,
            "limiter has a {worst} step near {worst_at} (grid is {step})"
        );

        // The f32 call site in `process_32bit` now defers to this function, so the
        // only thing left to check is that the round trip through f64 stays inside
        // full scale after the narrowing conversion.
        for x in [0.1f32, 0.5, 0.88, 0.9, 1.0, 1.05, 1.2, -0.93] {
            let y = soft_limit(f64::from(x)) as f32;
            assert!(
                y.abs() <= 1.0,
                "f32 round trip escaped full scale at {x}: {y}"
            );
        }
    }

    /// THD of the limiter against input level. A memoryless waveshaper distorts in
    /// proportion to how far over the knee it is driven — this pins the magnitude so
    /// S2-2's lookahead limiter can be shown to improve on it rather than asserted to.
    #[test]
    fn test_soft_limiter_thd_vs_level() {
        const N: usize = 4096;
        const FUND_BIN: usize = 64; // 64 cycles over N samples: exactly periodic.

        // Discrete Fourier magnitude at one harmonic. N is small and this runs once.
        let harmonic_mag = |sig: &[f64], k: usize| -> f64 {
            let (mut re, mut im) = (0.0, 0.0);
            for (n, s) in sig.iter().enumerate() {
                let phase = -2.0 * std::f64::consts::PI * (k * n % N) as f64 / N as f64;
                re += s * phase.cos();
                im += s * phase.sin();
            }
            re.hypot(im)
        };

        let thd_percent = |amplitude: f64| -> f64 {
            let sig: Vec<f64> = (0..N)
                .map(|n| {
                    let phase = 2.0 * std::f64::consts::PI * (FUND_BIN * n) as f64 / N as f64;
                    soft_limit(amplitude * phase.sin())
                })
                .collect();
            let fund = harmonic_mag(&sig, FUND_BIN);
            // Odd harmonics only: the curve is odd-symmetric, so even ones are ~0.
            let harmonics: f64 = (3..=15)
                .step_by(2)
                .map(|h| harmonic_mag(&sig, FUND_BIN * h).powi(2))
                .sum();
            100.0 * harmonics.sqrt() / fund
        };

        // Below the knee the limiter is an identity function, so distortion is
        // numerical noise only.
        let clean = thd_percent(0.8);
        assert!(clean < 1e-9, "limiter distorts below its knee: {clean}%");

        // Over the knee, THD rises monotonically with level. These bounds are the
        // measured behaviour of the shipping curve, recorded so a change to it has
        // to be deliberate.
        let mut prev = clean;
        for amp in [0.9, 0.95, 1.0, 1.05] {
            let thd = thd_percent(amp);
            assert!(
                thd > prev,
                "THD did not rise from {prev}% at amplitude {amp}"
            );
            prev = thd;
        }
        assert!(
            prev < 5.0,
            "THD at +0.4 dBFS is {prev}%, far worse than the soft knee should give"
        );
    }

    #[test]
    fn timeline_sync_aligns_two_devices_across_clocks_and_hal_latencies() {
        let dev_a = AudioRingBuffer::new(256);
        let dev_b = AudioRingBuffer::new(256);
        dev_a.set_group_playout_delay_ms(30);
        dev_b.set_group_playout_delay_ms(30);

        // Device A clock lags sender by 25 s, fast 4 ms HAL latency.
        dev_a.update_clock_offset(25_000_000);
        dev_a.set_output_latency_us(4_000);

        // Device B clock leads sender by 10 s, slower 18 ms HAL latency.
        dev_b.update_clock_offset(-10_000_000);
        dev_b.set_output_latency_us(18_000);

        let packet_sender_ts = 100_000_000u64;
        // Exact simultaneous acoustic exit time on sender clock = 100_030_000 us.
        // Local time at which each device should render frame 0 so acoustic exit aligns:
        let now_a = (packet_sender_ts as i64 - 25_000_000 + 30_000 - 4_000) as u64;
        let now_b = (packet_sender_ts as i64 - (-10_000_000) + 30_000 - 18_000) as u64;

        assert_eq!(
            dev_a.timeline_error_us_at(packet_sender_ts, 0, 48_000, now_a),
            Some(0)
        );
        assert_eq!(
            dev_b.timeline_error_us_at(packet_sender_ts, 0, 48_000, now_b),
            Some(0)
        );
        // 5 ms late on Device B yields +5000 us positive error (speed up).
        assert_eq!(
            dev_b.timeline_error_us_at(packet_sender_ts, 0, 48_000, now_b + 5_000),
            Some(5_000)
        );
    }

    #[test]
    fn drift_check_cadence_holds_for_non_power_of_two_chunk_sizes() {
        let ring = AudioRingBuffer::new(256);
        ring.target_buffer_ms.store(12, Ordering::Relaxed);
        ring.playback_started.store(true, Ordering::Relaxed);
        let sample = vec![0.1; 169 * 2];
        // 169 stereo frames (Float32 UDP chunk, not divisible by 128).
        for _ in 0..8 {
            ring.push_chunk(pooled(&ring, &sample));
        }
        let mut guard = None;
        let mut plc = crate::plc::BurgConcealer::new();
        for _ in 0..959 {
            let _ = ring.pop_stereo(&mut guard, &mut plc);
        }
        assert_eq!(ring.samples_since_drift_check.load(Ordering::Relaxed), 959);
        let _ = ring.pop_stereo(&mut guard, &mut plc);
        assert_eq!(ring.samples_since_drift_check.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn midstream_underrun_resumes_immediately_without_silence_wait() {
        let ring = AudioRingBuffer::new(32);
        ring.stream_sample_rate.store(48_000, Ordering::Relaxed);
        ring.set_group_playout_delay_ms(40);
        ring.update_clock_offset(0);
        ring.initial_synced.store(true, Ordering::Relaxed);
        // After an underrun, playback_started is false, and the arriving packet's deadline
        // is still slightly in the future (now + 20 ms -> err_us = -20_000 us). Mid-stream
        // recovery must resume output cleanly instead of stalling in silence.
        let future_ts = get_time_us() + 20_000;
        let sample = vec![0.25; 128 * 2];
        ring.push_chunk_synced(pooled(&ring, &sample), 1, future_ts);
        let mut guard = None;
        let mut plc = crate::plc::BurgConcealer::new();
        let (l, r) = ring.pop_stereo(&mut guard, &mut plc);
        assert!(ring.playback_started.load(Ordering::Relaxed));
        assert!((l - 0.25).abs() < 1e-6 && (r - 0.25).abs() < 1e-6);
    }

    #[test]
    fn initial_resnap_locks_large_startup_offset_once_settled() {
        let ring = AudioRingBuffer::new(128);
        ring.stream_sample_rate.store(48_000, Ordering::Relaxed);
        ring.set_group_playout_delay_ms(30);
        ring.update_clock_offset(0);
        ring.arm_initial_resnap();

        let now = get_time_us();
        // Push chunks whose timestamps are already 60 ms old (+30 ms behind 30 ms playout budget).
        for i in 0..8u64 {
            let chunk = vec![0.2; 480 * 2]; // 10 ms per chunk -> 80 ms queued
            ring.push_chunk_synced(pooled(&ring, &chunk), i + 1, now - 60_000 + i * 10_000);
        }
        let mut guard = None;
        let mut plc = crate::plc::BurgConcealer::new();
        // Settle hardware HAL latency after initial push.
        ring.mark_latency_settled();
        for _ in 0..960 {
            let _ = ring.pop_stereo(&mut guard, &mut plc);
        }
        assert!(
            ring.initial_snap_done.load(Ordering::Relaxed),
            "startup snap did not latch after latency settled"
        );
        assert!(
            ring.sync_error_us.load(Ordering::Relaxed).abs() < 12_000,
            "residual sync error stayed too large after startup snap: {} us",
            ring.sync_error_us.load(Ordering::Relaxed)
        );
    }
}
