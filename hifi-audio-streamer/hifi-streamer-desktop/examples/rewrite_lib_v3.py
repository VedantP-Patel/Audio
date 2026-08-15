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

content = content.replace(
    """                // Use the WASAPI host for exclusive mode access.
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
                    default_config.channels());""",
    """                let source_kind = if source_type == "process" && source_pid.is_some() {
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
                log::info!("OPT-4: flexaudio opened - {:?} @ {} Hz, {} ch", source_type, sample_rate, channels);"""
)

content = content.replace("let mut config: cpal::StreamConfig = default_config.into();\n                config.buffer_size = cpal::BufferSize::Default;", "")
content = content.replace("let sample_rate = default_config.sample_rate().0;\n                let channels    = default_config.channels() as usize;", "let sample_rate = 48000;\n                let channels = 2;")
content = content.replace("let sample_rate = default_config.sample_rate().0;\r\n                let channels    = default_config.channels() as usize;", "let sample_rate = 48000;\r\n                let channels = 2;")

content = content.replace(
    """                let stream = device.build_input_stream(
                    &config,
                {
                    let mut prev_payload1 = Vec::<u8>::new();
                    let mut prev_payload2 = Vec::<u8>::new();
                    
                    move |data: &[f32], _| {""",
    """                audio_stream.start().expect("Failed to start flexaudio stream");

                std::thread::spawn({
                    let stop = stop.clone();
                    let seq_clone = seq_clone.clone();
                    let tx_clone = tx_clone.clone();
                    let format_str = format_str.clone();
                    let cipher = cipher.clone();
                    let mut asrc = asrc; // take ownership
                    let stream_error_clone = stream_error_clone.clone();
                    let use_udp = use_udp;
                    
                    move || {
                    let mut prev_payload1 = Vec::<u8>::new();
                    let mut prev_payload2 = Vec::<u8>::new();
                    
                    while !stop.load(Ordering::Relaxed) {
                        if stream_error_clone.load(Ordering::Relaxed) { break; }
                        
                        if let Some(chunk) = audio_stream.poll_chunk() {
                            let data: &[f32] = &chunk.data;"""
)

# Fix the end of the CPAL block
end_cpal = """                    } // end chunk loop
                    } // end closure block
                },
                move |e| {
                    log::error!("OPT-4: WASAPI stream error: {} (device might have changed, triggering restart)", e);
                    stream_error_clone.store(true, Ordering::Relaxed);
                },
                None,
            );

            match stream {
                Ok(s) => {
                    // MMCSS Elevation for Real-Time WASAPI stability
                    let mut task_idx = 0;
                    let pro_audio = [
                        'P' as u16, 'r' as u16, 'o' as u16, ' ' as u16, 
                        'A' as u16, 'u' as u16, 'd' as u16, 'i' as u16, 'o' as u16, 0
                    ];
                    unsafe {
                        windows_sys::Win32::System::Threading::AvSetMmThreadCharacteristicsW(pro_audio.as_ptr(), &mut task_idx);
                    }

                    let _ = s.play();
                    log::info!("OPT-4: WASAPI loopback streaming to 127.0.0.1:41234 for PIN {}", pin);
                    // Block until stop is requested (flag set to false by stop_native_audio) OR stream errored
                    while stop_flag.load(Ordering::Relaxed) && !stream_error_flag.load(Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    
                    if !stop_flag.load(Ordering::Relaxed) {
                        log::info!("OPT-4: WASAPI loopback stopped");
                        break;
                    } else {
                        log::warn!("OPT-4: Stream died, attempting to reconnect to new default device in 1s...");
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
                Err(e) => {
                    log::error!("OPT-4: Failed to build WASAPI input stream: {}, retrying in 1s...", e);
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }"""

end_flex = """                        } else {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                    } // end while loop
                }); // end thread spawn
                
                log::info!("OPT-4: flexaudio loopback streaming to 127.0.0.1:41234 for PIN {}", pin);
                while stop_flag.load(Ordering::Relaxed) && !stream_error_flag.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                
                if !stop_flag.load(Ordering::Relaxed) {
                    log::info!("OPT-4: flexaudio stopped");
                    break;
                } else {
                    log::warn!("OPT-4: Stream died, retrying in 1s...");
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }"""

# Normalizing line endings for robust replacement
content = content.replace("\r\n", "\n")
end_cpal = end_cpal.replace("\r\n", "\n")
content = content.replace(end_cpal, end_flex)

# Also fix the previous decode_and_push
content = content.replace("dsp::decode_and_push(primary_payload, format, &ring_clone, None);", "dsp::decode_and_push(primary_payload, format, &ring_clone, None, None, false);")

with open('src/lib.rs', 'w', encoding='utf-8') as f:
    f.write(content)
