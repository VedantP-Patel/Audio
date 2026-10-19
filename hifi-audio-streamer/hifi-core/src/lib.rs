// Every `.unwrap()` in this crate is a potential abort on a real-time thread or
// across an FFI boundary, where there is no unwinding and no log. Three of them used
// to sit on `Async::new_sinc` in `asrc.rs`, one reachable from the Oboe audio callback:
// a stream announcing a nonsense sample rate took the host app down from inside the
// callback. The lint is what keeps them from coming back one convenient line at a
// time. Test modules carry a narrowly-scoped `#[allow]` — a panicking test is a
// failing test, which is the point of a test.
#![deny(clippy::unwrap_used)]

/// The mDNS service type senders register and receivers browse for.
///
/// S0-4: this was written out as a literal at three call sites, and they did not
/// agree. The server registered `_hifistreamer._tcp.local.`, the desktop sender
/// browsed for the same, and the Android receiver browsed for
/// `_hifi-streamer._tcp.local.` — with a comment claiming it had been aligned with
/// the broadcaster. So the receiver's mDNS scan could only ever time out, after
/// which it fell through to sniffing UDP 41234, a port its own receive thread had
/// already bound. Discovery worked in practice only over the ADB loopback probe or
/// by typing an IP in by hand.
///
/// One constant, so the next rename cannot half-land. Do not inline this string.
pub const MDNS_SERVICE_TYPE: &str = "_hifistreamer._tcp.local.";

pub mod asrc;
/// Clock offset estimation and relative-delay statistics — the two inputs every
/// buffering decision in this project should be made from, and historically was not.
/// See the module docs: a 48 ms clock error was measured as 48 ms of extra latency and
/// then as 29% packet loss, because the old code fed a single unfiltered NTP exchange
/// straight into a playout deadline.
pub mod clock;
#[cfg(not(target_arch = "wasm32"))]
pub mod codec;
pub mod dsp;
pub mod error;
/// C3/U2: always-on stream health, so a broken session and a working one stop
/// looking identical to a user. Distinct from [`trace`], which is an armed
/// diagnostic rig — see the module docs.
pub mod health;
// S0-2: `fec` is gone. It held a Reed-Solomon *encoder* with no decoder anywhere in
// the workspace and no caller at all, alongside two `.unwrap()`s. The XOR parity
// path in the desktop sender is gone with it: it tripled every UDP payload and no
// receiver ever recovered a single packet from it.
pub mod jitter;
/// Offline chirp/cross-correlation latency measurement — the electrical ground
/// truth [`trace`] is calibrated against. Host-only tooling: the browser worklet
/// has no recording path to correlate, so it does not carry the code.
#[cfg(not(target_arch = "wasm32"))]
pub mod measure;
pub mod net;
pub mod packet;
/// Packet-loss concealment, shared by the native ring and the WASM kernel. Replaces
/// a fade-to-DC on one platform and a bare `fill(0.0)` on the other.
pub mod plc;
pub mod ports;
/// The sender's fan-out list, with per-receiver state and expiry. Replaces a
/// `Vec<SocketAddr>` that was only ever appended to.
pub mod receivers;
/// Why an audio callback was late, as opposed to how late. Separates "did not run"
/// from "ran slowly", which the per-stage stamps in [`trace`] cannot do.
pub mod render_diag;
/// Real-time thread scheduling. Needs an OS with a scheduler to talk to, which
/// rules out `wasm32` — the worklet's priority is the browser's business.
#[cfg(any(unix, windows))]
pub mod rt_priority;
pub mod rtcp;
/// End-to-end latency measurement. Every latency number this project quotes is
/// checked against this rather than against a datasheet — see the module docs for
/// why that distinction was worth a new module.
pub mod trace;
