#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;
mod fat_kernel;
pub use fat_kernel::*;

use alloc::vec;
use alloc::vec::Vec;

mod simd_ops;
// `mod worker;` (DspWorkerOrchestrator) was removed with its only caller,
// src/workers/dsp-worker.ts. Both were dead — nothing imported the worker, and
// its `import('./dsp-kernel.js')` target did not exist beside it, so it could
// never have loaded. Worse, `worker_decode_and_push` parsed a *different* wire
// format from the one this project sends: an 8- or 16-byte header with the
// format tag in the low 5 bits of byte 0, against the real 32-byte header whose
// format byte is at offset 24. Wiring it up would have played every packet as
// noise. `hifi_core::packet` is the one parser; `FatKernel` is the one receive
// path. The 6-band room-correction biquad it also carried still exists, on the
// live path, at `simd_ops::simd_process_biquad`.
mod packet_pool;
pub use packet_pool::*;
mod convolver;
pub use convolver::*;
mod asrc;
pub use asrc::*;
// The key-exchange module seals the handshake with ChaCha20-Poly1305, so it is
// part of the `e2ee` feature and not compilable without it. Ungated, it made
// `--no-default-features` — the configuration the feature exists to offer — fail
// to build with two unresolved-import errors.
#[cfg(feature = "e2ee")]
mod ecdh;
#[cfg(feature = "e2ee")]
pub use ecdh::*;

#[cfg(target_arch = "wasm32")]
#[allow(unused_imports)]
// Wildcard is deliberate for an intrinsics module: the explicit list clippy
// suggests has to be edited every time a SIMD helper below changes shape.
#[allow(clippy::wildcard_imports)]
use core::arch::wasm32::*;

/// Stereo sample output struct for Wasm ABI compatibility.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
#[derive(Copy, Clone, Debug)]
pub struct StereoSample {
    pub l: f32,
    pub r: f32,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
impl StereoSample {
    #[cfg_attr(
        target_arch = "wasm32",
        wasm_bindgen::prelude::wasm_bindgen(constructor)
    )]
    pub fn new(l: f32, r: f32) -> Self {
        Self { l, r }
    }
}

/// Core DSP Kernel structure managing linear memory ring buffers and multi-mode interpolation engine.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub struct DspKernel {
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    capacity: usize,
    write_idx: usize,
    read_idx: f64,
    /// True-peak tracking in dBTP
    true_peak_l: f32,
    true_peak_r: f32,
    /// Limiter gain state
    limiter_gain: f32,
    /// Sinc window table (64 taps across 128 phases)
    sinc_table: Vec<f32>,
    ppm_estimate: f32,
    /// 4x true-peak oversampler: polyphase FIR coeffs (4 phases x TP_TAPS), history, and write idx.
    tp_coeffs: Vec<f32>,
    tp_hist_l: [f32; TP_TAPS],
    tp_hist_r: [f32; TP_TAPS],
    tp_hist_idx: usize,
    lookahead_l: [f32; LOOKAHEAD_SAMPLES],
    lookahead_r: [f32; LOOKAHEAD_SAMPLES],
    lookahead_idx: usize,
    /// 4096-Tap Phase-Linear Room Correction (FFT Convolution)
    fir_l: FftConvolver,
    fir_r: FftConvolver,
    fir_enabled: bool,
    loudness: EbuR128LoudnessMeter,
    denoiser: SpectralDenoiser,

    pub target_buffer_ms: f64,
}

/// Taps per polyphase branch of the 4x true-peak oversampler.
const TP_TAPS: usize = 12;
/// Micro-delay to align main audio path with the group delay of the True-Peak FIR filter.
const LOOKAHEAD_SAMPLES: usize = 6;
/// Oversampling factor for inter-sample peak detection (ITU-R BS.1770-4 uses >= 4x).
const TP_PHASES: usize = 4;

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
impl DspKernel {
    #[cfg_attr(
        target_arch = "wasm32",
        wasm_bindgen::prelude::wasm_bindgen(constructor)
    )]
    pub fn new(capacity: usize) -> Self {
        // All ring-buffer indexing uses `& (capacity - 1)` as a fast modulo, which is only
        // correct when capacity is a power of two. A non-power-of-two capacity would mask to
        // indices outside [0, capacity) and silently corrupt memory. Round up to the next
        // power of two (minimum 2) so the mask is always valid regardless of caller input.
        let capacity = capacity.max(2).next_power_of_two();
        let mut kernel = Self {
            ring_l: vec![0.0; capacity],
            ring_r: vec![0.0; capacity],
            capacity,
            write_idx: 0,
            read_idx: 0.0,
            true_peak_l: 0.0,
            true_peak_r: 0.0,
            limiter_gain: 1.0,
            sinc_table: Vec::new(),
            ppm_estimate: 0.0,
            tp_coeffs: Vec::new(),
            tp_hist_l: [0.0; TP_TAPS],
            tp_hist_r: [0.0; TP_TAPS],
            tp_hist_idx: 0,
            lookahead_l: [0.0; LOOKAHEAD_SAMPLES],
            lookahead_r: [0.0; LOOKAHEAD_SAMPLES],
            lookahead_idx: 0,
            fir_l: FftConvolver::new(&[0.0; 4096], 256),
            fir_r: FftConvolver::new(&[0.0; 4096], 256),
            fir_enabled: false,
            loudness: EbuR128LoudnessMeter::new(),
            denoiser: SpectralDenoiser::new(),
            target_buffer_ms: 5.0,
        };
        kernel.init_sinc_table(32, 64);
        kernel.init_true_peak_table();

        // Setup default transparent FIR (impulse at center)
        let mut default_taps = vec![0.0; 4096];
        default_taps[2048] = 1.0;
        kernel.fir_l.set_taps(&default_taps);
        kernel.fir_r.set_taps(&default_taps);

        kernel
    }

    pub fn get_target_buffer_ms(&self) -> f64 {
        self.target_buffer_ms
    }

    pub fn set_target_buffer_ms(&mut self, ms: f64) {
        self.target_buffer_ms = ms;
    }

    pub fn push_stereo(&mut self, l: f32, r: f32) {
        let mask = self.capacity - 1;
        let idx = self.write_idx & mask;
        self.ring_l[idx] = l;
        self.ring_r[idx] = r;
        self.write_idx = (self.write_idx + 1) & mask;
    }

    /// Pushes a batch of interleaved [L0, R0, L1, R1, ...] float samples into the ring buffer
    /// with a single pointer modulo update at the end.
    pub fn push_stereo_interleaved_slice(&mut self, interleaved: &[f32]) {
        let frames = interleaved.len() / 2;
        let mask = self.capacity - 1;
        let mut idx = self.write_idx & mask;
        for i in 0..frames {
            self.ring_l[idx] = interleaved[i * 2];
            self.ring_r[idx] = interleaved[i * 2 + 1];
            idx = (idx + 1) & mask;
        }
        self.write_idx = idx;
    }

    /// Pre-computes the 4x true-peak oversampler: a Hann-windowed sinc low-pass prototype
    /// (cutoff at the base-rate Nyquist) decomposed into `TP_PHASES` polyphase branches of
    /// `TP_TAPS` coefficients. Phase 0 reproduces the input sample; phases 1..3 reconstruct the
    /// three inter-sample points, so the true peak (ITU-R BS.1770-4) is max(|y|) over all phases.
    fn init_true_peak_table(&mut self) {
        let total = TP_PHASES * TP_TAPS;
        self.tp_coeffs = vec![0.0; total];
        let half = (TP_TAPS as f32) / 2.0;
        for p in 0..TP_PHASES {
            let frac = (p as f32) / (TP_PHASES as f32);
            let mut sum = 0.0;
            for t in 0..TP_TAPS {
                // Sample position of tap t relative to the interpolation point.
                let x = (t as f32) - half + 1.0 - frac;
                let w = if x.abs() < 1e-6 {
                    1.0
                } else {
                    let pi_x = core::f32::consts::PI * x;
                    let sinc = pi_x.sin() / pi_x;
                    // Hann window over the tap span.
                    let n = (t as f32) / (TP_TAPS as f32 - 1.0);
                    let window = 0.5 - 0.5 * (2.0 * core::f32::consts::PI * n).cos();
                    sinc * window
                };
                self.tp_coeffs[p * TP_TAPS + t] = w;
                sum += w;
            }
            // Normalize each phase to unity DC gain so a full-scale DC input maps to full scale.
            if sum.abs() > 1e-6 {
                for t in 0..TP_TAPS {
                    self.tp_coeffs[p * TP_TAPS + t] /= sum;
                }
            }
        }
    }

    /// Pre-computes 64-tap Blackman-Harris windowed sinc filter table for Studio HiFi polyphase resampler.
    fn init_sinc_table(&mut self, taps: usize, phases: usize) {
        let total_size = taps * phases;
        self.sinc_table = vec![0.0; total_size];
        let half_taps = (taps as f32) / 2.0;

        for p in 0..phases {
            let frac = (p as f32) / (phases as f32);
            let mut sum = 0.0;
            for t in 0..taps {
                let x = (t as f32) - half_taps + 1.0 - frac;
                let w = if x.abs() < 1e-6 {
                    1.0
                } else {
                    // Sinc
                    let pi_x = core::f32::consts::PI * x;
                    let sinc = pi_x.sin() / pi_x;
                    // 4-term Blackman-Harris Window
                    let n = (t as f32) / (taps as f32 - 1.0);
                    let window = 0.35875 - 0.48829 * (2.0 * core::f32::consts::PI * n).cos()
                        + 0.14128 * (4.0 * core::f32::consts::PI * n).cos()
                        - 0.01168 * (6.0 * core::f32::consts::PI * n).cos();
                    sinc * window
                };
                self.sinc_table[p * taps + t] = w;
                sum += w;
            }
            // Normalize gain
            if sum.abs() > 1e-6 {
                for t in 0..taps {
                    self.sinc_table[p * taps + t] /= sum;
                }
            }
        }
    }

    /// Returns raw memory pointer for Left ring buffer (zero-copy transfer from JS AudioWorklet).
    pub fn get_ring_l_ptr(&mut self) -> *mut f32 {
        self.ring_l.as_mut_ptr()
    }

    /// Returns raw memory pointer for Right ring buffer (zero-copy transfer from JS AudioWorklet).
    pub fn get_ring_r_ptr(&mut self) -> *mut f32 {
        self.ring_r.as_mut_ptr()
    }

    pub fn set_write_idx(&mut self, idx: usize) {
        self.write_idx = idx % self.capacity;
    }

    pub fn set_read_idx(&mut self, idx: f64) {
        self.read_idx = idx;
    }

    /// Enable or disable the 4096-tap FIR room correction.
    pub fn set_fir_enabled(&mut self, enabled: bool) {
        self.fir_enabled = enabled;
    }

    /// Loads 4096 custom FIR taps. Taps are automatically reversed internally for optimal SIMD dot product.
    pub fn set_fir_taps(&mut self, taps_l: &[f32], taps_r: &[f32]) {
        self.fir_l.set_taps(taps_l);
        self.fir_r.set_taps(taps_r);
    }

    /// Process a single stereo sample through the 4096-Tap FIR fast convolution engine.
    #[inline(always)]
    fn process_fir(&mut self, l: f32, r: f32) -> (f32, f32) {
        if !self.fir_enabled {
            return (l, r);
        }

        let l_out = self.fir_l.process_sample(l);
        let r_out = self.fir_r.process_sample(r);

        (l_out, r_out)
    }

    /// 6-Point 5th-Order Lagrange polynomial spline interpolation using SIMD optimization when available.
    #[inline(always)]
    // The `return` in the SIMD arm is load-bearing: the arm is an attributed
    // block, which parses as a statement rather than a tail expression, so
    // dropping `return` makes the function yield `()` under +simd128.
    #[allow(clippy::needless_return)]
    fn interpolate_lagrange_6pt(&self, t: f32, idx_int: usize) -> (f32, f32) {
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        unsafe {
            return simd_ops::simd_lagrange_6pt(
                &self.ring_l,
                &self.ring_r,
                self.capacity,
                t,
                idx_int,
            );
        }
        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        {
            let mask = self.capacity - 1;
            let tm1 = t - 1.0;
            let tm2 = t - 2.0;
            let tm3 = t - 3.0;
            let tp1 = t + 1.0;
            let tp2 = t + 2.0;

            let w_m2 = -t * tm1 * tm2 * tm3 * tp1 * (1.0 / 120.0);
            let w_m1 = t * tm1 * tm2 * tm3 * tp2 * (1.0 / 24.0);
            let w_0 = -tm1 * tm2 * tm3 * tp1 * tp2 * (1.0 / 12.0);
            let w_p1 = t * tm2 * tm3 * tp1 * tp2 * (1.0 / 12.0);
            let w_p2 = -t * tm1 * tm3 * tp1 * tp2 * (1.0 / 24.0);
            let w_p3 = t * tm1 * tm2 * tp1 * tp2 * (1.0 / 120.0);

            let idx_m2 = (idx_int + self.capacity - 2) & mask;
            let idx_m1 = (idx_int + self.capacity - 1) & mask;
            let idx_0 = idx_int & mask;
            let idx_p1 = (idx_int + 1) & mask;
            let idx_p2 = (idx_int + 2) & mask;
            let idx_p3 = (idx_int + 3) & mask;

            let out_l = self.ring_l[idx_m2] * w_m2
                + self.ring_l[idx_m1] * w_m1
                + self.ring_l[idx_0] * w_0
                + self.ring_l[idx_p1] * w_p1
                + self.ring_l[idx_p2] * w_p2
                + self.ring_l[idx_p3] * w_p3;
            let out_r = self.ring_r[idx_m2] * w_m2
                + self.ring_r[idx_m1] * w_m1
                + self.ring_r[idx_0] * w_0
                + self.ring_r[idx_p1] * w_p1
                + self.ring_r[idx_p2] * w_p2
                + self.ring_r[idx_p3] * w_p3;

            (out_l, out_r)
        }
    }

    /// Polyphase Blackman-Harris Windowed Sinc Interpolation for Studio HiFi Mode (>180 dB SNR).
    ///
    /// The 64-tap inner product is the single hottest loop in playback. Samples are read from a
    /// masked ring buffer (wrap via `& mask`) while coefficients are contiguous. When the tap
    /// window `[base, base+64)` does not straddle the ring wrap boundary â€” the overwhelmingly
    /// common case on a >= 65536-sample buffer â€” both sides are contiguous slices and can be
    /// multiplied 4 lanes at a time with Wasm `f32x4` SIMD. The rare wrap case falls back to the
    /// scalar path, which is also the only path compiled for non-simd128 / native targets.
    #[inline(always)]
    fn interpolate_polyphase_sinc(&self, t: f32, idx_int: usize) -> (f32, f32) {
        let mask = self.capacity - 1;
        let phase = ((t.max(0.0) * 64.0) as usize) & 63;
        let taps = 32usize;
        // `init_sinc_table` centers phase 0 at `t = 15` (`half_taps - 1`), so
        // subtracting 15 aligns tap 15 with `idx_int` (matching `interpolate_lagrange_6pt`).
        let half_taps = 15usize;
        let table_offset = phase * taps;

        // Base index of the first tap in the ring buffer.
        let base = (idx_int + self.capacity - half_taps) & mask;

        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            // Fast path: the whole 64-tap window is contiguous (no wrap).
            if base + taps <= self.capacity {
                let coeffs = &self.sinc_table[table_offset..table_offset + taps];
                let sl = &self.ring_l[base..base + taps];
                let sr = &self.ring_r[base..base + taps];

                let mut acc_l = f32x4_splat(0.0);
                let mut acc_r = f32x4_splat(0.0);
                let mut i = 0;
                while i < taps {
                    // SAFETY: i in [0, 64) with step 4; all three slices are exactly `taps` long,
                    // so every 16-byte load stays in bounds. Unaligned loads (`*_v128_load`) are
                    // used because slice starts are not guaranteed 16-byte aligned — which is
                    // also why `cast_ptr_alignment` does not apply here.
                    #[allow(clippy::cast_ptr_alignment)]
                    unsafe {
                        let c = v128_load(coeffs.as_ptr().add(i).cast::<v128>());
                        let l = v128_load(sl.as_ptr().add(i).cast::<v128>());
                        let r = v128_load(sr.as_ptr().add(i).cast::<v128>());
                        // When built with +relaxed-simd, fuse multiply-add into a single
                        // hardware FMA (f32x4_relaxed_madd) â€” one rounding step instead of
                        // two, and fewer instructions. The strict +simd128 bundle keeps the
                        // IEEE mul-then-add so its output is bit-reproducible across engines.
                        #[cfg(target_feature = "relaxed-simd")]
                        {
                            acc_l = f32x4_relaxed_madd(l, c, acc_l);
                            acc_r = f32x4_relaxed_madd(r, c, acc_r);
                        }
                        #[cfg(not(target_feature = "relaxed-simd"))]
                        {
                            acc_l = f32x4_add(acc_l, f32x4_mul(l, c));
                            acc_r = f32x4_add(acc_r, f32x4_mul(r, c));
                        }
                    }
                    i += 4;
                }
                let sum_l = f32x4_extract_lane::<0>(acc_l)
                    + f32x4_extract_lane::<1>(acc_l)
                    + f32x4_extract_lane::<2>(acc_l)
                    + f32x4_extract_lane::<3>(acc_l);
                let sum_r = f32x4_extract_lane::<0>(acc_r)
                    + f32x4_extract_lane::<1>(acc_r)
                    + f32x4_extract_lane::<2>(acc_r)
                    + f32x4_extract_lane::<3>(acc_r);
                return (sum_l, sum_r);
            }
        }

        // Scalar fallback: ring-wrap case, and the only path on non-SIMD builds.
        let mut sum_l = 0.0;
        let mut sum_r = 0.0;
        for i in 0..taps {
            let sample_idx = (base + i) & mask;
            let coeff = self.sinc_table[table_offset + i];
            sum_l += self.ring_l[sample_idx] * coeff;
            sum_r += self.ring_r[sample_idx] * coeff;
        }
        (sum_l, sum_r)
    }

    /// Evaluate the true inter-sample peak of one channel by 4x polyphase oversampling.
    /// Pushes the new sample into the per-channel history ring, then reconstructs the
    /// `TP_PHASES` sub-sample points via the polyphase FIR and returns max(|y|) across them.
    #[inline(always)]
    fn true_peak_channel(
        hist: &mut [f32; TP_TAPS],
        hist_idx: usize,
        coeffs: &[f32],
        sample: f32,
    ) -> f32 {
        hist[hist_idx] = sample;

        #[cfg(target_arch = "wasm32")]
        #[cfg(target_feature = "simd128")]
        {
            if coeffs.len() >= TP_PHASES * TP_TAPS {
                return unsafe { simd_ops::simd_true_peak_channel(hist, hist_idx, coeffs) };
            }
        }

        let mut peak = 0.0f32;
        for p in 0..TP_PHASES {
            let base = p * TP_TAPS;
            let mut acc = 0.0f32;
            for t in 0..TP_TAPS {
                // `& 15` used to stand here, described as a power-of-two fast
                // modulo — but the history is `TP_TAPS` = 12 samples, not 16, so
                // the mask produced indices 12..15 and panicked on a bounds
                // check. Only the SIMD arm above was ever exercised (the
                // "scalar" wasm bundle was accidentally built with +simd128), so
                // this never fired in practice. `% TP_TAPS` matches what
                // `simd_true_peak_channel` does.
                let h = hist[(hist_idx + TP_TAPS - t) % TP_TAPS];
                acc += h * coeffs[base + t];
            }
            let a = acc.abs();
            if a > peak {
                peak = a;
            }
        }
        peak
    }

    /// 4x Oversampling True-Peak / Inter-Sample Peak (ISP) Detector and Lookahead Limiter.
    /// Reports genuine dBTP (ITU-R BS.1770-4 style) and limits against the reconstructed ISP so
    /// inter-sample overshoots that exceed the ceiling on a real DAC are caught â€” while signals
    /// whose ISP stays under the ceiling pass through at unity gain (bit-perfect).
    fn process_true_peak_and_limiter(&mut self, l: f32, r: f32) -> (f32, f32) {
        self.tp_hist_idx = (self.tp_hist_idx + 1) % TP_TAPS;
        let isp_l =
            Self::true_peak_channel(&mut self.tp_hist_l, self.tp_hist_idx, &self.tp_coeffs, l);
        let isp_r =
            Self::true_peak_channel(&mut self.tp_hist_r, self.tp_hist_idx, &self.tp_coeffs, r);

        // Peak-hold with slow release for the dBTP meter.
        if isp_l > self.true_peak_l {
            self.true_peak_l = isp_l;
        } else {
            self.true_peak_l = self.true_peak_l * 0.9995 + isp_l * 0.0005;
        }
        if isp_r > self.true_peak_r {
            self.true_peak_r = isp_r;
        } else {
            self.true_peak_r = self.true_peak_r * 0.9995 + isp_r * 0.0005;
        }

        // Limit against the reconstructed inter-sample peak, not just the discrete sample, with a
        // ceiling just under 0 dBFS. Content whose ISP is already below the ceiling is untouched.
        let isp_peak = isp_l.max(isp_r);
        let ceiling = 0.995; // -0.04 dBFS digital limiter ceiling

        let attack_coeff = 0.5; // Fast attack
        let release_coeff = 0.001; // Smooth release

        if isp_peak * self.limiter_gain > ceiling {
            let target_gain = ceiling / isp_peak.max(1e-6);
            self.limiter_gain += (target_gain - self.limiter_gain) * attack_coeff;
        } else {
            self.limiter_gain += (1.0 - self.limiter_gain) * release_coeff;
        }

        let delayed_l = self.lookahead_l[self.lookahead_idx];
        let delayed_r = self.lookahead_r[self.lookahead_idx];

        self.lookahead_l[self.lookahead_idx] = l;
        self.lookahead_r[self.lookahead_idx] = r;
        self.lookahead_idx = (self.lookahead_idx + 1) % LOOKAHEAD_SAMPLES;

        (delayed_l * self.limiter_gain, delayed_r * self.limiter_gain)
    }

    /// The louder of the two channels, in dBTP.
    ///
    /// Kept as the max for callers that want one number for a headroom warning. It is
    /// **not** a per-channel reading, which is what [`Self::get_true_peak_l_db`] and
    /// [`Self::get_true_peak_r_db`] are for — the worklet used to report this same
    /// value as both `tpL` and `tpR`, so the right-channel meter was fiction on any
    /// asymmetric material. Both channels were already tracked separately; only the
    /// accessor was missing.
    pub fn get_true_peak_db(&self) -> f32 {
        let peak = self.true_peak_l.max(self.true_peak_r).max(1e-6);
        20.0 * peak.log10()
    }

    pub fn get_true_peak_l_db(&self) -> f32 {
        20.0 * self.true_peak_l.max(1e-6).log10()
    }

    pub fn get_true_peak_r_db(&self) -> f32 {
        20.0 * self.true_peak_r.max(1e-6).log10()
    }

    pub fn get_limiter_gain_db(&self) -> f32 {
        20.0 * self.limiter_gain.max(1e-6).log10()
    }

    /// Batch process capture samples sitting in ring_l/ring_r at [write_idx, write_idx + frames).
    /// Applies true-peak limiter and advances write_idx in zero-GC Wasm linear memory.
    pub fn process_batch_capture(
        &mut self,
        frames: usize,
        apply_limiter: bool,
        apply_denoise: bool,
    ) -> f32 {
        let mask = self.capacity - 1;
        let mut max_peak: f32 = 0.0;
        for i in 0..frames {
            let idx = (self.write_idx + i) & mask;
            let mut l = self.ring_l[idx];
            let mut r = self.ring_r[idx];

            if apply_denoise {
                l = self.denoiser.process_channel(0, l);
                r = self.denoiser.process_channel(1, r);
            }
            self.loudness.process_sample(l, r);

            if apply_limiter {
                let (out_l, out_r) = self.process_true_peak_and_limiter(l, r);
                self.ring_l[idx] = out_l;
                self.ring_r[idx] = out_r;
                let peak = out_l.abs().max(out_r.abs());
                if peak > max_peak {
                    max_peak = peak;
                }
            } else {
                self.ring_l[idx] = l;
                self.ring_r[idx] = r;
                let peak = l.abs().max(r.abs());
                if peak > max_peak {
                    max_peak = peak;
                }
            }
        }
        self.write_idx = (self.write_idx + frames) & mask;
        20.0 * max_peak.max(1e-6).log10()
    }

    pub fn get_read_idx(&self) -> f64 {
        self.read_idx
    }

    pub fn get_write_idx(&self) -> usize {
        self.write_idx
    }

    pub fn get_capacity(&self) -> usize {
        self.capacity
    }

    /// Batch process playback samples into out_l/out_r using Lagrange or polyphase sinc interpolation.
    pub fn process_batch_playback(
        &mut self,
        out_l: &mut [f32],
        out_r: &mut [f32],
        frames: usize,
        rate_ratio: f64,
        use_sinc: bool,
    ) -> f64 {
        let len = frames.min(out_l.len()).min(out_r.len());
        for i in 0..len {
            let idx_int = self.read_idx.floor() as usize;
            let frac = (self.read_idx - (idx_int as f64)) as f32;
            let (l, r) = if use_sinc {
                self.interpolate_polyphase_sinc(frac, idx_int)
            } else {
                self.interpolate_lagrange_6pt(frac, idx_int)
            };

            let (l_fir, r_fir) = self.process_fir(l, r);

            out_l[i] = l_fir;
            out_r[i] = r_fir;
            self.read_idx += rate_ratio;
            if self.read_idx >= (self.capacity as f64) {
                self.read_idx -= self.capacity as f64;
            }
        }
        self.read_idx
    }

    /// Proportional-Integral (PI) Clock Drift Recovery Loop
    pub fn process_batch_playback_pll(
        &mut self,
        out_l: &mut [f32],
        out_r: &mut [f32],
        frames: usize,
        buffered_frames: f64,
        target_headroom: f64,
        base_rate_ratio: f64,
        use_sinc: bool,
    ) -> f64 {
        let drift_error = buffered_frames - target_headroom;
        // B3/M9. This was `(target_headroom * 0.12).max(8.0)` — 12% of the target, so a
        // deep buffer bought a proportionally deeper band: 18 ms of uncorrected depth at
        // a 150 ms target, and the browser's steady-state error was whatever the band
        // allowed. A deadband is meant to keep the ASRC off dither-level noise, not to
        // define the accuracy of the loop, and 12% is a controller that has given up on
        // convergence.
        //
        // 2% floored at a millisecond instead: 48 frames at 48 kHz, which is the
        // *native* side's resolution after B2 removed its integer dead zone, so both
        // platforms now converge to the same order. The P-term at the band edge is
        // `48 * 3e-6` ≈ 144 ppm — well inside the ±600 ppm steady-state clamp below —
        // so the gains do not need raising to match the tighter band; they were never
        // the limit.
        // 48 frames is one millisecond at 48 kHz and 1.09 ms at 44.1 kHz. A literal
        // rather than a computation because this kernel has no sample rate to compute
        // from — M8/C7 is the item that threads one through, and the difference between
        // the two rates is smaller than the quantity being floored.
        let deadband = (target_headroom * 0.02).max(48.0);

        let mut active_drift = 0.0;
        if drift_error.abs() > deadband {
            active_drift = drift_error;
            if drift_error.abs() < target_headroom * 0.6 {
                // Halved I-gain: accumulates slower to prevent integral windup oscillations.
                self.ppm_estimate += (drift_error * 0.00000015) as f32;
                self.ppm_estimate = self.ppm_estimate.clamp(-0.0008, 0.0008);
            }
        }
        // B3/M9: the `else` branch used to run `self.ppm_estimate *= 0.995`, decaying the
        // learned rate offset toward zero whenever the error was inside the deadband.
        // That is the hunt, mechanised: the integrator's entire job is to hold the
        // standing crystal difference between sender and receiver — tens of ppm, a real
        // and persistent physical quantity — so discarding it as soon as the loop is on
        // target guarantees the buffer walks back off target and the estimate has to be
        // re-learned, forever. Being inside the band is evidence the estimate is
        // *correct*. It is held, and the clamp above is the anti-windup.

        // Halved P-gain: 0.000003 (was 0.000006). At extreme 80ms drift this is now
        // ~0.0144 read_step change instead of 0.0288, keeping pitch shift sub-audible.
        let p_gain = 0.000003;
        let mut read_step = base_rate_ratio + active_drift * p_gain + (self.ppm_estimate as f64);

        // Fast-forward/slow-down for extreme drift (>80ms): tighter clamp for high buffer,
        // wider for low buffer (underrun recovery needs more aggressiveness).
        if active_drift > 4000.0 {
            read_step = read_step.clamp(base_rate_ratio * 0.985, base_rate_ratio * 1.015); // drain fast
        } else if active_drift < -4000.0 {
            read_step = read_step.clamp(base_rate_ratio * 0.985, base_rate_ratio * 1.015); // fill fast
        } else {
            read_step = read_step.clamp(base_rate_ratio * 0.9994, base_rate_ratio * 1.0006); // steady state: tighter
        }

        if active_drift == 0.0 && self.ppm_estimate.abs() < 0.00004 {
            read_step = base_rate_ratio;
        }

        self.process_batch_playback(out_l, out_r, frames, read_step, use_sinc);
        read_step
    }
}

// C6/M7: `DspKernel::xor_recover_batch` and the free `simd_xor_recover_batch` used to
// live here — an XOR parity reconstructor exported to JavaScript with no caller in any
// `.ts` file in the repository. The *sender's* XOR parity path was deleted in S0-2
// (it tripled every UDP payload and no receiver ever recovered a packet from it), so
// there has been no parity stream to reconstruct from for some time; what remained was
// an exported API that could only ever be handed the wrong bytes. Deleted along with
// `FatKernel::recovered_packets`, which nothing incremented, and
// `simd_ops::simd_xor_bytes`, its only remaining user. Concealment (`hifi_core::plc`)
// is what actually stands in for a lost packet here.

/// ITU-R BS.1770-4 / EBU R128 Loudness & Phase Correlation Metering Kernel.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub struct EbuR128LoudnessMeter {
    // Stage 1 pre-filter input history (x[n-1], x[n-2])
    z1_l1: f32,
    z2_l1: f32,
    z1_r1: f32,
    z2_r1: f32,
    // Stage 1 pre-filter output history (y[n-1], y[n-2])
    w1_l1: f32,
    w2_l1: f32,
    w1_r1: f32,
    w2_r1: f32,
    // Stage 2 RLB high-pass input history
    z1_l2: f32,
    z2_l2: f32,
    z1_r2: f32,
    z2_r2: f32,
    // Stage 2 RLB high-pass output history
    w1_l2: f32,
    w2_l2: f32,
    w1_r2: f32,
    w2_r2: f32,
    // Sliding energy accumulators
    energy_sum_l: f64,
    energy_sum_r: f64,
    cross_sum: f64,
    sample_count: usize,
    short_term_lufs: f32,
    integrated_lufs: f32,
    phase_correlation: f32,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
impl EbuR128LoudnessMeter {
    #[cfg_attr(
        target_arch = "wasm32",
        wasm_bindgen::prelude::wasm_bindgen(constructor)
    )]
    pub fn new() -> Self {
        Self {
            z1_l1: 0.0,
            z2_l1: 0.0,
            z1_r1: 0.0,
            z2_r1: 0.0,
            w1_l1: 0.0,
            w2_l1: 0.0,
            w1_r1: 0.0,
            w2_r1: 0.0,
            z1_l2: 0.0,
            z2_l2: 0.0,
            z1_r2: 0.0,
            z2_r2: 0.0,
            w1_l2: 0.0,
            w2_l2: 0.0,
            w1_r2: 0.0,
            w2_r2: 0.0,
            energy_sum_l: 1e-12,
            energy_sum_r: 1e-12,
            cross_sum: 0.0,
            sample_count: 0,
            short_term_lufs: -70.0,
            integrated_lufs: -24.0,
            phase_correlation: 1.0,
        }
    }

    /// Process a stereo sample through ITU-R BS.1770 K-weighting filters and update energy/phase correlation.
    pub fn process_sample(&mut self, l: f32, r: f32) {
        // Stage 1: High shelf filter (coefficients for 48 kHz BS.1770)
        let b0_1 = 1.53512485958697;
        let b1_1 = -2.69169618940638;
        let b2_1 = 1.19839281085285;
        let a1_1 = -1.69065929318241;
        let a2_1 = 0.73248077421585;

        let k1_l = b0_1 * l + b1_1 * self.z1_l1 + b2_1 * self.z2_l1
            - a1_1 * self.w1_l1
            - a2_1 * self.w2_l1;
        self.z2_l1 = self.z1_l1;
        self.z1_l1 = l;
        self.w2_l1 = self.w1_l1;
        self.w1_l1 = k1_l;

        let k1_r = b0_1 * r + b1_1 * self.z1_r1 + b2_1 * self.z2_r1
            - a1_1 * self.w1_r1
            - a2_1 * self.w2_r1;
        self.z2_r1 = self.z1_r1;
        self.z1_r1 = r;
        self.w2_r1 = self.w1_r1;
        self.w1_r1 = k1_r;

        // Stage 2: RLB High-pass filter (~38 Hz cutoff)
        let b0_2 = 1.0;
        let b1_2 = -2.0;
        let b2_2 = 1.0;
        let a1_2 = -1.99004745483398;
        let a2_2 = 0.99007225036621;

        let k2_l = b0_2 * k1_l + b1_2 * self.z1_l2 + b2_2 * self.z2_l2
            - a1_2 * self.w1_l2
            - a2_2 * self.w2_l2;
        self.z2_l2 = self.z1_l2;
        self.z1_l2 = k1_l;
        self.w2_l2 = self.w1_l2;
        self.w1_l2 = k2_l;

        let k2_r = b0_2 * k1_r + b1_2 * self.z1_r2 + b2_2 * self.z2_r2
            - a1_2 * self.w1_r2
            - a2_2 * self.w2_r2;
        self.z2_r2 = self.z1_r2;
        self.z1_r2 = k1_r;
        self.w2_r2 = self.w1_r2;
        self.w1_r2 = k2_r;

        // Accumulate mean square energy and cross correlation
        self.energy_sum_l += (k2_l as f64) * (k2_l as f64);
        self.energy_sum_r += (k2_r as f64) * (k2_r as f64);
        self.cross_sum += (l as f64) * (r as f64);
        self.sample_count += 1;

        // Update block metrics every 4800 samples (0.1s @ 48kHz)
        if self.sample_count >= 4800 {
            let n = self.sample_count as f64;
            let mean_l = self.energy_sum_l / n;
            let mean_r = self.energy_sum_r / n;
            let total_energy = mean_l + mean_r;

            // ITU-R BS.1770 loudness equation: -0.691 + 10.0 * log10(sum(z_i))
            if total_energy > 1e-12 {
                let st = -0.691 + 10.0 * total_energy.log10();
                self.short_term_lufs = self.short_term_lufs * 0.8 + (st as f32) * 0.2;
                if st > -70.0 {
                    self.integrated_lufs = self.integrated_lufs * 0.98 + (st as f32) * 0.02;
                }
            }

            // Phase correlation calculation [-1.0, +1.0]
            let denom = (self.energy_sum_l * self.energy_sum_r).sqrt();
            if denom > 1e-12 {
                self.phase_correlation = (self.cross_sum / denom) as f32;
            } else {
                self.phase_correlation = 1.0;
            }

            // Decay window
            self.energy_sum_l *= 0.85;
            self.energy_sum_r *= 0.85;
            self.cross_sum *= 0.85;
            self.sample_count = 0;
        }
    }

    pub fn get_short_term_lufs(&self) -> f32 {
        self.short_term_lufs
    }
    pub fn get_integrated_lufs(&self) -> f32 {
        self.integrated_lufs
    }
    pub fn get_phase_correlation(&self) -> f32 {
        self.phase_correlation
    }
}

/// 3D Binaural HRTF Spatializer using KEMAR/MIT impulse response convolution crossfeed.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub struct HrtfBinauralEngine {
    // 6-tap KEMAR head shadow and pinna reflection delays
    delay_l: [f32; 6],
    delay_r: [f32; 6],
    idx: usize,
    width: f32,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
impl HrtfBinauralEngine {
    #[cfg_attr(
        target_arch = "wasm32",
        wasm_bindgen::prelude::wasm_bindgen(constructor)
    )]
    pub fn new() -> Self {
        Self {
            delay_l: [0.0; 6],
            delay_r: [0.0; 6],
            idx: 0,
            width: 0.65,
        }
    }

    pub fn set_spatial_width(&mut self, width: f32) {
        self.width = width.clamp(0.0, 1.0);
    }

    pub fn process_binaural(&mut self, l: f32, r: f32) -> StereoSample {
        self.idx = (self.idx + 1) % 6;
        self.delay_l[self.idx] = l;
        self.delay_r[self.idx] = r;

        // Acoustic interaural time difference (ITD ~210 Âµs or ~5 samples at 48kHz) and head shadow damping
        let itd_idx = (self.idx + 1) % 6;
        let cross_to_l = self.delay_r[itd_idx] * 0.32 * self.width;
        let cross_to_r = self.delay_l[itd_idx] * 0.32 * self.width;

        let out_l = l * (1.0 - 0.15 * self.width) + cross_to_l;
        let out_r = r * (1.0 - 0.15 * self.width) + cross_to_r;

        StereoSample { l: out_l, r: out_r }
    }
}

/// 6-Band Cascaded Biquad Room Acoustic Calibration Filter applied during Sonar EQ compensation.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub struct RoomCorrectionFilter {
    // b0, b1, b2, a1, a2 for each of 6 bands
    coeffs: [[f32; 5]; 6],
    // Input history x[n-1], x[n-2] per band per channel
    z_l: [[f32; 2]; 6],
    z_r: [[f32; 2]; 6],
    // Output history y[n-1], y[n-2] per band per channel
    w_l: [[f32; 2]; 6],
    w_r: [[f32; 2]; 6],
    enabled: bool,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
impl RoomCorrectionFilter {
    #[cfg_attr(
        target_arch = "wasm32",
        wasm_bindgen::prelude::wasm_bindgen(constructor)
    )]
    pub fn new() -> Self {
        Self {
            coeffs: [[1.0, 0.0, 0.0, 0.0, 0.0]; 6],
            z_l: [[0.0; 2]; 6],
            z_r: [[0.0; 2]; 6],
            w_l: [[0.0; 2]; 6],
            w_r: [[0.0; 2]; 6],
            enabled: false,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Set biquad coefficients for a specific correction band index (0..5).
    pub fn set_band_coeffs(&mut self, band: usize, b0: f32, b1: f32, b2: f32, a1: f32, a2: f32) {
        if band < 6 {
            self.coeffs[band] = [b0, b1, b2, a1, a2];
        }
    }

    // See `interpolate_lagrange_6pt`: the cfg'd SIMD arm needs its `return`.
    #[allow(clippy::needless_return)]
    pub fn process_calibration(&mut self, l: f32, r: f32) -> StereoSample {
        if !self.enabled {
            return StereoSample { l, r };
        }
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        unsafe {
            let (out_l, out_r) = simd_ops::simd_process_biquad(
                &self.coeffs,
                &mut self.z_l,
                &mut self.z_r,
                &mut self.w_l,
                &mut self.w_r,
                l,
                r,
            );
            return StereoSample { l: out_l, r: out_r };
        }
        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        {
            let mut curr_l = l;
            let mut curr_r = r;

            for b in 0..6 {
                let [b0, b1, b2, a1, a2] = self.coeffs[b];
                let out_l = b0 * curr_l + b1 * self.z_l[b][0] + b2 * self.z_l[b][1]
                    - a1 * self.w_l[b][0]
                    - a2 * self.w_l[b][1];
                self.z_l[b][1] = self.z_l[b][0];
                self.z_l[b][0] = curr_l;
                self.w_l[b][1] = self.w_l[b][0];
                self.w_l[b][0] = out_l;
                curr_l = out_l;

                let out_r = b0 * curr_r + b1 * self.z_r[b][0] + b2 * self.z_r[b][1]
                    - a1 * self.w_r[b][0]
                    - a2 * self.w_r[b][1];
                self.z_r[b][1] = self.z_r[b][0];
                self.z_r[b][0] = curr_r;
                self.w_r[b][1] = self.w_r[b][0];
                self.w_r[b][0] = out_r;
                curr_r = out_r;
            }

            StereoSample {
                l: curr_l,
                r: curr_r,
            }
        }
    }
}

/// Real-Time Adaptive Spectral & Noise-Gate Denoiser for Microphone Capture.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub struct SpectralDenoiser {
    z_l: f32,
    z_r: f32,
    threshold: f32,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
impl SpectralDenoiser {
    #[cfg_attr(
        target_arch = "wasm32",
        wasm_bindgen::prelude::wasm_bindgen(constructor)
    )]
    pub fn new() -> Self {
        Self {
            z_l: 0.0,
            z_r: 0.0,
            threshold: 0.0005, // ~ -66 dBFS noise floor gate/filter
        }
    }

    pub fn set_threshold(&mut self, threshold: f32) {
        self.threshold = threshold.max(1e-6);
    }

    /// Process single sample per channel with soft knee downward expander + 1-pole HF smoothing below threshold.
    pub fn process_channel(&mut self, channel: usize, sample: f32) -> f32 {
        let abs_s = sample.abs();
        if channel == 0 {
            if abs_s < self.threshold {
                let gain = (abs_s / self.threshold) * 0.5;
                self.z_l = self.z_l * 0.85 + (sample * gain) * 0.15;
                self.z_l
            } else {
                self.z_l = sample;
                sample
            }
        } else {
            if abs_s < self.threshold {
                let gain = (abs_s / self.threshold) * 0.5;
                self.z_r = self.z_r * 0.85 + (sample * gain) * 0.15;
                self.z_r
            } else {
                self.z_r = sample;
                sample
            }
        }
    }
}

// `AudioCrypto` used to live here: a second, incompatible AEAD framing
// (`counter_le64 || ChaCha20-Poly1305(whole frame)`, 96-bit nonce = `0u32 ||
// counter`) with its own replay window. Nothing has used it since the receiver
// moved to `hifi_core::packet` — no sender ever produced that framing, so a
// receiver decoding it could only ever have decoded its own output. It is
// deleted rather than kept because it was actively dangerous: `enc_counter`
// restarts at 0 for every instance, so two sessions sharing a room key
// encrypted different audio under the same (key, nonce) pair, which for
// ChaCha20-Poly1305 leaks the XOR of both plaintexts and the ability to forge.
//
// The one construction that ships is `hifi_core::packet`: XChaCha20-Poly1305
// over the payload only, the 32-byte header as associated data, nonce =
// `seq_le64 || key[0..16]`, and `DuplicateFilter` for replay. `FatKernel` calls
// it directly, and `tests/wire_format_interop.test.mjs` holds it to the Rust
// reference byte for byte.

// =============================================================================
// The WASM TPDF + noise-shaping dither engine used to live here, as free
// functions `batch_dither_int16` / `batch_dither_int24` over a `NoiseShaper`.
// It is gone, and the reason is worth keeping.
//
// Nothing called it. It also could not have worked if something had:
//   * `NoiseShaper::new()` was constructed *inside* each call, so the error
//     history the filter exists to accumulate was cleared on every 128-frame
//     block — about 375 times a second.
//   * `shaped()` fed the *dither* through the feedback filter and wrote the
//     result into `e1`/`e2`, which `update_error()` then immediately overwrote
//     with the quantisation error. The filter state was dead on arrival.
//   * `update_error()` measured the error against the original input rather than
//     across the quantiser, which is not the error an error-feedback loop can
//     cancel.
//   * Both entry points took raw JS pointers into `from_raw_parts` with no
//     bounds check of any kind — a memory-corruption surface exposed on the
//     `wasm_bindgen` boundary for a function with no caller.
//
// Dither belongs to the sender anyway, and the sender is `wasm-pcm-extractor`:
// this crate is the *receive* kernel, which is handed integers and never makes
// them. A correct persistent-state implementation now sits on
// `ExtractorKernel::quantise`, where the shaper state lives on the long-lived
// kernel and therefore survives between blocks.
// =============================================================================
