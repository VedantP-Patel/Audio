use dashmap::DashMap;
use log::{error, info, warn};
use std::sync::Arc;
use wtransport::endpoint::IncomingSession;
use wtransport::Endpoint;
use wtransport::ServerConfig;
use wtransport::tls::Identity;

use crate::state::AppState;

lazy_static::lazy_static! {
    // Lock-free concurrent sharded map of session_id -> Arc<wtransport::Connection>
    static ref WT_RECEIVERS: Arc<DashMap<String, Arc<wtransport::Connection>>> = Arc::new(DashMap::new());
}

pub async fn start_webtransport_server(state: AppState) {
    // Attempt to load self-signed certs for local development.
    // In production, you would mount valid letsencrypt certs here.
    let identity = match Identity::load_pemfiles("cert.pem", "key.pem").await {
        Ok(id) => id,
        Err(e) => {
            warn!("Could not load cert.pem/key.pem for WebTransport: {:?}. WebTransport will be disabled.", e);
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

    let connection = match session_request.accept().await {
        Ok(c) => c,
        Err(e) => {
            warn!("Failed to establish WebTransport connection: {}", e);
            return;
        }
    };

    // Path format: /transport/<pin>/<session_id>
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 4 {
        warn!("Invalid WebTransport path: {}", path);
        return;
    }

    let pin = parts[2].to_string();
    let session_id = parts[3].to_string();
    let role = if query.contains("role=broadcaster") { "broadcaster" } else { "receiver" };

    if role == "receiver" {
        info!("WebTransport Receiver connected: {}", session_id);
        WT_RECEIVERS.insert(session_id.clone(), Arc::new(connection));
    } else {
        info!("WebTransport Broadcaster connected for PIN: {}", pin);
        
        loop {
            match connection.receive_datagram().await {
                Ok(datagram) => {
                    let targets: Vec<String> = {
                        let recs = &state.receivers;
                        recs.iter().map(|r| r.value().clone())
                            .filter(|r| r.pin == pin)
                            .map(|r| r.session_id.clone())
                            .collect()
                    };
                    
                    for sid in targets {
                        if let Some(receiver_conn) = WT_RECEIVERS.get(&sid) {
                            let _ = receiver_conn.send_datagram(datagram.as_ref());
                        }
                    }
                }
                Err(_) => {
                    info!("WebTransport Broadcaster disconnected for PIN: {}", pin);
                    break;
                }
            }
        }
    }
}
