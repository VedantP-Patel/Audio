mod config;
mod http;
mod qos;
mod relay;
mod signaling;
mod webtransport;

use axum::{
    http::header::{HeaderName, HeaderValue},
    routing::get,
    Router,
};
use governor::{Quota, RateLimiter};
use log::{info, warn};
use socket2::{Domain, Socket, Type};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::RwLock;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::config::MULTICAST_ADDR;
use crate::qos::setup_udp_multicast;
use crate::signaling::{ws_handler, AppState};
use crate::http::{discover_handler, ice_servers_handler, metrics_handler, network_info_handler, qr_handler, receivers_handler, status_handler, register_receiver_handler, listeners_handler};
use crate::webtransport::start_webtransport_server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();
    let builder = metrics_exporter_prometheus::PrometheusBuilder::new();
    let prometheus_handle = builder.install_recorder().expect("Failed to install Prometheus recorder");
    info!("Ã¢â€â‚¬Ã¢â€â‚¬ Starting HiFi Rust Async Server v9.0.0 Ã¢â€â‚¬Ã¢â€â‚¬");

    let udp_socket = match setup_udp_multicast().await {
        Ok(s) => {
            info!("Ã¢Å“â€ UDP Multicast broadcast engine running on {} (DSCP 0xB8 Voice QoS)", MULTICAST_ADDR);
            Some(Arc::new(s))
        }
        Err(e) => {
            warn!("UDP Multicast setup warning: {}", e);
            None
        }
    };

    let state = AppState {
        clients: Arc::new(RwLock::new(HashMap::new())),
        broadcasters: Arc::new(RwLock::new(HashMap::new())),
        receivers: Arc::new(RwLock::new(HashMap::new())),
        rooms: Arc::new(RwLock::new(HashMap::new())),
        udp_socket,
        native_listeners: Arc::new(dashmap::DashMap::new()),
        ip_rate_limiter: Arc::new(RateLimiter::keyed(Quota::per_second(std::num::NonZeroU32::new(10).unwrap()).allow_burst(std::num::NonZeroU32::new(20).unwrap()))),
        prometheus_handle,
    };

    // Spawn WebTransport UDP Server Task
    let state_wt = state.clone();
    tokio::spawn(async move {
        start_webtransport_server(state_wt).await;
    });

    // Spawn mDNS LAN Zero-Configuration Discovery Daemon
    tokio::task::spawn_blocking(|| {
        if let Ok(mdns) = mdns_sd::ServiceDaemon::new() {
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
                let _ = mdns.register(service_tcp);
            }

            if let Ok(service_udp) = mdns_sd::ServiceInfo::new(
                "_hifi-streamer._udp.local.",
                "HiFi-Audio-Server-UDP",
                "hifiserver.local.",
                "",
                41234,
                Some(properties),
            ) {
                let _ = mdns.register(service_udp);
            }

            info!("✔ mDNS LAN ZeroConf discovery active (_hifistreamer._tcp & _hifi-streamer._udp)");
            Box::leak(Box::new(mdns));
        }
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
                        if size >= 9 && &buf[0..9] == b"HIFI_PING" {
                            listeners_clone.insert(src, std::time::Instant::now());
                            if last_cleanup.elapsed().as_secs() > 60 {
                                listeners_clone.retain(|_, time| time.elapsed().as_secs() < 60);
                                last_cleanup = std::time::Instant::now();
                            }
                        } else if size >= 16 {
                            // Relay audio UDP packets from the Native WASAPI orchestrator to all listeners
                            // Forward via Multicast
                            let _ = udp_send_clone.send_to(&buf[..size], MULTICAST_ADDR);
                            
                            // Forward to known Unicast listeners lock-free without heap allocation
                            for entry in listeners_clone.iter() {
                                let target = *entry.key();
                                if entry.value().elapsed().as_secs() < 60 && (target.ip() != src.ip() || target.port() != src.port()) {
                                    let _ = udp_send_clone.send_to(&buf[..size], target);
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
        info!("âœ” UDP Ping & Audio Relay Listener spawned on port 41234 on REAL-TIME Thread.");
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
    info!("Ã¢Å“â€ HiFi Rust Async Server listening on http://0.0.0.0:{}", port);
    info!("Ã¢Å“â€ TCP_NODELAY enabled, 1MB Socket Buffers tuned, COOP/COEP headers injected.");

    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
