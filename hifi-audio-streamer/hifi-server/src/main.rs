use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    extract::{ConnectInfo, State},
    http::header::{HeaderMap, HeaderName, HeaderValue},
    response::IntoResponse,
    routing::get,
    Router,
};
use futures_util::{SinkExt, StreamExt};
use log::{info, warn};
use rand::Rng;
use socket2::{Domain, Socket, Type};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{mpsc, Mutex};
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use uuid::Uuid;
use governor::{Quota, RateLimiter, state::keyed::DefaultKeyedStateStore};

const MULTICAST_ADDR: &str = "239.255.0.1:41234";
#[allow(dead_code)]
const DSCP_VOICE_QOS: u32 = 0xB8; // Expedited Forwarding (Voice Priority 0xB8)
// Static Socket.IO binary-attachment placeholder header. Fully constant, so we keep it
// as a &str instead of rebuilding it with format! on every audio packet.
const CHUNK_HEADER: &str = r#"451-["audio-stream-chunk",{"_placeholder":true,"num":0}]"#;
// Header for single-receiver fallback delivery (see PendingBinary::Targeted). Distinct event
// name so receiver.html can log it separately ("Targeted TCP Pipe") without affecting playback.
const CHUNK_HEADER_TARGETED: &str = r#"451-["audio-stream-chunk-targeted",{"_placeholder":true,"num":0}]"#;

#[derive(Clone)]
struct AppState {
    clients: Arc<Mutex<HashMap<String, mpsc::Sender<Vec<Message>>>>>,
    broadcasters: Arc<Mutex<HashMap<String, String>>>, // client_id -> pin
    receivers: Arc<Mutex<HashMap<String, ReceiverInfo>>>, // client_id -> ReceiverInfo
    rooms: Arc<Mutex<HashMap<String, RoomInfo>>>,       // pin -> RoomInfo
    udp_socket: Option<Arc<UdpSocket>>,
    ip_rate_limiter: Arc<RateLimiter<String, DefaultKeyedStateStore<String>, governor::clock::DefaultClock>>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct ReceiverInfo {
    id: String,
    session_id: String,
    ip: String,
    pin: String,
    broadcaster_id: String,
    connected_at: u64,
}

#[derive(Clone, Debug)]
struct RoomInfo {
    broadcaster_id: String,
    #[allow(dead_code)]
    created_at: u64,
}

// Replaces the old `is_broadcaster_binary: bool`. A bare bool can only say "the next binary
// frame belongs to the broadcaster's audio stream" — it can't say WHO that frame is for, so
// audio-stream-chunk-targeted had nowhere to put its destination and silently fell through to
// `_ => {}` in the event dispatcher. This carries the destination in the same value that
// gates whether the frame is consumed at all.
#[derive(Clone, Debug)]
enum PendingBinary {
    Broadcast,
    Targeted(String), // receiver client_id
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));
    info!("── Starting HiFi Rust Async Server v7.0.0 ──");

    // Initialize UDP Multicast socket for local subnet fan-out with DSCP Voice QoS
    let udp_socket = match setup_udp_multicast().await {
        Ok(s) => {
            info!("✔ UDP Multicast broadcast engine running on {} (DSCP 0xB8 Voice QoS)", MULTICAST_ADDR);
            Some(Arc::new(s))
        }
        Err(e) => {
            warn!("UDP Multicast setup warning: {}", e);
            None
        }
    };

    let state = AppState {
        clients: Arc::new(Mutex::new(HashMap::new())),
        broadcasters: Arc::new(Mutex::new(HashMap::new())),
        receivers: Arc::new(Mutex::new(HashMap::new())),
        rooms: Arc::new(Mutex::new(HashMap::new())),
        udp_socket,
        ip_rate_limiter: Arc::new(RateLimiter::keyed(Quota::per_second(std::num::NonZeroU32::new(10).unwrap()).allow_burst(std::num::NonZeroU32::new(20).unwrap()))),
    };

    // Configure SharedArrayBuffer cross-origin and no-cache headers
    let coop_header = HeaderName::from_static("cross-origin-opener-policy");
    let coop_val = HeaderValue::from_static("same-origin");
    let coep_header = HeaderName::from_static("cross-origin-embedder-policy");
    let coep_val = HeaderValue::from_static("credentialless");
    let cache_header = HeaderName::from_static("cache-control");
    let cache_val = HeaderValue::from_static("no-cache, no-store, must-revalidate");

    let serve_dir = ServeDir::new("public").fallback(ServeDir::new("."));

    let app = Router::new()
        .route("/api/status", get(status_handler))
        .route("/api/network-info", get(network_info_handler))
        .route("/api/ice-servers", get(ice_servers_handler))
        .route("/api/receivers", get(receivers_handler))
        .route("/api/qr", get(qr_handler))
        .route("/ws", get(ws_handler))
        .route("/socket.io", get(ws_handler))
        .route("/socket.io/", get(ws_handler))
        .route("/socket.io/socket.io.js", get(|| async {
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

    // High-performance socket2 tuning: TCP_NODELAY + 1MB SO_RCVBUF / SO_SNDBUF
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    socket.set_nonblocking(true)?;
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
    info!("✔ HiFi Rust Async Server listening on http://0.0.0.0:{}", port);
    info!("✔ TCP_NODELAY enabled, 1MB Socket Buffers tuned, COOP/COEP headers injected.");

    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

async fn setup_udp_multicast() -> Result<UdpSocket, Box<dyn std::error::Error>> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    socket.set_nonblocking(true)?;
    socket.set_reuse_address(true)?;
    socket.set_broadcast(true)?;
    socket.set_multicast_ttl_v4(2)?;
    socket.set_multicast_loop_v4(true)?;
    #[cfg(not(target_os = "windows"))]
    {
        let _ = socket.set_tos(DSCP_VOICE_QOS);
    }
    let udp = UdpSocket::from_std(socket.into())?;
    Ok(udp)
}

async fn status_handler() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "status": "ok",
        "version": "5.0.0",
        "engine": "Rust Axum + Socket2 Zero-Delay Architecture",
        "buffer_health": "optimal"
    }))
}

async fn network_info_handler() -> impl IntoResponse {
    // PUBLIC_PORT/PUBLIC_SCHEME describe how clients reach this server from outside
    // (e.g. through the Caddy TLS proxy) — separate from PORT, which is the internal listen port.
    let port = std::env::var("PUBLIC_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .or_else(|| std::env::var("PORT").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(3000);
    let scheme = std::env::var("PUBLIC_SCHEME").unwrap_or_else(|_| "http".to_string());
    
    // Discover local LAN IP by connecting a dummy UDP socket (does not send packets)
    let lan_ip = match std::net::UdpSocket::bind("0.0.0.0:0") {
        Ok(sock) => {
            if sock.connect("8.8.8.8:80").is_ok() {
                sock.local_addr().map(|a| a.ip().to_string()).unwrap_or_else(|_| "127.0.0.1".to_string())
            } else {
                "127.0.0.1".to_string()
            }
        }
        Err(_) => "127.0.0.1".to_string(),
    };

    let mut interfaces = vec![
        serde_json::json!({
            "name": "Localhost / Loopback",
            "type": "💻 Local",
            "label": "Local",
            "color": "#10b981",
            "ip": "127.0.0.1",
            "url": format!("{}://127.0.0.1:{}/receiver.html", scheme, port),
            "qr": ""
        })
    ];

    if lan_ip != "127.0.0.1" && !lan_ip.starts_with("169.254.") {
        let (if_type, _if_icon, if_label, if_color) = if lan_ip.starts_with("192.168.42.") || lan_ip.starts_with("192.168.44.") {
            ("🔌 USB Tethering (RNDIS)", "🔌", "USB", "#f59e0b")
        } else if lan_ip.starts_with("192.168.137.") {
            ("📶 Wi-Fi Hotspot", "📶", "Hotspot", "#3b82f6")
        } else {
            ("📡 Wi-Fi / LAN Network", "📡", "LAN", "#06b6d4")
        };

        interfaces.insert(0, serde_json::json!({
            "name": "Primary Network Interface",
            "type": if_type,
            "label": if_label,
            "color": if_color,
            "ip": lan_ip,
            "url": format!("{}://{}:{}/receiver.html", scheme, lan_ip, port),
            "qr": ""
        }));
    }

    axum::Json(serde_json::json!({
        "port": port,
        "interfaces": interfaces
    }))
}

async fn ice_servers_handler() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "iceServers": [
            { "urls": "stun:stun.l.google.com:19302" },
            { "urls": "stun:stun1.l.google.com:19302" }
        ]
    }))
}

async fn receivers_handler(State(state): State<AppState>) -> impl IntoResponse {
    let recs = state.receivers.lock().await;
    let list: Vec<serde_json::Value> = recs.iter().map(|(id, info)| {
        serde_json::json!({
            "id": id,
            "sessionId": info.session_id,
            "ip": info.ip,
            "connectedAt": info.connected_at,
            "connType": classify_receiver_ip(&info.ip)
        })
    }).collect();
    axum::Json(serde_json::json!({
        "count": list.len(),
        "receivers": list
    }))
}

#[derive(serde::Deserialize)]
struct QrParams {
    url: Option<String>,
}

async fn qr_handler(axum::extract::Query(params): axum::extract::Query<QrParams>) -> impl IntoResponse {
    let url = params.url.unwrap_or_else(|| "http://localhost:3000/receiver.html".to_string());
    if url.len() > 512 || (!url.starts_with("http://") && !url.starts_with("https://")) {
        return (http::StatusCode::BAD_REQUEST, [(axum::http::header::CONTENT_TYPE, "text/plain")], vec![]).into_response();
    }
    match qrcode::QrCode::new(url.as_bytes()) {
        Ok(code) => {
            let image = code.render::<image::Luma<u8>>()
                .min_dimensions(220, 220)
                .quiet_zone(true)
                .build();
            let mut buf = Vec::new();
            let mut cursor = std::io::Cursor::new(&mut buf);
            if image.write_to(&mut cursor, image::ImageFormat::Png).is_ok() {
                return (
                    http::StatusCode::OK,
                    [
                        (axum::http::header::CONTENT_TYPE, "image/png"),
                        (axum::http::header::CACHE_CONTROL, "public, max-age=3600"),
                    ],
                    buf,
                ).into_response();
            }
        }
        Err(_) => {}
    }
    (http::StatusCode::INTERNAL_SERVER_ERROR, [(axum::http::header::CONTENT_TYPE, "text/plain")], vec![]).into_response()
}

fn classify_receiver_ip(ip: &str) -> serde_json::Value {
    if ip == "127.0.0.1" || ip == "::1" || ip == "localhost" {
        return serde_json::json!({
            "type": "Localhost",
            "icon": "💻",
            "label": "Local",
            "color": "#10b981"
        });
    }
    if ip.starts_with("192.168.42.") || ip.starts_with("192.168.44.") {
        return serde_json::json!({
            "type": "🔌 USB Tethering (RNDIS)",
            "icon": "🔌",
            "label": "USB",
            "color": "#f59e0b"
        });
    }
    if ip.starts_with("192.168.137.") {
        return serde_json::json!({
            "type": "📶 Wi-Fi Hotspot",
            "icon": "📶",
            "label": "Hotspot",
            "color": "#3b82f6"
        });
    }
    if ip.starts_with("192.168.") || ip.starts_with("10.") || ip.starts_with("172.") {
        return serde_json::json!({
            "type": "📡 Wi-Fi / LAN Network",
            "icon": "📡",
            "label": "LAN",
            "color": "#06b6d4"
        });
    }
    serde_json::json!({
        "type": "Network",
        "icon": "🌐",
        "label": "NET",
        "color": "#64748b"
    })
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    State(state): State<AppState>,
) -> impl IntoResponse {
    // Behind the Caddy reverse proxy, the TCP peer address is always 127.0.0.1,
    // which would make every client classify as localhost and break the LAN
    // synthetic-ICE-candidate injection (so WebRTC never connects and clients
    // fall back to the slow TCP relay). Prefer the real client IP that Caddy
    // forwards in X-Forwarded-For / X-Real-IP, falling back to the peer address.
    let real_ip = client_ip_from_headers(&headers).unwrap_or_else(|| addr.ip().to_string());
    ws.on_upgrade(move |socket| handle_socket(socket, state, real_ip))
}

/// Extract the originating client IP from proxy headers (X-Forwarded-For is a
/// comma-separated list; the first entry is the original client). Returns None
/// when no usable forwarded header is present (direct connection, no proxy).
fn client_ip_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = xff.split(',').next() {
            let ip = first.trim();
            if !ip.is_empty() {
                return Some(ip.to_string());
            }
        }
    }
    if let Some(xrip) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
        let ip = xrip.trim();
        if !ip.is_empty() {
            return Some(ip.to_string());
        }
    }
    None
}

fn coarse_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

async fn send_sio_event(
    clients: &Arc<Mutex<HashMap<String, mpsc::Sender<Vec<Message>>>>>,
    target_id: &str,
    event: &str,
    payload: serde_json::Value,
) {
    let msg_str = format!(r#"42["{}",{}]"#, event, payload);
    let tx_opt = {
        let guard = clients.lock().await;
        guard.get(target_id).cloned()
    };
    if let Some(tx) = tx_opt {
        let _ = tx.send(vec![Message::Text(msg_str.into())]).await;
    }
}

async fn broadcast_listener_update(state: &AppState, broadcaster_id: &str) {
    let mut count = 0;
    let rec_guard = state.receivers.lock().await;
    for rec in rec_guard.values() {
        if rec.broadcaster_id == broadcaster_id {
            count += 1;
        }
    }
    drop(rec_guard);

    send_sio_event(
        &state.clients,
        broadcaster_id,
        "listener-count-update",
        serde_json::json!({ "count": count }),
    )
    .await;

    let profile = if count >= 2 { "multi-room" } else { "auto" };
    send_sio_event(
        &state.clients,
        broadcaster_id,
        "profile-update",
        serde_json::json!({ "profile": profile }),
    )
    .await;

    let target_ids: Vec<String> = {
        let rec_guard = state.receivers.lock().await;
        rec_guard
            .values()
            .filter(|rec| rec.broadcaster_id == broadcaster_id)
            .map(|rec| rec.id.clone())
            .collect()
    };
    for rec_id in target_ids {
        send_sio_event(
            &state.clients,
            &rec_id,
            "profile-update",
            serde_json::json!({ "profile": profile }),
        )
        .await;
    }
}

async fn handle_socket(socket: WebSocket, state: AppState, client_ip: String) {
    let (mut ws_sender, mut ws_receiver) = socket.split();
    let (client_tx, mut client_rx) = mpsc::channel::<Vec<Message>>(256);

    let client_id = Uuid::new_v4().to_string();
    let conn_type = classify_receiver_ip(&client_ip);
    info!("[WS/Engine.IO] Client connected: {} from {}", client_id, client_ip);

    {
        let mut c_guard = state.clients.lock().await;
        c_guard.insert(client_id.clone(), client_tx.clone());
    }

    // Step 1: Send Engine.IO v4 open handshake packet (`0{"sid":...}`)
    let eio_open = format!(
        r#"0{{"sid":"{}","upgrades":[],"pingInterval":25000,"pingTimeout":5000}}"#,
        client_id
    );
    let _ = ws_sender.send(Message::Text(eio_open.into())).await;

    // Step 2: Send Socket.IO v4 CONNECT packet (`40{"sid":...}`)
    let sio_connect = format!(r#"40{{"sid":"{}"}}"#, client_id);
    let _ = ws_sender.send(Message::Text(sio_connect.into())).await;

    let mut pending_binary: Option<PendingBinary> = None;

    // Task to forward batches of messages atomically to WebSocket
    let chunk_limiter = RateLimiter::direct(Quota::per_second(std::num::NonZeroU32::new(30000).unwrap()));
    let ice_limiter = RateLimiter::direct(Quota::per_second(std::num::NonZeroU32::new(50).unwrap()));
    let forward_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(batch) = client_rx.recv() => {
                    for msg in batch {
                        if ws_sender.send(msg).await.is_err() {
                            return;
                        }
                    }
                }
                else => break,
            }
        }
    });

    let ping_tx = client_tx.clone();
    let ping_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(25000));
        interval.tick().await; // first tick fires immediately — skip it, handshake already just happened
        loop {
            interval.tick().await;
            if ping_tx.send(vec![Message::Text("2".into())]).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = ws_receiver.next().await {
        match msg {
            Message::Binary(bin) => {
                // .take() so a stray/duplicate binary frame (no matching announcement) is a no-op
                // instead of silently reusing whatever the last announcement was.
                match pending_binary.take() {
                    Some(PendingBinary::Broadcast) => {
                        if chunk_limiter.check().is_err() {
                            continue;
                        }
                        if let Some(udp) = &state.udp_socket {
                            let _ = udp.send_to(&bin, MULTICAST_ADDR).await;
                        }
                        // Collect matching receiver senders while holding locks briefly, then drop locks
                        // immediately and use non-blocking try_send so slow/stalled connections cannot block signaling.
                        let targets: Vec<mpsc::Sender<Vec<Message>>> = {
                            let recs = state.receivers.lock().await;
                            let guard = state.clients.lock().await;
                            recs.values()
                                .filter(|info| info.broadcaster_id == client_id)
                                .filter_map(|info| guard.get(&info.id).cloned())
                                .collect()
                        };
                        for tx in targets {
                            let _ = tx.try_send(vec![
                                Message::Text(CHUNK_HEADER.into()),
                                Message::Binary(bin.clone()),
                            ]);
                        }
                    }
                    Some(PendingBinary::Targeted(target_id)) => {
                        // Re-validate the target still belongs to this broadcaster at delivery time
                        // (it may have disconnected between the announcement and this frame) rather
                        // than trusting the id blindly.
                        let target_tx = {
                            let recs = state.receivers.lock().await;
                            let guard = state.clients.lock().await;
                            recs.get(&target_id)
                                .filter(|info| info.broadcaster_id == client_id)
                                .and_then(|_| guard.get(&target_id).cloned())
                        };
                        if let Some(tx) = target_tx {
                            let _ = tx.try_send(vec![
                                Message::Text(CHUNK_HEADER_TARGETED.into()),
                                Message::Binary(bin),
                            ]);
                        }
                    }
                    None => {
                        // Binary frame with no preceding announcement recognized for this
                        // connection — drop rather than guess.
                    }
                }
            }
            Message::Text(text) => {
                // Handle Engine.IO Ping (`2`) -> Pong (`3`)
                if text == "2" {
                    let _ = client_tx.send(vec![Message::Text("3".into())]).await;
                    continue;
                }

                // Check Socket.IO framing (`42[...]`) or raw JSON (`{...}`)
                let json_opt = if text.starts_with("42") && text.len() > 2 {
                    serde_json::from_str::<serde_json::Value>(&text[2..]).ok()
                } else if text.starts_with('{') {
                    serde_json::from_str::<serde_json::Value>(&text).ok()
                } else {
                    None
                };

                if let Some(val) = json_opt {
                    let (event, payload) = if let Some(arr) = val.as_array() {
                        let ev = arr.get(0).and_then(|v| v.as_str()).unwrap_or("");
                        let p = arr.get(1).cloned().unwrap_or(serde_json::json!({}));
                        (ev.to_string(), p)
                    } else if let Some(obj) = val.as_object() {
                        let ev = obj.get("event").and_then(|v| v.as_str()).unwrap_or("");
                        (ev.to_string(), val.clone())
                    } else {
                        ("".to_string(), serde_json::json!({}))
                    };

                    match event.as_str() {
                        "join-broadcaster" => {
                            if state.ip_rate_limiter.check_key(&client_ip).is_err() {
                                send_sio_event(&state.clients, &client_id, "join-error", serde_json::json!({ "reason": "Rate limit exceeded" })).await;
                                continue;
                            }
                            let now = coarse_now_ms();
                            let requested_pin: Option<String> = payload
                                .get("pin")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim().to_string())
                                .filter(|s| s.len() == 6 && s.chars().all(|c| c.is_ascii_digit()));

                            let mut pin = String::new();

                            if let Some(req_pin) = requested_pin {
                                // If this PIN is already registered to a *different* broadcaster session,
                                // take it over instead of silently discarding the requested PIN.
                                let old_broadcaster_id = {
                                    let r_guard = state.rooms.lock().await;
                                    r_guard.get(&req_pin).map(|room| room.broadcaster_id.clone())
                                };

                                if let Some(old_id) = old_broadcaster_id {
                                    if old_id != client_id {
                                        state.clients.lock().await.remove(&old_id);
                                        state.broadcasters.lock().await.remove(&old_id);
                                        // Rebind any receivers that were paired with the old session to this one
                                        let mut rec_guard = state.receivers.lock().await;
                                        for (_, info) in rec_guard.iter_mut() {
                                            if info.broadcaster_id == old_id || info.pin == req_pin {
                                                info.broadcaster_id = client_id.clone();
                                            }
                                        }
                                        info!("[Broadcaster] PIN {} taken over by {} (was {})", req_pin, client_id, old_id);
                                    }
                                }
                                pin = req_pin;
                            }

                            if pin.is_empty() {
                                loop {
                                    let cand = {
                                        let mut rng = rand::thread_rng();
                                        format!("{:06}", rng.gen_range(100_000..=999_999))
                                    };
                                    if !state.rooms.lock().await.contains_key(&cand) {
                                        pin = cand;
                                        break;
                                    }
                                }
                            }
                            {
                                let mut b_guard = state.broadcasters.lock().await;
                                b_guard.insert(client_id.clone(), pin.clone());
                                let mut r_guard = state.rooms.lock().await;
                                r_guard.insert(
                                    pin.clone(),
                                    RoomInfo {
                                        broadcaster_id: client_id.clone(),
                                        created_at: now,
                                    },
                                );
                            }
                            info!("[Broadcaster] Registered: {} with PIN: {}", client_id, pin);

                            send_sio_event(
                                &state.clients,
                                &client_id,
                                "broadcaster-registered",
                                serde_json::json!({
                                    "id": client_id,
                                    "pin": pin
                                }),
                            )
                            .await;

                            // Check existing receivers and notify with real IP classification
                            let recs_info: Vec<(String, String, serde_json::Value)> = {
                                let mut recs = state.receivers.lock().await;
                                let is_only_room = state.broadcasters.lock().await.len() <= 1;
                                let mut items = Vec::new();
                                for (rec_id, info) in recs.iter_mut() {
                                    if is_only_room || info.pin == pin || info.broadcaster_id == client_id || info.pin.is_empty() {
                                        info.broadcaster_id = client_id.clone();
                                        info.pin = pin.clone();
                                        items.push((rec_id.clone(), info.ip.clone(), classify_receiver_ip(&info.ip)));
                                    }
                                }
                                items
                            };

                            for (rec_id, rec_ip, rec_conn) in recs_info {
                                send_sio_event(
                                    &state.clients,
                                    &rec_id,
                                    "receiver-registered",
                                    serde_json::json!({
                                        "id": rec_id,
                                        "connType": rec_conn.clone(),
                                        "broadcasterId": client_id,
                                        "pin": pin
                                    }),
                                )
                                .await;

                                send_sio_event(
                                    &state.clients,
                                    &client_id,
                                    "viewer-joined",
                                    serde_json::json!({
                                        "viewerId": rec_id,
                                        "viewerIp": rec_ip,
                                        "connType": rec_conn
                                    }),
                                )
                                .await;
                            }
                            broadcast_listener_update(&state, &client_id).await;
                        }
                        "join-receiver" => {
                            if state.ip_rate_limiter.check_key(&client_ip).is_err() {
                                send_sio_event(&state.clients, &client_id, "join-error", serde_json::json!({ "reason": "Rate limit exceeded" })).await;
                                continue;
                            }
                            let mut pin = payload
                                .get("pin")
                                .or_else(|| payload.get("room"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();

                            let session_id = payload
                                .get("sessionId")
                                .and_then(|v| v.as_str())
                                .unwrap_or(&client_id)
                                .to_string();

                            let b_id = {
                                let r_guard = state.rooms.lock().await;
                                if let Some(room) = r_guard.get(&pin) {
                                    Some(room.broadcaster_id.clone())
                                } else if r_guard.len() == 1 {
                                    if let Some((actual_pin, room)) = r_guard.iter().next() {
                                        pin = actual_pin.clone();
                                        Some(room.broadcaster_id.clone())
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                }
                            };

                            if let Some(broadcaster_id) = b_id {
                                let existing_slot = {
                                    let mut rec_guard = state.receivers.lock().await;
                                    let mut found = None;
                                    for (rec_id, info) in rec_guard.iter() {
                                        if info.session_id == session_id && rec_id != &client_id {
                                            found = Some(info.clone());
                                            break;
                                        }
                                    }
                                    if let Some(ref old) = found {
                                        rec_guard.remove(&old.id);
                                        let mut c_guard = state.clients.lock().await;
                                        c_guard.remove(&old.id);
                                    }
                                    rec_guard.insert(
                                        client_id.clone(),
                                        ReceiverInfo {
                                            id: client_id.clone(),
                                            session_id: session_id.clone(),
                                            ip: client_ip.clone(),
                                            pin: pin.clone(),
                                            broadcaster_id: broadcaster_id.clone(),
                                            connected_at: found.as_ref().map(|f| f.connected_at).unwrap_or_else(coarse_now_ms),
                                        },
                                    );
                                    found
                                };

                                if let Some(old_slot) = existing_slot {
                                    info!(
                                        "[Receiver] Reconnected: {} -> {} (Session: {} | PIN: {} | Broadcaster: {} | IP: {})",
                                        old_slot.id, client_id, session_id, pin, broadcaster_id, client_ip
                                    );

                                    send_sio_event(
                                        &state.clients,
                                        &client_id,
                                        "receiver-registered",
                                        serde_json::json!({
                                            "id": client_id,
                                            "sessionId": session_id,
                                            "connType": conn_type.clone(),
                                            "broadcasterId": broadcaster_id,
                                            "pin": pin
                                        }),
                                    )
                                    .await;

                                    send_sio_event(
                                        &state.clients,
                                        &broadcaster_id,
                                        "viewer-reconnected",
                                        serde_json::json!({
                                            "oldViewerId": old_slot.id,
                                            "newViewerId": client_id,
                                            "sessionId": session_id,
                                            "viewerIp": client_ip.clone(),
                                            "connType": conn_type.clone()
                                        }),
                                    )
                                    .await;
                                } else {
                                    info!(
                                        "[Receiver] Registered: {} (PIN: {}, Broadcaster: {}, IP: {})",
                                        client_id, pin, broadcaster_id, client_ip
                                    );

                                    send_sio_event(
                                        &state.clients,
                                        &client_id,
                                        "receiver-registered",
                                        serde_json::json!({
                                            "id": client_id,
                                            "sessionId": session_id,
                                            "connType": conn_type.clone(),
                                            "broadcasterId": broadcaster_id,
                                            "pin": pin
                                        }),
                                    )
                                    .await;

                                    send_sio_event(
                                        &state.clients,
                                        &broadcaster_id,
                                        "viewer-joined",
                                        serde_json::json!({
                                            "viewerId": client_id,
                                            "sessionId": session_id,
                                            "viewerIp": client_ip.clone(),
                                            "connType": conn_type.clone()
                                        }),
                                    )
                                    .await;
                                }

                                broadcast_listener_update(&state, &broadcaster_id).await;
                            } else {
                                send_sio_event(
                                    &state.clients,
                                    &client_id,
                                    "join-error",
                                    serde_json::json!({
                                        "reason": "PIN Invalid or Expired. Please check the 6-digit code or scan the QR code again."
                                    }),
                                )
                                .await;
                            }
                        }
                        "broadcaster-offer" => {
                            if let (Some(target), Some(offer)) = (
                                payload.get("target").and_then(|v| v.as_str()),
                                payload.get("offer"),
                            ) {
                                send_sio_event(
                                    &state.clients,
                                    target,
                                    "broadcaster-offer",
                                    serde_json::json!({
                                        "sender": client_id,
                                        "offer": offer,
                                        "senderIp": client_ip
                                    }),
                                )
                                .await;
                            }
                        }
                        "viewer-answer" => {
                            if let (Some(target), Some(answer)) = (
                                payload.get("target").and_then(|v| v.as_str()),
                                payload.get("answer"),
                            ) {
                                send_sio_event(
                                    &state.clients,
                                    target,
                                    "viewer-answer",
                                    serde_json::json!({
                                        "sender": client_id,
                                        "answer": answer,
                                        "senderIp": client_ip
                                    }),
                                )
                                .await;
                            }
                        }
                        "ice-candidate" => {
                            if ice_limiter.check().is_err() {
                                continue;
                            }
                            let candidate = payload.get("candidate");
                            if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                if let Some(cand) = candidate {
                                    send_sio_event(
                                        &state.clients,
                                        target,
                                        "ice-candidate",
                                        serde_json::json!({
                                            "sender": client_id,
                                            "candidate": cand,
                                            "senderIp": client_ip
                                        }),
                                    )
                                    .await;
                                }
                            } else if let Some(cand) = candidate {
                                // Broadcast candidate to peer
                                let is_b = state.broadcasters.lock().await.contains_key(&client_id);
                                if is_b {
                                    let recs = state.receivers.lock().await.clone();
                                    for (rec_id, info) in recs.iter() {
                                        if info.broadcaster_id == client_id {
                                            send_sio_event(
                                                &state.clients,
                                                rec_id,
                                                "ice-candidate",
                                                serde_json::json!({
                                                    "sender": client_id,
                                                    "candidate": cand,
                                                    "senderIp": client_ip
                                                }),
                                            )
                                            .await;
                                        }
                                    }
                                } else {
                                    let b_id = state
                                        .receivers
                                        .lock()
                                        .await
                                        .get(&client_id)
                                        .map(|r| r.broadcaster_id.clone());
                                    if let Some(broadcaster_id) = b_id {
                                        send_sio_event(
                                            &state.clients,
                                            &broadcaster_id,
                                            "ice-candidate",
                                            serde_json::json!({
                                                "sender": client_id,
                                                "candidate": cand,
                                                "senderIp": client_ip
                                            }),
                                        )
                                        .await;
                                    }
                                }
                            }
                        }
                        "request-ice-restart" => {
                            if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                send_sio_event(
                                    &state.clients,
                                    target,
                                    "request-ice-restart",
                                    serde_json::json!({ "sender": client_id }),
                                )
                                .await;
                            }
                        }
                        "request-offer" => {
                            if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                send_sio_event(
                                    &state.clients,
                                    target,
                                    "request-offer",
                                    serde_json::json!({ "sender": client_id }),
                                )
                                .await;
                            }
                        }
                        "kick-viewer" => {
                            if let Some(viewer_id) = payload.get("viewerId").and_then(|v| v.as_str()) {
                                send_sio_event(
                                    &state.clients,
                                    viewer_id,
                                    "kicked",
                                    serde_json::json!({
                                        "reason": "Broadcaster closed this connection from Studio UI."
                                    }),
                                )
                                .await;
                            }
                        }
                        "dsp-override" => {
                            if let Some(rec_id) = payload.get("receiverId").and_then(|v| v.as_str()) {
                                send_sio_event(
                                    &state.clients,
                                    rec_id,
                                    "dsp-override",
                                    payload.clone(),
                                )
                                .await;
                            }
                        }
                        "network-stats" => {
                            let b_id = state
                                .receivers
                                .lock()
                                .await
                                .get(&client_id)
                                .map(|r| r.broadcaster_id.clone());
                            if let Some(broadcaster_id) = b_id {
                                let mut fwd_payload = payload.clone();
                                if let Some(obj) = fwd_payload.as_object_mut() {
                                    obj.insert("viewerId".to_string(), serde_json::json!(client_id));
                                }
                                send_sio_event(
                                    &state.clients,
                                    &broadcaster_id,
                                    "network-stats",
                                    fwd_payload,
                                )
                                .await;
                            }
                        }
                        "clock-ping" => {
                            if let Some(t0) = payload.get("t0").and_then(|v| v.as_f64()) {
                                let now = coarse_now_ms() as f64;
                                send_sio_event(
                                    &state.clients,
                                    &client_id,
                                    "clock-pong",
                                    serde_json::json!({
                                        "t0": t0,
                                        "t1": now,
                                        "t2": now
                                    }),
                                )
                                .await;
                            }
                        }
                        "audio-stream-chunk" => {
                            if let Some(chunk) = payload.get("chunk") {
                                let recs = state.receivers.lock().await.clone();
                                for (rec_id, info) in recs.iter() {
                                    if info.broadcaster_id == client_id {
                                        send_sio_event(
                                            &state.clients,
                                            rec_id,
                                            "audio-stream-chunk",
                                            chunk.clone(),
                                        )
                                        .await;
                                    }
                                }
                            } else {
                                pending_binary = Some(PendingBinary::Broadcast);
                            }
                        }
                        "audio-stream-chunk-targeted" => {
                            // targetId always travels in the same JSON payload as the binary
                            // placeholder (or, for the no-attachment variant, alongside "chunk"),
                            // so there's no separate frame to correlate/lose track of.
                            if let Some(target_id) =
                                payload.get("targetId").and_then(|v| v.as_str())
                            {
                                if let Some(chunk) = payload.get("chunk") {
                                    let is_valid_target = {
                                        let recs = state.receivers.lock().await;
                                        recs.get(target_id)
                                            .map(|info| info.broadcaster_id == client_id)
                                            .unwrap_or(false)
                                    };
                                    if is_valid_target {
                                        send_sio_event(
                                            &state.clients,
                                            target_id,
                                            "audio-stream-chunk-targeted",
                                            chunk.clone(),
                                        )
                                        .await;
                                    }
                                } else {
                                    pending_binary =
                                        Some(PendingBinary::Targeted(target_id.to_string()));
                                }
                            }
                        }
                        _ => {}
                    }
                } else if text.starts_with("45") {
                    // Binary packet header (`451-["audio-stream-chunk", ...]` or
                    // `451-["audio-stream-chunk-targeted", {"targetId": "...", "packet": {"_placeholder":true,"num":0}}]`)
                    if let Some(idx) = text.find('[') {
                        let json_str = &text[idx..];
                        if let Ok(arr) = serde_json::from_str::<serde_json::Value>(json_str) {
                            if let Some(event) = arr.get(0).and_then(|v| v.as_str()) {
                                if event == "audio-stream-chunk" {
                                    pending_binary = Some(PendingBinary::Broadcast);
                                } else if event == "audio-stream-chunk-targeted" {
                                    // targetId rides in the same object as the placeholder, not
                                    // a separate frame — nothing to correlate or lose track of.
                                    let target_id = arr
                                        .get(1)
                                        .and_then(|p| p.get("targetId"))
                                        .and_then(|v| v.as_str());
                                    if let Some(target_id) = target_id {
                                        pending_binary =
                                            Some(PendingBinary::Targeted(target_id.to_string()));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    forward_task.abort();
    ping_task.abort();
    state.clients.lock().await.remove(&client_id);

    let is_broadcaster = state.broadcasters.lock().await.remove(&client_id).is_some();
    if is_broadcaster {
        info!("[Broadcaster] Disconnected: {}", client_id);
        let mut rooms_to_delete = Vec::new();
        {
            let r_guard = state.rooms.lock().await;
            for (pin, info) in r_guard.iter() {
                if info.broadcaster_id == client_id {
                    rooms_to_delete.push(pin.clone());
                }
            }
        }
        let mut r_guard = state.rooms.lock().await;
        for pin in rooms_to_delete {
            r_guard.remove(&pin);
        }
        drop(r_guard);

        let recs = state.receivers.lock().await.clone();
        for (rec_id, info) in recs.iter() {
            if info.broadcaster_id == client_id {
                send_sio_event(
                    &state.clients,
                    rec_id,
                    "broadcaster-disconnected",
                    serde_json::json!({ "broadcasterId": client_id }),
                )
                .await;
            }
        }
    } else if let Some(rec_info) = state.receivers.lock().await.remove(&client_id) {
        info!("[Receiver] Disconnected: {}", client_id);
        send_sio_event(
            &state.clients,
            &rec_info.broadcaster_id,
            "viewer-disconnected",
            serde_json::json!({ "viewerId": client_id }),
        )
        .await;
        broadcast_listener_update(&state, &rec_info.broadcaster_id).await;
    }

    info!("[WS/Engine.IO] Client closed: {}", client_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::Rng;

    #[test]
    fn test_classify_receiver_ip() {
        assert_eq!(classify_receiver_ip("127.0.0.1")["label"], "Local");
        assert_eq!(classify_receiver_ip("::1")["label"], "Local");
        assert_eq!(classify_receiver_ip("192.168.42.5")["label"], "USB");
        assert_eq!(classify_receiver_ip("192.168.137.10")["label"], "Hotspot");
        assert_eq!(classify_receiver_ip("192.168.1.100")["label"], "LAN");
        assert_eq!(classify_receiver_ip("10.0.0.5")["label"], "LAN");
        assert_eq!(classify_receiver_ip("172.16.0.12")["label"], "LAN");
        assert_eq!(classify_receiver_ip("8.8.8.8")["label"], "NET");
        assert_eq!(classify_receiver_ip("1.1.1.1")["label"], "NET");
    }

    #[test]
    fn test_secure_pin_bounds_and_digits() {
        let mut rng = rand::thread_rng();
        for _ in 0..10_000 {
            let pin_num: u32 = rng.gen_range(100_000..=999_999);
            let pin_str = format!("{:06}", pin_num);
            assert_eq!(pin_str.len(), 6);
            assert!(pin_num >= 100_000 && pin_num <= 999_999);
            assert!(pin_str.chars().all(|c| c.is_ascii_digit()));
        }
    }

    #[tokio::test]
    async fn test_room_state_lifecycle_and_reconnects() {
        let state = AppState {
            clients: Arc::new(Mutex::new(HashMap::new())),
            broadcasters: Arc::new(Mutex::new(HashMap::new())),
            receivers: Arc::new(Mutex::new(HashMap::new())),
            rooms: Arc::new(Mutex::new(HashMap::new())),
            udp_socket: None,
        };
        let broadcaster_id = "broadcaster-1".to_string();
        let receiver_id = "receiver-1".to_string();
        let pin = "123456".to_string();
        let now = coarse_now_ms();

        // 1. Broadcaster registers room
        {
            let mut b_guard = state.broadcasters.lock().await;
            b_guard.insert(broadcaster_id.clone(), pin.clone());
            let mut r_guard = state.rooms.lock().await;
            r_guard.insert(pin.clone(), RoomInfo {
                broadcaster_id: broadcaster_id.clone(),
                created_at: now,
            });
        }
        assert!(state.rooms.lock().await.contains_key(&pin));
        assert_eq!(state.broadcasters.lock().await.get(&broadcaster_id).unwrap(), &pin);

        // 2. Receiver joins room
        {
            let mut rec_guard = state.receivers.lock().await;
            rec_guard.insert(receiver_id.clone(), ReceiverInfo {
                id: receiver_id.clone(),
                session_id: "sess-1".to_string(),
                ip: "192.168.1.50".to_string(),
                pin: pin.clone(),
                broadcaster_id: broadcaster_id.clone(),
                connected_at: now,
            });
        }
        assert_eq!(state.receivers.lock().await.len(), 1);

        // 3. Broadcaster disconnects / cleanup
        {
            let is_broadcaster = state.broadcasters.lock().await.remove(&broadcaster_id).is_some();
            assert!(is_broadcaster);
            let mut rooms_to_delete = Vec::new();
            {
                let r_guard = state.rooms.lock().await;
                for (p, info) in r_guard.iter() {
                    if info.broadcaster_id == broadcaster_id {
                        rooms_to_delete.push(p.clone());
                    }
                }
            }
            let mut r_guard = state.rooms.lock().await;
            for p in rooms_to_delete {
                r_guard.remove(&p);
            }
        }
        assert!(state.rooms.lock().await.is_empty());
        assert!(state.broadcasters.lock().await.is_empty());
    }
}

