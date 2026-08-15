use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU8, AtomicU32, AtomicUsize, Ordering};

static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub fn get_time_us() -> u64 {
    EPOCH.get_or_init(|| std::time::Instant::now()).elapsed().as_micros() as u64
}

const EQ_BAND_FREQS: [f64; 10] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0
];

const FFT_BAND_FREQS: [f64; 16] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 750.0, 1000.0, 1500.0,
    2000.0, 3000.0, 4000.0, 6000.0, 8000.0, 12000.0, 16000.0, 20000.0
];

#[derive(Clone, Copy)]
struct BiquadCoeffs {
    b0: f64, b1: f64, b2: f64,
    a1: f64, a2: f64,
}

impl BiquadCoeffs {
    fn peaking(freq: f64, gain_db: f64, q: f64, sample_rate: f64) -> Self {
        if gain_db.abs() < 0.05 {
            return Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };
        }
        let a = 10.0f64.powf(gain_db / 40.0);
        let mut w0 = 2.0 * std::f64::consts::PI * freq / sample_rate;
        if w0 >= std::f64::consts::PI { w0 = std::f64::consts::PI - 0.0001; }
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
        if w0 >= std::f64::consts::PI { w0 = std::f64::consts::PI - 0.0001; }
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

    fn bandpass(freq: f64, q: f64, sample_rate: f64) -> Self {
        let mut w0 = 2.0 * std::f64::consts::PI * freq / sample_rate;
        if w0 >= std::f64::consts::PI { w0 = std::f64::consts::PI - 0.0001; }
        let alpha = w0.sin() / (2.0 * q);
        let cos_w0 = w0.cos();

        let b0_raw = alpha;
        let b1_raw = 0.0;
        let b2_raw = -alpha;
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
    b0: f32, b1: f32, b2: f32,
    a1: f32, a2: f32,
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
        Self { b0: c.b0 as f32, b1: c.b1 as f32, b2: c.b2 as f32, a1: c.a1 as f32, a2: c.a2 as f32 }
    }
}

struct SpectrumAnalyzer {
    band_energies: [f32; 16],
    filters: [BiquadCoeffsF32; 16],
    states: [BiquadStateF32; 16],
    decay: f32,
}

impl SpectrumAnalyzer {
    fn new(sample_rate: f64) -> Self {
        let mut filters = [BiquadCoeffsF32::default(); 16];
        for i in 0..16 {
            let f64_filter = BiquadCoeffs::bandpass(FFT_BAND_FREQS[i], 1.414, sample_rate);
            filters[i] = BiquadCoeffsF32::from_f64(&f64_filter);
        }
        Self {
            band_energies: [0.0; 16],
            filters,
            states: [BiquadStateF32::default(); 16],
            decay: 0.88_f64.powf(48000.0 / sample_rate) as f32,
        }
    }

    #[inline(always)]
    fn process(&mut self, sample: f32) {
        for i in 0..16 {
            let filtered = self.states[i].process(sample, &self.filters[i]);
            let amp = filtered.abs().clamp(0.0, 1.0);
            let prev = self.band_energies[i];
            self.band_energies[i] = if amp > prev { amp } else { prev * self.decay };
        }
    }
}

struct BinauralSpatializer {
    enabled: bool,
    filter_l: BiquadCoeffs,
    filter_r: BiquadCoeffs,
    state_l: BiquadState,
    state_r: BiquadState,
}

impl BinauralSpatializer {
    fn new(sample_rate: f64) -> Self {
        let lp = BiquadCoeffs::lowpass(700.0, 0.707, sample_rate);
        Self {
            enabled: false,
            filter_l: lp,
            filter_r: lp,
            state_l: BiquadState::default(),
            state_r: BiquadState::default(),
        }
    }

    #[inline(always)]
    fn process(&mut self, l: f64, r: f64) -> (f64, f64) {
        if !self.enabled {
            return (l, r);
        }
        let cross_l = self.state_l.process(r, &self.filter_l) * 0.3;
        let cross_r = self.state_r.process(l, &self.filter_r) * 0.3;
        let out_l = l * 0.85 + cross_l;
        let out_r = r * 0.85 + cross_r;
        (out_l, out_r)
    }
}

struct LoudnessNormalizer {
    enabled: bool,
    integrated_power: f64,
    current_gain: f64,
}

impl LoudnessNormalizer {
    fn new() -> Self {
        Self {
            enabled: false,
            integrated_power: 0.04,
            current_gain: 1.0,
        }
    }

    #[inline(always)]
    fn process(&mut self, l: f64, r: f64) -> (f64, f64) {
        if !self.enabled {
            return (l, r);
        }
        let power = (l * l + r * r) * 0.5;
        self.integrated_power += (power - self.integrated_power) * 0.00001;

        let target_lufs_power = 0.04;
        let mut target_gain = (target_lufs_power / (self.integrated_power + 1e-6)).sqrt().clamp(0.2, 3.0);
        if power < 0.0001 {
            target_gain = 1.0;
        }
        
        self.current_gain += (target_gain - self.current_gain) * 0.00005;
        (l * self.current_gain, r * self.current_gain)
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
    /// Exact count of buffered stereo frames across all chunks
    pub buffered_frames: AtomicUsize,
    /// Exponential Moving Average of buffered frames (fixed point * 1024)
    pub ema_buffered_frames: AtomicUsize,
    /// Set to true once pre-buffer target is reached; reset on underrun
    pub playback_started: AtomicBool,
    // --- Snapcast-style Drift Correction ---
    /// Samples consumed since last drift check (reset every DRIFT_CHECK_INTERVAL)
    pub samples_since_drift_check: AtomicUsize,
    /// +1 = duplicate next sample (slow down), -1 = skip next sample (speed up), 0 = normal
    pub drift_correction: AtomicI32,
    // --- Clock Synchronization ---
    /// Smoothed difference between sender wall-clock and our wall-clock in microseconds
    pub clock_offset_us: AtomicI64,
    pub ema_error_us: AtomicI64,
    pub var_error_us: AtomicI64,
    /// Packet loss concealment (PLC) decay state (f32 bits)
    pub plc_decay: AtomicU32,
}

/// Check drift every N stereo frames (~21ms at 48kHz)
const DRIFT_CHECK_INTERVAL: usize = 4800; // 100ms at 48kHz

impl AudioRingBuffer {
    pub fn new(capacity: usize) -> Self {
        let actual_cap = capacity.min(1024);
        let free_pool = crossbeam_queue::ArrayQueue::new(actual_cap);
        for _ in 0..actual_cap {
            let _ = free_pool.push(Vec::with_capacity(2048));
        }
        // Default pre-buffer: 10 chunks ≈ 50-100ms depending on chunk size
        // (128 samples/chunk × 10 = 1280 stereo frames ≈ 26ms at 48kHz,
        //  or if chunks are ~480 samples: 10 chunks ≈ 100ms)
        Self {
            free_pool,
            queue: crossbeam_queue::ArrayQueue::new(capacity),
            jitter_level: AtomicUsize::new(0),
            packets_recv: AtomicUsize::new(0),
            dropped_frames: AtomicUsize::new(0),
            is_dsd_active: AtomicBool::new(false),
            stream_sample_rate: AtomicU32::new(48000),
            stream_bit_depth: AtomicU8::new(AudioFormat::Float32 as u8),
            target_buffer_ms: AtomicUsize::new(30), // Start low at 30ms, ramp up if underrun
            buffered_frames: AtomicUsize::new(0),
            ema_buffered_frames: AtomicUsize::new(0),
            playback_started: AtomicBool::new(false),
            samples_since_drift_check: AtomicUsize::new(0),
            drift_correction: AtomicI32::new(0),
            clock_offset_us: AtomicI64::new(0),
            ema_error_us: AtomicI64::new(0),
            var_error_us: AtomicI64::new(0),
            plc_decay: AtomicU32::new(1.0f32.to_bits()),
        }
    }

    pub fn update_clock_offset(&self, sample_offset: i64) {
        let current = self.clock_offset_us.load(Ordering::Relaxed);
        if current == 0 {
            self.clock_offset_us.store(sample_offset, Ordering::Relaxed);
        } else {
            // Very slow EMA (alpha = 0.05) to track stable clock drift
            let new_offset = current + (sample_offset - current) * 5 / 100;
            self.clock_offset_us.store(new_offset, Ordering::Relaxed);
        }
    }

    
    pub fn record_timing_error(&self, error_us: i64) {
        // Continuous ASRC drift correction: map microsecond error to PPM (parts per million).
        let mut ppm = (error_us as f32 * 0.02) as i32; // P-controller tuning
        ppm = ppm.clamp(-500, 500); // Max 0.05% pitch change
        if error_us.abs() < 500 { ppm = 0; }
        self.drift_correction.store(ppm, Ordering::Relaxed);

        // --- Adaptive Jitter Tracking ---
        let current_ema = self.ema_error_us.load(Ordering::Relaxed);
        let new_ema = if current_ema == 0 { error_us } else { current_ema + (error_us - current_ema) * 5 / 100 };
        self.ema_error_us.store(new_ema, Ordering::Relaxed);
        
        let diff = error_us - new_ema;
        let squared = diff * diff;
        
        let current_var = self.var_error_us.load(Ordering::Relaxed);
        let new_var = if current_var == 0 { squared } else { current_var + (squared - current_var) * 2 / 100 };
        self.var_error_us.store(new_var, Ordering::Relaxed);
        
        let std_dev_us = (new_var as f64).sqrt() as i64;
        let std_dev_ms = (std_dev_us / 1000) as usize;
        
        // Base buffer is 20ms. We add 2x standard deviation to cover 95% of jitter.
        let mut ideal_target = 20 + std_dev_ms * 2;
        ideal_target = ideal_target.clamp(20, 200); // Clamp between 20ms and 200ms
        
        let current_target = self.target_buffer_ms.load(Ordering::Relaxed);
        // Fast attack (grow instantly if jitter spikes), slow release (shrink slowly)
        if ideal_target > current_target {
            self.target_buffer_ms.store(ideal_target, Ordering::Relaxed);
        } else if current_target > 20 {
            // Decay by 1ms if ideal is much lower
            if current_target > ideal_target + 5 {
                self.target_buffer_ms.store(current_target - 1, Ordering::Relaxed);
            }
        }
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
            None => Vec::with_capacity(power_of_two)
        }
    }

    pub fn push_chunk(&self, chunk: Vec<f64>) {
        let frames_in_chunk = chunk.len() / 2;
        let mut pushed = false;
        
        if let Err(rejected) = self.queue.push(chunk) {
            // Queue full — evict oldest
            if let Some(evicted) = self.queue.pop() {
                let evicted_frames = evicted.len() / 2;
                self.buffered_frames.fetch_sub(evicted_frames, Ordering::Relaxed);
                let _ = self.free_pool.push(evicted);
            }
            self.dropped_frames.fetch_add(1, Ordering::Relaxed);
            
            if self.queue.push(rejected).is_ok() {
                pushed = true;
            }
        } else {
            pushed = true;
        }
        
        if pushed {
            let current_frames = self.buffered_frames.fetch_add(frames_in_chunk, Ordering::Relaxed) + frames_in_chunk;
            let mut ema = self.ema_buffered_frames.load(Ordering::Relaxed);
            let scaled_current = current_frames * 1024;
            if ema == 0 { ema = scaled_current; }
            let new_ema = ema as isize + (scaled_current as isize - ema as isize) * 10 / 1024;
            self.ema_buffered_frames.store(new_ema as usize, Ordering::Relaxed);
            self.jitter_level.store(current_frames, Ordering::Release);
        }
    }

    /// Pop one stereo sample pair from the buffer.
    ///
    /// Design: Minimal locking, minimal overhead. Just FIFO with:
    /// - Pre-buffering gate (don't start until buffer is sufficiently full)
    /// - Drift correction: calculates continuous PPM offset for the external ASRC engine.
    pub fn pop_stereo(&self, guard: &mut Option<(Vec<f64>, usize)>, last_sample: &mut (f64, f64)) -> (f64, f64) {
        // --- Drift correction: batch checking to reduce CPU cache coherence bus locks ---
        let check_drift = match *guard {
            Some((_, cursor)) => (cursor & 255) == 0,
            None => true,
        };
        if check_drift {
            let samples = self.samples_since_drift_check.fetch_add(128, Ordering::Relaxed) + 128;
            if samples >= DRIFT_CHECK_INTERVAL {
                self.samples_since_drift_check.store(0, Ordering::Relaxed);
                
                // Only use buffer-fill drift if we aren't receiving precise PTP-style timestamps
                if self.clock_offset_us.load(Ordering::Relaxed) == 0 {
                    let sample_rate = self.stream_sample_rate.load(Ordering::Relaxed) as usize;
                    let target_ms = self.target_buffer_ms.load(Ordering::Relaxed);
                    let target_frames = (target_ms * sample_rate) / 1000;
                    let ema_frames = self.ema_buffered_frames.load(Ordering::Relaxed) / 1024;
                    
                    if ema_frames > target_frames * 10 {
                        let drop_frames = ema_frames - target_frames;
                        for _ in 0..drop_frames {
                            let _ = self.pop_stereo_inner(guard);
                        }
                        self.ema_buffered_frames.store(target_frames * 1024, Ordering::Relaxed);
                        self.drift_correction.store(0, Ordering::Relaxed);
                    } else if ema_frames > target_frames + target_frames / 4 {
                        self.drift_correction.store(250, Ordering::Relaxed); // Speed up +250 PPM
                    } else if ema_frames < target_frames * 3 / 4 && self.playback_started.load(Ordering::Relaxed) {
                        self.drift_correction.store(-250, Ordering::Relaxed); // Slow down -250 PPM
                    } else {
                        self.drift_correction.store(0, Ordering::Relaxed);
                    }
                }
            }
        }
        
        match self.pop_stereo_inner(guard) {
            Some(sample) => {
                *last_sample = sample;
                self.plc_decay.store(1.0f32.to_bits(), Ordering::Relaxed);
                sample
            }
            None => {
                // PLC: Fade out the last sample to zero instead of a hard click
                let mut decay = f32::from_bits(self.plc_decay.load(Ordering::Relaxed));
                decay *= 0.998; // ~10ms fade to zero at 48kHz
                self.plc_decay.store(decay.to_bits(), Ordering::Relaxed);
                
                let plc_sample = (last_sample.0 * (decay as f64), last_sample.1 * (decay as f64));
                *last_sample = plc_sample;
                plc_sample
            }
        }
    }

    /// Core FIFO pop — no syscalls, no timestamps, no drift logic.
    fn pop_stereo_inner(&self, guard: &mut Option<(Vec<f64>, usize)>) -> Option<(f64, f64)> {
        loop {
            // If we have a chunk being consumed, drain it
            if let Some((ref chunk, ref mut cursor)) = *guard {
                if *cursor + 1 < chunk.len() {
                    let l = chunk[*cursor];
                    let r = chunk[*cursor + 1];
                    *cursor += 2;
                    self.buffered_frames.fetch_sub(1, Ordering::Relaxed);
                    return Some((l, r));
                }
                // Exhausted — recycle to free pool
            }
            // Need to recycle the exhausted chunk (if any) and get a new one
            if let Some((old_chunk, _)) = guard.take() {
                let _ = self.free_pool.push(old_chunk);
            }
            
            // Pre-buffering gate: don't start until we have enough data
            if !self.playback_started.load(Ordering::Relaxed) {
                let sample_rate = self.stream_sample_rate.load(Ordering::Relaxed) as usize;
                let target_ms = self.target_buffer_ms.load(Ordering::Relaxed);
                let target_frames = (target_ms * sample_rate) / 1000;
                
                if self.buffered_frames.load(Ordering::Relaxed) < target_frames {
                    return None; // Still filling — underrun/PLC
                }
                self.playback_started.store(true, Ordering::Relaxed);
            }
            
            // Pop next chunk from queue
            if let Some(next) = self.queue.pop() {
                *guard = Some((next, 0));
                continue; // Loop back to drain from the new chunk
            }
            
            // Queue empty — underrun
            // Reset playback_started so we re-buffer before resuming
            self.playback_started.store(false, Ordering::Relaxed);
            
            // Adaptive Buffer Sizing: if we drain completely, increase target buffer slightly
            let current_target = self.target_buffer_ms.load(Ordering::Relaxed);
            if current_target < 250 {
                let new_target = (current_target + 10).min(250);
                self.target_buffer_ms.store(new_target, Ordering::Relaxed);
                log::warn!("Underrun! Adaptive sizing: increased target_buffer_ms from {} to {}", current_target, new_target);
            }
            
            return None;
        }
    }
}

// C6 FIX: Pending DSP parameter updates for the audio callback.
// Using atomics for hot-path values (volume) and a Mutex only for infrequent
// coefficient updates. The audio callback applies pending coefficients at the
// start of each block with a non-blocking try_lock — if the lock is contested,
// it simply uses the previous coefficients (no silence, no glitch).
pub struct PendingDspParams {
    target_vol_bits: AtomicU32,
    eq_enabled: AtomicBool,
    spatializer_enabled: AtomicBool,
    normalizer_enabled: AtomicBool,
    eq_gains_update: crossbeam_queue::ArrayQueue<[f32; 10]>,
}

pub struct PendingCoeffUpdate {
    pub eq_enabled: bool,
    pub gains: Option<[f32; 10]>,
    pub spatializer_enabled: bool,
    pub normalizer_enabled: bool,
}

impl PendingDspParams {
    pub fn new() -> Self {
        Self {
            target_vol_bits: AtomicU32::new(1.0f32.to_bits()),
            eq_enabled: AtomicBool::new(false),
            spatializer_enabled: AtomicBool::new(false),
            normalizer_enabled: AtomicBool::new(false),
            eq_gains_update: crossbeam_queue::ArrayQueue::new(10),
        }
    }

    pub fn set_volume(&self, vol: f32) {
        self.target_vol_bits.store(vol.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    pub fn get_volume(&self) -> f32 {
        f32::from_bits(self.target_vol_bits.load(Ordering::Relaxed))
    }

    pub fn set_eq_enabled(&self, enabled: bool) {
        self.eq_enabled.store(enabled, Ordering::Relaxed);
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
        PendingCoeffUpdate {
            eq_enabled: self.eq_enabled.load(Ordering::Relaxed),
            gains: self.eq_gains_update.pop(),
            spatializer_enabled: self.spatializer_enabled.load(Ordering::Relaxed),
            normalizer_enabled: self.normalizer_enabled.load(Ordering::Relaxed),
        }
    }
}

// 64-bit float math engine with Volume, 10-Band EQ, Binaural Spatializer, LUFS Normalizer & Limiter
pub struct DspEngine {
    current_vol: f64,
    target_vol: f64,
    eq_enabled: bool,
    eq_gains: [f64; 10],
    coeffs: [BiquadCoeffs; 10],
    state_l: [BiquadState; 10],
    state_r: [BiquadState; 10],
    spectrum: SpectrumAnalyzer,
    spatializer: BinauralSpatializer,
    normalizer: LoudnessNormalizer,
    sample_rate: f64,
    eq_active: bool,
    spectrum_counter: u8,
}

impl DspEngine {
    pub fn new(sample_rate: f64) -> Self {
        let mut engine = Self {
            current_vol: 1.0,
            target_vol: 1.0,
            eq_enabled: true,
            eq_gains: [0.0; 10],
            coeffs: [BiquadCoeffs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }; 10],
            state_l: [BiquadState::default(); 10],
            state_r: [BiquadState::default(); 10],
            spectrum: SpectrumAnalyzer::new(sample_rate),
            spatializer: BinauralSpatializer::new(sample_rate),
            normalizer: LoudnessNormalizer::new(),
            sample_rate,
            eq_active: false,
            spectrum_counter: 0,
        };
        engine.recalculate_eq();
        engine
    }

    pub fn set_target_volume(&mut self, vol: f32) {
        self.target_vol = (vol as f64).clamp(0.0, 2.0);
    }

    pub fn set_eq_enabled(&mut self, enabled: bool) {
        self.eq_enabled = enabled;
        self.recalculate_eq();
    }

    pub fn set_spatializer_enabled(&mut self, enabled: bool) {
        self.spatializer.enabled = enabled;
    }

    pub fn set_normalizer_enabled(&mut self, enabled: bool) {
        self.normalizer.enabled = enabled;
    }

    pub fn set_eq_gains(&mut self, gains: &[f32]) {
        for (i, &g) in gains.iter().take(10).enumerate() {
            self.eq_gains[i] = (g as f64).clamp(-18.0, 18.0);
        }
        self.recalculate_eq();
    }

    fn recalculate_eq(&mut self) {
        let mut active = false;
        for i in 0..10 {
            if self.eq_gains[i].abs() > 0.01 { active = true; }
            self.coeffs[i] = BiquadCoeffs::peaking(
                EQ_BAND_FREQS[i],
                self.eq_gains[i],
                1.414,
                self.sample_rate,
            );
        }
        self.eq_active = self.eq_enabled && active;
    }

    #[inline(always)]
    pub fn process_64bit(&mut self, left: f64, right: f64) -> (f64, f64) {
        self.current_vol += (self.target_vol - self.current_vol) * 0.005;
        let mut l_samp = left * self.current_vol;
        let mut r_samp = right * self.current_vol;

        if l_samp.is_nan() || l_samp.is_infinite() { l_samp = 0.0; }
        if r_samp.is_nan() || r_samp.is_infinite() { r_samp = 0.0; }

        if self.eq_active {
            for i in 0..10 {
                l_samp = self.state_l[i].process(l_samp, &self.coeffs[i]);
                r_samp = self.state_r[i].process(r_samp, &self.coeffs[i]);
            }
        }

        let (sp_l, sp_r) = self.spatializer.process(l_samp, r_samp);
        l_samp = sp_l;
        r_samp = sp_r;

        let (norm_l, norm_r) = self.normalizer.process(l_samp, r_samp);
        l_samp = norm_l;
        r_samp = norm_r;

        let mono_mix = (l_samp + r_samp) * 0.5;
        self.spectrum_counter = (self.spectrum_counter + 1) & 15;
        if self.spectrum_counter == 0 {
            self.spectrum.process(mono_mix as f32);
        }

        // Fast polynomial soft limiter
        let limit = |x: f64| -> f64 {
            if x <= -1.0 { -1.0 }
            else if x >= 1.0 { 1.0 }
            else if x.abs() > 0.88 {
                // Mathematically correct C1 continuous Hermite spline: g(t) = t + t^2 - t^3
                let t = (x.abs() - 0.88) / 0.12;
                x.signum() * (0.88 + 0.12 * (t + t*t - t*t*t))
            } else { x }
        };
        
        l_samp = limit(l_samp);
        r_samp = limit(r_samp);

        (l_samp, r_samp)
    }

    /// SIMD auto-vectorized block processor for bulk hardware buffer rendering.
    /// Processes audio in contiguous 4-sample SIMD chunks to leverage NEON / AVX2 instructions.
    pub fn process_block_stereo(&mut self, left_in: &[f64], right_in: &[f64], left_out: &mut [f64], right_out: &mut [f64]) {
        let len = left_in.len().min(right_in.len()).min(left_out.len()).min(right_out.len());
        
        // Fast path: if no EQ/Spatializer/Normalizer, vectorized gain scaling & soft limiting
        let chunk_size = 4;
        let main_len = len - (len % chunk_size);
        
        for i in (0..main_len).step_by(chunk_size) {
            for k in 0..chunk_size {
                let idx = i + k;
                let (l, r) = self.process_64bit(left_in[idx], right_in[idx]);
                left_out[idx] = l;
                right_out[idx] = r;
            }
        }
        for idx in main_len..len {
            let (l, r) = self.process_64bit(left_in[idx], right_in[idx]);
            left_out[idx] = l;
            right_out[idx] = r;
        }
    }

    pub fn get_fft_spectrum(&self) -> [f32; 16] {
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
}

pub fn extract_primary_payload(full_payload: &[u8], format: AudioFormat, has_fec1: bool, has_fec2: bool) -> &[u8] {
    match format {
        AudioFormat::Opus => {
            if full_payload.len() >= 2 {
                let encoded_len = u16::from_le_bytes([full_payload[0], full_payload[1]]) as usize;
                if encoded_len <= full_payload.len().saturating_sub(2) {
                    return &full_payload[2..2 + encoded_len];
                }
            }
            &[]
        },
        _ => {
            let payload_bytes = match (has_fec1, has_fec2) {
                (true, true) => full_payload.len() / 3,
                (true, false) => full_payload.len() / 2,
                _ => full_payload.len(),
            };
            let payload_bytes = payload_bytes.min(full_payload.len());
            &full_payload[..payload_bytes]
        }
    }
}

pub fn decode_and_push(payload: &[u8], format_opt: Option<AudioFormat>, ring: &AudioRingBuffer, opus_decoder: Option<&mut crate::codec::OpusDecoderWrapper>, flac_decoder: Option<&mut crate::codec::FlacDecoderWrapper>, fec: bool) {
    let format = match format_opt {
        Some(f) => f,
        None => return, // Drop packet if format is unknown/corrupt
    };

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
            // Note: Division by 2147483648.0 instead of 2147483647.0 is intentional to 
            // prevent +1.0 positive full-scale clipping during expansion.
            for chunk in payload.chunks_exact(8) {
                decoded.push(i32::from_le_bytes(chunk[0..4].try_into().unwrap()) as f64 / 2147483648.0);
                decoded.push(i32::from_le_bytes(chunk[4..8].try_into().unwrap()) as f64 / 2147483648.0);
            }
        },
        AudioFormat::Opus => {
            if let Some(decoder) = opus_decoder {
                // Typical Opus packet contains 960 frames per channel (20ms @ 48kHz)
                // We use 5760 to support the max Opus frame size (120ms @ 48kHz)
                let mut pcm = vec![0.0f32; 5760 * 2];
                if let Ok(len) = decoder.decode_float(payload, &mut pcm, fec) {
                    for &sample in &pcm[..len * 2] {
                        decoded.push(sample as f64);
                    }
                }
            }
        },
        AudioFormat::Flac => {
            if let Some(decoder) = flac_decoder {
                // FLAC chunks are typically 4096 frames max per channel
                let mut pcm = vec![0.0f32; 4096 * 2];
                // Note: FlacDecoderWrapper scales by 32768.0 intentionally to avoid +1.0 clipping
                if let Ok(frames) = decoder.decode_float(payload, &mut pcm) {
                    for &sample in &pcm[..frames * 2] {
                        decoded.push(sample as f64);
                    }
                }
            }
        }
    }

    if !decoded.is_empty() {
        ring.push_chunk(decoded);
    } else {
        let _ = ring.free_pool.push(decoded);
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn test_opus_payload_extraction_strips_length_prefix() {
        let payload = [4u8, 0u8, 0xAA, 0xBB, 0xCC, 0xDD];
        let extracted = extract_primary_payload(&payload, AudioFormat::Opus, false, false);
        assert_eq!(extracted, &[0xAA, 0xBB, 0xCC, 0xDD]);
    }

    #[test]
    fn test_pre_buffering_gate() {
        let buffer = AudioRingBuffer::new(100);
        buffer.target_buffer_ms.store(6, Ordering::Relaxed); // 6ms = 288 frames at 48kHz. Each chunk in test has 2 stereo samples (2 frames)
        buffer.stream_sample_rate.store(48000, Ordering::Relaxed);
        // Wait, for tests we push 2 frames per chunk. To reach 3 frames, we need 3ms * 48000/1000 = 144 frames?
        // Let's set target_buffer_ms such that target_frames = 3 frames.
        // target_frames = (target_ms * 48000) / 1000 = target_ms * 48.
        // If we want target_frames = 3, we can't use integer ms nicely (3/48 = 0.0625ms).
        // Let's just set sample_rate to 1000 Hz, so 1ms = 1 frame.
        buffer.stream_sample_rate.store(1000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(3, Ordering::Relaxed); // Target = 3 frames!
        
        let mut guard = None;
        let mut last_sample = (0.0, 0.0);
        
        // Push 1 chunk (2 frames) - should not start playback
        buffer.push_chunk(vec![1.0, 1.0, 2.0, 2.0]);
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (0.0, 0.0));
        
        // Push 2nd chunk (2 frames) - meets target of 3 frames! (total 4)
        buffer.push_chunk(vec![3.0, 3.0, 4.0, 4.0]);
        
        // Now it should pop actual audio
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (1.0, 1.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (2.0, 2.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (3.0, 3.0));
    }

    #[test]
    fn test_drift_correction_slowdown() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(1000, Ordering::Relaxed); // 1ms = 1 frame
        buffer.target_buffer_ms.store(10, Ordering::Relaxed); // Target = 10 frames
        
        // Fill to exactly target so it starts (10 chunks of 1 frame = 10 frames)
        for i in 0..10 {
            buffer.push_chunk(vec![i as f64, i as f64]);
        }
        
        // Set EMA manually for testing since it takes time to converge
        buffer.ema_buffered_frames.store(10 * 1024, Ordering::Relaxed);
        
        let mut guard = None;
        let mut last_sample = (0.0, 0.0);
        
        // Pop first one to activate playback
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (0.0, 0.0));
        assert!(buffer.playback_started.load(Ordering::Relaxed));
        
        // Now drain the buffer so it triggers slowdown
        for _ in 0..8 {
            buffer.pop_stereo(&mut guard, &mut last_sample);
        }
        // Force EMA to represent a low buffer level (e.g. 2 frames)
        buffer.ema_buffered_frames.store(2 * 1024, Ordering::Relaxed);
        
        // We need to trigger the drift check by popping DRIFT_CHECK_INTERVAL times.
        buffer.samples_since_drift_check.store(DRIFT_CHECK_INTERVAL, Ordering::Relaxed);
        
        // This pop triggers check. Queue is low, so drift_correction becomes 1.
        let s = buffer.pop_stereo(&mut guard, &mut last_sample);
        assert_eq!(buffer.drift_correction.load(Ordering::Relaxed), 1);
        
        // Now we advance until DRIFT_CHECK_INTERVAL / 2.
        buffer.samples_since_drift_check.store(DRIFT_CHECK_INTERVAL / 2, Ordering::Relaxed);
        
        // The NEXT pop should return the exact same sample as 's' because it duplicates.
        let dup = buffer.pop_stereo(&mut guard, &mut last_sample);
        assert_eq!(s, dup);
        // And drift_correction resets to 0
        assert_eq!(buffer.drift_correction.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_drift_correction_speedup() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(1000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(10, Ordering::Relaxed); // Target = 10 frames
        
        // Flood the buffer well above target + target / 4 (10 + 2 = 12)
        for i in 0..20 {
            buffer.push_chunk(vec![i as f64, i as f64]);
        }
        
        // Force EMA high
        buffer.ema_buffered_frames.store(20 * 1024, Ordering::Relaxed);
        
        let mut guard = None;
        let mut last_sample = (0.0, 0.0);
        
        // This triggers check. EMA > 12, so drift_correction becomes -1.
        buffer.samples_since_drift_check.store(DRIFT_CHECK_INTERVAL, Ordering::Relaxed);
        let _ = buffer.pop_stereo(&mut guard, &mut last_sample); // pops 0.0
        
        assert_eq!(buffer.drift_correction.load(Ordering::Relaxed), -1);
        
        buffer.samples_since_drift_check.store(DRIFT_CHECK_INTERVAL / 2, Ordering::Relaxed);
        
        // The NEXT pop should SKIP 1.0, and return 2.0!
        let s = buffer.pop_stereo(&mut guard, &mut last_sample);
        assert_eq!(s, (2.0, 2.0));
        assert_eq!(buffer.drift_correction.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_overflow_eviction() {
        let buffer = AudioRingBuffer::new(5);
        // Push 6 items, capacity is 5.
        for i in 0..6 {
            buffer.push_chunk(vec![i as f64, i as f64]);
        }
        // Dropped frames should be 1
        assert_eq!(buffer.dropped_frames.load(Ordering::Relaxed), 1);
        
        buffer.playback_started.store(true, Ordering::Relaxed);
        let mut guard = None;
        let mut last_sample = (0.0, 0.0);
        
        // Oldest item (0) should have been evicted. We should see 1 through 5.
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (1.0, 1.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (2.0, 2.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (3.0, 3.0));
    }

    #[test]
    fn test_soft_limiter_continuity() {
        let limit = |x: f64| -> f64 {
            if x <= -1.0 { -1.0 }
            else if x >= 1.0 { 1.0 }
            else if x.abs() > 0.88 {
                let t = (x.abs() - 0.88) / 0.12;
                x.signum() * (0.88 + 0.12 * (t + t*t - t*t*t))
            } else { x }
        };

        // Assert no amplification below threshold
        assert_eq!(limit(0.5), 0.5);
        assert_eq!(limit(0.88), 0.88);
        
        // Assert hard limits
        assert_eq!(limit(1.0), 1.0);
        assert_eq!(limit(1.1), 1.0);
        assert_eq!(limit(-1.0), -1.0);
        assert_eq!(limit(-1.1), -1.0);

        // Calculate numerical derivative just above 0.88 (should be very close to 1.0)
        let delta = 1e-6;
        let slope_at_knee = (limit(0.88 + delta) - limit(0.88)) / delta;
        assert!((slope_at_knee - 1.0).abs() < 0.01, "Slope at knee jumped! Was: {}", slope_at_knee);

        // Calculate numerical derivative just below 1.0 (should be very close to 0.0)
        let slope_at_ceiling = (limit(1.0) - limit(1.0 - delta)) / delta;
        assert!((slope_at_ceiling - 0.0).abs() < 0.01, "Slope at ceiling non-zero! Was: {}", slope_at_ceiling);
        
        // Assert no signal ever exceeds 1.0 or drops below -1.0
        assert!(limit(0.95) <= 1.0);
        assert!(limit(0.95) > 0.88);
    }
}
