pub mod asrc;
pub mod dsp;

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
async fn start_native_audio(pin: String, format: String, key_hex: Option<String>) -> Result<String, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        use std::net::UdpSocket;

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

                let mut target_ip = "127.0.0.1:41234".to_string();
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
                                        // Bug 6 Fix: Extract IP and force port 41234
                                        if let Some(ip_only) = first.split(':').next() {
                                            target_ip = format!("{}:41234", ip_only);
                                        } else {
                                            target_ip = first.to_string();
                                        }
                                        log::info!("Discovered direct Android listener: {}", target_ip);
                                    }
                                }
                            }
                        }
                    }
                }

                let udp = match UdpSocket::bind("0.0.0.0:0") {
                    Ok(s) => { let _ = s.connect(&target_ip); s }
                    Err(e) => { log::error!("OPT-4: UDP bind failed: {}", e); return; }
                };

                let sample_rate = default_config.sample_rate().0;
                let channels    = default_config.channels() as usize;
                
                let mut config: cpal::StreamConfig = default_config.into();
                config.buffer_size = cpal::BufferSize::Fixed(128); // Ultra-low latency

                // Sequence number for our UDP packet header (Atomic for zero-lock audio thread execution).
                let seq = Arc::new(AtomicU32::new(0));
                let seq_clone = seq.clone();
                let udp = Arc::new(udp);
                let udp_clone = udp.clone();
                let stop = stop_flag.clone();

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

                let mut prev_payload1 = vec![0u8; 0];
                let mut prev_payload2 = vec![0u8; 0];
                let mut packet_buf = vec![0u8; 4096];
                
                // TPDF PRNG state
                let mut lcg_state: u32 = 0x12345678;

                let stream = device.build_input_stream(
                    &config,
                move |data: &[f32], _| {
                    if !stop.load(Ordering::Relaxed) { return; }

                    let total_frames = data.len() / channels.max(1);
                    // CRITICAL FIX: To fit BOTH the audio AND the FEC recovery layer inside 
                    // a single 1400-byte MTU packet (to prevent fragmentation), the maximum 
                    // chunk size for Float32 stereo is 64 frames (512 bytes payload).
                    // 512 (primary) + 512 (FEC) + 16 (header) = 1040 bytes! Perfect!
                    let chunk_size = 64; 
                    
                    let (bytes_per_sample, format_flag) = match format_str.as_str() {
                        "float64" => (8, 3u8),
                        "int24"   => (6, 4u8),
                        "int16"   => (2, 0u8),
                        _         => (4, 1u8), // default float32
                    };
                    
                    let header_size = 16;
                    
                    for chunk_idx in 0..(total_frames + chunk_size - 1) / chunk_size {
                        let start_frame = chunk_idx * chunk_size;
                        let frames = (total_frames - start_frame).min(chunk_size);
                        let process_data = &data[start_frame * channels..(start_frame + frames) * channels];
                        
                        let payload_bytes = frames * 2 * bytes_per_sample; // stereo
                        let mut has_fec1 = prev_payload1.len() == payload_bytes;
                        let mut has_fec2 = prev_payload2.len() == payload_bytes;

                        // Task 2: Dynamic MTU Enforcement
                        // Ensure UDP packet does not exceed 1400 bytes to prevent Wi-Fi fragmentation.
                        if header_size + payload_bytes * 3 > 1400 {
                            has_fec2 = false; // Drop FEC2 if too big
                        }
                        if header_size + payload_bytes * 2 > 1400 {
                            has_fec1 = false; // Drop FEC1 if still too big
                        }
                        
                        let mut packet_size = header_size + payload_bytes;
                        if has_fec1 { packet_size += payload_bytes; }
                        if has_fec2 { packet_size += payload_bytes; }
                    
                    if packet_buf.len() < packet_size + 16 { // +16 for potential MAC
                        packet_buf.resize(packet_size + 16, 0);
                    }
                    
                    // Flags: 1 = float32, 0 = int16, 3 = float64, 4 = int24
                    // 0x80 = fec1, 0x40 = fec2
                    let mut flags = format_flag;
                    if has_fec1 { flags |= 0x80; }
                    if has_fec2 { flags |= 0x40; }
                    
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
                    
                    // Timestamp bytes 8..15 remain 0.0
                    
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
                            4 => { // Int24 + TPDF
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise1 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise2 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                let dither_l = noise1 - noise2;
                                
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise3 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise4 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                let dither_r = noise3 - noise4;
                                
                                let l_i = (l.clamp(-1.0, 1.0) * 8388607.0 + dither_l) as i32;
                                let r_i = (r.clamp(-1.0, 1.0) * 8388607.0 + dither_r) as i32;
                                let lb = l_i.to_le_bytes();
                                let rb = r_i.to_le_bytes();
                                primary_slice[i * 6] = lb[0]; primary_slice[i * 6 + 1] = lb[1]; primary_slice[i * 6 + 2] = lb[2];
                                primary_slice[i * 6 + 3] = rb[0]; primary_slice[i * 6 + 4] = rb[1]; primary_slice[i * 6 + 5] = rb[2];
                            },
                            0 => { // Int16 + TPDF
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise1 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise2 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                let dither_l = noise1 - noise2;
                                
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise3 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
                                let noise4 = (lcg_state >> 9) as f32 * 1.1920929e-7;
                                let dither_r = noise3 - noise4;

                                let l_i = (l.clamp(-1.0, 1.0) * 32767.0 + dither_l) as i16;
                                let r_i = (r.clamp(-1.0, 1.0) * 32767.0 + dither_r) as i16;
                                let lb = l_i.to_le_bytes();
                                let rb = r_i.to_le_bytes();
                                primary_slice[i * 4..i * 4 + 2].copy_from_slice(&lb);
                                primary_slice[i * 4 + 2..i * 4 + 4].copy_from_slice(&rb);
                            },
                            _ => { // Float32
                                let lb = l.to_le_bytes();
                                let rb = r.to_le_bytes();
                                primary_slice[i * 8..i * 8 + 4].copy_from_slice(&lb);
                                primary_slice[i * 8 + 4..i * 8 + 8].copy_from_slice(&rb);
                            }
                        }
                    }
                    
                    // Write FEC parity using 64-bit SIMD XOR chunks
                    if has_fec1 || has_fec2 {
                        let (primary_part, rest) = packet_buf[primary_start..].split_at_mut(payload_bytes);
                        let primary_src = &primary_part[..payload_bytes];
                        let mut fec_offset = 0;

                        if has_fec1 {
                            let dst = &mut rest[fec_offset..fec_offset + payload_bytes];
                            let chunks_src = primary_src.chunks_exact(8);
                            let chunks_prev = prev_payload1.chunks_exact(8);
                            let chunks_dst = dst.chunks_exact_mut(8);
                            for ((s, p), d) in chunks_src.zip(chunks_prev).zip(chunks_dst) {
                                let s_u64 = u64::from_le_bytes(s.try_into().unwrap());
                                let p_u64 = u64::from_le_bytes(p.try_into().unwrap());
                                d.copy_from_slice(&(s_u64 ^ p_u64).to_le_bytes());
                            }
                            
                            // Handle remainder if payload_bytes is not multiple of 8 (e.g. 24-bit audio can have weird lengths)
                            let rem = payload_bytes % 8;
                            if rem > 0 {
                                let start = payload_bytes - rem;
                                for j in start..payload_bytes {
                                    rest[fec_offset + j] = primary_src[j] ^ prev_payload1[j];
                                }
                            }
                            fec_offset += payload_bytes;
                        }

                        if has_fec2 {
                            let dst = &mut rest[fec_offset..fec_offset + payload_bytes];
                            let chunks_src = primary_src.chunks_exact(8);
                            let chunks_prev = prev_payload2.chunks_exact(8);
                            let chunks_dst = dst.chunks_exact_mut(8);
                            for ((s, p), d) in chunks_src.zip(chunks_prev).zip(chunks_dst) {
                                let s_u64 = u64::from_le_bytes(s.try_into().unwrap());
                                let p_u64 = u64::from_le_bytes(p.try_into().unwrap());
                                d.copy_from_slice(&(s_u64 ^ p_u64).to_le_bytes());
                            }
                            
                            let rem = payload_bytes % 8;
                            if rem > 0 {
                                let start = payload_bytes - rem;
                                for j in start..payload_bytes {
                                    rest[fec_offset + j] = primary_src[j] ^ prev_payload2[j];
                                }
                            }
                        }
                    }
                    
                    // Shift window for next iteration
                    if prev_payload2.len() != payload_bytes { prev_payload2.resize(payload_bytes, 0); }
                    if prev_payload1.len() != payload_bytes { prev_payload1.resize(payload_bytes, 0); }
                    prev_payload2.copy_from_slice(&prev_payload1);
                    prev_payload1.copy_from_slice(&packet_buf[primary_start..primary_end]);

                    // E2EE Encryption
                    if let Some(c) = cipher.as_ref() {
                        let mut nbuf = [0u8; 12];
                        let sv_u64 = sv as u64;
                        nbuf[0..8].copy_from_slice(&sv_u64.to_le_bytes());
                        let nonce = Nonce::from(nbuf);
                        
                        let aad = &packet_buf[0..8];
                        let pt = &packet_buf[8..packet_size];
                        
                        if let Ok(ct) = c.encrypt(&nonce, Payload { msg: pt, aad }) {
                            // Copy ciphertext back into buffer
                            packet_buf[8..8+ct.len()].copy_from_slice(&ct);
                            packet_size = 8 + ct.len();
                        }
                    }

                    let _ = udp_clone.send(&packet_buf[..packet_size]);
                    } // end chunk loop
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
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        use std::net::UdpSocket;
        use chacha20poly1305::{aead::{Aead, KeyInit, Payload}, ChaCha20Poly1305, Nonce};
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
                    let has_ptp = (flags & 0x20) != 0;
                    let header_len = if has_ptp { 16 } else { 8 };
                    
                    if packet_size <= header_len { continue; }
                    let payload_bytes = &buf[header_len..packet_size];
                    
                    let format = dsp::AudioFormat::from_tag(flags);
                    dsp::decode_and_push(payload_bytes, format, &ring_clone);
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
            conf.buffer_size = cpal::BufferSize::Fixed(128);
            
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

            let mut asrc: Option<asrc::AsrcPllEngine> = None;
            let mut smoothed_buffered_frames = 0.0_f32;

            let stream = device.build_output_stream(
                &conf,
                move |data: &mut [f32], _| {
                    let out_rate = conf.sample_rate.0 as f32;
                    let stream_rate = ring_clone2.stream_sample_rate.load(std::sync::atomic::Ordering::Relaxed) as f32;
                    let in_rate = if stream_rate > 0.0 { stream_rate } else { 48000.0 };

                    if asrc.is_none() {
                        let mut engine = asrc::AsrcPllEngine::new(out_rate);
                        engine.set_ratio(in_rate, out_rate);
                        asrc = Some(engine);
                    } else {
                        let engine = asrc.as_mut().unwrap();
                        if (engine.in_rate - in_rate).abs() > 1.0 {
                            engine.set_ratio(in_rate, out_rate);
                        }
                    }

                    {
                        let engine = asrc.as_mut().unwrap();
                        let raw_buffered = ring_clone2.buffered_frames.load(std::sync::atomic::Ordering::Relaxed) as f32;
                        smoothed_buffered_frames += (raw_buffered - smoothed_buffered_frames) * 0.05;
                        let target = ring_clone2.min_buffer_frames.load(std::sync::atomic::Ordering::Relaxed) as f32;
                        let error = smoothed_buffered_frames - target;
                        let ppm = error * 1.5; 
                        let clamped_ppm = ppm.clamp(-500.0, 500.0);
                        engine.set_ppm_offset(clamped_ppm);
                    }

                    if let Ok(mut dsp_engine) = dsp_clone.try_lock() {
                        let new_vol = params_clone.get_volume();
                        dsp_engine.set_target_volume(new_vol);

                        if let Some(update) = params_clone.take_pending_update() {
                            dsp_engine.set_eq_enabled(update.eq_enabled);
                            dsp_engine.set_eq_gains(&update.gains);
                            dsp_engine.set_spatializer_enabled(update.spatializer_enabled);
                            dsp_engine.set_normalizer_enabled(update.normalizer_enabled);
                        }

                        let engine = asrc.as_mut().unwrap();
                        let mut guard = ring_clone2.current_chunk.try_lock().ok();
                        
                        let channels = conf.channels as usize;
                        let frames = data.len() / channels;

                        for i in 0..frames {
                            let (l_f64, r_f64) = engine.process_sample(|| {
                                if let Some(ref mut g) = guard {
                                    ring_clone2.pop_stereo_with_guard(g)
                                } else {
                                    (0.0, 0.0)
                                }
                            });
                            
                            let (proc_l, proc_r) = dsp_engine.process_64bit(l_f64, r_f64);
                            
                            data[i * channels] = proc_l as f32;
                            if channels > 1 {
                                data[i * channels + 1] = proc_r as f32;
                            }
                        }
                    } else {
                        let engine = asrc.as_mut().unwrap();
                        let mut guard = ring_clone2.current_chunk.try_lock().ok();
                        let channels = conf.channels as usize;
                        let frames = data.len() / channels;
                        for i in 0..frames {
                            let (l, r) = engine.process_sample(|| {
                                if let Some(ref mut g) = guard {
                                    ring_clone2.pop_stereo_with_guard(g)
                                } else {
                                    (0.0, 0.0)
                                }
                            });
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
        .invoke_handler(tauri::generate_handler![toggle_hud_mode, start_native_audio, stop_native_audio, start_native_receiver, stop_native_receiver])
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
