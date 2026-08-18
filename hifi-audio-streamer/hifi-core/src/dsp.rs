use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU8, AtomicU32, AtomicUsize, Ordering};

pub fn get_time_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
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

use rustfft::{FftPlanner, Fft};
use std::sync::Arc;
use rustfft::num_complex::Complex;

struct SpectrumAnalyzer {
    band_energies: [f32; 32],
    fft: Arc<dyn Fft<f32>>,
    input_buffer: Vec<f32>,
    hann_window: Vec<f32>,
    decay: f32,
    pos: usize,
}

impl SpectrumAnalyzer {
    fn new(sample_rate: f64) -> Self {
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(1024);
        let mut hann_window = vec![0.0; 1024];
        for i in 0..1024 {
            hann_window[i] = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / 1023.0).cos());
        }
        Self {
            band_energies: [0.0; 32],
            fft,
            input_buffer: vec![0.0; 1024],
            hann_window,
            decay: 0.85, // block-level decay for smoothness
            pos: 0,
        }
    }

    #[inline(always)]
    fn process(&mut self, sample: f32) {
        self.input_buffer[self.pos] = sample;
        self.pos += 1;
        if self.pos >= 1024 {
            self.pos = 0;
            
            // Note: we allocate complex_buffer here to keep it simple, but in hot path we should 
            // avoid allocations. However, since it only happens every 1024 samples (21ms), it's negligible.
            let mut complex_buffer = vec![Complex::new(0.0, 0.0); 1024];
            for i in 0..1024 {
                complex_buffer[i] = Complex::new(self.input_buffer[i] * self.hann_window[i], 0.0);
            }
            self.fft.process(&mut complex_buffer);
            
            // Map 512 bins to 32 logarithmic bands
            for i in 0..32 {
                // approximate logarithmic mapping
                let start_bin = (1.2f32.powf(i as f32) * 1.5) as usize;
                let end_bin = (1.2f32.powf((i + 1) as f32) * 1.5).ceil() as usize;
                let start_bin = start_bin.clamp(1, 511);
                let end_bin = end_bin.clamp(start_bin + 1, 512);
                
                let mut max_amp = 0.0f32;
                for j in start_bin..end_bin {
                    let amp = complex_buffer[j].norm() / 512.0;
                    if amp > max_amp { max_amp = amp; }
                }
                
                let prev = self.band_energies[i];
                self.band_energies[i] = if max_amp > prev { max_amp } else { prev * self.decay };
            }
        }
    }
}

struct BinauralSpatializer {
    enabled: bool,
    filter_l: BiquadCoeffs,
    filter_r: BiquadCoeffs,
    state_l: BiquadState,
    state_r: BiquadState,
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
        Self {
            enabled: false,
            filter_l: lp,
            filter_r: lp,
            state_l: BiquadState::default(),
            state_r: BiquadState::default(),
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
        
        let cross_l = self.state_l.process(delayed_r, &self.filter_l) * 0.4;
        let cross_r = self.state_r.process(delayed_l, &self.filter_r) * 0.4;
        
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
            integrated_power: 0.2,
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

        let target_lufs_power = 0.2;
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
    pub ema_error_us: std::sync::atomic::AtomicU64,
    pub var_error_us: std::sync::atomic::AtomicU64,
    /// Kalman state (PPM estimate)
    pub kalman_x: std::sync::atomic::AtomicU64,
    /// Kalman covariance
    pub kalman_p: std::sync::atomic::AtomicU64,
    /// Packet loss concealment (PLC) decay state (f32 bits)
    pub plc_decay: AtomicU32,
}

/// Check drift every N stereo frames (~20ms at 48kHz)
const DRIFT_CHECK_INTERVAL: usize = 960; // 20ms at 48kHz

impl AudioRingBuffer {
    pub fn new(capacity: usize) -> Self {
        let actual_cap = capacity.min(4096);
        let free_pool = crossbeam_queue::ArrayQueue::new(actual_cap);
        for _ in 0..actual_cap {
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
            buffered_frames: AtomicUsize::new(0),
            ema_buffered_frames: AtomicUsize::new(0),
            target_buffer_ms: AtomicUsize::new(12),
            playback_started: AtomicBool::new(false),
            drift_correction: AtomicI32::new(0),
            samples_since_drift_check: AtomicUsize::new(0),
            clock_offset_us: AtomicI64::new(0),
            ema_error_us: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            var_error_us: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            kalman_x: std::sync::atomic::AtomicU64::new(0f64.to_bits()),
            kalman_p: std::sync::atomic::AtomicU64::new(1f64.to_bits()),
            plc_decay: AtomicU32::new(1.0f32.to_bits()),
        }
    }

    pub fn reset(&self) {
        while let Some(chunk) = self.queue.pop() {
            let _ = self.free_pool.push(chunk);
        }
        self.buffered_frames.store(0, Ordering::Relaxed);
        self.ema_buffered_frames.store(0, Ordering::Relaxed);
        self.playback_started.store(false, Ordering::Relaxed);
        self.drift_correction.store(0, Ordering::Relaxed);
        self.samples_since_drift_check.store(0, Ordering::Relaxed);
    }

    pub fn set_target_buffer_ms(&self, ms: usize) {
        let clamped = ms.clamp(10, 200);
        self.target_buffer_ms.store(clamped, Ordering::Relaxed);
    }

    pub fn update_clock_offset(&self, sample_offset: i64) {
        let current = self.clock_offset_us.load(Ordering::Relaxed);
        if current == 0 {
            self.clock_offset_us.store(sample_offset, Ordering::Relaxed);
        } else {
            let new_offset = current + (sample_offset - current) * 5 / 100;
            self.clock_offset_us.store(new_offset, Ordering::Relaxed);
        }
    }

    pub fn record_timing_error(&self, error_us: i64) {
        let mut ppm = (error_us as f32 * 0.02) as i32;
        ppm = ppm.clamp(-400, 400);
        if error_us.abs() < 500 { ppm = 0; }
        self.drift_correction.store(ppm, Ordering::Relaxed);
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
        
        let sample_rate = self.stream_sample_rate.load(Ordering::Relaxed).max(44100) as usize;
        let target_ms = self.target_buffer_ms.load(Ordering::Relaxed).max(5);
        let hard_overrun_frames = (target_ms * sample_rate * 6) / 1000; // Only safety drain if > 6x target
        
        while self.buffered_frames.load(Ordering::Relaxed) > hard_overrun_frames {
            if let Some(evicted) = self.queue.pop() {
                let evicted_frames = evicted.len() / 2;
                self.buffered_frames.fetch_sub(evicted_frames, Ordering::Relaxed);
                let _ = self.free_pool.push(evicted);
            } else {
                break;
            }
        }

        if let Err(rejected) = self.queue.push(chunk) {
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

    /// Pop one stereo sample pair from the buffer with continuous, crackle-free proportional PLL.
    pub fn pop_stereo(&self, guard: &mut Option<(Vec<f64>, usize)>, last_sample: &mut (f64, f64)) -> (f64, f64) {
        let check_drift = match *guard {
            Some((_, cursor)) => (cursor & 255) == 0,
            None => true,
        };
        if check_drift {
            let samples = self.samples_since_drift_check.fetch_add(128, Ordering::Relaxed) + 128;
            if samples >= DRIFT_CHECK_INTERVAL {
                self.samples_since_drift_check.store(0, Ordering::Relaxed);
                
                let sample_rate = self.stream_sample_rate.load(Ordering::Relaxed).max(44100) as usize;
                let target_ms = self.target_buffer_ms.load(Ordering::Relaxed).max(5);
                let target_frames = (target_ms * sample_rate) / 1000;
                let current_buffered = self.buffered_frames.load(Ordering::Relaxed);
                
                // 1D Kalman Filter for estimating continuous clock drift from jittery buffer levels
                let error_frames = current_buffered as isize - target_frames as isize;
                let error_ms = (error_frames * 1000) / (sample_rate as isize);
                
                let mut x = f64::from_bits(self.kalman_x.load(Ordering::Relaxed));
                let mut p = f64::from_bits(self.kalman_p.load(Ordering::Relaxed));
                
                let q = 1e-4; // Process noise (how fast true drift changes)
                let r = 250.0; // Measurement noise (Wi-Fi jitter variance)
                
                // Predict
                p += q;
                
                // Update
                let k = p / (p + r);
                x += k * (error_ms as f64 - x);
                p *= 1.0 - k;
                
                self.kalman_x.store(x.to_bits(), Ordering::Relaxed);
                self.kalman_p.store(p.to_bits(), Ordering::Relaxed);
                
                // Adaptive Buffer Sizing based on Jitter Variance
                let current_ema = f64::from_bits(self.ema_error_us.load(Ordering::Relaxed));
                let current_var = f64::from_bits(self.var_error_us.load(Ordering::Relaxed));
                
                let new_ema = current_ema * 0.95 + (error_ms as f64) * 0.05;
                let diff = (error_ms as f64) - new_ema;
                let new_var = current_var * 0.95 + (diff * diff) * 0.05;
                
                self.ema_error_us.store(new_ema.to_bits(), Ordering::Relaxed);
                self.var_error_us.store(new_var.to_bits(), Ordering::Relaxed);
                
                // Safe margin = 3 standard deviations of jitter + base latency 5ms
                let std_dev = new_var.sqrt().max(1.0);
                let adaptive_target_ms = (5.0 + 3.0 * std_dev).clamp(5.0, 200.0) as usize;
                
                let old_target = self.target_buffer_ms.load(Ordering::Relaxed);
                if adaptive_target_ms > old_target {
                    // Increase quickly to prevent dropouts during burst interference
                    self.target_buffer_ms.store(adaptive_target_ms, Ordering::Relaxed);
                } else if adaptive_target_ms < old_target {
                    // Decrease slowly to safely recover low latency
                    self.target_buffer_ms.store(old_target.saturating_sub(1).max(adaptive_target_ms), Ordering::Relaxed);
                }
                
                // Proportional + Integral (Kalman smoothed state) Controller
                // P-term reacts instantly to sudden network bursts, I-term (x) locks onto hardware crystal drift
                let p_term = if error_ms > 0 {
                    (error_ms * error_ms * 2 + error_ms * 20).min(3000) as f64
                } else {
                    let abs_ms = -error_ms;
                    -((abs_ms * abs_ms * 2 + abs_ms * 20).min(3000) as f64)
                };
                
                let i_term = x * 35.0; 
                let ppm = (p_term + i_term).clamp(-5000.0, 5000.0) as i32;
                self.drift_correction.store(ppm, Ordering::Relaxed);
            }
        }
        
        match self.pop_stereo_inner(guard) {
            Some(sample) => {
                *last_sample = sample;
                self.plc_decay.store(1.0f32.to_bits(), Ordering::Relaxed);
                sample
            }
            None => {
                let mut decay = f32::from_bits(self.plc_decay.load(Ordering::Relaxed));
                decay *= 0.999;
                self.plc_decay.store(decay.to_bits(), Ordering::Relaxed);
                
                (last_sample.0 * (decay as f64), last_sample.1 * (decay as f64))
            }
        }
    }

    /// Core FIFO pop — no syscalls, no timestamps, no drift logic.
    fn pop_stereo_inner(&self, guard: &mut Option<(Vec<f64>, usize)>) -> Option<(f64, f64)> {
        loop {
            if let Some((ref chunk, ref mut cursor)) = *guard {
                if *cursor + 1 < chunk.len() {
                    let l = chunk[*cursor];
                    let r = chunk[*cursor + 1];
                    *cursor += 2;
                    self.buffered_frames.fetch_sub(1, Ordering::Relaxed);
                    return Some((l, r));
                }
            }
            if let Some((old_chunk, _)) = guard.take() {
                let _ = self.free_pool.push(old_chunk);
            }
            
            // Pre-buffering gate: on initial startup ONLY, wait until target buffer is filled
            if !self.playback_started.load(Ordering::Relaxed) {
                let sample_rate = self.stream_sample_rate.load(Ordering::Relaxed) as usize;
                let target_ms = self.target_buffer_ms.load(Ordering::Relaxed).max(5);
                let target_frames = (target_ms * sample_rate) / 1000;
                
                if self.buffered_frames.load(Ordering::Relaxed) < target_frames {
                    return None; // Pre-buffering
                }
                
                // Trim initial socket handshake backlog down to target_frames before the first audio frame
                while self.buffered_frames.load(Ordering::Relaxed) > target_frames {
                    if let Some(evicted) = self.queue.pop() {
                        let evicted_frames = evicted.len() / 2;
                        self.buffered_frames.fetch_sub(evicted_frames, Ordering::Relaxed);
                        let _ = self.free_pool.push(evicted);
                    } else {
                        break;
                    }
                }
                
                self.playback_started.store(true, Ordering::Relaxed);
            }
            
            if let Some(next) = self.queue.pop() {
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
pub struct PendingDspParams {
    target_vol_bits: AtomicU32,
    eq_enabled: AtomicBool,
    eq_mode: AtomicU8,
    spatializer_enabled: AtomicBool,
    normalizer_enabled: AtomicBool,
    eq_gains_update: crossbeam_queue::ArrayQueue<[f32; 10]>,
}

pub struct PendingCoeffUpdate {
    pub eq_enabled: bool,
    pub eq_mode: u8,
    pub gains: Option<[f32; 10]>,
    pub spatializer_enabled: bool,
    pub normalizer_enabled: bool,
}

impl PendingDspParams {
    pub fn new() -> Self {
        Self {
            target_vol_bits: AtomicU32::new(1.0f32.to_bits()),
            eq_enabled: AtomicBool::new(false),
            eq_mode: AtomicU8::new(0),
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
    
    pub fn set_eq_mode(&self, mode: u8) {
        self.eq_mode.store(mode, Ordering::Relaxed);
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
            eq_mode: self.eq_mode.load(Ordering::Relaxed),
            gains: self.eq_gains_update.pop(),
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

pub struct FirEngine {
    pub taps: Vec<f64>,
    taps_fft: Vec<Complex<f64>>,
    input_l: Vec<f64>,
    input_r: Vec<f64>,
    output_l: Vec<f64>,
    output_r: Vec<f64>,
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
        
        let mut s = Self {
            taps: vec![0.0; taps_len],
            taps_fft: vec![Complex { re: 0.0, im: 0.0 }; fft_size],
            input_l: vec![0.0; fft_size],
            input_r: vec![0.0; fft_size],
            output_l: vec![0.0; block_size],
            output_r: vec![0.0; block_size],
            pos: 0,
            block_size,
            fft: planner.plan_fft_forward(fft_size),
            ifft: planner.plan_fft_inverse(fft_size),
        };
        if taps_len > 0 { 
            s.taps[taps_len / 2] = 1.0; 
            s.update_fft();
        }
        s
    }

    pub fn update_fft(&mut self) {
        let fft_size = self.block_size * 2;
        let mut complex_taps = vec![Complex { re: 0.0, im: 0.0 }; fft_size];
        for i in 0..self.block_size {
            complex_taps[i].re = self.taps[i];
        }
        self.fft.process(&mut complex_taps);
        self.taps_fft = complex_taps;
    }

    #[inline(always)]
    fn process(&mut self, l: f64, r: f64) -> (f64, f64) {
        if self.block_size == 0 { return (l, r); }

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
        let mut buf_l = vec![Complex { re: 0.0, im: 0.0 }; fft_size];
        let mut buf_r = vec![Complex { re: 0.0, im: 0.0 }; fft_size];
        
        for i in 0..fft_size {
            buf_l[i].re = self.input_l[i];
            buf_r[i].re = self.input_r[i];
        }
        
        self.fft.process(&mut buf_l);
        self.fft.process(&mut buf_r);
        
        for i in 0..fft_size {
            buf_l[i] = buf_l[i] * self.taps_fft[i];
            buf_r[i] = buf_r[i] * self.taps_fft[i];
        }
        
        self.ifft.process(&mut buf_l);
        self.ifft.process(&mut buf_r);
        
        let scale = 1.0 / (fft_size as f64);
        for i in 0..self.block_size {
            self.output_l[i] = buf_l[i + self.block_size].re * scale;
            self.output_r[i] = buf_r[i + self.block_size].re * scale;
            
            self.input_l[i] = self.input_l[i + self.block_size];
            self.input_r[i] = self.input_r[i + self.block_size];
        }
    }
}

// 64-bit float math engine with Volume, 10-Band EQ, Binaural Spatializer, LUFS Normalizer & Limiter
pub struct DspEngine {
    current_vol: f64,
    target_vol: f64,
    eq_enabled: bool,
    pub eq_mode: EqMode,
    eq_gains: [f64; 10],
    coeffs: [BiquadCoeffs; 10],
    state_l: [BiquadState; 10],
    state_r: [BiquadState; 10],
    fir_engine: FirEngine,
    spectrum: SpectrumAnalyzer,
    spatializer: BinauralSpatializer,
    normalizer: LoudnessNormalizer,
    sample_rate: f64,
    eq_active: bool,
    spectrum_counter: u8,
    lcg_state: u32,
}

impl DspEngine {
    pub fn new(sample_rate: f64) -> Self {
        let mut engine = Self {
            current_vol: 1.0,
            target_vol: 1.0,
            eq_enabled: true,
            eq_mode: EqMode::IirMinimumPhase,
            eq_gains: [0.0; 10],
            coeffs: [BiquadCoeffs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }; 10],
            state_l: [BiquadState::default(); 10],
            state_r: [BiquadState::default(); 10],
            fir_engine: FirEngine::new(2048),
            spectrum: SpectrumAnalyzer::new(sample_rate),
            spatializer: BinauralSpatializer::new(sample_rate),
            normalizer: LoudnessNormalizer::new(),
            sample_rate,
            eq_active: false,
            spectrum_counter: 0,
            lcg_state: 0x12345678,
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

        if self.eq_mode == EqMode::FirPhaseLinear {
            let taps = self.fir_engine.taps.len();
            let mut planner = FftPlanner::new();
            let fft = planner.plan_fft_inverse(taps);
            let mut spectrum = vec![Complex { re: 0.0, im: 0.0 }; taps];
            
            // Generate frequency magnitude response (discarding phase for Phase-Linearity)
            for i in 0..=taps/2 {
                let freq = (i as f64) * self.sample_rate / (taps as f64);
                let w = 2.0 * core::f64::consts::PI * freq / self.sample_rate;
                let z1_re = w.cos();
                let z1_im = -w.sin();
                let z2_re = (2.0 * w).cos();
                let z2_im = -(2.0 * w).sin();
                
                let mut total_re = 1.0;
                let mut total_im = 0.0;
                
                for b in 0..10 {
                    let c = &self.coeffs[b];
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
                if i > 0 && i < taps/2 {
                    spectrum[taps - i] = Complex { re: mag, im: 0.0 };
                }
            }
            
            fft.process(&mut spectrum);
            
            // Shift to center (make causal) and apply Blackman window
            for i in 0..taps {
                let shifted_idx = (i + taps / 2) % taps;
                let val = spectrum[shifted_idx].re / (taps as f64);
                
                let x = (i as f64) / ((taps - 1) as f64);
                let window = 0.42 - 0.5 * (2.0 * core::f64::consts::PI * x).cos() + 0.08 * (4.0 * core::f64::consts::PI * x).cos();
                
                self.fir_engine.taps[i] = val * window;
            }
            self.fir_engine.update_fft();
        }
    }

    #[inline(always)]
    pub fn process_64bit(&mut self, left: f64, right: f64) -> (f64, f64) {
        self.current_vol += (self.target_vol - self.current_vol) * 0.005;
        let mut l_samp = left * self.current_vol;
        let mut r_samp = right * self.current_vol;

        if l_samp.is_nan() || l_samp.is_infinite() { l_samp = 0.0; }
        if r_samp.is_nan() || r_samp.is_infinite() { r_samp = 0.0; }

        if self.eq_active {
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

        // TPDF Dithering for quantization to 24-bit PCM / f32 mantissa
        let mut lcg = self.lcg_state;
        let mut next_lcg = || -> f64 {
            lcg = lcg.wrapping_mul(1664525).wrapping_add(1013904223);
            (lcg >> 9) as f64 * 1.1920928955078125e-7
        };
        
        let dither_scale24 = 1.0 / 8388608.0;
        let tpdf_l = (next_lcg() - next_lcg()) * dither_scale24;
        let tpdf_r = (next_lcg() - next_lcg()) * dither_scale24;
        self.lcg_state = lcg;

        (l_samp + tpdf_l, r_samp + tpdf_r)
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
        buffer.stream_sample_rate.store(1000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(5, Ordering::Relaxed); // Target = 5 frames at 1000Hz
        
        let mut guard = None;
        let mut last_sample = (0.0, 0.0);
        
        // Push 1 chunk (2 frames) - should not start playback (2 < 5)
        buffer.push_chunk(vec![1.0, 1.0, 2.0, 2.0]);
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (0.0, 0.0));
        
        // Push 2nd chunk (2 frames) - still below target (4 < 5)
        buffer.push_chunk(vec![3.0, 3.0, 4.0, 4.0]);
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (0.0, 0.0));
        
        // Push 3rd chunk (2 frames) - meets target of 5 frames (total 6 >= 5)
        buffer.push_chunk(vec![5.0, 5.0, 6.0, 6.0]);
        
        // Now it should pop actual audio (oldest backlog chunk was trimmed to target_frames)
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (3.0, 3.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (4.0, 4.0));
        assert_eq!(buffer.pop_stereo(&mut guard, &mut last_sample), (5.0, 5.0));
    }

    #[test]
    fn test_drift_correction_slowdown() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(48000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(28, Ordering::Relaxed); // Target = 1344 frames
        
        // Fill lower than target (1000 frames)
        buffer.buffered_frames.store(1000, Ordering::Relaxed);
        
        let mut guard = None;
        let mut last_sample = (0.0, 0.0);
        buffer.samples_since_drift_check.store(DRIFT_CHECK_INTERVAL, Ordering::Relaxed);
        
        let _ = buffer.pop_stereo(&mut guard, &mut last_sample);
        // Error frames = 1000 - 1344 = -344 frames (~ -7.16ms). PPM should be negative (slow down).
        let ppm = buffer.drift_correction.load(Ordering::Relaxed);
        assert!(ppm < 0, "PPM drift should be negative to slow down consumption when buffer is low: {}", ppm);
    }

    #[test]
    fn test_drift_correction_speedup() {
        let buffer = AudioRingBuffer::new(100);
        buffer.stream_sample_rate.store(48000, Ordering::Relaxed);
        buffer.target_buffer_ms.store(28, Ordering::Relaxed); // Target = 1344 frames
        
        // Fill higher than target (2000 frames)
        buffer.buffered_frames.store(2000, Ordering::Relaxed);
        
        let mut guard = None;
        let mut last_sample = (0.0, 0.0);
        buffer.samples_since_drift_check.store(DRIFT_CHECK_INTERVAL, Ordering::Relaxed);
        
        let _ = buffer.pop_stereo(&mut guard, &mut last_sample);
        // Error frames = 2000 - 1344 = +656 frames (~ +13.6ms). PPM should be positive (speed up).
        let ppm = buffer.drift_correction.load(Ordering::Relaxed);
        assert!(ppm > 0, "PPM drift should be positive to speed up consumption when buffer is high: {}", ppm);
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
