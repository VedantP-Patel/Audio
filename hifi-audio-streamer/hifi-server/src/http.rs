use axum::{
    extract::State,
    http,
    response::IntoResponse,
};
use axum_extra::extract::TypedHeader;
use headers::{authorization::Bearer, Authorization};
use crate::state::AppState;
use crate::signaling::classify_receiver_ip;

pub async fn status_handler() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "status": "ok",
        // H4 FIX: version was "7.0.0" but Cargo.toml declares 8.0.0.
        "version": "8.0.0",
        "engine": "Rust Axum + Socket2 Zero-Delay Architecture",
        "buffer_health": "optimal"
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
            "type": "\u{1F4BB} Local",
            "label": "Local",
            "color": "#10b981",
            "ip": "127.0.0.1",
            "url": format!("{}://127.0.0.1:{}/receiver.html", scheme, port),
            "qr": ""
        })
    ];

    if lan_ip != "127.0.0.1" && !lan_ip.starts_with("169.254.") {
        let ip = lan_ip.as_str();
        let (if_type, _if_icon, if_label, if_color) = if ip == "127.0.0.1" || ip == "::1" || ip == "localhost" {
            ("\u{1F4BB} Localhost", "\u{1F4BB}", "Local", "#10b981")
        } else if ip.starts_with("192.168.42.") || ip.starts_with("192.168.44.") {
            ("\u{1F50C} USB Tethering (RNDIS)", "\u{1F50C}", "USB", "#f59e0b")
        } else if ip.starts_with("192.168.137.") {
            ("\u{1F4F6} Wi-Fi Hotspot", "\u{1F4F6}", "Hotspot", "#3b82f6")
        } else if ip.starts_with("192.168.") || ip.starts_with("10.") {
            ("\u{1F4E1} Wi-Fi / LAN Network", "\u{1F4E1}", "LAN", "#06b6d4")
        } else if ip.starts_with("172.") {
            let parts: Vec<&str> = ip.split('.').collect();
            if parts.len() >= 2 {
                if let Ok(octet) = parts[1].parse::<u8>() {
                    if (16..=31).contains(&octet) {
                        ("\u{1F4E1} Wi-Fi / LAN Network", "\u{1F4E1}", "LAN", "#06b6d4")
                    } else {
                        ("\u{1F310} Public / WAN Network", "\u{1F310}", "WAN", "#ec4899")
                    }
                } else {
                    ("\u{1F310} Public / WAN Network", "\u{1F310}", "WAN", "#ec4899")
                }
            } else {
                ("\u{1F310} Public / WAN Network", "\u{1F310}", "WAN", "#ec4899")
            }
        } else {
            ("\u{1F310} Public / WAN Network", "\u{1F310}", "WAN", "#ec4899")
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

/// Simple discovery endpoint: Android app scans the local subnet by trying
/// http://<candidate_ip>:3001/api/discover and checking for {"hifi":true}.
/// Returns the server's primary LAN IP and the UDP audio port.
pub async fn discover_handler() -> impl IntoResponse {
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
    axum::Json(serde_json::json!({
        "hifi": true,
        "server_ip": lan_ip,
        "udp_port": 41234,
        "version": "8.0.0"
    }))
}

#[derive(serde::Deserialize)]
pub struct RegisterParams {
    port: u16,
    _ip: Option<String>,
}

/// Allows Android to register its UDP listener port via HTTP, bypassing
/// Windows Firewall inbound UDP drops.
pub async fn register_receiver_handler(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    axum::extract::Query(params): axum::extract::Query<RegisterParams>,
) -> impl axum::response::IntoResponse {
    let client_ip_str = headers.get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .or_else(|| {
            headers.get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.split(',').last())
                .map(|s| s.trim())
        })
        .map(|s| s.to_string())
        .unwrap_or_else(|| addr.ip().to_string());

    use std::hash::{Hash, Hasher};
    use std::collections::hash_map::DefaultHasher;
    let ua_str = headers.get(axum::http::header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let mut hasher = DefaultHasher::new();
    ua_str.hash(&mut hasher);
    let ua_hash = hasher.finish();
    
    let limiter_key = format!("{}:{}", client_ip_str, ua_hash);

    if state.ip_rate_limiter.check_key(&limiter_key).is_err() {
        return (axum::http::StatusCode::TOO_MANY_REQUESTS, axum::Json(serde_json::json!({ "error": "Rate limit exceeded" }))).into_response();
    }

    let client_ip: std::net::IpAddr = client_ip_str.parse().unwrap_or_else(|_| addr.ip());
    let udp_addr = std::net::SocketAddr::new(client_ip, params.port);
    
    if state.native_listeners.len() >= 256 {
        if let Some(oldest) = state.native_listeners.iter().min_by_key(|entry| *entry.value()).map(|e| *e.key()) {
            state.native_listeners.remove(&oldest);
        }
    }
    state.native_listeners.insert(udp_addr.ip(), (udp_addr.port(), std::time::Instant::now()));
    if state.native_listeners.len() > 32 {
        state.native_listeners.retain(|_, time| time.1.elapsed().as_secs() < 300);
    }
    
    log::info!("✔ Registered native Android UDP listener via HTTP at {}", udp_addr);
    
    axum::Json(serde_json::json!({ "status": "ok", "registered": udp_addr.to_string() })).into_response()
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
        None => return (http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({ "error": "Missing token" }))).into_response(),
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
        return (http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({ "error": "Invalid token" }))).into_response();
    }

    let recs = state.receivers;
    let list: Vec<serde_json::Value> = recs.iter().map(|r| {
        let (id, info) = (r.key(), r.value());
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
    })).into_response()
}

pub async fn listeners_handler(State(state): State<AppState>) -> impl IntoResponse {
    state.native_listeners.retain(|_, time| time.1.elapsed().as_secs() < 60);
    let mut addrs = Vec::new();
    for entry in state.native_listeners.iter() {
        addrs.push(entry.key().to_string());
    }
    axum::Json(serde_json::json!({
        "listeners": addrs
    })).into_response()
}

#[derive(serde::Deserialize)]
pub struct QrParams {
    pub url: Option<String>,
}

pub async fn qr_handler(axum::extract::Query(params): axum::extract::Query<QrParams>) -> impl IntoResponse {
    let url = params.url.unwrap_or_else(|| "http://localhost:3000/receiver.html".to_string());
    if url.len() > 512 || (!url.starts_with("http://") && !url.starts_with("https://")) {
        return (http::StatusCode::BAD_REQUEST, [(axum::http::header::CONTENT_TYPE, "text/plain")], vec![]).into_response();
    }
    
    // Fix QR URL validation to prevent open-redirect / phishing QR codes.
    let host_part = url.trim_start_matches("http://").trim_start_matches("https://");
    let host = host_part.split('/').next().unwrap_or("").split(':').next().unwrap_or("");
    let is_valid_host = host == "localhost" 
        || host == "127.0.0.1" 
        || host.starts_with("192.168.") 
        || host.starts_with("10.") 
        || (host.starts_with("172.") && host.split('.').nth(1).and_then(|s| s.parse::<u8>().ok()).map_or(false, |o| (16..=31).contains(&o)));
        
    if !is_valid_host {
        return (http::StatusCode::BAD_REQUEST, [(axum::http::header::CONTENT_TYPE, "text/plain")], b"Invalid or untrusted URL host".to_vec()).into_response();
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
                        // L3 FIX: max-age=3600 made QR codes stale after IP/port changes
                        // (DHCP reassignment, port change). Changed to no-store so every
                        // request generates a fresh, accurate QR code.
                        (axum::http::header::CACHE_CONTROL, "no-store"),
                    ],
                    buf,
                ).into_response();
            }
        }
        Err(_) => {}
    }
    (http::StatusCode::INTERNAL_SERVER_ERROR, [(axum::http::header::CONTENT_TYPE, "text/plain")], vec![]).into_response()
}

pub async fn metrics_handler(
    State(state): State<AppState>,
    auth: Option<TypedHeader<Authorization<Bearer>>>,
) -> impl IntoResponse {
    let token = match auth {
        Some(TypedHeader(Authorization(bearer))) => bearer.token().to_string(),
        None => return (http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({ "error": "Missing token" }))).into_response(),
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
        return (http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({ "error": "Invalid token" }))).into_response();
    }

    let rm_guard = &state.rooms;
    let b_guard = &state.broadcasters;
    let r_guard = &state.receivers;
    let c_guard = &state.clients;
    
    metrics::gauge!("hifi_streamer_rooms").set(rm_guard.len() as f64);
    metrics::gauge!("hifi_streamer_broadcasters").set(b_guard.len() as f64);
    metrics::gauge!("hifi_streamer_receivers").set(r_guard.len() as f64);
    metrics::gauge!("hifi_streamer_active_clients").set(c_guard.len() as f64);
    
    drop(c_guard);
    drop(r_guard);
    drop(b_guard);
    drop(rm_guard);

    let metrics_text = state.prometheus_handle.render();

    (
        [(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        metrics_text,
    ).into_response()
}

