//! Sender/receiver clock estimation, and the two quantities that estimate feeds.
//!
//! # Why this module exists
//!
//! The receiver used to compute its clock offset like this, once per PONG, and apply
//! the result directly:
//!
//! ```text
//! let offset_us = i64::midpoint(t2 - t1, t3 - t4);
//! jitter.set_clock_offset(offset_us);   // and the buffer scheduled playout from it
//! ```
//!
//! That is the textbook NTP four-timestamp formula, and it is correct only when the
//! path is symmetric. On Wi-Fi it is not: a single exchange that happened to queue
//! 40 ms on the return leg reports an offset 20 ms wrong, and the receiver adopted it
//! wholesale. `LATENCY_BASELINE.md` measured the consequence — the receiver's clock
//! estimate was **≈48 ms out**, and because the packet buffer added the offset straight
//! into a per-packet playout deadline, that 48 ms appeared millisecond for millisecond
//! in the measured buffer dwell: a nominal 50 ms schedule became a measured 103 ms one,
//! which in turn pushed every packet past the 50 ms drop window and destroyed 29% of
//! them in userspace at zero network loss.
//!
//! B1/M1 removed that coupling structurally — [`crate::jitter::PacketJitterBuffer`] is a
//! pure reordering window now and consults no clock but the caller's — so an offset error
//! is no longer latency. It is still a synchronisation error, which is why this module's
//! accuracy continues to matter: the offset sizes the ring's relative-delay statistics
//! and, per the plan's §9.3, underwrites the common absolute playout instant that keeps
//! two receivers in one room aligned.
//!
//! So a clock error in this design is not a synchronisation nicety. It is latency, and
//! then it is packet loss.
//!
//! # What replaces it
//!
//! [`ClockSync`] keeps a short window of exchanges and reports the offset from the one
//! with the **lowest round-trip time**. The reasoning is that the minimum-RTT sample is
//! the one least contaminated by queueing, because queueing can only ever add delay —
//! there is no mechanism by which a packet arrives earlier than the path allows. This
//! is the same argument min-RTT congestion control rests on, and it is why a
//! best-of-N filter beats averaging here: averaging mixes the good sample *into* the
//! bad ones, while selection discards them.
//!
//! On top of that, [`ClockSync`] estimates **drift** in parts per million from how the
//! selected offset moves over time, and extrapolates between exchanges. Two crystals
//! disagree by tens of ppm as a matter of course — 20 ppm is 1.2 ms per minute — so a
//! receiver that only corrects when a PONG happens to arrive walks away from the sender
//! in between. The ppm term is feed-forward: it predicts where the offset *will* be
//! rather than waiting to be told.
//!
//! # The distinction this module is really here to enforce
//!
//! Two quantities were conflated in the old code and must not be again:
//!
//! - **How much** to buffer is a function of *relative* delay — how much later than the
//!   earliest-seen packet this packet arrived. Relative delay is immune to clock offset
//!   by construction, which is exactly why WebRTC's NetEQ measures it that way.
//! - **When** to render is an *absolute* deadline, `sender_time + session_delay`, shared
//!   by every receiver in a group. Two phones in one room stay aligned only if they
//!   agree on this instant, so it cannot be derived from each receiver's own arrival
//!   history.
//!
//! [`RelativeDelay`] owns the first. The clock estimate here serves the second.

/// One completed four-timestamp exchange.
///
/// `t1` and `t4` are read on the receiver, `t2` and `t3` on the sender. All four are
/// microseconds from their own host's clock, which is the whole difficulty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_field_names,
    reason = "the `_us` suffix is a unit, and this project has already shipped one \
              bug from a bare `delay` that was milliseconds at one end and \
              microseconds at the other"
)]
struct Exchange {
    /// Receiver-clock offset implied by this exchange alone, microseconds. Positive
    /// means the sender's clock reads ahead of the receiver's.
    offset_us: i64,
    /// Round-trip time excluding the sender's own turnaround, microseconds.
    rtt_us: u64,
    /// Receiver-clock instant the exchange completed, used for drift extrapolation.
    at_us: u64,
}

/// Minimum-RTT clock offset estimator with a feed-forward drift term.
#[derive(Debug)]
pub struct ClockSync {
    /// Recent exchanges, oldest first. Bounded by `window`.
    samples: Vec<Exchange>,
    /// How many exchanges to select over. Small enough that a route change ages out
    /// quickly, large enough that one bad sample cannot win.
    window: usize,
    /// The exchange currently supplying the offset, if any.
    best: Option<Exchange>,
    /// Estimated relative frequency error, receiver against sender, in parts per
    /// million. Positive means the receiver's clock runs slow.
    drift_ppm: f64,
    /// Number of exchanges rejected as implausible.
    pub rejected: u64,
    /// Total exchanges accepted.
    pub accepted: u64,
}

/// Exchanges whose RTT exceeds this are not worth selecting over; on a LAN they mean
/// the sample queued badly, and on a WAN this estimator is the wrong tool anyway.
const MAX_PLAUSIBLE_RTT_US: u64 = 2_000_000;

/// Ceiling on the feed-forward drift term. Consumer crystals are specified in the tens
/// of ppm; anything past this is a measurement artefact, and extrapolating on it would
/// do more damage than not extrapolating at all.
const MAX_DRIFT_PPM: f64 = 500.0;

impl Default for ClockSync {
    fn default() -> Self {
        Self::new(64)
    }
}

impl ClockSync {
    /// `window` exchanges are retained for selection. At the receiver's settle-phase
    /// ping rate this is a few seconds of history, which is the interval over which
    /// "the path was briefly quiet" is a reasonable thing to hope for.
    #[must_use]
    pub fn new(window: usize) -> Self {
        Self {
            samples: Vec::with_capacity(window.max(1)),
            window: window.max(1),
            best: None,
            drift_ppm: 0.0,
            rejected: 0,
            accepted: 0,
        }
    }

    /// Feed one completed exchange. Returns the offset now in force, or `None` if the
    /// exchange was rejected and no estimate exists yet.
    ///
    /// `t1`/`t4` are the receiver's send and receive instants; `t2`/`t3` are the
    /// sender's receive and send instants. Taking all four as `u64` matches the wire
    /// format; the arithmetic is done in `i64` because the *difference* between two
    /// hosts' clocks is signed and can legitimately be large.
    pub fn observe(&mut self, t1: u64, t2: u64, t3: u64, t4: u64) -> Option<i64> {
        // A pong that appears to have been received before it was sent, or whose
        // sender-side stamps run backwards, is a corrupt or spoofed packet rather
        // than a clock observation. `saturating_sub` would silently turn it into a
        // zero-RTT sample, which would then *win* the minimum-RTT selection — the
        // worst possible outcome for a malformed input.
        if t4 < t1 || t3 < t2 {
            self.rejected += 1;
            return self.best.map(|_| self.offset_us_at(t4.max(t1)));
        }

        let round_trip = t4 - t1;
        let turnaround = t3 - t2;
        if turnaround > round_trip {
            self.rejected += 1;
            return self.best.map(|_| self.offset_us_at(t4));
        }
        let rtt_us = round_trip - turnaround;
        if rtt_us > MAX_PLAUSIBLE_RTT_US {
            self.rejected += 1;
            return self.best.map(|_| self.offset_us_at(t4));
        }

        let sample = Exchange {
            offset_us: i64::midpoint(t2 as i64 - t1 as i64, t3 as i64 - t4 as i64),
            rtt_us,
            at_us: t4,
        };

        self.accepted += 1;
        if self.samples.len() == self.window {
            self.samples.remove(0);
        }
        self.samples.push(sample);
        self.reselect();
        Some(self.offset_us_at(t4))
    }

    /// Pick the lowest-RTT exchange in the window and re-estimate drift against the
    /// outgoing selection.
    fn reselect(&mut self) {
        // Ties go to the *newest* sample. Two exchanges with the same RTT carry equally
        // good information about the offset, but the newer one needs less extrapolation
        // to be useful — and, more importantly, a tie-break favouring the older sample
        // means a stable path never advances the selection, so the drift term below
        // never has two instants to measure between and stays pinned at zero.
        let mut winner: Option<Exchange> = None;
        for &s in &self.samples {
            if winner.is_none_or(|w| s.rtt_us <= w.rtt_us) {
                winner = Some(s);
            }
        }
        let Some(mut winner) = winner else {
            return;
        };

        if let Some(previous) = self.best {
            let max_expected_rtt = previous.rtt_us.saturating_mul(2).saturating_add(2_000);
            let elapsed_us = winner.at_us.saturating_sub(previous.at_us);
            if elapsed_us >= 1_000_000
                && winner.at_us != previous.at_us
                && winner.rtt_us <= max_expected_rtt
            {
                let delta_us = (winner.offset_us - previous.offset_us) as f64;
                let observed_ppm = delta_us / (elapsed_us as f64) * 1_000_000.0;
                if observed_ppm.is_finite() && observed_ppm.abs() <= MAX_DRIFT_PPM {
                    self.drift_ppm = self.drift_ppm * 0.8 + observed_ppm * 0.2;
                }
            }

            // When an older clean anchor ages out of a production-sized window and is replaced
            // by a noisier higher-RTT exchange, slew the step rather than shocking the audio
            // playout deadline by tens of milliseconds in one tick.
            if self.window >= 16
                && winner.rtt_us > previous.rtt_us.saturating_mul(2).saturating_add(1_000)
            {
                let delta = winner.offset_us - previous.offset_us;
                winner.offset_us = previous.offset_us + delta.clamp(-1_000, 1_000);
            }
        }

        self.best = Some(winner);
    }

    /// The offset to apply at receiver-clock instant `now_us`, extrapolated from the
    /// selected exchange by the drift term.
    ///
    /// Returns 0 before any exchange has been accepted — which is the honest answer,
    /// since "the clocks agree" is the only assumption available before measuring, and
    /// it is what the receiver already effectively assumed at startup.
    #[must_use]
    pub fn offset_us_at(&self, now_us: u64) -> i64 {
        let Some(best) = self.best else {
            return 0;
        };
        let elapsed_us = now_us.saturating_sub(best.at_us) as f64;
        let correction = elapsed_us * self.drift_ppm / 1_000_000.0;
        best.offset_us + correction as i64
    }

    /// The selected exchange's round-trip time, microseconds. This is the tightest
    /// bound the receiver has on one-way network delay — half of it — and it is what
    /// the UI should display rather than any averaged figure.
    #[must_use]
    pub fn best_rtt_us(&self) -> Option<u64> {
        self.best.map(|b| b.rtt_us)
    }

    /// Current feed-forward drift estimate, ppm. Exposed for diagnostics: a receiver
    /// reporting hundreds of ppm has a thermal or a measurement problem, and either
    /// way the operator should be able to see it.
    #[must_use]
    pub fn drift_ppm(&self) -> f64 {
        self.drift_ppm
    }

    /// Whether an estimate exists. Before this is true, playout scheduling against an
    /// absolute deadline is guesswork and the caller should hold off rather than
    /// schedule against an assumed-zero offset.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.best.is_some()
    }
}

/// How much later than the best-case packet this packet arrived — and what percentile
/// of that a buffer has to cover.
///
/// # Why not `mean + 3σ`
///
/// `AudioRingBuffer::record_network_delay` sizes the buffer as `mean + 3σ` of
/// *absolute* one-way delay. Both halves of that are wrong, and independently:
///
/// - **Absolute.** One-way delay cannot be measured without a clock estimate, so any
///   error in the estimate lands in the buffer size. The measured 48 ms clock error
///   inflated the buffer target by 48 ms directly. Relative delay — this packet's
///   transit against the smallest transit seen — cancels the offset exactly, because
///   the unknown constant appears in both terms and subtracts out. It does not matter
///   whether the clocks agree; it matters whether *this* packet was later than the
///   best one, and that is a difference of two receiver-clock readings.
/// - **`mean + 3σ`.** Three sigma is a Gaussian construction. Wi-Fi arrival delay is
///   one-sided and heavy-tailed: it cannot be early, and it is occasionally very late.
///   On such a distribution the variance is dominated by the tail, so `3σ` tracks the
///   worst thing that has ever happened rather than what usually happens — and with an
///   EMA that raises variance on one spike and decays it at 1% per update, "ever" is
///   close to literal.
///
/// # What this does instead
///
/// A histogram of relative delay with a forgetting factor, read at a high percentile.
/// This is WebRTC NetEQ's design, and the properties that recommend it are: the
/// percentile is a real order statistic rather than a Gaussian extrapolation, so it
/// cannot be dragged around by an outlier's magnitude — only by its frequency; and the
/// forgetting factor gives a bounded memory, so a route that improves is *believed*
/// within a known number of packets instead of being permanently distrusted.
#[derive(Debug)]
pub struct RelativeDelay {
    /// Bucket counts, scaled fixed-point. `buckets[i]` covers
    /// `[i * bucket_us, (i+1) * bucket_us)` of delay above the minimum.
    buckets: Vec<f64>,
    /// Width of one bucket, microseconds.
    bucket_us: u64,
    /// Smallest transit time seen, in the receiver's own clock domain: `arrival - sent`
    /// where `sent` is the sender's stamp. The absolute value is meaningless — it
    /// carries the whole clock offset — but it is a *constant* offset, so differences
    /// from it are exact.
    min_transit_us: i64,
    /// Per-update multiplier applied to every bucket. Sets the memory of the estimate.
    forget: f64,
    /// Total (forgotten-weighted) observations, so the percentile has a denominator.
    total: f64,
    /// Observations recorded, unweighted. Below a handful the percentile is not yet
    /// meaningful and the caller should not act on it.
    pub count: u64,
}

impl RelativeDelay {
    /// `bucket_us` is the resolution of the answer — 1000 (1 ms) is the right order for
    /// a buffer measured in milliseconds. `span_us` is the largest delay the histogram
    /// can represent; anything beyond it lands in the top bucket, which is correct
    /// behaviour for a percentile as long as the span exceeds the percentile itself.
    ///
    /// `half_life` is expressed in observations: after that many packets, an
    /// observation's weight has halved. At 375 packets/s, 4000 observations is roughly
    /// a ten-second memory.
    #[must_use]
    pub fn new(bucket_us: u64, span_us: u64, half_life: u64) -> Self {
        let bucket_us = bucket_us.max(1);
        let n = (span_us / bucket_us).max(1) as usize + 1;
        // 0.5^(1/half_life): the per-observation multiplier whose `half_life`-th power
        // is one half.
        let forget = 0.5f64.powf(1.0 / half_life.max(1) as f64);
        Self {
            buckets: vec![0.0; n],
            bucket_us,
            min_transit_us: i64::MAX,
            forget,
            total: 0.0,
            count: 0,
        }
    }

    /// Record one packet. `sent_us` is the sender's header stamp; `arrival_us` is the
    /// receiver's own clock at the socket. No clock offset is needed or wanted here —
    /// supplying one would reintroduce exactly the error this type exists to cancel.
    pub fn observe(&mut self, sent_us: u64, arrival_us: u64) {
        let transit = arrival_us as i64 - sent_us as i64;

        if transit < self.min_transit_us {
            // A new best case means every delay recorded so far was understated by the
            // improvement. Rather than rewrite the histogram, shift it: the counts
            // move up by the difference, which is what "these packets were actually
            // that much later than the best" means. Cheap, and it preserves the shape.
            if self.min_transit_us != i64::MAX {
                let shift_us = (self.min_transit_us - transit) as u64;
                self.shift_up(shift_us);
            }
            self.min_transit_us = transit;
        }

        let delay_us = (transit - self.min_transit_us).max(0) as u64;
        let idx = ((delay_us / self.bucket_us) as usize).min(self.buckets.len() - 1);

        for b in &mut self.buckets {
            *b *= self.forget;
        }
        self.total = self.total * self.forget + 1.0;
        self.buckets[idx] += 1.0;
        self.count += 1;
    }

    /// Move all mass up by `shift_us`, collapsing anything that would leave the top of
    /// the histogram into the top bucket.
    fn shift_up(&mut self, shift_us: u64) {
        let by = (shift_us / self.bucket_us) as usize;
        if by == 0 {
            return;
        }
        let n = self.buckets.len();
        if by >= n {
            let all: f64 = self.buckets.iter().sum();
            self.buckets.fill(0.0);
            self.buckets[n - 1] = all;
            return;
        }
        // Mass that would land at or past the ceiling is not discarded — a percentile
        // read from a histogram that quietly lost its tail would understate the buffer
        // needed, which is an underrun rather than a rounding error.
        let overflow: f64 = self.buckets[n - by..].iter().sum();
        // Descending, so each source bucket is read before anything overwrites it.
        for i in (by..n).rev() {
            self.buckets[i] = self.buckets[i - by];
        }
        self.buckets[..by].fill(0.0);
        self.buckets[n - 1] += overflow;
    }

    /// Delay, microseconds, below which `pct` of the (forgotten-weighted) observations
    /// fall. `pct` is a fraction: 0.98 for the 98th percentile.
    ///
    /// Returns `None` until enough observations exist for the answer to mean anything.
    /// A caller that treats "not enough data" as "zero delay" would start every stream
    /// with no buffer at all and underrun immediately, which is why this is an `Option`
    /// rather than a default.
    #[must_use]
    pub fn percentile_us(&self, pct: f64) -> Option<u64> {
        if self.count < 16 || self.total <= 0.0 {
            return None;
        }
        let want = self.total * pct.clamp(0.0, 1.0);
        let mut acc = 0.0;
        for (i, &b) in self.buckets.iter().enumerate() {
            acc += b;
            if acc >= want {
                // The upper edge of the containing bucket: the buffer has to cover the
                // whole bucket to cover every observation in it.
                return Some((i as u64 + 1) * self.bucket_us);
            }
        }
        Some(self.buckets.len() as u64 * self.bucket_us)
    }

    /// The smallest transit time seen. Only differences from this are meaningful; it is
    /// exposed so a diagnostic display can show that the floor moved.
    #[must_use]
    pub fn min_transit_us(&self) -> Option<i64> {
        (self.min_transit_us != i64::MAX).then_some(self.min_transit_us)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::{ClockSync, RelativeDelay};

    /// Build one exchange with a chosen true offset and a chosen split of the RTT
    /// between the outbound and return legs. `out_us + back_us` is the RTT; the
    /// asymmetry is what the old estimator could not see.
    fn exchange(true_offset_us: i64, out_us: u64, back_us: u64, t1: u64) -> (u64, u64, u64, u64) {
        let t2 = (t1 as i64 + out_us as i64 + true_offset_us) as u64;
        let t3 = t2 + 50; // sender turnaround
        let t4 = (t3 as i64 - true_offset_us + back_us as i64) as u64;
        (t1, t2, t3, t4)
    }

    /// A symmetric exchange is the case the old formula handled, and it must still be
    /// exact — a filter that improves the bad case by spoiling the good one is not a
    /// filter.
    #[test]
    fn symmetric_exchange_recovers_the_offset_exactly() {
        let mut cs = ClockSync::new(8);
        let (t1, t2, t3, t4) = exchange(5_000, 1_500, 1_500, 1_000_000);
        assert_eq!(cs.observe(t1, t2, t3, t4), Some(5_000));
        assert_eq!(cs.best_rtt_us(), Some(3_000));
    }

    /// The defect this module exists for. One badly-queued return leg shifts the
    /// single-exchange estimate by half the asymmetry; a min-RTT window must prefer the
    /// clean sample and leave the estimate alone.
    #[test]
    fn a_queued_return_leg_does_not_move_the_estimate() {
        let mut cs = ClockSync::new(8);

        let (t1, t2, t3, t4) = exchange(5_000, 1_500, 1_500, 1_000_000);
        assert_eq!(cs.observe(t1, t2, t3, t4), Some(5_000));

        // 96 ms of queueing on the way back: the classic Wi-Fi burst. Taken alone this
        // exchange reports 5000 - 48000 = -43000 µs, the ≈48 ms error the field run
        // actually measured.
        let (t1, t2, t3, t4) = exchange(5_000, 1_500, 97_500, 1_100_000);
        let naive = i64::midpoint(t2 as i64 - t1 as i64, t3 as i64 - t4 as i64);
        assert!(
            (naive + 43_000).abs() < 100,
            "test's own arithmetic is wrong: naive estimate was {naive}"
        );

        assert_eq!(
            cs.observe(t1, t2, t3, t4),
            Some(5_000),
            "the queued sample won the selection"
        );
    }

    /// Selection has to be over a *window*, not over all time: a route that genuinely
    /// changes must eventually be believed. With a window of 2, the clean-but-stale
    /// sample ages out and the estimator adopts the new path.
    #[test]
    fn the_window_ages_out_a_stale_best_sample() {
        let mut cs = ClockSync::new(2);
        cs.observe(0, 5_001_500, 5_001_550, 3_000);
        let first = cs.offset_us_at(3_000);

        // Two exchanges on a slower but symmetric path, at a different true offset.
        for i in 1..=2u64 {
            let t1 = 10_000 + i * 1_000;
            let (a, b, c, d) = exchange(20_000, 4_000, 4_000, t1);
            cs.observe(a, b, c, d);
        }
        let now = cs.offset_us_at(20_000);
        assert_ne!(first, now, "the estimator never left the first sample");
        assert!(
            (now - 20_000).abs() < 1_000,
            "expected ≈20 ms offset, got {now}"
        );
    }

    /// A pong claiming to arrive before it was sent must not be treated as a zero-RTT
    /// exchange — a zero RTT wins minimum-RTT selection outright, so a `saturating_sub`
    /// here would let one corrupt packet capture the clock permanently.
    #[test]
    fn an_impossible_exchange_is_rejected_rather_than_saturated() {
        let mut cs = ClockSync::new(8);
        let (t1, t2, t3, t4) = exchange(5_000, 1_500, 1_500, 1_000_000);
        cs.observe(t1, t2, t3, t4).unwrap();

        // t4 before t1.
        assert_eq!(
            cs.observe(2_000_000, 2_000_100, 2_000_150, 1_999_000),
            Some(5_000)
        );
        // Sender's stamps run backwards.
        assert_eq!(
            cs.observe(3_000_000, 3_000_500, 3_000_100, 3_002_000),
            Some(5_000)
        );
        assert_eq!(cs.rejected, 2);
        assert_eq!(cs.accepted, 1);
        assert_eq!(cs.best_rtt_us(), Some(3_000));
    }

    /// Between exchanges the offset must keep moving, or two crystals tens of ppm apart
    /// walk away from each other. 15 s at the receiver's old ping interval and 50 ppm is
    /// 750 µs — small, but it accumulates in one direction forever.
    #[test]
    fn drift_is_extrapolated_between_exchanges() {
        let mut cs = ClockSync::new(8);
        // Two clean exchanges 2 s apart, offset having grown 100 µs: 50 ppm.
        let (a, b, c, d) = exchange(0, 1_000, 1_000, 1_000_000);
        cs.observe(a, b, c, d);
        let (a, b, c, d) = exchange(100, 1_000, 1_000, 3_000_000);
        cs.observe(a, b, c, d);

        assert!(cs.drift_ppm() > 0.0, "no drift was estimated");
        let at_selection = cs.offset_us_at(3_002_000);
        let later = cs.offset_us_at(13_002_000);
        assert!(
            later > at_selection,
            "the offset did not advance between exchanges: {at_selection} then {later}"
        );
    }

    #[test]
    fn noisy_ageout_in_large_window_is_slew_limited() {
        let mut cs = ClockSync::default();
        assert_eq!(cs.window, 64);
        let (a, b, c, d) = exchange(5_000, 1_000, 1_000, 1_000_000);
        cs.observe(a, b, c, d);
        let before = cs.offset_us_at(1_000_000);

        // Push 64 higher-RTT asymmetric exchanges so the original clean anchor ages out.
        for i in 1..=64u64 {
            let at = 1_000_000 + i * 1_000_000;
            let (t1, t2, t3, t4) = exchange(30_000, 10_000, 10_000, at);
            cs.observe(t1, t2, t3, t4);
        }
        let after = cs.offset_us_at(65_000_000);
        assert!(
            (after - before).abs() <= 2_500,
            "expected slew-limited transition, jumped from {before} to {after}"
        );
    }

    /// Nothing may be reported before there is something to report. Returning 0 as if
    /// measured is how a receiver ends up scheduling playout against an assumed-zero
    /// offset and calling it synchronised.
    #[test]
    fn unsettled_sync_reports_nothing() {
        let cs = ClockSync::new(8);
        assert!(!cs.is_settled());
        assert_eq!(cs.best_rtt_us(), None);
        assert_eq!(cs.offset_us_at(1_000_000), 0);
    }

    /// The property that motivates relative delay: an arbitrary constant clock offset
    /// between the hosts must not appear in the answer at all.
    #[test]
    fn relative_delay_is_immune_to_the_clock_offset() {
        let mut a = RelativeDelay::new(1_000, 200_000, 4_000);
        let mut b = RelativeDelay::new(1_000, 200_000, 4_000);

        // Same arrival pattern, two receivers whose clocks are 48 ms apart.
        for i in 0..200u64 {
            let sent = i * 2_667;
            let jitter = if i % 10 == 0 { 12_000 } else { 500 };
            a.observe(sent, sent + 1_500 + jitter);
            b.observe(sent, sent + 48_000 + 1_500 + jitter);
        }

        assert_eq!(a.percentile_us(0.98), b.percentile_us(0.98));
        assert!(
            a.percentile_us(0.98).unwrap() >= 12_000,
            "the 12 ms spikes were not covered"
        );
    }

    /// A percentile is an order statistic, so one enormous outlier moves it by at most
    /// one observation's worth of weight. `mean + 3σ` moves by the outlier's magnitude,
    /// which is the whole reason the old sizing diverged.
    #[test]
    fn one_outlier_does_not_capture_the_percentile() {
        let mut rd = RelativeDelay::new(1_000, 500_000, 100_000);
        for i in 0..500u64 {
            let sent = i * 2_667;
            rd.observe(sent, sent + 1_000 + 800);
        }
        let before = rd.percentile_us(0.90).unwrap();
        rd.observe(500 * 2_667, 500 * 2_667 + 1_000 + 400_000);
        let after = rd.percentile_us(0.90).unwrap();
        assert_eq!(
            before, after,
            "a single 400 ms spike moved the 90th percentile"
        );
    }

    /// When the path improves, the new minimum has to retroactively re-base the
    /// histogram — otherwise every earlier observation is understated and the estimate
    /// reads lower than the buffer actually needs to be.
    #[test]
    fn a_new_minimum_rebases_earlier_observations() {
        let mut rd = RelativeDelay::new(1_000, 200_000, 100_000);
        for i in 0..100u64 {
            let sent = i * 1_000;
            rd.observe(sent, sent + 30_000);
        }
        assert_eq!(rd.percentile_us(0.99), Some(1_000));

        // A packet arrives 20 ms sooner than anything before it: the floor was 30 ms of
        // standing delay, not 30 ms of path.
        rd.observe(100_000, 100_000 + 10_000);
        assert_eq!(rd.min_transit_us(), Some(10_000));
        let p99 = rd.percentile_us(0.99).unwrap();
        assert!(
            p99 >= 20_000,
            "the old observations were not re-based: p99 read {p99}"
        );
    }

    /// Too little data must read as "unknown", not as "no delay". A caller that starts
    /// a stream on a zero-length buffer underruns on the first packet.
    #[test]
    fn an_empty_histogram_has_no_percentile() {
        let mut rd = RelativeDelay::new(1_000, 200_000, 4_000);
        assert_eq!(rd.percentile_us(0.98), None);
        for i in 0..4u64 {
            rd.observe(i * 1_000, i * 1_000 + 2_000);
        }
        assert_eq!(rd.percentile_us(0.98), None, "acted on four packets");
    }

    /// The forgetting factor is the point of the histogram: a link that was bad and
    /// became good must be believed within a bounded number of packets.
    #[test]
    fn the_histogram_forgets_a_link_that_improved() {
        let mut rd = RelativeDelay::new(1_000, 200_000, 200);
        for i in 0..400u64 {
            let sent = i * 1_000;
            let jitter = if i % 2 == 0 { 40_000 } else { 0 };
            rd.observe(sent, sent + 5_000 + jitter);
        }
        let bad = rd.percentile_us(0.90).unwrap();
        assert!(bad >= 40_000, "the bad phase read {bad}");

        for i in 400..2_000u64 {
            let sent = i * 1_000;
            rd.observe(sent, sent + 5_000);
        }
        let good = rd.percentile_us(0.90).unwrap();
        assert!(
            good <= 2_000,
            "the improvement was never believed: p90 still {good}"
        );
    }
}
