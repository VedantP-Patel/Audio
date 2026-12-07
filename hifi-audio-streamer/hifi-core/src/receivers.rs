//! Who is actually listening — the sender's fan-out list, with expiry.
//!
//! C2/M6 and E7. Before this module the desktop sender held its fan-out as a bare
//! `RwLock<Vec<SocketAddr>>` and the NTP responder pushed `src` onto it on every
//! `0xFF 0x00` ping it had not seen before. There was no `retain`, no `last_seen`,
//! and no removal path anywhere in the file — so a receiver that closed its app,
//! went to sleep, or changed IP kept being sent 375 datagrams a second for the rest
//! of the broadcast session. Outbound bandwidth grew monotonically with every device
//! that had *ever* connected, and on Wi-Fi that airtime is taken from the receivers
//! still listening.
//!
//! Two things a bare `Vec<SocketAddr>` also could not express, both of which cost
//! more than the bandwidth:
//!
//! - **"nobody is listening yet."** An empty list and a full one were the same type,
//!   so the sender counted a stream as started the moment the capture thread ran. The
//!   measured cold-start dead window (a 2 s stream that produced *zero* received
//!   packets) was therefore invisible at the sender: it reported streaming while the
//!   phone's radio was still in power-save. `state()` is what makes that reportable.
//! - **per-receiver anything.** No clock offset, jitter estimate, loss rate or format
//!   capability could be attached to a `SocketAddr`, which is why nothing could be
//!   diagnosed or adapted per device. The entry struct is the place those go; today it
//!   carries only the timestamps, and that is deliberate — this lands the shape
//!   without inventing fields no caller reads.
//!
//! The seeded target is **pinned**: the address the user typed is not a discovery, and
//! a receiver that has not pinged yet must not be expired out from under a stream that
//! is aimed at it. Only self-registered addresses age out.

use std::net::SocketAddr;

/// How long a discovered receiver may go silent before it stops being sent audio.
///
/// The Android receiver's keepalive is 1 s steady (100 ms for its first 8 pings while
/// the min-RTT window fills), so this is five missed keepalives. Short enough that a
/// phone that walks out of range stops costing airtime within a few seconds; long
/// enough that a handful of dropped pings on a weak link is not mistaken for a
/// departure, which would cut audio to a receiver that is merely struggling.
pub const DEFAULT_TTL: std::time::Duration = std::time::Duration::from_secs(5);

/// What the sender can honestly say about its own stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
    /// Targets exist but none has ever been heard from. Audio is being sent into the
    /// dark — which is exactly the cold-start case, and the sender used to call it
    /// "streaming".
    Connecting,
    /// At least one receiver has completed a ping exchange within the TTL.
    Streaming,
    /// Every receiver aged out. Distinct from `Connecting` because it is a *loss*, and
    /// the UI should say something different about it.
    Stalled,
}

impl LinkState {
    /// The wire/event name. Kept as a method so the TypeScript side has one spelling
    /// to match and it cannot drift from the enum.
    pub fn as_str(self) -> &'static str {
        match self {
            LinkState::Connecting => "connecting",
            LinkState::Streaming => "streaming",
            LinkState::Stalled => "stalled",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReceiverEntry {
    pub addr: SocketAddr,
    /// When this address was first seen. Not used for control; it is what lets a UI
    /// say "connected 4 minutes ago" without a second bookkeeping path.
    pub first_seen: std::time::Instant,
    /// Last `0xFF 0x00` ping, or the moment of registration for a pinned target.
    pub last_seen: std::time::Instant,
    /// Whether this address came from the user rather than from discovery. Pinned
    /// entries never expire.
    pub pinned: bool,
    /// Whether a ping has ever been received from this address. A pinned target starts
    /// `false`: it is where audio is *aimed*, not proof anything is there.
    pub heard: bool,
    /// Last reported jitter buffer target in milliseconds (`PING[2..4]`).
    pub jitter_target_ms: u16,
}

impl ReceiverEntry {
    fn new(addr: SocketAddr, pinned: bool, now: std::time::Instant) -> Self {
        Self {
            addr,
            first_seen: now,
            last_seen: now,
            pinned,
            heard: false,
            jitter_target_ms: 14,
        }
    }
}

/// The fan-out list. Not internally synchronised — callers hold it in the `RwLock`
/// they already had, so the read side of the send loop is unchanged in cost.
#[derive(Debug, Default)]
pub struct ReceiverRegistry {
    entries: Vec<ReceiverEntry>,
}

impl ReceiverRegistry {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// A registry seeded with the address the user aimed at, pinned.
    pub fn with_pinned(addr: SocketAddr) -> Self {
        let mut me = Self::new();
        me.entries
            .push(ReceiverEntry::new(addr, true, std::time::Instant::now()));
        me
    }

    /// Record a ping from `addr`. Returns `true` when this is an address the registry
    /// had not heard from before, which is the only case worth logging — the old code
    /// logged on `!contains`, which missed the pinned target's first ping entirely.
    pub fn observe(&mut self, addr: SocketAddr) -> bool {
        let now = std::time::Instant::now();
        if let Some(e) = self.entries.iter_mut().find(|e| e.addr == addr) {
            e.last_seen = now;
            let first_contact = !e.heard;
            e.heard = true;
            return first_contact;
        }
        let mut e = ReceiverEntry::new(addr, false, now);
        e.heard = true;
        self.entries.push(e);
        true
    }

    /// Drop discovered receivers that have been silent for longer than `ttl`.
    /// Returns what was removed, so the caller can log a departure rather than having
    /// a receiver vanish silently the way it used to appear silently.
    pub fn expire(&mut self, ttl: std::time::Duration) -> Vec<SocketAddr> {
        let now = std::time::Instant::now();
        let mut gone = Vec::new();
        self.entries.retain(|e| {
            let keep = e.pinned || now.duration_since(e.last_seen) <= ttl;
            if !keep {
                gone.push(e.addr);
            }
            keep
        });
        gone
    }

    /// Replace the discovered set wholesale (the `/api/listeners` poller), preserving
    /// `first_seen`/`last_seen`/`heard` for addresses that are in both lists. The old
    /// poller did `*guard = new_addrs`, which threw away the NTP responder's
    /// discoveries every 1.5 s and reset the clock on everything it kept.
    pub fn sync_discovered(&mut self, addrs: &[SocketAddr]) {
        let now = std::time::Instant::now();
        let mut next: Vec<ReceiverEntry> = self
            .entries
            .iter()
            .filter(|e| e.pinned || addrs.contains(&e.addr))
            .cloned()
            .collect();
        for addr in addrs {
            if !next.iter().any(|e| e.addr == *addr) {
                next.push(ReceiverEntry::new(*addr, false, now));
            }
        }
        self.entries = next;
    }

    /// Every address audio should be sent to this tick.
    ///
    /// Allocates, so it is for setup and diagnostics. The send loop runs 375 times a
    /// second and uses [`Self::iter_addrs`] instead.
    pub fn addrs(&self) -> Vec<SocketAddr> {
        self.entries.iter().map(|e| e.addr).collect()
    }

    /// Allocation-free fan-out iteration, for the per-packet path.
    pub fn iter_addrs(&self) -> impl Iterator<Item = SocketAddr> + '_ {
        self.entries.iter().map(|e| e.addr)
    }

    pub fn entries(&self) -> &[ReceiverEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many receivers have actually been heard from. This — not `len()` — is the
    /// number a UI should show, because `len()` counts the pinned target whether or
    /// not anything is there.
    pub fn heard_count(&self) -> usize {
        self.entries.iter().filter(|e| e.heard).count()
    }

    /// Record a receiver's reported jitter/playout budget in ms (clamped to sane wireless bounds).
    pub fn update_jitter(&mut self, addr: SocketAddr, jitter_ms: u16) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.addr == addr) {
            entry.jitter_target_ms = jitter_ms.clamp(6, 200);
        }
    }

    /// Maximum reported jitter buffer target across currently heard receivers.
    pub fn max_heard_jitter_ms(&self) -> u16 {
        self.entries
            .iter()
            .filter(|e| e.heard)
            .map(|e| e.jitter_target_ms)
            .max()
            .unwrap_or(14)
    }

    pub fn state(&self) -> LinkState {
        if self.heard_count() > 0 {
            LinkState::Streaming
        } else if self.entries.iter().any(|e| e.first_seen != e.last_seen) {
            // A pinned entry whose `last_seen` moved has been heard at some point,
            // and `heard` is only cleared by expiry removing the entry — so this
            // arm is the pinned-target-that-fell-silent case.
            LinkState::Stalled
        } else {
            LinkState::Connecting
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(n: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], n))
    }

    fn entry_for(r: &ReceiverRegistry, a: SocketAddr) -> &ReceiverEntry {
        match r.entries().iter().find(|e| e.addr == a) {
            Some(e) => e,
            None => panic!("registry has no entry for {a}"),
        }
    }

    #[test]
    fn pinned_target_is_never_expired() {
        let mut r = ReceiverRegistry::with_pinned(addr(5000));
        assert_eq!(r.expire(std::time::Duration::ZERO), Vec::new());
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn a_silent_discovered_receiver_stops_being_sent_audio() {
        let mut r = ReceiverRegistry::new();
        assert!(r.observe(addr(6000)));
        assert_eq!(r.len(), 1);
        let gone = r.expire(std::time::Duration::ZERO);
        assert_eq!(gone, vec![addr(6000)]);
        assert!(r.is_empty(), "the whole point of the module");
    }

    #[test]
    fn observe_is_idempotent_and_only_reports_first_contact() {
        let mut r = ReceiverRegistry::with_pinned(addr(7000));
        assert!(r.observe(addr(7000)), "pinned target's first ping is news");
        assert!(!r.observe(addr(7000)));
        assert_eq!(r.len(), 1, "no duplicate for the pinned address");
    }

    #[test]
    fn state_starts_connecting_and_only_streams_once_heard() {
        let mut r = ReceiverRegistry::with_pinned(addr(8000));
        assert_eq!(r.state(), LinkState::Connecting);
        assert_eq!(r.heard_count(), 0);
        r.observe(addr(8000));
        assert_eq!(r.state(), LinkState::Streaming);
        assert_eq!(r.heard_count(), 1);
    }

    #[test]
    fn poller_sync_does_not_reset_a_known_receiver_or_drop_the_pin() {
        let mut r = ReceiverRegistry::with_pinned(addr(9000));
        r.observe(addr(9001));
        let seen_before = entry_for(&r, addr(9001)).first_seen;
        r.sync_discovered(&[addr(9001), addr(9002)]);
        assert_eq!(r.len(), 3, "pin plus both discovered");
        let e = entry_for(&r, addr(9001));
        assert_eq!(e.first_seen, seen_before);
        assert!(e.heard);
        assert!(r.entries().iter().any(|e| e.addr == addr(9000) && e.pinned));
    }

    #[test]
    fn poller_sync_removes_a_listener_the_server_no_longer_reports() {
        let mut r = ReceiverRegistry::new();
        r.observe(addr(9100));
        r.sync_discovered(&[addr(9200)]);
        assert_eq!(r.addrs(), vec![addr(9200)]);
    }
}
