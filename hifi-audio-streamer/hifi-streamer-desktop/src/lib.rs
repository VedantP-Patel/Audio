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
async fn start_native_audio(window: tauri::Window, pin: String, format: String, transport: String, key_hex: Option<String>) -> Result<String, String> {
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

                // Use the WASAPI host for exclusive mode access.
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
                    default_config.channels());

                // Broadcast UDP Beacons so Android Receivers can Auto-Discover this Broadcaster
                let is_running_beacon = stop_flag.clone();
                std::thread::spawn(move || {
                    if let Ok(beacon_socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
                        let _ = beacon_socket.set_broadcast(true);
                        while is_running_beacon.load(std::sync::atomic::Ordering::Relaxed) {
                            let _ = beacon_socket.send_to(b"HIFI_BROADCASTER", "255.255.255.255:41234");
                            std::thread::sleep(std::time::Duration::from_millis(1000));
                        }
                    }
                });

                let mut target_ip = "127.0.0.1:41234".to_string();
                
                // Only use PIN as an IP if it actually looks like an IP address. 
                // Ignore the 6-digit WebRTC room PINs.
                if !pin.is_empty() && pin != "auto" && pin.contains('.') {
                    target_ip = pin.to_string();
                } else {
                    log::info!("Scanning for receivers...");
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
                        for sig_port in &[3001, 3000] {
                            if let Ok(mut stream) = std::net::TcpStream::connect(format!("127.0.0.1:{}", sig_port)) {
                                use std::io::{Write, Read};
                                let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                                let req = format!("GET /api/listeners HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", sig_port);
                                let _ = stream.write_all(req.as_bytes());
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
                                                    break;
                                                }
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
                    let s = std::net::UdpSocket::bind("0.0.0.0:41234").or_else(|_| std::net::UdpSocket::bind("0.0.0.0:0")).ok();
                    if let Some(ref sock) = s {
                        let _ = sock.set_broadcast(true);
                    }
                    s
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

                let sample_rate = default_config.sample_rate().0;
                let channels    = default_config.channels() as usize;
                
                // Opus strictly requires 48kHz, so we use ASRC only for Opus.
                // FLAC and raw PCM will use the bit-perfect native sample rate.
                let mut asrc = hifi_core::asrc::AsrcPllEngine::new(48000.0);
                asrc.set_ratio(sample_rate as f32, 48000.0);
                
                let mut config: cpal::StreamConfig = default_config.into();
                config.buffer_size = cpal::BufferSize::Default;

                let mut opus_accumulator = Vec::<f32>::with_capacity(4096 * 4);
                let opus_encoder = if format_str == "opus" {
                    hifi_core::codec::OpusEncoderWrapper::new(48000).ok()
                } else { None };
                
                let flac_encoder = if format_str == "flac" {
                    hifi_core::codec::FlacEncoderWrapper::new(sample_rate).ok()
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
                


                // Phase 1: PTP-Lite UDP Server removed.
                // The receiver now uses a jitter buffer to handle timing and drift without external clock sync.

                let format_str = format_str.clone();

                let key_bytes_static = if let Some(hex) = key_hex.as_ref() {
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

                                let normalized_target = build_receiver_tcp_candidates(&target_ip, 41234)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| format!("{}:41234", target_ip));
                let target_addr: std::net::SocketAddr = normalized_target.parse().unwrap();
                let dynamic_target_addrs = std::sync::Arc::new(std::sync::RwLock::new(vec![target_addr]));

                // ECDH Ephemeral Key Exchange
                let mut ecdh_public_key = [0u8; 32];
                let key_bytes = if let Some(static_kb) = key_bytes_static {
                    use x25519_dalek::{StaticSecret, PublicKey};
                    
                    let mut secret_bytes = [0u8; 32];
                    let _ = getrandom::getrandom(&mut secret_bytes);
                    let secret = StaticSecret::from(secret_bytes);
                    let public = PublicKey::from(&secret);
                    ecdh_public_key.copy_from_slice(public.as_bytes());
                    
                    let mut derived_key = None;
                    
                    if !use_udp {
                        if let Ok(mut stream_guard) = tcp_arc.lock() {
                            if let Some(ref mut stream) = *stream_guard {
                                use std::io::{Read, Write};
                                let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(2000)));
                                let mut init_pkt = vec![0xFF, 0x02];
                                init_pkt.extend_from_slice(&ecdh_public_key);
                                if stream.write_all(&init_pkt).is_ok() {
                                    let mut resp = [0u8; 34];
                                    if stream.read_exact(&mut resp).is_ok() && resp[0] == 0xFF && resp[1] == 0x03 {
                                        let mut peer_pub = [0u8; 32];
                                        peer_pub.copy_from_slice(&resp[2..34]);
                                        let shared = secret.diffie_hellman(&PublicKey::from(peer_pub));
                                        
                                        let mut final_key = [0u8; 32];
                                        for i in 0..32 {
                                            final_key[i] = shared.as_bytes()[i] ^ static_kb[i];
                                        }
                                        derived_key = Some(final_key);
                                        log::info!("ECDH TCP Handshake Complete");
                                    }
                                }
                            }
                        }
                    } else {
                        // UDP ECDH: Blast INIT packets with pubkey until we receive an INIT_ACK
                        if let Some(ref sock) = udp_socket {
                            let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(50)));
                            let mut init_pkt = vec![0xFF, 0x02];
                            init_pkt.extend_from_slice(&ecdh_public_key);
                            
                            let mut attempts = 0;
                            while attempts < 40 {
                                if let Ok(targets) = dynamic_target_addrs.read() {
                                    for current_target in targets.iter() {
                                        let _ = sock.send_to(&init_pkt, *current_target);
                                    }
                                }
                                let mut buf = [0u8; 1024];
                                if let Ok((size, _)) = sock.recv_from(&mut buf) {
                                    if size >= 34 && buf[0] == 0xFF && buf[1] == 0x03 {
                                        let mut peer_pub = [0u8; 32];
                                        peer_pub.copy_from_slice(&buf[2..34]);
                                        let shared = secret.diffie_hellman(&PublicKey::from(peer_pub));
                                        
                                        let mut final_key = [0u8; 32];
                                        for i in 0..32 {
                                            final_key[i] = shared.as_bytes()[i] ^ static_kb[i];
                                        }
                                        derived_key = Some(final_key);
                                        break;
                                    }
                                }
                                attempts += 1;
                            }
                        }
                    }
                    
                    derived_key.or(Some(static_kb))
                } else { None };

                // NTP UDP PING/PONG Server
                let udp_recv = udp_socket.as_ref().and_then(|s| s.try_clone().ok());
                let stop_recv = stop.clone();
                let dynamic_target_recv = dynamic_target_addrs.clone();
                if let Some(sock) = udp_recv {
                    std::thread::spawn(move || {
                        sock.set_read_timeout(Some(std::time::Duration::from_millis(100))).unwrap();
                        let mut buf = [0u8; 1024];
                        while stop_recv.load(std::sync::atomic::Ordering::Relaxed) {
                            if let Ok((size, src)) = sock.recv_from(&mut buf) {
                                if size >= 10 && buf[0] == 0xFF && buf[1] == 0 {
                                    // Update dynamic target IP to match the Android App that just pinged us!
                                    if let Ok(mut addr_guard) = dynamic_target_recv.write() {
                                        if !addr_guard.contains(&src) {
                                            log::info!("Dynamic Auto-Discovery: Added listener {}", src);
                                            addr_guard.push(src);
                                        }
                                    }

                                    let mut pong = [0u8; 32];
                                    pong[0] = 0xFF;
                                    pong[1] = 1;
                                    pong[8..16].copy_from_slice(&buf[8..16]);
                                    
                                    let t2 = hifi_core::dsp::get_time_us();
                                    pong[16..24].copy_from_slice(&t2.to_le_bytes());
                                    let t3 = hifi_core::dsp::get_time_us();
                                    pong[24..32].copy_from_slice(&t3.to_le_bytes());
                                    
                                    let _ = sock.send_to(&pong, src);
                                }
                            }
                        }
                    });
                }

                // Background listener poller to pick up newly connected Android receivers
                let stop_poller = stop.clone();
                let dynamic_target_poller = dynamic_target_addrs.clone();
                std::thread::spawn(move || {
                    while stop_poller.load(Ordering::Relaxed) {
                        for sig_port in &[3001, 3000] {
                            if let Ok(mut stream) = std::net::TcpStream::connect(format!("127.0.0.1:{}", sig_port)) {
                                use std::io::{Write, Read};
                                let req = format!("GET /api/listeners HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", sig_port);
                                let _ = stream.write_all(req.as_bytes());
                                let mut resp = String::new();
                                if stream.read_to_string(&mut resp).is_ok() {
                                    if let Some(json_start) = resp.find("\r\n\r\n") {
                                        let json_str = &resp[json_start + 4..];
                                        if let Ok(json) = serde_json::from_str::<serde_json::Value>(json_str) {
                                            if let Some(listeners) = json.get("listeners").and_then(|l| l.as_array()) {
                                                let mut new_addrs = Vec::new();
                                                for item in listeners {
                                                    if let Some(s) = item.as_str() {
                                                        let cand = if s.contains(':') { s.to_string() } else { format!("{}:41234", s) };
                                                        if let Ok(addr) = cand.parse::<std::net::SocketAddr>() {
                                                            new_addrs.push(addr);
                                                        }
                                                    }
                                                }
                                                if !new_addrs.is_empty() {
                                                    if let Ok(mut guard) = dynamic_target_poller.write() {
                                                        *guard = new_addrs;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(1500));
                    }
                });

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

                let stop_net = stop_flag.clone();
                let dynamic_target_send = dynamic_target_addrs.clone();

                std::thread::spawn(move || {
                    use std::io::Write;
                    while stop_net.load(Ordering::Relaxed) {
                        if let Ok(packet) = rx.recv_timeout(std::time::Duration::from_millis(100)) {
                                if use_udp {
                                    if let Some(ref sock) = udp_socket {
                                        let mut sent_any = false;
                                        if let Ok(targets) = dynamic_target_send.read() {
                                            for current_target in targets.iter() {
                                                let _ = sock.send_to(&packet, *current_target);
                                                sent_any = true;
                                            }
                                        }
                                        if !sent_any {
                                            let _ = sock.send_to(&packet, "255.255.255.255:41234");
                                        }
                                    } else {
                                        log::warn!("UDP socket missing while trying to send");
                                    }
                                } else {
                                    if let Ok(mut stream_guard) = tcp_arc.lock() {
                                        if let Some(ref mut stream) = *stream_guard {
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

                let stream = device.build_input_stream(
                    &config,
                {
                    let mut prev_payload1 = Vec::<u8>::new();
                    let mut prev_payload2 = Vec::<u8>::new();
                    
                    move |data: &[f32], _| {
                    if !stop.load(Ordering::Relaxed) { return; }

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
                        let frames_in = data.len() / channels.max(1);
                        let mut input_chunk = Vec::with_capacity(frames_in);
                        for i in 0..frames_in {
                            let l = data[i * channels];
                            let r = if channels > 1 { data[i * channels + 1] } else { l };
                            input_chunk.push((l, r));
                        }
                        
                        if format_flag == 5 {
                            // Opus requires 48kHz resampled chunk
                            let resampled = asrc.process_chunk(&input_chunk);
                            for (l, r) in resampled {
                                opus_accumulator.push(l);
                                opus_accumulator.push(r);
                            }
                        } else {
                            // FLAC passes native chunk perfectly
                            for (l, r) in input_chunk {
                                opus_accumulator.push(l);
                                opus_accumulator.push(r);
                            }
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
                                if format_flag == 5 { // Only Opus does FEC over UDP for now
                                    let mut flags = format_flag;
                                    if use_udp && !prev_payload1.is_empty() { flags |= 0x80; }
                                    if use_udp && !prev_payload2.is_empty() { flags |= 0x40; }
                                    
                                    let payload_bytes = encoded.len();
                                    let mut packet_size = 16 + 2 + payload_bytes;
                                    if flags & 0x80 != 0 { packet_size += 2 + prev_payload1.len(); }
                                    if flags & 0x40 != 0 { packet_size += 2 + prev_payload2.len(); }
                                    
                                    if packet_buf.len() < packet_size + 16 {
                                        packet_buf.resize(packet_size + 16, 0);
                                    }
                                    packet_buf[0] = flags;
                                    let sr = if format_flag == 5 { 48000 } else { sample_rate as u32 };
                                    packet_buf[1] = (sr & 0xFF) as u8;
                                    packet_buf[2] = ((sr >> 8) & 0xFF) as u8;
                                    packet_buf[3] = ((sr >> 16) & 0xFF) as u8;
                                    
                                    let sv = seq_clone.fetch_add(1, Ordering::Relaxed);
                                    packet_buf[4] = (sv & 0xFF) as u8;
                                    packet_buf[5] = ((sv >> 8) & 0xFF) as u8;
                                    packet_buf[6] = ((sv >> 16) & 0xFF) as u8;
                                    packet_buf[7] = ((sv >> 24) & 0xFF) as u8;
                                    let current_time_us = hifi_core::dsp::get_time_us();
                                    packet_buf[8..16].copy_from_slice(&current_time_us.to_le_bytes());
                                    
                                    packet_buf[16..16 + payload_bytes].copy_from_slice(&encoded);
                                    
                                    let mut current_offset = 16;
                                    packet_buf[current_offset..current_offset + 2].copy_from_slice(&(payload_bytes as u16).to_le_bytes());
                                    current_offset += 2;
                                    
                                    packet_buf[current_offset..current_offset + payload_bytes].copy_from_slice(&encoded);
                                    let primary_payload_offset = current_offset;
                                    current_offset += payload_bytes;
                                    
                                    if flags & 0x80 != 0 {
                                        let len = prev_payload1.len();
                                        packet_buf[current_offset..current_offset + 2].copy_from_slice(&(len as u16).to_le_bytes());
                                        current_offset += 2;
                                        
                                        packet_buf[current_offset..current_offset + len].copy_from_slice(&prev_payload1);
                                        let min_len = payload_bytes.min(len);
                                        for i in 0..min_len { packet_buf[current_offset + i] ^= packet_buf[primary_payload_offset + i]; }
                                        current_offset += len;
                                    }
                                    if flags & 0x40 != 0 {
                                        let len = prev_payload2.len();
                                        packet_buf[current_offset..current_offset + 2].copy_from_slice(&(len as u16).to_le_bytes());
                                        current_offset += 2;
                                        
                                        packet_buf[current_offset..current_offset + len].copy_from_slice(&prev_payload2);
                                        let min_len = payload_bytes.min(len);
                                        for i in 0..min_len { packet_buf[current_offset + i] ^= packet_buf[primary_payload_offset + i]; }
                                        current_offset += len;
                                    }
                                    
                                    prev_payload2 = std::mem::take(&mut prev_payload1);
                                    prev_payload1 = encoded;
                                    
                                    let mut final_size = current_offset;
                                    if let Some(c) = &cipher {
                                        let aad = &packet_buf[0..8];
                                        let pt = &packet_buf[8..packet_size];
                                        let sv_u64 = sv as u64;
                                        let mut nbuf = [0u8; 12];
                                        nbuf[0..8].copy_from_slice(&sv_u64.to_le_bytes());
                                        let nonce = Nonce::from(nbuf);
                                        if let Ok(ct) = c.encrypt(&nonce, Payload { msg: pt, aad }) {
                                            packet_buf[8..8+ct.len()].copy_from_slice(&ct);
                                            final_size = 8 + ct.len();
                                        }
                                    }
                                    
                                    let mut final_packet = Vec::with_capacity(4 + final_size);
                                    if !use_udp {
                                        final_packet.extend_from_slice(&(final_size as u32).to_le_bytes());
                                    }
                                    final_packet.extend_from_slice(&packet_buf[..final_size]);
                                    
                                    let _ = tx_clone.try_send(final_packet);
                                } else {
                                    // FLAC or other compressed formats over TCP
                                    let flags = format_flag;
                                    let payload_bytes = encoded.len();
                                    let packet_size = 16 + payload_bytes;
                                    
                                    if packet_buf.len() < packet_size + 16 {
                                        packet_buf.resize(packet_size + 16, 0);
                                    }
                                    packet_buf[0] = flags;
                                    let sr = if format_flag == 5 { 48000 } else { sample_rate as u32 };
                                    packet_buf[1] = (sr & 0xFF) as u8;
                                    packet_buf[2] = ((sr >> 8) & 0xFF) as u8;
                                    packet_buf[3] = ((sr >> 16) & 0xFF) as u8;
                                    
                                    let sv = seq_clone.fetch_add(1, Ordering::Relaxed);
                                    packet_buf[4] = (sv & 0xFF) as u8;
                                    packet_buf[5] = ((sv >> 8) & 0xFF) as u8;
                                    packet_buf[6] = ((sv >> 16) & 0xFF) as u8;
                                    packet_buf[7] = ((sv >> 24) & 0xFF) as u8;
                                    let current_time_us = hifi_core::dsp::get_time_us();
                                    packet_buf[8..16].copy_from_slice(&current_time_us.to_le_bytes());
                                    
                                    packet_buf[16..16 + payload_bytes].copy_from_slice(&encoded);
                                    
                                    let mut final_size = 16 + payload_bytes;
                                    if let Some(c) = &cipher {
                                        let aad = &packet_buf[0..8];
                                        let pt = &packet_buf[8..packet_size];
                                        let sv_u64 = sv as u64;
                                        let mut nbuf = [0u8; 12];
                                        nbuf[0..8].copy_from_slice(&sv_u64.to_le_bytes());
                                        let nonce = Nonce::from(nbuf);
                                        if let Ok(ct) = c.encrypt(&nonce, Payload { msg: pt, aad }) {
                                            packet_buf[8..8+ct.len()].copy_from_slice(&ct);
                                            final_size = 8 + ct.len();
                                        }
                                    }
                                    
                                    let mut final_packet = Vec::with_capacity(4 + final_size);
                                    if !use_udp {
                                        final_packet.extend_from_slice(&(final_size as u32).to_le_bytes());
                                    }
                                    final_packet.extend_from_slice(&packet_buf[..final_size]);
                                    
                                    let _ = tx_clone.try_send(final_packet);
                                }
                            }

                        }
                        return;
                    }

                    let total_frames = data.len() / channels.max(1);
                    // For TCP, we can use larger chunk sizes since we don't worry about MTU fragmentation
                    // 480 frames ≈ 10ms at 48kHz. Reduces packet rate over WiFi compared to 128 frames.
                    let mut chunk_size = 480;
                    if use_udp {
                        // UDP MTU is ~1400 bytes. 
                        // With 2 FEC parities, worst case payload multiplier is 3.
                        // 16 (header) + 3 * (chunk_size * 2 * bytes_per_sample) + 16 (MAC) <= 1400
                        // chunk_size * bytes_per_sample <= 228
                        chunk_size = 228 / bytes_per_sample.max(1);
                    }
                    
                    let header_size = 16;
                    
                    for chunk_idx in 0..(total_frames + chunk_size - 1) / chunk_size {
                        let start_frame = chunk_idx * chunk_size;
                        let frames = (total_frames - start_frame).min(chunk_size);
                        let process_data = &data[start_frame * channels..(start_frame + frames) * channels];
                        
                        let payload_bytes = frames * 2 * bytes_per_sample; // stereo
                        
                        let mut flags = format_flag;
                        if use_udp && !prev_payload1.is_empty() { flags |= 0x80; }
                        if use_udp && !prev_payload2.is_empty() { flags |= 0x40; }
                        
                        let mut packet_size = header_size + payload_bytes;
                        if flags & 0x80 != 0 { packet_size += payload_bytes; }
                        if flags & 0x40 != 0 { packet_size += payload_bytes; }
                    
                    if packet_buf.len() < packet_size + 16 { // +16 for potential MAC
                        packet_buf.resize(packet_size + 16, 0);
                    }
                    
                    packet_buf[0] = flags;
                    let sr = sample_rate;
                    packet_buf[1] = (sr & 0xFF) as u8;
                    packet_buf[2] = ((sr >> 8) & 0xFF) as u8;
                    packet_buf[3] = ((sr >> 16) & 0xFF) as u8;
                    
                    let sv = seq_clone.fetch_add(1, Ordering::Relaxed);
                    packet_buf[4] = (sv & 0xFF) as u8;
                    packet_buf[5] = ((sv >> 8) & 0xFF) as u8;
                    packet_buf[6] = ((sv >> 16) & 0xFF) as u8;
                    packet_buf[7] = ((sv >> 24) & 0xFF) as u8;
                    
                    // PTS (Presentation Timestamps) removed in Phase 1
                    // Receiver now uses a jitter buffer, so we just pad the PTS bytes with 0
                    let current_time_us = hifi_core::dsp::get_time_us();
                                    packet_buf[8..16].copy_from_slice(&current_time_us.to_le_bytes());
                    
                    // Write primary payload
                    let primary_start = header_size;
                    let primary_end = primary_start + payload_bytes;
                    let primary_slice = &mut packet_buf[primary_start..primary_end];
                    
                    // Convert and pack data
                    for i in 0..frames {
                        let l = process_data[i * channels];
                        let r = if channels > 1 { process_data[i * channels + 1] } else { l };
                        
                        match format_flag {
                            3 => { // Float64
                                let lb = (l as f64).to_le_bytes();
                                let rb = (r as f64).to_le_bytes();
                                primary_slice[i * 16..i * 16 + 8].copy_from_slice(&lb);
                                primary_slice[i * 16 + 8..i * 16 + 16].copy_from_slice(&rb);
                            },
                            4 => { // Int24 + TPDF (Pre-computed)
                                let dither_l = tpdf_table[dither_idx & 0xFFFF];
                                let dither_r = tpdf_table[(dither_idx + 1) & 0xFFFF];
                                dither_idx = dither_idx.wrapping_add(2);
                                
                                let l_i = ((l * 8388607.0) + dither_l).clamp(-8388608.0, 8388607.0).round() as i32;
                                let r_i = ((r * 8388607.0) + dither_r).clamp(-8388608.0, 8388607.0).round() as i32;
                                let lb = l_i.to_le_bytes();
                                let rb = r_i.to_le_bytes();
                                primary_slice[i * 6] = lb[0]; primary_slice[i * 6 + 1] = lb[1]; primary_slice[i * 6 + 2] = lb[2];
                                primary_slice[i * 6 + 3] = rb[0]; primary_slice[i * 6 + 4] = rb[1]; primary_slice[i * 6 + 5] = rb[2];
                            },
                            0 => { // Int16 + TPDF (Pre-computed)
                                let dither_l = tpdf_table[dither_idx & 0xFFFF];
                                let dither_r = tpdf_table[(dither_idx + 1) & 0xFFFF];
                                dither_idx = dither_idx.wrapping_add(2);

                                let l_i = (l.clamp(-1.0, 1.0) as f64 * 32767.0 + dither_l as f64).round() as i16;
                                let r_i = (r.clamp(-1.0, 1.0) as f64 * 32767.0 + dither_r as f64).round() as i16;
                                let lb = l_i.to_le_bytes();
                                let rb = r_i.to_le_bytes();
                                primary_slice[i * 4..i * 4 + 2].copy_from_slice(&lb);
                                primary_slice[i * 4 + 2..i * 4 + 4].copy_from_slice(&rb);
                            },
                            2 => { // Int32
                                let l_i = (l.clamp(-1.0, 1.0) * 2147483647.0).round() as i32;
                                let r_i = (r.clamp(-1.0, 1.0) * 2147483647.0).round() as i32;
                                let lb = l_i.to_le_bytes();
                                let rb = r_i.to_le_bytes();
                                primary_slice[i * 8..i * 8 + 4].copy_from_slice(&lb);
                                primary_slice[i * 8 + 4..i * 8 + 8].copy_from_slice(&rb);
                            },
                            _ => { // Float32
                                let lb = l.to_le_bytes();
                                let rb = r.to_le_bytes();
                                primary_slice[i * 8..i * 8 + 4].copy_from_slice(&lb);
                                primary_slice[i * 8 + 4..i * 8 + 8].copy_from_slice(&rb);
                            }
                        }
                    }
                    
                    let mut current_offset = primary_end;
                    if flags & 0x80 != 0 {
                        let min_len = payload_bytes.min(prev_payload1.len());
                        packet_buf[current_offset..current_offset + min_len].copy_from_slice(&prev_payload1[..min_len]);
                        for i in 0..min_len { packet_buf[current_offset + i] ^= packet_buf[primary_start + i]; }
                        current_offset += payload_bytes; // Advance by exactly payload_bytes to ensure alignment
                    }
                    if flags & 0x40 != 0 {
                        let min_len = payload_bytes.min(prev_payload2.len());
                        packet_buf[current_offset..current_offset + min_len].copy_from_slice(&prev_payload2[..min_len]);
                        for i in 0..min_len { packet_buf[current_offset + i] ^= packet_buf[primary_start + i]; }
                        current_offset += payload_bytes; // Advance by exactly payload_bytes to ensure alignment
                    }
                    
                    prev_payload2 = std::mem::take(&mut prev_payload1);
                    prev_payload1 = packet_buf[primary_start..primary_end].to_vec();
                    
                    let mut final_size = current_offset;
                    
                    // Phase 7 E2EE Encryption
                    if let Some(c) = &cipher {
                        let aad = &packet_buf[0..8];
                        let pt = &packet_buf[8..final_size];
                        
                        let sv = sv as u64;
                        let mut nbuf = [0u8; 12];
                        nbuf[0..8].copy_from_slice(&sv.to_le_bytes());
                        let nonce = Nonce::from(nbuf);
                        
                        if let Ok(ct) = c.encrypt(&nonce, Payload { msg: pt, aad }) {
                            packet_buf[8..8+ct.len()].copy_from_slice(&ct);
                            final_size = 8 + ct.len();
                        }
                    }

                    // Prefix packet with its 4-byte length if TCP
                    let mut final_packet = Vec::with_capacity(4 + final_size);
                    if !use_udp {
                        final_packet.extend_from_slice(&(final_size as u32).to_le_bytes());
                    }
                    final_packet.extend_from_slice(&packet_buf[..final_size]);
                    
                    if tx_clone.try_send(final_packet).is_err() {
                        // Queue full, drop packet
                    }
                    
                    } // end chunk loop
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
            }
        }
        });

        Ok(format!("WASAPI bit-perfect loopback started for PIN {}", pin))
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = pin;
        Ok("Native audio bypass not supported on mobile".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::build_receiver_tcp_candidates;

    #[test]
    fn builds_candidate_ports_for_android_receiver() {
        let candidates = build_receiver_tcp_candidates("192.168.1.50", 41234);
        assert_eq!(candidates.first().unwrap(), "192.168.1.50:41234");
        assert!(candidates.contains(&"192.168.1.50:41235".to_string()));
        assert!(candidates.contains(&"192.168.1.50:42000".to_string()));
    }
}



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
                    dsp::decode_and_push(primary_payload, format, &ring_clone, None, None, false);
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
            toggle_hud_mode, 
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
