use axum::{
    extract::State,
    http,
    response::IntoResponse,
};
use crate::signaling::{AppState, classify_receiver_ip};

pub async fn status_handler() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "status": "ok",
        "version": "7.0.0",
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

pub async fn ice_servers_handler() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "iceServers": [
            { "urls": "stun:stun.l.google.com:19302" },
            { "urls": "stun:stun1.l.google.com:19302" }
        ]
    }))
}

pub async fn receivers_handler(State(state): State<AppState>) -> impl IntoResponse {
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
pub struct QrParams {
    pub url: Option<String>,
}

pub async fn qr_handler(axum::extract::Query(params): axum::extract::Query<QrParams>) -> impl IntoResponse {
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
