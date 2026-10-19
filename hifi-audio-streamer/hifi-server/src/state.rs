use axum::extract::ws::Message;
use dashmap::DashMap;
use governor::{RateLimiter, state::keyed::DefaultKeyedStateStore};
use std::net::UdpSocket;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Shared server state.
///
/// **Every map here must be behind an `Arc`.** `AppState` is `Clone`, and axum
/// clones it once per request (`State<S>` is `S::from_ref`, which for a `Clone`
/// state is a plain `.clone()`); the background tasks in `main` clone it too. A
/// bare `DashMap` field is deep-copied by that clone, so each websocket
/// connection and each HTTP request would get a *private* room/client table:
/// a broadcaster's room would be invisible to the receiver that joins next, and
/// the room-expiry task would reap a copy nobody reads. `native_listeners` was
/// the only `Arc` field, which is why the UDP relay was the only cross-request
/// table that ever worked.
#[derive(Clone)]
pub struct AppState {
    pub clients: Arc<DashMap<String, mpsc::Sender<Vec<Message>>>>,
    pub broadcasters: Arc<DashMap<String, String>>, // client_id -> pin
    pub receivers: Arc<DashMap<String, ReceiverInfo>>, // client_id -> ReceiverInfo
    pub rooms: Arc<DashMap<String, RoomInfo>>,      // pin -> RoomInfo
    pub udp_socket: Option<Arc<UdpSocket>>,
    pub native_listeners: Arc<DashMap<std::net::IpAddr, NativeListener>>,
    pub ip_rate_limiter:
        Arc<RateLimiter<String, DefaultKeyedStateStore<String>, governor::clock::DefaultClock>>,
    pub pin_rate_limiter:
        Arc<RateLimiter<String, DefaultKeyedStateStore<String>, governor::clock::DefaultClock>>,
    pub mdns: Option<mdns_sd::ServiceDaemon>,
    pub prometheus_handle: metrics_exporter_prometheus::PrometheusHandle,
}

/// One native (Android) receiver that asked for unicast UDP audio.
///
/// This used to be a bare `(u16, Instant)` tuple, which is why the relay had no
/// way to tell one session's listeners from another's: it carried a port and a
/// timestamp and nothing that ties the entry to a room. Registration is now
/// PIN-authenticated and the PIN is stored here, so audio can be fanned out to
/// the listeners of the broadcasting room only.
#[derive(Clone, Debug)]
pub struct NativeListener {
    pub port: u16,
    /// The session PIN this listener authenticated with.
    pub pin: String,
    pub last_seen: std::time::Instant,
}

impl NativeListener {
    /// Registrations go stale after 5 minutes; the keep-alive in the Android
    /// receiver re-registers every few seconds.
    pub const TTL: std::time::Duration = std::time::Duration::from_secs(300);

    #[must_use]
    pub fn is_fresh(&self) -> bool {
        self.last_seen.elapsed() < Self::TTL
    }

    #[must_use]
    pub fn addr(&self, ip: std::net::IpAddr) -> std::net::SocketAddr {
        std::net::SocketAddr::new(ip, self.port)
    }
}

/// Is `ip` an address we are willing to send audio to?
///
/// The relay dereferences a destination that a *client* supplied, so without
/// this check `/api/register_receiver` is a UDP reflector: point it at any host
/// on the internet and the server floods that host with the audio stream. A
/// LAN-audio product only ever needs loopback, private, link-local, or
/// unique-local destinations, so everything else is refused.
#[must_use]
pub fn is_lan_destination(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_private() || v4.is_link_local()
            // 100.64.0.0/10 (RFC 6598) — Tailscale and other CGNAT overlays.
            || (v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]))
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                // fc00::/7 unique-local
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                // fe80::/10 link-local
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                // IPv4-mapped: recurse on the embedded address.
                || v6.to_ipv4_mapped().is_some_and(|m| is_lan_destination(m.into()))
        }
    }
}

#[must_use]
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
    // FIX(16): Track last activity to allow pruning zombied rooms
    pub last_active: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// The one `PrometheusHandle` every test in this crate shares.
///
/// `install_recorder()` sets a *process-global* recorder and can therefore
/// succeed exactly once. Two test modules that each kept their own `OnceLock`
/// raced for it and whichever lost panicked with `FailedToSetGlobalRecorder`,
/// so the handle has to be initialised in one place the whole crate can reach.
#[cfg(test)]
pub(crate) fn test_prometheus_handle() -> metrics_exporter_prometheus::PrometheusHandle {
    static HANDLE: std::sync::OnceLock<metrics_exporter_prometheus::PrometheusHandle> =
        std::sync::OnceLock::new();
    HANDLE
        .get_or_init(|| {
            metrics_exporter_prometheus::PrometheusBuilder::new()
                .install_recorder()
                .unwrap()
        })
        .clone()
}

#[derive(Clone, Debug)]
pub enum PendingBinary {
    Broadcast,
    Targeted(String), // receiver client_id
}

#[cfg(test)]
mod tests {
    use super::is_lan_destination;
    use std::net::IpAddr;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn accepts_the_addresses_a_lan_receiver_actually_has() {
        for s in [
            "127.0.0.1",
            "10.0.0.5",
            "172.16.4.1",
            "172.31.255.254",
            "192.168.1.42",
            "169.254.10.10", // link-local, e.g. USB tethering with no DHCP
            "100.100.0.1",   // CGNAT / Tailscale
            "::1",
            "fd00::1",       // unique-local
            "fe80::1",       // link-local
            "::ffff:192.168.0.9",
        ] {
            assert!(is_lan_destination(ip(s)), "{s} should be relayable");
        }
    }

    #[test]
    fn refuses_public_addresses_so_the_relay_is_not_a_reflector() {
        // Each of these, accepted as a registration destination, turns the audio
        // relay into a UDP amplifier aimed at a third party.
        for s in [
            "8.8.8.8",
            "1.1.1.1",
            "93.184.216.34",
            "172.15.0.1",  // just below 172.16/12
            "172.32.0.1",  // just above 172.31
            "100.63.0.1",  // just below 100.64/10
            "100.128.0.1", // just above 100.127
            "2606:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_lan_destination(ip(s)), "{s} must not be relayable");
        }
    }
}
