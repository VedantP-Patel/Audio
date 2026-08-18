use std::sync::Arc;
use dashmap::DashMap;
use tokio::sync::mpsc;
use axum::extract::ws::Message;
use std::net::UdpSocket;
use governor::{RateLimiter, state::keyed::DefaultKeyedStateStore};

#[derive(Clone)]
pub struct AppState {
    pub clients: DashMap<String, mpsc::Sender<Vec<Message>>>,
    pub broadcasters: DashMap<String, String>, // client_id -> pin
    pub receivers: DashMap<String, ReceiverInfo>, // client_id -> ReceiverInfo
    pub rooms: DashMap<String, RoomInfo>,       // pin -> RoomInfo
    pub udp_socket: Option<Arc<UdpSocket>>,
    pub native_listeners: DashMap<std::net::IpAddr, (u16, std::time::Instant)>,
    pub ip_rate_limiter: Arc<RateLimiter<String, DefaultKeyedStateStore<String>, governor::clock::DefaultClock>>,
    pub pin_rate_limiter: Arc<RateLimiter<String, DefaultKeyedStateStore<String>, governor::clock::DefaultClock>>,
    pub mdns: Option<mdns_sd::ServiceDaemon>,
    pub prometheus_handle: metrics_exporter_prometheus::PrometheusHandle,
}

pub fn get_multicast_addr_for_pin(pin: &str) -> std::net::SocketAddrV4 {
    let pin_num: u32 = pin.parse().unwrap_or(0);
    let octet1 = ((pin_num >> 16) & 0xFF) as u8;
    let octet2 = ((pin_num >> 8) & 0xFF) as u8;
    let octet3 = (pin_num & 0xFF) as u8;
    std::net::SocketAddrV4::new(std::net::Ipv4Addr::new(239, octet1, octet2, octet3), 41234)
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

