mod config;
mod http;
mod qos;
mod relay;
pub mod state;
mod signaling;
mod stun;
mod webtransport;

use axum::{
    http::header::{HeaderName, HeaderValue},
    routing::get,
    Router,
};
use governor::{Quota, RateLimiter};
use log::{info, warn};
use socket2::{Domain, Socket, Type};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::state::AppState;
use crate::qos::setup_udp_multicast;
use crate::signaling::{ws_handler};
use crate::http::{discover_handler, ice_servers_handler, metrics_handler, network_info_handler, qr_handler, receivers_handler, status_handler, register_receiver_handler, listeners_handler};
use crate::webtransport::start_webtransport_server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();
    let builder = metrics_exporter_prometheus::PrometheusBuilder::new();
    let prometheus_handle = builder.install_recorder().expect("Failed to install Prometheus recorder");
    info!("--- Starting HiFi Rust Async Server v9.0.0 ---");

    let udp_socket = match setup_udp_multicast().await {
        Ok(s) => {
            info!("[OK] UDP broadcast engine running on port 41234 (DSCP 0xB8 Voice QoS)");
            Some(Arc::new(s))
        }
        Err(e) => {
            warn!("UDP Multicast setup warning: {}", e);
            None
        }
    };

    if let Some(public_ip) = stun::fetch_public_ip() {
        info!("[OK] STUN NAT Traversal active. Public IP: {}", public_ip);
    } else {
        warn!("STUN Discovery failed. Server may be unreachable from outside the local network.");
    }

    let mdns = if let Ok(daemon) = mdns_sd::ServiceDaemon::new() {
        let mut properties = std::collections::HashMap::new();
        properties.insert("version".to_string(), "9.0.0".to_string());
        properties.insert("name".to_string(), "HiFi Audio Streamer Studio".to_string());
        properties.insert("http_port".to_string(), "3000".to_string());
        properties.insert("udp_port".to_string(), "41234".to_string());

        if let Ok(service_tcp) = mdns_sd::ServiceInfo::new(
            "_hifistreamer._tcp.local.",
            "HiFi-Audio-Server",
            "hifiserver.local.",
            "",
            3000,
            Some(properties.clone()),
        ) {
            let _ = daemon.register(service_tcp);
        }

        if let Ok(service_udp) = mdns_sd::ServiceInfo::new(
            "_hifi-streamer._udp.local.",
            "HiFi-Audio-Server-UDP",
            "hifiserver.local.",
            "",
            41234,
            Some(properties),
        ) {
            let _ = daemon.register(service_udp);
        }

        info!("[OK] mDNS LAN ZeroConf discovery active (_hifistreamer._tcp & _hifi-streamer._udp)");
        Some(daemon)
    } else {
        None
    };

    let state = AppState {
        clients: dashmap::DashMap::new(),
        broadcasters: dashmap::DashMap::new(),
        receivers: dashmap::DashMap::new(),
        rooms: dashmap::DashMap::new(),
        udp_socket,
        native_listeners: dashmap::DashMap::new(),
        ip_rate_limiter: Arc::new(RateLimiter::keyed(Quota::per_second(std::num::NonZeroU32::new(100).unwrap()).allow_burst(std::num::NonZeroU32::new(200).unwrap()))),
        pin_rate_limiter: Arc::new(RateLimiter::keyed(Quota::with_period(std::time::Duration::from_secs(12)).unwrap().allow_burst(std::num::NonZeroU32::new(5).unwrap()))),
        mdns,
        prometheus_handle,
    };

    // Spawn WebTransport UDP Server Task
    let state_wt = state.clone();
    tokio::spawn(async move {
        start_webtransport_server(state_wt).await;
    });



    // Spawn a background task to listen for UDP HIFI_PING from Android clients.
    // This bypasses Windows Firewall TCP blocking (which breaks the HTTP registration endpoint).
    if let Some(udp) = &state.udp_socket {
        let udp_clone = udp.clone();
        let udp_send_clone = udp.clone();
        let listeners_clone = state.native_listeners.clone();
        std::thread::spawn(move || {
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
            let mut buf = [0u8; 65536]; // Increased from 1024 to 65536 to hold audio packets
            let mut last_cleanup = std::time::Instant::now();
            loop {
                match udp_clone.recv_from(&mut buf) {
                    Ok((size, src)) => {
                        let is_binary_ping = size == 32 && buf[0] == 0xFF && buf[1] == 0;
                        let is_text_ping = size >= 9 && &buf[0..9] == b"HIFI_PING";
                        
                        if is_binary_ping || is_text_ping {
                            listeners_clone.insert(src.ip(), (src.port(), std::time::Instant::now()));
                            
                            if is_binary_ping {
                                let t2 = hifi_core::dsp::get_time_us();
                                let mut pong = [0u8; 32];
                                pong[0] = 0xFF;
                                pong[1] = 1; // PONG
                                pong[8..16].copy_from_slice(&buf[8..16]); // echo back t1
                                pong[16..24].copy_from_slice(&t2.to_le_bytes()); // t2
                                let t3 = hifi_core::dsp::get_time_us();
                                pong[24..32].copy_from_slice(&t3.to_le_bytes()); // t3
                                let _ = udp_send_clone.send_to(&pong, src);
                            }
                            
                            if last_cleanup.elapsed().as_secs() > 300 {
                                listeners_clone.retain(|_, time| time.1.elapsed().as_secs() < 300);
                                last_cleanup = std::time::Instant::now();
                            }
                        } else if size >= 16 {
                            // Relay audio UDP packets from the Native WASAPI orchestrator to all listeners
                            // Forward to known Unicast listeners lock-free without heap allocation
                            for entry in listeners_clone.iter() {
                                let target = *entry.key();
                                let target_addr = std::net::SocketAddr::new(target, entry.value().0);
                                if entry.value().1.elapsed().as_secs() < 300 && target_addr != src {
                                    let _ = udp_send_clone.send_to(&buf[..size], target_addr);
                                }
                            }
                        }
                    }
                    Err(_) => {
                        // ignore UDP recv errors
                    }
                }
            }
        });
        info!("[OK] UDP Ping & Audio Relay Listener spawned on port 41234 on REAL-TIME Thread.");

        #[cfg(target_os = "windows")]
        {
            let udp_send_wasapi = udp.clone();
            let listeners_wasapi = state.native_listeners.clone();
            
            std::thread::spawn(move || {
                use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
                
                unsafe {
                    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
                    let thread_handle = GetCurrentThread();
                    let _ = SetThreadPriority(thread_handle, THREAD_PRIORITY_TIME_CRITICAL);
                }

                loop {
                    if listeners_wasapi.iter().all(|e| e.value().1.elapsed().as_secs() >= 300) {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        continue;
                    }

                    let host = cpal::host_from_id(cpal::HostId::Wasapi).unwrap_or_else(|_| cpal::default_host());
                    let device = match host.default_output_device() {
                        Some(d) => d,
                        None => {
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            continue;
                        }
                    };

                    let default_config = match device.default_output_config() {
                        Ok(c) => c,
                        Err(_) => {
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            continue;
                        }
                    };

                    let sample_rate = default_config.sample_rate();
                    let channels = default_config.channels() as usize;

                    let config = cpal::StreamConfig {
                        channels: channels as u16,
                        sample_rate,
                        buffer_size: cpal::BufferSize::Default,
                    };

                    let mut seq = 0u64;
                    let ssrc: u32 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos();
                    let udp_tx = udp_send_wasapi.clone();
                    let targets = listeners_wasapi.clone();
                    let sr_val = sample_rate.0;

                    let stream = device.build_input_stream(
                        &config,
                        move |data: &[f32], _| {
                            if data.is_empty() { return; }
                            
                            // Target format: Float32 (Tag 0x01), 2 channels (Stereo)
                            let frame_count = data.len() / channels;
                            let mut payload = Vec::with_capacity(frame_count * 8);
                            
                            if channels == 2 {
                                for &sample in data {
                                    payload.extend_from_slice(&sample.to_le_bytes());
                                }
                            } else if channels == 1 {
                                for &sample in data {
                                    payload.extend_from_slice(&sample.to_le_bytes());
                                    payload.extend_from_slice(&sample.to_le_bytes());
                                }
                            } else {
                                for chunk in data.chunks_exact(channels) {
                                    payload.extend_from_slice(&chunk[0].to_le_bytes());
                                    payload.extend_from_slice(&chunk[1].to_le_bytes());
                                }
                            }

                            let mut packet = Vec::new();
                            let ts = hifi_core::dsp::get_time_us();
                            hifi_core::packet::build_rtp_packet(
                                &mut packet,
                                0x01, // AudioFormat::Float32
                                sr_val,
                                seq,
                                ts,
                                ssrc,
                                &payload,
                                &None,
                            );
                            seq = seq.wrapping_add(1);

                            for entry in targets.iter() {
                                if entry.value().1.elapsed().as_secs() < 300 {
                                    let target_addr = std::net::SocketAddr::new(*entry.key(), entry.value().0);
                                    let _ = udp_tx.send_to(&packet, target_addr);
                                }
                            }
                        },
                        move |err| {
                            log::warn!("WASAPI loopback error: {}", err);
                        },
                        None,
                    );

                    if let Ok(s) = stream {
                        if s.play().is_ok() {
                            log::info!("✔ Windows WASAPI loopback audio stream ACTIVE to native listeners");
                            while listeners_wasapi.iter().any(|e| e.value().1.elapsed().as_secs() < 60) {
                                std::thread::sleep(std::time::Duration::from_millis(500));
                            }
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            });
        }
    }
    let coop_header = HeaderName::from_static("cross-origin-opener-policy");
    let coop_val = HeaderValue::from_static("same-origin");
    let coep_header = HeaderName::from_static("cross-origin-embedder-policy");
    let coep_val = HeaderValue::from_static("credentialless");
    let cache_header = HeaderName::from_static("cache-control");
    let cache_val = HeaderValue::from_static("no-cache, no-store, must-revalidate");

    let serve_dir = ServeDir::new("public");

    let app = Router::new()
        .route("/api/status", get(status_handler))
        .route("/api/metrics", get(metrics_handler))
        .route("/api/network-info", get(network_info_handler))
        .route("/api/ice-servers", get(ice_servers_handler))
        .route("/api/qr", get(qr_handler))
        .route("/api/receivers", get(receivers_handler))
        .route("/api/discover", get(discover_handler))
        .route("/api/register_receiver", get(register_receiver_handler))
        .route("/api/listeners", get(listeners_handler))
        .route("/ws", get(ws_handler))
        .route("/socket.io", get(ws_handler))
        .route("/socket.io/", get(ws_handler))
        .route("/socket.io/socket.io.js", get(|| async {
            // FIX(M7): socket.io.js is embedded at compile time via include_str!. Any
            // change to the file requires a server recompile. The file is served without
            // Content-Encoding compression and under the global no-cache header.
            // For production deployments, consider serving it from ServeDir instead.
            (
                [(axum::http::header::CONTENT_TYPE, "application/javascript")],
                include_str!("../../public/socket.io.js"),
            )
        }))
        .fallback_service(serve_dir)
        .layer(SetResponseHeaderLayer::overriding(coop_header, coop_val))
        .layer(SetResponseHeaderLayer::overriding(coep_header, coep_val))
        .layer(SetResponseHeaderLayer::overriding(cache_header, cache_val))
        .with_state(state);

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3000);

    let addr = SocketAddr::from(([0, 0, 0, 0], port));

    let socket = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    socket.set_nonblocking(true)?;
    #[cfg(not(target_os = "windows"))]
    socket.set_reuse_address(true)?;
    socket.set_nodelay(true)?;
    if let Err(e) = socket.set_recv_buffer_size(1_048_576) {
        warn!("Could not set 1MB SO_RCVBUF: {}", e);
    }
    if let Err(e) = socket.set_send_buffer_size(1_048_576) {
        warn!("Could not set 1MB SO_SNDBUF: {}", e);
    }
    socket.bind(&addr.into())?;
    socket.listen(1024)?;

    let listener = TcpListener::from_std(socket.into())?;
    info!("[OK] HiFi Rust Async Server listening on http://0.0.0.0:{}", port);
    info!("[OK] TCP_NODELAY enabled, 1MB Socket Buffers tuned, COOP/COEP headers injected.");

    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
