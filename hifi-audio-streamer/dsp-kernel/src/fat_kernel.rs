use alloc::vec::Vec;
use alloc::vec;
use alloc::format;

use crate::AudioCrypto;
use crate::DspKernel;
use wasm_bindgen::prelude::*;

const MAX_REORDER_WINDOW: usize = 128;
const MAX_PAYLOAD_SIZE: usize = 1500;

#[derive(Clone)]
pub struct PacketSlot {
    pub valid: bool,
    pub seq: u32,
    pub format_tag: u8,
    pub has_fec1: bool,
    pub has_fec2: bool,
    pub payload_len: usize,
    pub payload: [u8; MAX_PAYLOAD_SIZE],
}

impl Default for PacketSlot {
    fn default() -> Self {
        Self {
            valid: false,
            seq: 0,
            format_tag: 0,
            has_fec1: false,
            has_fec2: false,
            payload_len: 0,
            payload: [0; MAX_PAYLOAD_SIZE],
        }
    }
}

pub struct JitterBuffer {
    slots: Vec<PacketSlot>,
    pub expected_seq: Option<u32>,
    pub highest_seq: Option<u32>,
}

impl JitterBuffer {
    pub fn new() -> Self {
        Self {
            slots: vec![PacketSlot::default(); MAX_REORDER_WINDOW],
            expected_seq: None,
            highest_seq: None,
        }
    }

    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            slot.valid = false;
        }
    }

    pub fn insert(&mut self, seq: u32, format_tag: u8, has_fec1: bool, has_fec2: bool, payload: &[u8]) {
        if let Some(expected) = self.expected_seq {
            let diff = (seq as i32).wrapping_sub(expected as i32);
            if diff.abs() > 256 {
                self.clear();
                self.expected_seq = Some(seq);
            } else if diff < 0 && diff < -(MAX_REORDER_WINDOW as i32) {
                return; // Too old
            }
        } else {
            self.expected_seq = Some(seq);
            self.highest_seq = Some(seq);
        }

        if let Some(highest) = self.highest_seq {
            if (seq as i32).wrapping_sub(highest as i32) > 0 {
                self.highest_seq = Some(seq);
            }
        } else {
            self.highest_seq = Some(seq);
        }

        let idx = (seq as usize) % MAX_REORDER_WINDOW;
        let p_len = payload.len().min(MAX_PAYLOAD_SIZE);
        self.slots[idx].valid = true;
        self.slots[idx].seq = seq;
        self.slots[idx].format_tag = format_tag;
        self.slots[idx].has_fec1 = has_fec1;
        self.slots[idx].has_fec2 = has_fec2;
        self.slots[idx].payload_len = p_len;
        self.slots[idx].payload[..p_len].copy_from_slice(&payload[..p_len]);
    }

    pub fn take(&mut self, seq: u32) -> Option<PacketSlot> {
        let idx = (seq as usize) % MAX_REORDER_WINDOW;
        if self.slots[idx].valid && self.slots[idx].seq == seq {
            self.slots[idx].valid = false;
            let mut ret = PacketSlot::default();
            core::mem::swap(&mut ret, &mut self.slots[idx]);
            Some(ret)
        } else {
            None
        }
    }

    pub fn peek(&self, seq: u32) -> Option<&PacketSlot> {
        let idx = (seq as usize) % MAX_REORDER_WINDOW;
        if self.slots[idx].valid && self.slots[idx].seq == seq {
            Some(&self.slots[idx])
        } else {
            None
        }
    }
}

/// The monolithic Fat Kernel instance wrapping DSP, Crypto, and Jitter Buffer
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct FatKernel {
    dsp: DspKernel,
    crypto: Option<AudioCrypto>,
    jitter: JitterBuffer,
    // Counters
    pub received_packets: u32,
    pub dropped_packets: u32,
    pub recovered_packets: u32,
    pub out_of_order_packets: u32,
    pub underrun_count: u32,
    
    // Shared memory pointer for direct WebAudio output
    output_l: Vec<f32>,
    output_r: Vec<f32>,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl FatKernel {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    pub fn new(capacity: usize) -> Self {
        Self {
            dsp: DspKernel::new(capacity),
            crypto: None,
            jitter: JitterBuffer::new(),
            received_packets: 0,
            dropped_packets: 0,
            recovered_packets: 0,
            out_of_order_packets: 0,
            underrun_count: 0,
            output_l: vec![0.0; 2048],
            output_r: vec![0.0; 2048],
        }
    }

    pub fn set_crypto_key(&mut self, hex_key: &str) -> bool {
        let mut bytes = Vec::new();
        let chars: Vec<char> = hex_key.chars().collect();
        for chunk in chars.chunks(2) {
            if chunk.len() == 2 {
                let s = format!("{}{}", chunk[0], chunk[1]);
                if let Ok(b) = u8::from_str_radix(&s, 16) {
                    bytes.push(b);
                }
            }
        }
        
        if let Some(c) = AudioCrypto::from_key(&bytes) {
            self.crypto = Some(c);
            true
        } else {
            false
        }
    }
    
    pub fn get_output_l_ptr(&self) -> *const f32 {
        self.output_l.as_ptr()
    }
    
    pub fn get_output_r_ptr(&self) -> *const f32 {
        self.output_r.as_ptr()
    }

    /// Receives a raw network UDP packet from JavaScript
    pub fn push_packet(&mut self, packet_data: &[u8]) {
        self.received_packets += 1;
        
        let mut final_packet = packet_data.to_vec();
        
        // 1. Decrypt if configured
        if let Some(crypto) = &mut self.crypto {
            if let Some(d) = crypto.decrypt_frame(packet_data) {
                final_packet = d;
            } else {
                self.dropped_packets += 1;
                return;
            }
        }
        
        if final_packet.len() <= 8 { return; }
        
        // 2. Parse RTP Header
        let header_len = 28;
        if final_packet.len() <= header_len { return; }

        // Flags are stored in the first byte of the extension header data (offset 24)
        let flags = final_packet[24];
        let has_fec1 = (flags & 0x80) != 0;
        let has_fec2 = (flags & 0x40) != 0;
        let _has_ptp = (flags & 0x20) != 0;
        let format_tag = flags & 0x0F;
        
        // Sequence number is u16 in RTP header, but we need monotonic.
        // For simple jitter buffering, u16 is often enough if handled carefully,
        // but previously it was u32. Let's just cast u16 to u32 for the jitter buffer
        // since MAX_REORDER_WINDOW is small.
        let seq_u16 = u16::from_be_bytes([final_packet[2], final_packet[3]]);
        let seq = seq_u16 as u32; // In a full implementation, we'd unwrap the rollover.
        
        let payload = &final_packet[header_len..];
        
        if let Some(expected) = self.jitter.expected_seq {
            let diff = (seq as i32).wrapping_sub(expected as i32);
            if diff < 0 && diff >= -(MAX_REORDER_WINDOW as i32) {
                self.out_of_order_packets += 1;
            }
        }
        
        // 3. Insert into Jitter Buffer
        self.jitter.insert(seq, format_tag, has_fec1, has_fec2, payload);
        
        // 4. Drain Buffer
        self.drain_jitter_buffer();
    }
    
    fn drain_jitter_buffer(&mut self) {
        let mut expected = match self.jitter.expected_seq {
            Some(s) => s,
            None => return,
        };
        
        // Drain up to MAX_REORDER_WINDOW frames
        let max_drain = MAX_REORDER_WINDOW;
        let mut drained = 0;
        
        while drained < max_drain {
            if let Some(slot) = self.jitter.take(expected) {
                // Found next frame! Decode primary payload (strip any trailing FEC parities)
                let primary_len = match (slot.has_fec1, slot.has_fec2) {
                    (true, true)  => slot.payload_len / 3,
                    (true, false) => slot.payload_len / 2,
                    _             => slot.payload_len,
                };
                self.decode_payload_to_dsp(slot.format_tag, &slot.payload[..primary_len]);
                expected = expected.wrapping_add(1);
            } else {
                // Check if we can do FEC recovery (Gap of exactly 1 missing frame)
                // If expected + 1 is available and has FEC parity
                if let Some(next_slot) = self.jitter.peek(expected.wrapping_add(1)) {
                    let p_len = next_slot.payload_len;
                    if next_slot.has_fec1 && next_slot.has_fec2 {
                        if p_len % 3 == 0 {
                            let third = p_len / 3;
                            let mut recovered = alloc::vec![0u8; third];
                            let primary = &next_slot.payload[0..third];
                            let parity1 = &next_slot.payload[third..third * 2];
                            for i in 0..third {
                                recovered[i] = primary[i] ^ parity1[i];
                            }
                            self.decode_payload_to_dsp(next_slot.format_tag, &recovered);
                            self.recovered_packets += 1;
                            expected = expected.wrapping_add(1);
                            continue;
                        }
                    } else if next_slot.has_fec1 {
                        if p_len % 2 == 0 {
                            let half = p_len / 2;
                            let mut recovered = alloc::vec![0u8; half];
                            let primary = &next_slot.payload[0..half];
                            let parity = &next_slot.payload[half..p_len];
                            
                            // SIMD XOR recovery (scalar fallback)
                            for i in 0..half {
                                recovered[i] = primary[i] ^ parity[i];
                            }
                            
                            self.decode_payload_to_dsp(next_slot.format_tag, &recovered);
                            self.recovered_packets += 1;
                            expected = expected.wrapping_add(1);
                            continue;
                        }
                    }
                }
                // Check if we can do FEC2 recovery (Gap of exactly 2 missing frames)
                if let Some(next_next_slot) = self.jitter.peek(expected.wrapping_add(2)) {
                    if next_next_slot.has_fec2 {
                        let p_len = next_next_slot.payload_len;
                        if p_len % 3 == 0 {
                            let third = p_len / 3;
                            let mut recovered = alloc::vec![0u8; third];
                            let primary = &next_next_slot.payload[0..third];
                            let parity2 = &next_next_slot.payload[third * 2..p_len];
                            
                            for i in 0..third {
                                recovered[i] = primary[i] ^ parity2[i];
                            }
                            
                            self.decode_payload_to_dsp(next_next_slot.format_tag, &recovered);
                            self.recovered_packets += 1;
                            expected = expected.wrapping_add(1);
                            continue;
                        }
                    }
                }
                
                // CRITICAL FIX: Prevent 341ms stall if packet is permanently lost.
                // If we have newer packets buffered (highest_seq is 4+ frames ahead), skip this missing packet!
                if let Some(highest) = self.jitter.highest_seq {
                    if (highest as i32).wrapping_sub(expected as i32) > 4 {
                        expected = expected.wrapping_add(1);
                        self.dropped_packets += 1;
                        continue;
                    }
                }

                break;
            }
            drained += 1;
        }
        
        self.jitter.expected_seq = Some(expected);
    }
    
    fn decode_payload_to_dsp(&mut self, format_tag: u8, payload: &[u8]) {
        const INV_32768: f32 = 1.0 / 32768.0;
        const INV_8388608: f32 = 1.0 / 8388608.0;

        // Decode PCM and push to `self.dsp`
        // 1 = 32-bit Float, 4 = 24-bit PCM, else 16-bit PCM
        if format_tag == 1 {
            let frames = payload.len() / 8;
            let ptr = payload.as_ptr();
            let is_aligned = (ptr as usize) % core::mem::align_of::<f32>() == 0;
            if is_aligned {
                let float_slice = unsafe { core::slice::from_raw_parts(ptr as *const f32, frames * 2) };
                self.dsp.push_stereo_interleaved_slice(float_slice);
            } else {
                for i in 0..frames {
                    let l_bits = u32::from_le_bytes([payload[i*8], payload[i*8+1], payload[i*8+2], payload[i*8+3]]);
                    let r_bits = u32::from_le_bytes([payload[i*8+4], payload[i*8+5], payload[i*8+6], payload[i*8+7]]);
                    self.dsp.push_stereo(f32::from_bits(l_bits), f32::from_bits(r_bits));
                }
            }
        } else if format_tag == 4 {
            let frames = payload.len() / 6;
            for i in 0..frames {
                let l_raw = (payload[i*6] as i32) | ((payload[i*6+1] as i32) << 8) | ((payload[i*6+2] as i32) << 16);
                let l_int = if (l_raw & 0x800000) != 0 { l_raw | !0xFFFFFF } else { l_raw };
                let r_raw = (payload[i*6+3] as i32) | ((payload[i*6+4] as i32) << 8) | ((payload[i*6+5] as i32) << 16);
                let r_int = if (r_raw & 0x800000) != 0 { r_raw | !0xFFFFFF } else { r_raw };
                let l = (l_int as f32) * INV_8388608;
                let r = (r_int as f32) * INV_8388608;
                self.dsp.push_stereo(l, r);
            }
        } else if format_tag == 5 {
            // Hybrid Split-Layer format: 8-bit base followed by 16-bit residuals
            let frames = payload.len() / 6;
            let residuals_start = frames * 2;
            for i in 0..frames {
                let base_l = (payload[i*2] as i32) - 128;
                let base_r = (payload[i*2+1] as i32) - 128;
                
                let res_idx = residuals_start + i * 4;
                let res_l = i16::from_le_bytes([payload[res_idx], payload[res_idx+1]]);
                let res_r = i16::from_le_bytes([payload[res_idx+2], payload[res_idx+3]]);
                
                let l = (base_l as f32) / 127.0 + (res_l as f32) * INV_32768;
                let r = (base_r as f32) / 127.0 + (res_r as f32) * INV_32768;
                self.dsp.push_stereo(l, r);
            }
        } else {
            let frames = payload.len() / 4;
            for i in 0..frames {
                let l_int = i16::from_le_bytes([payload[i*4], payload[i*4+1]]);
                let r_int = i16::from_le_bytes([payload[i*4+2], payload[i*4+3]]);
                let l = (l_int as f32) * INV_32768;
                let r = (r_int as f32) * INV_32768;
                self.dsp.push_stereo(l, r);
            }
        }
    }
    
    /// Returns the number of samples currently available in the ring buffer for playback.
    /// This is the primary metric used by the AudioWorklet PLL to measure buffer health.
    pub fn get_buffered_samples(&self) -> f64 {
        let write = self.dsp.get_write_idx();
        let read = self.dsp.get_read_idx();
        let cap = self.dsp.get_capacity() as f64;
        let buffered = (write as f64) - read;
        // Handle ring-buffer wrap: if write is behind read, add capacity.
        if buffered < 0.0 { buffered + cap } else { buffered }
    }

    pub fn get_underruns(&self) -> u32 {
        self.underrun_count
    }

    pub fn get_dropped_packets(&self) -> u32 {
        self.dropped_packets
    }

    pub fn get_recovered_packets(&self) -> u32 {
        self.recovered_packets
    }

    pub fn get_out_of_order_packets(&self) -> u32 {
        self.out_of_order_packets
    }

    /// Pulls ready audio frames out of the DLL tracker
    pub fn read_audio_block(&mut self, frames: usize, smoothed_count: f64, target_count: f64, ratio: f64, is_studio: bool) -> f64 {
        if frames > self.output_l.len() { return 1.0; }
        
        // Detect underrun: fewer samples available than requested
        let available = self.get_buffered_samples();
        if available < frames as f64 {
            self.underrun_count = self.underrun_count.saturating_add(1);
            // Fill with silence to avoid using stale/wrapped data
            self.output_l[..frames].fill(0.0);
            self.output_r[..frames].fill(0.0);
            return 1.0;
        }
        
        let read_step = self.dsp.process_batch_playback_pll(
            &mut self.output_l,
            &mut self.output_r,
            frames,
            smoothed_count,
            target_count,
            ratio,
            is_studio
        );
        read_step
    }
    
    pub fn set_read_idx(&mut self, idx: f64) {
        self.dsp.set_read_idx(idx);
    }
    pub fn get_read_idx(&self) -> f64 {
        self.dsp.get_read_idx()
    }
    pub fn get_true_peak_db(&self) -> f32 {
        self.dsp.get_true_peak_db()
    }
    pub fn set_fir_enabled(&mut self, enabled: bool) {
        self.dsp.set_fir_enabled(enabled);
    }
    pub fn set_fir_taps(&mut self, l: &[f32], r: &[f32]) {
        self.dsp.set_fir_taps(l, r);
    }
}
