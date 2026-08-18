use wasm_bindgen::prelude::*;
use dsp_kernel::DspKernel;
use core::f64;

#[wasm_bindgen]
pub struct ExtractorKernel {
    dsp: DspKernel,
    out_buf: Vec<u8>,
    mode_tag: u8,
    sample_rate_code: u32,
    seq: u64,
    ssrc: u32,
    
    // Legacy DC blocking filter states (if needed for integer modes without DspKernel limiter)
    dc_x_l: f32,
    dc_y_l: f32,
    dc_x_r: f32,
    dc_y_r: f32,
    dc_coeff: f32,
    
    // TPDF Dither state
    lcg_state: u32,
    
    // FEC state
    fec_redundancy: u8,
    prev_payload_1: Vec<u8>,
    prev_payload_2: Vec<u8>,
}

#[wasm_bindgen]
impl ExtractorKernel {
    #[wasm_bindgen(constructor)]
    pub fn new(capacity: usize, sample_rate: u32, mode_tag: u8, ssrc: u32) -> Self {
        // High pass filter coefficient at ~10Hz
        let dc_coeff = 1.0 - (10.0 * 2.0 * core::f32::consts::PI / (sample_rate as f32));
        
        Self {
            dsp: DspKernel::new(capacity),
            out_buf: vec![0; 4096], // Pre-allocate max expected packet size
            mode_tag,
            sample_rate_code: sample_rate,
            seq: 0,
            ssrc,
            
            dc_x_l: 0.0,
            dc_y_l: 0.0,
            dc_x_r: 0.0,
            dc_y_r: 0.0,
            dc_coeff,
            
            lcg_state: 123456789,
            
            fec_redundancy: 0,
            prev_payload_1: Vec::new(),
            prev_payload_2: Vec::new(),
        }
    }

    pub fn get_ring_l_ptr(&mut self) -> *mut f32 {
        self.dsp.get_ring_l_ptr()
    }

    pub fn get_ring_r_ptr(&mut self) -> *mut f32 {
        self.dsp.get_ring_r_ptr()
    }

    pub fn get_output_ptr(&self) -> *const u8 {
        self.out_buf.as_ptr()
    }

    pub fn set_mode(&mut self, mode_tag: u8) {
        self.mode_tag = mode_tag;
    }
    
    pub fn set_fec_redundancy(&mut self, redundancy: u8) {
        self.fec_redundancy = redundancy;
    }

    #[inline(always)]
    fn next_lcg(lcg_state: &mut u32) -> f32 {
        *lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
        (*lcg_state >> 9) as f32 * 1.1920928955078125e-7 // [0, 1) float
    }

    /// Process a batch of captured frames, apply limiter/DC block/dither, 
    /// quantize, add FEC parity, and build the packet.
    /// Returns the length of the written packet in bytes.
    pub fn process_block(&mut self, frames: usize, apply_limiter: bool, ptp_time: f64) -> usize {
        if frames == 0 { return 0; }
        
        self.dsp.set_write_idx(0);
        self.dsp.process_batch_capture(frames, apply_limiter, false);
        
        // Calculate payload size based on mode
        let frame_size = match self.mode_tag {
            1 | 3 => 8, // float32/64 -> we send float32 (8 bytes per stereo frame)
            4 => 6,     // int24 (6 bytes)
            _ => 4,     // int16 (4 bytes)
        };
        let payload_len = frames * frame_size;
        
        // Ensure out_buf has enough capacity
        let has_fec1 = self.fec_redundancy > 0 && self.prev_payload_1.len() == payload_len;
        let has_fec2 = self.fec_redundancy > 1 && self.prev_payload_2.len() == payload_len;
        
        let header_len = 28; // RTP Header + Ext
        let total_bytes = header_len + payload_len + (if has_fec1 { payload_len } else { 0 }) + (if has_fec2 { payload_len } else { 0 });
        
        if self.out_buf.len() < total_bytes {
            self.out_buf.resize(total_bytes, 0);
        }
        
        let mut flags = self.mode_tag;
        if has_fec1 { flags |= 0x80; }
        if has_fec2 { flags |= 0x40; }
        flags |= 0x20; // has_ptp
        
        let ptp_time_u64 = ptp_time as u64;

        // Write RTP header
        self.out_buf[0] = 0x90;
        self.out_buf[1] = 0x60;
        let seq_u16 = (self.seq & 0xFFFF) as u16;
        self.out_buf[2..4].copy_from_slice(&seq_u16.to_be_bytes());
        let rtp_ts = (ptp_time_u64 & 0xFFFFFFFF) as u32;
        self.out_buf[4..8].copy_from_slice(&rtp_ts.to_be_bytes());
        self.out_buf[8..12].copy_from_slice(&self.ssrc.to_be_bytes());
        
        self.out_buf[12..14].copy_from_slice(&0x1234u16.to_be_bytes());
        self.out_buf[14..16].copy_from_slice(&0x0003u16.to_be_bytes());
        self.out_buf[16..24].copy_from_slice(&ptp_time_u64.to_le_bytes());
        self.out_buf[24] = flags;
        self.out_buf[25] = (self.sample_rate_code & 0xFF) as u8;
        self.out_buf[26] = ((self.sample_rate_code >> 8) & 0xFF) as u8;
        self.out_buf[27] = ((self.sample_rate_code >> 16) & 0xFF) as u8;
        
        // Quantize and write payload
        // Note: dsp.get_ring_l_ptr() gives a pointer, but in Rust we can just access the memory safely
        // since we own it. But dsp does not expose ring_l natively. We can use unsafe slice,
        // or just add a method to DspKernel. Wait, we can use unsafe to access the pointer.
        let l_ptr = self.dsp.get_ring_l_ptr();
        let r_ptr = self.dsp.get_ring_r_ptr();
        
        let l_slice = unsafe { core::slice::from_raw_parts(l_ptr, frames) };
        let r_slice = unsafe { core::slice::from_raw_parts(r_ptr, frames) };
        
        let payload_start = header_len;
        let payload_slice = &mut self.out_buf[payload_start..payload_start + payload_len];
        
        let mut lcg_state = self.lcg_state;
        let mut dc_x_l = self.dc_x_l;
        let mut dc_y_l = self.dc_y_l;
        let mut dc_x_r = self.dc_x_r;
        let mut dc_y_r = self.dc_y_r;
        let dc_coeff = self.dc_coeff;

        if self.mode_tag == 1 || self.mode_tag == 3 {
            // Float32
            for i in 0..frames {
                let l_bytes = l_slice[i].to_le_bytes();
                let r_bytes = r_slice[i].to_le_bytes();
                let off = i * 8;
                payload_slice[off..off+4].copy_from_slice(&l_bytes);
                payload_slice[off+4..off+8].copy_from_slice(&r_bytes);
            }
        } else if self.mode_tag == 4 {
            // Int24 with TPDF dither
            let dither_scale = 1.0 / 8388608.0;
            for i in 0..frames {
                let tpdf_l = (Self::next_lcg(&mut lcg_state) - Self::next_lcg(&mut lcg_state)) * dither_scale;
                let tpdf_r = (Self::next_lcg(&mut lcg_state) - Self::next_lcg(&mut lcg_state)) * dither_scale;
                
                let mut y_l = l_slice[i];
                let mut y_r = r_slice[i];
                if !apply_limiter {
                    y_l = y_l - dc_x_l + dc_coeff * dc_y_l;
                    y_r = y_r - dc_x_r + dc_coeff * dc_y_r;
                    dc_x_l = l_slice[i]; dc_y_l = y_l;
                    dc_x_r = r_slice[i]; dc_y_r = y_r;
                }
                
                let int_l = ((y_l + tpdf_l) * 8388607.0).clamp(-8388608.0, 8388607.0) as i32;
                let int_r = ((y_r + tpdf_r) * 8388607.0).clamp(-8388608.0, 8388607.0) as i32;
                
                let off = i * 6;
                payload_slice[off] = (int_l & 0xFF) as u8;
                payload_slice[off+1] = ((int_l >> 8) & 0xFF) as u8;
                payload_slice[off+2] = ((int_l >> 16) & 0xFF) as u8;
                
                payload_slice[off+3] = (int_r & 0xFF) as u8;
                payload_slice[off+4] = ((int_r >> 8) & 0xFF) as u8;
                payload_slice[off+5] = ((int_r >> 16) & 0xFF) as u8;
            }
        } else {
            // Int16 with TPDF dither
            let dither_scale = 1.0 / 32768.0;
            for i in 0..frames {
                let tpdf_l = (Self::next_lcg(&mut lcg_state) - Self::next_lcg(&mut lcg_state)) * dither_scale;
                let tpdf_r = (Self::next_lcg(&mut lcg_state) - Self::next_lcg(&mut lcg_state)) * dither_scale;
                
                let mut y_l = l_slice[i];
                let mut y_r = r_slice[i];
                if !apply_limiter {
                    y_l = y_l - dc_x_l + dc_coeff * dc_y_l;
                    y_r = y_r - dc_x_r + dc_coeff * dc_y_r;
                    dc_x_l = l_slice[i]; dc_y_l = y_l;
                    dc_x_r = r_slice[i]; dc_y_r = y_r;
                }
                
                let int_l = ((y_l + tpdf_l) * 32767.0).clamp(-32768.0, 32767.0) as i32;
                let int_r = ((y_r + tpdf_r) * 32767.0).clamp(-32768.0, 32767.0) as i32;
                
                let off = i * 4;
                payload_slice[off] = (int_l & 0xFF) as u8;
                payload_slice[off+1] = ((int_l >> 8) & 0xFF) as u8;
                payload_slice[off+2] = (int_r & 0xFF) as u8;
                payload_slice[off+3] = ((int_r >> 8) & 0xFF) as u8;
            }
        }
        
        // Write states back
        self.lcg_state = lcg_state;
        self.dc_x_l = dc_x_l;
        self.dc_y_l = dc_y_l;
        self.dc_x_r = dc_x_r;
        self.dc_y_r = dc_y_r;
        
        let mut cur_offset = payload_start + payload_len;
        
        // Write FEC parity
        if has_fec1 {
            let (head, tail) = self.out_buf.split_at_mut(cur_offset);
            let primary_slice = &head[payload_start..payload_start + payload_len];
            let parity1_slice = &mut tail[0..payload_len];
            for i in 0..payload_len {
                parity1_slice[i] = primary_slice[i] ^ self.prev_payload_1[i];
            }
            cur_offset += payload_len;
        }
        
        if has_fec2 {
            let (head, tail) = self.out_buf.split_at_mut(cur_offset);
            let primary_slice = &head[payload_start..payload_start + payload_len];
            let parity2_slice = &mut tail[0..payload_len];
            for i in 0..payload_len {
                parity2_slice[i] = primary_slice[i] ^ self.prev_payload_2[i];
            }
            cur_offset += payload_len;
        }
        
        // Update FEC history
        if self.fec_redundancy > 0 {
            if self.prev_payload_2.len() != payload_len {
                self.prev_payload_2.resize(payload_len, 0);
            }
            if self.prev_payload_1.len() == payload_len {
                self.prev_payload_2.copy_from_slice(&self.prev_payload_1);
            }
            if self.prev_payload_1.len() != payload_len {
                self.prev_payload_1.resize(payload_len, 0);
            }
            self.prev_payload_1.copy_from_slice(&self.out_buf[payload_start..payload_start + payload_len]);
        } else {
            self.prev_payload_1.clear();
            self.prev_payload_2.clear();
        }
        
        self.seq = self.seq.wrapping_add(1);
        
        cur_offset
    }
}
