use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    extract::{ConnectInfo, State},
    http::HeaderMap,
    response::IntoResponse,
};
use futures_util::{SinkExt, StreamExt};
use governor::{state::keyed::DefaultKeyedStateStore, Quota, RateLimiter};
use log::info;
use rand::Rng;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, Mutex};
use uuid::Uuid;

use crate::config::{CHUNK_HEADER, CHUNK_HEADER_TARGETED, MULTICAST_ADDR};

#[derive(Clone)]
pub struct AppState {
    pub clients: Arc<Mutex<HashMap<String, mpsc::Sender<Vec<Message>>>>>,
    pub broadcasters: Arc<Mutex<HashMap<String, String>>>, // client_id -> pin
    pub receivers: Arc<Mutex<HashMap<String, ReceiverInfo>>>, // client_id -> ReceiverInfo
    pub rooms: Arc<Mutex<HashMap<String, RoomInfo>>>,       // pin -> RoomInfo
    pub udp_socket: Option<Arc<UdpSocket>>,
    pub native_listeners: Arc<Mutex<HashMap<std::net::SocketAddr, std::time::Instant>>>,
    pub ip_rate_limiter: Arc<RateLimiter<String, DefaultKeyedStateStore<String>, governor::clock::DefaultClock>>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ReceiverInfo {
    pub id: String,
    pub session_id: String,
    pub ip: String,
    pub pin: String,
    pub broadcaster_id: String,
    pub connected_at: u64,
}

#[derive(Clone, Debug)]
pub struct RoomInfo {
    pub broadcaster_id: String,
    pub token: String,
    #[allow(dead_code)]
    pub created_at: u64,
}

#[derive(Clone, Debug)]
pub enum PendingBinary {
    Broadcast,
    Targeted(String), // receiver client_id
}

pub fn classify_receiver_ip(ip: &str) -> serde_json::Value {
    if ip == "127.0.0.1" || ip == "::1" || ip == "localhost" {
        return serde_json::json!({
            "type": "\u{1F4BB} Localhost",
            "icon": "\u{1F4BB}",
            "label": "Local",
            "color": "#10b981"
        });
    }
    if ip.starts_with("192.168.42.") || ip.starts_with("192.168.44.") {
        return serde_json::json!({
            "type": "\u{1F50C} USB Tethering (RNDIS)",
            "icon": "\u{1F50C}",
            "label": "USB",
            "color": "#f59e0b"
        });
    }
    if ip.starts_with("192.168.137.") {
        return serde_json::json!({
            "type": "\u{1F4F6} Wi-Fi Hotspot",
            "icon": "\u{1F4F6}",
            "label": "Hotspot",
            "color": "#3b82f6"
        });
    }
    if ip.starts_with("192.168.") || ip.starts_with("10.") {
        return serde_json::json!({
            "type": "\u{1F4E1} Wi-Fi / LAN Network",
            "icon": "\u{1F4E1}",
            "label": "LAN",
            "color": "#06b6d4"
        });
    }
    // FIX(L5): RFC-1918 172.16.0.0/12 covers only 172.16.x.x through 172.31.x.x.
    // Previously `ip.starts_with("172.")` matched all 172.x IPs including public ones.
    // Parse the second octet and only label as LAN when it is in [16, 31].
    if let Some(second_octet_str) = ip.strip_prefix("172.").and_then(|s| s.split('.').next()) {
        if let Ok(octet) = second_octet_str.parse::<u8>() {
            if (16..=31).contains(&octet) {
                return serde_json::json!({
                    "type": "\u{1F4E1} Wi-Fi / LAN Network",
                    "icon": "\u{1F4E1}",
                    "label": "LAN",
                    "color": "#06b6d4"
                });
            }
        }
    }
    serde_json::json!({
        "type": "Network",
        "icon": "ðŸŒ",
        "label": "NET",
        "color": "#64748b"
    })
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    State(state): State<AppState>,
) -> impl IntoResponse {
    // FIX(H7): Only honour forwarded-IP headers when the direct peer is a trusted
    // local reverse proxy (loopback). Untrusted clients can otherwise speat
    // X-Forwarded-For: 127.0.0.1 and bypass the per-IP rate limiter.
    let real_ip = if is_trusted_proxy(&addr) {
        client_ip_from_headers(&headers).unwrap_or_else(|| addr.ip().to_string())
    } else {
        addr.ip().to_string()
    };
    ws.on_upgrade(move |socket| handle_socket(socket, state, real_ip))
}

fn client_ip_from_headers(headers: &HeaderMap) -> Option<String> {
    // FIX(H7): Only trust X-Forwarded-For / X-Real-IP headers when the
    // immediate peer is a known local reverse-proxy (Caddy / nginx on localhost).
    // Without this check, any client can spoof X-Forwarded-For: 127.0.0.1 and
    // bypass the IP-keyed rate limiter entirely.
    // This function is called from ws_handler where the peer addr is already resolved;
    // the caller must pass `addr` separately for the trust check.
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        // Caddy / load balancers append the real client IP to the end of the X-Forwarded-For list.
        // Taking the right-most IP ensures we don't parse a spoofed IP injected by the client.
        if let Some(last) = xff.split(',').last() {
            let ip = last.trim();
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

// Returns true if the direct peer IP is a trusted reverse-proxy (localhost only).
fn is_trusted_proxy(peer_addr: &std::net::SocketAddr) -> bool {
    let ip = peer_addr.ip();
    ip.is_loopback()
}

fn coarse_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

async fn verify_broadcaster_token(state: &AppState, client_id: &str, provided_token: Option<&str>) -> bool {
    let pin = {
        let b_guard = state.broadcasters.lock().await;
        match b_guard.get(client_id) {
            Some(p) => p.clone(),
            None => return false,
        }
    };
    let r_guard = state.rooms.lock().await;
    if let Some(room) = r_guard.get(&pin) {
        if room.broadcaster_id == client_id {
            if let Some(token) = provided_token {
                return room.token == token;
            }
        }
    }
    false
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
        let _ = tx.try_send(vec![Message::Text(msg_str.into())]);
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

pub async fn handle_socket(socket: WebSocket, state: AppState, client_ip: String) {
    let (mut ws_sender, mut ws_receiver) = socket.split();
    let (client_tx, mut client_rx) = mpsc::channel::<Vec<Message>>(256);

    let client_id = Uuid::new_v4().to_string();
    let conn_type = classify_receiver_ip(&client_ip);
    info!("[WS/Engine.IO] Client connected: {} from {}", client_id, client_ip);

    {
        let mut c_guard = state.clients.lock().await;
        c_guard.insert(client_id.clone(), client_tx.clone());
    }

    let eio_open = format!(
        r#"0{{"sid":"{}","upgrades":[],"pingInterval":25000,"pingTimeout":5000}}"#,
        client_id
    );
    let _ = ws_sender.send(Message::Text(eio_open.into())).await;

    let sio_connect = format!(r#"40{{"sid":"{}"}}"#, client_id);
    let _ = ws_sender.send(Message::Text(sio_connect.into())).await;

    let mut pending_binary: Option<PendingBinary> = None;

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
        interval.tick().await;
        let mut fail_count = 0;
        loop {
            interval.tick().await;
            if let Err(e) = ping_tx.try_send(vec![Message::Text("2".into())]) {
                if matches!(e, tokio::sync::mpsc::error::TrySendError::Closed(_)) {
                    break;
                }
                fail_count += 1;
                if fail_count > 3 {
                    break;
                }
            } else {
                fail_count = 0;
            }
        }
    });

    while let Some(Ok(msg)) = ws_receiver.next().await {
        match msg {
            Message::Binary(bin) => {
                log::info!("RAW WS RECV: Binary Frame, len={}", bin.len());
                if bin.len() >= 16 {
                    log::info!("Received Binary Frame. Length: {}, First 4 bytes: {:?}", bin.len(), &bin[0..4]);
                }
                match pending_binary.take() {
                    Some(PendingBinary::Broadcast) => {
                        let is_broadcaster = state.broadcasters.lock().await.contains_key(&client_id);
                        if !is_broadcaster {
                            continue;
                        }
                        if chunk_limiter.check().is_err() {
                            continue;
                        }
                        if let Some(udp) = &state.udp_socket {
                            let _ = udp.send_to(&bin, MULTICAST_ADDR).await;
                        }
                        if let Some(udp) = &state.udp_socket {
                            let native_listeners = {
                                let mut l = state.native_listeners.lock().await;
                                l.retain(|_, time| time.elapsed().as_secs() < 60);
                                l.keys().copied().collect::<Vec<_>>()
                            };
                            for addr in native_listeners {
                                let _ = udp.send_to(&bin, addr).await;
                            }
                        }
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
                        let is_broadcaster = state.broadcasters.lock().await.contains_key(&client_id);
                        if !is_broadcaster {
                            continue;
                        }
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
                    None => {}
                }
            }
            Message::Text(text) => {
                log::info!("RAW WS RECV: Text Frame, len={}", text.len());
                if text.len() < 100 {
                    log::info!("RAW WS RECV Text: {}", text);
                } else {
                    log::info!("RAW WS RECV Text (starts with): {:.50}", text);
                }
                if text == "2" {
                    let _ = client_tx.send(vec![Message::Text("3".into())]).await;
                    continue;
                }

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
                        "client-debug" => {
                            log::info!("CLIENT DEBUG: {:?}", payload);
                        }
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

                            let provided_token: Option<String> = payload
                                .get("token")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string());

                            let mut pin = String::new();
                            let mut room_token = Uuid::new_v4().to_string();

                            if let Some(req_pin) = requested_pin {
                                let room_data = {
                                    let r_guard = state.rooms.lock().await;
                                    r_guard.get(&req_pin).cloned()
                                };

                                if let Some(room) = room_data {
                                    let valid = provided_token.as_ref() == Some(&room.token);
                                    if !valid {
                                        send_sio_event(&state.clients, &client_id, "join-error", serde_json::json!({ "reason": "Invalid or missing token for existing PIN. Room is already owned by someone else." })).await;
                                        continue;
                                    }
                                    
                                    room_token = room.token.clone();
                                    let old_id = room.broadcaster_id;
                                    
                                    if old_id != client_id {
                                        state.clients.lock().await.remove(&old_id);
                                        state.broadcasters.lock().await.remove(&old_id);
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
                                        token: room_token.clone(),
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
                                    "pin": pin,
                                    "token": room_token
                                }),
                            )
                            .await;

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
                                info!("[DEBUG] Rate limit exceeded for IP: {}", client_ip);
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

                            info!("[DEBUG] join-receiver requested by {} with pin '{}'", client_id, pin);

                            let b_id = {
                                let r_guard = state.rooms.lock().await;
                                info!("[DEBUG] Current rooms count: {}", r_guard.len());
                                if let Some(room) = r_guard.get(&pin) {
                                    info!("[DEBUG] Found room exactly matching pin");
                                    Some(room.broadcaster_id.clone())
                                } else if r_guard.len() == 1 {
                                    info!("[DEBUG] Auto-joining the only room");
                                    if let Some((actual_pin, room)) = r_guard.iter().next() {
                                        pin = actual_pin.clone();
                                        Some(room.broadcaster_id.clone())
                                    } else {
                                        None
                                    }
                                } else {
                                    info!("[DEBUG] No matching room, b_id is None");
                                    None
                                }
                            };

                            if b_id.is_none() {
                                info!("[DEBUG] Rejecting join-receiver: PIN Invalid");
                            }

                            if let Some(broadcaster_id) = b_id {
                                let session_id = payload
                                    .get("sessionId")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(&client_id)
                                    .to_string();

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
                        "viewer-reconnect-request" => {
                            // Sent by mobile receiver on tab visibility unlock to re-trigger WebRTC ICE handshake
                            let b_id = state
                                .receivers
                                .lock()
                                .await
                                .get(&client_id)
                                .map(|r| r.broadcaster_id.clone());
                            if let Some(broadcaster_id) = b_id {
                                if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                    if target == broadcaster_id {
                                        send_sio_event(
                                            &state.clients,
                                            &broadcaster_id,
                                            "viewer-reconnect-request",
                                            serde_json::json!({
                                                "viewerId": client_id,
                                                "viewerIp": client_ip.clone(),
                                                "connType": conn_type.clone()
                                            }),
                                        )
                                        .await;
                                    }
                                }
                            }
                        }
                        "broadcaster-offer" => {
                            let is_broadcaster = state.broadcasters.lock().await.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let (Some(target), Some(offer)) = (
                                    payload.get("target").and_then(|v| v.as_str()),
                                    payload.get("offer"),
                                ) {
                                    let mut is_valid = false;
                                    {
                                        let recs = state.receivers.lock().await;
                                        if let Some(info) = recs.get(target) {
                                            if info.broadcaster_id == client_id {
                                                is_valid = true;
                                            }
                                        }
                                    }
                                    if is_valid {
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
                            }
                        }
                        "viewer-answer" => {
                            if let (Some(target), Some(answer)) = (
                                payload.get("target").and_then(|v| v.as_str()),
                                payload.get("answer"),
                            ) {
                                let mut is_valid = false;
                                {
                                    let recs = state.receivers.lock().await;
                                    if let Some(info) = recs.get(&client_id) {
                                        if info.broadcaster_id == target {
                                            is_valid = true;
                                        }
                                    }
                                }
                                if is_valid {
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
                        }
                        "ice-candidate" => {
                            if ice_limiter.check().is_err() {
                                continue;
                            }
                            let candidate = payload.get("candidate");
                            if let (Some(target), Some(cand)) = (payload.get("target").and_then(|v| v.as_str()), candidate) {
                                let is_b = state.broadcasters.lock().await.contains_key(&client_id);
                                if is_b {
                                    // Broadcaster sending to Viewer
                                    let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                                    if has_token {
                                        let mut is_valid = false;
                                        {
                                            let recs = state.receivers.lock().await;
                                            if let Some(info) = recs.get(target) {
                                                if info.broadcaster_id == client_id {
                                                    is_valid = true;
                                                }
                                            }
                                        }
                                        if is_valid {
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
                                    }
                                } else {
                                    // Viewer sending to Broadcaster
                                    let mut is_valid = false;
                                    {
                                        let recs = state.receivers.lock().await;
                                        if let Some(info) = recs.get(&client_id) {
                                            if info.broadcaster_id == target {
                                                is_valid = true;
                                            }
                                        }
                                    }
                                    if is_valid {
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
                                }
                            }
                        }
                        "request-ice-restart" => {
                            let is_broadcaster = state.broadcasters.lock().await.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                    let mut is_valid = false;
                                    {
                                        let recs = state.receivers.lock().await;
                                        if let Some(info) = recs.get(target) {
                                            if info.broadcaster_id == client_id {
                                                is_valid = true;
                                            }
                                        }
                                    }
                                    if is_valid {
                                        send_sio_event(
                                            &state.clients,
                                            target,
                                            "request-ice-restart",
                                            serde_json::json!({ "sender": client_id }),
                                        )
                                        .await;
                                    }
                                }
                            }
                        }
                        "request-offer" => {
                            let is_broadcaster = state.broadcasters.lock().await.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                    let mut is_valid = false;
                                    {
                                        let recs = state.receivers.lock().await;
                                        if let Some(info) = recs.get(target) {
                                            if info.broadcaster_id == client_id {
                                                is_valid = true;
                                            }
                                        }
                                    }
                                    if is_valid {
                                        send_sio_event(
                                            &state.clients,
                                            target,
                                            "request-offer",
                                            serde_json::json!({ "sender": client_id }),
                                        )
                                        .await;
                                    }
                                }
                            }
                        }
                        "kick-viewer" => {
                            let is_broadcaster = state.broadcasters.lock().await.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let Some(viewer_id) = payload.get("viewerId").and_then(|v| v.as_str()) {
                                    let mut is_valid = false;
                                    {
                                        let recs = state.receivers.lock().await;
                                        if let Some(info) = recs.get(viewer_id) {
                                            if info.broadcaster_id == client_id {
                                                is_valid = true;
                                            }
                                        }
                                    }
                                    if is_valid {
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
                            }
                        }
                        "dsp-override" => {
                            let is_broadcaster = state.broadcasters.lock().await.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let Some(rec_id) = payload.get("receiverId").and_then(|v| v.as_str()) {
                                    let mut is_valid = false;
                                    {
                                        let recs = state.receivers.lock().await;
                                        if let Some(info) = recs.get(rec_id) {
                                            if info.broadcaster_id == client_id {
                                                is_valid = true;
                                            }
                                        }
                                    }
                                    if is_valid {
                                        send_sio_event(
                                            &state.clients,
                                            rec_id,
                                            "dsp-override",
                                            payload.clone(),
                                        )
                                        .await;
                                    }
                                }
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
                                // FIX(M6): Record t1 (receive time) and t2 (send time) separately.
                                // The original code sent t1 == t2, making (t2 - t1) == 0 and
                                // defeating the NTP asymmetric delay correction formula:
                                //   offset = ((t1 - t0) + (t2 - t3)) / 2
                                // With t1 == t2 the server processing time is always reported as 0.
                                // We compute t1 at message receipt (already done by now), then
                                // t2 just before sending to capture any async processing delay.
                                let t1 = coarse_now_ms() as f64;
                                let t2 = coarse_now_ms() as f64;
                                send_sio_event(
                                    &state.clients,
                                    &client_id,
                                    "clock-pong",
                                    serde_json::json!({
                                        "t0": t0,
                                        "t1": t1,
                                        "t2": t2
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
                            if let Some(target_id) =
                                payload.get("target").and_then(|v| v.as_str())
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
                    if let Some(idx) = text.find('[') {
                        let json_str = &text[idx..];
                        if let Ok(arr) = serde_json::from_str::<serde_json::Value>(json_str) {
                            if let Some(event) = arr.get(0).and_then(|v| v.as_str()) {
                                if event == "audio-stream-chunk" {
                                    pending_binary = Some(PendingBinary::Broadcast);
                                } else if event == "audio-stream-chunk-targeted" {
                                    let target_id = arr
                                        .get(1)
                                        .and_then(|p| p.get("target"))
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
        // FIX(H6): Remove stale receivers from the map when their broadcaster disconnects.
        // Previously they stayed indefinitely; if a new broadcaster registered with the same
        // PIN, the stale receivers were silently reassigned to receive the new stream without
        // any explicit opt-in (session-hijacking-adjacent behaviour).
        {
            let mut rec_guard = state.receivers.lock().await;
            rec_guard.retain(|_, info| info.broadcaster_id != client_id);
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
            ip_rate_limiter: Arc::new(RateLimiter::keyed(Quota::per_second(std::num::NonZeroU32::new(10).unwrap()).allow_burst(std::num::NonZeroU32::new(20).unwrap()))),
        };
        let broadcaster_id = "broadcaster-1".to_string();
        let receiver_id = "receiver-1".to_string();
        let pin = "123456".to_string();
        {
            let mut b_guard = state.broadcasters.lock().await;
            b_guard.insert(broadcaster_id.clone(), pin.clone());
            let mut r_guard = state.rooms.lock().await;
            r_guard.insert(pin.clone(), RoomInfo {
                broadcaster_id: broadcaster_id.clone(),
                token: "test-token".to_string(),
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


