import re

with open('src/lib.rs', 'r') as f:
    content = f.read()

# 1. Add get_audio_processes
get_audio_proc_code = """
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
"""
if "fn get_audio_processes" not in content:
    content = content.replace("#[tauri::command]\nfn toggle_hud_mode", get_audio_proc_code + "\n#[tauri::command]\nfn toggle_hud_mode")
    content = content.replace("toggle_hud_mode,", "toggle_hud_mode, get_audio_processes,")

# 2. Update start_native_audio signature
content = content.replace(
    "async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>) -> Result<String, String> {",
    "async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>, source_type: String, source_pid: Option<u32>) -> Result<String, String> {"
)

# 3. Replace CPAL logic with flexaudio logic.
# The cpal code starts at:
cpal_code_start = """
                // Use the WASAPI host for exclusive mode access.
                #[cfg(target_os = "windows")]
                let host = cpal::host_from_id(cpal::HostId::Wasapi)
                    .unwrap_or_else(|_| cpal::default_host());
                #[cfg(not(target_os = "windows"))]
                let host = cpal::default_host();
"""
cpal_code_end = """
                let mut opus_accumulator = Vec::<f32>::with_capacity(4096 * 4);
"""

flexaudio_init = """
                let source_kind = if source_type == "process" && source_pid.is_some() {
                    flexaudio::SourceKind::ProcessLoopback
                } else if source_type == "mic" {
                    flexaudio::SourceKind::Mic
                } else {
                    flexaudio::SourceKind::SystemLoopback
                };

                let config = flexaudio::StreamConfig {
                    kind: source_kind,
                    target_pid: source_pid,
                    sample_rate: Some(48000),
                    channels: Some(2),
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
                log::info!("OPT-4: flexaudio opened — {:?} @ {} Hz, {} ch", source_type, sample_rate, channels);
                
                // Opus strictly requires 48kHz, so we use ASRC only for Opus.
                // FLAC and raw PCM will use the bit-perfect native sample rate.
                // Note: flexaudio already resamples to 48000, so asrc ratio is 1:1.
                let mut asrc = hifi_core::asrc::AsrcPllEngine::new(48000.0);
                asrc.set_ratio(sample_rate as f32, 48000.0);
"""
# Extract the block to replace
start_idx = content.find("// Use the WASAPI host for exclusive mode access.")
end_idx = content.find("let mut opus_accumulator = Vec::<f32>::with_capacity(4096 * 4);")

if start_idx != -1 and end_idx != -1:
    content = content[:start_idx] + flexaudio_init + "\n                let mut opus_accumulator = Vec::<f32>::with_capacity(4096 * 4);" + content[end_idx + len("let mut opus_accumulator = Vec::<f32>::with_capacity(4096 * 4);"):]

# 4. Replace CPAL stream building with flexaudio polling loop
build_stream_start = """
                let stream = device.build_input_stream(
"""
build_stream_end = """
                stream.play().unwrap();
"""
stream_idx = content.find("let stream = device.build_input_stream(")
play_idx = content.find("stream.play().unwrap();")

flexaudio_loop = """
                audio_stream.start().expect("Failed to start flexaudio stream");

                // Instead of CPAL callback, we use a polling loop
                std::thread::spawn(move || {
                    while !stop_clone2.load(Ordering::Relaxed) {
                        if let Some(chunk) = audio_stream.poll_chunk() {
                            let data = chunk.data;
                            let frames_in = data.len() / 2;
                            // --- EXACT SAME DSP PIPELINE AS BEFORE ---
                            
                            if stream_error_clone.load(Ordering::Relaxed) { break; }
                        
                            let current_format = {
                                let f = dynamic_format.read().unwrap();
                                f.clone()
                            };

                            let seq_val = seq_clone.fetch_add(1, Ordering::Relaxed);
                            
                            // High-quality Sinc Interpolation (ASRC) - ratio is 1:1 since flexaudio outputs 48kHz
                            let mut asrc_out_l = vec![0.0f32; frames_in * 2];
                            let mut asrc_out_r = vec![0.0f32; frames_in * 2];
                            
                            let mut left_in = vec![0.0; frames_in];
                            let mut right_in = vec![0.0; frames_in];
                            for i in 0..frames_in {
                                left_in[i] = data[i * 2] as f64;
                                right_in[i] = data[i * 2 + 1] as f64;
                            }
                            
                            let frames_out = asrc.process_block(&left_in, &right_in, &mut asrc_out_l, &mut asrc_out_r);
                            
                            let mut primary_payload = Vec::new();
                            let mut flags = 0;
                            
                            if current_format == "opus" {
                                if let Some(ref mut encoder) = opus_encoder {
                                    for i in 0..frames_out {
                                        opus_accumulator.push(asrc_out_l[i]);
                                        opus_accumulator.push(asrc_out_r[i]);
                                    }
                                    let frame_size = 480;
                                    while opus_accumulator.len() >= frame_size * 2 {
                                        let frame: Vec<f32> = opus_accumulator.drain(0..frame_size * 2).collect();
                                        if let Ok(encoded) = encoder.encode(&frame) {
                                            primary_payload.extend_from_slice(&encoded);
                                        }
                                    }
                                    flags = dsp::AudioFormat::Opus.to_tag();
                                }
                            } else if current_format == "flac" {
                                if let Some(ref mut encoder) = flac_encoder {
                                    let mut flac_interleaved = Vec::with_capacity(frames_out * 2);
                                    for i in 0..frames_out {
                                        flac_interleaved.push(asrc_out_l[i]);
                                        flac_interleaved.push(asrc_out_r[i]);
                                    }
                                    if let Ok(encoded) = encoder.encode(&flac_interleaved) {
                                        primary_payload.extend_from_slice(&encoded);
                                    }
                                    flags = dsp::AudioFormat::Flac.to_tag();
                                }
                            } else {
                                for i in 0..frames_out {
                                    primary_payload.extend_from_slice(&asrc_out_l[i].to_le_bytes());
                                    primary_payload.extend_from_slice(&asrc_out_r[i].to_le_bytes());
                                }
                                flags = dsp::AudioFormat::RawPcmF32Le.to_tag();
                            }
                            
                            if !primary_payload.is_empty() {
                                let mut packet = Vec::with_capacity(12 + primary_payload.len());
                                packet.extend_from_slice(b"HIFI");
                                packet.extend_from_slice(&seq_val.to_le_bytes());
                                packet.extend_from_slice(&[flags, 0, 0, 0]);
                                
                                if let Some(ref key_hex) = key_hex {
                                    if let Ok(key_bytes) = hex::decode(key_hex) {
                                        let cipher = ChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(&key_bytes));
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
                });
"""

if stream_idx != -1 and play_idx != -1:
    content = content[:stream_idx] + flexaudio_loop + content[play_idx + len("stream.play().unwrap();"):]

with open('src/lib.rs', 'w') as f:
    f.write(content)
