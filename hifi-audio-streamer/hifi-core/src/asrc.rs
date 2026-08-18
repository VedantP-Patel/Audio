//! Continuous Asynchronous Sample Rate Conversion (ASRC) via Phase-Locked Loop (`asrc.rs`)
//!
//! Implements a continuous fractional polyphase resampling engine modulated directly by
//! the Kalman DLL PPM phase error estimate. By dynamically adjusting the fractional
//! phase increment (`phase_inc = 1.0 + ppm * 1e-6`) across 64 polyphase interpolation
//! branches, `AsrcPllEngine` absorbs hardware crystal drift (`±200 PPM`) continuously
//! without step discontinuities, pitch artifacts, or buffer underruns/overruns over 24/7 streams.

extern crate alloc;
use alloc::vec;
use alloc::vec::Vec;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

pub const ASRC_PHASES: usize = 64;
pub const ASRC_TAPS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AsrcMode {
    FastLinear,
    PolyphaseSinc,
}

/// Continuous Asynchronous Sample Rate Conversion (ASRC) Engine.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct AsrcPllEngine {
    sample_rate: f32,
    ppm_offset: f32,
    phase_increment: f64,
    current_phase: f64,
    history_l: Vec<f64>,
    history_r: Vec<f64>,
    history_pos: usize,
    poly_table: Vec<f64>,
    pub in_rate: f32,
    is_1_to_1: bool,
    pending_inputs: Vec<(f64, f64)>,
    pub mode: AsrcMode,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl AsrcPllEngine {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    pub fn new(sample_rate: f32) -> Self {
        let mut engine = Self {
            sample_rate,
            ppm_offset: 0.0,
            phase_increment: 1.0,
            current_phase: 0.0,
            history_l: vec![0.0; ASRC_TAPS * 2],
            history_r: vec![0.0; ASRC_TAPS * 2],
            history_pos: 0,
            poly_table: vec![0.0; ASRC_PHASES * ASRC_TAPS],
            in_rate: 48000.0,
            is_1_to_1: false,
            pending_inputs: Vec::with_capacity(4096),
            mode: AsrcMode::PolyphaseSinc,
        };
        engine.init_sinc_table();
        engine
    }

    pub fn set_mode(&mut self, mode: AsrcMode) {
        self.mode = mode;
    }

    fn init_sinc_table(&mut self) {
        use core::f64::consts::PI;
        let cutoff = if self.in_rate > self.sample_rate {
            (self.sample_rate as f64) / (self.in_rate as f64)
        } else {
            1.0
        };

        for p in 0..ASRC_PHASES {
            let frac = p as f64 / ASRC_PHASES as f64;
            let mut sum = 0.0f64;
            for t in 0..ASRC_TAPS {
                let x = (t as f64) - ((ASRC_TAPS as f64) / 2.0 - 1.0) - frac;
                let x_c = x * cutoff;
                let sinc = if x_c.abs() < 1e-6 {
                    1.0
                } else {
                    (PI * x_c).sin() / (PI * x_c)
                } * cutoff;
                
                // Blackman-Nuttall window for maximum stopband attenuation (> 114 dB)
                let window = 0.3635819 
                    - 0.4891775 * (2.0 * PI * (t as f64) / (ASRC_TAPS as f64 - 1.0)).cos()
                    + 0.1365995 * (4.0 * PI * (t as f64) / (ASRC_TAPS as f64 - 1.0)).cos()
                    - 0.0106411 * (6.0 * PI * (t as f64) / (ASRC_TAPS as f64 - 1.0)).cos();
                
                let coeff = sinc * window;
                self.poly_table[p * ASRC_TAPS + t] = coeff;
                sum += coeff;
            }
            // Normalize unity gain per phase branch
            if sum.abs() > 1e-6 {
                for t in 0..ASRC_TAPS {
                    self.poly_table[p * ASRC_TAPS + t] /= sum;
                }
            }
        }
    }

    /// Set continuous PPM drift compensation offset (e.g., `+150.0` or `-150.0` PPM).
    pub fn set_ppm_offset(&mut self, ppm: f32) {
        // Clamp the PPM to ±5000 PPM (±0.5%) for fast, smooth, click-free backlog recovery without dropping audio chunks.
        self.ppm_offset = ppm.clamp(-5000.0, 5000.0);
        self.phase_increment = (self.in_rate as f64) / (self.sample_rate as f64) * (1.0 + (self.ppm_offset as f64) * 1e-6);
    }

    /// Get current active PPM drift compensation offset.
    pub fn get_current_ppm(&self) -> f32 {
        self.ppm_offset
    }

    /// Get current fractional phase increment (`1.0 + ppm * 1e-6`).
    pub fn get_phase_increment(&self) -> f64 {
        self.phase_increment
    }

    pub fn set_ratio(&mut self, input_rate: f32, output_rate: f32) {
        let old_cutoff = if self.in_rate > self.sample_rate { self.sample_rate / self.in_rate } else { 1.0 };
        let new_cutoff = if input_rate > output_rate { output_rate / input_rate } else { 1.0 };
        let needs_reinit = (old_cutoff - new_cutoff).abs() > 0.001;

        self.in_rate = input_rate;
        self.sample_rate = output_rate;
        self.phase_increment = (input_rate as f64) / (output_rate as f64) * (1.0 + (self.ppm_offset as f64) * 1e-6);
        self.is_1_to_1 = (input_rate - output_rate).abs() < 1.0;
        
        if needs_reinit {
            self.init_sinc_table();
        }
    }

    /// Process a single output sample by dynamically pulling input samples from a closure.
    #[inline(always)]
    pub fn process_sample<F: FnMut() -> (f64, f64)>(&mut self, mut fetch_input: F) -> (f64, f64) {
        while self.current_phase >= 1.0 {
            let (l, r) = fetch_input();
            self.history_l[self.history_pos] = l;
            self.history_l[self.history_pos + ASRC_TAPS] = l;
            self.history_r[self.history_pos] = r;
            self.history_r[self.history_pos + ASRC_TAPS] = r;
            self.history_pos = (self.history_pos + 1) % ASRC_TAPS;
            self.current_phase -= 1.0;
        }

        let sum_l;
        let sum_r;

        if self.mode == AsrcMode::FastLinear {
            // Ultra-fast low-latency linear interpolation.
            // We interpolate exactly at the center of the window to maintain latency parity with Sinc.
            let center_idx = self.history_pos + (ASRC_TAPS / 2) - 1;
            let frac = self.current_phase;
            
            let l0 = self.history_l[center_idx];
            let l1 = self.history_l[center_idx + 1];
            let r0 = self.history_r[center_idx];
            let r1 = self.history_r[center_idx + 1];
            
            sum_l = l0 + (l1 - l0) * frac;
            sum_r = r0 + (r1 - r0) * frac;
        } else {
            // Force high-quality 64-phase 32-tap Windowed Sinc interpolation for ALL signals.
            let phase_index = ((self.current_phase * ASRC_PHASES as f64) as usize).min(ASRC_PHASES - 1);
            let table_offset = phase_index * ASRC_TAPS;

            let mut sl = 0.0f64;
            let mut sr = 0.0f64;
            for t in 0..ASRC_TAPS {
                let hist_idx = self.history_pos + t;
                let coeff = self.poly_table[table_offset + t];
                sl += self.history_l[hist_idx] * coeff;
                sr += self.history_r[hist_idx] * coeff;
            }
            sum_l = sl;
            sum_r = sr;
        }

        self.current_phase += self.phase_increment;
        (sum_l, sum_r)
    }

    /// Process a chunk of input samples and return a vector of output samples.
    pub fn process_chunk(&mut self, input: &[(f32, f32)]) -> Vec<(f32, f32)> {
        // Append all new inputs to our lossless pending buffer
        for &(l, r) in input {
            self.pending_inputs.push((l as f64, r as f64));
        }
        
        let mut temp_inputs = Vec::new();
        core::mem::swap(&mut self.pending_inputs, &mut temp_inputs);
        
        let mut output = Vec::new();
        let mut input_idx = 0;
        
        loop {
            // Check if we need to pull more inputs to generate the next output
            let pulls_needed = self.current_phase.floor() as usize;
            if input_idx + pulls_needed > temp_inputs.len() {
                break; // Not enough input to generate the next output frame
            }
            
            let (l, r) = self.process_sample(|| {
                let (il, ir) = temp_inputs[input_idx];
                input_idx += 1;
                (il, ir)
            });
            output.push((l as f32, r as f32));
        }
        
        // Remove strictly the samples we consumed, preserving any remainder!
        temp_inputs.drain(..input_idx);
        core::mem::swap(&mut self.pending_inputs, &mut temp_inputs);
        
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_asrc_downsample_aliasing() {
        // Test downsampling from 192kHz to 48kHz (4x downsample)
        // We will generate a signal with a 10kHz tone (audible) and a 40kHz tone (ultrasonic)
        // Without the Nyquist cutoff, the 40kHz tone would alias down to 8kHz (48k - 40k)
        
        let mut asrc = AsrcPllEngine::new(48000.0);
        asrc.set_ratio(192000.0, 48000.0); // This triggers the new Nyquist cutoff
        
        let in_rate = 192000.0;
        let num_samples = 192000; // 1 second
        
        let mut input = Vec::new();
        for i in 0..num_samples {
            let t = i as f32 / in_rate as f32;
            // 10kHz (audible)
            let s1 = (t * 10000.0 * 2.0 * core::f32::consts::PI).sin();
            // 40kHz (ultrasonic noise, should be obliterated)
            let s2 = (t * 40000.0 * 2.0 * core::f32::consts::PI).sin();
            input.push((s1 + s2, s1 + s2));
        }
        
        let mut output = Vec::new();
        for chunk in input.chunks(1024) {
            output.extend(asrc.process_chunk(chunk));
        }
        
        // A simpler and phase-agnostic way to measure Aliasing THD is by analyzing the total RMS energy.
        // Input: sin(10k) + sin(40k). RMS = sqrt(0.5 + 0.5) = 1.0.
        // If 40k is filtered, output RMS = sqrt(0.5) = 0.707.
        // If 40k aliases to 8k, output RMS = sqrt(0.5 + 0.5) = 1.0.
        
        let mut total_sq = 0.0_f32;
        
        // Skip first 1000 samples to let the PLL and Sinc filter settle
        for &(l, _) in output.iter().skip(1000) {
            total_sq += l * l;
        }
        
        let n = (output.len() - 1000) as f32;
        let rms = (total_sq / n).sqrt();
        
        println!("Output RMS: {}", rms);
        
        // The 10kHz tone survives (RMS ~0.707). If aliasing survived, RMS would be ~1.0.
        assert!(rms > 0.65 && rms < 0.75, "Aliasing THD failed! RMS = {}", rms);
    }

    #[test]
    fn test_asrc_no_dropped_samples() {
        let mut asrc = AsrcPllEngine::new(48000.0);
        // Resample 44100 -> 48000
        asrc.set_ratio(44100.0, 48000.0);

        let mut total_inputs = 0;
        let mut total_outputs = 0;

        // Feed it 100 chunks of 512 samples
        for _ in 0..100 {
            let chunk = vec![(1.0_f32, -1.0_f32); 512];
            total_inputs += chunk.len();
            let out = asrc.process_chunk(&chunk);
            total_outputs += out.len();
        }

        let expected_outputs = ((total_inputs as f64) / asrc.get_phase_increment()).floor() as usize;
        
        assert!((total_outputs as isize - expected_outputs as isize).abs() <= 2);
        
        assert!(asrc.pending_inputs.len() < 4);
        
        let out = asrc.process_chunk(&[]);
        assert_eq!(out.len(), 0);
    }
}
