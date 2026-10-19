//! Why the audio callback was late — as opposed to how late it was.
//!
//! A3. The hardware run in `LATENCY_BASELINE.md` measured `dequeue → render` at
//! 0.57 ms p50, 4.7 ms p99, and **412 ms max**. Three orders of magnitude over the
//! median, on a leg whose entire job is a DSP pass and a copy. The `bench` worst case
//! for that same work is 119 µs, so the 412 ms is not compute: 412 ms is roughly fifty
//! Oboe callbacks' worth of time, which says the callback *did not run*, not that it
//! ran slowly. The stamps alone cannot tell those two apart, because they only record
//! when a stage happened, never why the gap before it was there.
//!
//! This module records the four quantities that do tell them apart, all from inside the
//! callback, all with no allocation and no lock:
//!
//! * **span** — time from callback entry to callback exit. Big span = the callback ran
//!   and was slow. This is the case a profiler can chase.
//! * **gap** — time from the previous callback's exit to this one's entry. Big gap = the
//!   callback was not scheduled. This is the case no amount of Rust optimisation fixes,
//!   and where `PerformanceMode::LowLatency` plus exclusive sharing mode is the only
//!   lever.
//! * **cpu** — which core the callback is executing on, and how many times that has
//!   changed. Android moves audio threads between a big and a little core; a migration
//!   costs a cold cache and, on some governors, a frequency ramp.
//! * **rebuilds** — whether one of the three expensive parameter setters (the sinc-table
//!   rebuild, the FIR tap rebuild, the ASRC mode change) fired in this callback. If the
//!   worst span always coincides with a rebuild, the answer is to move the rebuild off
//!   the thread; if it never does, the setters are innocent and the cause is elsewhere.
//!
//! Correlating the worst span and the worst gap with the CPU id and the rebuild flag is
//! the whole diagnosis. Which of the four is large decides which fix is even applicable,
//! and the plan's own A3 entry says the difficulty is "unknown until diagnosed" — this is
//! how it stops being unknown.
//!
//! Cost when disarmed: one relaxed load. Cost when armed: two clock reads and a handful
//! of relaxed stores per callback, against a callback period of 5333 µs. Like
//! [`crate::trace`], this ships rather than hiding behind a feature flag, because a
//! diagnostic that has to be compiled in specially is a diagnostic that is not available
//! when the field report arrives.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// The CPU this thread is currently running on, or `None` where the platform has no
/// such notion.
///
/// Android and Linux answer through `sched_getcpu`, which is a vDSO read rather than a
/// syscall — tens of nanoseconds, safe from a real-time callback. Everything else
/// returns `None` rather than a fabricated zero, so a host that cannot answer is
/// distinguishable from one that answered "core 0".
#[must_use]
pub fn current_cpu() -> Option<u32> {
    #[cfg(all(target_os = "linux", not(target_env = "musl")))]
    {
        // SAFETY: `sched_getcpu` takes no arguments, writes no memory the caller owns,
        // and returns -1 on failure. There is no invariant to uphold.
        let cpu = unsafe { libc::sched_getcpu() };
        return u32::try_from(cpu).ok();
    }
    #[cfg(all(target_os = "android", not(target_env = "musl")))]
    {
        // SAFETY: as above.
        let cpu = unsafe { libc::sched_getcpu() };
        return u32::try_from(cpu).ok();
    }
    #[allow(
        unreachable_code,
        reason = "the cfg arms above return on the platforms that can answer"
    )]
    None
}

/// Sentinel for "no CPU id available". `u32::MAX` rather than 0, because 0 is a real
/// core and reporting an unknown as core 0 would invent a migration pattern.
pub const CPU_UNKNOWN: u32 = u32::MAX;

/// Per-callback execution context for the audio thread.
///
/// One instance per output stream, shared by `Arc` with whatever reads it out. Every
/// field is a relaxed atomic: the writer is a single real-time thread and the readers
/// only ever want a recent value, so there is nothing to synchronise and no reason to
/// pay for a fence.
#[derive(Debug)]
pub struct RenderDiag {
    armed: AtomicBool,
    /// Wall-clock microseconds at which the previous callback returned. `0` before the
    /// first one, which is why the first callback contributes no gap — there is nothing
    /// for it to be a gap from, and counting it would put the stream's start-up time in
    /// the same statistic as a mid-stream stall.
    last_exit_us: AtomicU64,
    /// Callbacks observed while armed.
    callbacks: AtomicU64,
    /// Sum of spans, microseconds, for a mean. `u64` overflows after ~584,000 years of
    /// callbacks; the mean is computed by the reader so nothing here has to divide.
    span_sum_us: AtomicU64,
    /// Longest single callback, microseconds — "it ran and was slow".
    worst_span_us: AtomicU64,
    /// Longest interval between callbacks, microseconds — "it did not run".
    worst_gap_us: AtomicU64,
    /// CPU the worst span was observed on, and the CPU the worst gap ended on. Kept
    /// separately because they answer different questions: the first asks whether one
    /// core is slow, the second whether the thread had just been moved.
    worst_span_cpu: AtomicU32,
    worst_gap_cpu: AtomicU32,
    /// Most recently observed CPU, and the number of times it changed between
    /// consecutive callbacks. A migration rate of a few per second is normal on
    /// Android; a migration in the same callback as the worst gap is a lead.
    last_cpu: AtomicU32,
    migrations: AtomicU64,
    /// Callbacks in which an expensive parameter rebuild ran, and the worst span among
    /// exactly those. If `worst_span_us` and `worst_rebuild_span_us` are equal, the
    /// rebuild is the stall; if `worst_rebuild_span_us` is far smaller, it is not.
    rebuild_callbacks: AtomicU64,
    worst_rebuild_span_us: AtomicU64,
    /// Callbacks whose gap exceeded ten periods. A count rather than a threshold test,
    /// so a single 412 ms outlier is distinguishable from a stream that stalls
    /// routinely — the former is a bug to find, the latter is a device that cannot
    /// sustain the buffer size.
    severe_gaps: AtomicU64,
}

impl Default for RenderDiag {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderDiag {
    /// A gap longer than this many callback periods is counted as severe. Ten periods
    /// is ~53 ms at 256 frames and 48 kHz — far past any plausible scheduling jitter
    /// and unambiguously audible as a dropout.
    pub const SEVERE_GAP_PERIODS: u64 = 10;

    #[must_use]
    pub const fn new() -> Self {
        Self {
            armed: AtomicBool::new(false),
            last_exit_us: AtomicU64::new(0),
            callbacks: AtomicU64::new(0),
            span_sum_us: AtomicU64::new(0),
            worst_span_us: AtomicU64::new(0),
            worst_gap_us: AtomicU64::new(0),
            worst_span_cpu: AtomicU32::new(CPU_UNKNOWN),
            worst_gap_cpu: AtomicU32::new(CPU_UNKNOWN),
            last_cpu: AtomicU32::new(CPU_UNKNOWN),
            migrations: AtomicU64::new(0),
            rebuild_callbacks: AtomicU64::new(0),
            worst_rebuild_span_us: AtomicU64::new(0),
            severe_gaps: AtomicU64::new(0),
        }
    }

    pub fn arm(&self, on: bool) {
        if on {
            self.reset();
        }
        self.armed.store(on, Ordering::Relaxed);
    }

    #[must_use]
    #[inline]
    pub fn is_armed(&self) -> bool {
        self.armed.load(Ordering::Relaxed)
    }

    /// Clear every statistic. Called by `arm(true)` so that two runs cannot be
    /// silently averaged together — the worst case of a previous session is exactly the
    /// number a reader would otherwise misattribute.
    pub fn reset(&self) {
        self.last_exit_us.store(0, Ordering::Relaxed);
        self.callbacks.store(0, Ordering::Relaxed);
        self.span_sum_us.store(0, Ordering::Relaxed);
        self.worst_span_us.store(0, Ordering::Relaxed);
        self.worst_gap_us.store(0, Ordering::Relaxed);
        self.worst_span_cpu.store(CPU_UNKNOWN, Ordering::Relaxed);
        self.worst_gap_cpu.store(CPU_UNKNOWN, Ordering::Relaxed);
        self.last_cpu.store(CPU_UNKNOWN, Ordering::Relaxed);
        self.migrations.store(0, Ordering::Relaxed);
        self.rebuild_callbacks.store(0, Ordering::Relaxed);
        self.worst_rebuild_span_us.store(0, Ordering::Relaxed);
        self.severe_gaps.store(0, Ordering::Relaxed);
    }

    /// Open a callback. Returns the guard-less token the matching [`Self::exit`] needs.
    ///
    /// Deliberately not an RAII guard: the callback body returns a
    /// `DataCallbackResult` through several early paths, and a guard would make the
    /// exit stamp depend on where the borrow checker chose to drop it. An explicit pair
    /// is one line more and says exactly when the span ended.
    #[inline]
    pub fn enter(&self, now_us: u64, period_us: u64) -> u64 {
        if !self.is_armed() {
            return 0;
        }

        let cpu = current_cpu().unwrap_or(CPU_UNKNOWN);
        let previous_cpu = self.last_cpu.swap(cpu, Ordering::Relaxed);
        if previous_cpu != CPU_UNKNOWN && previous_cpu != cpu {
            self.migrations.fetch_add(1, Ordering::Relaxed);
        }

        let last_exit = self.last_exit_us.load(Ordering::Relaxed);
        if last_exit != 0 && now_us > last_exit {
            let gap = now_us - last_exit;
            if gap > self.worst_gap_us.load(Ordering::Relaxed) {
                self.worst_gap_us.store(gap, Ordering::Relaxed);
                self.worst_gap_cpu.store(cpu, Ordering::Relaxed);
            }
            if period_us > 0 && gap > period_us * Self::SEVERE_GAP_PERIODS {
                self.severe_gaps.fetch_add(1, Ordering::Relaxed);
            }
        }

        // `max(1)` so the token is distinguishable from the disarmed sentinel. One
        // microsecond of error on a span measured in hundreds is not worth a second
        // field.
        now_us.max(1)
    }

    /// Close a callback. `entry` is whatever [`Self::enter`] returned; `rebuilt` says
    /// whether an expensive parameter rebuild ran inside this callback.
    #[inline]
    pub fn exit(&self, entry: u64, now_us: u64, rebuilt: bool) {
        if entry == 0 || !self.is_armed() {
            return;
        }
        let span = now_us.saturating_sub(entry);
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        self.span_sum_us.fetch_add(span, Ordering::Relaxed);
        self.last_exit_us.store(now_us, Ordering::Relaxed);

        if span > self.worst_span_us.load(Ordering::Relaxed) {
            self.worst_span_us.store(span, Ordering::Relaxed);
            self.worst_span_cpu
                .store(self.last_cpu.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        if rebuilt {
            self.rebuild_callbacks.fetch_add(1, Ordering::Relaxed);
            if span > self.worst_rebuild_span_us.load(Ordering::Relaxed) {
                self.worst_rebuild_span_us.store(span, Ordering::Relaxed);
            }
        }
    }

    /// Read the statistics out. Allocation-free and consistent enough for a report: the
    /// fields are read independently, so a snapshot taken mid-callback can mix one
    /// callback's span with the next one's CPU. That is acceptable for a diagnostic and
    /// is the price of not locking the audio thread.
    #[must_use]
    pub fn snapshot(&self) -> RenderDiagSnapshot {
        let callbacks = self.callbacks.load(Ordering::Relaxed);
        RenderDiagSnapshot {
            callbacks,
            mean_span_us: if callbacks == 0 {
                0.0
            } else {
                self.span_sum_us.load(Ordering::Relaxed) as f64 / callbacks as f64
            },
            worst_span_us: self.worst_span_us.load(Ordering::Relaxed),
            worst_span_cpu: self.worst_span_cpu.load(Ordering::Relaxed),
            worst_gap_us: self.worst_gap_us.load(Ordering::Relaxed),
            worst_gap_cpu: self.worst_gap_cpu.load(Ordering::Relaxed),
            severe_gaps: self.severe_gaps.load(Ordering::Relaxed),
            last_cpu: self.last_cpu.load(Ordering::Relaxed),
            migrations: self.migrations.load(Ordering::Relaxed),
            rebuild_callbacks: self.rebuild_callbacks.load(Ordering::Relaxed),
            worst_rebuild_span_us: self.worst_rebuild_span_us.load(Ordering::Relaxed),
        }
    }
}

/// A read-out of [`RenderDiag`].
///
/// `Eq` is deliberately absent: `mean_span_us` is an `f64` and `f64` has no total order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderDiagSnapshot {
    pub callbacks: u64,
    /// Mean callback span, microseconds. Against a 5333 µs period this is the useful
    /// load figure; the field run's 25 µs mean is 0.5% of it.
    pub mean_span_us: f64,
    pub worst_span_us: u64,
    pub worst_span_cpu: u32,
    pub worst_gap_us: u64,
    pub worst_gap_cpu: u32,
    pub severe_gaps: u64,
    pub last_cpu: u32,
    pub migrations: u64,
    pub rebuild_callbacks: u64,
    pub worst_rebuild_span_us: u64,
}

/// The decision rule, kept with the snapshot because the numbers are only useful once
/// someone has decided what they mean.
impl RenderDiagSnapshot {
    /// Which of the two mechanisms dominates, as a sentence rather than a table.
    ///
    /// This exists because the numbers are only useful once someone has decided what
    /// they mean, and the decision rule is short enough to write down: a span that
    /// dwarfs the gap is compute, a gap that dwarfs the span is scheduling, and a worst
    /// span that equals the worst rebuild span is the parameter setters.
    #[must_use]
    pub fn verdict(&self) -> &'static str {
        if self.callbacks == 0 {
            return "no callbacks observed";
        }
        if self.worst_gap_us > self.worst_span_us.saturating_mul(4) {
            return "scheduling: the callback was not run, not run slowly — an OS/governor \
                    floor, mitigable only by PerformanceMode/exclusive sharing";
        }
        if self.worst_rebuild_span_us > 0
            && self.worst_rebuild_span_us.saturating_mul(2) > self.worst_span_us
        {
            return "parameter rebuild: the worst callback was one that rebuilt a filter \
                    table — move the rebuild off the audio thread";
        }
        "compute: the callback ran long without a rebuild — profile the DSP chain"
    }

    /// One line, for a periodic log. Kept to a single line because the consumer is
    /// `adb logcat`, where a multi-line record interleaves with every other tag.
    #[must_use]
    pub fn report_line(&self) -> String {
        format!(
            "render: {} cb, span {:.0}/{} µs mean/max (cpu {}), gap max {} µs (cpu {}), \
             {} severe, {} migrations, {} rebuild cb (worst {} µs) — {}",
            self.callbacks,
            self.mean_span_us,
            self.worst_span_us,
            Self::cpu(self.worst_span_cpu),
            self.worst_gap_us,
            Self::cpu(self.worst_gap_cpu),
            self.severe_gaps,
            self.migrations,
            self.rebuild_callbacks,
            self.worst_rebuild_span_us,
            self.verdict()
        )
    }

    /// The same figures as an aligned block, for the report table and a text view.
    #[must_use]
    pub fn to_table(&self) -> String {
        format!(
            "\n--- audio callback (A3/M5) ---\n\
             callbacks         {}\n\
             span mean         {:.1} µs\n\
             span max          {} µs (cpu {})\n\
             gap max           {} µs (cpu {})\n\
             severe gaps       {}  (> {}x period)\n\
             cpu migrations    {}  (now on cpu {})\n\
             rebuild callbacks {}  (worst span {} µs)\n\
             verdict           {}\n",
            self.callbacks,
            self.mean_span_us,
            self.worst_span_us,
            Self::cpu(self.worst_span_cpu),
            self.worst_gap_us,
            Self::cpu(self.worst_gap_cpu),
            self.severe_gaps,
            RenderDiag::SEVERE_GAP_PERIODS,
            self.migrations,
            Self::cpu(self.last_cpu),
            self.rebuild_callbacks,
            self.worst_rebuild_span_us,
            self.verdict()
        )
    }

    /// Render a CPU id, or `?` for the unknown sentinel — never `4294967295`, and never
    /// a silent `0`, which would read as a real core.
    fn cpu(id: u32) -> String {
        if id == CPU_UNKNOWN {
            String::from("?")
        } else {
            format!("{id}")
        }
    }
}

/// The process-wide render diagnostic.
///
/// A global for the same reason [`crate::trace::global`] is one: the writer is the
/// single audio callback and the reader is a JNI/FFI call that has no handle on the
/// engine's internals, so threading an `Arc` from the constructor to both would mean
/// changing every construction site to publish something neither of them owns. There is
/// one output stream per process in every one of this project's receivers.
#[must_use]
pub fn global() -> &'static RenderDiag {
    static DIAG: std::sync::OnceLock<RenderDiag> = std::sync::OnceLock::new();
    DIAG.get_or_init(RenderDiag::new)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::{CPU_UNKNOWN, RenderDiag};

    /// Disarmed, `enter` returns the sentinel and `exit` is a no-op, so nothing can be
    /// recorded by accident and the cost is one relaxed load.
    #[test]
    fn disarmed_records_nothing() {
        let d = RenderDiag::new();
        let t = d.enter(1_000, 5_333);
        assert_eq!(t, 0);
        d.exit(t, 9_999, true);
        assert_eq!(d.snapshot().callbacks, 0);
    }

    /// The first callback contributes a span but no gap: there is no previous exit for
    /// it to be a gap from, and counting stream start-up as a stall would put a number
    /// in the statistic that no fix could ever remove.
    #[test]
    fn the_first_callback_has_no_gap() {
        let d = RenderDiag::new();
        d.arm(true);
        let t = d.enter(1_000_000, 5_333);
        d.exit(t, 1_000_600, false);

        let s = d.snapshot();
        assert_eq!(s.callbacks, 1);
        assert_eq!(s.worst_span_us, 600);
        assert_eq!(s.worst_gap_us, 0, "start-up was counted as a gap");
    }

    /// The discrimination this module exists for. A 412 ms hole between callbacks and a
    /// 600 µs callback must read as scheduling, not as compute — the two are
    /// indistinguishable in the `dequeue → render` stamp alone, which is why that stamp
    /// could not explain the field measurement.
    #[test]
    fn a_missed_callback_reads_as_scheduling_not_compute() {
        let d = RenderDiag::new();
        d.arm(true);

        let t = d.enter(1_000_000, 5_333);
        d.exit(t, 1_000_600, false);
        // 412 ms later, as measured on the device.
        let t = d.enter(1_412_600, 5_333);
        d.exit(t, 1_413_200, false);

        let s = d.snapshot();
        assert_eq!(s.worst_gap_us, 412_000);
        assert_eq!(s.worst_span_us, 600);
        assert_eq!(s.severe_gaps, 1);
        assert!(
            s.verdict().starts_with("scheduling"),
            "verdict was {:?}",
            s.verdict()
        );
    }

    /// The opposite attribution: a callback that ran long *and* rebuilt a filter table
    /// must implicate the rebuild, because that one is fixable from Rust.
    #[test]
    fn a_long_rebuild_callback_reads_as_the_rebuild() {
        let d = RenderDiag::new();
        d.arm(true);

        for i in 0..20u64 {
            let base = 1_000_000 + i * 5_333;
            let t = d.enter(base, 5_333);
            d.exit(t, base + 40, false);
        }
        // On schedule, immediately after the last of those — so the only thing unusual
        // about this callback is the rebuild inside it. A gap here would out-rank the
        // rebuild in `verdict`, which is correct behaviour and would make this test
        // measure the wrong thing.
        let base = 1_000_000 + 20 * 5_333;
        let t = d.enter(base, 5_333);
        d.exit(t, base + 2_000, true);

        let s = d.snapshot();
        assert_eq!(s.rebuild_callbacks, 1);
        assert_eq!(s.worst_rebuild_span_us, 2_000);
        assert_eq!(s.worst_span_us, 2_000);
        assert!(
            s.verdict().starts_with("parameter rebuild"),
            "verdict was {:?}",
            s.verdict()
        );
    }

    /// Migrations are counted only when the platform can answer. A host that returns no
    /// CPU id must not appear to be migrating between "unknown" and "unknown".
    #[test]
    fn an_unknown_cpu_is_not_a_migration() {
        let d = RenderDiag::new();
        d.arm(true);
        for i in 0..5u64 {
            let base = 1_000_000 + i * 5_333;
            let t = d.enter(base, 5_333);
            d.exit(t, base + 50, false);
        }
        let s = d.snapshot();
        if s.last_cpu == CPU_UNKNOWN {
            assert_eq!(s.migrations, 0, "unknown CPUs were counted as migrations");
        }
    }

    /// Arming twice must not average two sessions together — the previous run's worst
    /// case is exactly the number a reader would otherwise misattribute to this one.
    #[test]
    fn rearming_clears_the_previous_session() {
        let d = RenderDiag::new();
        d.arm(true);
        let t = d.enter(1_000_000, 5_333);
        d.exit(t, 1_400_000, false);
        assert_eq!(d.snapshot().worst_span_us, 400_000);

        d.arm(true);
        let s = d.snapshot();
        assert_eq!(s.callbacks, 0);
        assert_eq!(s.worst_span_us, 0);
        assert_eq!(s.worst_gap_us, 0);
    }
}
