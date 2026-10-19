//! The one place port numbers live.
//!
//! S3-3: before this module the same numbers were written out as literals on both
//! sides of every link, and they had already drifted apart in ways that broke real
//! setups:
//!
//! - The receiver bound the *first free* port from 41234 upward, so a second
//!   receiver on one host got 41235 — and then sent its NACKs to
//!   `sender_ip:41235`, because the RTCP port was a hardcoded literal rather than
//!   derived. Two receivers on one host could not both ask for retransmits, and
//!   the second one's NACK port collided with the first one's audio port.
//! - The sender bound RTCP on `0.0.0.0:41235` unconditionally, so it only ever
//!   listened for the default-port case.
//! - The discovery fallback bound `0.0.0.0:41234` — a port the receiver's own
//!   audio thread already owns — so it could never receive anything on the one
//!   device it was running on.
//!
//! RTCP is conventionally RTP+1 (RFC 3550 §11), so [`rtcp_for`] derives it from
//! whatever audio port was actually negotiated. Everything else is a named
//! default in [`Ports`], overridable as a unit, so a non-default configuration is
//! one struct to thread rather than a dozen literals to find.

/// Default first port tried for the audio transport (UDP datagrams and the TCP
/// fallback both use it). The receiver walks upward from here when it is taken.
pub const DEFAULT_AUDIO: u16 = 41234;

/// Highest audio port the receiver will try before giving up.
pub const AUDIO_SCAN_END: u16 = 42000;

/// Default HTTP/WebSocket control-and-telemetry port on the sender.
pub const DEFAULT_CONTROL_HTTP: u16 = 3000;

/// Ports the desktop sender's embedded HTTP server may have landed on, in the
/// order worth trying. The sender picks the first free one, so a receiver probing
/// for it has to try all three.
pub const CONTROL_HTTP_CANDIDATES: [u16; 3] = [3001, 3002, DEFAULT_CONTROL_HTTP];

/// Default WebTransport (HTTP/3 over QUIC) port.
pub const DEFAULT_WEBTRANSPORT: u16 = 4433;

/// The RTCP port that pairs with `audio_port`.
///
/// RFC 3550 §11 pairs RTP on an even port with RTCP on the next one up. This
/// project does not enforce the even/odd convention (the receiver takes whatever
/// port is free), but the *derivation* is what matters: both ends compute the
/// control port from the audio port they agreed on, so they cannot disagree.
///
/// Saturating, so an audio port of 65535 yields 65535 rather than wrapping to 0 —
/// a self-send is a visible failure, a send to port 0 is a silent one.
///
/// ```
/// use hifi_core::ports::{rtcp_for, DEFAULT_AUDIO};
/// assert_eq!(rtcp_for(DEFAULT_AUDIO), 41235);
/// assert_eq!(rtcp_for(41240), 41241);
/// assert_eq!(rtcp_for(u16::MAX), u16::MAX);
/// ```
#[must_use]
pub const fn rtcp_for(audio_port: u16) -> u16 {
    audio_port.saturating_add(1)
}

/// A resolved set of ports for one session.
///
/// Construct with [`Ports::default`] and override the fields that differ. The
/// RTCP port is deliberately *not* a field: it is always [`rtcp_for`] of
/// [`Self::audio`], and making it independently settable is exactly how the two
/// ends drifted apart in the first place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ports {
    /// Audio transport port, UDP and TCP alike.
    pub audio: u16,
    /// HTTP/WebSocket control and telemetry.
    pub control_http: u16,
    /// WebTransport / HTTP-3.
    pub webtransport: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Self {
            audio: DEFAULT_AUDIO,
            control_http: DEFAULT_CONTROL_HTTP,
            webtransport: DEFAULT_WEBTRANSPORT,
        }
    }
}

impl Ports {
    /// The RTCP/NACK port for this session's audio port.
    #[must_use]
    pub const fn rtcp(&self) -> u16 {
        rtcp_for(self.audio)
    }

    /// The same set, rebased onto an audio port that was actually bound.
    ///
    /// The receiver does not get to choose its audio port — it takes the first
    /// free one from [`DEFAULT_AUDIO`] up. This is how that discovered value
    /// propagates to the control port without anyone rewriting a literal.
    #[must_use]
    pub const fn with_audio(self, audio: u16) -> Self {
        Self { audio, ..self }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::{DEFAULT_AUDIO, Ports, rtcp_for};

    #[test]
    fn rtcp_is_one_above_audio() {
        assert_eq!(rtcp_for(DEFAULT_AUDIO), 41235);
        assert_eq!(rtcp_for(0), 1);
    }

    /// The regression S3-3 exists for: a second receiver on the same host binds
    /// 41235 for audio, and its NACKs must go to 41236 — not to the hardcoded
    /// 41235, which is its own audio port.
    #[test]
    fn a_second_receiver_does_not_nack_its_own_audio_port() {
        let first = Ports::default();
        let second = Ports::default().with_audio(DEFAULT_AUDIO + 1);

        assert_eq!(first.audio, 41234);
        assert_eq!(first.rtcp(), 41235);
        assert_eq!(second.audio, 41235);
        assert_eq!(second.rtcp(), 41236);
        assert_ne!(second.rtcp(), second.audio);
        assert_ne!(second.rtcp(), first.rtcp());
    }

    #[test]
    fn saturates_rather_than_wrapping_to_port_zero() {
        assert_eq!(rtcp_for(u16::MAX), u16::MAX);
        assert_ne!(rtcp_for(u16::MAX), 0);
    }

    #[test]
    fn with_audio_leaves_the_control_ports_alone() {
        let p = Ports::default().with_audio(41250);
        assert_eq!(p.control_http, 3000);
        assert_eq!(p.webtransport, 4433);
        assert_eq!(p.rtcp(), 41251);
    }
}
