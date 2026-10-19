use std::collections::HashMap;
use web_sys::{RtcDataChannel, RtcPeerConnection};

pub struct PeerManager {
    peers: HashMap<String, RtcPeerConnection>,
    channels: HashMap<String, RtcDataChannel>,
}

impl PeerManager {
    pub fn new() -> Self {
        PeerManager {
            peers: HashMap::new(),
            channels: HashMap::new(),
        }
    }

    pub fn close_all(&mut self) {
        for (_, channel) in self.channels.drain() {
            channel.close();
        }
        for (_, peer) in self.peers.drain() {
            peer.close();
        }
    }

    pub fn broadcast(&self, packet: &[u8]) {
        for channel in self.channels.values() {
            if channel.ready_state() == web_sys::RtcDataChannelState::Open {
                // Ignore errors (e.g. buffer full) to prevent crashing on slow clients
                let _ = channel.send_with_u8_array(packet);
            }
        }
    }
}
