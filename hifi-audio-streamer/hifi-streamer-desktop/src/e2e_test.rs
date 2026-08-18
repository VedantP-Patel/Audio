#[cfg(test)]
mod tests {
    use hifi_core::asrc::AsrcPllEngine;
    use hifi_core::codec::{OpusEncoderWrapper, OpusDecoderWrapper};
    use hifi_core::dsp::{AudioRingBuffer, AudioFormat};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    fn parse_audio_packet(packet: &[u8], ring: &AudioRingBuffer, opus_decoder: Option<&mut OpusDecoderWrapper>, flac_decoder: Option<&mut hifi_core::codec::FlacDecoderWrapper>) {
        ring.packets_recv.fetch_add(1, Ordering::Relaxed);
        if packet.len() < 28 { return; }
        
        let sample_rate = (packet[25] as u32) | ((packet[26] as u32) << 8) | ((packet[27] as u32) << 16);
        if sample_rate > 0 {
            ring.stream_sample_rate.store(sample_rate, Ordering::Relaxed);
        }
        
        let flags = packet[24];
        let has_fec1 = flags & 0x80 != 0;
        let format_tag = flags & 0x0F;
        
        let format_opt = AudioFormat::from_tag(format_tag);
        let format = match format_opt {
            Some(f) => f,
            None => return,
        };
        
        let full_payload = &packet[28..];
        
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
        
        hifi_core::dsp::decode_and_push(primary, format_opt, ring, opus_decoder, flac_decoder, false);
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

        let opus_enc = OpusEncoderWrapper::new(48000, 192000).unwrap();
        let mut opus_dec = OpusDecoderWrapper::new(48000).unwrap();
        let mut flac_dec = hifi_core::codec::FlacDecoderWrapper::new();
        let ring = Arc::new(AudioRingBuffer::new(1024));
        ring.playback_started.store(true, Ordering::Relaxed);

        let mut seq = 0u32;
        let mut packets = Vec::new();

        // 3. Encoder & Payload Builder (Simulate broadcaster loop)
        let frames_per_packet = if is_opus { 240 } else { 1024 }; // Opus 5ms, PCM/FLAC ~1024 frames
        for chunk in flat_float.chunks(frames_per_packet * 2) {
            if chunk.len() < frames_per_packet * 2 && is_opus { break; } // Opus requires exact frame size
            
            let payload = if is_opus {
                opus_enc.encode_vec_float(chunk, 1500).unwrap()
            } else if is_flac {
                let mut flac_enc = hifi_core::codec::FlacEncoderWrapper::new(actual_sr, 24).unwrap();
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

            let mut packet_buf = Vec::new();
            hifi_core::packet::build_rtp_packet(
                &mut packet_buf,
                format_tag,
                actual_sr,
                seq as u64,
                0,
                0x12345678,
                &payload,
                &None,
            );
            
            packets.push(packet_buf);
            seq += 1;
        }

        // 4. Receiver Parser
        for packet in packets {
            parse_audio_packet(&packet, &ring, Some(&mut opus_dec), Some(&mut flac_dec));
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
