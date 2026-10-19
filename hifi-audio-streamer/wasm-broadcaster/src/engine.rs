use wasm_bindgen::prelude::*;
use web_sys::console;

use crate::signaling::SignalingClient;
use crate::webrtc::PeerManager;

#[wasm_bindgen]
pub struct BroadcasterEngine {
    // Held for ownership — dropping these would close the WebSocket/connections.
    #[allow(dead_code)]
    signaling: SignalingClient,
    peers: PeerManager,
    is_streaming: bool,
}

#[wasm_bindgen]
impl BroadcasterEngine {
    #[wasm_bindgen(constructor)]
    pub fn new(room_pin: String) -> Result<BroadcasterEngine, JsValue> {
        console::log_1(&"Initializing Rust WASM Broadcaster Engine...".into());
        let signaling = SignalingClient::new(room_pin)?;
        let peers = PeerManager::new();

        Ok(BroadcasterEngine {
            signaling,
            peers,
            is_streaming: false,
        })
    }

    /// Arm the broadcaster.
    ///
    /// Infallible today because this is still a stub: the AudioContext and ring
    /// buffer setup that can actually fail has not been written yet (see the
    /// audit's web findings). It returns `()` rather than `Result<(), JsValue>`
    /// so the signature does not advertise an error path that cannot occur;
    /// re-add the `Result` in the same commit that adds the fallible setup.
    #[wasm_bindgen]
    pub fn start_broadcast(&mut self) {
        if self.is_streaming {
            return;
        }
        self.is_streaming = true;
        console::log_1(&"Rust WASM Broadcast Started".into());
    }

    #[wasm_bindgen]
    pub fn stop_broadcast(&mut self) {
        self.is_streaming = false;
        self.peers.close_all();
        console::log_1(&"Rust WASM Broadcast Stopped".into());
    }

    #[wasm_bindgen]
    pub fn send_audio_packet(&mut self, packet: &[u8]) {
        if !self.is_streaming {
            return;
        }
        self.peers.broadcast(packet);
    }
}
