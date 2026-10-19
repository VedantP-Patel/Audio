//! SIMD-128 Audio DSP Intrinsics (`#[cfg(target_feature = "simd128")]`)
//!
//! Evaluates 4-wide vector SIMD operations using `core::arch::wasm32::*` intrinsics (`v128`,
//! `f32x4_mul`, `f32x4_add`, `f32x4_splat`, `v128_xor`, `v128_load`, `v128_store`) for:
//! 1. 6-point Lagrange interpolation (`simd_lagrange_6pt`)
//! 2. K-Weighting & Room Calibration biquad cascades (`simd_process_biquad`)

#![allow(unused_unsafe)]
// Every pointer cast in this file feeds `v128_load` / `v128_store`, both of
// which are documented as performing *unaligned* accesses — so the
// stricter-alignment warning does not apply to any of them.
#![allow(clippy::cast_ptr_alignment)]

#[cfg(target_arch = "wasm32")]
#[allow(unused_imports)]
// Wildcard is deliberate for an intrinsics module; see lib.rs.
#[allow(clippy::wildcard_imports)]
use core::arch::wasm32::*;

/// SIMD-128 evaluation of 6-Point 5th-Order Lagrange polynomial spline interpolation.
/// Evaluates left and right channel inner products using `f32x4` vector operations.
///
/// # Safety
///
/// `capacity` must be a power of two and must not exceed the length of either
/// `ring_l` or `ring_r`; the six taps are masked with `capacity - 1`, so a
/// `capacity` larger than the real ring indexes out of bounds. All indexing here
/// is bounds-checked slice indexing, so a violation panics rather than reading
/// wild memory — the `unsafe` is for the intrinsics, not the addressing.
#[cfg(target_arch = "wasm32")]
#[cfg(target_feature = "simd128")]
#[inline(always)]
pub unsafe fn simd_lagrange_6pt(
    ring_l: &[f32],
    ring_r: &[f32],
    capacity: usize,
    t: f32,
    idx_int: usize,
) -> (f32, f32) {
    let mask = capacity - 1;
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

    let idx_m2 = (idx_int + capacity - 2) & mask;
    let idx_m1 = (idx_int + capacity - 1) & mask;
    let idx_0 = idx_int & mask;
    let idx_p1 = (idx_int + 1) & mask;
    let idx_p2 = (idx_int + 2) & mask;
    let idx_p3 = (idx_int + 3) & mask;

    // Pack 4 weights into vector 1 and remaining 2 weights into vector 2
    let w_vec1 = f32x4(w_m2, w_m1, w_0, w_p1);
    let w_vec2 = f32x4(w_p2, w_p3, 0.0, 0.0);

    let l_vec1 = f32x4(
        ring_l[idx_m2],
        ring_l[idx_m1],
        ring_l[idx_0],
        ring_l[idx_p1],
    );
    let l_vec2 = f32x4(ring_l[idx_p2], ring_l[idx_p3], 0.0, 0.0);

    let r_vec1 = f32x4(
        ring_r[idx_m2],
        ring_r[idx_m1],
        ring_r[idx_0],
        ring_r[idx_p1],
    );
    let r_vec2 = f32x4(ring_r[idx_p2], ring_r[idx_p3], 0.0, 0.0);

    let acc_l = f32x4_add(f32x4_mul(l_vec1, w_vec1), f32x4_mul(l_vec2, w_vec2));
    let acc_r = f32x4_add(f32x4_mul(r_vec1, w_vec1), f32x4_mul(r_vec2, w_vec2));

    let out_l = f32x4_extract_lane::<0>(acc_l)
        + f32x4_extract_lane::<1>(acc_l)
        + f32x4_extract_lane::<2>(acc_l)
        + f32x4_extract_lane::<3>(acc_l);
    let out_r = f32x4_extract_lane::<0>(acc_r)
        + f32x4_extract_lane::<1>(acc_r)
        + f32x4_extract_lane::<2>(acc_r)
        + f32x4_extract_lane::<3>(acc_r);

    (out_l, out_r)
}

/// SIMD-128 evaluation of 6-band cascaded biquads (K-Weighting / Room Correction).
/// Processes Left and Right channels concurrently using 128-bit vector registers.
///
/// # Safety
///
/// Every slice argument is a fixed-size array reference, and all indexing is
/// bounds-checked, so there are no additional preconditions: `unsafe` here only
/// reflects the `core::arch::wasm32` intrinsics, which require the `simd128`
/// target feature that the `cfg` above already guarantees.
#[cfg(target_arch = "wasm32")]
#[cfg(target_feature = "simd128")]
#[inline(always)]
pub unsafe fn simd_process_biquad(
    coeffs: &[[f32; 5]; 6],
    z_l: &mut [[f32; 2]; 6],
    z_r: &mut [[f32; 2]; 6],
    w_l: &mut [[f32; 2]; 6],
    w_r: &mut [[f32; 2]; 6],
    l: f32,
    r: f32,
) -> (f32, f32) {
    let mut curr_l = l;
    let mut curr_r = r;

    for b in 0..6 {
        let [b0, b1, b2, a1, a2] = coeffs[b];
        let vec_curr = f32x4(curr_l, curr_r, 0.0, 0.0);
        let vec_z0 = f32x4(z_l[b][0], z_r[b][0], 0.0, 0.0);
        let vec_z1 = f32x4(z_l[b][1], z_r[b][1], 0.0, 0.0);
        let vec_w0 = f32x4(w_l[b][0], w_r[b][0], 0.0, 0.0);
        let vec_w1 = f32x4(w_l[b][1], w_r[b][1], 0.0, 0.0);

        let vb0 = f32x4_splat(b0);
        let vb1 = f32x4_splat(b1);
        let vb2 = f32x4_splat(b2);
        let va1 = f32x4_splat(a1);
        let va2 = f32x4_splat(a2);

        let mut out_vec = f32x4_mul(vb0, vec_curr);
        out_vec = f32x4_add(out_vec, f32x4_mul(vb1, vec_z0));
        out_vec = f32x4_add(out_vec, f32x4_mul(vb2, vec_z1));
        let sub_vec = f32x4_add(f32x4_mul(va1, vec_w0), f32x4_mul(va2, vec_w1));
        out_vec = f32x4_sub(out_vec, sub_vec);

        let out_l = f32x4_extract_lane::<0>(out_vec);
        let out_r = f32x4_extract_lane::<1>(out_vec);

        z_l[b][1] = z_l[b][0];
        z_l[b][0] = curr_l;
        w_l[b][1] = w_l[b][0];
        w_l[b][0] = out_l;
        curr_l = out_l;

        z_r[b][1] = z_r[b][0];
        z_r[b][0] = curr_r;
        w_r[b][1] = w_r[b][0];
        w_r[b][0] = out_r;
        curr_r = out_r;
    }

    (curr_l, curr_r)
}

// `simd_fir_dot_product` used to live here: a time-domain 4096-tap FIR dot
// product. The room-correction convolver has been FFT-based overlap-save
// (`convolver.rs`) for some time, so nothing called it. Removed rather than left
// as dead code — the FFT path is O(n log n) against this one's O(n²) per block,
// so it is not a fallback worth keeping either.
//
// C6/M7: `simd_xor_bytes` went the same way — a 16-byte chunked `v128_xor` for XOR FEC
// packet reconstruction. Its only caller was `simd_xor_recover_batch`, which had no
// caller of its own, and the sender-side parity stream it reconstructed from was deleted
// in S0-2. Not kept as a fast path for a format nothing produces.

/// SIMD-128 Dot Product for 32-Tap ASRC Polyphase Resampling.
/// Processes Left and Right channels concurrently using 128-bit vector registers.
///
/// # Safety
///
/// No preconditions: the loop bound is the minimum of all three slice lengths
/// (capped at 32) and the scalar tail uses checked indexing.
#[cfg(target_arch = "wasm32")]
#[cfg(target_feature = "simd128")]
#[inline(always)]
pub unsafe fn simd_asrc_dot_product(hist_l: &[f32], hist_r: &[f32], coeffs: &[f32]) -> (f32, f32) {
    let mut sum_l_vec = f32x4_splat(0.0);
    let mut sum_r_vec = f32x4_splat(0.0);
    let mut i = 0;
    let len = 32.min(coeffs.len()).min(hist_l.len()).min(hist_r.len());

    // SAFETY: `len` is clamped to the shortest of the three slices, so every
    // 16-byte `v128_load` at offset `i` with `i + 4 <= len` stays in bounds of
    // all three. `v128_load` is documented as unaligned-safe.
    unsafe {
        while i + 4 <= len {
            let c = v128_load(coeffs.as_ptr().add(i).cast::<v128>());
            let hl = v128_load(hist_l.as_ptr().add(i).cast::<v128>());
            let hr = v128_load(hist_r.as_ptr().add(i).cast::<v128>());
            sum_l_vec = f32x4_add(sum_l_vec, f32x4_mul(hl, c));
            sum_r_vec = f32x4_add(sum_r_vec, f32x4_mul(hr, c));
            i += 4;
        }
    }

    let mut out_l = f32x4_extract_lane::<0>(sum_l_vec)
        + f32x4_extract_lane::<1>(sum_l_vec)
        + f32x4_extract_lane::<2>(sum_l_vec)
        + f32x4_extract_lane::<3>(sum_l_vec);
    let mut out_r = f32x4_extract_lane::<0>(sum_r_vec)
        + f32x4_extract_lane::<1>(sum_r_vec)
        + f32x4_extract_lane::<2>(sum_r_vec)
        + f32x4_extract_lane::<3>(sum_r_vec);

    while i < len {
        out_l += hist_l[i] * coeffs[i];
        out_r += hist_r[i] * coeffs[i];
        i += 1;
    }

    (out_l, out_r)
}

/// SIMD-128 4x True-Peak / Inter-Sample Peak (ISP) Polyphase Interpolator.
/// Reconstructs 4 phases across 12 taps using 128-bit vector dot products.
///
/// # Safety
///
/// `coeffs` must hold at least 48 values (4 phases x 12 taps). Shorter slices
/// return 0.0 rather than reading out of bounds, but callers should not rely on
/// that: it means the interpolator was mis-wired.
#[cfg(target_arch = "wasm32")]
#[cfg(target_feature = "simd128")]
#[inline(always)]
pub unsafe fn simd_true_peak_channel(hist: &[f32; 12], hist_idx: usize, coeffs: &[f32]) -> f32 {
    // 4 phases x 12 taps. Without this the `base + 8` load below runs past the
    // end of `coeffs` for any shorter slice, which is UB rather than a bad number.
    if coeffs.len() < 48 {
        return 0.0;
    }

    let mut unrolled = [0.0f32; 12];
    for t in 0..12 {
        unrolled[t] = hist[(hist_idx + 12 - t) % 12];
    }
    // SAFETY: `unrolled` is exactly 12 f32s, so the three loads at 0/+4/+8 cover
    // it exactly and no further.
    let (h0, h1, h2) = unsafe {
        (
            v128_load(unrolled.as_ptr().cast::<v128>()),
            v128_load(unrolled.as_ptr().add(4).cast::<v128>()),
            v128_load(unrolled.as_ptr().add(8).cast::<v128>()),
        )
    };

    let mut peak = 0.0f32;
    for p in 0..4 {
        let base = p * 12;
        // SAFETY: `coeffs.len() >= 48` was checked above and `base + 8 <= 44`.
        let (c0, c1, c2) = unsafe {
            (
                v128_load(coeffs.as_ptr().add(base).cast::<v128>()),
                v128_load(coeffs.as_ptr().add(base + 4).cast::<v128>()),
                v128_load(coeffs.as_ptr().add(base + 8).cast::<v128>()),
            )
        };

        #[cfg(target_feature = "relaxed-simd")]
        let (v0, v1, v2) = {
            (
                f32x4_relaxed_madd(h0, c0, f32x4_splat(0.0)),
                f32x4_relaxed_madd(h1, c1, f32x4_splat(0.0)),
                f32x4_relaxed_madd(h2, c2, f32x4_splat(0.0)),
            )
        };
        #[cfg(not(target_feature = "relaxed-simd"))]
        let (v0, v1, v2) = { (f32x4_mul(h0, c0), f32x4_mul(h1, c1), f32x4_mul(h2, c2)) };

        let sum = f32x4_add(f32x4_add(v0, v1), v2);
        let out = f32x4_extract_lane::<0>(sum)
            + f32x4_extract_lane::<1>(sum)
            + f32x4_extract_lane::<2>(sum)
            + f32x4_extract_lane::<3>(sum);

        let abs = if out < 0.0 { -out } else { out };
        if abs > peak {
            peak = abs;
        }
    }
    peak
}
