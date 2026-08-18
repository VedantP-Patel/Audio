use chacha20poly1305::{aead::{Aead, Payload}, XChaCha20Poly1305, XNonce};
use std::sync::atomic::Ordering;
use crate::dsp::{AudioRingBuffer, AudioFormat, extract_primary_payload, decode_and_push};

pub struct DuplicateFilter {
    highest_seq: u32,
    bitmap: [u32; 16],
    initialized: bool,
}

impl DuplicateFilter {
    pub fn new() -> Self {
        Self {
            highest_seq: 0,
            bitmap: [0; 16],
            initialized: false,
        }
    }

    pub fn is_duplicate_or_update(&mut self, seq: u32) -> bool {
        if !self.initialized {
            self.highest_seq = seq;
            self.bitmap[0] = 1;
            self.initialized = true;
            return false;
        }

        let diff = seq.wrapping_sub(self.highest_seq) as i32;
        if diff == 0 {
            return true;
        } else if diff > 0 {
            let udiff = diff as usize;
            if udiff >= 512 {
                self.bitmap.fill(0);
            } else {
                let word_shift = udiff / 32;
                let bit_shift = udiff % 32;
                if word_shift > 0 {
                    for i in (word_shift..16).rev() {
                        self.bitmap[i] = self.bitmap[i - word_shift];
                    }
                    for i in 0..word_shift.min(16) {
                        self.bitmap[i] = 0;
                    }
                }
                if bit_shift > 0 {
                    let mut carry = 0u32;
                    for i in 0..16 {
                        let new_carry = self.bitmap[i] >> (32 - bit_shift);
                        self.bitmap[i] = (self.bitmap[i] << bit_shift) | carry;
                        carry = new_carry;
                    }
                }
            }
            self.highest_seq = seq;
            self.bitmap[0] |= 1;
            false
        } else {
            let age = (-diff) as usize;
            if age >= 512 {
                return true;
            }
            let word_idx = age / 32;
            let bit_idx = age % 32;
            let mask = 1u32 << bit_idx;
            if (self.bitmap[word_idx] & mask) != 0 {
                return true;
            }
            self.bitmap[word_idx] |= mask;
            false
        }
    }
}

use crate::codec::{OpusDecoderWrapper, FlacDecoderWrapper};

pub const RTP_HEADER_SIZE: usize = 28;

pub fn build_rtp_packet(
    packet_buf: &mut Vec<u8>,
    format_flag: u8,
    sample_rate: u32,
    seq: u64,
    time_us: u64,
    ssrc: u32,
    payload: &[u8],
    cipher: &Option<(XChaCha20Poly1305, [u8; 16])>,
) {
    let packet_size = RTP_HEADER_SIZE + payload.len() + if cipher.is_some() { 16 } else { 0 };
    if packet_buf.len() < packet_size {
        packet_buf.resize(packet_size, 0);
    }
    
    // RTP Base Header
    packet_buf[0] = 0x90; // V=2, P=0, X=1, CC=0
    packet_buf[1] = 0x60; // M=0, PT=96
    let seq_u16 = (seq & 0xFFFF) as u16;
    packet_buf[2..4].copy_from_slice(&seq_u16.to_be_bytes());
    let rtp_ts = (time_us & 0xFFFFFFFF) as u32;
    packet_buf[4..8].copy_from_slice(&rtp_ts.to_be_bytes());
    packet_buf[8..12].copy_from_slice(&ssrc.to_be_bytes()); // SSRC

    // RTP Extension Header
    packet_buf[12..14].copy_from_slice(&0x1234u16.to_be_bytes()); // Profile
    packet_buf[14..16].copy_from_slice(&0x0003u16.to_be_bytes()); // Length=3
    packet_buf[16..24].copy_from_slice(&time_us.to_le_bytes()); // NTP Abs Time
    packet_buf[24] = format_flag;
    packet_buf[25] = (sample_rate & 0xFF) as u8;
    packet_buf[26] = ((sample_rate >> 8) & 0xFF) as u8;
    packet_buf[27] = ((sample_rate >> 16) & 0xFF) as u8;

    packet_buf[RTP_HEADER_SIZE..RTP_HEADER_SIZE + payload.len()].copy_from_slice(payload);

    let mut final_size = RTP_HEADER_SIZE + payload.len();
    if let Some((c, key_prefix)) = cipher {
        let aad = &packet_buf[0..RTP_HEADER_SIZE];
        let mut nbuf = [0u8; 24];
        nbuf[0..8].copy_from_slice(&seq.to_le_bytes());
        nbuf[8..24].copy_from_slice(key_prefix);
        let nonce = XNonce::from(nbuf);

        let pt = &packet_buf[RTP_HEADER_SIZE..RTP_HEADER_SIZE + payload.len()];
        if let Ok(ct) = c.encrypt(&nonce, chacha20poly1305::aead::Payload { msg: pt, aad }) {
            packet_buf[RTP_HEADER_SIZE..RTP_HEADER_SIZE + ct.len()].copy_from_slice(&ct);
            final_size = RTP_HEADER_SIZE + ct.len();
        }
    }
    packet_buf.truncate(final_size);
}

pub fn decrypt_packet_if_needed(payload: &mut [u8], cipher_opt: &Option<(XChaCha20Poly1305, [u8; 16])>, seq: u64) -> Option<usize> {
    let mut size = payload.len();
    if size >= RTP_HEADER_SIZE + 16 {
        if let Some((cipher, key_prefix)) = cipher_opt {
            let mut nbuf = [0u8; 24];
            nbuf[0..8].copy_from_slice(&seq.to_le_bytes());
            nbuf[8..24].copy_from_slice(key_prefix);
            let nonce = XNonce::from(nbuf);

            let aad = &payload[0..RTP_HEADER_SIZE];
            let ct = &payload[RTP_HEADER_SIZE..size];

            match cipher.decrypt(&nonce, Payload { msg: ct, aad }) {
                Ok(pt) => {
                    payload[RTP_HEADER_SIZE..RTP_HEADER_SIZE + pt.len()].copy_from_slice(&pt);
                    size = RTP_HEADER_SIZE + pt.len();
                    return Some(size);
                }
                Err(_) => return None,
            }
        }
    }
    Some(size)
}

pub fn parse_audio_packet(
    packet: &[u8],
    ring: &AudioRingBuffer,
    mut opus_decoder: Option<&mut OpusDecoderWrapper>,
    flac_decoder: Option<&mut FlacDecoderWrapper>,
    dedup: &mut DuplicateFilter,
    last_seq: &mut Option<u32>,
) {
    ring.packets_recv.fetch_add(1, Ordering::Relaxed);

    if packet.len() < RTP_HEADER_SIZE {
        return;
    }
    
    // Validate RTP Header
    if packet[0] != 0x90 || packet[1] != 0x60 {
        return; // Drop corrupted / non-RTP packets
    }
    
    // Read extension data (NTP time, flags, sample rate)
    let mut ntp_buf = [0u8; 8];
    ntp_buf.copy_from_slice(&packet[16..24]);
    let sender_ts = u64::from_le_bytes(ntp_buf);
    let current_time_us = crate::dsp::get_time_us();
    let network_delay_us = current_time_us.saturating_sub(sender_ts) as i64;
    
    // Maintain a perfectly locked 40ms NTP target latency across all multi-room receivers for audiophile-grade LAN streaming.
    let target_delay_us: i64 = 40_000;
    let timing_error_us = network_delay_us - target_delay_us;
    
    ring.record_timing_error(timing_error_us);
    let flags = packet[24];
    let has_fec1 = flags & 0x80 != 0;
    let has_fec2 = flags & 0x40 != 0;
    
    let format = match AudioFormat::from_tag(flags) {
        Some(f) => f,
        None => return, // Drop unknown format packets
    };
    ring.stream_bit_depth.store(format as u8, Ordering::Relaxed);
    
    let sample_rate = (packet[25] as u32) | ((packet[26] as u32) << 8) | ((packet[27] as u32) << 16);
    if sample_rate > 0 {
        ring.stream_sample_rate.store(sample_rate, Ordering::Relaxed);
    }
    
    let seq_u16 = u16::from_be_bytes([packet[2], packet[3]]);
    let _seq = seq_u16 as u32; // Temporary mapping, in a robust implementation we'd track ROC.
    
    if dedup.is_duplicate_or_update(_seq) {
        return; // Drop duplicate packet
    }

    let mut fec_decode = false;
    if let Some(last) = *last_seq {
        let last_u16 = (last & 0xFFFF) as u16;
        if seq_u16 > last_u16.wrapping_add(1) && seq_u16.wrapping_sub(last_u16) < 256 {
            fec_decode = true;
        }
    }
    *last_seq = Some(_seq);

    let payload_start = RTP_HEADER_SIZE;
    if packet.len() <= payload_start { return; }
    let full_payload = &packet[payload_start..];

    let primary = extract_primary_payload(full_payload, format, has_fec1, has_fec2);
    // Log packet arrival for on-device debugging
    log::debug!(
        "recv pkt fmt={:?} sr={} payload={} seq={}",
        format,
        sample_rate,
        primary.len(),
        _seq
    );

    if fec_decode && matches!(format, AudioFormat::Opus) {
        if let Some(dec) = opus_decoder.as_deref_mut() {
            decode_and_push(primary, Some(format), ring, Some(dec), None, true);
        }
    }
    decode_and_push(primary, Some(format), ring, opus_decoder, flac_decoder, false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use chacha20poly1305::aead::AeadInPlace;
    use chacha20poly1305::{KeyInit, Key};

    #[test]
    fn test_decrypt_packet_if_needed_success() {
        let key_bytes = [1u8; 32];
        let key_prefix = [2u8; 16];
        let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_bytes));
        
        let mut packet = vec![0u8; 100];
        for i in 0..100 { packet[i] = i as u8; }
        
        let seq = 42u64;
        let mut nbuf = [0u8; 24];
        nbuf[0..8].copy_from_slice(&seq.to_le_bytes());
        nbuf[8..24].copy_from_slice(&key_prefix);
        let nonce = XNonce::from(nbuf);
        
        let mut aad = [0u8; 28]; aad.copy_from_slice(&packet[0..28]);
        let tag = cipher.encrypt_in_place_detached(&nonce, &aad, &mut packet[28..]).unwrap();
        packet.extend_from_slice(&tag);
        
        let e2ee_cipher = Some((XChaCha20Poly1305::new(Key::from_slice(&key_bytes)), key_prefix));
        
        let size = decrypt_packet_if_needed(&mut packet, &e2ee_cipher, seq);
        assert_eq!(size, Some(100));
        
        for i in 0..100 {
            assert_eq!(packet[i], i as u8);
        }
    }

    #[test]
    fn test_decrypt_packet_if_needed_wrong_key() {
        let key_bytes = [1u8; 32];
        let key_prefix = [2u8; 16];
        let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_bytes));
        
        let mut packet = vec![0u8; 100];
        let seq = 42u64;
        let mut nbuf = [0u8; 24];
        nbuf[0..8].copy_from_slice(&seq.to_le_bytes());
        nbuf[8..24].copy_from_slice(&key_prefix);
        let nonce = XNonce::from(nbuf);
        let mut aad = [0u8; 28]; aad.copy_from_slice(&packet[0..28]);
        let tag = cipher.encrypt_in_place_detached(&nonce, &aad, &mut packet[28..]).unwrap();
        packet.extend_from_slice(&tag);
        
        let wrong_key = [9u8; 32];
        let e2ee_cipher = Some((XChaCha20Poly1305::new(Key::from_slice(&wrong_key)), key_prefix));
        
        let size = decrypt_packet_if_needed(&mut packet, &e2ee_cipher, seq);
        assert_eq!(size, None);
    }

    #[test]
    fn test_decrypt_packet_if_needed_corrupt_data() {
        let key_bytes = [1u8; 32];
        let key_prefix = [2u8; 16];
        let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_bytes));
        
        let mut packet = vec![0u8; 100];
        let seq = 42u64;
        let mut nbuf = [0u8; 24];
        nbuf[0..8].copy_from_slice(&seq.to_le_bytes());
        nbuf[8..24].copy_from_slice(&key_prefix);
        let nonce = XNonce::from(nbuf);
        let mut aad = [0u8; 28]; aad.copy_from_slice(&packet[0..28]);
        let tag = cipher.encrypt_in_place_detached(&nonce, &aad, &mut packet[28..]).unwrap();
        packet.extend_from_slice(&tag);
        
        packet[50] ^= 0xFF;
        
        let e2ee_cipher = Some((XChaCha20Poly1305::new(Key::from_slice(&key_bytes)), key_prefix));
        let size = decrypt_packet_if_needed(&mut packet, &e2ee_cipher, seq);
        assert_eq!(size, None);
    }

    proptest! {
        #[test]
        fn fuzz_parse_audio_packet(data in prop::collection::vec(any::<u8>(), 0..2000)) {
            let ring = AudioRingBuffer::new(1024);
            let mut opus_decoder = OpusDecoderWrapper::new(48000).unwrap();
            let mut flac_decoder = FlacDecoderWrapper::new();
            let mut dedup = DuplicateFilter::new();
            let mut last_seq = None;
            
            parse_audio_packet(
                &data,
                &ring,
                Some(&mut opus_decoder),
                Some(&mut flac_decoder),
                &mut dedup,
                &mut last_seq
            );
        }
    }
}
