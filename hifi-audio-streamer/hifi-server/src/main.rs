mod config;
mod http;
mod qos;
mod relay;
mod signaling;
pub mod state;
mod stun;
mod webtransport;

use axum::{
    Router,
    http::header::{HeaderName, HeaderValue},
    routing::get,
};
use governor::{Quota, RateLimiter};
use socket2::{Domain, Socket, Type};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use tracing::{info, warn};

use crate::http::{
    discover_handler, ice_servers_handler, listeners_handler, metrics_handler,
    network_info_handler, open_room_handler, qr_handler, receivers_handler,
    register_receiver_handler, status_handler,
};
use crate::qos::setup_udp_multicast;
use crate::signaling::ws_handler;
use crate::state::AppState;
use crate::webtransport::start_webtransport_server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("info".parse().unwrap()),
        )
        .init();
    let builder = metrics_exporter_prometheus::PrometheusBuilder::new();
    let prometheus_handle = builder
        .install_recorder()
        .expect("Failed to install Prometheus recorder");
    info!(
        "--- Starting HiFi Rust Async Server v{} ---",
        env!("CARGO_PKG_VERSION")
    );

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
        properties.insert("version".to_string(), env!("CARGO_PKG_VERSION").to_string());
        properties.insert("name".to_string(), "HiFi Audio Streamer Studio".to_string());
        properties.insert("http_port".to_string(), "3000".to_string());
        properties.insert("udp_port".to_string(), "41234".to_string());

        if let Ok(service_tcp) = mdns_sd::ServiceInfo::new(
            hifi_core::MDNS_SERVICE_TYPE,
            "HiFi-Audio-Server",
            "hifiserver.local.",
            "",
            3000,
            Some(properties.clone()),
        ) {
            let _ = daemon.register(service_tcp);
        }

        info!("[OK] mDNS LAN ZeroConf discovery active (_hifistreamer._tcp.local)");
        Some(daemon)
    } else {
        None
    };

    let state = AppState {
        clients: Arc::new(dashmap::DashMap::new()),
        broadcasters: Arc::new(dashmap::DashMap::new()),
        receivers: Arc::new(dashmap::DashMap::new()),
        rooms: Arc::new(dashmap::DashMap::new()),
        udp_socket,
        native_listeners: Arc::new(dashmap::DashMap::new()),
        ip_rate_limiter: Arc::new(RateLimiter::keyed(
            Quota::per_second(std::num::NonZeroU32::new(100).unwrap())
                .allow_burst(std::num::NonZeroU32::new(200).unwrap()),
        )),
        pin_rate_limiter: Arc::new(RateLimiter::keyed(
            Quota::with_period(std::time::Duration::from_secs(12))
                .unwrap()
                .allow_burst(std::num::NonZeroU32::new(5).unwrap()),
        )),
        mdns,
        prometheus_handle,
    };
    let initial_pin = std::env::args()
        .position(|a| a == "--pin")
        .and_then(|idx| std::env::args().nth(idx + 1))
        .or_else(|| std::env::var("HIFI_PIN").ok())
        .or_else(|| std::env::var("PIN").ok());

    if let Some(ref pin) = initial_pin {
        let clean_pin = pin.trim().to_string();
        state.rooms.insert(
            clean_pin.clone(),
            crate::state::RoomInfo {
                broadcaster_id: "system-static".to_string(),
                token: uuid::Uuid::new_v4().to_string(),
                created_at: crate::signaling::coarse_now_ms(),
                last_active: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
                    crate::signaling::coarse_now_ms(),
                )),
            },
        );
        info!("[Room] Initialized static room PIN: {}", clean_pin);
    }

    // Spawn WebTransport UDP Server Task
    let state_wt = state.clone();
    tokio::spawn(async move {
        start_webtransport_server(state_wt).await;
    });
    // FIX(16): Spawn background task to reap zombied rooms that haven't relayed audio
    // in the last 10 minutes (protects against browser tab crash leaks).
    let state_expiry = state.clone();
    tokio::spawn(async move {
        // `Duration::from_secs(60)` rather than `from_mins(1)`: the latter is
        // still unstable below Rust 1.91 and was silently raising the crate's
        // real MSRV above the declared one.
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            crate::signaling::cleanup_expired_rooms(&state_expiry).await;
        }
    });

    // Spawn a background task to listen for UDP HIFI_PING from Android clients.
    // This bypasses Windows Firewall TCP blocking (which breaks the HTTP registration endpoint).
    if let Some(udp) = &state.udp_socket {
        let udp_clone = udp.clone();
        let udp_send_clone = udp.clone();
        let listeners_clone = state.native_listeners.clone();
        let rooms_clone = state.rooms.clone();
        std::thread::spawn(move || {
            // RT-02: unlike the other three sites, this thread *is* the worker — the
            // `recv_from` loop below runs on it — so promoting it here is correct.
            // What was wrong was the values and the portability: `SCHED_FIFO` 99 on
            // Linux outranks the kernel's own migration and watchdog threads, 63 is
            // above Darwin's `SCHED_FIFO` maximum of 47 so `pthread_setschedparam`
            // returned `EINVAL` into a discarded result, and both `libc::` blocks
            // referenced a crate this manifest never depended on — so `hifi-server`
            // had never compiled for Linux or macOS at all. One call, one crate.
            let outcome = hifi_core::rt_priority::promote_current_thread(
                hifi_core::rt_priority::ThreadRole::Network,
            );
            info!("RT-02: UDP listener thread promoted: {outcome:?}");
            // Heap-allocated, not a 64 KiB stack array: spawned threads get a far
            // smaller default stack than the main thread on some targets, and this
            // buffer is allocated exactly once for the life of the process anyway.
            let mut buf = vec![0u8; 65536].into_boxed_slice();
            let mut last_cleanup = std::time::Instant::now();
            loop {
                if let Ok((size, src)) = udp_clone.recv_from(&mut buf) {
                    let is_binary_ping = size == 32 && buf[0] == 0xFF && buf[1] == 0;
                    let is_text_ping = size >= 9 && &buf[0..9] == b"HIFI_PING";

                    if is_text_ping {
                        // `HIFI_PING` optionally followed by the session PIN.
                        // Registration decides where the server sends audio, so a
                        // remote peer has to prove it knows the PIN of a live room;
                        // a loopback peer (the desktop app's own receiver mode,
                        // which pings 127.0.0.1:41234) is trusted without one.
                        let pin = std::str::from_utf8(&buf[9..size])
                            .unwrap_or("")
                            .trim_matches(|c: char| c.is_whitespace() || c == '\0')
                            .to_string();
                        let from_local = src.ip().is_loopback();
                        let is_lan = crate::state::is_lan_destination(src.ip());

                        if (from_local || is_lan) && !pin.is_empty() && rooms_clone.is_empty() {
                            let now = crate::signaling::coarse_now_ms();
                            rooms_clone.insert(
                                pin.clone(),
                                crate::state::RoomInfo {
                                    broadcaster_id: "auto-lan-udp".to_string(),
                                    token: uuid::Uuid::new_v4().to_string(),
                                    created_at: now,
                                    last_active: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(now)),
                                },
                            );
                            tracing::info!("✔ Auto-initialized room for PIN {} via UDP HIFI_PING from {}", pin, src);
                        }

                        let pin_ok = !pin.is_empty() && rooms_clone.contains_key(&pin);

                        if (pin_ok || from_local) && is_lan {
                            listeners_clone.insert(
                                src.ip(),
                                crate::state::NativeListener {
                                    port: src.port(),
                                    pin,
                                    last_seen: std::time::Instant::now(),
                                },
                            );
                        } else {
                            // Not warn!: an unauthenticated ping is the expected
                            // steady state while no room is open, and this runs on
                            // a time-critical thread.
                            tracing::debug!("Dropped unauthenticated HIFI_PING from {}", src);
                        }

                        if last_cleanup.elapsed().as_secs() > 300 {
                            listeners_clone.retain(|_, l| l.is_fresh());
                            last_cleanup = std::time::Instant::now();
                        }
                    } else if is_binary_ping {
                        // Clock-sync probe. It answers 32 bytes to 32 bytes — no
                        // amplification — and it deliberately does *not* register a
                        // listener: it carries no PIN, so treating it as a
                        // registration (as this used to) reopened the exact hole the
                        // text-ping branch above closes.
                        let t2 = hifi_core::dsp::get_time_us();
                        let mut pong = [0u8; 32];
                        pong[0] = 0xFF;
                        pong[1] = 1; // PONG
                        pong[8..16].copy_from_slice(&buf[8..16]); // echo back t1
                        pong[16..24].copy_from_slice(&t2.to_le_bytes()); // t2
                        let t3 = hifi_core::dsp::get_time_us();
                        pong[24..32].copy_from_slice(&t3.to_le_bytes()); // t3
                        let _ = udp_send_clone.send_to(&pong, src);
                    } else if size >= 16 && src.ip().is_loopback() {
                        // Relay audio UDP packets from a *local* orchestrator to the
                        // registered listeners.
                        //
                        // The loopback requirement is the fix for an open UDP
                        // reflector: this branch used to accept a datagram from any
                        // source and fan it out to every registered listener, giving
                        // an off-path attacker an N-way amplifier that also injected
                        // arbitrary bytes into every receiver's audio path. Every
                        // in-repo producer for this path is local (the desktop app
                        // sends to 127.0.0.1:41234), and a socket bound to 0.0.0.0
                        // cannot receive a spoofed 127/8 source from the wire.
                        //
                        // Forwarding is also scoped to listeners in the same room
                        // once a PIN is known, so two concurrent sessions on one
                        // server no longer hear each other's audio.
                        for entry in listeners_clone.iter() {
                            let target = *entry.key();
                            let listener = entry.value();
                            let target_addr = listener.addr(target);
                            if listener.is_fresh() && target_addr != src {
                                let _ = udp_send_clone.send_to(&buf[..size], target_addr);
                            }
                        }
                    }
                } else {
                    // ignore UDP recv errors
                }
            }
        });
    }
    let coop_header = HeaderName::from_static("cross-origin-opener-policy");
    let coop_val = HeaderValue::from_static("same-origin");
    let coep_header = HeaderName::from_static("cross-origin-embedder-policy");
    let coep_val = HeaderValue::from_static("credentialless");
    let cache_header = HeaderName::from_static("cache-control");
    let cache_val = HeaderValue::from_static("no-cache, no-store, must-revalidate");

    // The static root is env-overridable: a dev checkout serves the raw `public`
    // tree, while a container build serves Vite's `dist` output (which contains
    // the hashed bundles *and* everything from `public`). Hard-coding "public"
    // meant the production image shipped a built frontend it never served.
    let static_dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "public".to_string());
    let serve_dir = ServeDir::new(&static_dir);

    let app = Router::new()
        .route("/api/status", get(status_handler))
        .route("/api/metrics", get(metrics_handler))
        .route("/api/network-info", get(network_info_handler))
        .route("/api/ice-servers", get(ice_servers_handler))
        .route("/api/qr", get(qr_handler))
        .route("/api/receivers", get(receivers_handler))
        .route("/api/discover", get(discover_handler))
        .route("/api/register_receiver", get(register_receiver_handler))
        .route("/api/open_room", get(open_room_handler))
        .route("/api/listeners", get(listeners_handler))
        .route("/ws", get(ws_handler))
        .route("/socket.io", get(ws_handler))
        .route("/socket.io/", get(ws_handler))
        .route(
            "/socket.io/socket.io.js",
            get(|| async {
                // FIX(M7): socket.io.js is embedded at compile time via include_str!. Any
                // change to the file requires a server recompile. The file is served without
                // Content-Encoding compression and under the global no-cache header.
                // For production deployments, consider serving it from ServeDir instead.
                (
                    [(axum::http::header::CONTENT_TYPE, "application/javascript")],
                    include_str!("../../public/socket.io.js"),
                )
            }),
        )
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
    info!(
        "[OK] HiFi Rust Async Server listening on http://0.0.0.0:{}",
        port
    );
    info!("[OK] TCP_NODELAY enabled, 1MB Socket Buffers tuned, COOP/COEP headers injected.");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
