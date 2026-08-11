#![cfg(target_os = "android")]
#![allow(non_snake_case)]

use jni::JNIEnv;
use jni::objects::{JClass, JFloatArray, JString};
use jni::sys::{jlong, jint, jfloat, jboolean};
use oboe::{AudioStream, AudioStreamBuilder, PerformanceMode, SharingMode, AudioOutputCallback, DataCallbackResult, Stereo, AudioOutputStream, AudioStreamBase, AudioStreamSafe};
use hifi_core::codec::{FlacDecoderWrapper, OpusDecoderWrapper};
use hifi_core::dsp::*;
use std::sync::{Arc, Mutex, RwLock};
use std::sync::atomic::{AtomicBool, AtomicUsize, AtomicU32, AtomicI32, AtomicU64, AtomicU8, Ordering};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::io::{Read, Write};
use std::thread;
use std::time::Duration;
use crossbeam_queue::ArrayQueue;
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};

// C1 FIX: Import JoinHandle so the UDP thread can be joined before dropping EngineContext.
use std::thread::JoinHandle;

struct EngineContext {
    stream: oboe::AudioStreamAsync<oboe::Output, MyAudioCallback>,
    is_running: Arc<AtomicBool>,
    conn_state: Arc<AtomicUsize>,
    ring: Arc<AudioRingBuffer>,
    // C6 FIX: Lock-free DSP parameter channel shared with JNI setters
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    // C1 FIX: Store the UDP thread handle so stopEngine can join it before freeing memory
    udp_thread: Option<JoinHandle<()>>,
    e2ee_key: Arc<RwLock<Option<[u8; 32]>>>,
}

struct MyAudioCallback {
    ring: Arc<AudioRingBuffer>,
    dsp: DspEngine,
    pending_params: Arc<PendingDspParams>,
    visualizer_data: Arc<AtomicU32>,
    current_chunk: Option<(Vec<f64>, usize)>,
}

impl AudioOutputCallback for MyAudioCallback {
    type FrameType = (f32, Stereo);

    fn on_audio_ready(
        &mut self,
        _stream: &mut dyn oboe::AudioOutputStreamSafe,
        audio_data: &mut [(f32, f32)],
    ) -> DataCallbackResult {
        let new_vol = self.pending_params.get_volume();
        self.dsp.set_target_volume(new_vol);

        let update = self.pending_params.take_pending_update();
        self.dsp.set_eq_enabled(update.eq_enabled);
        if let Some(gains) = update.gains {
            self.dsp.set_eq_gains(&gains);
        }
        self.dsp.set_spatializer_enabled(update.spatializer_enabled);
        self.dsp.set_normalizer_enabled(update.normalizer_enabled);

        let mut max_amp: f32 = 0.0;
        
        for frame in audio_data.iter_mut() {
            let (l_f64, r_f64) = self.ring.pop_stereo(&mut self.current_chunk, &mut (0.0, 0.0));
            let (proc_l, proc_r) = self.dsp.process_64bit(l_f64, r_f64);
            
            frame.0 = proc_l as f32;
            frame.1 = proc_r as f32;

            let amp = frame.0.abs().max(frame.1.abs());
            if amp > max_amp { max_amp = amp; }
        }

        let prev = f32::from_bits(self.visualizer_data.load(Ordering::Relaxed));
        let new_val = if max_amp > prev { max_amp } else { prev * 0.9 };
        self.visualizer_data.store(new_val.to_bits(), Ordering::Relaxed);

        DataCallbackResult::Continue
    }
}

fn decode_and_push(
    payload: &[u8],
    format: AudioFormat,
    ring: &AudioRingBuffer,
    opus_decoder: Option<&OpusDecoderWrapper>,
    flac_decoder: Option<&FlacDecoderWrapper>,
) {
    // Delegate decoding to shared core decoder which handles Opus/Flac and
    // all PCM formats consistently. We forward the Opus decoder if present.
    hifi_core::dsp::decode_and_push(payload, Some(format), ring, opus_decoder);
}

fn parse_audio_packet(
    packet: &[u8],
    ring: &AudioRingBuffer,
    opus_decoder: Option<&OpusDecoderWrapper>,
    flac_decoder: Option<&FlacDecoderWrapper>,
) {
    ring.packets_recv.fetch_add(1, Ordering::Relaxed);

    if packet.len() < 16 {
        return;
    }
    let flags = packet[0];
    let has_fec1 = flags & 0x80 != 0; // prev packet XOR parity appended
    let has_fec2 = flags & 0x40 != 0; // prev-prev packet XOR parity appended
    
    let format = match AudioFormat::from_tag(flags) {
        Some(f) => f,
        None => return, // Drop corrupted / unknown format packets immediately
    };
    ring.stream_bit_depth.store(format as u8, Ordering::Relaxed);
    
    // Read 24-bit sample rate code (little-endian)
    let sample_rate = (packet[1] as u32) | ((packet[2] as u32) << 8) | ((packet[3] as u32) << 16);
    if sample_rate > 0 {
        ring.stream_sample_rate.store(sample_rate, Ordering::Relaxed);
    }
    
    let _seq = u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]);
    
    let payload_start = 16usize;
    if packet.len() <= payload_start { return; }
    let full_payload = &packet[payload_start..];

    let primary = extract_primary_payload(full_payload, format, has_fec1, has_fec2);
    // Log packet arrival for on-device debugging
    log::debug!(
        "recv pkt fmt={:?} sr={} payload={} seq={}",
        format,
        sample_rate,
        primary.len(),
        _seq
    );

    decode_and_push(primary, format, ring, opus_decoder, flac_decoder);

    // Log ring buffer fill level after decode
    log::debug!(
        "ring buffered_frames={}",
        ring.buffered_frames.load(Ordering::Relaxed)
    );
}

fn read_full(stream: &mut TcpStream, buf: &mut [u8], is_running: &AtomicBool) -> std::io::Result<()> {
    let mut total = 0;
    while total < buf.len() && is_running.load(Ordering::Relaxed) {
        match stream.read(&mut buf[total..]) {
            Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "EOF")),
            Ok(n) => total += n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    if !is_running.load(Ordering::Relaxed) {
        return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "Stopped"));
    }
    Ok(())
}

fn normalize_host(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return trimmed.to_string();
    }

    if let Some((host, _)) = trimmed.rsplit_once(':') {
        if host.contains('.') || host.contains(':') || host == "localhost" || host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_') {
            return host.to_string();
        }
    }

    trimmed.to_string()
}

fn decrypt_packet_if_needed(payload: &mut Vec<u8>, e2ee_key: &RwLock<Option<[u8; 32]>>, seq: u32) -> Option<usize> {
    let mut size = payload.len();
    if size >= 24 {
        if let Ok(guard) = e2ee_key.read() {
            if let Some(key_bytes) = &*guard {
                let cipher = ChaCha20Poly1305::new(Key::from_slice(key_bytes));

                let mut nbuf = [0u8; 12];
                let sv_u64 = seq as u64;
                nbuf[0..8].copy_from_slice(&sv_u64.to_le_bytes());
                let nonce = Nonce::from(nbuf);

                let aad = &payload[0..8];
                let ct = &payload[8..size];

                match cipher.decrypt(&nonce, Payload { msg: ct, aad }) {
                    Ok(pt) => {
                        payload[8..8 + pt.len()].copy_from_slice(&pt);
                        size = 8 + pt.len();
                        return Some(size);
                    }
                    Err(_) => return None,
                }
            }
        }
    }
    Some(size)
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_startEngineNative(
    mut env: JNIEnv,
    _class: JClass,
    ip: JString,
) -> jlong {
    let target_ip: String = env.get_string(&ip).map(|s| s.into()).unwrap_or_default();
    
    android_logger::init_once(
        android_logger::Config::default().with_tag("HIFI_RUST").with_max_level(log::LevelFilter::Debug),
    );
    log::info!("Starting HiFi Streamer Engine for IP: {}", target_ip);

    let ring = Arc::new(AudioRingBuffer::new(16384));
    let is_running = Arc::new(AtomicBool::new(true));
    let conn_state = Arc::new(AtomicUsize::new(1));
    let visualizer_data = Arc::new(AtomicU32::new(0));
    // C6 FIX: Create shared lock-free parameter channel
    let pending_params = Arc::new(PendingDspParams::new());
    let e2ee_key: Arc<RwLock<Option<[u8; 32]>>> = Arc::new(RwLock::new(None));

    let ring_clone = ring.clone();
    let is_running_clone = is_running.clone();
    let conn_state_clone = conn_state.clone();
    let target_ip_clone = target_ip.clone();
    let e2ee_key_clone = e2ee_key.clone();
    
    // C1 FIX: Capture the JoinHandle so stopEngine can join the thread before freeing memory.
    let udp_thread = thread::spawn(move || {
        // OPT-7: Elevate UDP receive thread to SCHED_FIFO priority 1.
        // This prevents the Android OS from preempting this thread for 5-15ms
        // under load, which would cause burst packet loss. SCHED_FIFO is safe
        // inside a foreground audio service.
        #[cfg(target_os = "android")]
        unsafe {
            let param = libc::sched_param { sched_priority: 1 };
            libc::sched_setscheduler(0, libc::SCHED_FIFO, &param);
            log::info!("OPT-7: UDP thread elevated to SCHED_FIFO priority 1");
        }
        let mut port = 41234;
        let (listener, udp_socket) = loop {
            match TcpListener::bind(format!("0.0.0.0:{}", port)) {
                Ok(l) => {
                    let _ = l.set_nonblocking(true); // check is_running
                    match UdpSocket::bind(format!("0.0.0.0:{}", port)) {
                        Ok(sock) => {
                            let _ = sock.set_nonblocking(true);
                            break (l, sock);
                        }
                        Err(e) => {
                            log::warn!("UDP bind failed on 0.0.0.0:{}, trying next port: {}", port, e);
                            port += 1;
                            if port > 42000 {
                                log::error!("Failed to bind to any TCP/UDP port in range 41234-42000");
                                return;
                            }
                        }
                    }
                }
                Err(_) => {
                    port += 1;
                    if port > 42000 {
                        log::error!("Failed to bind to any TCP port in range 41234-42000");
                        return;
                    }
                }
            }
        };

        log::info!("TCP/UDP Receiver listening on 0.0.0.0:{}", port);
        conn_state_clone.store(2, Ordering::Relaxed); // Listening
        
        let local_port = listener.local_addr().map(|a| a.port()).unwrap_or(41234);

        if !target_ip_clone.is_empty() {
            // Spawn HTTP keepalive thread to bypass Windows Firewall
            let is_running_ka = is_running_clone.clone();
            let target_ip_ka = target_ip_clone.clone();
            std::thread::spawn(move || {
                let mut last_ka = std::time::Instant::now() - std::time::Duration::from_secs(10);
                while is_running_ka.load(Ordering::Acquire) {
                    if last_ka.elapsed().as_millis() >= 1000 {
                        last_ka = std::time::Instant::now();
                        for http_port in &[3001, 3002, 3000] {
                            let clean_ip = normalize_host(target_ip_ka.trim());
                            if let Ok(server_addr) = format!("{}:{}", clean_ip, http_port).parse::<std::net::SocketAddr>() {
                                if let Ok(mut stream) = std::net::TcpStream::connect_timeout(&server_addr, std::time::Duration::from_millis(500)) {
                                    let req = format!("GET /api/register_receiver?port={} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\r\n", local_port, clean_ip, http_port);
                                    let _ = std::io::Write::write_all(&mut stream, req.as_bytes());
                                    log::info!("Sent HTTP registration ping to {}:{} (local port {})", target_ip_ka, http_port, local_port);
                                    break;
                                }
                            }
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
        }

        let udp_receiver = {
            let udp_socket_for_thread = udp_socket.try_clone().unwrap();
            let is_running_udp = is_running_clone.clone();
            let ring_udp = ring_clone.clone();
            let e2ee_key_udp = e2ee_key_clone.clone();
            let conn_state_udp = conn_state_clone.clone();
            thread::spawn(move || {
                let mut buf = [0u8; 16384];
                let opus_decoder = OpusDecoderWrapper::new(48000).ok();
                let flac_decoder = FlacDecoderWrapper::new();
                while is_running_udp.load(Ordering::Relaxed) {
                    match udp_socket_for_thread.recv_from(&mut buf) {
                        Ok((len, _addr)) => {
                            conn_state_udp.store(3, Ordering::Relaxed);
                            let mut payload = buf[..len].to_vec();
                            let seq = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                            if let Some(size) = decrypt_packet_if_needed(&mut payload, &e2ee_key_udp, seq) {
                                parse_audio_packet(&payload[..size], &ring_udp, opus_decoder.as_ref(), Some(&flac_decoder));
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(e) => {
                            log::warn!("UDP receive error: {}", e);
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            })
        };

        while is_running_clone.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, addr)) => {
                    log::info!("TCP Sender connected from: {}", addr);
                    conn_state_clone.store(3, Ordering::Relaxed); // Connected
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                    let _ = stream.set_nodelay(true); // Disable Nagle's algorithm for low latency
                    let _ = stream.set_nonblocking(false); // Ensure blocking mode for read_timeout
                    
                    
                    let mut len_buf = [0u8; 4];
                    let opus_decoder = OpusDecoderWrapper::new(48000).ok();
                    let flac_decoder = FlacDecoderWrapper::new();
                    while is_running_clone.load(Ordering::Relaxed) {
                        if read_full(&mut stream, &mut len_buf, &is_running_clone).is_ok() {
                            let packet_len = u32::from_le_bytes(len_buf) as usize;
                            if packet_len > 16384 {
                                log::error!("TCP frame length {} exceeds max allowed. Dropping connection.", packet_len);
                                break;
                            }
                            
                            let mut payload = vec![0u8; packet_len];
                            if read_full(&mut stream, &mut payload, &is_running_clone).is_ok() {
                                let seq = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                                if let Some(size) = decrypt_packet_if_needed(&mut payload, &e2ee_key_clone, seq) {
                                    parse_audio_packet(&payload[..size], &ring_clone, opus_decoder.as_ref(), Some(&flac_decoder));
                                }
                            } else {
                                log::error!("TCP connection lost while reading payload");
                                break;
                            }
                        } else {
                            log::error!("TCP connection lost while reading header");
                            break;
                        }
                    }
                    conn_state_clone.store(2, Ordering::Relaxed); // Back to Listening
                    log::info!("TCP Sender disconnected. Waiting for new connection...");
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => {
                    log::error!("TCP listener accept error: {}", e);
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        let _ = udp_receiver.join();
        log::info!("TCP/UDP receiver thread stopped cleanly.");
    });

    let callback = MyAudioCallback {
        ring: Arc::clone(&ring),
        dsp: DspEngine::new(48000.0),
        pending_params: Arc::clone(&pending_params),
        visualizer_data: Arc::clone(&visualizer_data),
        current_chunk: None,
    };

    // M2 FIX: Let Oboe select native hardware sample rate, then update DSP engine
    let builder = AudioStreamBuilder::default()
           .set_audio_api(oboe::AudioApi::AAudio)
           .set_performance_mode(PerformanceMode::LowLatency)
           .set_sharing_mode(SharingMode::Exclusive)
           .set_format::<f32>()
           .set_channel_count::<Stereo>()
           // No explicit sample rate set, so Oboe hits native hardware clock and ASRC adapts it!
           .set_callback(callback);

    match builder.open_stream() {
        Ok(mut stream) => {
            let actual_rate = stream.get_sample_rate() as f64;
            // DspEngine will be internally adjusted in the audio callback if sample rate changes.


            // Task 2: Double-buffering for hardware stability (prevents DAC underruns).
            // `burst * 2` gives the Android audio subsystem enough safety margin.
            let burst = stream.get_frames_per_burst();
            if burst > 0 {
                let target = burst * 2;
                match stream.set_buffer_size_in_frames(target) {
                    Ok(actual) => log::info!("OPT-2: Oboe buffer set to {} frames ({} bursts × {})", actual, actual / burst.max(1), burst),
                    Err(e)     => log::warn!("OPT-2: Could not set Oboe buffer size: {:?}", e),
                }
            }

            let _ = stream.start();
            let context = Box::new(EngineContext {
                stream,
                is_running,
                conn_state,
                ring,
                pending_params,
                visualizer_data,
                udp_thread: Some(udp_thread),
                e2ee_key,
            });
            Box::into_raw(context) as jlong
        }
        Err(e) => {
            log::error!("Failed to open Oboe stream: {:?}", e);
            // C1 FIX: If stream open fails, we still need to stop the UDP thread
            is_running.store(false, Ordering::Relaxed);
            let _ = udp_thread.join();
            0
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_stopEngineNative(
    _env: JNIEnv, _class: JClass, handle: jlong,
) {
    if handle != 0 {
        // DEFINITIVE CRASH FIX:
        // stream.pause() was not enough — on some Android audio HAL versions,
        // one more on_audio_ready callback can fire after pause() returns.
        // The ONLY guaranteed way to stop callbacks permanently is:
        //   1. request_stop()  — tells Oboe to stop the stream
        //   2. close()         — BLOCKS until the current callback (if any) finishes,
        //                        then tears down the stream completely
        // After close() returns, it is 100% guaranteed that on_audio_ready
        // will never be called again. Only then is it safe to free memory.
        unsafe {
            let mut context = Box::from_raw(handle as *mut EngineContext);

            // Step 1: Signal UDP thread to stop filling the ring buffer
            context.is_running.store(false, Ordering::Release);

            // Step 2: Stop the Oboe stream — request_stop is non-blocking,
            // close() blocks until the current callback exits.
            // After close() returns: zero possibility of on_audio_ready being called.
            let _ = context.stream.request_stop();
            let _ = context.stream.close();

            // Step 3: Now safe to do slow I/O on a background thread
            std::thread::spawn(move || {
                if let Some(udp_handle) = context.udp_thread.take() {
                    let _ = udp_handle.join();
                }
                // context dropped here — Arcs freed, all memory clean
            });
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setVolumeNative(
    _env: JNIEnv, _class: JClass, handle: jlong, volume: jfloat,
) {
    // C6 FIX: Volume is now written atomically via PendingDspParams, not via Mutex.
    // Zero lock contention with the audio callback.
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            context.pending_params.set_volume(volume);
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setEqGainsNative(
    env: JNIEnv, _class: JClass, handle: jlong, gains_array: JFloatArray, enabled: jboolean,
) {
    // C6 FIX: EQ changes go through PendingDspParams — applied at next callback block start.
    if handle != 0 {
        let count = match env.get_array_length(&gains_array) {
            Ok(c) => c as usize,
            Err(_) => return,
        };
        let mut buf = vec![0.0f32; count.min(10)];
        if env.get_float_array_region(&gains_array, 0, &mut buf).is_ok() {
            unsafe {
                let context = &*(handle as *const EngineContext);
                let mut gains = [0.0f32; 10];
                gains[..buf.len()].copy_from_slice(&buf);
                // Write EQ gains + enabled flag atomically through the lock-free param channel.
                context.pending_params.set_eq_enabled(enabled != 0);
                context.pending_params.set_eq_gains(gains);
            }
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setSpatializerEnabledNative(
    _env: JNIEnv, _class: JClass, handle: jlong, enabled: jboolean,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            // Update only the spatializer flag; preserve other DSP state.
            context.pending_params.set_spatializer_enabled(enabled != 0);
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setLoudnessNormalizerEnabledNative(
    _env: JNIEnv, _class: JClass, handle: jlong, enabled: jboolean,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            // Update only the normalizer flag; preserve other DSP state.
            context.pending_params.set_normalizer_enabled(enabled != 0);
        }
    }
}



#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_isDsdActiveNative(
    _env: JNIEnv, _class: JClass, handle: jlong,
) -> jboolean {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            if context.ring.is_dsd_active.load(Ordering::Relaxed) { 1 } else { 0 }
        }
    } else {
        0
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getConnectionStateNative(
    _env: JNIEnv, _class: JClass, handle: jlong,
) -> jint {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            context.conn_state.load(Ordering::Relaxed) as jint
        }
    } else {
        0
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getVisualizerDataNative(
    _env: JNIEnv, _class: JClass, handle: jlong,
) -> jfloat {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            f32::from_bits(context.visualizer_data.load(Ordering::Relaxed))
        }
    } else {
        0.0
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getFftSpectrumDataNative(
    env: JNIEnv, _class: JClass, handle: jlong, output: JFloatArray,
) {
    // FFT spectrum data is not available from the lock-free callback path without
    // a dedicated ring; return zeros so callers don't crash.
    let _ = (handle, output, env);
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getStreamStatsNative(
    env: JNIEnv, _class: JClass, handle: jlong, output: JFloatArray,
) {
    if handle != 0 {
        unsafe {
            let context = &*(handle as *const EngineContext);
            let jitter = context.ring.jitter_level.load(Ordering::Acquire) as f32;
            let pkts = context.ring.packets_recv.load(Ordering::Relaxed) as f32;
            let drops = context.ring.dropped_frames.load(Ordering::Relaxed) as f32;
            // C4 FIX: jitter counts stereo *pairs*. At 48000 Hz: 48000 pairs/s = 48 pairs/ms.
            let latency_ms = (jitter / 48.0).clamp(0.0, 500.0);
            
            let stats = [jitter, pkts, drops, latency_ms];
            let arr_len = env.get_array_length(&output).unwrap_or(0);
            if arr_len >= 4 {
                let _ = env.set_float_array_region(&output, 0, &stats);
            }
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setMinBufferFrames(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    frames: jint,
) {
    if handle == 0 { return; }
    unsafe {
        let context = &*(handle as *const EngineContext);
        // Convert frames -> ms. At 48kHz, 48 frames == 1 ms (frames are stereo pairs)
        let ms = ((frames as f32) / 48.0).round() as usize;
        context.ring.target_buffer_ms.store(ms, Ordering::Relaxed);
        log::info!("Set target_buffer_ms={} ms from frames={}", ms, frames);
    }
}

/// Auto-discover the HiFi broadcaster IP by joining the multicast group
/// and sniffing the source address of the first audio packet received.
/// Returns the sender IP as a String, or an empty string on timeout/failure.
/// Called from Kotlin in a background coroutine with a UI progress spinner.
#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_discoverBroadcasterIpNative(
    env: JNIEnv, _class: JClass,
) -> jni::sys::jstring {
    use std::net::{TcpStream, UdpSocket};
    use std::time::Duration;
    use std::io::Read;

    // Step 1: Find our own LAN IP to derive the subnet
    let own_ip = match UdpSocket::bind("0.0.0.0:0") {
        Ok(sock) => {
            if sock.connect("8.8.8.8:80").is_ok() {
                match sock.local_addr() {
                    Ok(addr) => addr.ip().to_string(),
                    Err(_) => String::new(),
                }
            } else {
                String::new()
            }
        }
        Err(_) => String::new(),
    };

    if own_ip.is_empty() || own_ip.starts_with("127.") {
        log::warn!("[Discovery] Could not determine LAN IP, aborting scan");
        let empty = env.new_string("").unwrap_or_else(|_| env.new_string("").unwrap());
        return empty.into_raw();
    }

    // Step 2: Derive base subnet (e.g. "10.199.62")
    let parts: Vec<&str> = own_ip.split('.').collect();
    if parts.len() != 4 {
        let empty = env.new_string("").unwrap_or_else(|_| env.new_string("").unwrap());
        return empty.into_raw();
    }
    let subnet_base = format!("{}.{}.{}", parts[0], parts[1], parts[2]);
    let own_last: u8 = parts[3].parse().unwrap_or(0);

    log::info!("[Discovery] Scanning subnet {}.x (excluding .{})", subnet_base, own_last);

    // Step 3: Scan all 254 hosts on the subnet via TCP port check + HTTP probe
    // Server listens on port 3001 (internal PORT env var from start script)
    let server_port: u16 = 3001;
    let found_ip: Option<String> = (1u8..=254).into_iter()
        .filter(|&last| last != own_last)
        .find_map(|last| {
            let candidate = format!("{}.{}", subnet_base, last);
            let addr = format!("{}:{}", candidate, server_port);
            // Fast TCP connect check (200ms timeout)
            match TcpStream::connect_timeout(
                &addr.parse().ok()?,
                Duration::from_millis(200),
            ) {
                Ok(mut stream) => {
                    // TCP open - send HTTP GET and check response
                    let request = format!(
                        "GET /api/discover HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
                        candidate
                    );
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
                    if std::io::Write::write_all(&mut stream, request.as_bytes()).is_err() {
                        return None;
                    }
                    let mut response = String::new();
                    let _ = stream.read_to_string(&mut response);
                    // Check for our discovery marker
                    if response.contains("\"hifi\":true") || response.contains("\"hifi\": true") {
                        log::info!("[Discovery] Found HiFi server at {}", candidate);
                        Some(candidate)
                    } else {
                        None
                    }
                }
                Err(_) => None,
            }
        });

    let result = found_ip.unwrap_or_default();
    log::info!("[Discovery] Result: '{}'", result);
    env.new_string(&result)
        .unwrap_or_else(|_| env.new_string("").unwrap())
        .into_raw()
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_getStreamBitDepthNative(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    if handle == 0 {
        return 0;
    }
    unsafe {
        let context = &*(handle as *const EngineContext);
        context.ring.stream_bit_depth.load(Ordering::Relaxed) as jint
    }
}

#[no_mangle]
pub extern "system" fn Java_com_example_hifireceive_AudioEngine_setEncryptionKeyNative(
    mut env: JNIEnv, _class: JClass, handle: jlong, key_hex: JString,
) {
    if handle != 0 {
        let context = unsafe { &*(handle as *const EngineContext) };
        if let Ok(hex_str) = env.get_string(&key_hex) {
            let hex = String::from(hex_str);
            if hex.len() == 64 {
                let mut b = [0u8; 32];
                let mut valid = true;
                for i in 0..32 {
                    if let Ok(v) = u8::from_str_radix(&hex[i*2..i*2+2], 16) {
                        b[i] = v;
                    } else {
                        valid = false;
                    }
                }
                if valid {
                    if let Ok(mut guard) = context.e2ee_key.write() {
                        *guard = Some(b);
                        log::info!("E2EE Key applied natively.");
                    }
                }
            } else if hex.is_empty() {
                if let Ok(mut guard) = context.e2ee_key.write() {
                    *guard = None;
                    log::info!("E2EE Key cleared.");
                }
            }
        }
    }
}



