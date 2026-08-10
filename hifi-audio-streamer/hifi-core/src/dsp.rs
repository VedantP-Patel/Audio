use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};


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

// OPT-1: Bulk chunk ring buffer.
// Instead of one atomic queue op per SAMPLE (~96k ops/sec at 48kHz stereo),
// we queue entire decoded PACKET chunks. The UDP thread pushes one Arc<Vec<f32>>
// per packet; the Oboe callback pops one chunk and drains it sample-by-sample
// using a cursor, requiring only ~N_packets atomic ops/sec (typically <500).
//
// The stereo layout is interleaved: [L0, R0, L1, R1, ...].
// Each element in the ArrayQueue is an Arc so the push is one pointer copy.
pub struct AudioRingBuffer {
    pub free_pool: crossbeam_queue::ArrayQueue<Vec<f64>>,
    pub queue: crossbeam_queue::ArrayQueue<Vec<f64>>,
    pub jitter_level: AtomicUsize,
    pub packets_recv: AtomicUsize,
    pub dropped_frames: AtomicUsize,
    pub is_dsd_active: AtomicBool,
    pub min_buffer_frames: AtomicUsize,
    pub is_buffering: AtomicBool,
    pub buffered_frames: AtomicUsize,
    pub pi_integral_bits: AtomicU64,
    pub stable_frames: AtomicUsize,
    pub last_l: AtomicU64,
    pub last_r: AtomicU64,
    pub last_seq: AtomicU32,
    pub fec_recovered: AtomicUsize,
    pub stream_sample_rate: AtomicU32,
    pub stream_bit_depth: AtomicU8,
}

impl AudioRingBuffer {
    pub fn new(capacity: usize) -> Self {
        // capacity = number of CHUNKS (packets), not samples
        let free_pool = crossbeam_queue::ArrayQueue::new(capacity);
        for _ in 0..capacity {
            let _ = free_pool.push(Vec::with_capacity(960));
        }
        Self {
            free_pool,
            queue: crossbeam_queue::ArrayQueue::new(capacity),
            jitter_level: AtomicUsize::new(0),
            packets_recv: AtomicUsize::new(0),
            dropped_frames: AtomicUsize::new(0),
            is_dsd_active: AtomicBool::new(false),
            min_buffer_frames: AtomicUsize::new(960), // Start with 20ms buffer target
            is_buffering: AtomicBool::new(true),
            buffered_frames: AtomicUsize::new(0),
            pi_integral_bits: AtomicU64::new(0f64.to_bits()),
            stable_frames: AtomicUsize::new(0),
            last_l: AtomicU64::new(0f64.to_bits()),
            last_r: AtomicU64::new(0f64.to_bits()),
            last_seq: AtomicU32::new(0),
            fec_recovered: AtomicUsize::new(0),
            stream_sample_rate: AtomicU32::new(48000),
            stream_bit_depth: AtomicU8::new(1), // Default to f32 (flag 1)
        }
    }

    pub fn get_free_chunk(&self, capacity_needed: usize) -> Vec<f64> {
        match self.free_pool.pop() {
            Some(mut v) => {
                v.clear();
                if v.capacity() < capacity_needed {
                    v.reserve_exact(capacity_needed - v.capacity());
                }
                v
            }
            None => Vec::with_capacity(capacity_needed)
        }
    }

    /// Push a full decoded stereo chunk (interleaved f64 L/R pairs) into the queue.
    /// OPT-5: On overflow, pop the OLDEST chunk (instead of dropping the NEWEST),
    /// so time ordering is preserved and we minimise phase discontinuities.
    pub fn push_chunk(&self, chunk: Vec<f64>) {
        let frames = chunk.len() / 2;
        if let Err(rejected) = self.queue.push(chunk) {
            // Queue full — evict oldest to keep newest data
            if let Some(evicted) = self.queue.pop() {
                self.buffered_frames.fetch_sub(evicted.len() / 2, Ordering::Relaxed);
                let _ = self.free_pool.push(evicted);
            }
            self.dropped_frames.fetch_add(1, Ordering::Relaxed);
            let _ = self.queue.push(rejected);
        } else {
            self.buffered_frames.fetch_add(frames, Ordering::Relaxed);
        }
        self.jitter_level.store(self.queue.len(), Ordering::Release);
        
        // Unblock buffering if we reached the min threshold
        if self.is_buffering.load(Ordering::Acquire) {
            if self.buffered_frames.load(Ordering::Relaxed) >= self.min_buffer_frames.load(Ordering::Relaxed) {
                self.is_buffering.store(false, Ordering::Release);
            }
        }
    }

    /// Backward-compat helper used by the Oboe callback to pop one stereo frame.
    /// Drains the current chunk cursor; fetches next chunk when exhausted.
    /// OPT-3: Adaptive PI jitter controller adjusts the minimum fill threshold.

    /// Pulls a stereo frame using the caller's locally stored chunk to avoid locking per sample.
    pub fn pop_stereo(&self, guard: &mut Option<(Vec<f64>, usize)>) -> (f64, f64) {
        // Hard latency clamp: raised from 4800→9600 frames (200ms) to reduce frequency of
        // abrupt chunk-discontinuity spikes. The old 100ms threshold fired too often on Wi-Fi,
        // causing hard time-splices audible as loud clicks.
        // Hard latency clamp: raised to 9600 frames (200ms) to prevent it from constantly fighting
        // the PLL target if the target reaches its 4800-frame (100ms) maximum clamp.
        if self.buffered_frames.load(Ordering::Relaxed) > 9600 {
            while self.buffered_frames.load(Ordering::Relaxed) > 9600 {
                if let Some(chunk) = self.queue.pop() {
                    let frames = chunk.len() / 2;
                    self.buffered_frames.fetch_sub(frames, Ordering::Relaxed);
                } else {
                    break;
                }
            }
            *guard = None; // Reset the current partial chunk
        }

        if self.is_buffering.load(Ordering::Acquire) {
            // Return silence on underrun — not the last sample. Returning the last decoded sample
            // creates a "stuck sample" artifact (click/pop) when silence follows a loud transient.
            return (0.0, 0.0);
        }

        // --- OPT-3: PI controller for adaptive jitter ---
        let min = self.min_buffer_frames.load(Ordering::Relaxed);
        let frames_left = self.buffered_frames.load(Ordering::Relaxed);



        // Shrink aggressively: 480 frames (10ms) per 300ms stability window (14400 frames).
        // This recovers latency much faster (33ms/sec) than the old 5ms/sec logic.
        let stable = self.stable_frames.fetch_add(1, Ordering::Relaxed);
        if stable > 14400 && min > 960 {
            self.min_buffer_frames.store(min.saturating_sub(480).max(960), Ordering::Relaxed);
            self.stable_frames.store(0, Ordering::Relaxed);
        }

        loop {
            if let Some((ref chunk, ref mut cursor)) = *guard {
                if *cursor + 1 < chunk.len() {
                    let l = chunk[*cursor];
                    let r = chunk[*cursor + 1];
                    *cursor += 2;
                    self.buffered_frames.fetch_sub(1, Ordering::Relaxed);
                    self.last_l.store(l.to_bits(), Ordering::Relaxed);
                    self.last_r.store(r.to_bits(), Ordering::Relaxed);
                    return (l, r);
                }
            }
            // Current chunk exhausted — fetch next one
            match self.queue.pop() {
                Some(next) => {
                    self.jitter_level.store(self.queue.len(), Ordering::Release);
                    if let Some((old_chunk, _)) = guard.replace((next, 0)) {
                        let _ = self.free_pool.push(old_chunk);
                    }
                }
                None => {
                    // Underrun: run out of chunks!
                    // Increase target buffer by 480 frames (10ms) clamped to 4800 (100ms)
                    let new_min = (min + 480).min(4800);
                    self.min_buffer_frames.store(new_min, Ordering::Relaxed);
                    self.stable_frames.store(0, Ordering::Relaxed);
                    self.is_buffering.store(true, Ordering::Release);
                    return (0.0, 0.0);
                }
            }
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
        self.current_vol += (self.target_vol - self.current_vol) * 0.001;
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
                // Fast cubic knee
                x.signum() * (0.88 + 0.12 * (1.0 - (1.0 - (x.abs() - 0.88) / 0.12).powi(3)))
            } else { x }
        };
        
        l_samp = limit(l_samp);
        r_samp = limit(r_samp);

        if l_samp.is_nan() || l_samp.is_infinite() { l_samp = 0.0; }
        if r_samp.is_nan() || r_samp.is_infinite() { r_samp = 0.0; }

        (l_samp, r_samp)
    }

    pub fn get_fft_spectrum(&self) -> [f32; 16] {
        self.spectrum.band_energies
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Pcm16 = 0,
    Float32 = 1,
    Pcm32 = 2,
    Float64 = 3,
    Pcm24 = 4,
}

impl AudioFormat {
    pub fn from_tag(tag: u8) -> Self {
        match tag & 0x0F {
            0 => AudioFormat::Pcm16,
            2 => AudioFormat::Pcm32,
            3 => AudioFormat::Float64,
            4 => AudioFormat::Pcm24,
            _ => AudioFormat::Float32,
        }
    }
}

pub fn decode_and_push(payload: &[u8], format: AudioFormat, ring: &AudioRingBuffer) {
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

