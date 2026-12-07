//! `health.rs` — one always-on snapshot of what the receive path is actually doing.
//!
//! C3/U2. The project had the numbers and no way to show them. The Android UI's
//! only status source was `getStreamStatsNative`, which returns four floats —
//! `[jitter_level, packets, dropped_frames, latency_ms]` — where `latency_ms` was
//! `jitter_level / 48.0`, a frames-per-millisecond constant that is wrong at every
//! sample rate except 48 kHz, and where "dropped" counted *frames* evicted by the
//! producer, which is not the packet loss a user means by that word. Nothing
//! reported the format, the rate, the measured buffer depth, the target it is
//! being held at, underruns, or the reorder buffer's loss — so a broken session
//! and a working one looked identical, which is the defect U2 exists to fix.
//!
//! Why not [`crate::trace`]'s `getLatencyReportJson`, which the plan named as the
//! source: that is a *diagnostic* rig. It has to be armed, it clears on both arm
//! edges, and it costs a clock read at every stamp site while armed — none of which
//! suits a strip that is on for the whole session. Everything here is already being
//! maintained unconditionally by the ring's atomics and the reorder buffer's
//! counters, so a snapshot costs a handful of relaxed loads and no coordination
//! with the audio thread at all.
//!
//! Hand-rolled JSON, matching [`crate::trace::LatencyAggregate::to_json`]: this
//! crate has no serde and one small object does not justify adding it to a
//! dependency tree that also has to build for `wasm32`.

use crate::dsp::{AudioFormat, AudioRingBuffer};
use core::sync::atomic::{AtomicU64, Ordering};
use std::fmt::Write as _;

/// Counters the reorder buffer owns, republished as atomics.
///
/// [`crate::jitter::PacketJitterBuffer`] lives behind a `Mutex` held by the decoder
/// and network threads. A status reader *could* take that lock — it is only ever
/// held for microseconds — but it would then be a UI thread contending with the
/// thread that has a packet deadline, once a second, forever, for numbers that do
/// not need to be consistent with each other to the packet. Relaxed atomics
/// republished from inside the lock the decoder already holds cost four stores per
/// pop and let the reader be entirely uncoordinated.
#[derive(Debug, Default)]
pub struct LinkStats {
    pub lost_packets: AtomicU64,
    pub gap_skips: AtomicU64,
    pub discontinuities: AtomicU64,
    pub max_dwell_us: AtomicU64,
    /// `lost_packets` as of the previous [`StreamHealth::snapshot`], and the
    /// instant it was taken, so a loss *rate* can be reported.
    ///
    /// A total is not something a listener can act on: a session that dropped 40
    /// packets in its first second and has been clean for an hour reads worse than
    /// one that is dropping 40 a second right now. Only the status reader touches
    /// these, once per refresh; concurrent readers would each see a shorter
    /// interval, which understates the rate rather than corrupting anything.
    prev_lost: AtomicU64,
    prev_at_us: AtomicU64,
}

impl LinkStats {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Republish the reorder buffer's counters. Called by the decoder thread while
    /// it holds the buffer's lock.
    pub fn publish(&self, jb: &crate::jitter::PacketJitterBuffer) {
        self.lost_packets.store(jb.lost_packets, Ordering::Relaxed);
        self.gap_skips.store(jb.gap_skips, Ordering::Relaxed);
        self.discontinuities
            .store(jb.discontinuities, Ordering::Relaxed);
        self.max_dwell_us.store(jb.max_dwell_us, Ordering::Relaxed);
    }
}

/// Connection state, mirroring the `conn_state` integer the native receiver
/// already publishes to Kotlin so the two cannot drift apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    Idle,
    Starting,
    Listening,
    Connected,
    Unknown(usize),
}

impl ConnState {
    #[must_use]
    pub fn from_code(code: usize) -> Self {
        match code {
            0 => ConnState::Idle,
            1 => ConnState::Starting,
            2 => ConnState::Listening,
            3 => ConnState::Connected,
            other => ConnState::Unknown(other),
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ConnState::Idle => "idle",
            ConnState::Starting => "starting",
            ConnState::Listening => "listening",
            ConnState::Connected => "connected",
            ConnState::Unknown(_) => "unknown",
        }
    }
}

/// What the receive path is doing, right now, in the units a user reads.
#[derive(Debug, Clone)]
pub struct StreamHealth {
    pub state: ConnState,
    /// False while the pre-buffer gate is closed — which is the difference between
    /// "connected and silent because it is filling" and "connected and silent
    /// because something is wrong", a distinction the UI had no way to draw.
    pub playing: bool,
    pub sample_rate: u32,
    pub format: Option<AudioFormat>,
    /// Measured ring occupancy, milliseconds. Derived from the stream's own rate
    /// rather than from a hardcoded 48 frames per millisecond.
    pub buffered_ms: f64,
    /// What the controller is holding it at, milliseconds.
    pub target_ms: f64,
    /// Standard deviation of the depth error, milliseconds — how *steadily* the
    /// target is being held, which a single depth figure cannot show.
    pub stddev_ms: f64,
    /// Rate correction the ASRC is applying, ppm. Non-zero is normal and healthy;
    /// it is the sender's and receiver's crystals differing.
    pub drift_ppm: i32,
    pub packets: u64,
    /// Packets that were still missing a reorder window after the stream moved
    /// past them. This is loss, as distinct from `dropped_frames` below.
    pub lost_packets: u64,
    pub gap_skips: u64,
    pub resyncs: u64,
    pub max_dwell_ms: f64,
    /// Stereo frames the *producer* discarded because the ring was over its hard
    /// overrun bound — a backlog symptom, not network loss, and the reason
    /// `getStreamStatsNative`'s "drops" figure was misleading as a loss readout.
    pub dropped_frames: u64,
    pub underruns: u64,
    pub output_latency_ms: f64,
    pub sync_error_us: i64,
    pub group_delay_ms: u64,
    /// Loss since the previous snapshot, per second. `None` on the first snapshot,
    /// because one sample is not a rate — and reporting 0 there would claim a clean
    /// link before anything had been measured, which is the C3 defect class exactly.
    pub loss_per_sec: Option<f64>,
}

impl StreamHealth {
    /// Take a snapshot. Lock-free: relaxed loads only, safe to call from any
    /// thread, and it never blocks the audio callback or the decoder.
    #[must_use]
    pub fn snapshot(ring: &AudioRingBuffer, link: &LinkStats, conn_state: usize) -> Self {
        let sample_rate = ring.stream_sample_rate.load(Ordering::Relaxed);
        let frames_to_ms = |frames: f64| {
            if sample_rate == 0 {
                0.0
            } else {
                frames * 1000.0 / f64::from(sample_rate)
            }
        };

        let lost = link.lost_packets.load(Ordering::Relaxed);
        let now_us = crate::dsp::get_time_us();
        let prev_at = link.prev_at_us.swap(now_us, Ordering::Relaxed);
        let prev_lost = link.prev_lost.swap(lost, Ordering::Relaxed);
        let loss_per_sec = if prev_at == 0 || now_us <= prev_at {
            None
        } else {
            let secs = (now_us - prev_at) as f64 / 1_000_000.0;
            Some(lost.saturating_sub(prev_lost) as f64 / secs)
        };

        Self {
            state: ConnState::from_code(conn_state),
            playing: ring.playback_started.load(Ordering::Relaxed),
            sample_rate,
            format: AudioFormat::from_tag(ring.stream_bit_depth.load(Ordering::Relaxed)),
            buffered_ms: frames_to_ms(ring.buffered_frames() as f64),
            target_ms: ring.target_buffer_ms.load(Ordering::Relaxed) as f64,
            stddev_ms: f64::from_bits(ring.buffer_err_stddev_ms.load(Ordering::Relaxed)),
            drift_ppm: ring.drift_correction.load(Ordering::Relaxed),
            packets: ring.packets_recv.load(Ordering::Relaxed) as u64,
            lost_packets: lost,
            gap_skips: link.gap_skips.load(Ordering::Relaxed),
            resyncs: link.discontinuities.load(Ordering::Relaxed),
            max_dwell_ms: link.max_dwell_us.load(Ordering::Relaxed) as f64 / 1000.0,
            dropped_frames: ring.dropped_frames.load(Ordering::Relaxed) as u64,
            underruns: ring.underruns.load(Ordering::Relaxed) as u64,
            output_latency_ms: ring.output_latency_us.load(Ordering::Relaxed) as f64 / 1000.0,
            sync_error_us: ring.sync_error_us.load(Ordering::Relaxed),
            group_delay_ms: ring.group_playout_delay_us.load(Ordering::Relaxed) / 1000,
            loss_per_sec,
        }
    }

    /// A short label for the format, for a UI that has one line to spend on it.
    #[must_use]
    pub fn format_label(&self) -> &'static str {
        match self.format {
            Some(AudioFormat::Pcm16) => "PCM 16",
            Some(AudioFormat::Float32) => "Float 32",
            Some(AudioFormat::Pcm32) => "PCM 32",
            Some(AudioFormat::Float64) => "Float 64",
            Some(AudioFormat::Pcm24) => "PCM 24",
            Some(AudioFormat::Opus) => "Opus",
            Some(AudioFormat::Flac) => "FLAC",
            None => "unknown",
        }
    }

    /// The strip's one-line summary. Deliberately says "measuring" rather than a
    /// number where there is no reading yet.
    #[must_use]
    pub fn summary_line(&self) -> String {
        let loss = match self.loss_per_sec {
            Some(r) => format!("{r:.1} lost/s"),
            None => "measuring".to_string(),
        };
        format!(
            "{} · {} {:.1} kHz · buffer {:.1} ms (target {:.0}) · {} · {} underruns",
            self.state.label(),
            self.format_label(),
            f64::from(self.sample_rate) / 1000.0,
            self.buffered_ms,
            self.target_ms,
            loss,
            self.underruns,
        )
    }

    /// Same fields as JSON, for the JNI boundary and the browser strip.
    ///
    /// `loss_per_sec` is `null` rather than `0` when unmeasured; the consumer must
    /// distinguish "no loss" from "no reading", which is the whole point of C3.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut s = String::with_capacity(384);
        let _ = write!(
            s,
            "{{\"state\":\"{}\",\"playing\":{},\"sampleRate\":{},\"format\":\"{}\",\
             \"bufferedMs\":{:.2},\"targetMs\":{:.1},\"stddevMs\":{:.2},\"driftPpm\":{},\
             \"packets\":{},\"lostPackets\":{},\"gapSkips\":{},\"resyncs\":{},\
             \"maxDwellMs\":{:.2},\"droppedFrames\":{},\"underruns\":{},\
             \"outputLatencyMs\":{:.2},\"syncErrorUs\":{},\"groupDelayMs\":{},\"lossPerSec\":",
            self.state.label(),
            self.playing,
            self.sample_rate,
            self.format_label(),
            self.buffered_ms,
            self.target_ms,
            self.stddev_ms,
            self.drift_ppm,
            self.packets,
            self.lost_packets,
            self.gap_skips,
            self.resyncs,
            self.max_dwell_ms,
            self.dropped_frames,
            self.underruns,
            self.output_latency_ms,
            self.sync_error_us,
            self.group_delay_ms,
        );
        match self.loss_per_sec {
            Some(r) => {
                let _ = write!(s, "{r:.3}");
            }
            None => s.push_str("null"),
        }
        s.push('}');
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::AudioRingBuffer;

    #[test]
    fn unmeasured_loss_is_null_not_zero() {
        let ring = AudioRingBuffer::new(64);
        let link = LinkStats::new();
        let first = StreamHealth::snapshot(&ring, &link, 3);
        assert!(
            first.loss_per_sec.is_none(),
            "one sample is not a rate; reporting 0 would claim a clean link before measuring one"
        );
        assert!(first.to_json().contains("\"lossPerSec\":null"));
        assert!(first.summary_line().contains("measuring"));
    }

    #[test]
    fn loss_rate_is_a_delta_over_elapsed_time() {
        let ring = AudioRingBuffer::new(64);
        let link = LinkStats::new();
        let _ = StreamHealth::snapshot(&ring, &link, 3); // primes prev_*
        link.lost_packets.store(20, Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(120));
        let second = StreamHealth::snapshot(&ring, &link, 3);
        let rate = second.loss_per_sec.unwrap_or(0.0);
        // 20 packets over ~0.12 s. Wide bounds: the sleep is a floor, not a promise.
        assert!(
            (20.0..=400.0).contains(&rate),
            "rate should be 20 over the elapsed interval, got {rate}"
        );
        // And it must not keep reporting the same loss forever.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let third = StreamHealth::snapshot(&ring, &link, 3);
        assert_eq!(
            third.loss_per_sec,
            Some(0.0),
            "no new loss must read as zero loss, not as the previous rate"
        );
    }

    /// The reason `latency_ms = jitter_level / 48.0` had to go.
    #[test]
    fn buffered_ms_follows_the_stream_rate() {
        let ring = AudioRingBuffer::new(64);
        let link = LinkStats::new();
        ring.stream_sample_rate.store(96_000, Ordering::Relaxed);
        ring.frames_pushed.store(9600, Ordering::Relaxed);
        let h = StreamHealth::snapshot(&ring, &link, 3);
        assert!(
            (h.buffered_ms - 100.0).abs() < 0.01,
            "9600 frames at 96 kHz is 100 ms, got {}",
            h.buffered_ms
        );
    }

    #[test]
    fn json_is_balanced_and_carries_the_state() {
        let ring = AudioRingBuffer::new(64);
        let link = LinkStats::new();
        ring.underruns.store(4, Ordering::Relaxed);
        let json = StreamHealth::snapshot(&ring, &link, 2).to_json();
        assert!(json.contains("\"state\":\"listening\""));
        assert!(json.contains("\"underruns\":4"));
        assert_eq!(
            json.chars().filter(|c| *c == '{').count(),
            json.chars().filter(|c| *c == '}').count()
        );
    }
}
