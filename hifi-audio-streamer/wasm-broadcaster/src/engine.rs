use wasm_bindgen::prelude::*;
use web_sys::console;

use crate::webrtc::PeerManager;
use crate::signaling::SignalingClient;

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

    #[wasm_bindgen]
    pub fn start_broadcast(&mut self) -> Result<(), JsValue> {
        if self.is_streaming {
            return Ok(());
        }
        self.is_streaming = true;
        console::log_1(&"Rust WASM Broadcast Started".into());
        // In a full implementation, we'd setup the AudioContext and RingBuffer here.
        Ok(())
    }

    #[wasm_bindgen]
    pub fn stop_broadcast(&mut self) {
        self.is_streaming = false;
        self.peers.close_all();
        console::log_1(&"Rust WASM Broadcast Stopped".into());
    }
    
    #[wasm_bindgen]
    pub fn send_audio_packet(&mut self, packet: &[u8]) {
        if !self.is_streaming { return; }
        self.peers.broadcast(packet);
    }
}
