#![cfg(target_os = "android")]
#![allow(non_snake_case)]

use jni::JNIEnv;
use jni::objects::{JClass, JFloatArray, JString};
use jni::sys::{jlong, jint, jfloat, jboolean};
use oboe::{AudioStream, AudioStreamBuilder, PerformanceMode, SharingMode, AudioOutputCallback, DataCallbackResult, Stereo, AudioOutputStream, AudioStreamBase, AudioStreamSafe};
mod asrc;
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
struct AudioRingBuffer {
    free_pool: crossbeam_queue::ArrayQueue<Vec<f64>>,
    queue: crossbeam_queue::ArrayQueue<Vec<f64>>,
    current_chunk: Mutex<Option<(Vec<f64>, usize)>>,
    jitter_level: AtomicUsize,
    packets_recv: AtomicUsize,
    dropped_frames: AtomicUsize,
    is_dsd_active: AtomicBool,
    min_buffer_frames: AtomicUsize,
    is_buffering: AtomicBool,
    buffered_frames: AtomicUsize,
    pi_integral_bits: AtomicU64,
    stable_frames: AtomicUsize,
    last_l: AtomicU64,
    last_r: AtomicU64,
    last_seq: AtomicU32,
    fec_recovered: AtomicUsize,
    stream_sample_rate: AtomicU32,
    stream_bit_depth: AtomicU8,
}

impl AudioRingBuffer {
    fn new(capacity: usize) -> Self {
        // capacity = number of CHUNKS (packets), not samples
        let free_pool = crossbeam_queue::ArrayQueue::new(capacity);
        for _ in 0..capacity {
            let _ = free_pool.push(Vec::with_capacity(960));
        }
        Self {
            free_pool,
            queue: crossbeam_queue::ArrayQueue::new(capacity),
            current_chunk: Mutex::new(None),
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

    fn get_free_chunk(&self, capacity_needed: usize) -> Vec<f64> {
        match self.free_pool.pop() {
            Some(mut v) => {
                v.clear();
                v
            }
            None => Vec::with_capacity(capacity_needed)
        }
    }

    /// Push a full decoded stereo chunk (interleaved f64 L/R pairs) into the queue.
    /// OPT-5: On overflow, pop the OLDEST chunk (instead of dropping the NEWEST),
    /// so time ordering is preserved and we minimise phase discontinuities.
    fn push_chunk(&self, chunk: Vec<f64>) {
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
    }

    /// Pulls a stereo frame using an already acquired MutexGuard to avoid locking per sample.
    fn pop_stereo_with_guard(&self, guard: &mut Option<(Vec<f64>, usize)>) -> (f64, f64) {
        // Task 4: Hard Latency Clamp
        // If a massive network spike causes the buffer to exceed 100ms, drop chunks instantly.
        if self.buffered_frames.load(Ordering::Relaxed) > 4800 {
            while self.buffered_frames.load(Ordering::Relaxed) > 4800 {
                if let Some(chunk) = self.queue.pop() {
                    let frames = chunk.len() / 2;
                    self.buffered_frames.fetch_sub(frames, Ordering::Relaxed);
                } else {
                    break;
                }
            }
            if let Some((chunk, idx)) = guard.as_ref() {
                let remaining = (chunk.len() - idx) / 2;
                self.buffered_frames.fetch_sub(remaining, Ordering::Relaxed);
            }
            *guard = None; // Reset the current partial chunk
        }

        if self.is_buffering.load(Ordering::Acquire) {
            let l = f64::from_bits(self.last_l.load(Ordering::Relaxed));
            let r = f64::from_bits(self.last_r.load(Ordering::Relaxed));
            return (l, r);
        }

        // --- OPT-3: PI controller for adaptive jitter ---
        let min = self.min_buffer_frames.load(Ordering::Relaxed);
        let frames_left = self.buffered_frames.load(Ordering::Relaxed);

        if frames_left == 0 {
            // Underrun: increase buffer by 48 frames (1ms) clamped to 4800 (100ms)
            let new_min = (min + 48).min(4800);
            self.min_buffer_frames.store(new_min, Ordering::Relaxed);
            self.stable_frames.store(0, Ordering::Relaxed);
            self.is_buffering.store(true, Ordering::Release);
            let l = f64::from_bits(self.last_l.load(Ordering::Relaxed));
            let r = f64::from_bits(self.last_r.load(Ordering::Relaxed));
            return (l, r);
        }

        // Task 3: Smooth buffer recovery.
        // If we have delivered audio stably for 1 full second (48000 frames) without underrunning,
        // we carefully shrink the minimum buffer target by 1ms (48 frames) to pull 
        // the latency back down to the 20ms baseline (960 frames) smoothly.
        let stable = self.stable_frames.fetch_add(1, Ordering::Relaxed);
        if stable > 48000 && min > 960 {
            self.min_buffer_frames.store(min.saturating_sub(48).max(960), Ordering::Relaxed);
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
                    self.is_buffering.store(true, Ordering::Release);
                    let l = f64::from_bits(self.last_l.load(Ordering::Relaxed));
                    let r = f64::from_bits(self.last_r.load(Ordering::Relaxed));
                    return (l, r);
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
struct PendingDspParams {
    // Volume stored as f32 bits in an AtomicU32 (lock-free, no mutex needed)
    target_vol_bits: AtomicU32,
    // EQ/DSP structural changes are infrequent — wrapped in Mutex for safety
    pending_coeffs: Mutex<Option<PendingCoeffUpdate>>,
}

struct PendingCoeffUpdate {
    eq_enabled: bool,
    gains: [f32; 10],
    spatializer_enabled: bool,
    normalizer_enabled: bool,
}

impl PendingDspParams {
    fn new() -> Self {
        Self {
            target_vol_bits: AtomicU32::new(1.0f32.to_bits()),
            pending_coeffs: Mutex::new(None),
        }
    }

    fn set_volume(&self, vol: f32) {
        self.target_vol_bits.store(vol.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    fn get_volume(&self) -> f32 {
        f32::from_bits(self.target_vol_bits.load(Ordering::Relaxed))
    }

    fn set_dsp_update(&self, update: PendingCoeffUpdate) {
        if let Ok(mut guard) = self.pending_coeffs.lock() {
            *guard = Some(update);
        }
    }

    fn take_pending_update(&self) -> Option<PendingCoeffUpdate> {
        // Non-blocking: if another thread holds the lock, skip this cycle
        self.pending_coeffs.try_lock().ok()?.take()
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

struct EngineContext {
    stream: oboe::AudioStreamAsync<oboe::Output, MyAudioCallback>,
    is_running: Arc<AtomicBool>,
    conn_state: Arc<AtomicUsize>,
    ring: Arc<AudioRingBuffer>,
    dsp_mutex: Arc<Mutex<DspEngine>>,
    // C6 FIX: Lock-free DSP parameter channel shared with JNI setters
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    // C1 FIX: Store the UDP thread handle so stopEngine can join it before freeing memory
    udp_thread: Option<JoinHandle<()>>,
    e2ee_key: Arc<RwLock<Option<[u8; 32]>>>,
}

struct MyAudioCallback {
    ring: Arc<AudioRingBuffer>,
    dsp: Arc<Mutex<DspEngine>>,
    // C6 FIX: Read hot-path volume atomically without locking the DSP mutex
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    asrc: Option<asrc::AsrcPllEngine>,
    smoothed_buffered_frames: f32,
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
            
            // EMA smoothing: filter out the sawtooth pattern of packet arrivals
            // Alpha = 0.05 gives heavy smoothing so the PLL chases the true average, not the packet jitter.
            self.smoothed_buffered_frames += (raw_buffered - self.smoothed_buffered_frames) * 0.05;
            
            let target = self.ring.min_buffer_frames.load(Ordering::Relaxed) as f32;
            let error = self.smoothed_buffered_frames - target;
            
            // Task 3: Linear ASRC Drainage (Studio Quality)
            // Use a linear proportional scale for the PLL drift to lock exactly onto the target latency.
            // A strict +/- 500 PPM clamp ensures that pitch adjustments are absolutely inaudible.
            let ppm = error * 1.5; 
            let clamped_ppm = ppm.clamp(-500.0, 500.0);
            asrc_engine.set_ppm_offset(clamped_ppm);
        }

        if let Ok(mut dsp) = self.dsp.try_lock() {
            let new_vol = self.pending_params.get_volume();
            dsp.set_target_volume(new_vol);

            if let Some(update) = self.pending_params.take_pending_update() {
                dsp.set_eq_enabled(update.eq_enabled);
                dsp.set_eq_gains(&update.gains);
                dsp.set_spatializer_enabled(update.spatializer_enabled);
                dsp.set_normalizer_enabled(update.normalizer_enabled);
            }

            let mut max_amp: f32 = 0.0;
            let asrc_engine = self.asrc.as_mut().unwrap();
            
            // Acquire the chunk Mutex EXACTLY ONCE per block instead of per sample!
            let mut guard = self.ring.current_chunk.try_lock().ok();
            
            for frame in audio_data.iter_mut() {
                let (l_f64, r_f64) = asrc_engine.process_sample(|| {
                    if let Some(ref mut g) = guard {
                        self.ring.pop_stereo_with_guard(g)
                    } else {
                        (0.0, 0.0) // Safe fallback if mutex is contested
                    }
                });
                
                let (proc_l, proc_r) = dsp.process_64bit(l_f64, r_f64);
                
                frame.0 = proc_l as f32;
                frame.1 = proc_r as f32;

                let amp = frame.0.abs().max(frame.1.abs());
                if amp > max_amp { max_amp = amp; }
            }

            let prev = f32::from_bits(self.visualizer_data.load(Ordering::Relaxed));
            let new_val = if max_amp > prev { max_amp } else { prev * 0.9 };
            self.visualizer_data.store(new_val.to_bits(), Ordering::Relaxed);
        } else {
            let asrc_engine = self.asrc.as_mut().unwrap();
            let mut guard = self.ring.current_chunk.try_lock().ok();
            for frame in audio_data.iter_mut() {
                let (l, r) = asrc_engine.process_sample(|| {
                    if let Some(ref mut g) = guard {
                        self.ring.pop_stereo_with_guard(g)
                    } else {
                        (0.0, 0.0)
                    }
                });
                frame.0 = l as f32;
                frame.1 = r as f32;
            }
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

    let payload_start = 16usize;
    let full_payload = &packet[payload_start..];

    // Calculate primary payload length based on FEC sections
    let payload_bytes = match (has_fec1, has_fec2) {
        (true, true)  => full_payload.len() / 3,
        (true, false) => full_payload.len() / 2,
        _             => full_payload.len(),
    };
    let primary = &full_payload[..payload_bytes];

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
    let dsp_engine = Arc::new(Mutex::new(DspEngine::new(48000.0)));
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

        // C2 FIX: Increase UDP receive buffer size to 4MB to prevent OS packet drops.
        let _ = socket.set_recv_buffer_size(4 * 1024 * 1024);
        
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
        dsp: Arc::clone(&dsp_engine),
        pending_params: Arc::clone(&pending_params),
        visualizer_data: Arc::clone(&visualizer_data),
        asrc: None,
        smoothed_buffered_frames: 2880.0,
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
            if actual_rate > 0.0 {
                if let Ok(mut dsp) = dsp_engine.lock() {
                    *dsp = DspEngine::new(actual_rate);
                    log::info!("Initialized DSP engine for native sample rate: {} Hz", actual_rate);
                }
            }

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
                dsp_mutex: dsp_engine,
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
                // Read current spatializer/normalizer state from DSP to preserve them
                let (sp, norm) = if let Ok(dsp) = context.dsp_mutex.try_lock() {
                    (dsp.spatializer.enabled, dsp.normalizer.enabled)
                } else {
                    (false, false)
                };
                let mut gains = [0.0f32; 10];
                gains[..buf.len()].copy_from_slice(&buf);
                context.pending_params.set_dsp_update(PendingCoeffUpdate {
                    eq_enabled: enabled != 0,
                    gains,
                    spatializer_enabled: sp,
                    normalizer_enabled: norm,
                });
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
            let (eq_en, gains, norm) = if let Ok(dsp) = context.dsp_mutex.try_lock() {
                (dsp.eq_enabled, dsp.eq_gains.map(|g| g as f32), dsp.normalizer.enabled)
            } else {
                return;
            };
            context.pending_params.set_dsp_update(PendingCoeffUpdate {
                eq_enabled: eq_en,
                gains,
                spatializer_enabled: enabled != 0,
                normalizer_enabled: norm,
            });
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
            let (eq_en, gains, sp) = if let Ok(dsp) = context.dsp_mutex.try_lock() {
                (dsp.eq_enabled, dsp.eq_gains.map(|g| g as f32), dsp.spatializer.enabled)
            } else {
                return;
            };
            context.pending_params.set_dsp_update(PendingCoeffUpdate {
                eq_enabled: eq_en,
                gains,
                spatializer_enabled: sp,
                normalizer_enabled: enabled != 0,
            });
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
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            if let Ok(dsp) = context.dsp_mutex.try_lock() {
                let spectrum = dsp.get_fft_spectrum();
                let arr_len = env.get_array_length(&output).unwrap_or(0);
                if arr_len >= 16 {
                    let _ = env.set_float_array_region(&output, 0, &spectrum);
                }
            }
        }
    }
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
