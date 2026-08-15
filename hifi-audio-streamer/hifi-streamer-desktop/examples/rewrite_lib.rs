use std::fs;

fn main() {
    let content = fs::read_to_string("src/lib.rs").expect("failed to read");

    // 1. Insert get_audio_processes
    let get_audio_proc_code = r#"
#[derive(Clone, serde::Serialize)]
pub struct AudioProcess {
    pub pid: u32,
    pub name: String,
}

#[tauri::command]
fn get_audio_processes() -> Vec<AudioProcess> {
    use sysinfo::System;
    let mut sys = System::new_all();
    sys.refresh_all();
    
    let mut procs = Vec::new();
    for (pid, process) in sys.processes() {
        let name = process.name().to_string();
        if name.to_lowercase().contains("svchost") || name.to_lowercase().contains("conhost") || name.to_lowercase().contains("system") { continue; }
        procs.push(AudioProcess {
            pid: pid.as_u32(),
            name,
        });
    }
    
    procs.sort_by(|a, b| a.name.cmp(&b.name));
    procs.dedup_by(|a, b| a.name == b.name);
    procs
}
#[tauri::command]
fn toggle_hud_mode"#;
    let content = content.replace("#[tauri::command]\nfn toggle_hud_mode", get_audio_proc_code);
    let content = content.replace("toggle_hud_mode,", "toggle_hud_mode, get_audio_processes,");

    // 2. Update signature
    let content = content.replace(
        "async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>) -> Result<String, String> {",
        "async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>, source_type: String, source_pid: Option<u32>) -> Result<String, String> {"
    );

    // 3. Replace CPAL init with flexaudio init
    let cpal_init = r#"                // Use the WASAPI host for exclusive mode access.
                #[cfg(target_os = "windows")]
                let host = cpal::host_from_id(cpal::HostId::Wasapi)
                    .unwrap_or_else(|_| cpal::default_host());
                #[cfg(not(target_os = "windows"))]
                let host = cpal::default_host();

                // Default output device in loopback captures what's actually playing.
                let device = match host.default_output_device() {
                    Some(d) => d,
                    None => {
                        log::warn!("OPT-4: No default output device found, waiting 1s...");
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        continue;
                    }
                };

                let default_config = match device.default_output_config() {
                    Ok(c) => c,
                    Err(e) => {
                        log::warn!("OPT-4: No output config: {}, waiting 1s...", e);
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        continue;
                    }
                };

                log::info!("OPT-4: WASAPI loopback opened — {:?} @ {:?} Hz, {:?} ch",
                    device.name().unwrap_or_default(),
                    default_config.sample_rate().0,
                    default_config.channels());"#;
                    
    let flexaudio_init = r#"                let source_kind = if source_type == "process" && source_pid.is_some() {
                    flexaudio::SourceKind::ProcessLoopback
                } else if source_type == "mic" {
                    flexaudio::SourceKind::Mic
                } else {
                    flexaudio::SourceKind::SystemLoopback
                };

                let config = flexaudio::StreamConfig {
                    kind: source_kind,
                    target_pid: source_pid,
                    ..Default::default()
                };

                let mut audio_stream = match flexaudio::open(config) {
                    Ok(s) => s,
                    Err(e) => {
                        log::error!("OPT-4: flexaudio::open failed: {:?}", e);
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        continue;
                    }
                };

                let sample_rate = 48000;
                let channels = 2;
                log::info!("OPT-4: flexaudio opened - {:?} @ {} Hz, {} ch", source_type, sample_rate, channels);"#;
    
    let content = content.replace(cpal_init, flexaudio_init);
    let content = content.replace("let sample_rate = default_config.sample_rate().0;\n                let channels    = default_config.channels() as usize;", "let sample_rate = 48000;\n                let channels    = 2;");

    // 4. Replace Stream Build Loop
    let build_start = content.find("let stream = device.build_input_stream(").unwrap();
    let play_end = content.find("stream.play().unwrap();").unwrap() + 23;
    
    let flexaudio_loop = r#"                audio_stream.start().expect("Failed to start flexaudio stream");

                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        if stream_error_clone.load(Ordering::Relaxed) { break; }
                        
                        if let Some(chunk) = audio_stream.poll_chunk() {
                            let data = chunk.data;
                            let frames_in = data.len() / 2;
                            
                            let (bytes_per_sample, format_flag) = match format_str.as_str() {
                                "float64" => (8, 3u8),
                                "int24"   => (6, 4u8),
                                "int16"   => (2, 0u8),
                                "opus"    => (4, 5u8),
                                "flac"    => (4, 6u8),
                                "int32"   => (4, 2u8),
                                _         => (4, 1u8), // default float32
                            };
                            
                            if format_flag == 5 || format_flag == 6 {
                                let mut input_chunk = Vec::with_capacity(frames_in);
                                for i in 0..frames_in {
                                    let l = data[i * 2];
                                    let r = data[i * 2 + 1];
                                    input_chunk.push((l, r));
                                }
                                
                                // flexaudio gives us 48000Hz stereo natively, so no ASRC needed
                                for (l, r) in input_chunk {
                                    opus_accumulator.push(l);
                                    opus_accumulator.push(r);
                                }
                                
                                let chunk_size = if format_flag == 6 { 4096 } else { 960 };
                                while opus_accumulator.len() >= chunk_size * 2 {
                                    let frame_data: Vec<f32> = opus_accumulator.drain(..chunk_size * 2).collect();
                                    let encoded_opt = if format_flag == 6 {
                                        flac_encoder.as_ref().and_then(|enc| enc.encode_vec_float(&frame_data).ok())
                                    } else {
                                        opus_encoder.as_ref().and_then(|enc| enc.encode_vec_float(&frame_data, 7680).ok())
                                    };
                                    
                                    if let Some(encoded) = encoded_opt {
                                        if format_flag == 5 {
                                            let mut flags = format_flag;
                                            
                                            let payload_bytes = encoded.len();
                                            let mut packet_size = 16 + 2 + payload_bytes;
                                            
                                            if packet_buf.len() < packet_size + 16 {
                                                packet_buf.resize(packet_size + 16, 0);
                                            }
                                            packet_buf[0] = flags;
                                            let sr = 48000;
                                            packet_buf[1] = (sr & 0xFF) as u8;
                                            packet_buf[2] = ((sr >> 8) & 0xFF) as u8;
                                            packet_buf[3] = ((sr >> 16) & 0xFF) as u8;
                                            
                                            let sv = seq_clone.fetch_add(1, Ordering::Relaxed);
                                            packet_buf[4] = (sv & 0xFF) as u8;
                                            packet_buf[5] = ((sv >> 8) & 0xFF) as u8;
                                            packet_buf[6] = ((sv >> 16) & 0xFF) as u8;
                                            packet_buf[7] = ((sv >> 24) & 0xFF) as u8;
                                            packet_buf[8..16].copy_from_slice(&0u64.to_le_bytes());
                                            
                                            packet_buf[16..16 + payload_bytes].copy_from_slice(&encoded);
                                            
                                            let mut current_offset = 16;
                                            packet_buf[current_offset..current_offset + 2].copy_from_slice(&(payload_bytes as u16).to_le_bytes());
                                            current_offset += 2;
                                            
                                            packet_buf[current_offset..current_offset + payload_bytes].copy_from_slice(&encoded);
                                            
                                            if let Some(ref cipher) = cipher {
                                                let mut nonce_bytes = [0u8; 12];
                                                nonce_bytes[0..4].copy_from_slice(&sv.to_le_bytes());
                                                let nonce = Nonce::from_slice(&nonce_bytes);
                                                
                                                if let Ok(ciphertext) = cipher.encrypt(nonce, Payload {
                                                    msg: &packet_buf[16..current_offset],
                                                    aad: &packet_buf[0..16],
                                                }) {
                                                    let mut final_packet = Vec::with_capacity(16 + ciphertext.len());
                                                    final_packet.extend_from_slice(&packet_buf[0..16]);
                                                    final_packet.extend_from_slice(&ciphertext);
                                                    let _ = tx_clone.try_send(final_packet);
                                                }
                                            } else {
                                                let _ = tx_clone.try_send(packet_buf[0..current_offset].to_vec());
                                            }
                                        } else {
                                            // FLAC
                                            let mut packet = Vec::with_capacity(12 + encoded.len());
                                            packet.extend_from_slice(b"HIFI");
                                            let seq_val = seq_clone.fetch_add(1, Ordering::Relaxed);
                                            packet.extend_from_slice(&seq_val.to_le_bytes());
                                            packet.extend_from_slice(&[format_flag, 0, 0, 0]);
                                            
                                            if let Some(ref cipher) = cipher {
                                                let mut nonce_bytes = [0u8; 12];
                                                nonce_bytes[0..4].copy_from_slice(&seq_val.to_le_bytes());
                                                let nonce = Nonce::from_slice(&nonce_bytes);
                                                
                                                if let Ok(ciphertext) = cipher.encrypt(nonce, Payload {
                                                    msg: &encoded,
                                                    aad: &packet[0..12],
                                                }) {
                                                    packet.extend_from_slice(&ciphertext);
                                                    let _ = tx_clone.try_send(packet);
                                                }
                                            } else {
                                                packet.extend_from_slice(&encoded);
                                                let _ = tx_clone.try_send(packet);
                                            }
                                        }
                                    }
                                }
                            } else {
                                // RAW PCM
                                let mut primary_payload = Vec::with_capacity(frames_in * channels * bytes_per_sample);
                                for i in 0..frames_in {
                                    let l = data[i * 2];
                                    let r = data[i * 2 + 1];
                                    
                                    match format_str.as_str() {
                                        "float64" => {
                                            primary_payload.extend_from_slice(&(l as f64).to_le_bytes());
                                            if channels > 1 { primary_payload.extend_from_slice(&(r as f64).to_le_bytes()); }
                                        }
                                        "int24" => {
                                            let li = (l.max(-1.0).min(1.0) * 8388607.0) as i32;
                                            let ri = (r.max(-1.0).min(1.0) * 8388607.0) as i32;
                                            primary_payload.extend_from_slice(&li.to_le_bytes()[0..3]);
                                            if channels > 1 { primary_payload.extend_from_slice(&ri.to_le_bytes()[0..3]); }
                                        }
                                        "int16" => {
                                            let li = (l.max(-1.0).min(1.0) * 32767.0) as i16;
                                            let ri = (r.max(-1.0).min(1.0) * 32767.0) as i16;
                                            primary_payload.extend_from_slice(&li.to_le_bytes());
                                            if channels > 1 { primary_payload.extend_from_slice(&ri.to_le_bytes()); }
                                        }
                                        "int32" => {
                                            let li = (l.max(-1.0).min(1.0) * 2147483647.0) as i32;
                                            let ri = (r.max(-1.0).min(1.0) * 2147483647.0) as i32;
                                            primary_payload.extend_from_slice(&li.to_le_bytes());
                                            if channels > 1 { primary_payload.extend_from_slice(&ri.to_le_bytes()); }
                                        }
                                        _ => {
                                            primary_payload.extend_from_slice(&l.to_le_bytes());
                                            if channels > 1 { primary_payload.extend_from_slice(&r.to_le_bytes()); }
                                        }
                                    }
                                }
                                
                                let mut packet = Vec::with_capacity(12 + primary_payload.len());
                                packet.extend_from_slice(b"HIFI");
                                let seq_val = seq_clone.fetch_add(1, Ordering::Relaxed);
                                packet.extend_from_slice(&seq_val.to_le_bytes());
                                packet.extend_from_slice(&[format_flag, 0, 0, 0]);
                                
                                if let Some(ref cipher) = cipher {
                                    let mut nonce_bytes = [0u8; 12];
                                    nonce_bytes[0..4].copy_from_slice(&seq_val.to_le_bytes());
                                    let nonce = Nonce::from_slice(&nonce_bytes);
                                    
                                    if let Ok(ciphertext) = cipher.encrypt(nonce, Payload {
                                        msg: &primary_payload,
                                        aad: &packet[0..12],
                                    }) {
                                        packet.extend_from_slice(&ciphertext);
                                        let _ = tx_clone.try_send(packet);
                                    }
                                } else {
                                    packet.extend_from_slice(&primary_payload);
                                    let _ = tx_clone.try_send(packet);
                                }
                            }
                        } else {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                    }
                });"#;

    let mut new_content = content[..build_start].to_string();
    new_content.push_str(flexaudio_loop);
    new_content.push_str(&content[play_end..]);

    fs::write("src/lib.rs", new_content).expect("failed to write");
}
