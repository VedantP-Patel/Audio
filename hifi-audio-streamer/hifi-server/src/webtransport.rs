use dashmap::DashMap;
use std::sync::Arc;
use tracing::{error, info, warn};
use wtransport::Endpoint;
use wtransport::ServerConfig;
use wtransport::endpoint::IncomingSession;
use wtransport::tls::Identity;

use crate::state::AppState;

use std::sync::LazyLock;

static WT_RECEIVERS: LazyLock<Arc<DashMap<String, Arc<wtransport::Connection>>>> =
    LazyLock::new(|| Arc::new(DashMap::new()));

pub async fn start_webtransport_server(state: AppState) {
    // Paths are env-overridable so a container can mount real certificates
    // read-only instead of relying on the process CWD holding a pair of
    // self-signed files. Defaults keep the previous local-dev behaviour.
    let cert_path = std::env::var("TLS_CERT_PATH").unwrap_or_else(|_| "cert.pem".to_string());
    let key_path = std::env::var("TLS_KEY_PATH").unwrap_or_else(|_| "key.pem".to_string());
    let identity = match Identity::load_pemfiles(&cert_path, &key_path).await {
        Ok(id) => id,
        Err(e) => {
            warn!(
                "Could not load {}/{} for WebTransport: {:?}. WebTransport will be disabled.",
                cert_path, key_path, e
            );
            return;
        }
    };

    let config = ServerConfig::builder()
        .with_bind_default(4433)
        .with_identity(identity)
        .build();

    let endpoint = match Endpoint::server(config) {
        Ok(e) => e,
        Err(e) => {
            error!("Failed to bind WebTransport endpoint: {}", e);
            return;
        }
    };

    info!("[OK] HTTP/3 WebTransport (QUIC) Engine listening on UDP port 4433");

    loop {
        let incoming = endpoint.accept().await;
        let state_clone = state.clone();
        tokio::spawn(async move {
            handle_incoming_session(incoming, state_clone).await;
        });
    }
}

async fn handle_incoming_session(incoming: IncomingSession, state: AppState) {
    let peer_ip = incoming.remote_address().ip().to_string();
    if state.ip_rate_limiter.check_key(&peer_ip).is_err() {
        warn!(
            "WebTransport connection rejected: rate limit exceeded for IP {}",
            peer_ip
        );
        return;
    }

    let session_request = match incoming.await {
        Ok(req) => req,
        Err(e) => {
            warn!("Failed to accept incoming WebTransport session: {}", e);
            return;
        }
    };

    let path_full = session_request.path().to_string();
    let mut query = "";
    let path = if let Some((p, q)) = path_full.split_once('?') {
        query = q;
        p.to_string()
    } else {
        path_full.clone()
    };

    // Path format: /transport/<pin>/<session_id>
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 4 {
        warn!("Invalid WebTransport path: {}", path);
        session_request.not_found().await;
        return;
    }

    let pin = parts[2].to_string();
    let session_id = parts[3].to_string();
    let mut role = "receiver";
    for param in query.split('&') {
        if param == "role=broadcaster" {
            role = "broadcaster";
            break;
        }
    }

    // Validate PIN before accepting the QUIC session
    if !state.rooms.contains_key(&pin) {
        warn!("WebTransport connection rejected: invalid PIN {}", pin);
        session_request.forbidden().await;
        return;
    }

    let connection = match session_request.accept().await {
        Ok(c) => c,
        Err(e) => {
            warn!("Failed to establish WebTransport connection: {}", e);
            return;
        }
    };

    if role == "receiver" {
        info!("WebTransport Receiver connected: {}", session_id);
        WT_RECEIVERS.insert(session_id.clone(), Arc::new(connection));

        let sid = session_id.clone();
        tokio::spawn(async move {
            let conn = {
                if let Some(c) = WT_RECEIVERS.get(&sid) {
                    c.value().clone()
                } else {
                    return;
                }
            };
            loop {
                if conn.receive_datagram().await.is_err() {
                    break;
                }
            }
            WT_RECEIVERS.remove(&sid);
            info!("WebTransport Receiver disconnected: {}", sid);
        });
    } else {
        info!("WebTransport Broadcaster connected for PIN: {}", pin);

        loop {
            if let Ok(datagram) = connection.receive_datagram().await {
                let targets: Vec<String> = {
                    let recs = &state.receivers;
                    recs.iter()
                        .map(|r| r.value().clone())
                        .filter(|r| r.pin == pin)
                        .map(|r| r.session_id.clone())
                        .collect()
                };

                for sid in targets {
                    if let Some(receiver_conn) = WT_RECEIVERS.get(&sid) {
                        let _ = receiver_conn.send_datagram(datagram.as_ref());
                    }
                }
                if let Some(udp) = &state.udp_socket {
                    crate::state::cache_relayed_packet(&state, &pin, datagram.as_ref());
                    for entry in state.native_listeners.iter() {
                        let listener = entry.value();
                        if listener.last_seen.elapsed().as_secs() < 60 && listener.pin == pin {
                            let _ = udp.send_to(datagram.as_ref(), listener.addr(*entry.key()));
                        }
                    }
                }
            } else {
                info!("WebTransport Broadcaster disconnected for PIN: {}", pin);
                break;
            }
        }
    }
}
