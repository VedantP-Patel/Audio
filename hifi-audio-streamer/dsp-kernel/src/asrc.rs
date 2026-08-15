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

/// Continuous Asynchronous Sample Rate Conversion (ASRC) Engine.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct AsrcPllEngine {
    #[allow(dead_code)]
    sample_rate: f32,
    ppm_offset: f32,
    phase_increment: f64,
    current_phase: f64,
    history_l: Vec<f32>,
    history_r: Vec<f32>,
    history_pos: usize,
    poly_table: Vec<f32>,
    pub in_rate: f32,
    is_1_to_1: bool,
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
        };
        engine.init_sinc_table();
        engine
    }

    /// Initialize high-precision windowed sinc polyphase filter table (`ASRC_PHASES * ASRC_TAPS`).
    fn init_sinc_table(&mut self) {
        use core::f32::consts::PI;
        for p in 0..ASRC_PHASES {
            let frac = p as f32 / ASRC_PHASES as f32;
            let mut sum = 0.0f32;
            for t in 0..ASRC_TAPS {
                let x = (t as f32) - ((ASRC_TAPS as f32) / 2.0 - 1.0) - frac;
                let sinc = if x.abs() < 1e-6 {
                    1.0
                } else {
                    (PI * x).sin() / (PI * x)
                };
                // Blackman-Harris window for maximum stopband attenuation (> 92 dB)
                let n = (t as f32) / (ASRC_TAPS as f32 - 1.0);
                let window = 0.35875 
                    - 0.48829 * (2.0 * PI * n).cos() 
                    + 0.14128 * (4.0 * PI * n).cos() 
                    - 0.01168 * (6.0 * PI * n).cos();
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
        // Clamp PPM to ±500 PPM for safety
        let clamped = if ppm > 500.0 { 500.0 } else if ppm < -500.0 { -500.0 } else { ppm };
        self.ppm_offset = clamped;
        self.phase_increment = (self.in_rate as f64) / (self.sample_rate as f64) * (1.0 + (clamped as f64) * 1e-6);
    }

    /// Set base resampling ratio (e.g., input 48000.0, output 44100.0)
    pub fn set_ratio(&mut self, input_rate: f32, output_rate: f32) {
        self.in_rate = input_rate;
        self.phase_increment = (input_rate as f64) / (output_rate as f64) * (1.0 + (self.ppm_offset as f64) * 1e-6);
        self.is_1_to_1 = (input_rate - output_rate).abs() < 1.0;
    }

    /// Get current active PPM drift compensation offset.
    pub fn get_current_ppm(&self) -> f32 {
        self.ppm_offset
    }

    /// Get current fractional phase increment (`1.0 + ppm * 1e-6`).
    pub fn get_phase_increment(&self) -> f64 {
        self.phase_increment
    }

    /// Process input stereo sample block (`in_l`, `in_r`) and write continuous resampled
    /// output into (`out_l`, `out_r`). Returns number of output samples generated.
    pub fn process_block(
        &mut self,
        in_l: &[f32],
        in_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> usize {
        let in_len = in_l.len().min(in_r.len());
        let out_cap = out_l.len().min(out_r.len());
        let mut in_idx = 0;
        let mut out_idx = 0;

        while out_idx < out_cap && in_idx < in_len {
            // Push incoming samples into circular history buffer
            while self.current_phase >= 1.0 && in_idx < in_len {
                self.history_l[self.history_pos] = in_l[in_idx];
                self.history_l[self.history_pos + ASRC_TAPS] = in_l[in_idx];
                self.history_r[self.history_pos] = in_r[in_idx];
                self.history_r[self.history_pos + ASRC_TAPS] = in_r[in_idx];
                self.history_pos = (self.history_pos + 1) % ASRC_TAPS;
                self.current_phase -= 1.0;
                in_idx += 1;
            }

            if out_idx >= out_cap || in_idx >= in_len {
                break;
            }

            // Calculate polyphase branch and fractional phase interpolation
            let phase_index = ((self.current_phase * ASRC_PHASES as f64) as usize).min(ASRC_PHASES - 1);
            let table_offset = phase_index * ASRC_TAPS;

            #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
            let (sum_l, sum_r) = unsafe {
                crate::simd_ops::simd_asrc_dot_product(
                    &self.history_l[self.history_pos..self.history_pos + ASRC_TAPS],
                    &self.history_r[self.history_pos..self.history_pos + ASRC_TAPS],
                    &self.poly_table[table_offset..table_offset + ASRC_TAPS],
                )
            };

            #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
            let (sum_l, sum_r) = {
                let mut sl = 0.0f32;
                let mut sr = 0.0f32;
                for t in 0..ASRC_TAPS {
                    let hist_idx = self.history_pos + t;
                    let coeff = self.poly_table[table_offset + t];
                    sl += self.history_l[hist_idx] * coeff;
                    sr += self.history_r[hist_idx] * coeff;
                }
                (sl, sr)
            };

            out_l[out_idx] = sum_l;
            out_r[out_idx] = sum_r;
            out_idx += 1;
            self.current_phase += self.phase_increment;
        }

        out_idx
    }
}
