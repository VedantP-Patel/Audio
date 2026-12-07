//! Per-packet latency tracing: the rig every latency claim in this project gets
//! checked against.
//!
//! Before this module there was no end-to-end latency measurement anywhere in the
//! workspace. The comments claimed ~10 ms for the WASAPI period, ~6.5 ms for the
//! Opus lookahead, 5–30 ms for the jitter target; all of it was arithmetic on
//! datasheet numbers, none of it observed. So "this change made it faster" was
//! unfalsifiable, and the receiver UI's latency figures were nominal targets
//! rather than measurements.
//!
//! The design constraint is that three of the eight stamp sites are on threads
//! that must not block, allocate, or take a lock: the WASAPI capture callback,
//! the `SCHED_FIFO` UDP receive thread, and the Oboe audio callback. So:
//!
//! * Fixed-capacity ring, allocated once. `seq & mask` picks the slot, so no
//!   writer ever searches, and two stages of the same packet never contend.
//! * One relaxed atomic store per stamp. No CAS, no fences beyond the tag.
//! * Disarmed by default; the cost of a disarmed trace is one relaxed load and a
//!   branch, which is why this is runtime-gated rather than behind a feature.
//!   A latency complaint from a user is worth being able to answer on a shipped
//!   build.
//!
//! Absolute timestamps are stored per stage rather than deltas, because the
//! sender and receiver stamps come from different machines. Differencing them is
//! the report's job, where the clock skew is known — see [`LatencyTrace::set_clock_skew_us`].

use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};

/// A point in one packet's life, from the sender's capture callback to the
/// receiver's DAC.
///
/// The stage list is deliberately finer than the six terms in the latency budget
/// table, because the interesting question is never "how long in total" — it is
/// which leg moved when a change is made.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Sender: samples handed over by WASAPI/CPAL. This is the wire header's
    /// `time_us`, so it is the one stamp that already existed.
    Capture = 0,
    /// Sender: the encoder returned a payload (Opus/FLAC/PCM quantisation).
    Encode = 1,
    /// Sender: handed to the socket, after sealing.
    Transmit = 2,
    /// Receiver: `recv_from` returned. Sender-clock comparison starts here, so
    /// this is the first stamp that needs the skew correction.
    Receive = 3,
    /// Receiver: decoded to samples.
    Decode = 4,
    /// Receiver: pushed into the `AudioRingBuffer`.
    Enqueue = 5,
    /// Receiver: pulled out of the ring by the audio callback. The gap from
    /// [`Stage::Enqueue`] is the jitter-buffer dwell time — the single largest and
    /// most controllable term in the budget.
    Dequeue = 6,
    /// Receiver: written into the Oboe/AudioWorklet output buffer. Still short of
    /// the speaker by the device's own output latency, which the platform reports
    /// separately and the report adds on.
    Render = 7,
}

/// Number of variants in [`Stage`]. Used to size the per-slot stamp array.
pub const STAGE_COUNT: usize = 8;

impl Stage {
    /// Every stage in wire order, for iteration.
    pub const ALL: [Self; STAGE_COUNT] = [
        Self::Capture,
        Self::Encode,
        Self::Transmit,
        Self::Receive,
        Self::Decode,
        Self::Enqueue,
        Self::Dequeue,
        Self::Render,
    ];

    /// Stable identifier, used as the JSON key and the CLI table row label.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Encode => "encode",
            Self::Transmit => "transmit",
            Self::Receive => "receive",
            Self::Decode => "decode",
            Self::Enqueue => "enqueue",
            Self::Dequeue => "dequeue",
            Self::Render => "render",
        }
    }

    /// Whether this stage is stamped on the sending machine.
    ///
    /// The boundary matters: stamps on the far side of it are in the receiver's
    /// clock domain and have the skew subtracted before any leg is computed.
    #[must_use]
    pub const fn is_sender_side(self) -> bool {
        (self as u8) <= (Self::Transmit as u8)
    }

    /// Position of this stage in [`PacketTrace::at_us`].
    ///
    /// Public because `at_us` is: without this, an external consumer holding a
    /// `PacketTrace` can see the array but has no sanctioned way to say which
    /// element belongs to which stage, and would have to re-derive `self as usize`
    /// — pinning the enum's discriminants by accident.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// The interval between two adjacent stages — what the report actually measures.
///
/// A total figure hides where the time goes. Seven legs and a total is the whole
/// budget table, and each one maps onto exactly one thing that can be changed:
/// `capture->encode` is the WASAPI period, `encode->transmit` is the codec,
/// `enqueue->dequeue` is the jitter target, and so on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Leg {
    pub from: Stage,
    pub to: Stage,
}

/// Number of adjacent-stage intervals: one fewer than [`STAGE_COUNT`].
pub const LEG_COUNT: usize = STAGE_COUNT - 1;

impl Leg {
    /// Every adjacent pair, in wire order.
    pub const ALL: [Self; LEG_COUNT] = [
        Self::new(Stage::Capture, Stage::Encode),
        Self::new(Stage::Encode, Stage::Transmit),
        Self::new(Stage::Transmit, Stage::Receive),
        Self::new(Stage::Receive, Stage::Decode),
        Self::new(Stage::Decode, Stage::Enqueue),
        Self::new(Stage::Enqueue, Stage::Dequeue),
        Self::new(Stage::Dequeue, Stage::Render),
    ];

    #[must_use]
    const fn new(from: Stage, to: Stage) -> Self {
        Self { from, to }
    }

    /// `"enqueue->dequeue"`. ASCII, because this ends up in JSON, in log lines,
    /// and in a terminal table that may not be UTF-8.
    #[must_use]
    pub fn label(self) -> String {
        format!("{}->{}", self.from.name(), self.to.name())
    }

    /// What this leg is a measurement *of*, for the CLI table's second column.
    ///
    /// Without this the table is seven numbers and a reader has to already know
    /// the pipeline to act on any of them.
    #[must_use]
    pub const fn describes(self) -> &'static str {
        match self.from {
            Stage::Capture => "capture callback period + copy",
            Stage::Encode => "encoder algorithmic + compute delay",
            Stage::Transmit => "network one-way (needs clock sync)",
            Stage::Receive => "decode + depacketise",
            Stage::Decode => "handoff to the ring",
            Stage::Enqueue => "jitter-buffer dwell",
            Stage::Dequeue => "DSP + output copy",
            Stage::Render => "n/a",
        }
    }

    /// Whether this leg spans the two machines, and so is only as accurate as the
    /// clock-offset estimate.
    ///
    /// Reported separately rather than silently folded in: a `transmit->receive`
    /// of −0.4 ms means the skew estimate is off, not that packets arrived before
    /// they were sent, and a reader needs to be able to tell those apart.
    #[must_use]
    pub const fn crosses_hosts(self) -> bool {
        self.from.is_sender_side() && !self.to.is_sender_side()
    }
}

/// One packet's slot in the ring.
///
/// Cache-line aligned so that two stages stamping adjacent sequence numbers from
/// different threads — which is the normal case, the UDP thread running ahead of
/// the audio callback — do not share a line. At 128 bytes a slot this costs 128 KB
/// for the default 1024-slot ring, against the 4 MB the audio ring prefills.
#[repr(align(64))]
struct Slot {
    /// `seq + 1` of the packet currently occupying this slot; `0` when never
    /// claimed. Offset by one so that the zeroed initial state is distinguishable
    /// from a real sequence number 0.
    tag: AtomicU64,
    /// Absolute microseconds at each stage in that stage's own clock domain; `0`
    /// for a stage this packet never reached.
    at_us: [AtomicU64; STAGE_COUNT],
}

impl Slot {
    const fn new() -> Self {
        Self {
            tag: AtomicU64::new(0),
            at_us: [
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
            ],
        }
    }
}

/// Default ring capacity: ~1.2 s of history at the current ~840 packet/s UDP rate,
/// which is long enough that a consumer polling at the 250 ms telemetry interval
/// cannot miss a packet even under a scheduling hiccup.
pub const DEFAULT_CAPACITY: usize = 1024;

/// A fixed-capacity ring of per-packet stage timestamps.
///
/// Cloning is deliberately not supported: there is one trace per stream, shared by
/// `Arc`, and a copy would silently split the measurement in two.
pub struct LatencyTrace {
    slots: Box<[Slot]>,
    mask: u64,
    armed: AtomicBool,
    /// Receiver clock minus sender clock, in microseconds, as estimated by the
    /// NTP-style PING/PONG exchange. Subtracted from receive-side stamps.
    skew_us: AtomicI64,
    begun: AtomicUsize,
    /// Highest sequence handed to [`LatencyTrace::begin`]. Used to decide whether a
    /// half-stamped record is still in flight or is never going to complete.
    newest_seq: AtomicU64,
    /// Stamps discarded because the slot had already been recycled by a newer
    /// packet. Non-zero means the ring is too small for the packet rate, or a
    /// stage is running more than `capacity` packets behind — either way the
    /// numbers below it are suspect, so this is reported rather than hidden.
    late_stamps: AtomicUsize,
}

impl LatencyTrace {
    /// Allocate a trace. `capacity` is rounded up to a power of two, minimum 64.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(64).next_power_of_two();
        let mut slots = Vec::with_capacity(cap);
        for _ in 0..cap {
            slots.push(Slot::new());
        }
        Self {
            slots: slots.into_boxed_slice(),
            mask: (cap - 1) as u64,
            armed: AtomicBool::new(false),
            skew_us: AtomicI64::new(0),
            begun: AtomicUsize::new(0),
            newest_seq: AtomicU64::new(0),
            late_stamps: AtomicUsize::new(0),
        }
    }

    /// Number of slots, after rounding.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Start or stop recording. Cheap enough to toggle from a UI callback.
    pub fn arm(&self, on: bool) {
        self.armed.store(on, Ordering::Relaxed);
    }

    /// Whether stamps are being recorded.
    ///
    /// Checked first by every stamp site, so this must stay a single relaxed load.
    /// Callers on a real-time thread should test this before computing a timestamp
    /// at all — `SystemTime::now` is a syscall on some platforms and is the
    /// expensive half of a stamp.
    #[inline]
    #[must_use]
    pub fn is_armed(&self) -> bool {
        self.armed.load(Ordering::Relaxed)
    }

    /// Record the receiver-minus-sender clock offset used to correct receive-side
    /// stamps.
    ///
    /// Only `transmit->receive` depends on this. Every other leg is between two
    /// stamps on the same machine, so an offset error cancels.
    pub fn set_clock_skew_us(&self, skew_us: i64) {
        self.skew_us.store(skew_us, Ordering::Relaxed);
    }

    /// The current skew estimate.
    #[must_use]
    pub fn clock_skew_us(&self) -> i64 {
        self.skew_us.load(Ordering::Relaxed)
    }

    /// Claim the slot for `seq` and stamp [`Stage::Capture`].
    ///
    /// Must be called before any [`LatencyTrace::stamp`] for the same packet, and
    /// from one thread only — it is the sender's capture callback. `capture_us` is
    /// the value that goes on the wire as the header's `time_us`, so the receiver
    /// can call this too, from the packet it just parsed, and get a trace whose
    /// first stamp is the sender's.
    #[inline]
    pub fn begin(&self, seq: u64, capture_us: u64) {
        if !self.is_armed() {
            return;
        }
        let slot = &self.slots[(seq & self.mask) as usize];
        // Invalidate before clearing, so a straggling stamp from the previous
        // occupant is rejected rather than landing in the new packet's record.
        slot.tag.store(0, Ordering::Release);
        for cell in &slot.at_us {
            cell.store(0, Ordering::Relaxed);
        }
        slot.at_us[Stage::Capture.index()].store(capture_us.max(1), Ordering::Relaxed);
        slot.tag.store(seq.wrapping_add(1), Ordering::Release);
        self.begun.fetch_add(1, Ordering::Relaxed);
        self.newest_seq.fetch_max(seq, Ordering::Relaxed);
    }

    /// Stamp one stage of one packet. Safe to call from any thread, including a
    /// real-time audio callback.
    ///
    /// A stamp for a packet whose slot has already been recycled is dropped and
    /// counted in [`LatencyTrace::late_stamps`]; it is never written into another
    /// packet's record.
    #[inline]
    pub fn stamp(&self, seq: u64, stage: Stage, now_us: u64) {
        if !self.is_armed() {
            return;
        }
        let slot = &self.slots[(seq & self.mask) as usize];
        if slot.tag.load(Ordering::Acquire) != seq.wrapping_add(1) {
            self.late_stamps.fetch_add(1, Ordering::Relaxed);
            return;
        }
        // `max(1)` because 0 is the sentinel for "never stamped". A real
        // wall-clock microsecond count is never 0, so this only ever fires in a
        // test using synthetic timestamps.
        slot.at_us[stage.index()].store(now_us.max(1), Ordering::Relaxed);
    }

    /// Packets for which [`LatencyTrace::begin`] was called while armed.
    #[must_use]
    pub fn begun(&self) -> usize {
        self.begun.load(Ordering::Relaxed)
    }

    /// Stamps dropped because their slot had been recycled. Should be 0.
    #[must_use]
    pub fn late_stamps(&self) -> usize {
        self.late_stamps.load(Ordering::Relaxed)
    }

    /// Highest sequence number passed to [`LatencyTrace::begin`].
    #[must_use]
    pub fn newest_seq(&self) -> u64 {
        self.newest_seq.load(Ordering::Relaxed)
    }

    /// Read out the settled records with `seq > after_seq`, oldest first.
    ///
    /// "Settled" means either the packet reached [`Stage::Render`], or it is far
    /// enough behind the newest packet that it never will. Without that second
    /// condition a consumer polling every 250 ms would take a snapshot of packets
    /// still in the jitter buffer, record them as incomplete, and then never see
    /// them again because its high-water mark had already moved past — which
    /// systematically drops the slowest packets and so understates p99.
    ///
    /// The caller keeps the returned records' highest `seq` and passes it back next
    /// time. Allocates, so this is a telemetry-thread call, never an audio-thread
    /// one.
    #[must_use]
    pub fn snapshot_after(&self, after_seq: u64) -> Vec<PacketTrace> {
        let skew = self.skew_us.load(Ordering::Relaxed);
        let newest = self.newest_seq();
        let settle_lag = (self.slots.len() / 4) as u64;
        let mut out = Vec::new();

        for slot in &self.slots {
            let tag = slot.tag.load(Ordering::Acquire);
            if tag == 0 {
                continue;
            }
            let seq = tag - 1;
            if seq <= after_seq && after_seq != u64::MAX {
                continue;
            }

            let mut at_us = [None; STAGE_COUNT];
            for (i, cell) in slot.at_us.iter().enumerate() {
                let raw = cell.load(Ordering::Relaxed);
                if raw == 0 {
                    continue;
                }
                // Receive-side stamps are in the receiver's clock domain. Pull them
                // back into the sender's so every leg is a difference of two
                // comparable numbers.
                at_us[i] = Some(if Stage::ALL[i].is_sender_side() {
                    raw as i64
                } else {
                    raw as i64 - skew
                });
            }

            // Re-check the tag: a `begin` for a new packet may have landed on this
            // slot mid-read, in which case the stamps above are a mix of two
            // packets and the record is discarded rather than reported.
            if slot.tag.load(Ordering::Acquire) != tag {
                continue;
            }

            let settled = at_us[Stage::Render.index()].is_some() || seq + settle_lag < newest;
            if settled {
                out.push(PacketTrace { seq, at_us });
            }
        }

        out.sort_unstable_by_key(|t| t.seq);
        out
    }

    /// Every settled record currently in the ring.
    #[must_use]
    pub fn snapshot(&self) -> Vec<PacketTrace> {
        self.snapshot_after(u64::MAX)
    }
}

/// One packet's stage timestamps, all in the sender's clock domain.
///
/// Times are `i64` rather than `u64` because skew correction can push an early
/// receive-side stamp below the capture time when the offset estimate is off. That
/// shows up as a negative `transmit->receive`, which is information — a positive
/// number obtained by clamping would not be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketTrace {
    pub seq: u64,
    /// Absolute microseconds per stage; `None` where the packet never reached it.
    pub at_us: [Option<i64>; STAGE_COUNT],
}

impl PacketTrace {
    /// Microseconds spent on one leg, or `None` if either end is unstamped.
    #[must_use]
    pub fn leg_us(&self, leg: Leg) -> Option<i64> {
        Some(self.at_us[leg.to.index()]? - self.at_us[leg.from.index()]?)
    }

    /// Capture to render: the whole measured pipeline, short of the output
    /// device's own latency.
    #[must_use]
    pub fn total_us(&self) -> Option<i64> {
        Some(self.at_us[Stage::Render.index()]? - self.at_us[Stage::Capture.index()]?)
    }

    /// Whether every stage stamped.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.at_us.iter().all(Option::is_some)
    }

    /// The last stage this packet reached — where it was lost, when incomplete.
    #[must_use]
    pub fn last_stage(&self) -> Option<Stage> {
        Stage::ALL
            .iter()
            .rev()
            .find(|s| self.at_us[s.index()].is_some())
            .copied()
    }
}

/// Sub-buckets per octave. Five bits gives ~1.6 % worst-case percentile error,
/// which is far finer than any real difference between two builds.
const SUB_BITS: u32 = 5;
const SUB_COUNT: usize = 1 << SUB_BITS;
/// Enough octaves to cover 0 µs to ~19 hours. A leg longer than that is a bug, not
/// a measurement, and lands in the top bucket where it is visible as such.
const OCTAVES: usize = 30;
const BUCKETS: usize = SUB_COUNT * 2 + OCTAVES * SUB_COUNT;

/// Log-spaced histogram over microsecond durations.
///
/// Percentiles need the distribution, not just a mean and a variance: the whole
/// point of a p99 here is that the audible failure is the one bad packet in a
/// hundred, and a Gaussian assumption fitted to a mean would miss it entirely.
/// Storing every sample instead would mean unbounded memory for an
/// indefinitely-long measurement run, so: fixed 6 KB per leg, exact count, exact
/// min/max/mean, percentiles to 1.6 %.
#[derive(Clone)]
pub struct Histogram {
    buckets: Box<[u32]>,
    count: u64,
    sum: i128,
    min: i64,
    max: i64,
    /// Samples below zero. Bucketed at 0, but counted here so a negative
    /// `transmit->receive` shows up as a clock-sync problem rather than as a
    /// suspiciously fast network.
    negatives: u64,
}

impl Default for Histogram {
    fn default() -> Self {
        Self::new()
    }
}

impl Histogram {
    #[must_use]
    pub fn new() -> Self {
        Self {
            buckets: vec![0u32; BUCKETS].into_boxed_slice(),
            count: 0,
            sum: 0,
            min: i64::MAX,
            max: i64::MIN,
            negatives: 0,
        }
    }

    /// Bucket index for a non-negative microsecond value.
    ///
    /// Linear below `2 * SUB_COUNT` so that single-microsecond differences are
    /// exact where they matter, then 32 buckets per octave.
    fn bucket_of(v: u64) -> usize {
        if v < (SUB_COUNT * 2) as u64 {
            return v as usize;
        }
        let exp = 63 - v.leading_zeros() as usize;
        let shift = exp - SUB_BITS as usize;
        let sub = ((v >> shift) as usize) & (SUB_COUNT - 1);
        let idx = SUB_COUNT * 2 + (shift - 1) * SUB_COUNT + sub;
        idx.min(BUCKETS - 1)
    }

    /// Lower bound of a bucket, in microseconds.
    fn value_of(bucket: usize) -> u64 {
        if bucket < SUB_COUNT * 2 {
            return bucket as u64;
        }
        let idx = bucket - SUB_COUNT * 2;
        let shift = (idx / SUB_COUNT + 1) as u32;
        let sub = (idx % SUB_COUNT) as u64;
        (SUB_COUNT as u64 + sub) << shift
    }

    pub fn record(&mut self, us: i64) {
        self.count += 1;
        self.sum += i128::from(us);
        self.min = self.min.min(us);
        self.max = self.max.max(us);
        if us < 0 {
            self.negatives += 1;
        }
        let idx = Self::bucket_of(us.max(0) as u64);
        self.buckets[idx] = self.buckets[idx].saturating_add(1);
    }

    #[must_use]
    pub fn count(&self) -> u64 {
        self.count
    }

    #[must_use]
    pub fn negatives(&self) -> u64 {
        self.negatives
    }

    /// Arithmetic mean, or `None` when nothing has been recorded.
    #[must_use]
    pub fn mean_us(&self) -> Option<f64> {
        if self.count == 0 {
            return None;
        }
        Some(self.sum as f64 / self.count as f64)
    }

    /// Exact minimum and maximum, unaffected by bucketing.
    #[must_use]
    pub fn min_max_us(&self) -> Option<(i64, i64)> {
        if self.count == 0 {
            None
        } else {
            Some((self.min, self.max))
        }
    }

    /// Quantile in microseconds, `q` in 0.0..=1.0.
    ///
    /// Returns the midpoint of the containing bucket, so the answer is within
    /// ~1.6 % above `2 * SUB_COUNT` µs and exact below it. `p100` is the exact
    /// recorded maximum rather than a bucket bound, because "the worst packet" is
    /// a number people quote.
    #[must_use]
    pub fn quantile_us(&self, q: f64) -> Option<f64> {
        if self.count == 0 {
            return None;
        }
        if q >= 1.0 {
            return Some(self.max as f64);
        }
        let target = (q.clamp(0.0, 1.0) * self.count as f64).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (i, &n) in self.buckets.iter().enumerate() {
            seen += u64::from(n);
            if seen >= target {
                let lo = Self::value_of(i) as f64;
                let hi = if i + 1 < BUCKETS {
                    Self::value_of(i + 1) as f64
                } else {
                    lo
                };
                return Some(f64::midpoint(lo, hi));
            }
        }
        Some(self.max as f64)
    }
}

/// Summary of one leg, in milliseconds — the unit the budget table is written in.
#[derive(Clone, Copy, Debug)]
pub struct LegStats {
    pub count: u64,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p90_ms: f64,
    pub p99_ms: f64,
    pub min_ms: f64,
    pub max_ms: f64,
    /// Samples that came out negative. Only meaningful for the cross-host leg,
    /// where it means the clock-offset estimate is wrong by at least this much.
    pub negatives: u64,
}

/// Running per-leg statistics across an arbitrarily long measurement run.
///
/// Fed from [`LatencyTrace::snapshot_after`] rather than owning the ring, so a
/// measurement can span hours without the ring needing to hold hours: the
/// consumer polls, the aggregator accumulates, the ring stays 128 KB.
pub struct Aggregator {
    legs: Vec<Histogram>,
    total: Histogram,
    packets: u64,
    incomplete: u64,
    /// Packets that never reached [`Stage::Render`], by the stage they died at.
    lost_at: [u64; STAGE_COUNT],
    /// Gaps in the sequence numbers seen, i.e. packets that never arrived at all.
    missing: u64,
    high_seq: Option<u64>,
}

impl Default for Aggregator {
    fn default() -> Self {
        Self::new()
    }
}

impl Aggregator {
    #[must_use]
    pub fn new() -> Self {
        Self {
            legs: (0..LEG_COUNT).map(|_| Histogram::new()).collect(),
            total: Histogram::new(),
            packets: 0,
            incomplete: 0,
            lost_at: [0; STAGE_COUNT],
            missing: 0,
            high_seq: None,
        }
    }

    /// Fold in one record.
    pub fn add(&mut self, t: &PacketTrace) {
        self.packets += 1;

        if let Some(prev) = self.high_seq {
            if t.seq > prev + 1 {
                self.missing += t.seq - prev - 1;
            }
        }
        self.high_seq = Some(match self.high_seq {
            Some(p) => p.max(t.seq),
            None => t.seq,
        });

        for (i, leg) in Leg::ALL.iter().enumerate() {
            if let Some(us) = t.leg_us(*leg) {
                self.legs[i].record(us);
            }
        }
        match t.total_us() {
            Some(us) => self.total.record(us),
            None => {
                self.incomplete += 1;
                if let Some(s) = t.last_stage() {
                    self.lost_at[s.index()] += 1;
                }
            }
        }
    }

    /// Fold in a batch, as returned by [`LatencyTrace::snapshot_after`].
    pub fn extend(&mut self, traces: &[PacketTrace]) {
        for t in traces {
            self.add(t);
        }
    }

    /// Poll a trace and fold in everything new, returning the number of records
    /// consumed. `cursor` is the caller's high-water mark and is advanced in place.
    pub fn drain(&mut self, trace: &LatencyTrace, cursor: &mut u64) -> usize {
        let batch = trace.snapshot_after(*cursor);
        if let Some(last) = batch.last() {
            *cursor = last.seq;
        }
        self.extend(&batch);
        batch.len()
    }

    #[must_use]
    pub fn packets(&self) -> u64 {
        self.packets
    }

    #[must_use]
    pub fn incomplete(&self) -> u64 {
        self.incomplete
    }

    #[must_use]
    pub fn missing(&self) -> u64 {
        self.missing
    }

    /// Where incomplete packets stopped, indexed by [`Stage`].
    #[must_use]
    pub fn lost_at(&self) -> [u64; STAGE_COUNT] {
        self.lost_at
    }

    fn stats_of(h: &Histogram) -> Option<LegStats> {
        let (min, max) = h.min_max_us()?;
        let ms = |us: f64| us / 1000.0;
        Some(LegStats {
            count: h.count(),
            mean_ms: ms(h.mean_us()?),
            p50_ms: ms(h.quantile_us(0.50)?),
            p90_ms: ms(h.quantile_us(0.90)?),
            p99_ms: ms(h.quantile_us(0.99)?),
            min_ms: ms(min as f64),
            max_ms: ms(max as f64),
            negatives: h.negatives(),
        })
    }

    /// Statistics for one leg, or `None` if no packet ever completed it.
    #[must_use]
    pub fn leg(&self, leg: Leg) -> Option<LegStats> {
        let idx = Leg::ALL.iter().position(|l| *l == leg)?;
        Self::stats_of(&self.legs[idx])
    }

    /// Capture-to-render statistics.
    #[must_use]
    pub fn total(&self) -> Option<LegStats> {
        Self::stats_of(&self.total)
    }

    /// Discard everything. Used between profiles or transports so each run's
    /// numbers stand alone.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// The budget table, as a fixed-width block for a terminal or a log.
    ///
    /// Deliberately shaped like the latency table in the audit plan, so a run's
    /// output can be pasted straight in beside the estimates it replaces.
    #[must_use]
    pub fn to_table(&self) -> String {
        use core::fmt::Write as _;
        let mut s = String::with_capacity(1024);
        let _ = writeln!(
            s,
            "{:<20} {:<34} {:>7} {:>8} {:>8} {:>8} {:>8} {:>8}",
            "leg", "measures", "n", "mean", "p50", "p90", "p99", "max"
        );
        let _ = writeln!(s, "{}", "-".repeat(105));

        for leg in Leg::ALL {
            let label = leg.label();
            match self.leg(leg) {
                Some(st) => {
                    let _ = writeln!(
                        s,
                        "{:<20} {:<34} {:>7} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3}",
                        label,
                        leg.describes(),
                        st.count,
                        st.mean_ms,
                        st.p50_ms,
                        st.p90_ms,
                        st.p99_ms,
                        st.max_ms
                    );
                    if leg.crosses_hosts() && st.negatives > 0 {
                        let _ = writeln!(
                            s,
                            "{:<20} {} of {} samples negative — clock offset is off by \
                             at least {:.3} ms",
                            "", st.negatives, st.count, -st.min_ms
                        );
                    }
                }
                None => {
                    let _ = writeln!(s, "{:<20} {:<34} {:>7}", label, leg.describes(), "no data");
                }
            }
        }

        let _ = writeln!(s, "{}", "-".repeat(105));
        match self.total() {
            Some(st) => {
                let _ = writeln!(
                    s,
                    "{:<20} {:<34} {:>7} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3}",
                    "capture->render",
                    "whole instrumented span",
                    st.count,
                    st.mean_ms,
                    st.p50_ms,
                    st.p90_ms,
                    st.p99_ms,
                    st.max_ms
                );
            }
            None => {
                let _ = writeln!(s, "capture->render      no packet completed the pipeline");
            }
        }
        let _ = writeln!(
            s,
            "\n{} packets, {} incomplete, {} missing from the sequence",
            self.packets, self.incomplete, self.missing
        );
        // Said explicitly, because a reader who takes the total for glass-to-ear
        // will conclude the pipeline is faster than anyone can hear. The capture
        // hardware ahead of the first stamp and the DAC behind the last are not in
        // this table; `latency-probe reconcile` is what puts a number on them.
        let _ = writeln!(
            s,
            "excludes capture hardware and DAC/speaker output — correlate a recording \
             for glass-to-ear"
        );
        if self.incomplete > 0 {
            let _ = write!(s, "last stage reached by incomplete packets:");
            for stage in Stage::ALL {
                let n = self.lost_at[stage.index()];
                if n > 0 {
                    let _ = write!(s, " {}={}", stage.name(), n);
                }
            }
            let _ = writeln!(s);
        }
        s
    }

    /// The same numbers as JSON, for the WebSocket telemetry channel.
    ///
    /// Hand-rolled rather than via serde: `hifi-core` does not depend on serde and
    /// this is 30 lines against a compile-time cost paid by six crates.
    #[must_use]
    pub fn to_json(&self) -> String {
        use core::fmt::Write as _;
        let mut s = String::with_capacity(1024);
        let _ = write!(
            s,
            "{{\"packets\":{},\"incomplete\":{},\"missing\":{},\"legs\":{{",
            self.packets, self.incomplete, self.missing
        );
        let mut first = true;
        for leg in Leg::ALL {
            if let Some(st) = self.leg(leg) {
                if !first {
                    s.push(',');
                }
                first = false;
                let _ = write!(s, "\"{}\":", leg.label());
                Self::write_stats_json(&mut s, &st);
            }
        }
        s.push_str("},\"total\":");
        match self.total() {
            Some(st) => Self::write_stats_json(&mut s, &st),
            None => s.push_str("null"),
        }
        s.push('}');
        s
    }

    fn write_stats_json(s: &mut String, st: &LegStats) {
        use core::fmt::Write as _;
        let _ = write!(
            s,
            "{{\"count\":{},\"mean_ms\":{:.4},\"p50_ms\":{:.4},\"p90_ms\":{:.4},\
             \"p99_ms\":{:.4},\"min_ms\":{:.4},\"max_ms\":{:.4},\"negatives\":{}}}",
            st.count,
            st.mean_ms,
            st.p50_ms,
            st.p90_ms,
            st.p99_ms,
            st.min_ms,
            st.max_ms,
            st.negatives
        );
    }
}

/// Render records as the `seq,stage,microseconds` CSV that `latency-probe report`
/// parses.
///
/// The point of a text intermediate is that a phone and a PC each hold half of the
/// chain: the receiver can only ever see `capture..render`, the sender only
/// `capture..transmit`, and the wire header has no room to carry the sender's stamps
/// across (plan item S3-5). Dumping both halves and replaying them through one ring
/// offline is what joins them, and the probe already does that replay.
///
/// Emitted in stage order within a packet and packet order between them, so `begin`
/// is replayed before the stamps it would otherwise clear. Cells left unstamped are
/// simply absent — a missing row is how the offline report learns a packet died, so
/// padding them with zeroes would erase exactly the signal.
///
/// The instants are whatever the snapshot produced, which means receive-side stamps
/// have already had the clock skew removed — replay these with `--skew-us 0` or the
/// correction is applied twice.
#[must_use]
pub fn stamps_csv(traces: &[PacketTrace]) -> String {
    use core::fmt::Write as _;
    let mut s = String::with_capacity(traces.len() * 96 + 32);
    s.push_str("seq,stage,us\n");
    for t in traces {
        for stage in Stage::ALL {
            if let Some(us) = t.at_us[stage.index()] {
                let _ = writeln!(s, "{},{},{}", t.seq, stage.name(), us);
            }
        }
    }
    s
}

/// The process-wide trace.
///
/// A single stream has stamp sites in the capture callback, two network threads,
/// the decoder, and the audio callback — five places that would otherwise each
/// need a handle threaded to them through an FFI boundary or a JNI call. One
/// lazily-allocated global is 128 KB and removes all of that plumbing; it is
/// disarmed until something calls `arm(true)`, so an unused process pays only the
/// allocation.
#[must_use]
pub fn global() -> &'static LatencyTrace {
    static TRACE: std::sync::OnceLock<LatencyTrace> = std::sync::OnceLock::new();
    TRACE.get_or_init(|| LatencyTrace::new(DEFAULT_CAPACITY))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Stamp a whole packet with a fixed per-leg cost, in µs.
    fn run_packet(t: &LatencyTrace, seq: u64, base_us: u64, legs: [u64; LEG_COUNT]) {
        t.begin(seq, base_us);
        let mut now = base_us;
        for (i, leg) in Leg::ALL.iter().enumerate() {
            now += legs[i];
            t.stamp(seq, leg.to, now);
        }
    }

    #[test]
    fn disarmed_records_nothing() {
        let t = LatencyTrace::new(64);
        run_packet(&t, 1, 1_000_000, [1000; LEG_COUNT]);
        assert!(t.snapshot().is_empty());
        assert_eq!(t.begun(), 0);
        // And no stamp was counted as late either: a disarmed trace is silent, not
        // noisy. This is what makes it safe to leave the calls in a shipped build.
        assert_eq!(t.late_stamps(), 0);
    }

    #[test]
    fn legs_are_the_differences_between_stamps() {
        let t = LatencyTrace::new(64);
        t.arm(true);
        let legs = [10_000, 2_500, 1_200, 800, 100, 20_000, 300];
        run_packet(&t, 7, 5_000_000, legs);

        let snap = t.snapshot();
        assert_eq!(snap.len(), 1);
        let p = &snap[0];
        assert_eq!(p.seq, 7);
        assert!(p.is_complete());
        for (i, leg) in Leg::ALL.iter().enumerate() {
            assert_eq!(p.leg_us(*leg), Some(legs[i] as i64), "{}", leg.label());
        }
        assert_eq!(p.total_us(), Some(legs.iter().sum::<u64>() as i64));
    }

    #[test]
    fn clock_skew_is_removed_from_receive_side_stamps_only() {
        // The receiver's clock runs 3 s ahead. Every receive-side stamp is inflated
        // by that, and only the one leg that crosses the boundary should notice.
        const SKEW: i64 = 3_000_000;
        let t = LatencyTrace::new(64);
        t.arm(true);
        t.set_clock_skew_us(SKEW);

        let base = 1_000_000_u64;
        t.begin(1, base);
        t.stamp(1, Stage::Encode, base + 5_000);
        t.stamp(1, Stage::Transmit, base + 6_000);
        // Receive-side: same true instants, but read off the skewed clock.
        let r = |us: u64| (base as i64 + us as i64 + SKEW) as u64;
        t.stamp(1, Stage::Receive, r(7_000));
        t.stamp(1, Stage::Decode, r(8_000));
        t.stamp(1, Stage::Enqueue, r(8_100));
        t.stamp(1, Stage::Dequeue, r(28_100));
        t.stamp(1, Stage::Render, r(28_400));

        let p = t.snapshot().pop().unwrap();
        assert_eq!(
            p.leg_us(Leg::ALL[1]),
            Some(1_000),
            "sender-side leg unaffected"
        );
        assert_eq!(
            p.leg_us(Leg::ALL[2]),
            Some(1_000),
            "the cross-host leg is the one the skew applies to"
        );
        assert_eq!(
            p.leg_us(Leg::ALL[5]),
            Some(20_000),
            "receive-side leg unaffected"
        );
        assert_eq!(p.total_us(), Some(28_400));
    }

    #[test]
    fn a_stamp_for_a_recycled_slot_is_dropped_not_misfiled() {
        // The failure this guards against is the ugly one: a late `Render` stamp
        // from packet 1 landing in packet 65's record, which would report a
        // negative dequeue->render and poison the percentiles silently.
        let t = LatencyTrace::new(64);
        t.arm(true);
        t.begin(1, 1_000_000);
        t.stamp(1, Stage::Receive, 1_001_000);

        t.begin(65, 2_000_000); // same slot: 65 & 63 == 1
        t.stamp(1, Stage::Render, 1_002_000); // too late

        assert_eq!(t.late_stamps(), 1);

        // Push the ring on so 65's record settles and can be read back.
        for s in 66..=100 {
            t.begin(s, 2_000_000 + u64::from(s as u32) * 1000);
        }
        let snap = t.snapshot();
        assert!(
            !snap.iter().any(|p| p.seq == 1),
            "the evicted record is gone"
        );
        let p = snap.iter().find(|p| p.seq == 65).unwrap();
        // Neither of packet 1's stamps leaked into packet 65.
        assert_eq!(p.at_us[Stage::Render.index()], None);
        assert_eq!(p.at_us[Stage::Receive.index()], None);
        assert_eq!(p.at_us[Stage::Capture.index()], Some(2_000_000));
    }

    #[test]
    fn in_flight_packets_are_withheld_until_settled() {
        // A packet still in the jitter buffer must not be snapshotted as
        // incomplete, or the consumer's cursor moves past it and its (long) total
        // is never counted — which biases p99 downwards exactly where it matters.
        let t = LatencyTrace::new(64);
        t.arm(true);
        t.begin(100, 1_000_000);
        t.stamp(100, Stage::Enqueue, 1_005_000);
        assert!(t.snapshot().is_empty(), "half-stamped and recent: withheld");

        // 16 slots of lag (capacity/4) is the settle threshold.
        for s in 101..=140 {
            t.begin(s, 1_000_000 + u64::from(s as u32) * 1000);
        }
        let snap = t.snapshot();
        assert!(
            snap.iter().any(|p| p.seq == 100),
            "far enough behind to be given up on: reported"
        );
        let p = snap.iter().find(|p| p.seq == 100).unwrap();
        assert!(!p.is_complete());
        assert_eq!(p.last_stage(), Some(Stage::Enqueue));
    }

    #[test]
    fn cursor_advances_and_does_not_double_count() {
        let t = LatencyTrace::new(128);
        t.arm(true);
        let mut agg = Aggregator::new();
        let mut cursor = u64::MAX; // first poll takes everything

        for seq in 1..=20 {
            run_packet(&t, seq, 1_000_000 + seq * 2670, [1000; LEG_COUNT]);
        }
        let n = agg.drain(&t, &mut cursor);
        assert_eq!(n, 20);
        assert_eq!(cursor, 20);

        // Polling again with nothing new must be a no-op, not a re-count.
        assert_eq!(agg.drain(&t, &mut cursor), 0);
        assert_eq!(agg.packets(), 20);

        for seq in 21..=30 {
            run_packet(&t, seq, 1_100_000 + seq * 2670, [1000; LEG_COUNT]);
        }
        assert_eq!(agg.drain(&t, &mut cursor), 10);
        assert_eq!(agg.packets(), 30);
    }

    #[test]
    fn missing_sequence_numbers_are_counted() {
        let t = LatencyTrace::new(128);
        t.arm(true);
        let mut agg = Aggregator::new();
        for seq in [1u64, 2, 3, 9, 10] {
            run_packet(&t, seq, 1_000_000 + seq * 1000, [500; LEG_COUNT]);
        }
        agg.extend(&t.snapshot());
        assert_eq!(agg.packets(), 5);
        assert_eq!(agg.missing(), 5, "4..=8 never arrived");
    }

    #[test]
    fn histogram_percentiles_track_a_known_distribution() {
        let mut h = Histogram::new();
        // 99 samples at 1 ms and one at 100 ms: the shape that a mean hides and a
        // p99 is supposed to expose.
        for _ in 0..99 {
            h.record(1_000);
        }
        h.record(100_000);

        assert_eq!(h.count(), 100);
        assert!((h.mean_us().unwrap() - 1_990.0).abs() < 1.0);
        assert!((h.quantile_us(0.5).unwrap() - 1_000.0).abs() < 20.0);
        // p99 is still in the body; p100 is the outlier, exactly.
        assert!(h.quantile_us(0.99).unwrap() < 2_000.0);
        assert_eq!(h.quantile_us(1.0), Some(100_000.0));
        assert_eq!(h.min_max_us(), Some((1_000, 100_000)));
    }

    #[test]
    fn histogram_bucketing_is_monotonic_and_within_tolerance() {
        // Every bucket's reported value must be within 1/32 of the true value, and
        // the mapping must never go backwards — a non-monotonic bucketing makes
        // percentiles quietly wrong rather than obviously wrong.
        let mut prev = 0usize;
        for v in [
            0u64, 1, 63, 64, 65, 127, 128, 1_000, 48_000, 1_000_000, 60_000_000,
        ] {
            let b = Histogram::bucket_of(v);
            assert!(b >= prev, "bucket_of({v}) went backwards");
            prev = b;
            let lo = Histogram::value_of(b);
            assert!(lo <= v, "value_of({b}) = {lo} exceeds {v}");
            let err = (v - lo) as f64 / (v.max(1)) as f64;
            assert!(err <= 1.0 / 32.0, "bucket error {err} at {v}");
        }
        assert!(Histogram::bucket_of(u64::MAX >> 8) < BUCKETS);
    }

    #[test]
    fn negative_cross_host_legs_are_flagged_not_clamped() {
        // A skew estimate that is 2 ms too large makes the network look like it
        // delivered packets before they were sent. The report has to say so.
        let t = LatencyTrace::new(64);
        t.arm(true);
        t.set_clock_skew_us(2_000);
        t.begin(1, 1_000_000);
        t.stamp(1, Stage::Encode, 1_000_100);
        t.stamp(1, Stage::Transmit, 1_000_200);
        t.stamp(1, Stage::Receive, 1_000_700); // true +500 µs, skew-corrected to -1300
        t.stamp(1, Stage::Decode, 1_000_800);
        t.stamp(1, Stage::Enqueue, 1_000_900);
        t.stamp(1, Stage::Dequeue, 1_010_900);
        t.stamp(1, Stage::Render, 1_011_000);

        let mut agg = Aggregator::new();
        agg.extend(&t.snapshot());
        let net = agg.leg(Leg::ALL[2]).unwrap();
        assert_eq!(net.negatives, 1);
        assert!(net.min_ms < 0.0);
        assert!(agg.to_table().contains("clock offset is off"));
    }

    #[test]
    fn report_renders_without_data_and_with_it() {
        let empty = Aggregator::new();
        let table = empty.to_table();
        assert!(table.contains("no data"));
        assert!(table.contains("no packet completed the pipeline"));
        assert!(empty.to_json().contains("\"total\":null"));

        let t = LatencyTrace::new(128);
        t.arm(true);
        for seq in 1..=50 {
            run_packet(
                &t,
                seq,
                1_000_000 + seq * 2670,
                [10_000, 2_000, 1_000, 500, 100, 18_000, 400],
            );
        }
        let mut agg = Aggregator::new();
        agg.extend(&t.snapshot());

        let total = agg.total().unwrap();
        assert_eq!(total.count, 50);
        assert!(
            (total.mean_ms - 32.0).abs() < 0.1,
            "mean was {}",
            total.mean_ms
        );

        let json = agg.to_json();
        assert!(json.contains("\"enqueue->dequeue\""));
        assert!(json.contains("\"packets\":50"));
        // Parse-shaped sanity: balanced braces, since this is hand-rolled.
        assert_eq!(
            json.chars().filter(|c| *c == '{').count(),
            json.chars().filter(|c| *c == '}').count()
        );
    }

    #[test]
    fn capacity_rounds_up_to_a_power_of_two() {
        assert_eq!(LatencyTrace::new(1).capacity(), 64);
        assert_eq!(LatencyTrace::new(100).capacity(), 128);
        assert_eq!(LatencyTrace::new(1024).capacity(), 1024);
    }

    #[test]
    fn concurrent_stamping_from_two_threads_is_consistent() {
        use std::sync::Arc;
        // The real topology: one thread begins and stamps the sender legs, another
        // stamps the receiver legs, both on the same slots at once.
        let t = Arc::new(LatencyTrace::new(1024));
        t.arm(true);
        const N: u64 = 4000;

        let writer = {
            let t = Arc::clone(&t);
            std::thread::spawn(move || {
                for seq in 1..=N {
                    t.begin(seq, 1_000_000 + seq * 2670);
                    t.stamp(seq, Stage::Encode, 1_000_000 + seq * 2670 + 100);
                    t.stamp(seq, Stage::Transmit, 1_000_000 + seq * 2670 + 200);
                    std::thread::yield_now();
                }
            })
        };
        let reader = {
            let t = Arc::clone(&t);
            std::thread::spawn(move || {
                let mut agg = Aggregator::new();
                let mut cursor = u64::MAX;
                let mut seen = 0;
                for _ in 0..200 {
                    seen += agg.drain(&t, &mut cursor);
                    std::thread::yield_now();
                }
                (agg, seen)
            })
        };
        writer.join().unwrap();
        let (agg, _) = reader.join().unwrap();

        // No assertion on how many were caught — that is a scheduling question.
        // The invariant is that nothing torn or impossible was recorded.
        if let Some(st) = agg.leg(Leg::ALL[1]) {
            assert_eq!(st.negatives, 0, "a torn read would show as a negative leg");
            assert!((st.mean_ms - 0.1).abs() < 0.001);
        }
    }

    /// The CSV is the only thing that joins the sender's half of the chain to the
    /// receiver's, because the two live in different processes and the wire header has
    /// no room to carry stamps across. So it has to survive a round trip through the
    /// same parser `latency-probe report` uses: dump, re-read, and get the same legs.
    ///
    /// This re-implements the probe's parse rather than calling it — `latency-probe` is
    /// a binary crate and cannot be depended on — so the shape of a row is asserted
    /// here in the crate that produces it. If the two ever diverge this test is what
    /// says which side moved.
    #[test]
    fn stamp_csv_survives_a_round_trip() {
        let t = LatencyTrace::new(64);
        t.arm(true);
        let legs = [9_000, 2_100, 1_300, 700, 150, 18_000, 400];
        run_packet(&t, 11, 4_000_000, legs);
        run_packet(&t, 12, 4_005_000, legs);

        let before = t.snapshot();
        let csv = stamps_csv(&before);
        assert!(
            csv.starts_with("seq,stage,us\n"),
            "the header row is the probe's"
        );

        let replay = LatencyTrace::new(64);
        replay.arm(true);
        let mut rows = 0usize;
        for line in csv.lines().skip(1) {
            let mut f = line.split(',');
            let seq: u64 = f.next().unwrap().parse().unwrap();
            let name = f.next().unwrap();
            let us: u64 = f.next().unwrap().parse().unwrap();
            let stage = Stage::ALL.into_iter().find(|s| s.name() == name).unwrap();
            if stage == Stage::Capture {
                replay.begin(seq, us);
            } else {
                replay.stamp(seq, stage, us);
            }
            rows += 1;
        }
        // Seven legs plus the capture stamp, twice.
        assert_eq!(rows, (LEG_COUNT + 1) * 2);

        let after = replay.snapshot();
        assert_eq!(after.len(), before.len());
        for (a, b) in after.iter().zip(&before) {
            assert_eq!(a.seq, b.seq);
            assert_eq!(a.at_us, b.at_us, "a stamp changed value across the dump");
        }

        // And the aggregate the probe would print is the same one the live report would.
        let mut live = Aggregator::new();
        live.extend(&before);
        let mut offline = Aggregator::new();
        offline.extend(&after);
        assert_eq!(live.to_json(), offline.to_json());
    }

    /// A packet that died mid-pipeline must come back from the CSV still dead. Padding
    /// its missing cells with zeroes would turn "never rendered" into "rendered at the
    /// epoch", which reads as a 4000-second leg rather than as the loss it is.
    #[test]
    fn stamp_csv_omits_unstamped_stages() {
        let t = LatencyTrace::new(64);
        t.arm(true);
        t.begin(3, 1_000_000);
        t.stamp(3, Stage::Encode, 1_001_000);
        // A render-less record is withheld until it is old enough to be declared lost,
        // which for a 64-slot ring is 16 newer packets. These are the newer packets.
        for seq in 4..=24 {
            t.begin(seq, 1_000_000 + seq * 1_000);
        }

        let csv = stamps_csv(&t.snapshot());
        let rows: Vec<&str> = csv.lines().filter(|l| l.starts_with("3,")).collect();
        assert_eq!(rows, vec!["3,capture,1000000", "3,encode,1001000"]);
        assert!(
            !csv.contains("render"),
            "a stage nothing stamped was written anyway"
        );
        assert!(
            !csv.contains(",0\n"),
            "an unstamped cell was written as zero"
        );
    }
}
