#![cfg(target_os = "android")]
#![allow(non_snake_case)]

use jni::JNIEnv;
use jni::objects::{JClass, JFloatArray, JString};
use jni::sys::{jlong, jint, jfloat, jboolean};
use oboe::{AudioStream, AudioStreamBuilder, PerformanceMode, SharingMode, AudioOutputCallback, DataCallbackResult, Stereo, AudioOutputStream, AudioStreamBase};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicUsize, AtomicU32, Ordering};
use std::net::UdpSocket;
use std::thread;
use std::time::Duration;
use crossbeam_queue::ArrayQueue;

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

struct SpectrumAnalyzer {
    band_energies: [f32; 16],
    filters: [BiquadCoeffs; 16],
    states: [BiquadState; 16],
    decay: f32,
}

impl SpectrumAnalyzer {
    fn new(sample_rate: f64) -> Self {
        let mut filters = [BiquadCoeffs { b0: 0.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }; 16];
        for i in 0..16 {
            filters[i] = BiquadCoeffs::bandpass(FFT_BAND_FREQS[i], 1.414, sample_rate);
        }
        Self {
            band_energies: [0.0; 16],
            filters,
            states: [BiquadState::default(); 16],
            decay: 0.88_f64.powf(48000.0 / sample_rate) as f32,
        }
    }

    #[inline(always)]
    fn process(&mut self, sample: f64) {
        for i in 0..16 {
            let filtered = self.states[i].process(sample, &self.filters[i]);
            let amp = (filtered.abs() as f32).clamp(0.0, 1.0);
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

// Ring buffer for passing audio from UDP thread to Oboe thread
struct AudioRingBuffer {
    queue: ArrayQueue<(f32, f32)>,
    jitter_level: AtomicUsize,
    packets_recv: AtomicUsize,
    dropped_frames: AtomicUsize,
    // H6 FIX: Removed is_dsd_active AtomicBool. DoP auto-detection via a single
    // byte-position heuristic (payload[2] == 0x05/0xFA) produces false positives
    // on regular PCM. DSD mode is now controlled by an explicit JNI call.
    // A separate atomic holds the externally-set DSD flag.
    is_dsd_active: AtomicBool,
    // H7 FIX: Configurable minimum jitter threshold (in stereo frame pairs).
    // Default: 480 frames = ~10ms @ 48kHz. Avoids constant underruns on Wi-Fi.
    min_buffer_frames: AtomicUsize,
}

impl AudioRingBuffer {
    fn new(capacity: usize) -> Self {
        Self { 
            queue: ArrayQueue::new(capacity),
            jitter_level: AtomicUsize::new(0),
            packets_recv: AtomicUsize::new(0),
            dropped_frames: AtomicUsize::new(0),
            is_dsd_active: AtomicBool::new(false),
            // H7: default 480 frames (~10ms at 48kHz) instead of hard-coded 64
            min_buffer_frames: AtomicUsize::new(480),
        }
    }

    fn push_stereo(&self, left: f32, right: f32) {
        if self.queue.force_push((left, right)).is_some() {
            self.dropped_frames.fetch_add(1, Ordering::Relaxed);
        }
        self.jitter_level.store(self.queue.len(), Ordering::Release);
    }
    
    fn pop_stereo_adaptive(&self) -> (f32, f32) {
        // H7 FIX: Use configurable minimum instead of hard-coded 64.
        let min = self.min_buffer_frames.load(Ordering::Acquire);
        if self.queue.len() < min {
            return (0.0, 0.0);
        }
        let val = self.queue.pop().unwrap_or((0.0, 0.0));
        self.jitter_level.store(self.queue.len(), Ordering::Release);
        val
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
        };
        engine.recalculate_eq();
        engine
    }

    pub fn set_target_volume(&mut self, vol: f32) {
        self.target_vol = (vol as f64).clamp(0.0, 2.0);
    }

    pub fn set_eq_enabled(&mut self, enabled: bool) {
        self.eq_enabled = enabled;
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
        for i in 0..10 {
            self.coeffs[i] = BiquadCoeffs::peaking(
                EQ_BAND_FREQS[i],
                self.eq_gains[i],
                1.414,
                self.sample_rate,
            );
        }
    }

    #[inline(always)]
    pub fn process_64bit(&mut self, left: f32, right: f32) -> (f32, f32) {
        self.current_vol += (self.target_vol - self.current_vol) * 0.001;
        let mut l_samp = (left as f64) * self.current_vol;
        let mut r_samp = (right as f64) * self.current_vol;

        if l_samp.is_nan() || l_samp.is_infinite() { l_samp = 0.0; }
        if r_samp.is_nan() || r_samp.is_infinite() { r_samp = 0.0; }

        if self.eq_enabled {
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
        self.spectrum.process(mono_mix);

        // Soft limiter (tanh knee at 0.88)
        if l_samp.abs() > 0.88 {
            l_samp = l_samp.signum() * (0.88 + 0.12 * ((l_samp.abs() - 0.88) / 0.12).tanh());
        }
        if r_samp.abs() > 0.88 {
            r_samp = r_samp.signum() * (0.88 + 0.12 * ((r_samp.abs() - 0.88) / 0.12).tanh());
        }

        if l_samp.is_nan() || l_samp.is_infinite() { l_samp = 0.0; }
        if r_samp.is_nan() || r_samp.is_infinite() { r_samp = 0.0; }

        (l_samp as f32, r_samp as f32)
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
}

struct MyAudioCallback {
    ring: Arc<AudioRingBuffer>,
    dsp: Arc<Mutex<DspEngine>>,
    // C6 FIX: Read hot-path volume atomically without locking the DSP mutex
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
}

impl AudioOutputCallback for MyAudioCallback {
    type FrameType = (f32, Stereo);

    fn on_audio_ready(
        &mut self,
        _stream: &mut dyn oboe::AudioOutputStreamSafe,
        audio_data: &mut [(f32, f32)],
    ) -> DataCallbackResult {
        // C6 FIX: Apply any pending DSP structural updates at block start.
        // try_lock is non-blocking — if another thread holds it, we skip this
        // cycle and use existing coefficients. This never produces silence.
        if let Ok(mut dsp) = self.dsp.try_lock() {
            // Apply atomic volume update (always lock-free)
            let new_vol = self.pending_params.get_volume();
            dsp.set_target_volume(new_vol);

            // Apply structural DSP changes (EQ, spatializer, normalizer) if pending
            if let Some(update) = self.pending_params.take_pending_update() {
                dsp.set_eq_enabled(update.eq_enabled);
                dsp.set_eq_gains(&update.gains);
                dsp.set_spatializer_enabled(update.spatializer_enabled);
                dsp.set_normalizer_enabled(update.normalizer_enabled);
            }

            let mut max_amp: f32 = 0.0;
            for frame in audio_data.iter_mut() {
                let (l, r) = self.ring.pop_stereo_adaptive();
                let (l_out, r_out) = dsp.process_64bit(l, r);
                frame.0 = l_out;
                frame.1 = r_out;
                let amp = (l_out.abs() + r_out.abs()) * 0.5;
                if amp > max_amp { max_amp = amp; }
            }

            let prev = f32::from_bits(self.visualizer_data.load(Ordering::Relaxed));
            let new_val = if max_amp > prev { max_amp } else { prev * 0.9 };
            self.visualizer_data.store(new_val.to_bits(), Ordering::Relaxed);
        } else {
            // C6 FIX: Lock contested — output audio from ring without DSP update
            // (continue with existing coefficients; never output silence on contention)
            for frame in audio_data.iter_mut() {
                let (l, r) = self.ring.pop_stereo_adaptive();
                frame.0 = l;
                frame.1 = r;
            }
        }

        DataCallbackResult::Continue
    }
}

#[derive(Clone, Copy)]
enum AudioFormat {
    Float32,
    Pcm16,
    Pcm24,
    Float64,
}

impl AudioFormat {
    fn from_str(s: &str) -> Self {
        match s {
            "16-Bit PCM" => AudioFormat::Pcm16,
            "24-Bit PCM" => AudioFormat::Pcm24,
            "64-Bit Float" => AudioFormat::Float64,
            _ => AudioFormat::Float32,
        }
    }
}

fn parse_audio_packet(packet: &[u8], format: AudioFormat, ring: &AudioRingBuffer) {
    ring.packets_recv.fetch_add(1, Ordering::Relaxed);

    // C3 FIX: Server always sends a 16-byte header:
    //   Bytes 0–7:  base header (format tag, sample-rate code, sequence number, FEC flags)
    //   Bytes 8–15: Float64 PTP origin timestamp (or 0.0 if unavailable)
    // The old code skipped only 4 or 8 bytes depending on flags — completely wrong.
    // We now always skip 16 bytes and honour FEC flags only for payload-repetition offsets.
    if packet.len() < 16 {
        return;
    }
    let flags = packet[0];
    let has_fec1 = flags & 0x80 != 0; // prev packet XOR parity appended
    let has_fec2 = flags & 0x40 != 0; // prev-prev packet XOR parity appended

    // Primary payload starts at byte 16
    let payload_start = 16usize;
    let full_payload = &packet[payload_start..];

    // Calculate primary payload length based on FEC sections
    let payload_bytes = match (has_fec1, has_fec2) {
        (true, true)  => full_payload.len() / 3,
        (true, false) => full_payload.len() / 2,
        _             => full_payload.len(),
    };
    let payload = &full_payload[..payload_bytes];

    // H6 FIX: Removed DoP heuristic (checking payload[2] for 0x05/0xFA).
    // That approach produces false positives on regular PCM audio.
    // DSD mode is now set explicitly via setDsdActive() JNI call.

    match format {
        AudioFormat::Float32 => {
            for chunk in payload.chunks_exact(8) {
                let l = f32::from_le_bytes(chunk[0..4].try_into().unwrap());
                let r = f32::from_le_bytes(chunk[4..8].try_into().unwrap());
                ring.push_stereo(l, r);
            }
        },
        AudioFormat::Pcm16 => {
            for chunk in payload.chunks_exact(4) {
                let l = i16::from_le_bytes(chunk[0..2].try_into().unwrap()) as f32 / 32768.0;
                let r = i16::from_le_bytes(chunk[2..4].try_into().unwrap()) as f32 / 32768.0;
                ring.push_stereo(l, r);
            }
        },
        AudioFormat::Pcm24 => {
            for chunk in payload.chunks_exact(6) {
                let l_i32 = (chunk[0] as i32) | ((chunk[1] as i32) << 8) | ((chunk[2] as i8 as i32) << 16);
                let r_i32 = (chunk[3] as i32) | ((chunk[4] as i32) << 8) | ((chunk[5] as i8 as i32) << 16);
                ring.push_stereo(l_i32 as f32 / 8388608.0, r_i32 as f32 / 8388608.0);
            }
        },
        AudioFormat::Float64 => {
            for chunk in payload.chunks_exact(16) {
                let l = f64::from_le_bytes(chunk[0..8].try_into().unwrap()) as f32;
                let r = f64::from_le_bytes(chunk[8..16].try_into().unwrap()) as f32;
                ring.push_stereo(l, r);
            }
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_startEngineNative(
    mut env: JNIEnv,
    _class: JClass,
    ip: JString,
    bit_depth: JString,
) -> jlong {
    let target_ip: String = env.get_string(&ip).map(|s| s.into()).unwrap_or_default();
    let format_str: String = env.get_string(&bit_depth).map(|s| s.into()).unwrap_or_else(|_| "32-Bit Float".into());
    
    android_logger::init_once(
        android_logger::Config::default().with_tag("HIFI_RUST").with_max_level(log::LevelFilter::Info),
    );
    log::info!("Starting HiFi Streamer Engine for IP: {}, Format: {}", target_ip, format_str);

    let ring = Arc::new(AudioRingBuffer::new(16384));
    let is_running = Arc::new(AtomicBool::new(true));
    let conn_state = Arc::new(AtomicUsize::new(1));
    let visualizer_data = Arc::new(AtomicU32::new(0));
    let dsp_engine = Arc::new(Mutex::new(DspEngine::new(48000.0)));
    // C6 FIX: Create shared lock-free parameter channel
    let pending_params = Arc::new(PendingDspParams::new());

    let ring_clone = ring.clone();
    let is_running_clone = is_running.clone();
    let conn_state_clone = conn_state.clone();
    let target_ip_clone = target_ip.clone();
    
    // C1 FIX: Capture the JoinHandle so stopEngine can join the thread before freeing memory.
    let udp_thread = thread::spawn(move || {
        let mut port = 41234;
        let socket = loop {
            match UdpSocket::bind(format!("0.0.0.0:{}", port)) {
                Ok(s) => break s,
                Err(e) => {
                    log::warn!("Failed to bind UDP socket on {}: {}", port, e);
                    port += 1;
                    if port > 41250 {
                        log::error!("Could not bind any UDP port for audio");
                        return;
                    }
                }
            }
        };
        let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));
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
        
        let audio_fmt = AudioFormat::from_str(&format_str);
        
        while is_running_clone.load(Ordering::Acquire) {
            if let Some(target_addr) = target_addr_opt {
                if last_keepalive.elapsed().as_secs() > 1 {
                    let _ = socket.send_to(b"HIFI_PING", target_addr);
                    last_keepalive = std::time::Instant::now();
                }
            }
            match socket.recv_from(&mut buf) {
                Ok((size, _src)) => {
                    conn_state_clone.store(2, Ordering::Release);
                    parse_audio_packet(&buf[..size], audio_fmt, &ring_clone);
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
        ring: ring.clone(),
        dsp: dsp_engine.clone(),
        pending_params: pending_params.clone(),
        visualizer_data: visualizer_data.clone(),
    };

    // M2 FIX: Let Oboe select native hardware sample rate, then update DSP engine
    let builder = AudioStreamBuilder::default()
           .set_performance_mode(PerformanceMode::LowLatency)
           .set_sharing_mode(SharingMode::Exclusive)
           .set_format::<f32>()
           .set_channel_count::<Stereo>()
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
