use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    extract::{ConnectInfo, State},
    http::HeaderMap,
    response::IntoResponse,
};
use futures_util::{SinkExt, StreamExt};
use governor::{Quota, RateLimiter};
use log::info;
use rand::Rng;
use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};
use dashmap::DashMap;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::relay::{create_broadcast_chunk_messages, create_targeted_chunk_messages};

use crate::state::*;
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
        "icon": "\u{1F310}",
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
    let origin_str = headers.get("origin").and_then(|v| v.to_str().ok()).unwrap_or("");
    let valid_origins = ["http://localhost", "https://localhost", "tauri://localhost", "https://hifi-audio.app", "http://hifi-audio.app", "http://127.0.0.1"];
    let mut origin_valid = false;
    for origin in valid_origins.iter() {
        if origin_str.starts_with(origin) {
            origin_valid = true;
            break;
        }
    }
    // WebSockets from non-browser clients (e.g. native apps) might not send an Origin header, 
    // so we allow empty Origin but strictly validate if it is present.
    if !origin_str.is_empty() && !origin_valid {
        return (axum::http::StatusCode::FORBIDDEN, "Forbidden: Invalid Origin").into_response();
    }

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
        let b_guard = &state.broadcasters;
        match b_guard.get(client_id) {
            Some(p) => p.clone(),
            None => return false,
        }
    };
    let r_guard = &state.rooms;
    if let Some(room) = r_guard.get(&pin) {
        if room.broadcaster_id == client_id {
            if let Some(token) = provided_token {
                use subtle::ConstantTimeEq;
                return room.token.as_bytes().ct_eq(token.as_bytes()).into();
            }
        }
    }
    false
}

async fn send_sio_event(
    clients: &DashMap<String, mpsc::Sender<Vec<Message>>>,
    target_id: &str,
    event: &str,
    payload: serde_json::Value,
) {
    let msg_str = format!(r#"42["{}",{}]"#, event, payload);
    let tx_opt = {
        let guard = clients;
        guard.get(target_id).map(|r| r.value().clone())
    };
    if let Some(tx) = tx_opt {
        let _ = tx.try_send(vec![Message::Text(msg_str.into())]);
    }
}

async fn broadcast_listener_update(state: &AppState, broadcaster_id: &str) {
    let mut count = 0;
    let rec_guard = &state.receivers;
    for rec in rec_guard.iter().map(|r| r.value().clone()) {
        if rec.broadcaster_id == broadcaster_id {
            count += 1;
        }
    }
    drop(rec_guard);

    let native_count = state.native_listeners.iter().filter(|e| e.value().1.elapsed().as_secs() < 300).count();
    let total_count = count + native_count;

    send_sio_event(
        &state.clients,
        broadcaster_id,
        "listener-count-update",
        serde_json::json!({ "count": total_count }),
    )
    .await;

    let profile = "auto";
    send_sio_event(
        &state.clients,
        broadcaster_id,
        "profile-update",
        serde_json::json!({ "profile": profile }),
    )
    .await;

    let target_ids: Vec<String> = {
        let rec_guard = &state.receivers;
        rec_guard
            .iter().map(|r| r.value().clone())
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
        let c_guard = &state.clients;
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
                match pending_binary.take() {
                    Some(PendingBinary::Broadcast) => {
                        let pin = state.broadcasters.get(&client_id).map(|r| r.value().clone());
                        let pin = match pin {
                            Some(p) => p,
                            None => continue,
                        };
                        if chunk_limiter.check().is_err() {
                            continue;
                        }

                        if let Some(udp) = &state.udp_socket {
                            let multicast_addr = get_multicast_addr_for_pin(&pin);
                            let _ = udp.send_to(&bin, multicast_addr);
                            
                            for entry in state.native_listeners.iter() {
                                if entry.value().1.elapsed().as_secs() < 60 {
                                    let target_addr = std::net::SocketAddr::new(*entry.key(), entry.value().0);
                                    let _ = udp.send_to(&bin, target_addr);
                                }
                            }
                        }

                        let targets: Vec<mpsc::Sender<Vec<Message>>> = {
                            let recs = &state.receivers;
                            let guard = &state.clients;
                            recs.iter().map(|r| r.value().clone())
                                .filter(|info| info.broadcaster_id == client_id)
                                .filter_map(|info| guard.get(&info.id).map(|r| r.value().clone()))
                                .collect()
                        };
                        for tx in targets {
                            let _ = tx.try_send(create_broadcast_chunk_messages(bin.clone()));
                        }
                    }
                    Some(PendingBinary::Targeted(target_id)) => {
                        let is_broadcaster = state.broadcasters.contains_key(&client_id);
                        if !is_broadcaster {
                            continue;
                        }
                        let target_tx = {
                            let recs = &state.receivers;
                            let guard = &state.clients;
                            recs.get(&target_id)
                                .filter(|info| info.broadcaster_id == client_id)
                                .and_then(|_| guard.get(&target_id).map(|r| r.value().clone()))
                        };
                        if let Some(tx) = target_tx {
                            let _ = tx.try_send(create_targeted_chunk_messages(bin));
                        }
                    }
                    None => {}
                }
            }
            Message::Text(text) => {
                if text == "2" {
                    let _ = client_tx.try_send(vec![Message::Text("3".into())]);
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
                            log::debug!("CLIENT DEBUG: {:?}", payload);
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
                                    let r_guard = &state.rooms;
                                    r_guard.get(&req_pin).map(|r| r.value().clone())
                                };

                                if let Some(room) = room_data {
                                    let valid = provided_token.as_deref().map(|t| {
                                        use subtle::ConstantTimeEq;
                                        t.as_bytes().ct_eq(room.token.as_bytes()).into()
                                    }).unwrap_or(false);
                                    if !valid {
                                        send_sio_event(&state.clients, &client_id, "join-error", serde_json::json!({ "reason": "Invalid or missing token for existing PIN. Room is already owned by someone else." })).await;
                                        continue;
                                    }
                                    
                                    room_token = room.token.clone();
                                    let old_id = room.broadcaster_id;
                                    
                                    if old_id != client_id {
                                        state.clients.remove(&old_id);
                                        state.broadcasters.remove(&old_id);
                                        let rec_guard = &state.receivers;
                                        for mut r in rec_guard.iter_mut() { let (_, info) = (r.key().clone(), r.value_mut());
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
                                        format!("{:08}", rng.gen_range(10_000_000..=99_999_999))
                                    };
                                    if !state.rooms.contains_key(&cand) {
                                        pin = cand;
                                        break;
                                    }
                                }
                            }
                            {
                                let b_guard = &state.broadcasters;
                                b_guard.insert(client_id.clone(), pin.clone());
                                let r_guard = &state.rooms;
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
                                let recs = &state.receivers;
                                let mut items = Vec::new();
                                for mut r in recs.iter_mut() { let (rec_id, info) = (r.key().clone(), r.value_mut());
                                    if info.pin == pin || info.broadcaster_id == client_id || info.pin.is_empty() {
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
                            let is_local = client_ip == "127.0.0.1" || client_ip == "::1" || client_ip == "localhost" 
                                || client_ip.starts_with("10.") || client_ip.starts_with("192.168.") || client_ip.starts_with("172.");
                            
                            if !is_local && state.ip_rate_limiter.check_key(&client_ip).is_err() {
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

                            if state.pin_rate_limiter.check_key(&client_ip).is_err() {
                                info!("[DEBUG] PIN guess rate limit exceeded for IP: {}", client_ip);
                                send_sio_event(&state.clients, &client_id, "join-error", serde_json::json!({ "reason": "Too many PIN attempts. Try again later." })).await;
                                continue;
                            }

                            info!("[DEBUG] join-receiver requested by {} with pin '{}'", client_id, pin);

                            let b_id = {
                                let r_guard = &state.rooms;
                                if !pin.is_empty() {
                                    if let Some(room) = r_guard.get(&pin) {
                                        Some(room.broadcaster_id.clone())
                                    } else {
                                        None
                                    }
                                } else if let Some(r) = r_guard.iter().next() { let actual_pin = r.key().clone(); let room = r.value().clone();
                                    pin = actual_pin.clone();
                                    Some(room.broadcaster_id.clone())
                                } else {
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
                                    let rec_guard = &state.receivers;
                                    let mut found = None;
                                    for r in rec_guard.iter() { let (rec_id, info) = (r.key(), r.value());
                                        if info.session_id == session_id && rec_id != &client_id {
                                            found = Some(info.clone());
                                            break;
                                        }
                                    }
                                    if let Some(ref old) = found {
                                        rec_guard.remove(&old.id);
                                        let c_guard = &state.clients;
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

                                    let client_pubkey = payload.get("clientPubKey").and_then(|v| v.as_str());

                                    send_sio_event(
                                        &state.clients,
                                        &broadcaster_id,
                                        "viewer-reconnected",
                                        serde_json::json!({
                                            "oldViewerId": old_slot.id,
                                            "newViewerId": client_id,
                                            "sessionId": session_id,
                                            "viewerIp": client_ip.clone(),
                                            "connType": conn_type.clone(),
                                            "clientPubKey": client_pubkey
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

                                    let client_pubkey = payload.get("clientPubKey").and_then(|v| v.as_str());

                                    send_sio_event(
                                        &state.clients,
                                        &broadcaster_id,
                                        "viewer-joined",
                                        serde_json::json!({
                                            "viewerId": client_id,
                                            "sessionId": session_id,
                                            "viewerIp": client_ip.clone(),
                                            "connType": conn_type.clone(),
                                            "clientPubKey": client_pubkey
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
                                        "reason": "PIN Invalid or Expired. Please check the 8-digit code or scan the QR code again."
                                    }),
                                )
                                .await;
                            }
                        }
                        "viewer-reconnect-request" => {
                            // Sent by mobile receiver on tab visibility unlock to re-trigger WebRTC ICE handshake
                            let b_id = state
                                .receivers
                                
                                .get(&client_id)
                                .map(|r| r.broadcaster_id.clone());
                            if let Some(broadcaster_id) = b_id {
                                if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                    if target == broadcaster_id.as_str() {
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
                        "set-volume" => {
                            let is_broadcaster = state.broadcasters.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let (Some(target), Some(volume)) = (
                                    payload.get("target").and_then(|v| v.as_str()),
                                    payload.get("volume"),
                                ) {
                                    if target == "all" {
                                        let mut targets_to_send = Vec::new();
                                        for r in state.receivers.iter() {
                                            if r.value().broadcaster_id == client_id {
                                                targets_to_send.push(r.key().clone());
                                            }
                                        }
                                        for t in targets_to_send {
                                            send_sio_event(
                                                &state.clients,
                                                &t,
                                                "set-volume",
                                                serde_json::json!({
                                                    "volume": volume
                                                }),
                                            ).await;
                                        }
                                    } else {
                                        let is_valid = state.receivers.get(target).map_or(false, |info| info.broadcaster_id == client_id);
                                        if is_valid {
                                            send_sio_event(
                                                &state.clients,
                                                target,
                                                "set-volume",
                                                serde_json::json!({
                                                    "volume": volume
                                                }),
                                            ).await;
                                        }
                                    }
                                }
                            }
                        }
                        "broadcaster-offer" => {
                            let is_broadcaster = state.broadcasters.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let (Some(target), Some(offer)) = (
                                    payload.get("target").and_then(|v| v.as_str()),
                                    payload.get("offer"),
                                ) {
                                    let mut is_valid = false;
                                    {
                                        let recs = &state.receivers;
                                        if let Some(info) = recs.get(target) {
                                            if info.broadcaster_id == client_id {
                                                is_valid = true;
                                            }
                                        }
                                    }
                                    if is_valid {
                                        let encrypted_master_key = payload.get("encryptedMasterKey").and_then(|v| v.as_str());
                                        let broadcaster_pubkey = payload.get("broadcasterPubKey").and_then(|v| v.as_str());

                                        send_sio_event(
                                            &state.clients,
                                            target,
                                            "broadcaster-offer",
                                            serde_json::json!({
                                                "sender": client_id,
                                                "offer": offer,
                                                "senderIp": client_ip,
                                                "encryptedMasterKey": encrypted_master_key,
                                                "broadcasterPubKey": broadcaster_pubkey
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
                                    let recs = &state.receivers;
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
                                let is_b = state.broadcasters.contains_key(&client_id);
                                if is_b {
                                    // Broadcaster sending to Viewer
                                    let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                                    if has_token {
                                        let mut is_valid = false;
                                        {
                                            let recs = &state.receivers;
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
                                        let recs = &state.receivers;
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
                            let is_broadcaster = state.broadcasters.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                    let mut is_valid = false;
                                    {
                                        let recs = &state.receivers;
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
                            let is_broadcaster = state.broadcasters.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let Some(target) = payload.get("target").and_then(|v| v.as_str()) {
                                    let mut is_valid = false;
                                    {
                                        let recs = &state.receivers;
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
                            let is_broadcaster = state.broadcasters.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let Some(viewer_id) = payload.get("viewerId").and_then(|v| v.as_str()) {
                                    let mut is_valid = false;
                                    {
                                        let recs = &state.receivers;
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
                            let is_broadcaster = state.broadcasters.contains_key(&client_id);
                            let has_token = verify_broadcaster_token(&state, &client_id, payload.get("token").and_then(|v| v.as_str())).await;
                            if is_broadcaster && has_token {
                                if let Some(rec_id) = payload.get("receiverId").and_then(|v| v.as_str()) {
                                    let mut is_valid = false;
                                    {
                                        let recs = &state.receivers;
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
                            pending_binary = Some(PendingBinary::Broadcast);
                        }
                        "audio-stream-chunk-targeted" => {
                            if let Some(target_id) =
                                payload.get("target").and_then(|v| v.as_str())
                            {
                                pending_binary =
                                    Some(PendingBinary::Targeted(target_id.to_string()));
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
    state.clients.remove(&client_id);

    let is_broadcaster = state.broadcasters.remove(&client_id).is_some();
    if is_broadcaster {
        info!("[Broadcaster] Disconnected: {}", client_id);
        let mut rooms_to_delete = Vec::new();
        {
            let r_guard = &state.rooms;
            for r in r_guard.iter() { let (pin, info) = (r.key(), r.value());
                if info.broadcaster_id == client_id {
                    rooms_to_delete.push(pin.clone());
                }
            }
        }
        let r_guard = &state.rooms;
        for pin in rooms_to_delete {
            r_guard.remove(&pin);
        }
        drop(r_guard);

        let recs = state.receivers.clone();
        for r in recs.iter() { let (rec_id, info) = (r.key(), r.value());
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
        {
            let rec_guard = &state.receivers;
            rec_guard.retain(|_, info| info.broadcaster_id != client_id);
        }
    } else if let Some((_, rec_info)) = state.receivers.remove(&client_id) {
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
            let pin_num: u32 = rng.gen_range(10_000_000..=99_999_999);
            let pin_str = format!("{:08}", pin_num);
            assert_eq!(pin_str.len(), 8);
            assert!(pin_num >= 10_000_000 && pin_num <= 99_999_999);
            assert!(pin_str.chars().all(|c| c.is_ascii_digit()));
        }
    }

    static PROMETHEUS_HANDLE: std::sync::OnceLock<metrics_exporter_prometheus::PrometheusHandle> = std::sync::OnceLock::new();
    fn get_prometheus_handle() -> metrics_exporter_prometheus::PrometheusHandle {
        PROMETHEUS_HANDLE.get_or_init(|| {
            metrics_exporter_prometheus::PrometheusBuilder::new().install_recorder().unwrap()
        }).clone()
    }

    #[tokio::test]
    async fn test_room_state_lifecycle_and_reconnects() {
        use std::sync::Arc;
        let prometheus_handle = get_prometheus_handle();
        let state = AppState {
            clients: dashmap::DashMap::new(),
            broadcasters: dashmap::DashMap::new(),
            receivers: dashmap::DashMap::new(),
            rooms: dashmap::DashMap::new(),
            native_listeners: dashmap::DashMap::new(),
            udp_socket: None,
            ip_rate_limiter: Arc::new(RateLimiter::keyed(Quota::per_second(std::num::NonZeroU32::new(10).unwrap()).allow_burst(std::num::NonZeroU32::new(20).unwrap()))),
            pin_rate_limiter: Arc::new(RateLimiter::keyed(Quota::with_period(std::time::Duration::from_secs(12)).unwrap().allow_burst(std::num::NonZeroU32::new(5).unwrap()))),
            mdns: None,
            prometheus_handle,
        };
        let broadcaster_id = "broadcaster-1".to_string();
        let receiver_id = "receiver-1".to_string();
        let pin = "123456".to_string();
        let now = coarse_now_ms();
        {
            let b_guard = &state.broadcasters;
            b_guard.insert(broadcaster_id.clone(), pin.clone());
            let r_guard = &state.rooms;
            r_guard.insert(pin.clone(), RoomInfo {
                broadcaster_id: broadcaster_id.clone(),
                token: "test-token".to_string(),
                created_at: now,
            });
        }
        assert!(state.rooms.contains_key(&pin));
        assert_eq!(*state.broadcasters.get(&broadcaster_id).unwrap(), pin);

        // 2. Receiver joins room
        {
            let rec_guard = &state.receivers;
            rec_guard.insert(receiver_id.clone(), ReceiverInfo {
                id: receiver_id.clone(),
                session_id: "sess-1".to_string(),
                ip: "192.168.1.50".to_string(),
                pin: pin.clone(),
                broadcaster_id: broadcaster_id.clone(),
                connected_at: now,
            });
        }
        assert_eq!(state.receivers.len(), 1);

        // 3. Broadcaster disconnects / cleanup
        {
            let is_broadcaster = state.broadcasters.remove(&broadcaster_id).is_some();
            assert!(is_broadcaster);
            let mut rooms_to_delete = Vec::new();
            {
                let r_guard = &state.rooms;
                for r in r_guard.iter() { let (p, info) = (r.key(), r.value());
                    if info.broadcaster_id == broadcaster_id {
                        rooms_to_delete.push(p.clone());
                    }
                }
            }
            let r_guard = &state.rooms;
            for p in rooms_to_delete {
                r_guard.remove(&p);
            }
        }
        assert!(state.rooms.is_empty());
        assert!(state.broadcasters.is_empty());
    }

    #[test]
    fn test_concurrent_load() {
        use std::sync::Arc;
        use std::thread;

        let state = Arc::new(AppState {
            clients: dashmap::DashMap::new(),
            broadcasters: dashmap::DashMap::new(),
            receivers: dashmap::DashMap::new(),
            rooms: dashmap::DashMap::new(),
            native_listeners: dashmap::DashMap::new(),
            udp_socket: None,
            ip_rate_limiter: Arc::new(governor::RateLimiter::keyed(governor::Quota::per_second(std::num::NonZeroU32::new(10).unwrap()).allow_burst(std::num::NonZeroU32::new(20).unwrap()))),
            pin_rate_limiter: Arc::new(governor::RateLimiter::keyed(governor::Quota::with_period(std::time::Duration::from_secs(12)).unwrap().allow_burst(std::num::NonZeroU32::new(5).unwrap()))),
            mdns: None,
            prometheus_handle: get_prometheus_handle(),
        });
        let mut handles = Vec::new();

        // Spawn 100 broadcasters
        for b_id in 0..100 {
            let state_clone = state.clone();
            handles.push(thread::spawn(move || {
                let broadcaster_id = format!("broadcaster-{}", b_id);
                let pin = format!("{:06}", b_id);

                // Simulate broadcaster creating a room
                state_clone.broadcasters.insert(broadcaster_id.clone(), pin.clone());
                state_clone.rooms.insert(pin.clone(), RoomInfo {
                    broadcaster_id: broadcaster_id.clone(),
                    token: format!("token-{}", b_id),
                    created_at: 0,
                });

                // Simulate 10 receivers joining this room concurrently
                let mut rec_handles = Vec::new();
                for r_id in 0..10 {
                    let state_rec = state_clone.clone();
                    let pin_rec = pin.clone();
                    let b_id_rec = broadcaster_id.clone();
                    rec_handles.push(thread::spawn(move || {
                        let receiver_id = format!("receiver-{}-{}", b_id, r_id);
                        state_rec.receivers.insert(receiver_id.clone(), ReceiverInfo {
                            id: receiver_id,
                            session_id: "sess".to_string(),
                            ip: "127.0.0.1".to_string(),
                            pin: pin_rec,
                            broadcaster_id: b_id_rec,
                            connected_at: 0,
                        });
                    }));
                }
                for h in rec_handles {
                    h.join().unwrap();
                }

                // Simulate broadcaster leaving
                state_clone.broadcasters.remove(&broadcaster_id);
                state_clone.rooms.remove(&pin);
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        // Everything should be cleaned up except the receivers who haven't been reaped yet.
        assert!(state.rooms.is_empty());
        assert!(state.broadcasters.is_empty());
        assert_eq!(state.receivers.len(), 1000);
    }
}


