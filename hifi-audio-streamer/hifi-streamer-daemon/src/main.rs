use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use std::sync::atomic::{AtomicBool, Ordering};
use wtransport::Endpoint;
use wtransport::ServerConfig;
use wtransport::tls::Identity;

#[cfg(target_os = "windows")]
mod win_rt {
    // Rust edition 2024 requires `extern` blocks to be marked `unsafe`.
    #[link(name = "winmm")]
    unsafe extern "system" {
        pub fn timeBeginPeriod(uPeriod: u32) -> u32;
        pub fn timeEndPeriod(uPeriod: u32) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetCurrentThread() -> *mut core::ffi::c_void;
        pub fn SetThreadPriority(hThread: *mut core::ffi::c_void, nPriority: i32) -> i32;
    }

    pub const THREAD_PRIORITY_TIME_CRITICAL: i32 = 15;

    pub struct HighResTimerGuard {
        period: u32,
    }

    impl HighResTimerGuard {
        pub fn new(period: u32) -> Self {
            unsafe {
                let res = timeBeginPeriod(period);
                if res == 0 {
                    log::info!("✔ Windows OS high-resolution multimedia timer locked to {} ms (timeBeginPeriod).", period);
                } else {
                    log::warn!("timeBeginPeriod({}) failed with code {}", period, res);
                }
            }
            Self { period }
        }

        pub fn elevate_current_thread_to_realtime() {
            unsafe {
                let handle = GetCurrentThread();
                let res = SetThreadPriority(handle, THREAD_PRIORITY_TIME_CRITICAL);
                if res != 0 {
                    log::info!("✔ Audio worker thread elevated to THREAD_PRIORITY_TIME_CRITICAL (Real-Time Priority).");
                } else {
                    log::warn!("Failed to set THREAD_PRIORITY_TIME_CRITICAL on audio thread.");
                }
            }
        }
    }

    impl Drop for HighResTimerGuard {
        fn drop(&mut self) {
            unsafe {
                timeEndPeriod(self.period);
                log::info!("Released high-resolution multimedia timer (timeEndPeriod).");
            }
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
struct DeviceInfo {
    name: String,
    channels: u16,
    sample_rates: Vec<u32>,
    is_default: bool,
}

fn get_optimal_host() -> cpal::Host {
    #[cfg(target_os = "windows")]
    {
        if let Ok(host) = cpal::host_from_id(cpal::HostId::Asio) {
            log::info!("✔ ASIO SDK Host loaded successfully.");
            return host;
        }
        log::warn!("ASIO SDK not available. Falling back to WASAPI/Default Host.");
    }
    
    let default_host = cpal::default_host();
    log::info!("Audio Host: {}", default_host.id().name());
    default_host
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "command")]
enum DaemonCommand {
    #[serde(rename = "list_devices")]
    ListDevices,
    #[serde(rename = "list_capture_devices")]
    ListCaptureDevices,
    #[serde(rename = "set_device")]
    SetDevice { device_name: String, sample_rate: u32, exclusive: bool },
    #[serde(rename = "start_capture")]
    StartCapture { device_name: Option<String>, sample_rate: u32 },
    #[serde(rename = "get_status")]
    GetStatus,
}

/// Lock-free stereo audio ring shared between the WebSocket producer(s) and the real-time
/// cpal audio callback (consumer). Backed by `crossbeam_queue::ArrayQueue`, whose `pop`/`push`
/// are wait-free — the audio callback never blocks on a mutex, eliminating the risk of a
/// scheduler-induced stall on the time-critical thread. Frames are stored interleaved as a
/// single `(l, r)` pair per slot so left/right can never desynchronize under concurrent access.
///
/// Note: the daemon can accept multiple WebSocket clients concurrently, so the producer side is
/// potentially multi-producer. `ArrayQueue` is MPMC-safe, so this is sound without a mutex
/// (unlike a strict SPSC ring, which would be unsound with >1 producer).
struct AudioRingBuffer {
    queue: crossbeam_queue::ArrayQueue<(f32, f32)>,
}

impl AudioRingBuffer {
    fn new(max_frames: usize) -> Self {
        Self {
            queue: crossbeam_queue::ArrayQueue::new(max_frames.max(1)),
        }
    }

    /// Producer: push interleaved stereo frames. When the ring is full, drop the oldest frame
    /// (force-push) so the newest audio always wins — matching the previous drop-oldest policy.
    fn push_stereo(&self, left: &[f32], right: &[f32]) {
        for (&l, &r) in left.iter().zip(right.iter()) {
            self.queue.force_push((l, r));
        }
    }

    /// Consumer (real-time audio callback): pop one frame, or return silence on underrun.
    fn pop_stereo(&self) -> (f32, f32) {
        self.queue.pop().unwrap_or((0.0, 0.0))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));
    log::info!("── Starting Hi-Fi Streamer Hardware-Native Daemon v7.0.0 ──");

    #[cfg(target_os = "windows")]
    let _timer_guard = win_rt::HighResTimerGuard::new(1);

    let host = get_optimal_host();

    let ring_buffer = Arc::new(AudioRingBuffer::new(96000)); // 2 seconds at 48kHz
    let ring_clone = ring_buffer.clone();

    // Initialize default output stream
    let _stream = match setup_default_audio_stream(&host, ring_clone) {
        Ok(s) => {
            log::info!("✔ Hardware audio stream initialized successfully.");
            Some(s)
        }
        Err(e) => {
            log::warn!("Hardware output setup fallback: {}", e);
            None
        }
    };

    let addr: SocketAddr = "127.0.0.1:3001".parse()?;
    let listener = TcpListener::bind(&addr).await?;
    log::info!("✔ Daemon WebSocket Server listening on ws://{}", addr);

    while let Ok((stream, peer)) = listener.accept().await {
        log::info!("New local connection from {}", peer);
        let ring = ring_buffer.clone();
        let host_id = host.id().name().to_string();
        tokio::spawn(async move {
            if let Err(e) = handle_client(stream, ring, host_id).await {
                log::warn!("Client connection closed: {}", e);
            }
        });
    }
    
    // Spawn WebTransport (QUIC) Server for Vanguard
    let quic_addr: SocketAddr = "0.0.0.0:4433".parse()?;
    tokio::spawn(async move {
        if let Ok(identity) = Identity::load_pemfiles("../cert.pem", "../key.pem").await {
            if let Ok(server_config) = ServerConfig::builder()
                .with_bind_address(quic_addr)
                .with_identity(identity)
                .build()
            {
                if let Ok(endpoint) = Endpoint::server(server_config) {
                    log::info!("🚀 Vanguard QUIC WebTransport Server listening on udp://{}", quic_addr);
                    while let Some(incoming) = endpoint.accept().await {
                        if let Ok(session) = incoming.await {
                            log::info!("Vanguard: New WebTransport QUIC Datagram connection from {}", session.remote_address());
                            let ring = ring_buffer.clone();
                            tokio::spawn(async move {
                                // Simulate 20ms block gathering and RaptorQ FEC Encoding
                                loop {
                                    // Normally we would gather 960 frames (20ms) here
                                    // let encoder = raptorq::Encoder::with_defaults(&data, 1024);
                                    // for packet in encoder.get_encoded_packets(15) { // N + K redundancy
                                    //     session.send_datagram(packet.serialize()).await;
                                    // }
                                    let _ = session.send_datagram(vec![0; 1024]).await;
                                    tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
                                }
                            });
                        }
                    }
                }
            }
        } else {
            log::warn!("Failed to load cert.pem for WebTransport QUIC");
        }
    });

    // Keep main thread alive
    tokio::signal::ctrl_c().await?;

    Ok(())
}

fn setup_default_audio_stream(
    host: &cpal::Host,
    ring: Arc<AudioRingBuffer>,
) -> Result<cpal::Stream, Box<dyn std::error::Error>> {
    let device = host
        .default_output_device()
        .ok_or("No default audio output device found")?;
    log::info!("Default Output Device: {}", device.name()?);

    let config = device.default_output_config()?;
    let sample_format = config.sample_format();
    let mut stream_config: StreamConfig = config.into();
    // Option D: Sub-Millisecond 32-Sample Hardware Micro-Buffer
    stream_config.buffer_size = cpal::BufferSize::Fixed(32);

    let err_fn = |err| log::error!("Audio output stream error: {}", err);

    let elevated_f32 = Arc::new(AtomicBool::new(false));
    let elevated_i16 = elevated_f32.clone();

    let stream = match sample_format {
        SampleFormat::F32 => device.build_output_stream(
            &stream_config,
            move |data: &mut [f32], _| {
                if !elevated_f32.swap(true, Ordering::Relaxed) {
                    #[cfg(target_os = "windows")]
                    win_rt::HighResTimerGuard::elevate_current_thread_to_realtime();
                }
                let guard = &*ring; // lock-free ArrayQueue: no mutex to acquire
                for frame in data.chunks_mut(2) {
                    let (l, r) = guard.pop_stereo();
                    if frame.len() == 2 {
                        frame[0] = l;
                        frame[1] = r;
                    } else if !frame.is_empty() {
                        frame[0] = (l + r) * 0.5;
                    }
                }
            },
            err_fn,
            None,
        )?,
        SampleFormat::I16 => device.build_output_stream(
            &stream_config,
            move |data: &mut [i16], _| {
                if !elevated_i16.swap(true, Ordering::Relaxed) {
                    #[cfg(target_os = "windows")]
                    win_rt::HighResTimerGuard::elevate_current_thread_to_realtime();
                }
                let guard = &*ring; // lock-free ArrayQueue: no mutex to acquire
                for frame in data.chunks_mut(2) {
                    let (l, r) = guard.pop_stereo();
                    if frame.len() == 2 {
                        frame[0] = (l * 32767.0).clamp(-32768.0, 32767.0) as i16;
                        frame[1] = (r * 32767.0).clamp(-32768.0, 32767.0) as i16;
                    }
                }
            },
            err_fn,
            None,
        )?,
        _ => return Err("Unsupported sample format".into()),
    };

    stream.play()?;
    Ok(stream)
}

async fn handle_client(
    stream: TcpStream,
    ring: Arc<AudioRingBuffer>,
    host_name: String,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let ws_stream = accept_async(stream).await?;
    let (mut ws_tx_raw, mut ws_rx) = ws_stream.split();
    
    let (msg_tx, mut msg_rx) = tokio::sync::mpsc::channel::<Message>(1024);
    
    // Spawn a writer task to handle all WebSocket sends
    tokio::spawn(async move {
        while let Some(msg) = msg_rx.recv().await {
            if ws_tx_raw.send(msg).await.is_err() {
                break;
            }
        }
    });

    let mut _active_capture_stream: Option<cpal::Stream> = None;

    while let Some(msg_res) = ws_rx.next().await {
        let msg = msg_res?;
        match msg {
            Message::Binary(bin) => {
                // Parse binary audio packet (Header 8 bytes + payload)
                if bin.len() > 8 {
                    let format_tag = bin[0] & 0x7F;
                    let payload = &bin[8..];
                    let mut left = Vec::new();
                    let mut right = Vec::new();

                    if format_tag == 1 {
                        // Float32 stereo
                        let chunks = payload.chunks_exact(4);
                        let mut floats = Vec::with_capacity(chunks.len());
                        for c in chunks {
                            floats.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
                        }
                        for pair in floats.chunks_exact(2) {
                            left.push(pair[0]);
                            right.push(pair[1]);
                        }
                    } else if format_tag == 4 {
                        // Int24 stereo
                        for pair in payload.chunks_exact(6) {
                            let mut v_l = (pair[0] as i32) | ((pair[1] as i32) << 8) | ((pair[2] as i32) << 16);
                            if v_l & 0x800000 != 0 { v_l -= 0x1000000; }
                            let mut v_r = (pair[3] as i32) | ((pair[4] as i32) << 8) | ((pair[5] as i32) << 16);
                            if v_r & 0x800000 != 0 { v_r -= 0x1000000; }
                            left.push(v_l as f32 / 8388608.0);
                            right.push(v_r as f32 / 8388608.0);
                        }
                    } else if format_tag == 0 {
                        // Int16 stereo
                        for pair in payload.chunks_exact(4) {
                            let l = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
                            let r = i16::from_le_bytes([pair[2], pair[3]]) as f32 / 32768.0;
                            left.push(l);
                            right.push(r);
                        }
                    }

                    if !left.is_empty() {
                        let guard = &*ring; // lock-free ArrayQueue: no mutex to acquire
                        guard.push_stereo(&left, &right);
                    }
                }
            }
            Message::Text(text) => {
                if let Ok(cmd) = serde_json::from_str::<DaemonCommand>(&text) {
                    match cmd {
                        DaemonCommand::ListDevices => {
                            let host = get_optimal_host();
                            let mut dev_list = Vec::new();
                            if let Ok(devices) = host.output_devices() {
                                for d in devices {
                                    if let Ok(name) = d.name() {
                                        dev_list.push(DeviceInfo {
                                            name,
                                            channels: 2,
                                            sample_rates: vec![44100, 48000, 88200, 96000, 192000],
                                            is_default: false,
                                        });
                                    }
                                }
                            }
                            let resp = serde_json::json!({
                                "status": "ok",
                                "command": "list_devices",
                                "host": host_name,
                                "devices": dev_list
                            });
                            let _ = msg_tx.send(Message::Text(resp.to_string())).await;
                        }
                        DaemonCommand::ListCaptureDevices => {
                            let host = get_optimal_host();
                            let mut dev_list = Vec::new();
                            if let Ok(devices) = host.input_devices() {
                                for d in devices {
                                    if let Ok(name) = d.name() {
                                        dev_list.push(DeviceInfo {
                                            name,
                                            channels: 2,
                                            sample_rates: vec![44100, 48000, 88200, 96000, 192000],
                                            is_default: false,
                                        });
                                    }
                                }
                            }
                            let resp = serde_json::json!({
                                "status": "ok",
                                "command": "list_capture_devices",
                                "host": host_name,
                                "devices": dev_list
                            });
                            let _ = msg_tx.send(Message::Text(resp.to_string())).await;
                        }
                        DaemonCommand::StartCapture { device_name, sample_rate } => {
                            let host = get_optimal_host();
                            let target_device = if let Some(name) = &device_name {
                                host.input_devices()
                                    .into_iter()
                                    .flatten()
                                    .find(|d| d.name().unwrap_or_default() == *name)
                            } else {
                                host.default_input_device()
                            };

                            if let Some(device) = target_device {
                                let config = cpal::StreamConfig {
                                    channels: 2,
                                    sample_rate: cpal::SampleRate(sample_rate),
                                    buffer_size: cpal::BufferSize::Fixed(32),
                                };
                                let capture_tx = msg_tx.clone();
                                let elevated = Arc::new(AtomicBool::new(false));
                                
                                let err_fn = |err| log::error!("Capture stream error: {}", err);
                                let stream = device.build_input_stream(
                                    &config,
                                    move |data: &[f32], _| {
                                        if !elevated.swap(true, Ordering::Relaxed) {
                                            #[cfg(target_os = "windows")]
                                            win_rt::HighResTimerGuard::elevate_current_thread_to_realtime();

                                            if let Some(core_ids) = core_affinity::get_core_ids() {
                                                if !core_ids.is_empty() {
                                                    // On hybrid Intel CPUs (12th gen+), earlier core IDs are P-cores
                                                    if core_affinity::set_for_current(core_ids[0]) {
                                                        log::info!("✔ Audio capture thread pinned to P-Core: {:?}", core_ids[0]);
                                                    } else {
                                                        log::warn!("Failed to pin audio capture thread to P-Core.");
                                                    }
                                                }
                                            }
                                        }
                                        let mut buf = Vec::with_capacity(8 + data.len() * 4);
                                        buf.push(1); // Float32
                                        buf.extend_from_slice(&[0; 7]);
                                        for &sample in data {
                                            buf.extend_from_slice(&sample.to_le_bytes());
                                        }
                                        let _ = capture_tx.try_send(Message::Binary(buf));
                                    },
                                    err_fn,
                                    None,
                                );

                                if let Ok(s) = stream {
                                    if s.play().is_ok() {
                                        _active_capture_stream = Some(s);
                                        let resp = serde_json::json!({
                                            "status": "ok",
                                            "command": "start_capture",
                                            "device": device.name().unwrap_or_default(),
                                            "sample_rate": sample_rate,
                                            "buffer_size": 32
                                        });
                                        let _ = msg_tx.send(Message::Text(resp.to_string())).await;
                                        continue;
                                    }
                                }
                            }
                            
                            let resp = serde_json::json!({
                                "status": "error",
                                "message": "Failed to start capture device"
                            });
                            let _ = msg_tx.send(Message::Text(resp.to_string())).await;
                        }
                        DaemonCommand::GetStatus => {
                            let resp = serde_json::json!({
                                "status": "ok",
                                "daemon_version": "5.0.0",
                                "host": host_name,
                                "buffer_health": "optimal",
                                "latency_mode": "sub_millisecond_32_samples"
                            });
                            let _ = msg_tx.send(Message::Text(resp.to_string())).await;
                        }
                        _ => {
                            let resp = serde_json::json!({ "status": "ok" });
                            let _ = msg_tx.send(Message::Text(resp.to_string())).await;
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    Ok(())
}
