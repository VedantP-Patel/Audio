import re

with open(r'd:\Audio\hifi-audio-streamer\hifi-server\src\signaling.rs', 'r', encoding='utf-8') as f:
    content = f.read()

# We want to extract structs and their derives, up to get_multicast_addr_for_pin
start_idx = content.find('#[derive(Clone)]\npub struct AppState {')
end_idx = content.find('pub fn classify_receiver_ip')

if start_idx != -1 and end_idx != -1:
    extracted = content[start_idx:end_idx]
    
    # Write to state.rs
    state_rs_content = '''use std::sync::Arc;
use dashmap::DashMap;
use tokio::sync::mpsc;
use axum::extract::ws::Message;
use std::net::UdpSocket;
use serde::{Deserialize, Serialize};
use governor::{RateLimiter, DefaultKeyedStateStore, Quota};

''' + extracted
    with open(r'd:\Audio\hifi-audio-streamer\hifi-server\src\state.rs', 'w', encoding='utf-8') as f:
        f.write(state_rs_content)
        
    # Remove from signaling.rs
    new_signaling = content[:start_idx] + "use crate::state::*;\n" + content[end_idx:]
    with open(r'd:\Audio\hifi-audio-streamer\hifi-server\src\signaling.rs', 'w', encoding='utf-8') as f:
        f.write(new_signaling)
    print("Split successful!")
else:
    print("Could not find start or end indices")
