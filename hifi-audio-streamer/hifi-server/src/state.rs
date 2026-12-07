use axum::extract::ws::Message;
use dashmap::DashMap;
use governor::{RateLimiter, state::keyed::DefaultKeyedStateStore};
use std::net::{IpAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::time::Instant;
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
    pub relay_cache: Arc<DashMap<String, Arc<std::sync::Mutex<RelayPacketCache>>>>,
    pub ip_rate_limiter:
        Arc<RateLimiter<String, DefaultKeyedStateStore<String>, governor::clock::DefaultClock>>,
    pub pin_rate_limiter:
        Arc<RateLimiter<String, DefaultKeyedStateStore<String>, governor::clock::DefaultClock>>,
    pub mdns: Option<mdns_sd::ServiceDaemon>,
    pub prometheus_handle: metrics_exporter_prometheus::PrometheusHandle,
    pub relay_telemetry: Arc<RelayTelemetry>,
}

/// Lock-free RF/relay telemetry shared between the UDP relay, RTCP NACK responder, and HTTP polling.
pub struct RelayTelemetry {
    pub nack_retransmits_total: AtomicU64,
    pub current_group_delay_ms: AtomicU16,
    pub worst_jitter_ms: AtomicU16,
    pub last_listeners_prune_ms: AtomicU64,
    nack_window_started_ms: AtomicU64,
    nack_window_count: AtomicU64,
    nack_rate_tenths: AtomicU64,
}

impl Default for RelayTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl RelayTelemetry {
    #[must_use]
    pub fn new() -> Self {
        Self {
            nack_retransmits_total: AtomicU64::new(0),
            current_group_delay_ms: AtomicU16::new(0),
            worst_jitter_ms: AtomicU16::new(14),
            last_listeners_prune_ms: AtomicU64::new(0),
            nack_window_started_ms: AtomicU64::new(0),
            nack_window_count: AtomicU64::new(0),
            nack_rate_tenths: AtomicU64::new(0),
        }
    }

    pub fn update_group_metrics(&self, worst_jitter_ms: u16, group_delay_ms: u16) {
        self.worst_jitter_ms
            .store(worst_jitter_ms, Ordering::Relaxed);
        self.current_group_delay_ms
            .store(group_delay_ms, Ordering::Relaxed);
    }

    pub fn record_nack_retransmit(&self, now_ms: u64) {
        self.nack_retransmits_total.fetch_add(1, Ordering::Relaxed);
        let started = self.nack_window_started_ms.load(Ordering::Relaxed);
        if started == 0 || now_ms.saturating_sub(started) >= 2_000 {
            let prev_cnt = self.nack_window_count.swap(1, Ordering::Relaxed);
            let elapsed = now_ms.saturating_sub(started).max(1);
            if started != 0 {
                let tenths = (prev_cnt.saturating_mul(10_000)) / elapsed;
                self.nack_rate_tenths.store(tenths, Ordering::Relaxed);
            }
            self.nack_window_started_ms.store(now_ms, Ordering::Relaxed);
        } else {
            self.nack_window_count.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[must_use]
    pub fn nack_rate_per_s(&self, now_ms: u64) -> f64 {
        let started = self.nack_window_started_ms.load(Ordering::Relaxed);
        if started == 0 {
            return 0.0;
        }
        if now_ms.saturating_sub(started) > 6_000 {
            return 0.0;
        }
        let elapsed = now_ms.saturating_sub(started);
        if elapsed >= 500 {
            let cur = self.nack_window_count.load(Ordering::Relaxed);
            let cur_rate = (cur as f64) * 1000.0 / (elapsed as f64);
            let prev_rate = (self.nack_rate_tenths.load(Ordering::Relaxed) as f64) / 10.0;
            cur_rate.max(prev_rate * 0.5)
        } else {
            (self.nack_rate_tenths.load(Ordering::Relaxed) as f64) / 10.0
        }
    }
}

/// Zero-allocation bounded ring tracking recent per-peer RTCP NACK retransmits to suppress storms.
pub struct NackCooldownTracker {
    entries: [Option<(IpAddr, u16, Instant)>; 128],
    cursor: usize,
}

impl Default for NackCooldownTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl NackCooldownTracker {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: [None; 128],
            cursor: 0,
        }
    }

    /// Returns `true` if `(ip, seq16)` has not been retransmitted within `cooldown_ms`.
    pub fn allow_retransmit(
        &mut self,
        ip: IpAddr,
        seq16: u16,
        now: Instant,
        cooldown_ms: u64,
    ) -> bool {
        let cooldown = std::time::Duration::from_millis(cooldown_ms);
        for slot in &mut self.entries {
            if let Some((prev_ip, prev_seq, prev_at)) = slot
                && *prev_ip == ip
                && *prev_seq == seq16
            {
                if now.saturating_duration_since(*prev_at) < cooldown {
                    return false;
                }
                *prev_at = now;
                return true;
            }
        }
        self.entries[self.cursor] = Some((ip, seq16, now));
        self.cursor = (self.cursor + 1) & 127;
        true
    }
}

/// Group playout floor without penalizing solo (`1` device) or clean small groups (`2..=4`).
#[must_use]
pub fn scaled_group_delay_ms(active_count: usize, worst_jitter_ms: u16) -> u16 {
    if active_count <= 1 {
        return 0;
    }
    let floor = match active_count {
        2..=4 => 16,
        5..=8 => 22,
        _ => 28,
    };
    worst_jitter_ms.clamp(floor, 180)
}

/// Bounded per-room cache of recent relayed audio datagrams for RTCP NACK recovery.
pub struct RelayPacketCache {
    slots: Vec<Option<(u64, Vec<u8>)>>,
}

impl Default for RelayPacketCache {
    fn default() -> Self {
        Self::new()
    }
}

impl RelayPacketCache {
    const CAPACITY: usize = 1024;
    const MASK: usize = Self::CAPACITY - 1;

    #[must_use]
    pub fn new() -> Self {
        Self {
            slots: (0..Self::CAPACITY).map(|_| None).collect(),
        }
    }

    pub fn insert(&mut self, seq: u64, packet: &[u8]) {
        let idx = (seq as usize) & Self::MASK;
        match &mut self.slots[idx] {
            Some((slot_seq, buf)) => {
                *slot_seq = seq;
                buf.clear();
                buf.extend_from_slice(packet);
            }
            slot @ None => {
                *slot = Some((seq, packet.to_vec()));
            }
        }
    }

    #[must_use]
    pub fn get_u16(&self, seq16: u16) -> Option<&[u8]> {
        let idx = (seq16 as usize) & Self::MASK;
        self.slots[idx]
            .as_ref()
            .and_then(|(s, buf)| ((*s & 0xFFFF) as u16 == seq16).then_some(buf.as_slice()))
    }
}

pub fn cache_relayed_packet(state: &AppState, pin: &str, packet: &[u8]) {
    let Some(seq) = hifi_core::packet::sequence_from_header(packet) else {
        return;
    };
    let cache = state
        .relay_cache
        .entry(pin.to_string())
        .or_insert_with(|| Arc::new(std::sync::Mutex::new(RelayPacketCache::new())))
        .value()
        .clone();
    if let Ok(mut guard) = cache.lock() {
        guard.insert(seq, packet);
    }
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
    /// Latest group playout budget (ms, includes receiver DAC pipeline) reported in NTP pings.
    pub jitter_target_ms: u16,
    /// Pure network arrival jitter target (ms, excludes receiver DAC pipeline) reported in NTP pings.
    pub net_jitter_ms: u16,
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
    NativeUdp,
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
            "fd00::1", // unique-local
            "fe80::1", // link-local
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

    #[test]
    fn relay_packet_cache_stores_1024_and_matches_rtp_seq16() {
        let mut cache = super::RelayPacketCache::new();
        let mut pkt = Vec::new();
        hifi_core::packet::build_rtp_packet(
            &mut pkt,
            0x05,
            48_000,
            0x0001_00AB,
            999_999,
            0x1234,
            &[1, 2, 3, 4],
            &None,
        );
        let seq = hifi_core::packet::sequence_from_header(&pkt).unwrap();
        cache.insert(seq, &pkt);
        assert_eq!(cache.get_u16(0x00AB), Some(pkt.as_slice()));
        assert!(cache.get_u16(0x00AC).is_none());
    }

    #[test]
    fn scaled_group_delay_preserves_solo_and_small_groups() {
        assert_eq!(super::scaled_group_delay_ms(1, 20), 0);
        assert_eq!(super::scaled_group_delay_ms(2, 14), 16);
        assert_eq!(super::scaled_group_delay_ms(4, 14), 16);
        assert_eq!(super::scaled_group_delay_ms(6, 14), 22);
        assert_eq!(super::scaled_group_delay_ms(10, 14), 28);
        assert_eq!(super::scaled_group_delay_ms(12, 42), 42);
    }

    #[test]
    fn nack_cooldown_suppresses_immediate_duplicate_retransmit() {
        let mut tracker = super::NackCooldownTracker::new();
        let ip: std::net::IpAddr = "192.168.1.25".parse().unwrap();
        let t0 = std::time::Instant::now();
        assert!(tracker.allow_retransmit(ip, 100, t0, 20));
        assert!(!tracker.allow_retransmit(ip, 100, t0 + std::time::Duration::from_millis(5), 20));
        assert!(tracker.allow_retransmit(ip, 101, t0 + std::time::Duration::from_millis(5), 20));
        assert!(tracker.allow_retransmit(ip, 100, t0 + std::time::Duration::from_millis(25), 20));
    }
}
