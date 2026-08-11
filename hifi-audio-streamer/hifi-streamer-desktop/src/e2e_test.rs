#[cfg(test)]
mod tests {
    use hifi_core::asrc::AsrcPllEngine;
    use hifi_core::codec::{OpusEncoderWrapper, OpusDecoderWrapper};
    use hifi_core::dsp::{AudioRingBuffer, AudioFormat};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    fn recover_packet_from_fec(packet: &[u8], target_seq: u32) -> Option<Vec<u8>> {
        let flags = packet[0];
        let has_fec1 = flags & 0x80 != 0;
        let has_fec2 = flags & 0x40 != 0;
        
        let payload_start = 16usize;
        if packet.len() <= payload_start + 2 { return None; }
        
        let full_payload = &packet[payload_start..];
        let primary_len = u16::from_le_bytes([full_payload[0], full_payload[1]]) as usize;
        let mut current_offset = 2 + primary_len;
        
        if full_payload.len() < current_offset { return None; }
        
        let mut fec_len = 0;
        let mut fec_data: Option<&[u8]> = None;
        
        let current_seq = u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]);
        let diff = current_seq.wrapping_sub(target_seq);
        
        if diff == 1 && has_fec1 {
            if full_payload.len() < current_offset + 2 { return None; }
            fec_len = u16::from_le_bytes([full_payload[current_offset], full_payload[current_offset+1]]) as usize;
            current_offset += 2;
            if full_payload.len() < current_offset + fec_len { return None; }
            fec_data = Some(&full_payload[current_offset..current_offset + fec_len]);
        } else if diff == 2 && has_fec2 {
            if has_fec1 {
                if full_payload.len() < current_offset + 2 { return None; }
                let len1 = u16::from_le_bytes([full_payload[current_offset], full_payload[current_offset+1]]) as usize;
                current_offset += 2 + len1;
            }
            if full_payload.len() < current_offset + 2 { return None; }
            fec_len = u16::from_le_bytes([full_payload[current_offset], full_payload[current_offset+1]]) as usize;
            current_offset += 2;
            if full_payload.len() < current_offset + fec_len { return None; }
            fec_data = Some(&full_payload[current_offset..current_offset + fec_len]);
        }
        
        let fec_data = fec_data?;
        let primary = &full_payload[2..2+primary_len];
        
        let mut recovered = packet.to_vec();
        recovered[0] = flags & !0xC0; // clear FEC flags
        
        recovered[4] = (target_seq & 0xFF) as u8;
        recovered[5] = ((target_seq >> 8) & 0xFF) as u8;
        recovered[6] = ((target_seq >> 16) & 0xFF) as u8;
        recovered[7] = ((target_seq >> 24) & 0xFF) as u8;
        
        recovered.truncate(payload_start);
        recovered.extend_from_slice(&(fec_len as u16).to_le_bytes());
        
        let min_len = primary_len.min(fec_len);
        for i in 0..fec_len {
            let mut byte = fec_data[i];
            if i < min_len { byte ^= primary[i]; }
            recovered.push(byte);
        }
        
        Some(recovered)
    }

    fn parse_audio_packet(packet: &[u8], ring: &AudioRingBuffer, opus_decoder: Option<&OpusDecoderWrapper>) {
        ring.packets_recv.fetch_add(1, Ordering::Relaxed);
        if packet.len() < 16 { return; }
        
        let flags = packet[0];
        let has_fec1 = flags & 0x80 != 0;
        let format_tag = flags & 0x0F;
        let format = AudioFormat::from_tag(format_tag);
        
        let full_payload = &packet[16..];
        
        let primary = if has_fec1 && format == AudioFormat::Opus {
            if full_payload.len() < 2 { return; }
            let len = u16::from_le_bytes([full_payload[0], full_payload[1]]) as usize;
            if full_payload.len() >= 2 + len {
                &full_payload[2..2+len]
            } else {
                full_payload
            }
        } else {
            full_payload
        };
        
        hifi_core::dsp::decode_and_push(primary, format, ring, opus_decoder);
    }

    fn run_pipeline(sample_rate: u32, format_tag: u8, test_amplitude: f32) {
        println!("Testing Format Tag {} at {}Hz", format_tag, sample_rate);
        
        // 1. Synthetic Generation (0.2 seconds to run matrix fast)
        let num_samples = (sample_rate as f32 * 0.2) as usize;
        let mut original_wave = Vec::new();
        for i in 0..num_samples {
            let t = i as f32 / sample_rate as f32;
            let val = (t * 440.0 * 2.0 * std::f32::consts::PI).sin() * test_amplitude;
            original_wave.push((val, val));
        }

        // 2. ASRC (Only Opus requires 48000)
        let is_opus = format_tag == 5;
        let is_flac = format_tag == 6;
        let mut asrc_output = Vec::new();
        if is_opus && sample_rate != 48000 {
            let mut asrc = AsrcPllEngine::new(48000.0);
            for chunk in original_wave.chunks(512) {
                asrc_output.extend(asrc.process_chunk(chunk));
            }
        } else {
            for &(l, r) in &original_wave {
                asrc_output.push((l, r));
            }
        }
        
        let actual_sr = if is_opus { 48000 } else { sample_rate };
        let mut flat_float = Vec::new();
        for (l, r) in asrc_output {
            flat_float.push(l as f32);
            flat_float.push(r as f32);
        }

        let opus_enc = OpusEncoderWrapper::new(48000).unwrap();
        let opus_dec = OpusDecoderWrapper::new(48000).unwrap();
        let ring = Arc::new(AudioRingBuffer::new(1024));
        ring.playback_started.store(true, Ordering::Relaxed);

        let mut seq = 0u32;
        let mut packets = Vec::new();

        // 3. Encoder & Payload Builder (Simulate broadcaster loop)
        let frames_per_packet = if is_opus { 480 } else { 1024 }; // Opus 10ms, PCM/FLAC ~1024 frames
        for chunk in flat_float.chunks(frames_per_packet * 2) {
            if chunk.len() < frames_per_packet * 2 && is_opus { break; } // Opus requires exact frame size
            
            let payload = if is_opus {
                opus_enc.encode_vec_float(chunk, 1500).unwrap()
            } else if is_flac {
                let mut flac_enc = hifi_core::codec::FlacEncoderWrapper::new(actual_sr).unwrap();
                flac_enc.encode_vec_float(chunk).unwrap()
            } else {
                let frames = chunk.len() / 2;
                let mut pcm = vec![0u8; frames * 16]; // Max capacity (Float64)
                let mut primary_slice = &mut pcm[..];
                
                // Copy-pasted bit-packing logic from lib.rs
                for i in 0..frames {
                    let l = chunk[i * 2];
                    let r = chunk[i * 2 + 1];
                    match format_tag {
                        3 => {
                            let lb = (l as f64).to_le_bytes();
                            let rb = (r as f64).to_le_bytes();
                            primary_slice[i * 16..i * 16 + 8].copy_from_slice(&lb);
                            primary_slice[i * 16 + 8..i * 16 + 16].copy_from_slice(&rb);
                        },
                        4 => {
                            // Int24 with +1.0 synthetic dither (max positive dither to simulate overflow)
                            let l_i = ((l * 8388607.0) + 1.0).clamp(-8388608.0, 8388607.0).round() as i32;
                            let r_i = ((r * 8388607.0) + 1.0).clamp(-8388608.0, 8388607.0).round() as i32;
                            let lb = l_i.to_le_bytes();
                            let rb = r_i.to_le_bytes();
                            primary_slice[i * 6] = lb[0]; primary_slice[i * 6 + 1] = lb[1]; primary_slice[i * 6 + 2] = lb[2];
                            primary_slice[i * 6 + 3] = rb[0]; primary_slice[i * 6 + 4] = rb[1]; primary_slice[i * 6 + 5] = rb[2];
                        },
                        0 => {
                            // Int16 with +1.0 synthetic dither
                            let l_i = (l.clamp(-1.0, 1.0) * 32767.0 + 1.0).round() as i16;
                            let r_i = (r.clamp(-1.0, 1.0) * 32767.0 + 1.0).round() as i16;
                            let lb = l_i.to_le_bytes();
                            let rb = r_i.to_le_bytes();
                            primary_slice[i * 4..i * 4 + 2].copy_from_slice(&lb);
                            primary_slice[i * 4 + 2..i * 4 + 4].copy_from_slice(&rb);
                        },
                        2 => {
                            let l_i = (l.clamp(-1.0, 1.0) * 2147483647.0).round() as i32;
                            let r_i = (r.clamp(-1.0, 1.0) * 2147483647.0).round() as i32;
                            let lb = l_i.to_le_bytes();
                            let rb = r_i.to_le_bytes();
                            primary_slice[i * 8..i * 8 + 4].copy_from_slice(&lb);
                            primary_slice[i * 8 + 4..i * 8 + 8].copy_from_slice(&rb);
                        },
                        _ => { // INTENTIONAL REPRODUCTION OF THE BUG: FALLTHROUGH TO FLOAT32
                            let lb = l.to_le_bytes();
                            let rb = r.to_le_bytes();
                            primary_slice[i * 8..i * 8 + 4].copy_from_slice(&lb);
                            primary_slice[i * 8 + 4..i * 8 + 8].copy_from_slice(&rb);
                        }
                    }
                }
                
                let actual_bytes = match format_tag {
                    3 => frames * 16,
                    4 => frames * 6,
                    0 => frames * 4,
                    _ => frames * 8, // The bug reproduces here too
                };
                pcm.truncate(actual_bytes);
                pcm
            };

            let header_size = 16;
            let mut packet_buf = vec![0u8; header_size];
            packet_buf[0] = format_tag; // Basic format flag, ignoring FEC bit for this matrix
            packet_buf[1..4].copy_from_slice(&actual_sr.to_le_bytes()[0..3]);
            packet_buf[4..8].copy_from_slice(&seq.to_le_bytes());
            
            packet_buf.extend_from_slice(&payload);
            packets.push(packet_buf);
            seq += 1;
        }

        // 4. Receiver Parser
        for packet in packets {
            parse_audio_packet(&packet, &ring, Some(&opus_dec));
        }

        // 5. DSP Verification
        // 4. Strict Validation (Check against original wave to catch corruption)
        let mut max_dev: f32 = 0.0;
        let mut popped = 0;
        let mut guard = None;
        let mut last_sample = (0.0, 0.0);
        
        while ring.buffered_frames.load(Ordering::Relaxed) > 0 {
            let (l, r) = ring.pop_stereo(&mut guard, &mut last_sample);
            
            // Check for NaN or extreme amplitude
            if l.is_nan() || r.is_nan() || l.abs() > 2.0 || r.abs() > 2.0 {
                panic!("CRITICAL FORMAT ERROR: Format {} at {}Hz generated amplitude L={}, R={}", format_tag, sample_rate, l, r);
            }
            
            if popped < original_wave.len() {
                let (orig_l, orig_r) = original_wave[popped];
                // Delay alignment is tricky due to Opus/Flac framing, but for uncompressed, it's exact.
                // We'll just check deviation for uncompressed formats.
                if format_tag != 5 && format_tag != 6 {
                    // A 1-sample phase shift from drift correction causes point-by-point deviation up to 0.2.
                    // To catch integer wrap-around without failing on phase shift, we check if the sign flips at peaks.
                    if orig_l.abs() > 0.8 && l.signum() != (orig_l as f64).signum() {
                        panic!("SOUND CORRUPTION (Wrap-around)! Format {}, Amp {}, Original: {}, Decoded: {}", format_tag, test_amplitude, orig_l, l);
                    }
                    if orig_r.abs() > 0.8 && r.signum() != (orig_r as f64).signum() {
                        panic!("SOUND CORRUPTION (Wrap-around)! Format {}, Amp {}, Original: {}, Decoded: {}", format_tag, test_amplitude, orig_r, r);
                    }
                }
            }
            
            popped += 1;
        }
        
        assert!(popped > 0, "No samples popped!");
    }

    #[test]
    fn test_format_matrix() {
        let rates = [44100, 48000, 96000, 192000];
        let formats = [
            0, // Pcm16
            1, // Float32
            2, // Pcm32 (THIS SHOULD FAIL IN THE MATRIX)
            3, // Float64
            4, // Pcm24
            5, // Opus
            6, // Flac
        ];

        let amplitudes = [0.1, 0.5, 0.99, 1.0, -1.0, 1.5, -1.5];

        for &rate in &rates {
            for &format in &formats {
                for &amp in &amplitudes {
                    run_pipeline(rate, format, amp);
                }
            }
        }
    }
}
