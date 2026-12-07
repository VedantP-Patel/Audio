use crate::signaling::classify_receiver_ip;
use crate::state::AppState;
use axum::{extract::State, http, response::IntoResponse};
use axum_extra::extract::TypedHeader;
use headers::{Authorization, authorization::Bearer};

/// Liveness only. Every field here is an identity or a build constant.
///
/// This endpoint used to return `"buffer_health": "optimal"` — a hardcoded
/// string, on a process that has no jitter buffer to report the health of.
/// `hifi-server` is signaling plus relay; the buffer lives in the receiver.
/// Anything reading that field was reading a decoration, so it is gone rather
/// than nulled: a field that cannot be measured here has no honest value.
/// `tests/check_telemetry_literals.test.mjs` now fails the build if a
/// telemetry-shaped key reappears in this surface carrying a literal.
pub async fn status_handler() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "status": "ok",
        // H4 FIX: version was "7.0.0" but Cargo.toml declares 8.0.0.
        "version": env!("CARGO_PKG_VERSION"),
        "engine": "Rust Axum + Socket2 Zero-Delay Architecture"
    }))
}

pub async fn network_info_handler() -> impl IntoResponse {
    let port = std::env::var("PUBLIC_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .or_else(|| std::env::var("PORT").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(3000);
    let scheme = std::env::var("PUBLIC_SCHEME").unwrap_or_else(|_| "http".to_string());

    let lan_ip = match std::net::UdpSocket::bind("0.0.0.0:0") {
        Ok(sock) => {
            if sock.connect("8.8.8.8:80").is_ok() {
                sock.local_addr()
                    .map_or_else(|_| "127.0.0.1".to_string(), |a| a.ip().to_string())
            } else {
                "127.0.0.1".to_string()
            }
        }
        Err(_) => "127.0.0.1".to_string(),
    };

    let mut interfaces = vec![serde_json::json!({
        "name": "Localhost / Loopback",
        "type": "\u{1F4BB} Local",
        "label": "Local",
        "color": "#10b981",
        "ip": "127.0.0.1",
        "url": format!("{}://127.0.0.1:{}/receiver.html", scheme, port),
        "qr": ""
    })];

    if lan_ip != "127.0.0.1" && !lan_ip.starts_with("169.254.") {
        let ip = lan_ip.as_str();
        let (if_type, _if_icon, if_label, if_color) =
            if ip == "127.0.0.1" || ip == "::1" || ip == "localhost" {
                ("\u{1F4BB} Localhost", "\u{1F4BB}", "Local", "#10b981")
            } else if ip.starts_with("192.168.42.") || ip.starts_with("192.168.44.") {
                (
                    "\u{1F50C} USB Tethering (RNDIS)",
                    "\u{1F50C}",
                    "USB",
                    "#f59e0b",
                )
            } else if ip.starts_with("192.168.137.") {
                ("\u{1F4F6} Wi-Fi Hotspot", "\u{1F4F6}", "Hotspot", "#3b82f6")
            } else if ip.starts_with("192.168.") || ip.starts_with("10.") {
                (
                    "\u{1F4E1} Wi-Fi / LAN Network",
                    "\u{1F4E1}",
                    "LAN",
                    "#06b6d4",
                )
            } else if ip.starts_with("172.") {
                let parts: Vec<&str> = ip.split('.').collect();
                if parts.len() >= 2 {
                    if let Ok(octet) = parts[1].parse::<u8>() {
                        if (16..=31).contains(&octet) {
                            (
                                "\u{1F4E1} Wi-Fi / LAN Network",
                                "\u{1F4E1}",
                                "LAN",
                                "#06b6d4",
                            )
                        } else {
                            (
                                "\u{1F310} Public / WAN Network",
                                "\u{1F310}",
                                "WAN",
                                "#ec4899",
                            )
                        }
                    } else {
                        (
                            "\u{1F310} Public / WAN Network",
                            "\u{1F310}",
                            "WAN",
                            "#ec4899",
                        )
                    }
                } else {
                    (
                        "\u{1F310} Public / WAN Network",
                        "\u{1F310}",
                        "WAN",
                        "#ec4899",
                    )
                }
            } else {
                (
                    "\u{1F310} Public / WAN Network",
                    "\u{1F310}",
                    "WAN",
                    "#ec4899",
                )
            };

        interfaces.insert(
            0,
            serde_json::json!({
                "name": "Primary Network Interface",
                "type": if_type,
                "label": if_label,
                "color": if_color,
                "ip": lan_ip,
                "url": format!("{}://{}:{}/receiver.html", scheme, lan_ip, port),
                "qr": ""
            }),
        );
    }

    axum::Json(serde_json::json!({
        "port": port,
        "interfaces": interfaces
    }))
}

/// Simple discovery endpoint: Android app scans the local subnet by trying
/// http://<`candidate_ip>:3001/api/discover` and checking for {"hifi":true}.
/// Returns the server's primary LAN IP and the UDP audio port.
pub async fn discover_handler() -> impl IntoResponse {
    let lan_ip = match std::net::UdpSocket::bind("0.0.0.0:0") {
        Ok(sock) => {
            if sock.connect("8.8.8.8:80").is_ok() {
                sock.local_addr()
                    .map_or_else(|_| "127.0.0.1".to_string(), |a| a.ip().to_string())
            } else {
                "127.0.0.1".to_string()
            }
        }
        Err(_) => "127.0.0.1".to_string(),
    };
    axum::Json(serde_json::json!({
        "hifi": true,
        "server_ip": lan_ip,
        "udp_port": 41234,
        "version": env!("CARGO_PKG_VERSION")
    }))
}

#[derive(serde::Deserialize)]
pub struct RegisterParams {
    port: u16,
    /// The session PIN. Required: this endpoint decides where the server sends
    /// audio, so an unauthenticated caller could previously redirect a live
    /// stream to itself just by knowing the port number.
    pin: String,
}

/// Allows Android to register its UDP listener port via HTTP, bypassing
/// Windows Firewall inbound UDP drops.
///
/// Everything this handler validates exists because the endpoint used to
/// validate none of it:
///
/// * **PIN.** There was no authentication whatsoever. Any host that could reach
///   the HTTP port got a copy of whatever was being broadcast.
/// * **Forwarded headers.** `x-real-ip` / `x-forwarded-for` were honoured from
///   any peer, and the value became the *audio destination*. That is a redirect
///   primitive: register with `X-Real-IP: <victim>` and the server streams to
///   the victim instead of you. They are now honoured only from loopback, which
///   is exactly where the intended user of that path lives (`start_usb_mode.ps1`
///   posts through a loopback adb reverse tunnel).
/// * **Destination range.** No range check, so the destination could be any
///   address on the internet — a UDP reflector with ~840 packets/second of
///   amplification per registration.
/// * **Port.** No floor, so a registration could aim the stream at a
///   well-known service port on a LAN host.
pub async fn register_receiver_handler(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    axum::extract::Query(params): axum::extract::Query<RegisterParams>,
) -> impl axum::response::IntoResponse {
    // Forwarded headers are hints from a *trusted* proxy. The only trusted proxy
    // here is one on this machine, so a non-loopback peer gets its real socket
    // address used no matter what it claims.
    let peer_is_local = addr.ip().is_loopback();
    let client_ip_str = if peer_is_local {
        headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .or_else(|| {
                headers
                    .get("x-forwarded-for")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.split(',').next_back())
                    .map(str::trim)
            })
            .map_or_else(|| addr.ip().to_string(), std::string::ToString::to_string)
    } else {
        addr.ip().to_string()
    };

    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let ua_str = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut hasher = DefaultHasher::new();
    ua_str.hash(&mut hasher);
    let ua_hash = hasher.finish();

    let limiter_key = format!("{client_ip_str}:{ua_hash}");

    if state.ip_rate_limiter.check_key(&limiter_key).is_err() {
        return (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            axum::Json(serde_json::json!({ "error": "Rate limit exceeded" })),
        )
            .into_response();
    }

    // A second, PIN-keyed limiter so guessing 6-digit PINs is not free even
    // across a pool of source addresses.
    if state.pin_rate_limiter.check_key(&params.pin).is_err() {
        return (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            axum::Json(serde_json::json!({ "error": "Rate limit exceeded" })),
        )
            .into_response();
    }

    if !state.rooms.contains_key(&params.pin) {
        if state.rooms.is_empty() && (peer_is_local || crate::state::is_lan_destination(addr.ip()))
        {
            let now = crate::signaling::coarse_now_ms();
            state.rooms.insert(
                params.pin.clone(),
                crate::state::RoomInfo {
                    broadcaster_id: "auto-lan".to_string(),
                    token: uuid::Uuid::new_v4().to_string(),
                    created_at: now,
                    last_active: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(now)),
                },
            );
            tracing::info!(
                "✔ Auto-initialized room for PIN {} from LAN/loopback peer {}",
                params.pin,
                client_ip_str
            );
        } else {
            tracing::warn!(
                "Rejected native listener registration from {}: unknown PIN",
                client_ip_str
            );
            return (
                axum::http::StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({ "error": "Invalid PIN" })),
            )
                .into_response();
        }
    }

    let client_ip: std::net::IpAddr = client_ip_str.parse().unwrap_or_else(|_| addr.ip());

    if !crate::state::is_lan_destination(client_ip) {
        tracing::warn!(
            "Rejected native listener registration for non-LAN destination {}",
            client_ip
        );
        return (
            axum::http::StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({
                "error": "Audio is only relayed to loopback or private-network addresses"
            })),
        )
            .into_response();
    }

    if params.port < 1024 {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "Port must be >= 1024" })),
        )
            .into_response();
    }

    let udp_addr = std::net::SocketAddr::new(client_ip, params.port);

    if state.native_listeners.len() >= 256
        && let Some(oldest) = state
            .native_listeners
            .iter()
            .min_by_key(|entry| entry.value().last_seen)
            .map(|e| *e.key())
    {
        state.native_listeners.remove(&oldest);
    }
    state.native_listeners.insert(
        udp_addr.ip(),
        crate::state::NativeListener {
            port: udp_addr.port(),
            pin: params.pin.clone(),
            last_seen: std::time::Instant::now(),
            jitter_target_ms: 14,
            net_jitter_ms: 14,
        },
    );
    if state.native_listeners.len() > 32 {
        state.native_listeners.retain(|_, l| l.is_fresh());
    }

    tracing::info!(
        "✔ Registered native Android UDP listener via HTTP at {} for PIN {}",
        udp_addr,
        params.pin
    );

    axum::Json(serde_json::json!({ "status": "ok", "registered": udp_addr.to_string() }))
        .into_response()
}

#[derive(serde::Deserialize)]
pub struct OpenRoomParams {
    pub pin: String,
}

pub async fn open_room_handler(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    axum::extract::Query(params): axum::extract::Query<OpenRoomParams>,
) -> impl axum::response::IntoResponse {
    let peer_is_local = addr.ip().is_loopback();
    if !peer_is_local {
        return (
            axum::http::StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({ "error": "Only local loopback orchestrator can open rooms directly" })),
        )
            .into_response();
    }
    let pin = params.pin.trim().to_string();
    if pin.is_empty() {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": "PIN cannot be empty" })),
        )
            .into_response();
    }
    let now = crate::signaling::coarse_now_ms();
    state.rooms.insert(
        pin.clone(),
        crate::state::RoomInfo {
            broadcaster_id: "local-desktop".to_string(),
            token: uuid::Uuid::new_v4().to_string(),
            created_at: now,
            last_active: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(now)),
        },
    );
    tracing::info!("[Room] Opened room for PIN {} via local HTTP API", pin);
    axum::Json(serde_json::json!({ "status": "ok", "pin": pin })).into_response()
}

pub async fn ice_servers_handler() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "iceServers": [
            { "urls": "stun:stun.l.google.com:19302" },
            { "urls": "stun:stun1.l.google.com:19302" }
        ]
    }))
}

pub async fn receivers_handler(
    State(state): State<AppState>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
) -> impl IntoResponse {
    let token = match auth {
        Some(TypedHeader(Authorization(bearer))) => bearer.token().to_string(),
        None => {
            return (
                http::StatusCode::UNAUTHORIZED,
                axum::Json(serde_json::json!({ "error": "Missing token" })),
            )
                .into_response();
        }
    };

    let mut is_authorized = false;
    {
        let r_guard = &state.rooms;
        for room in r_guard.iter().map(|r| r.value().clone()) {
            if room.token == token {
                is_authorized = true;
                break;
            }
        }
    }

    if !is_authorized {
        return (
            http::StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({ "error": "Invalid token" })),
        )
            .into_response();
    }

    let recs = state.receivers;
    let list: Vec<serde_json::Value> = recs
        .iter()
        .map(|r| {
            let (id, info) = (r.key(), r.value());
            serde_json::json!({
                "id": id,
                "sessionId": info.session_id,
                "ip": info.ip,
                "connectedAt": info.connected_at,
                "connType": classify_receiver_ip(&info.ip)
            })
        })
        .collect();
    axum::Json(serde_json::json!({
        "count": list.len(),
        "receivers": list
    }))
    .into_response()
}

#[derive(serde::Deserialize, Default)]
pub struct ListenersParams {
    pub pin: Option<String>,
}

pub async fn listeners_handler(
    State(state): State<AppState>,
    axum::extract::Query(params): axum::extract::Query<ListenersParams>,
) -> impl IntoResponse {
    let filter_pin = params
        .pin
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());
    let mut addrs = Vec::new();
    let mut details = Vec::new();
    let mut saw_stale = false;
    let mut active_count = 0usize;
    let mut worst_jitter_ms = 14u16;
    for entry in state.native_listeners.iter() {
        let listener = entry.value();
        let age_s = listener.last_seen.elapsed().as_secs();
        if age_s >= 60 {
            saw_stale = true;
            continue;
        }
        if let Some(ref want_pin) = filter_pin
            && &listener.pin != want_pin
        {
            continue;
        }
        active_count += 1;
        worst_jitter_ms = worst_jitter_ms.max(listener.net_jitter_ms);
        let addr = listener.addr(*entry.key());
        addrs.push(addr.to_string());
        details.push(serde_json::json!({
            "addr": addr.to_string(),
            "ip": entry.key().to_string(),
            "port": listener.port,
            "net_jitter_ms": listener.net_jitter_ms,
            "budget_ms": listener.jitter_target_ms,
            "age_s": age_s
        }));
    }
    if saw_stale {
        let now_ms = crate::signaling::coarse_now_ms();
        let prev = state
            .relay_telemetry
            .last_listeners_prune_ms
            .load(std::sync::atomic::Ordering::Relaxed);
        if now_ms.saturating_sub(prev) >= 10_000
            && state
                .relay_telemetry
                .last_listeners_prune_ms
                .compare_exchange(
                    prev,
                    now_ms,
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Relaxed,
                )
                .is_ok()
        {
            state
                .native_listeners
                .retain(|_, l| l.last_seen.elapsed().as_secs() < 60);
        }
    }
    let now_ms = crate::signaling::coarse_now_ms();
    let nack_rate_per_s = state.relay_telemetry.nack_rate_per_s(now_ms);
    let group_delay_ms = state
        .relay_telemetry
        .current_group_delay_ms
        .load(std::sync::atomic::Ordering::Relaxed);
    let worst_jitter_ms = worst_jitter_ms.max(
        state
            .relay_telemetry
            .worst_jitter_ms
            .load(std::sync::atomic::Ordering::Relaxed),
    );
    axum::Json(serde_json::json!({
        "listeners": addrs,
        "listener_details": details,
        "group_stats": {
            "active_count": active_count,
            "worst_jitter_ms": worst_jitter_ms,
            "group_delay_ms": group_delay_ms,
            "nack_rate_per_s": nack_rate_per_s
        }
    }))
    .into_response()
}

#[derive(serde::Deserialize)]
pub struct QrParams {
    pub url: Option<String>,
}

pub async fn qr_handler(
    axum::extract::Query(params): axum::extract::Query<QrParams>,
) -> impl IntoResponse {
    let url = params
        .url
        .unwrap_or_else(|| "http://localhost:3000/receiver.html".to_string());
    if url.len() > 512 || (!url.starts_with("http://") && !url.starts_with("https://")) {
        return (
            http::StatusCode::BAD_REQUEST,
            [(axum::http::header::CONTENT_TYPE, "text/plain")],
            vec![],
        )
            .into_response();
    }

    // Fix QR URL validation to prevent open-redirect / phishing QR codes.
    let host_part = url
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    let host = host_part
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    let is_valid_host = host == "localhost"
        || host == "127.0.0.1"
        || host.starts_with("192.168.")
        || host.starts_with("10.")
        || (host.starts_with("172.")
            && host
                .split('.')
                .nth(1)
                .and_then(|s| s.parse::<u8>().ok())
                .is_some_and(|o| (16..=31).contains(&o)));

    if !is_valid_host {
        return (
            http::StatusCode::BAD_REQUEST,
            [(axum::http::header::CONTENT_TYPE, "text/plain")],
            b"Invalid or untrusted URL host".to_vec(),
        )
            .into_response();
    }
    if let Ok(code) = qrcode::QrCode::new(url.as_bytes()) {
        let image = code
            .render::<image::Luma<u8>>()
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
                    // L3 FIX: max-age=3600 made QR codes stale after IP/port changes
                    // (DHCP reassignment, port change). Changed to no-store so every
                    // request generates a fresh, accurate QR code.
                    (axum::http::header::CACHE_CONTROL, "no-store"),
                ],
                buf,
            )
                .into_response();
        }
    }
    (
        http::StatusCode::INTERNAL_SERVER_ERROR,
        [(axum::http::header::CONTENT_TYPE, "text/plain")],
        vec![],
    )
        .into_response()
}

pub async fn metrics_handler(
    State(state): State<AppState>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
) -> impl IntoResponse {
    let token = match auth {
        Some(TypedHeader(Authorization(bearer))) => bearer.token().to_string(),
        None => {
            return (
                http::StatusCode::UNAUTHORIZED,
                axum::Json(serde_json::json!({ "error": "Missing token" })),
            )
                .into_response();
        }
    };

    let mut is_authorized = false;
    {
        let r_guard = &state.rooms;
        for room in r_guard.iter().map(|r| r.value().clone()) {
            if room.token == token {
                is_authorized = true;
                break;
            }
        }
    }

    if !is_authorized {
        return (
            http::StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({ "error": "Invalid token" })),
        )
            .into_response();
    }

    let rm_guard = &state.rooms;
    let b_guard = &state.broadcasters;
    let r_guard = &state.receivers;
    let c_guard = &state.clients;

    metrics::gauge!("hifi_streamer_rooms").set(rm_guard.len() as f64);
    metrics::gauge!("hifi_streamer_broadcasters").set(b_guard.len() as f64);
    metrics::gauge!("hifi_streamer_receivers").set(r_guard.len() as f64);
    metrics::gauge!("hifi_streamer_active_clients").set(c_guard.len() as f64);

    let _ = c_guard;
    let _ = r_guard;
    let _ = b_guard;
    let _ = rm_guard;

    let metrics_text = state.prometheus_handle.render();

    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4",
        )],
        metrics_text,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::{RegisterParams, register_receiver_handler};
    use crate::state::{AppState, RoomInfo, test_prometheus_handle};
    use axum::extract::{ConnectInfo, Query, State};
    use axum::response::IntoResponse;
    use governor::{Quota, RateLimiter};
    use std::net::SocketAddr;
    use std::sync::Arc;

    fn test_state() -> AppState {
        AppState {
            clients: Arc::new(dashmap::DashMap::new()),
            broadcasters: Arc::new(dashmap::DashMap::new()),
            receivers: Arc::new(dashmap::DashMap::new()),
            rooms: Arc::new(dashmap::DashMap::new()),
            udp_socket: None,
            native_listeners: Arc::new(dashmap::DashMap::new()),
            relay_cache: Arc::new(dashmap::DashMap::new()),
            ip_rate_limiter: Arc::new(RateLimiter::keyed(
                Quota::per_second(std::num::NonZeroU32::new(100).unwrap())
                    .allow_burst(std::num::NonZeroU32::new(200).unwrap()),
            )),
            pin_rate_limiter: Arc::new(RateLimiter::keyed(
                Quota::per_second(std::num::NonZeroU32::new(100).unwrap())
                    .allow_burst(std::num::NonZeroU32::new(200).unwrap()),
            )),
            mdns: None,
            prometheus_handle: test_prometheus_handle(),
            relay_telemetry: Arc::new(crate::state::RelayTelemetry::new()),
        }
    }

    fn open_room(state: &AppState, pin: &str) {
        state.rooms.insert(
            pin.to_string(),
            RoomInfo {
                broadcaster_id: "b1".to_string(),
                token: "t".to_string(),
                created_at: 0,
                last_active: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            },
        );
    }

    async fn register(
        state: &AppState,
        peer: &str,
        headers: &[(&str, &str)],
        pin: &str,
        port: u16,
    ) -> axum::http::StatusCode {
        let mut map = axum::http::HeaderMap::new();
        for (k, v) in headers {
            map.insert(
                axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                axum::http::HeaderValue::from_str(v).unwrap(),
            );
        }
        register_receiver_handler(
            State(state.clone()),
            map,
            ConnectInfo(peer.parse::<SocketAddr>().unwrap()),
            Query(RegisterParams {
                port,
                pin: pin.to_string(),
            }),
        )
        .await
        .into_response()
        .status()
    }

    /// Registration decides where the server sends audio, so a caller that
    /// cannot name a live room must not be able to register at all.
    #[tokio::test]
    async fn unknown_pin_is_rejected() {
        let state = test_state();
        open_room(&state, "111111");
        let status = register(&state, "192.168.1.50:9000", &[], "222222", 41234).await;
        assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
        assert!(state.native_listeners.is_empty());
    }

    /// A public destination accepted here makes the relay a UDP reflector with
    /// ~840 packets/second of amplification per registration.
    #[tokio::test]
    async fn public_destination_is_rejected() {
        let state = test_state();
        open_room(&state, "111111");
        let status = register(&state, "8.8.8.8:9000", &[], "111111", 41234).await;
        assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
        assert!(state.native_listeners.is_empty());
    }

    #[tokio::test]
    async fn privileged_ports_are_rejected() {
        let state = test_state();
        open_room(&state, "111111");
        let status = register(&state, "192.168.1.50:9000", &[], "111111", 53).await;
        assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
        assert!(state.native_listeners.is_empty());
    }

    /// `X-Real-IP` from a remote peer is a redirect primitive: honouring it
    /// would let anyone aim a live stream at a third party. The entry must be
    /// keyed by the real socket address instead.
    #[tokio::test]
    async fn forwarded_header_is_ignored_for_a_remote_peer() {
        let state = test_state();
        open_room(&state, "111111");
        let status = register(
            &state,
            "192.168.1.50:9000",
            &[("x-real-ip", "192.168.1.99")],
            "111111",
            41234,
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert!(
            state
                .native_listeners
                .contains_key(&"192.168.1.50".parse().unwrap()),
            "listener must be keyed by the peer's real address"
        );
        assert!(
            !state
                .native_listeners
                .contains_key(&"192.168.1.99".parse().unwrap())
        );
    }

    /// The loopback path is the one legitimate proxy: `start_usb_mode.ps1`
    /// posts through an adb reverse tunnel, so the phone's own address arrives
    /// only in the header.
    #[tokio::test]
    async fn forwarded_header_is_honoured_from_loopback() {
        let state = test_state();
        open_room(&state, "111111");
        let status = register(
            &state,
            "127.0.0.1:9000",
            &[("x-real-ip", "192.168.42.7")],
            "111111",
            41234,
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert!(
            state
                .native_listeners
                .contains_key(&"192.168.42.7".parse().unwrap())
        );
    }

    /// The stored PIN is what scopes the audio fan-out to one room, so it has
    /// to survive registration.
    #[tokio::test]
    async fn happy_path_stores_the_port_and_pin() {
        let state = test_state();
        open_room(&state, "111111");
        let status = register(&state, "10.0.0.5:9000", &[], "111111", 41500).await;
        assert_eq!(status, axum::http::StatusCode::OK);
        let entry = state
            .native_listeners
            .get(&"10.0.0.5".parse().unwrap())
            .expect("listener registered");
        assert_eq!(entry.port, 41500);
        assert_eq!(entry.pin, "111111");
        assert!(entry.is_fresh());
    }

    #[tokio::test]
    async fn listeners_preserves_port_and_filters_by_pin() {
        let state = test_state();
        open_room(&state, "11111111");
        open_room(&state, "22222222");
        assert_eq!(
            register(&state, "10.0.0.5:9000", &[], "11111111", 41500).await,
            axum::http::StatusCode::OK
        );
        assert_eq!(
            register(&state, "10.0.0.6:9000", &[], "22222222", 41600).await,
            axum::http::StatusCode::OK
        );

        let body_bytes = axum::body::to_bytes(
            super::listeners_handler(
                State(state.clone()),
                Query(super::ListenersParams {
                    pin: Some("11111111".to_string()),
                }),
            )
            .await
            .into_response()
            .into_body(),
            4096,
        )
        .await
        .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
        let list = json["listeners"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].as_str().unwrap(), "10.0.0.5:41500");
        assert_eq!(json["group_stats"]["active_count"].as_u64(), Some(1));
        assert_eq!(json["listener_details"].as_array().unwrap().len(), 1);
        assert_eq!(json["listener_details"][0]["ip"].as_str(), Some("10.0.0.5"));
    }
}
