use alloc::sync::Arc;
use alloc::vec::Vec;
use alloc::vec;
use realfft::{RealFftPlanner, RealToComplex, ComplexToReal};
use rustfft::num_complex::Complex;

pub struct FftConvolver {
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn ComplexToReal<f32>>,
    ir_freq: Vec<Complex<f32>>,
    input_buffer: Vec<f32>,
    output_buffer: Vec<f32>,
    pos: usize,
    block_size: usize,
    fft_size: usize,
    taps_len: usize,
}

impl FftConvolver {
    pub fn new(taps: &[f32], block_size: usize) -> Self {
        let taps_len = taps.len().max(1);
        let fft_size = (taps_len + block_size - 1).next_power_of_two();
        
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_size);
        let ifft = planner.plan_fft_inverse(fft_size);

        let mut ir_padded = vec![0.0; fft_size];
        ir_padded[..taps.len()].copy_from_slice(taps);
        
        let mut ir_freq = fft.make_output_vec();
        fft.process(&mut ir_padded, &mut ir_freq).unwrap();

        Self {
            fft,
            ifft,
            ir_freq,
            input_buffer: vec![0.0; fft_size],
            output_buffer: vec![0.0; fft_size],
            pos: 0,
            block_size,
            fft_size,
            taps_len,
        }
    }

    pub fn set_taps(&mut self, taps: &[f32]) {
        if taps.len() > self.taps_len {
            return; // unsupported in realtime to grow
        }
        let mut ir_padded = vec![0.0; self.fft_size];
        ir_padded[..taps.len()].copy_from_slice(taps);
        self.fft.process(&mut ir_padded, &mut self.ir_freq).unwrap();
    }

    #[inline(always)]
    pub fn process_sample(&mut self, input: f32) -> f32 {
        let shift = self.fft_size - self.block_size;
        
        // Accumulate into the end of the input buffer
        self.input_buffer[shift + self.pos] = input;
        
        // Read out the output from the previous block
        // The valid output in overlap-save is the LAST `block_size` samples
        // which correspond to indices [shift .. fft_size]
        let out = self.output_buffer[shift + self.pos];
        
        self.pos += 1;
        
        if self.pos == self.block_size {
            // We have a full block, process!
            let mut x_freq = self.fft.make_output_vec();
            // fft.process mutates input, so clone it
            let mut input_copy = self.input_buffer.clone();
            self.fft.process(&mut input_copy, &mut x_freq).unwrap();
            
            // Complex multiply X * H
            for i in 0..x_freq.len() {
                // scale by 1/fft_size for the inverse FFT
                x_freq[i] = (x_freq[i] * self.ir_freq[i]) * (1.0 / self.fft_size as f32);
            }
            
            self.ifft.process(&mut x_freq, &mut self.output_buffer).unwrap();
            
            // Shift input buffer for the next overlap
            self.input_buffer.copy_within(self.block_size..self.fft_size, 0);
            self.pos = 0;
        }
        
        out
    }
}
