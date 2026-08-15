with open('scratch_lib.rs', 'r', encoding='utf-8') as f:
    lines = f.read().split('\n')

# Find exact line indices
toggle_idx = -1
start_audio_idx = -1
cpal_start_idx = -1
cpal_end_idx = -1
stream_play_idx = -1
run_idx = -1

for i, line in enumerate(lines):
    if "#[tauri::command]" in line and "fn toggle_hud_mode" in lines[i+1]:
        toggle_idx = i
    if "async fn start_native_audio" in line:
        start_audio_idx = i
    if "// Use the WASAPI host for exclusive mode access." in line:
        cpal_start_idx = i
    if "let mut target_ip = \"127.0.0.1:41234\".to_string();" in line:
        cpal_end_idx = i
    if "toggle_hud_mode," in line and "tauri::generate_handler" in lines[i-1]:
        run_idx = i

# Insert get_audio_processes before toggle_hud_mode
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
lines.insert(toggle_idx, get_audio_proc_code)

# Re-calculate indices after insertion
lines_str = "\n".join(lines)
lines = lines_str.split('\n')

for i, line in enumerate(lines):
    if "async fn start_native_audio" in line:
        lines[i] = "async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>, source_type: String, source_pid: Option<u32>) -> Result<String, String> {"
    if "toggle_hud_mode," in line and "tauri::generate_handler" in lines[i-1]:
        lines[i] = "            toggle_hud_mode, get_audio_processes,"
    if "let sample_rate = default_config.sample_rate().0;" in line:
        lines[i] = "                let sample_rate = 48000;"
    if "let channels    = default_config.channels() as usize;" in line:
        lines[i] = "                let channels = 2;"

# Find the CPAL block to replace
cpal_start_idx = -1
cpal_end_idx = -1
for i, line in enumerate(lines):
    if "// Use the WASAPI host for exclusive mode access." in line:
        cpal_start_idx = i
    if "let mut target_ip = \"127.0.0.1:41234\".to_string();" in line:
        cpal_end_idx = i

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

lines = lines[:cpal_start_idx] + flex_init.split('\n') + lines[cpal_end_idx:]

# Find stream build block
build_stream_idx = -1
stream_play_idx = -1
for i, line in enumerate(lines):
    if "let stream = device.build_input_stream(" in line:
        build_stream_idx = i
    if "let _ = s.play();" in line:
        stream_play_idx = i

# We remove from `let stream = device.build_input_stream(` to `let _ = s.play();`
# Wait, the stream logic inside is actually huge. I'll replace it with a clean flexaudio polling loop.

flex_loop = """                audio_stream.start().expect("Failed to start flexaudio stream");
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
                                let seq_val = seq_clone.fetch_add(1, Ordering::Relaxed);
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
"""

# Wait, `match stream` continues until `Err(e)`. 
# We replace from `let stream = device.build_input_stream(` to the end of `match stream { ... }`.
# Let's find the exact end of `match stream`.
match_end_idx = -1
for i in range(stream_play_idx, len(lines)):
    if "        }" in lines[i] and "async fn stop_native_audio" in "\n".join(lines[i:i+10]):
        match_end_idx = i - 1
        break

# Let's just be safer:
# The `match stream {` block ends right before `#[tauri::command]\nasync fn stop_native_audio`
for i, line in enumerate(lines):
    if "async fn stop_native_audio" in line:
        match_end_idx = i - 2
        break

lines = lines[:build_stream_idx] + flex_loop.split('\n') + lines[match_end_idx+1:]

with open('scratch_lib.rs', 'w', encoding='utf-8') as f:
    f.write("\n".join(lines))
