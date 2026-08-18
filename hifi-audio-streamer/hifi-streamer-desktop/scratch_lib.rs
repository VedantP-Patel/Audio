use hifi_core::dsp;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::{Manager, Emitter};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::WebviewUrl;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::WebviewWindowBuilder;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Clone, serde::Serialize)]
struct HotkeyPayload {
    action: String,
}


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
fn toggle_hud_mode(_window: tauri::Window, _enable: bool) {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if _enable {
            let _ = _window.set_decorations(false);
            let _ = _window.set_always_on_top(true);
            let _ = _window.set_size(tauri::Size::Physical(tauri::PhysicalSize { width: 800, height: 320 }));
        } else {
            let _ = _window.set_decorations(true);
            let _ = _window.set_always_on_top(false);
            let _ = _window.set_size(tauri::Size::Physical(tauri::PhysicalSize { width: 1400, height: 900 }));
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::Arc;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

mod e2e_test;

fn build_receiver_tcp_candidates(target_ip: &str, preferred_port: u16) -> Vec<String> {
    let trimmed = target_ip.trim();
    let (host, base_port) = if let Ok(addr) = trimmed.parse::<std::net::SocketAddr>() {
        (addr.ip().to_string(), addr.port())
    } else if let Some((host, port)) = trimmed.rsplit_once(':') {
        if let Ok(parsed_port) = port.parse::<u16>() {
            (host.to_string(), parsed_port)
        } else {
            (trimmed.to_string(), preferred_port)
        }
    } else {
        (trimmed.to_string(), preferred_port)
    };

    let mut candidates = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for port in std::iter::once(base_port).chain((41234..=42000).into_iter()) {
        if !seen.insert(port) {
            continue;
        }
        candidates.push(format!("{}:{}", host, port));
    }
    candidates
}

/// Global WASAPI bypass state: the background capture thread's stop flag and join handle.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
static WASAPI_RUNNING: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();

/// OPT-4: Start a WASAPI Exclusive Mode loopback capture.
/// Opens the default Windows output device in loopback mode (bit-perfect, bypassing the mixer),
/// serialises the raw f32 PCM into our UDP packet format, and sends it to the hifi-server on
/// 127.0.0.1:41234 (which the server already listens to and forwards to Android receivers).
///
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Nonce,
};

/// Volume is controlled via the Android app or physical amplifier — Windows volume slider has no
/// effect on the captured stream.
#[tauri::command]
async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>, source_type: String, source_pid: Option<u32>) -> Result<String, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        // Prevent double-start
        if let Some(flag) = WASAPI_RUNNING.get() {
            if flag.load(Ordering::Relaxed) {
                return Ok("WASAPI bypass already running".to_string());
            }
        }

        let stop_flag = Arc::new(AtomicBool::new(true));
        let _ = WASAPI_RUNNING.set(stop_flag.clone());
        stop_flag.store(true, Ordering::Relaxed);

        let pin_clone = pin.clone();
        std::thread::spawn(move || {
            #[cfg(target_os = "windows")]
            {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
                unsafe {
                    let thread_handle = GetCurrentThread();
                    let _ = SetThreadPriority(thread_handle, THREAD_PRIORITY_TIME_CRITICAL);
                }
                log::info!("Elevated WASAPI capture thread to THREAD_PRIORITY_TIME_CRITICAL");
            }

            let pin = pin_clone;
            let format_str = format.clone();
            
            loop {
                if !stop_flag.load(Ordering::Relaxed) { break; }
                let stream_error_flag = Arc::new(AtomicBool::new(false));
                let stream_error_clone = stream_error_flag.clone();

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

                let mut target_ip = "127.0.0.1:41234".to_string();
                
                if !pin.is_empty() && pin != "auto" {
                    target_ip = pin.to_string();
                } else {
                    log::info!("Scanning for mDNS receivers...");
                    if let Ok(mdns) = mdns_sd::ServiceDaemon::new() {
                        let service_type = "_hifi-streamer._udp.local.";
                        if let Ok(receiver) = mdns.browse(service_type) {
                            let start_time = std::time::Instant::now();
                            while start_time.elapsed().as_millis() < 1500 { // 1.5s timeout
                                if let Ok(event) = receiver.recv_timeout(std::time::Duration::from_millis(100)) {
                                    if let mdns_sd::ServiceEvent::ServiceResolved(info) = event {
                                        if let Some(addr) = info.get_addresses().iter().next() {
                                            target_ip = format!("{}:41234", addr);
                                            log::info!("Discovered mDNS receiver: {}", target_ip);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    
                    // Fallback to signaling server if mDNS failed (e.g., across subnets)
                    if target_ip == "127.0.0.1:41234" {
                        if let Ok(mut stream) = std::net::TcpStream::connect("127.0.0.1:3000") {
                            use std::io::{Write, Read};
                            let _ = stream.write_all(b"GET /api/listeners HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n");
                            let mut resp = String::new();
                            if stream.read_to_string(&mut resp).is_ok() {
                                if let Some(json_start) = resp.find("\r\n\r\n") {
                                    let json_str = &resp[json_start + 4..];
                                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(json_str) {
                                        if let Some(listeners) = json.get("listeners").and_then(|l| l.as_array()) {
                                            if let Some(first) = listeners.first().and_then(|f| f.as_str()) {
                                                if let Some(ip_only) = first.split(':').next() {
                                                    target_ip = format!("{}:41234", ip_only);
                                                } else {
                                                    target_ip = first.to_string();
                                                }
                                                log::info!("Discovered WebRTC signaling receiver: {}", target_ip);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                let transport_str = transport.clone();
                let use_udp = transport_str == "udp";
                
                let udp_socket = if use_udp {
                    std::net::UdpSocket::bind("0.0.0.0:0").ok()
                } else { None };

                let tcp_stream = if !use_udp {
                    let mut connected_stream = None;
                    for candidate in build_receiver_tcp_candidates(&target_ip, 41234) {
                        match std::net::TcpStream::connect_timeout(&candidate.parse().unwrap(), std::time::Duration::from_millis(800)) {
                            Ok(s) => {
                                connected_stream = Some(s);
                                target_ip = candidate;
                                break;
                            }
                            Err(e) => {
                                log::debug!("OPT-4: TCP probe to {} failed: {}", candidate, e);
                            }
                        }
                    }
                    match connected_stream {
                        Some(s) => {
                            let _ = s.set_nodelay(true); // Disable Nagle's algorithm for low latency
                            Some(s)
                        }
                        None => {
                            log::error!("OPT-4: TCP connection failed to {}", target_ip);
                            // Retry after waiting, user might not have app open yet
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            continue;
                        }
                    }
                } else { None };

                let sample_rate = 48000;
                let channels = 2;
                
                // Opus strictly requires 48kHz, so we use ASRC only for Opus.
                // FLAC and raw PCM will use the bit-perfect native sample rate.
                let mut asrc = hifi_core::asrc::AsrcPllEngine::new(48000.0);
                asrc.set_ratio(sample_rate as f32, 48000.0);
                
                let mut config: cpal::StreamConfig = default_config.into();
                config.buffer_size = cpal::BufferSize::Default;

                let mut opus_accumulator = Vec::<f32>::with_capacity(4096 * 4);
                let opus_encoder = if format_str == "opus" {
                    hifi_core::codec::OpusEncoderWrapper::new(48000, 192000).ok()
                } else { None };
                
                let flac_encoder = if format_str == "flac" {
                    hifi_core::codec::FlacEncoderWrapper::new(sample_rate, 24).ok()
                } else { None };
                
                // Emit the live tracking frequency to the UI
                let _ = window.emit("live-sample-rate", sample_rate);

                // Sequence number for our packet header
                let seq = Arc::new(AtomicU32::new(0));
                let seq_clone = seq.clone();
                
                let tcp_arc = Arc::new(std::sync::Mutex::new(tcp_stream));
                let _tcp_clone = tcp_arc.clone();
                let stop = stop_flag.clone();
                
                // --- SPSC Lock-Free Network Queue ---
                let (tx, rx) = crossbeam_channel::bounded::<Vec<u8>>(1024);
                let tx_clone = tx.clone();
                
                let stop_net = stop_flag.clone();
                let normalized_target = build_receiver_tcp_candidates(&target_ip, 41234)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| format!("{}:41234", target_ip));
                let target_addr: std::net::SocketAddr = normalized_target.parse().unwrap();
                std::thread::spawn(move || {
                    use std::io::Write;
                    while stop_net.load(Ordering::Relaxed) {
                        if let Ok(packet) = rx.recv_timeout(std::time::Duration::from_millis(100)) {
                                if use_udp {
                                    if let Some(ref sock) = udp_socket {
                                        let sent = sock.send_to(&packet, target_addr);
                                        match sent {
                                            Ok(n) => log::debug!("UDP send {} bytes -> {}", n, target_addr),
                                            Err(e) => log::warn!("UDP send to {} failed: {}", target_addr, e),
                                        }
                                    } else {
                                        log::warn!("UDP socket missing while trying to send");
                                    }
                                } else {
                                    if let Ok(mut stream_guard) = tcp_arc.lock() {
                                        if let Some(ref mut stream) = *stream_guard {
                                            log::debug!("TCP write {} bytes -> {}", packet.len(), target_addr);
                                            if stream.write_all(&packet).is_err() {
                                                log::error!("TCP connection broken");
                                                stop_net.store(false, Ordering::Relaxed);
                                                break;
                                            }
                                        }
                                    }
                                }
                        }
                    }
                });

                // Phase 1: PTP-Lite UDP Server removed.
                // The receiver now uses a jitter buffer to handle timing and drift without external clock sync.

                let format_str = format_str.clone();

                let key_bytes = if let Some(hex) = key_hex.as_ref() {
                    let mut b = [0u8; 32];
                    if hex.len() == 64 {
                        for i in 0..32 {
                            if let Ok(v) = u8::from_str_radix(&hex[i*2..i*2+2], 16) {
                                b[i] = v;
                            }
                        }
                    }
                    Some(b)
                } else { None };
                
                let cipher = key_bytes.map(|kb| ChaCha20Poly1305::new(&kb.into()));

                let mut packet_buf = vec![0u8; 4096];
                
                // Pre-compute TPDF Noise Table (65536 entries) to avoid LCG inner-loop overhead
                let mut tpdf_table = vec![0f32; 65536];
                let mut lcg_state: u32 = 0x12345678;
                for i in 0..65536 {
                    lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise1 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                    lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise2 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                    tpdf_table[i] = noise1 - noise2;
                }
                let mut dither_idx = 0usize;

                let _total_frames_sent: u64 = 0;
                let _stream_start_time_us: u64 = 0;

                audio_stream.start().expect("Failed to start flexaudio stream");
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

#[tauri::command]
async fn stop_native_audio() -> Result<String, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if let Some(flag) = WASAPI_RUNNING.get() {
            flag.store(false, Ordering::Relaxed);
            log::info!("OPT-4: Stop signal sent to WASAPI loopback thread");
        }
    }
    Ok("Native audio bypass stopped".to_string())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
static RECEIVER_RUNNING: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();

#[tauri::command]
async fn start_native_receiver(pin: String, key_hex: Option<String>) -> Result<String, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use std::net::UdpSocket;
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

        if let Some(flag) = RECEIVER_RUNNING.get() {
            if flag.load(Ordering::Relaxed) {
                return Ok("Native receiver already running".to_string());
            }
        }

        let stop_flag = Arc::new(AtomicBool::new(true));
        let _ = RECEIVER_RUNNING.set(stop_flag.clone());
        stop_flag.store(true, Ordering::Relaxed);

        let ring = Arc::new(dsp::AudioRingBuffer::new(200));
        let dsp_mutex = Arc::new(std::sync::Mutex::new(dsp::DspEngine::new(48000.0)));
        let pending_params = Arc::new(dsp::PendingDspParams::new());

        let udp = match UdpSocket::bind("0.0.0.0:0") {
            Ok(s) => s,
            Err(e) => return Err(format!("UDP bind failed: {}", e)),
        };

        if let Err(e) = udp.send_to(b"HIFI_PING", "127.0.0.1:41234") {
            log::warn!("OPT-4 Receiver: Failed to ping server: {}", e);
        }
        
        let udp_recv = udp.try_clone().unwrap();
        let stop_clone = stop_flag.clone();
        let ring_clone = ring.clone();
        
        std::thread::spawn(move || {
            let key_bytes = if let Some(hex) = key_hex.as_ref() {
                let mut b = [0u8; 32];
                if hex.len() == 64 {
                    for i in 0..32 {
                        if let Ok(v) = u8::from_str_radix(&hex[i*2..i*2+2], 16) {
                            b[i] = v;
                        }
                    }
                }
                Some(b)
            } else { None };
            let cipher = key_bytes.map(|kb| ChaCha20Poly1305::new(&kb.into()));

            let mut buf = [0u8; 8192];
            let _ = udp_recv.set_read_timeout(Some(std::time::Duration::from_millis(200)));
            
            while stop_clone.load(Ordering::Relaxed) {
                if let Ok((size, _)) = udp_recv.recv_from(&mut buf) {
                    if size < 16 { continue; }
                    
                    let mut packet_size = size;
                    
                    if let Some(c) = cipher.as_ref() {
                        let mut nbuf = [0u8; 12];
                        let sv = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
                        let sv_u64 = sv as u64;
                        nbuf[0..8].copy_from_slice(&sv_u64.to_le_bytes());
                        let nonce = Nonce::from(nbuf);
                        
                        let aad = &buf[0..8];
                        let ct = &buf[8..packet_size];
                        
                        if let Ok(pt) = c.decrypt(&nonce, Payload { msg: ct, aad }) {
                            buf[8..8+pt.len()].copy_from_slice(&pt);
                            packet_size = 8 + pt.len();
                        } else {
                            continue;
                        }
                    }

                    let flags = buf[0];
                    let has_fec1 = (flags & 0x80) != 0;
                    let has_fec2 = (flags & 0x40) != 0;
                    let header_len = 16;
                    
                    if packet_size <= header_len { continue; }
                    let full_payload = &buf[header_len..packet_size];
                    
                    let payload_bytes = match (has_fec1, has_fec2) {
                        (true, true)  => full_payload.len() / 3,
                        (true, false) => full_payload.len() / 2,
                        _             => full_payload.len(),
                    };
                    let primary_payload = &full_payload[..payload_bytes];
                    
                    let sr = (buf[1] as u32) | ((buf[2] as u32) << 8) | ((buf[3] as u32) << 16);
                    if sr > 0 {
                        ring_clone.stream_sample_rate.store(sr, Ordering::Relaxed);
                    }
                    
                    let _seq = u32::from_le_bytes(buf[4..8].try_into().unwrap());
                    
                    let format = dsp::AudioFormat::from_tag(flags);
                    dsp::decode_and_push(primary_payload, format, &ring_clone, None);
                }
            }
        });

        let stop_clone2 = stop_flag.clone();
        let ring_clone2 = ring.clone();
        let dsp_clone = dsp_mutex.clone();
        let params_clone = pending_params.clone();

        std::thread::spawn(move || {
            #[cfg(target_os = "windows")]
            let host = cpal::host_from_id(cpal::HostId::Wasapi).unwrap_or_else(|_| cpal::default_host());
            #[cfg(not(target_os = "windows"))]
            let host = cpal::default_host();

            let device = match host.default_output_device() {
                Some(d) => d,
                None => {
                    log::error!("No default output device for Native Receiver");
                    return;
                }
            };
            
            let config = device.default_output_config().unwrap();
            let mut conf: cpal::StreamConfig = config.into();
            conf.buffer_size = cpal::BufferSize::Default;
            
            #[cfg(target_os = "windows")]
            unsafe {
                use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
                let thread_handle = GetCurrentThread();
                let _ = SetThreadPriority(thread_handle, THREAD_PRIORITY_TIME_CRITICAL);
            }
            #[cfg(target_os = "linux")]
            unsafe {
                let mut param: libc::sched_param = std::mem::zeroed();
                param.sched_priority = 99;
                libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param);
            }
            #[cfg(target_os = "macos")]
            unsafe {
                let mut param: libc::sched_param = std::mem::zeroed();
                param.sched_priority = 63;
                libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param);
            }

            log::info!("OPT-4 Receiver: Started Native Audio output on {:?}", device.name().unwrap_or_default());

            let mut current_chunk: Option<(Vec<f64>, usize)> = None;
            let mut last_sample = (0.0, 0.0);
            let stream = device.build_output_stream(
                &conf,
                move |data: &mut [f32], _| {
                    if let Ok(mut dsp_engine) = dsp_clone.try_lock() {
                        let new_vol = params_clone.get_volume();
                        dsp_engine.set_target_volume(new_vol);

                        let update = params_clone.take_pending_update();
                        dsp_engine.set_eq_enabled(update.eq_enabled);
                        if let Some(gains) = &update.gains {
                            dsp_engine.set_eq_gains(gains);
                        }
                        dsp_engine.set_spatializer_enabled(update.spatializer_enabled);
                        dsp_engine.set_normalizer_enabled(update.normalizer_enabled);

                        let channels = conf.channels as usize;
                        let frames = data.len() / channels;

                        for i in 0..frames {
                            let (l_f64, r_f64) = ring_clone2.pop_stereo(&mut current_chunk, &mut last_sample);
                            let (proc_l, proc_r) = dsp_engine.process_64bit(l_f64, r_f64);
                            
                            data[i * channels] = proc_l as f32;
                            if channels > 1 {
                                data[i * channels + 1] = proc_r as f32;
                            }
                        }
                    } else {
                        let channels = conf.channels as usize;
                        let frames = data.len() / channels;
                        for i in 0..frames {
                            let (l, r) = ring_clone2.pop_stereo(&mut current_chunk, &mut last_sample);
                            data[i * channels] = l as f32;
                            if channels > 1 {
                                data[i * channels + 1] = r as f32;
                            }
                        }
                    }
                },
                |e| { log::error!("Stream error: {}", e); },
                None
            ).unwrap();
            
            let _ = stream.play();
            while stop_clone2.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });

        Ok(format!("Native Receiver started for PIN {}", pin))
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        Ok("Not supported".to_string())
    }
}
#[tauri::command]
async fn stop_native_receiver() -> Result<String, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if let Some(flag) = RECEIVER_RUNNING.get() {
            flag.store(false, Ordering::Relaxed);
            log::info!("OPT-4 Receiver: Stop signal sent");
        }
    }
    Ok("Native receiver stopped".to_string())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn setup_desktop_features(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, GlobalShortcutExt};
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    use tauri::tray::{TrayIconBuilder, MouseButton, MouseButtonState, TrayIconEvent};

    let ctrl_alt_m = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyM);
    let ctrl_alt_p = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyP);
    let f13 = Shortcut::new(None, Code::F13);
    
    let _ = app.global_shortcut().register(ctrl_alt_m);
    let _ = app.global_shortcut().register(ctrl_alt_p);
    let _ = app.global_shortcut().register(f13);
    
    let show_receiver = MenuItemBuilder::new("Open Receiver Studio").id("show_receiver").build(app)?;
    let show_broadcaster = MenuItemBuilder::new("Open Broadcaster Monitor").id("show_broadcaster").build(app)?;
    let toggle_mute = MenuItemBuilder::new("Toggle Mute (Ctrl+Alt+M)").id("toggle_mute").build(app)?;
    let cycle_preset = MenuItemBuilder::new("Cycle DSP Preset (Ctrl+Alt+P)").id("cycle_preset").build(app)?;
    let quit = MenuItemBuilder::new("Exit Studio").id("quit").build(app)?;
    
    let menu = MenuBuilder::new(app)
        .item(&show_receiver)
        .item(&show_broadcaster)
        .separator()
        .item(&toggle_mute)
        .item(&cycle_preset)
        .separator()
        .item(&quit)
        .build()?;
        
    let _tray = TrayIconBuilder::new()
        .menu(&menu)
        .on_menu_event(|app, event| {
            match event.id().as_ref() {
                "show_receiver" => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
                "show_broadcaster" => {
                    if let Some(window) = app.get_webview_window("broadcaster") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    } else {
                        let _ = WebviewWindowBuilder::new(
                            app,
                            "broadcaster",
                            WebviewUrl::App("broadcaster.html".into())
                        )
                        .title("Hi-Fi Broadcaster Monitor v8.0.0")
                        .inner_size(1400.0, 900.0)
                        .build();
                    }
                }
                "toggle_mute" => {
                    let _ = app.emit("global-hotkey", HotkeyPayload { action: "toggle_mute".to_string() });
                }
                "cycle_preset" => {
                    let _ = app.emit("global-hotkey", HotkeyPayload { action: "cycle_preset".to_string() });
                }
                "quit" => {
                    std::process::exit(0);
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button, button_state, .. } = event {
                if button == MouseButton::Left && button_state == MouseButtonState::Up {
                    if let Some(window) = tray.app_handle().get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            }
        })
        .build(app)?;
        
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));
    log::info!("Starting Hi-Fi Lossless Studio Desktop App v8.0.0");

    let builder = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            toggle_hud_mode, get_audio_processes,
            start_native_audio, 
            stop_native_audio, 
            start_native_receiver, 
            stop_native_receiver
        ])
        .plugin(tauri_plugin_shell::init());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = {
        use tauri_plugin_global_shortcut::{Code, Modifiers, ShortcutState};
        builder.plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        let action = if shortcut.matches(Modifiers::CONTROL | Modifiers::ALT, Code::KeyM) {
                            "toggle_mute"
                        } else if shortcut.matches(Modifiers::CONTROL | Modifiers::ALT, Code::KeyP) {
                            "cycle_preset"
                        } else if shortcut.matches(Modifiers::empty(), Code::F13) {
                            "f13_trigger"
                        } else {
                            ""
                        };

                        if !action.is_empty() {
                            let _ = app.emit("global-hotkey", HotkeyPayload {
                                action: action.to_string(),
                            });
                        }
                    }
                })
                .build(),
        )
    };

    builder.setup(|_app| {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            setup_desktop_features(_app)?;
        }
        Ok(())
    })
    .run(tauri::generate_context!())
    .expect("error while running tauri application");
}
