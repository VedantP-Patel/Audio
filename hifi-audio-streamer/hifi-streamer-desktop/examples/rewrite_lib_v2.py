import re

with open('src/lib.rs', 'r', encoding='utf-8') as f:
    content = f.read()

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
#[tauri::command]
fn toggle_hud_mode"""

if "fn get_audio_processes" not in content:
    content = content.replace("#[tauri::command]\nfn toggle_hud_mode", get_audio_proc_code)
    content = content.replace("toggle_hud_mode,", "toggle_hud_mode, get_audio_processes,")

content = content.replace(
    "async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>) -> Result<String, String> {",
    "async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>, source_type: String, source_pid: Option<u32>) -> Result<String, String> {"
)

cpal_init_start = content.find('// Use the WASAPI host for exclusive mode access.')
cpal_init_end = content.find('let mut target_ip = "127.0.0.1:41234".to_string();')

flex_init = """                let source_kind = if source_type == "process" && source_pid.is_some() {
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
                log::info!("OPT-4: flexaudio opened - {:?} @ {} Hz, {} ch", source_type, sample_rate, channels);
                """

if cpal_init_start != -1 and cpal_init_end != -1:
    content = content[:cpal_init_start] + flex_init + content[cpal_init_end:]

content = content.replace("let sample_rate = default_config.sample_rate().0;\n                let channels    = default_config.channels() as usize;", "let sample_rate = 48000;\n                let channels = 2;")
content = content.replace("let sample_rate = default_config.sample_rate().0;\r\n                let channels    = default_config.channels() as usize;", "let sample_rate = 48000;\r\n                let channels = 2;")

build_stream_start = content.find("let stream = device.build_input_stream(")
build_stream_end = content.find("Ok(format!(\"WASAPI bit-perfect loopback started for PIN {}\", pin))")

if build_stream_start != -1 and build_stream_end != -1:
    flex_loop = """audio_stream.start().expect("Failed to start flexaudio stream");
                std::thread::spawn({
                    let stop = stop.clone();
                    let seq_clone = seq_clone.clone();
                    let tx_clone = tx_clone.clone();
                    let format_str = format_str.clone();
                    let cipher = cipher.clone();
                    let mut asrc = asrc;
                    let stream_error_clone = stream_error_clone.clone();
                    
                    move || {
                        let mut prev_payload1 = Vec::<u8>::new();
                        let mut prev_payload2 = Vec::<u8>::new();
                        
                        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                            if stream_error_clone.load(std::sync::atomic::Ordering::Relaxed) { break; }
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
                                    _         => (4, 1u8),
                                };
                                
                                let mut primary_payload = Vec::with_capacity(frames_in * 2 * bytes_per_sample);
                                for i in 0..frames_in {
                                    let l = data[i * 2];
                                    let r = data[i * 2 + 1];
                                    
                                    match format_flag {
                                        3 => {
                                            primary_payload.extend_from_slice(&(l as f64).to_le_bytes());
                                            primary_payload.extend_from_slice(&(r as f64).to_le_bytes());
                                        },
                                        4 => {
                                            let li = (l.max(-1.0).min(1.0) * 8388607.0) as i32;
                                            let ri = (r.max(-1.0).min(1.0) * 8388607.0) as i32;
                                            primary_payload.extend_from_slice(&li.to_le_bytes()[0..3]);
                                            primary_payload.extend_from_slice(&ri.to_le_bytes()[0..3]);
                                        },
                                        0 => {
                                            let li = (l.max(-1.0).min(1.0) * 32767.0) as i16;
                                            let ri = (r.max(-1.0).min(1.0) * 32767.0) as i16;
                                            primary_payload.extend_from_slice(&li.to_le_bytes());
                                            primary_payload.extend_from_slice(&ri.to_le_bytes());
                                        },
                                        2 => {
                                            let li = (l.max(-1.0).min(1.0) * 2147483647.0) as i32;
                                            let ri = (r.max(-1.0).min(1.0) * 2147483647.0) as i32;
                                            primary_payload.extend_from_slice(&li.to_le_bytes());
                                            primary_payload.extend_from_slice(&ri.to_le_bytes());
                                        },
                                        _ => {
                                            primary_payload.extend_from_slice(&l.to_le_bytes());
                                            primary_payload.extend_from_slice(&r.to_le_bytes());
                                        }
                                    }
                                }
                                
                                let mut packet = Vec::with_capacity(12 + primary_payload.len());
                                packet.extend_from_slice(b"HIFI");
                                let seq_val = seq_clone.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                packet.extend_from_slice(&seq_val.to_le_bytes());
                                packet.extend_from_slice(&[format_flag, 0, 0, 0]);
                                
                                if let Some(ref cipher) = cipher {
                                    let mut nonce_bytes = [0u8; 12];
                                    nonce_bytes[0..4].copy_from_slice(&seq_val.to_le_bytes());
                                    let nonce = chacha20poly1305::Nonce::from_slice(&nonce_bytes);
                                    
                                    if let Ok(ciphertext) = cipher.encrypt(nonce, chacha20poly1305::aead::Payload {
                                        msg: &primary_payload,
                                        aad: &packet[0..12],
                                    }) {
                                        packet.extend_from_slice(&ciphertext);
                                        let mut final_packet = Vec::with_capacity(4 + packet.len());
                                        if !use_udp { final_packet.extend_from_slice(&(packet.len() as u32).to_le_bytes()); }
                                        final_packet.extend_from_slice(&packet);
                                        let _ = tx_clone.try_send(final_packet);
                                    }
                                } else {
                                    packet.extend_from_slice(&primary_payload);
                                    let mut final_packet = Vec::with_capacity(4 + packet.len());
                                    if !use_udp { final_packet.extend_from_slice(&(packet.len() as u32).to_le_bytes()); }
                                    final_packet.extend_from_slice(&packet);
                                    let _ = tx_clone.try_send(final_packet);
                                }
                                
                            } else {
                                std::thread::sleep(std::time::Duration::from_millis(5));
                            }
                        }
                    }
                });
                
                log::info!("OPT-4: flexaudio loopback streaming to 127.0.0.1:41234 for PIN {}", pin);
                while stop_flag.load(std::sync::atomic::Ordering::Relaxed) && !stream_error_flag.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                
                if !stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                    log::info!("OPT-4: flexaudio stopped");
                    break;
                } else {
                    log::warn!("OPT-4: Stream died, retrying in 1s...");
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        });

        Ok(format!("flexaudio bit-perfect loopback started for PIN {}", pin))"""
    content = content[:build_stream_start] + flex_loop + content[build_stream_end + len("Ok(format!(\"WASAPI bit-perfect loopback started for PIN {}\", pin))"):]

with open('src/lib.rs', 'w', encoding='utf-8') as f:
    f.write(content)
