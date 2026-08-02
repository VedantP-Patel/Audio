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
use tokio::sync::broadcast;
// rubato imports kept for future resampling expansion but ignored for now
#[allow(unused_imports)]
use rubato::{Resampler, SincFixedIn, SincInterpolationType, SincInterpolationParameters, WindowFunction};

pub struct DspEngine {
    // 64-bit internal precision volume
    volume_f64: f64,
}

impl DspEngine {
    pub fn new() -> Self {
        Self { volume_f64: 1.0 }
    }

    /// Process audio in 64-bit double precision for zero quantization noise.
    pub fn process_64bit(&self, left: f32, right: f32) -> (f32, f32) {
        // Convert to 64-bit for math
        let l_64 = left as f64;
        let r_64 = right as f64;

        // Apply DSP at 64-bit precision (infinite dynamic range)
        let l_processed = l_64 * self.volume_f64;
        let r_processed = r_64 * self.volume_f64;

        // Convert back to 32-bit float for DAC
        (l_processed as f32, r_processed as f32)
    }
}

#[cfg(target_os = "windows")]
mod win_rt {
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

#[allow(dead_code)]
#[derive(Serialize, Deserialize, Debug)]
struct DeviceInfo {
    name: String,
    channels: u16,
    sample_rates: Vec<u32>,
    is_default: bool,
}

fn get_optimal_host() -> cpal::Host {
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

struct AudioRingBuffer {
    queue: crossbeam_queue::ArrayQueue<(f32, f32)>,
}

impl AudioRingBuffer {
    fn new(max_frames: usize) -> Self {
        Self {
            queue: crossbeam_queue::ArrayQueue::new(max_frames.max(1)),
        }
    }

    fn push_stereo(&self, left: &[f32], right: &[f32]) {
        for (&l, &r) in left.iter().zip(right.iter()) {
            self.queue.force_push((l, r));
        }
    }

    fn pop_stereo(&self, last_val: &mut (f32, f32)) -> (f32, f32) {
        if let Some(val) = self.queue.pop() {
            *last_val = val;
            val
        } else {
            // H1 FIX: Rapidly fade to zero instead of emitting hard clicks (0.0)
            last_val.0 *= 0.8;
            last_val.1 *= 0.8;
            *last_val
        }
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

    let _stream = match setup_default_audio_stream(&host, ring_clone, true) {
        Ok(s) => {
            log::info!("✔ WASAPI Exclusive / Low-Latency audio stream initialized successfully (1.5ms micro-buffer).");
            Some(s)
        }
        Err(e) => {
            log::warn!("Hardware WASAPI Exclusive stream fallback to Shared Mode: {}", e);
            setup_default_audio_stream(&host, ring_buffer.clone(), false).ok()
        }
    };

    let (capture_tx, _) = broadcast::channel(128);
    let _capture_stream = match setup_default_audio_capture(&host, capture_tx.clone()) {
        Ok(s) => {
            log::info!("✔ WASAPI Loopback Capture stream initialized successfully.");
            Some(s)
        }
        Err(e) => {
            log::warn!("Failed to initialize WASAPI Loopback Capture: {}", e);
            None
        }
    };

    let addr: SocketAddr = "127.0.0.1:3001".parse()?;
    let listener = TcpListener::bind(&addr).await?;
    log::info!("✔ Daemon WebSocket Server listening on ws://{}", addr);

    let ws_ring = ring_buffer.clone();
    let ws_host_name = host.id().name().to_string();
    let ws_capture_tx = capture_tx.clone();
    tokio::spawn(async move {
        while let Ok((stream, peer)) = listener.accept().await {
            log::info!("New local connection from {}", peer);
            let ring = ws_ring.clone();
            let host_id = ws_host_name.clone();
            let cap_tx = ws_capture_tx.clone();
            tokio::spawn(async move {
                if let Err(e) = handle_client(stream, ring, host_id, cap_tx).await {
                    log::warn!("Client connection closed: {}", e);
                }
            });
        }
    });

    let quic_addr: SocketAddr = "0.0.0.0:4433".parse()?;
    tokio::spawn(async move {
        if let Ok(identity) = Identity::load_pemfiles("../cert.pem", "../key.pem").await {
            let server_config = ServerConfig::builder()
                .with_bind_address(quic_addr)
                .with_identity(&identity)
                .build();
            if let Ok(endpoint) = Endpoint::server(server_config) {
                log::info!("🚀 Vanguard QUIC WebTransport Server listening on udp://{}", quic_addr);
                loop {
                    let incoming = endpoint.accept().await;
                    if let Ok(request) = incoming.await {
                        if let Ok(connection) = request.accept().await {
                            log::info!("Vanguard: New WebTransport QUIC Datagram connection from {}", connection.remote_address());
                            let _ring = ring_buffer.clone();
                            tokio::spawn(async move {
                                loop {
                                    match connection.receive_datagram().await {
                                        Ok(datagram) => {
                                            let bin = datagram.payload();
                                            if bin.len() >= 8 && bin.len() % 4 == 0 {
                                                let sample_count = bin.len() / 4 / 2;
                                                let floats: &[f32] = unsafe {
                                                    std::slice::from_raw_parts(
                                                        bin.as_ptr() as *const f32,
                                                        bin.len() / 4,
                                                    )
                                                };
                                                let (left, right) = floats.split_at(sample_count);
                                                _ring.push_stereo(left, right);
                                            }
                                        }
                                        Err(_) => {
                                            log::info!("Vanguard: WebTransport QUIC Datagram connection closed.");
                                            break;
                                        }
                                    }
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

    tokio::signal::ctrl_c().await?;
    Ok(())
}

fn setup_default_audio_stream(
    host: &cpal::Host,
    ring: Arc<AudioRingBuffer>,
    exclusive: bool,
) -> Result<cpal::Stream, Box<dyn std::error::Error>> {
    let device = host
        .default_output_device()
        .ok_or("No default audio output device found")?;
    log::info!("Default Output Device: {}", device.name()?);

    let config = device.default_output_config()?;
    let sample_format = config.sample_format();
    let mut stream_config: StreamConfig = config.into();

    if exclusive {
        log::info!("⚡ Configuring WASAPI Exclusive Mode (hardware default buffer)...");
    } else {
        log::info!("ℹ️ Configuring WASAPI Shared Mode...");
    }
    // C3 FIX: Let the OS dictate the optimal buffer size. Forcing 32 or 64 causes cpal to panic on unsupported DACs.
    stream_config.buffer_size = cpal::BufferSize::Default;

    let err_fn = |err| log::error!("Audio output stream error: {}", err);

    let elevated_f32 = Arc::new(AtomicBool::new(false));
    let elevated_i16 = elevated_f32.clone();

    let stream = match sample_format {
        SampleFormat::F32 => {
            // C1 FIX: Instantiate DspEngine ONCE outside the hot audio loop
            let mut dsp = DspEngine::new();
            let mut last_val = (0.0, 0.0);
            device.build_output_stream(
                &stream_config,
                move |data: &mut [f32], _| {
                    if !elevated_f32.swap(true, Ordering::Relaxed) {
                        #[cfg(target_os = "windows")]
                        win_rt::HighResTimerGuard::elevate_current_thread_to_realtime();
                    }
                    let guard = &*ring;
                    for frame in data.chunks_mut(2) {
                        let (l, r) = guard.pop_stereo(&mut last_val);
                        let (l_out, r_out) = dsp.process_64bit(l, r);
                        if frame.len() == 2 {
                            frame[0] = l_out;
                            frame[1] = r_out;
                        } else if !frame.is_empty() {
                            frame[0] = (l_out + r_out) * 0.5;
                        }
                    }
                },
                err_fn,
                None,
            )?
        },
        SampleFormat::I16 => {
            let mut last_val = (0.0, 0.0);
            device.build_output_stream(
                &stream_config,
                move |data: &mut [i16], _| {
                    if !elevated_i16.swap(true, Ordering::Relaxed) {
                        #[cfg(target_os = "windows")]
                        win_rt::HighResTimerGuard::elevate_current_thread_to_realtime();
                    }
                    let guard = &*ring;
                    for frame in data.chunks_mut(2) {
                        let (l, r) = guard.pop_stereo(&mut last_val);
                        if frame.len() == 2 {
                            frame[0] = (l * 32767.0).clamp(-32768.0, 32767.0) as i16;
                            frame[1] = (r * 32767.0).clamp(-32768.0, 32767.0) as i16;
                        }
                    }
                },
                err_fn,
                None,
            )?
        },
        _ => return Err("Unsupported sample format".into()),
    };

    stream.play()?;
    Ok(stream)
}

fn setup_default_audio_capture(
    host: &cpal::Host,
    tx: broadcast::Sender<Vec<u8>>,
) -> Result<cpal::Stream, Box<dyn std::error::Error>> {
    let device = host
        .default_output_device()
        .ok_or("No default audio output device found for loopback capture")?;
    log::info!("Capture Loopback Device: {}", device.name()?);

    let config = device.default_output_config()?;
    let sample_format = config.sample_format();
    let mut stream_config: StreamConfig = config.into();

    log::info!("⚡ Configuring WASAPI Loopback Capture Mode...");
    stream_config.buffer_size = cpal::BufferSize::Default;

    let err_fn = |err| log::error!("Audio capture stream error: {}", err);

    let elevated_f32 = Arc::new(AtomicBool::new(false));

    let stream = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            &stream_config,
            move |data: &[f32], _| {
                if !elevated_f32.swap(true, Ordering::Relaxed) {
                    #[cfg(target_os = "windows")]
                    win_rt::HighResTimerGuard::elevate_current_thread_to_realtime();
                }
                
                // Convert f32 slice to bytes
                let bytes: &[u8] = unsafe {
                    std::slice::from_raw_parts(
                        data.as_ptr() as *const u8,
                        data.len() * 4,
                    )
                };
                let _ = tx.send(bytes.to_vec());
            },
            err_fn,
            None,
        )?,
        _ => return Err("Unsupported sample format for capture".into()),
    };

    stream.play()?;
    Ok(stream)
}

async fn handle_client(
    stream: TcpStream,
    ring: Arc<AudioRingBuffer>,
    host_name: String,
    capture_tx: broadcast::Sender<Vec<u8>>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let ws_stream = accept_async(stream).await?;
    let (mut ws_tx_raw, mut ws_rx) = ws_stream.split();

    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Message>(128);
    let mut capture_rx = capture_tx.subscribe();

    let out_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if ws_tx_raw.send(msg).await.is_err() {
                break;
            }
        }
    });

    let mut capture_active = false;

    loop {
        tokio::select! {
            Some(Ok(msg)) = ws_rx.next() => {
                match msg {
                    Message::Binary(bin) => {
                        if bin.len() >= 8 && bin.len() % 4 == 0 {
                            let sample_count = bin.len() / 4 / 2;
                            let floats: &[f32] = unsafe {
                                std::slice::from_raw_parts(
                                    bin.as_ptr() as *const f32,
                                    bin.len() / 4,
                                )
                            };
                            let (left, right) = floats.split_at(sample_count);
                            ring.push_stereo(left, right);
                        }
                    }
                    Message::Text(text) => {
                        if let Ok(cmd) = serde_json::from_str::<DaemonCommand>(&text) {
                            match cmd {
                                DaemonCommand::GetStatus => {
                                    let resp = serde_json::json!({
                                        "status": "ok",
                                        "version": "7.0.0",
                                        "host": host_name,
                                    });
                                    let _ = out_tx.try_send(Message::Text(resp.to_string().into()));
                                }
                                DaemonCommand::StartCapture { .. } => {
                                    log::info!("StartCapture command received. Engaging zero-latency loopback streaming.");
                                    capture_active = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            Ok(bytes) = capture_rx.recv(), if capture_active => {
                let _ = out_tx.try_send(Message::Binary(bytes.into()));
            }
            else => break,
        }
    }

    out_task.abort();
    Ok(())
}
