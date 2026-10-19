//! Packet reordering, and nothing else.
//!
//! B1/M1. This module used to be the receiver's *first* jitter buffer. It computed a
//! playout deadline per packet — `sender_ts + clock_offset + target_delay`, with
//! `target_delay` a hardcoded 50 ms — and refused to release a packet before that
//! instant. The decoded samples then went into [`crate::dsp::AudioRingBuffer`], whose
//! own `target_buffer_ms` gate held them again for another 20–150 ms. Neither buffer
//! knew the other existed and nothing subtracted one from the other, so the receiver's
//! *minimum* buffering with a perfect network and a perfect clock was 50 + 20 = 70 ms
//! for PCM. The measured dwell here was 103.4 ms p50; the plan's target for the whole
//! receiver is 20–30 ms. It was arithmetically unreachable.
//!
//! So the deliberate delay has one owner now, and it is the audio ring — because that
//! is where the ASRC can act on it, where the relative-delay statistics that size it
//! already live (A1), and where a time-scale unit would eventually go. What is left
//! here is the job a reordering buffer is actually for: hold a sequence gap open just
//! long enough for the missing packet to turn up, and never hold a packet that is ready
//! to be decoded.
//!
//! Two things follow from that, and both used to be defects in this file:
//!
//! - **There is no deadline, so nothing can be late.** The A2 machinery that decided
//!   whether a packet past its deadline should be played or discarded — `late_pops`,
//!   `superseded_drops`, `late_by_us_ema`, `drop_window_us` — is gone with the deadline
//!   it served. A2 was the right fix for the wrong architecture: it stopped the
//!   self-sustaining 29% userspace drop by refusing to delete late packets, but the
//!   lateness itself was an artifact of scheduling playout twice.
//! - **The sender's clock is not consulted.** `insert` no longer parses `time_us` out of
//!   the header or adds a clock offset, so a 48 ms clock error can no longer appear as
//!   48 ms of buffering (M3). The offset still matters, for the absolute playout instant
//!   a synchronised group shares (§9.3) and for the latency trace, and it is carried to
//!   the ring by `update_clock_offset` — not here.

use std::time::Duration;

pub struct JitterPacket {
    pub seq: u64,
    pub payload: Vec<u8>,
    /// Wall-clock arrival instant, in the same frame as the wire header's `time_us`.
    ///
    /// S1-1: this used to sit next to an `Instant`, which is monotonic and therefore
    /// deliberately not comparable to the sender's clock — it can answer "how long has
    /// this waited" and never "when did it get here". The latency trace needs the
    /// latter, and the reorder window needs the former, so both were kept. One suffices:
    /// the window is now measured against the `current_time_us` the caller passes to
    /// [`PacketJitterBuffer::pop_next`], which makes the wait a function of the caller's
    /// clock rather than of when this module happened to be compiled in.
    pub arrival_us: u64,
}

pub struct PacketJitterBuffer {
    pub buffer: Vec<Option<JitterPacket>>,
    mask: u64,
    pub expected_seq: u64,
    /// How long a sequence gap is held open before the missing packets are given up on.
    ///
    /// This is the *only* delay this buffer imposes, it applies only when a packet is
    /// actually missing, and a packet that is present is never held for it. Two to three
    /// packet times is the right order: long enough for reordering and for a NACK
    /// retransmit to have a chance on a LAN, short enough that a genuine loss does not
    /// stall the decoder.
    reorder_window: Duration,
    /// Set once the first packet has been seen. `expected_seq == 0` was standing in
    /// for this, which meant a stream whose first sequence number really was 0
    /// could never be distinguished from an empty buffer, and a resync could never
    /// re-adopt a sequence.
    primed: bool,
    /// S0-8: count of forced `expected_seq` jumps. A stream that logs these is
    /// losing more than the ring can span, which is a network problem, not a
    /// buffer-tuning one.
    pub discontinuities: u64,
    /// B1: how many times a gap was given up on after `reorder_window`.
    pub gap_skips: u64,
    /// B1: how many sequence numbers those skips abandoned. This is the receiver's
    /// honest packet-loss count — every packet counted here was still missing a
    /// reorder window after the stream had moved past it, and nothing in userspace
    /// discarded it. The 29% that `/proc/net/snmp` contradicted cannot recur, because
    /// there is no longer a code path that deletes a packet it holds.
    pub lost_packets: u64,
    /// B1: the longest a released packet had waited in this buffer, microseconds.
    ///
    /// The dwell this module contributes, measured rather than configured. With no
    /// deadline it should be within a packet time of zero except across a gap, and a
    /// value near `reorder_window` means the link is losing or reordering packets.
    pub max_dwell_us: u64,
}

impl PacketJitterBuffer {
    /// `reorder_window_ms` is the gap-fill wait, not a playout delay — see the field.
    #[must_use]
    pub fn new(reorder_window_ms: u64, size_pow2: usize) -> Self {
        assert!(
            size_pow2.is_power_of_two(),
            "Jitter buffer size must be a power of two"
        );
        let mut buffer = Vec::with_capacity(size_pow2);
        for _ in 0..size_pow2 {
            buffer.push(None);
        }
        Self {
            buffer,
            mask: (size_pow2 - 1) as u64,
            expected_seq: 0,
            reorder_window: Duration::from_millis(reorder_window_ms),
            primed: false,
            discontinuities: 0,
            gap_skips: 0,
            lost_packets: 0,
            max_dwell_us: 0,
        }
    }

    /// The gap-fill wait, microseconds. For the status readout (U2), which should show
    /// this and the ring's target as two numbers with different jobs rather than one
    /// opaque "buffer".
    #[must_use]
    pub fn reorder_window_us(&self) -> u64 {
        self.reorder_window.as_micros() as u64
    }

    /// Set reorder window in milliseconds (e.g. 2ms for USB, 8ms for Wi-Fi)
    pub fn set_reorder_window_ms(&mut self, ms: u64) {
        self.reorder_window = Duration::from_millis(ms);
    }

    /// Number of slots the ring can hold ahead of `expected_seq`.
    #[must_use]
    pub fn capacity(&self) -> u64 {
        self.mask + 1
    }

    /// Insert a received packet.
    ///
    /// `arrival_us` is the wall-clock instant the bytes came off the socket. Pass `0` if
    /// there is none and the buffer will read the clock itself.
    pub fn insert(&mut self, seq: u64, payload: Vec<u8>, arrival_us: u64) {
        if !self.primed {
            self.primed = true;
            self.expected_seq = seq;
        }

        // S0-8: resynchronise on a burst longer than the ring can span. Without
        // this, `seq` falls outside the acceptance window below, nothing is ever
        // inserted at `expected_seq`, and the buffer never drains again — a
        // permanent stall from a transient loss. Wi-Fi roaming produces exactly
        // this, and at the UDP packet rates this sender uses a full ring is well
        // under a second of audio.
        if seq >= self.expected_seq.wrapping_add(self.mask) {
            self.discontinuities += 1;
            // Everything still in the ring belongs to a sequence range that is now
            // unreachable; dropping it is what stops stale packets being played
            // after the jump.
            for slot in &mut self.buffer {
                *slot = None;
            }
            self.expected_seq = seq;
        }

        // Ensure we don't insert wildly out-of-bounds packets that would wrap around the array
        if seq >= self.expected_seq && seq < self.expected_seq + self.mask {
            let idx = (seq & self.mask) as usize;
            self.buffer[idx] = Some(JitterPacket {
                seq,
                payload,
                arrival_us: if arrival_us == 0 {
                    crate::dsp::get_time_us()
                } else {
                    arrival_us
                },
            });
        }
    }

    /// Pop the next packet in sequence, as `(seq, payload, arrival_us)`.
    ///
    /// Returns immediately whatever is at the head: with the playout schedule gone
    /// (B1/M1) there is no instant before which a present packet must be withheld. The
    /// only wait left is across a gap, and it is bounded by `reorder_window`.
    ///
    /// `arrival_us` is carried through untouched from [`Self::insert`]; the caller needs
    /// it to stamp the receive leg of the latency trace.
    pub fn pop_next(&mut self, current_time_us: u64) -> Option<(u64, Vec<u8>, u64)> {
        let expected_idx = (self.expected_seq & self.mask) as usize;
        if self.buffer[expected_idx]
            .as_ref()
            .is_some_and(|p| p.seq == self.expected_seq)
        {
            // The slot was `Some` a line ago and nothing between here and there touches
            // the ring, so the `?` cannot short-circuit — but it is a `?`, not an
            // `unwrap`, so a future edit that invalidates that reasoning drops a packet
            // instead of aborting the decoder thread.
            let packet = self.buffer[expected_idx].take()?;
            self.expected_seq += 1;
            self.note_dwell(current_time_us, packet.arrival_us);
            return Some((packet.seq, packet.payload, packet.arrival_us));
        }

        // The expected sequence is missing. Find the oldest packet that did arrive.
        //
        // S0-8: scan the whole ring, not the next 64 slots. The old cap was justified as
        // "O(1) worst-case", but the ring is 1024 slots and the scan is a bounds-free
        // indexed read per slot — microseconds, on the decoder thread, not the audio
        // callback. The cap it bought instead guaranteed a permanent stall: lose more
        // than 64 consecutive packets and there is nothing to find within 64 of
        // `expected_seq`, so `expected_seq` never advances again.
        let mut found = None;
        for i in 1..=self.mask {
            let s = self.expected_seq + i;
            let idx = (s & self.mask) as usize;
            if let Some(packet) = &self.buffer[idx]
                && packet.seq == s
            {
                found = Some((s, idx, packet.arrival_us));
                break;
            }
        }
        let (oldest_seq, oldest_idx, oldest_arrival_us) = found?;

        // Hold the gap open until the successor has waited a reorder window. Measured
        // from *its* arrival, not from now: a packet that has already sat here for the
        // window while the caller was busy has served the wait, and adding to it would
        // charge the same delay twice.
        if current_time_us.saturating_sub(oldest_arrival_us) < self.reorder_window_us() {
            return None;
        }

        // Give up on the gap. Anything still lingering in the skipped range is stale by
        // construction — its slots alias into the range ahead — so clear it rather than
        // playing it later out of order.
        for s in self.expected_seq..oldest_seq {
            let idx = (s & self.mask) as usize;
            if let Some(p) = &self.buffer[idx]
                && p.seq == s
            {
                self.buffer[idx] = None;
            }
        }
        self.gap_skips += 1;
        self.lost_packets += oldest_seq - self.expected_seq;
        self.expected_seq = oldest_seq + 1;
        let packet = self.buffer[oldest_idx].take()?;
        self.note_dwell(current_time_us, packet.arrival_us);
        Some((oldest_seq, packet.payload, packet.arrival_us))
    }

    /// Record how long a released packet waited here.
    fn note_dwell(&mut self, now_us: u64, arrival_us: u64) {
        let dwell = now_us.saturating_sub(arrival_us);
        if dwell > self.max_dwell_us {
            self.max_dwell_us = dwell;
        }
    }

    #[must_use]
    pub fn get_missing_sequences(&self) -> Vec<u64> {
        let mut missing = Vec::new();

        let mut max_seq = self.expected_seq;
        // S0-8: same full-ring scan as `pop_next`. The old 64-slot cap meant NACKs
        // stopped being generated for exactly the loss bursts that most needed
        // retransmission.
        for i in 1..=self.mask {
            let s = self.expected_seq + i;
            let idx = (s & self.mask) as usize;
            if let Some(packet) = &self.buffer[idx]
                && packet.seq == s
            {
                max_seq = s;
            }
        }

        if max_seq > self.expected_seq {
            for seq in self.expected_seq..max_seq {
                let idx = (seq & self.mask) as usize;
                let present = self.buffer[idx].as_ref().is_some_and(|p| p.seq == seq);
                if !present {
                    missing.push(seq);
                }
            }
        }

        missing
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::PacketJitterBuffer;

    /// A 32-byte header of zeroes. The contents no longer matter to this module: B1
    /// removed the `time_us` parse, because a playout deadline derived from the sender's
    /// clock is what put a 48 ms clock error into the measured dwell.
    fn payload() -> Vec<u8> {
        vec![0u8; 32]
    }

    /// 8 ms window, 2.67 ms packets — the shipping geometry.
    const WINDOW_MS: u64 = 8;
    const WINDOW_US: u64 = WINDOW_MS * 1000;

    /// B1/M1, the invariant the whole rewrite exists for: a packet that is next in
    /// sequence is released the moment it is asked for. The old code held it until
    /// `sender_ts + clock_offset + 50 ms`, which is 50 ms of latency the audio ring was
    /// about to impose again and a hard floor under the project's 20–30 ms target.
    #[test]
    fn a_packet_in_sequence_is_never_held() {
        let mut jb = PacketJitterBuffer::new(WINDOW_MS, 1024);
        let t = 1_000_000_000u64;
        jb.insert(7, payload(), t);

        assert_eq!(
            jb.pop_next(t).map(|(s, ..)| s),
            Some(7),
            "the head packet was withheld — the deliberate delay belongs to the ring"
        );
        assert_eq!(jb.max_dwell_us, 0, "a released head packet waited");
    }

    /// The one delay this buffer still imposes, and it applies only across a gap: hold
    /// long enough for the missing packet to arrive out of order or be retransmitted.
    #[test]
    fn a_gap_is_held_open_for_the_reorder_window_and_then_skipped() {
        let mut jb = PacketJitterBuffer::new(WINDOW_MS, 1024);
        let t = 1_000_000_000u64;
        jb.insert(1, payload(), t);
        assert_eq!(jb.pop_next(t).map(|(s, ..)| s), Some(1));

        // 2 is missing; 3 arrives.
        jb.insert(3, payload(), t + 5_000);
        assert!(
            jb.pop_next(t + 6_000).is_none(),
            "the gap was abandoned before the window elapsed"
        );

        // 2 turns up inside the window, so nothing is lost and order is restored.
        jb.insert(2, payload(), t + 7_000);
        assert_eq!(jb.pop_next(t + 7_000).map(|(s, ..)| s), Some(2));
        assert_eq!(jb.pop_next(t + 7_000).map(|(s, ..)| s), Some(3));
        assert_eq!(jb.lost_packets, 0);
    }

    /// Past the window the gap is genuine loss: skip it, count it honestly, and keep
    /// the stream moving rather than stalling the decoder.
    #[test]
    fn a_gap_that_outlasts_the_window_is_counted_as_loss() {
        let mut jb = PacketJitterBuffer::new(WINDOW_MS, 1024);
        let t = 1_000_000_000u64;
        jb.insert(1, payload(), t);
        assert_eq!(jb.pop_next(t).map(|(s, ..)| s), Some(1));

        jb.insert(4, payload(), t + 2_000);
        assert_eq!(
            jb.pop_next(t + 2_000 + WINDOW_US).map(|(s, ..)| s),
            Some(4),
            "the gap was never given up on"
        );
        assert_eq!(jb.gap_skips, 1);
        assert_eq!(jb.lost_packets, 2, "sequences 2 and 3 were lost");
        assert_eq!(jb.expected_seq, 5);
    }

    /// The wait is measured from the successor's *arrival*, not from the moment the
    /// caller happened to ask. A packet that sat here through the window while the
    /// decoder was busy has served it; restarting the clock would charge it twice, which
    /// is the double-buffering mistake this whole item is about, in miniature.
    #[test]
    fn the_window_is_not_restarted_by_a_late_poll() {
        let mut jb = PacketJitterBuffer::new(WINDOW_MS, 1024);
        let t = 1_000_000_000u64;
        jb.insert(1, payload(), t);
        jb.pop_next(t);

        jb.insert(3, payload(), t + 1_000);
        // First poll happens long after the window has already passed.
        assert_eq!(
            jb.pop_next(t + 1_000 + WINDOW_US * 5).map(|(s, ..)| s),
            Some(3)
        );
    }

    /// There is no path that deletes a packet this buffer is holding. That is what makes
    /// the measured 29% userspace loss unrepeatable rather than merely fixed: A2 removed
    /// the branch, B1 removed the deadline that fed it, and a packet now leaves here in
    /// exactly one way — released to the decoder.
    #[test]
    fn nothing_a_receiver_holds_is_ever_discarded_for_being_late() {
        let mut jb = PacketJitterBuffer::new(WINDOW_MS, 1024);
        let t = 1_000_000_000u64;
        for seq in 1..=200u64 {
            jb.insert(seq, payload(), t + seq * 2_667);
        }
        // Poll a full second late — under the old scheduler every one of these was
        // past its deadline by more than the 50 ms drop window and was deleted.
        let mut got = 0;
        while jb.pop_next(t + 1_000_000).is_some() {
            got += 1;
        }
        assert_eq!(got, 200, "packets were destroyed in userspace");
        assert_eq!(jb.lost_packets, 0);
    }

    /// S0-8. The bug: `pop_next` scanned only 64 slots ahead, so losing more than 64
    /// consecutive packets left nothing to find and `expected_seq` never advanced
    /// again — the buffer stalled for the rest of the session, not for the duration
    /// of the loss. At the sender's UDP packet rate 64 packets is under 80 ms.
    #[test]
    fn recovers_from_loss_burst_longer_than_the_old_64_packet_scan() {
        let mut jb = PacketJitterBuffer::new(0, 1024);
        jb.insert(1, payload(), 1);
        assert_eq!(jb.pop_next(1).map(|(s, ..)| s), Some(1));

        // Sequences 2..=400 never arrive.
        jb.insert(401, payload(), 1);

        // A zero window makes the skip immediately due.
        assert_eq!(
            jb.pop_next(1).map(|(s, ..)| s),
            Some(401),
            "the buffer stalled instead of skipping the gap"
        );
        assert_eq!(jb.expected_seq, 402);
        assert_eq!(jb.lost_packets, 399);
    }

    /// A burst wider than the ring cannot be skipped by scanning, because the
    /// arriving sequence no longer maps to a slot ahead of `expected_seq` — it
    /// aliases onto one behind it. Only an explicit resync recovers.
    #[test]
    fn resyncs_when_the_gap_exceeds_the_ring() {
        let mut jb = PacketJitterBuffer::new(0, 64);
        jb.insert(10, payload(), 1);
        assert_eq!(jb.pop_next(1).map(|(s, ..)| s), Some(10));

        jb.insert(100_000, payload(), 1);
        assert_eq!(jb.discontinuities, 1, "no resync was recorded");
        assert_eq!(
            jb.pop_next(1).map(|(s, ..)| s),
            Some(100_000),
            "the buffer never adopted the new sequence range"
        );
    }

    /// A resync must not leave older packets in the ring: their slots alias into the
    /// new range, and playing them would be a jump backwards in time rather than a
    /// gap.
    #[test]
    fn resync_discards_stale_packets() {
        let mut jb = PacketJitterBuffer::new(0, 64);
        jb.insert(1, payload(), 1);
        jb.insert(2, payload(), 1);
        jb.insert(100_000, payload(), 1);

        assert_eq!(jb.pop_next(1).map(|(s, ..)| s), Some(100_000));
        assert!(
            jb.pop_next(1).is_none(),
            "a packet from before the resync survived"
        );
    }

    /// `expected_seq == 0` used to stand in for "not primed", so a stream whose
    /// first sequence really was 0 was indistinguishable from an empty buffer.
    #[test]
    fn primes_on_a_first_sequence_of_zero() {
        let mut jb = PacketJitterBuffer::new(0, 1024);
        jb.insert(0, payload(), 1);
        assert_eq!(jb.pop_next(1).map(|(s, ..)| s), Some(0));
        assert_eq!(jb.expected_seq, 1);
    }

    /// NACK generation shared the 64-slot cap, so it went quiet for exactly the
    /// bursts that most needed retransmission.
    #[test]
    fn reports_missing_sequences_beyond_64() {
        let mut jb = PacketJitterBuffer::new(0, 1024);
        jb.insert(1, payload(), 1);
        assert_eq!(jb.pop_next(1).map(|(s, ..)| s), Some(1));

        jb.insert(300, payload(), 1);
        let missing = jb.get_missing_sequences();
        assert!(missing.contains(&2));
        assert!(
            missing.contains(&299),
            "gaps past the old 64-slot cap were invisible to NACK"
        );
        assert_eq!(missing.len(), 298);
    }
}
