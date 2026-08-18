extern crate alloc;

use rubato::{Resampler, Async, SincInterpolationParameters, SincInterpolationType, WindowFunction, FixedAsync};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AsrcMode {
    FastLinear,
    PolyphaseSinc,
}

pub struct AsrcPllEngine {
    resampler: Async<f32>,
    pub in_rate: f32,
    sample_rate: f32,
    ppm_offset: f32,
    pub mode: AsrcMode,
    pending_interleaved: Vec<f32>,
}

impl AsrcPllEngine {
    pub fn new(sample_rate: f32) -> Self {
        let params = SincInterpolationParameters {
            sinc_len: 256,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Cubic,
            oversampling_factor: 256,
            window: WindowFunction::BlackmanHarris2,
        };
        
        let in_rate = 48000.0;
        let resampler = Async::<f32>::new_sinc(
            sample_rate as f64 / in_rate as f64,
            2.0,
            &params,
            1024,
            2,
            FixedAsync::Input,
        ).unwrap();

        Self {
            resampler,
            in_rate,
            sample_rate,
            ppm_offset: 0.0,
            mode: AsrcMode::PolyphaseSinc,
            pending_interleaved: Vec::with_capacity(4096 * 2),
        }
    }

    pub fn set_mode(&mut self, mode: AsrcMode) {
        self.mode = mode;
    }

    pub fn set_ppm_offset(&mut self, ppm: f32) {
        self.ppm_offset = ppm.clamp(-5000.0, 5000.0);
        let ratio = (self.in_rate as f64) / (self.sample_rate as f64) * (1.0 + (self.ppm_offset as f64) * 1e-6);
        let _ = self.resampler.set_resample_ratio_relative(ratio, false);
    }

    pub fn get_current_ppm(&self) -> f32 {
        self.ppm_offset
    }

    pub fn get_phase_increment(&self) -> f64 {
        (self.in_rate as f64) / (self.sample_rate as f64) * (1.0 + (self.ppm_offset as f64) * 1e-6)
    }

    pub fn set_ratio(&mut self, input_rate: f32, output_rate: f32) {
        self.in_rate = input_rate;
        self.sample_rate = output_rate;
        let ratio = (self.in_rate as f64) / (self.sample_rate as f64) * (1.0 + (self.ppm_offset as f64) * 1e-6);
        let _ = self.resampler.set_resample_ratio_relative(ratio, false);
    }

    pub fn process_chunk(&mut self, input: &[(f32, f32)]) -> Vec<(f32, f32)> {
        // Append input as flat interleaved f32
        let in_ptr = input.as_ptr() as *const f32;
        let in_len = input.len() * 2;
        let in_slice = unsafe { core::slice::from_raw_parts(in_ptr, in_len) };
        self.pending_interleaved.extend_from_slice(in_slice);

        let required_input_frames = self.resampler.input_frames_next();
        let mut output = Vec::new();

        while self.pending_interleaved.len() / 2 >= required_input_frames {
            let chunk: Vec<f32> = self.pending_interleaved.drain(..required_input_frames * 2).collect();
            
            // Note: `InterleavedSlice` uses (channels, frames).
            if let Ok(adapter) = InterleavedSlice::new(&chunk, 2, required_input_frames) {
                if let Ok(result) = self.resampler.process(&adapter, 0, None) {
                    // Result is InterleavedOwned. We can get the inner vec.
                    let out_vec = result.take_data();
                    // out_vec is interleaved f32. Let's cast to (f32, f32)
                    let out_ptr = out_vec.as_ptr() as *const (f32, f32);
                    let out_len = out_vec.len() / 2;
                    let out_slice = unsafe { core::slice::from_raw_parts(out_ptr, out_len) };
                    output.extend_from_slice(out_slice);
                }
            }
        }

        output
    }
}
