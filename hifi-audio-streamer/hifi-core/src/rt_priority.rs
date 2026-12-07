//! Real-time scheduling for the thread that actually carries the audio.
//!
//! Every one of the four sites this module replaced raised the priority of the
//! wrong thread. The pattern was always the same shape:
//!
//! ```text
//! std::thread::spawn(move || {
//!     SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
//!     let stream = device.build_input_stream(&config, move |data, _| { … })?;
//!     stream.play()?;
//!     while running { thread::sleep(Duration::from_millis(100)); }
//! });
//! ```
//!
//! The thread that got `TIME_CRITICAL` is the one that then spends its entire
//! life asleep in 100 ms increments. The closure runs on a thread cpal creates
//! internally for the stream, which inherits nothing from the thread that built
//! it — so the code path that has a hard deadline measured in microseconds ran at
//! whatever priority the driver happened to give it, while a supervisor loop that
//! wakes ten times a second ran above every other thread on the machine. The
//! elevation has to happen *inside* the callback, on first entry, which is the
//! only place with a handle on the right thread. [`RtPromoter`] is that.
//!
//! The priorities themselves were wrong too, in opposite directions, and
//! [`desired_fifo_priority`] documents why.
//!
//! Nothing here is required for correctness: every call site works, more
//! jitterily, if all of it fails, which it will whenever the process lacks the
//! privilege to ask. Failure is reported, never fatal.

/// Which of the two latency-critical roles a thread is being promoted for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadRole {
    /// A driver callback with a hard deadline: miss it and the buffer underruns,
    /// which is audible as a click on every occurrence.
    Audio,
    /// A socket thread whose `recv_from` must be serviced before the kernel's
    /// receive buffer overflows. A missed wake-up costs a dropped packet, which
    /// the jitter buffer and FEC can usually hide, so it sits one step below
    /// [`ThreadRole::Audio`] — the audio thread must never wait on this one.
    Network,
}

/// What [`promote_current_thread`] actually managed to do.
///
/// Worth logging: the difference between `Mmcss` and `Unchanged` is the
/// difference between a stream that survives a background compile and one that
/// clicks through it, and it is not otherwise observable from inside the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Promotion {
    /// Windows: the thread joined an MMCSS task class, which is what WASAPI
    /// itself uses and is strictly better than a static priority — the scheduler
    /// guarantees the class a share of each period rather than merely preferring
    /// it.
    Mmcss,
    /// Windows: MMCSS refused (the service is disabled, or the task class is
    /// full), so the thread's static priority was raised instead.
    TimeCritical,
    /// POSIX: `SCHED_FIFO` at the contained priority.
    Fifo(i32),
    /// POSIX: `SCHED_FIFO` was refused — no `CAP_SYS_NICE`, and
    /// `RLIMIT_RTPRIO` is 0 on a stock desktop — so the thread's nice value was
    /// lowered instead. Still `SCHED_OTHER`, so still preemptible by anything,
    /// but it at least wins ties.
    Niced(i32),
    /// Nothing worked. The thread runs at whatever priority it was given.
    Unchanged,
}

/// The `SCHED_FIFO` priority to ask for, given the range this kernel offers.
///
/// A single absolute number cannot be right for both POSIX platforms this
/// project builds for, and the code being replaced proved it by getting both
/// wrong:
///
/// * Darwin's `SCHED_FIFO` range is `15..=47`. The old macOS branch asked for
///   **63**, which is above the maximum, so `pthread_setschedparam` returned
///   `EINVAL` and the macOS build had no real-time priority at all. The return
///   value was discarded, so nothing said so.
/// * Linux's range is `1..=99`. The old Linux branch asked for **99**, the
///   maximum, which places an audio callback above the kernel's own migration,
///   watchdog and RCU threads. `sched_rt_runtime_us` keeps that from wedging a
///   machine outright, but a thread that high has no business being there and
///   will preempt the very kernel work that services its own socket.
///
/// Asking for a fixed step above the *minimum* is right on both: 11 of `1..=99`
/// on Linux, in the neighbourhood JACK has defaulted to for twenty years, and 25
/// of `15..=47` on Darwin. Both sit above every `SCHED_OTHER` thread in the
/// system — which is the entire point — and below anything else that had to ask
/// for real-time scheduling on purpose.
#[must_use]
pub fn desired_fifo_priority(role: ThreadRole, min: i32, max: i32) -> i32 {
    if max <= min {
        // A kernel with a degenerate range has nothing to choose from, and
        // `clamp` panics on an inverted one.
        return min;
    }
    let step = match role {
        ThreadRole::Audio => 10,
        ThreadRole::Network => 8,
    };
    min.saturating_add(step).clamp(min, max)
}

/// The nice value to fall back to when `SCHED_FIFO` is refused.
///
/// `-10` is as far as a process can usually go without privileges it also does
/// not have, and unlike `SCHED_FIFO` it cannot be refused for want of a
/// capability once the resource limit allows it at all.
///
/// Public, and not `cfg(unix)`, because the ordering between the two roles is a
/// property worth asserting on every platform even where only one of them can
/// act on it.
#[must_use]
pub const fn desired_nice(role: ThreadRole) -> i32 {
    match role {
        ThreadRole::Audio => -10,
        ThreadRole::Network => -8,
    }
}

/// Raise the calling thread's scheduling priority for `role`.
///
/// Call this **from the thread that will do the work**, not from the thread that
/// created it: neither Windows nor POSIX propagates any of this to threads
/// created later by a library, and a cpal stream's callback thread is created by
/// cpal.
///
/// Safe to call more than once; each call re-applies the same request. Prefer
/// [`RtPromoter`] inside a callback, which reduces the steady-state cost to one
/// `bool` test.
#[must_use]
pub fn promote_current_thread(role: ThreadRole) -> Promotion {
    #[cfg(windows)]
    {
        promote_windows(role)
    }
    #[cfg(all(unix, not(windows)))]
    {
        promote_posix(role)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = role;
        Promotion::Unchanged
    }
}

#[cfg(windows)]
fn promote_windows(role: ThreadRole) -> Promotion {
    use windows_sys::Win32::System::Threading::{
        AVRT_PRIORITY_CRITICAL, AVRT_PRIORITY_HIGH, AvSetMmThreadCharacteristicsW,
        AvSetMmThreadPriority, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
    };

    // "Pro Audio" is the lowest-latency MMCSS task class and the one WASAPI's own
    // engine threads join. UTF-16, NUL-terminated, as a `PCWSTR` must be.
    const PRO_AUDIO: &[u16] = &[
        b'P' as u16,
        b'r' as u16,
        b'o' as u16,
        b' ' as u16,
        b'A' as u16,
        b'u' as u16,
        b'd' as u16,
        b'i' as u16,
        b'o' as u16,
        0,
    ];

    let mut task_index: u32 = 0;
    // SAFETY: `PRO_AUDIO` is a NUL-terminated UTF-16 literal that outlives the
    // call, and `task_index` is a live `u32`.
    let avrt = unsafe { AvSetMmThreadCharacteristicsW(PRO_AUDIO.as_ptr(), &raw mut task_index) };
    if !avrt.is_null() {
        let priority = match role {
            ThreadRole::Audio => AVRT_PRIORITY_CRITICAL,
            ThreadRole::Network => AVRT_PRIORITY_HIGH,
        };
        // SAFETY: `avrt` is the non-null handle just returned for this thread.
        unsafe { AvSetMmThreadPriority(avrt, priority) };
        // The handle is deliberately never passed to
        // `AvRevertMmThreadCharacteristics`. These threads live exactly as long
        // as the stream they serve and are not reused for anything else, and
        // thread exit releases the registration; holding the handle in order to
        // revert it would mean threading it back out through a cpal callback
        // that has no teardown hook to revert it from.
        return Promotion::Mmcss;
    }

    // SAFETY: pseudo-handle for the current thread; no lifetime to manage.
    let raised = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    if raised == 0 {
        Promotion::Unchanged
    } else {
        Promotion::TimeCritical
    }
}

#[cfg(all(unix, not(windows)))]
fn promote_posix(role: ThreadRole) -> Promotion {
    // SAFETY: every call below is a plain libc scheduling call on the current
    // thread, `param` is fully initialized before use, and no pointer outlives
    // the call it is passed to.
    unsafe {
        let min = libc::sched_get_priority_min(libc::SCHED_FIFO);
        let max = libc::sched_get_priority_max(libc::SCHED_FIFO);
        if min >= 0 && max >= 0 {
            let priority = desired_fifo_priority(role, min, max);
            let mut param: libc::sched_param = std::mem::zeroed();
            param.sched_priority = priority;
            // `&raw const`, not `&`: an implicit reference-to-pointer coercion at an
            // FFI boundary is exactly the place a stacked-borrows mistake hides.
            if libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &raw const param)
                == 0
            {
                return Promotion::Fifo(priority);
            }
        }

        // `SCHED_FIFO` needs `CAP_SYS_NICE` or a non-zero `RLIMIT_RTPRIO`,
        // neither of which a stock desktop process has, so this branch is the
        // common one rather than the exceptional one. On Linux `PRIO_PROCESS`
        // with `who == 0` is per-*thread*, which is what is wanted here; on
        // Darwin it is per-process, which is a coarser but still useful effect.
        let nice = desired_nice(role);
        if libc::setpriority(libc::PRIO_PROCESS, 0, nice) == 0 {
            return Promotion::Niced(nice);
        }
    }
    Promotion::Unchanged
}

/// A one-shot real-time promotion, for use from inside an audio callback.
///
/// The promotion has to happen on the callback thread, and the callback thread
/// is entered once per buffer — around 375 times a second at 128 frames and
/// 48 kHz. Capturing this in the closure reduces every call after the first to a
/// `bool` test:
///
/// ```
/// use hifi_core::rt_priority::{RtPromoter, ThreadRole};
/// let mut promoter = RtPromoter::new(ThreadRole::Audio);
/// // inside the callback:
/// if let Some(outcome) = promoter.ensure() {
///     // Runs exactly once, on the first buffer, before the stream is in steady
///     // state — the one moment where logging from the audio thread is defensible.
///     log::info!("audio thread promoted: {outcome:?}");
/// }
/// assert!(promoter.ensure().is_none());
/// ```
///
/// A rebuilt stream gets a freshly constructed closure and therefore a fresh
/// promoter, which is what makes a plain `bool` sufficient: the latch cannot
/// outlive the thread it describes.
#[derive(Debug)]
pub struct RtPromoter {
    role: ThreadRole,
    done: bool,
}

impl RtPromoter {
    /// A promoter that has not yet promoted anything.
    #[must_use]
    pub const fn new(role: ThreadRole) -> Self {
        Self { role, done: false }
    }

    /// Promote the calling thread if this is the first call.
    ///
    /// Returns the outcome on the call that performed the promotion and `None`
    /// on every call after it, so a caller can log once without keeping its own
    /// flag.
    #[inline]
    pub fn ensure(&mut self) -> Option<Promotion> {
        if self.done {
            return None;
        }
        self.done = true;
        Some(promote_current_thread(self.role))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::{
        Promotion, RtPromoter, ThreadRole, desired_fifo_priority, desired_nice,
        promote_current_thread,
    };

    /// Linux's advertised range. The old code's 99 is what this replaces.
    #[test]
    fn linux_range_lands_near_jacks_default() {
        assert_eq!(desired_fifo_priority(ThreadRole::Audio, 1, 99), 11);
        assert_eq!(desired_fifo_priority(ThreadRole::Network, 1, 99), 9);
    }

    /// Darwin's advertised range. The old code's 63 is above `max` here, which
    /// is why the macOS branch never took effect: 63 > 47, `EINVAL`, and the
    /// return value was discarded.
    #[test]
    fn darwin_range_stays_inside_it() {
        let audio = desired_fifo_priority(ThreadRole::Audio, 15, 47);
        assert_eq!(audio, 25);
        assert!((15..=47).contains(&audio));
        // Clamping is what guarantees it, so check the clamp on the old value too.
        assert_eq!(desired_fifo_priority(ThreadRole::Audio, 15, 20), 20);
    }

    #[test]
    fn network_never_outranks_audio() {
        for (min, max) in [(1, 99), (15, 47), (0, 32), (1, 2)] {
            assert!(
                desired_fifo_priority(ThreadRole::Network, min, max)
                    <= desired_fifo_priority(ThreadRole::Audio, min, max),
                "min={min} max={max}"
            );
            assert!(desired_nice(ThreadRole::Network) >= desired_nice(ThreadRole::Audio));
        }
    }

    /// A kernel that offers one priority, or an inverted range from a failed
    /// query, must not panic in `clamp`.
    #[test]
    fn degenerate_ranges_are_survivable() {
        assert_eq!(desired_fifo_priority(ThreadRole::Audio, 7, 7), 7);
        assert_eq!(desired_fifo_priority(ThreadRole::Audio, 7, 3), 7);
        assert_eq!(
            desired_fifo_priority(ThreadRole::Audio, i32::MAX, i32::MAX),
            i32::MAX
        );
    }

    #[test]
    fn promoter_promotes_exactly_once() {
        let mut promoter = RtPromoter::new(ThreadRole::Audio);
        assert!(promoter.ensure().is_some());
        for _ in 0..1000 {
            assert!(promoter.ensure().is_none());
        }
    }

    /// The promotion itself, on a thread that is thrown away afterwards so a
    /// successful `SCHED_FIFO` cannot leave the test harness running real-time.
    /// Whether it succeeds depends on privileges this test does not require, so
    /// the assertion is on the *consistency* of what it reports.
    #[test]
    fn promotion_reports_what_it_did() {
        for role in [ThreadRole::Audio, ThreadRole::Network] {
            let outcome = std::thread::spawn(move || promote_current_thread(role))
                .join()
                .expect("promotion must not panic");

            match outcome {
                Promotion::Fifo(p) => assert!(p >= 0, "negative SCHED_FIFO priority {p}"),
                Promotion::Niced(n) => assert!(n < 0, "nice fallback must lower the value"),
                Promotion::Mmcss | Promotion::TimeCritical | Promotion::Unchanged => {}
            }

            // Whatever happened, it must be reported as one of the outcomes the
            // platform can actually produce.
            if cfg!(windows) {
                assert!(matches!(
                    outcome,
                    Promotion::Mmcss | Promotion::TimeCritical | Promotion::Unchanged
                ));
            } else if cfg!(unix) {
                assert!(matches!(
                    outcome,
                    Promotion::Fifo(_) | Promotion::Niced(_) | Promotion::Unchanged
                ));
            }
        }
    }

    /// On Windows the promotion is observable: `TIME_CRITICAL` is a static
    /// priority the API will read back. MMCSS manages priority itself and is
    /// deliberately not asserted on.
    #[cfg(windows)]
    #[test]
    fn windows_static_priority_is_actually_raised() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};

        let (outcome, priority) = std::thread::spawn(|| {
            let outcome = promote_current_thread(ThreadRole::Audio);
            // SAFETY: pseudo-handle for the current thread.
            let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
            (outcome, priority)
        })
        .join()
        .expect("promotion must not panic");

        if outcome == Promotion::TimeCritical {
            assert_eq!(priority, 15, "THREAD_PRIORITY_TIME_CRITICAL");
        }
    }
}
