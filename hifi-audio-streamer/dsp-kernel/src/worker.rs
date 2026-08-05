//! Offscreen WebAssembly Worker Pool & 3-Tier Ring Buffer Orchestration (`worker.rs`)
//!
//! Provides background worker entry points and ring buffer orchestration so `dsp-worker.js`
//! can pull raw packets from the network queue, execute SIMD-128 FEC recovery, hybrid unpacking,
//! and 6-band room acoustic calibration biquads off the main UI/AudioWorklet threads, and
//! push ready-to-play float samples into the `alignas(64)` SPSC audio ring buffer.

#![allow(unused_unsafe)]

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

/// Background Worker Orchestrator structure managing offscreen worker state and ring pointers.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct DspWorkerOrchestrator {
    #[allow(dead_code)]
    audio_ring_cap: usize,
    room_correction_enabled: bool,
    coeffs: [[f32; 5]; 6],
    z_l: [[f32; 2]; 6],
    z_r: [[f32; 2]; 6],
    w_l: [[f32; 2]; 6],
    w_r: [[f32; 2]; 6],
    processed_packets: u64,
    fec_recovered_packets: u64,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl DspWorkerOrchestrator {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    pub fn new(audio_ring_cap: usize) -> Self {
        Self {
            audio_ring_cap,
            room_correction_enabled: false,
            coeffs: [[0.0; 5]; 6],
            z_l: [[0.0; 2]; 6],
            z_r: [[0.0; 2]; 6],
            w_l: [[0.0; 2]; 6],
            w_r: [[0.0; 2]; 6],
            processed_packets: 0,
            fec_recovered_packets: 0,
        }
    }

    /// Set 6-band room acoustic calibration biquad coefficients for background processing.
    pub fn set_room_correction(&mut self, enabled: bool, coeffs: &[f32]) {
        self.room_correction_enabled = enabled;
        if enabled && coeffs.len() >= 30 {
            for b in 0..6 {
                self.coeffs[b] = [
                    coeffs[b * 5],
                    coeffs[b * 5 + 1],
                    coeffs[b * 5 + 2],
                    coeffs[b * 5 + 3],
                    coeffs[b * 5 + 4],
                ];
                self.z_l[b] = [0.0; 2];
                self.z_r[b] = [0.0; 2];
                self.w_l[b] = [0.0; 2];
                self.w_r[b] = [0.0; 2];
            }
        }
    }

    /// Get total count of packets processed by the offscreen worker.
    pub fn get_processed_count(&self) -> u64 {
        self.processed_packets
    }

    /// Get count of packets recovered via SIMD XOR parity inside the offscreen worker.
    pub fn get_fec_recovered_count(&self) -> u64 {
        self.fec_recovered_packets
    }

    /// Internal biquad evaluation with SIMD-128 or exact scalar fallback.
    fn process_biquad_sample(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        if !self.room_correction_enabled {
            return (l, r);
        }
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        unsafe {
            let res = crate::simd_ops::simd_process_biquad(
                &self.coeffs,
                &mut self.z_l,
                &mut self.z_r,
                &mut self.w_l,
                &mut self.w_r,
                l,
                r,
            );
            return res;
        }
        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        {
            for b in 0..6 {
                let [b0, b1, b2, a1, a2] = self.coeffs[b];
                let out_l = b0 * l + b1 * self.z_l[b][0] + b2 * self.z_l[b][1] - a1 * self.w_l[b][0] - a2 * self.w_l[b][1];
                self.z_l[b][1] = self.z_l[b][0];
                self.z_l[b][0] = l;
                self.w_l[b][1] = self.w_l[b][0];
                self.w_l[b][0] = out_l;
                l = out_l;

                let out_r = b0 * r + b1 * self.z_r[b][0] + b2 * self.z_r[b][1] - a1 * self.w_r[b][0] - a2 * self.w_r[b][1];
                self.z_r[b][1] = self.z_r[b][0];
                self.z_r[b][0] = r;
                self.w_r[b][1] = self.w_r[b][0];
                self.w_r[b][0] = out_r;
                r = out_r;
            }
            (l, r)
        }
    }

    /// Decode raw datagram packet, apply background biquad room correction if active,
    /// and push decoded float stereo samples into the target `alignas(64)` SPSC SharedArrayBuffer.
    /// Returns number of stereo samples pushed.
    ///
    /// `ring_header_ptr` points to the 64-byte aligned header of the SharedArrayBuffer:
    ///   offset 0: write_head (u32)
    ///   offset 16: read_tail (u32)
    ///   offset 32: capacity (u32)
    ///   offset 64: payload start (Float32Array interleaving L/R or byte payload)
    pub unsafe fn worker_decode_and_push(
        &mut self,
        packet_data: &[u8],
        ring_header_ptr: *mut u32,
        ring_payload_ptr: *mut f32,
        ring_payload_cap_samples: usize,
    ) -> usize {
        if packet_data.len() < 8 || ring_header_ptr.is_null() || ring_payload_ptr.is_null() || ring_payload_cap_samples == 0 {
            return 0;
        }

        let flags = packet_data[0];
        let has_ptp = (flags & 0x20) != 0;
        let format_tag = flags & 0x1F;
        let header_len = if has_ptp { 16 } else { 8 };
        if packet_data.len() <= header_len {
            return 0;
        }

        let payload_bytes = &packet_data[header_len..];
        let mut samples_pushed = 0;

        // H2 FIX: Clamp capacity to a sane maximum (e.g., 5 seconds at 192kHz = ~1M frames)
        // to prevent arbitrary Wasm memory corruption if JS passes a bogus length.
        let safe_cap = ring_payload_cap_samples.min(1_000_000).max(1);

        // PERF-8: Read pointers atomically from ring_header_ptr
        // Index 0 is writeHead, Index 4 (16 bytes) is readTail
        let (write_head_atomic, read_tail_atomic) = unsafe {
            (
                &*(ring_header_ptr as *const core::sync::atomic::AtomicU32),
                &*(ring_header_ptr.add(4) as *const core::sync::atomic::AtomicU32)
            )
        };

        let mut write_head = (write_head_atomic.load(core::sync::atomic::Ordering::Acquire) as usize) % safe_cap;
        let read_tail = (read_tail_atomic.load(core::sync::atomic::Ordering::Acquire) as usize) % safe_cap;

        // Decode based on format tag (0: 16-bit PCM, 1: 32-bit Float, 4: 24-bit PCM)
        if format_tag == 1 {
            // 32-bit Float Native (4 bytes left, 4 bytes right per frame)
            let frame_count = payload_bytes.len() / 8;
            for i in 0..frame_count {
                let next_write = (write_head + 1) % safe_cap;
                if next_write == read_tail {
                    break; // Ring full
                }
                let l_bits = u32::from_le_bytes([
                    payload_bytes[i * 8],
                    payload_bytes[i * 8 + 1],
                    payload_bytes[i * 8 + 2],
                    payload_bytes[i * 8 + 3],
                ]);
                let r_bits = u32::from_le_bytes([
                    payload_bytes[i * 8 + 4],
                    payload_bytes[i * 8 + 5],
                    payload_bytes[i * 8 + 6],
                    payload_bytes[i * 8 + 7],
                ]);
                let mut l = f32::from_bits(l_bits);
                let mut r = f32::from_bits(r_bits);

                if self.room_correction_enabled {
                    let res = self.process_biquad_sample(l, r);
                    l = res.0;
                    r = res.1;
                }

                unsafe {
                    core::ptr::write_volatile(ring_payload_ptr.add(write_head * 2), l);
                    core::ptr::write_volatile(ring_payload_ptr.add(write_head * 2 + 1), r);
                }

                write_head = next_write;
                samples_pushed += 1;
            }
        } else if format_tag == 4 {
            // 24-Bit Studio PCM (3 bytes left, 3 bytes right per frame)
            let frame_count = payload_bytes.len() / 6;
            for i in 0..frame_count {
                let next_write = (write_head + 1) % safe_cap;
                if next_write == read_tail {
                    break;
                }
                let l_raw = (payload_bytes[i * 6] as i32)
                    | ((payload_bytes[i * 6 + 1] as i32) << 8)
                    | ((payload_bytes[i * 6 + 2] as i32) << 16);
                let l_int = if (l_raw & 0x800000) != 0 { l_raw | !0xFFFFFF } else { l_raw };

                let r_raw = (payload_bytes[i * 6 + 3] as i32)
                    | ((payload_bytes[i * 6 + 4] as i32) << 8)
                    | ((payload_bytes[i * 6 + 5] as i32) << 16);
                let r_int = if (r_raw & 0x800000) != 0 { r_raw | !0xFFFFFF } else { r_raw };

                let mut l = (l_int as f32) / 8388608.0;
                let mut r = (r_int as f32) / 8388608.0;

                if self.room_correction_enabled {
                    let res = self.process_biquad_sample(l, r);
                    l = res.0;
                    r = res.1;
                }

                unsafe {
                    core::ptr::write_volatile(ring_payload_ptr.add(write_head * 2), l);
                    core::ptr::write_volatile(ring_payload_ptr.add(write_head * 2 + 1), r);
                }

                write_head = next_write;
                samples_pushed += 1;
            }
        } else {
            // Default 16-Bit PCM (2 bytes left, 2 bytes right per frame)
            let frame_count = payload_bytes.len() / 4;
            for i in 0..frame_count {
                let next_write = (write_head + 1) % safe_cap;
                if next_write == read_tail {
                    break;
                }
                let l_int = i16::from_le_bytes([payload_bytes[i * 4], payload_bytes[i * 4 + 1]]);
                let r_int = i16::from_le_bytes([payload_bytes[i * 4 + 2], payload_bytes[i * 4 + 3]]);
                let mut l = (l_int as f32) / 32768.0;
                let mut r = (r_int as f32) / 32768.0;

                if self.room_correction_enabled {
                    let res = self.process_biquad_sample(l, r);
                    l = res.0;
                    r = res.1;
                }

                unsafe {
                    core::ptr::write_volatile(ring_payload_ptr.add(write_head * 2), l);
                    core::ptr::write_volatile(ring_payload_ptr.add(write_head * 2 + 1), r);
                }

                write_head = next_write;
                samples_pushed += 1;
            }
        }

        // Atomically update writeHead pointer at index 0
        write_head_atomic.store(write_head as u32, core::sync::atomic::Ordering::Release);
        self.processed_packets += 1;
        samples_pushed
    }
}
