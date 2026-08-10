use log::{error, info, warn};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use wtransport::endpoint::IncomingSession;
use wtransport::Endpoint;
use wtransport::ServerConfig;
use wtransport::tls::Identity;

use crate::signaling::AppState;

lazy_static::lazy_static! {
    // Map of session_id -> wtransport::Connection
    static ref WT_RECEIVERS: Arc<RwLock<HashMap<String, wtransport::Connection>>> = Arc::new(RwLock::new(HashMap::new()));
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

    info!("✔ HTTP/3 WebTransport (QUIC) Engine listening on UDP port 4433");

    loop {
        let incoming = endpoint.accept().await;
        let state_clone = state.clone();
        tokio::spawn(async move {
            handle_incoming_session(incoming, state_clone).await;
        });
    }
}

async fn handle_incoming_session(incoming: IncomingSession, _state: AppState) {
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

    let _pin = parts[2].to_string();
    let session_id = parts[3].to_string();
    let role = if query.contains("role=broadcaster") { "broadcaster" } else { "receiver" };

    if role == "receiver" {
        info!("WebTransport Receiver connected: {}", session_id);
        WT_RECEIVERS.write().await.insert(session_id.clone(), connection);
    } else {
        info!("WebTransport Broadcaster connected for receiver: {}", session_id);
        
        loop {
            match connection.receive_datagram().await {
                Ok(datagram) => {
                    let receivers = WT_RECEIVERS.read().await;
                    if let Some(receiver_conn) = receivers.get(&session_id) {
                        // Forward the raw UDP datagram directly to the receiver's QUIC session!
                        let _ = receiver_conn.send_datagram(datagram.as_ref());
                    }
                }
                Err(_) => {
                    info!("WebTransport Broadcaster disconnected for receiver: {}", session_id);
                    break;
                }
            }
        }
    }
}
