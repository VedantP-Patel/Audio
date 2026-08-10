use wasm_bindgen::prelude::*;
use web_sys::{console, WebSocket};

pub struct SignalingClient {
    // Held for ownership — dropping ws closes the WebSocket connection.
    #[allow(dead_code)]
    ws: WebSocket,
}

impl SignalingClient {
    pub fn new(room_pin: String) -> Result<Self, JsValue> {
        let ws = WebSocket::new("/socket.io/?EIO=4&transport=websocket")?;
        
        let ws_clone = ws.clone();
        let onopen = Closure::wrap(Box::new(move || {
            console::log_1(&"Rust WASM WebSocket connected".into());
            // Send engine.io upgrade/ping packet
            let _ = ws_clone.send_with_str("40");
            
            // Send socket.io join event
            let join_event = format!(r#"42["host-room",{{"pin":"{}"}}]"#, room_pin);
            let _ = ws_clone.send_with_str(&join_event);
        }) as Box<dyn FnMut()>);
        
        ws.set_onopen(Some(onopen.as_ref().unchecked_ref()));
        onopen.forget();
        
        Ok(SignalingClient { ws })
    }
}
