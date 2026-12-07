//! C6/M7 — packet-loss concealment, shared by every receiver.
//!
//! ## What this replaces
//!
//! Two different non-solutions, one per platform.
//!
//! The Android/native ring did `decay *= 0.999` on the last sample it had played and
//! returned that. That is not concealment, it is a fade to a **constant offset**: the
//! decay multiplies a *fixed* sample, so the output is a DC level asymptotically
//! approaching zero rather than a waveform. At 48 kHz, `0.999` per sample is a ~21 ms
//! time constant, so a 60 ms gap ends on roughly 5% of a held DC value — audible as a
//! click going in, a thump coming out, and nothing resembling the missing audio in
//! between. Worse, the decay lived in an `AtomicU32` on the *shared* ring, which is
//! per-consumer state stored where two consumers would race over it.
//!
//! The browser did `output.fill(0.0)`, incremented a counter, and returned. Silence, no
//! fade, so each gap is bounded by two discontinuities at full signal amplitude — the
//! worst possible case for audibility, because a step is broadband.
//!
//! ## What this does
//!
//! Burg's method, which is what JackTrip uses for the same problem. At the first starved
//! frame of a gap, fit an all-pole (AR) model of order ≤ [`MAX_ORDER`] to the last
//! [`HISTORY`] real samples of each channel, then extrapolate it forward one sample at a
//! time for as long as the gap lasts. The model captures the pitch and the formants of
//! whatever was playing, so a gap in a sustained tone is filled with that tone, and a gap
//! in noise is filled with noise of the same spectrum.
//!
//! Burg is the right estimator here rather than plain autocorrelation/Levinson because it
//! does not window the data — with only ~5 ms of history, a Hamming window throws away
//! most of what there is — and because it is guaranteed to produce a minimum-phase
//! (stable) filter, so the extrapolation cannot diverge. The output is still clamped to
//! the observed peak, because that guarantee is exact-arithmetic and this runs in `f32`.
//!
//! ## Cost, and why it is allocation-free
//!
//! The fit is O(order × history) ≈ 16k multiply-adds, paid **once per gap**, not per
//! sample. Extrapolation is O(order) = 32 multiply-adds per frame per channel. Everything
//! lives in fixed-size arrays inside the struct: this runs on the audio thread, in a
//! callback that has no allocator budget, and the measured worst case in this project is
//! already dominated by one stray allocation (`LATENCY_BASELINE.md`).
//!
//! ## Fade schedule
//!
//! Unity for the first [`HOLD_MS`], then linear to zero over the next
//! [`FADE_MS`], then silence. An AR model extrapolated indefinitely is either a decaying
//! or a marginally-stable oscillation; past ~60 ms it is no longer a plausible
//! continuation of the signal, and holding it becomes a synthetic tone the listener
//! notices more than a mute. 60 ms is also the horizon at which this technique is
//! generally reported to be inaudible, which is the claim being made and not more.

/// Maximum AR order. 32 taps at 48 kHz spans 0.67 ms, enough to resolve a fundamental
/// down to ~1.5 kHz directly and lower ones via the formant structure. Higher orders fit
/// the history's noise rather than its signal and cost O(order²) to fit.
pub const MAX_ORDER: usize = 32;

/// Real samples retained per channel. Two constraints: Burg wants several times the
/// order to be well-conditioned, and the window has to span enough periods of the
/// lowest frequency worth predicting. 512 samples is 16× [`MAX_ORDER`] and 10.7 ms at
/// 48 kHz — about five periods of a 440 Hz tone. At 256 it was two and a bit, and the
/// extrapolation visibly drifted in phase within 5 ms because the frequency estimate
/// had nothing better to work from.
pub const HISTORY: usize = 512;

/// Concealed output stays at full amplitude for this long.
pub const HOLD_MS: f32 = 10.0;

/// ...then fades linearly to silence across this long.
pub const FADE_MS: f32 = 50.0;

/// One channel's fitted model plus its extrapolation state.
#[derive(Clone)]
struct Channel {
    /// Ring of real samples, newest at `write - 1`.
    hist: [f32; HISTORY],
    /// AR coefficients `a[1..=order]`; prediction is `-Σ a[k]·x[n-k]`.
    ///
    /// `f64`, like the extrapolation window below, because the recursion feeds its own
    /// output: a fitted pole sits just inside the unit circle, and `f32` rounding in the
    /// feedback path shows up as amplitude droop and slow phase drift over the tens of
    /// milliseconds a gap can last. 32 `f64` multiply-adds per frame per channel is
    /// ~0.1% of the callback budget measured in `LATENCY_BASELINE.md`.
    coeff: [f64; MAX_ORDER + 1],
    /// Newest-first window feeding the extrapolation, updated per concealed sample.
    tail: [f64; MAX_ORDER],
}

impl Channel {
    const fn new() -> Self {
        Self {
            hist: [0.0; HISTORY],
            coeff: [0.0; MAX_ORDER + 1],
            tail: [0.0; MAX_ORDER],
        }
    }
}

/// Per-consumer concealment state.
///
/// Replaces the `&mut (f64, f64)` "last sample" scratch that the ring's `pop_stereo` used
/// to take. That parameter was already a degenerate order-0 concealer; this is the same
/// slot with a model behind it, which is why the call signature keeps the same shape
/// rather than growing a second parameter.
///
/// Deliberately owned by the *consumer*, not the ring: concealment state belongs to
/// whoever is playing out, and the previous design's `AtomicU32` on the shared ring was
/// the wrong home for it.
pub struct BurgConcealer {
    left: Channel,
    right: Channel,
    /// Next write position in the history rings.
    write: usize,
    /// Real samples observed since the last reset, saturating at [`HISTORY`].
    filled: usize,
    /// Fitted order for the current gap; 0 means "no usable model, fade the last sample".
    order: usize,
    /// True between the first concealed frame of a gap and the next real sample.
    in_gap: bool,
    /// Frames concealed in the current gap.
    gap_frames: u32,
    /// Frames of unity gain before the fade starts, and fade length, both resolved from
    /// the sample rate at gap onset.
    hold_frames: f32,
    fade_frames: f32,
    /// Largest magnitude in the history at gap onset — the clamp for predicted samples.
    peak: f32,
    /// Last real sample, for the degenerate path and for the fade's starting point.
    last: (f32, f32),
    /// Burg scratch, shared between the two channels because they are fitted in
    /// sequence. `f64` deliberately: the recursion on a *noiseless* input — a held
    /// synth tone, a test signal — is rank-deficient, and in `f32` the reflection
    /// coefficient at order 2 comes out at 1.00016 where the mathematics says it
    /// cannot exceed 1. That aborted the fit at order 1, i.e. a single pole near DC,
    /// which is a slowly-decaying constant: the exact defect this module replaces,
    /// reintroduced by arithmetic. The fit is once per gap, so the width is free.
    fwd: [f64; HISTORY],
    bwd: [f64; HISTORY],
    /// Frames elapsed / total frames in the active gap-exit raised-cosine crossfade.
    recovery_pos: u32,
    recovery_total: u32,
    /// Last output sample emitted (concealed or live), used for clickless discontinuity smoothing.
    last_out: (f64, f64),
    /// Total frames this consumer has concealed, for reporting.
    total_concealed: u64,
}

impl Default for BurgConcealer {
    fn default() -> Self {
        Self::new()
    }
}

impl BurgConcealer {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            left: Channel::new(),
            right: Channel::new(),
            write: 0,
            filled: 0,
            order: 0,
            in_gap: false,
            gap_frames: 0,
            hold_frames: 0.0,
            fade_frames: 1.0,
            peak: 0.0,
            last: (0.0, 0.0),
            fwd: [0.0; HISTORY],
            bwd: [0.0; HISTORY],
            recovery_pos: 0,
            recovery_total: 0,
            last_out: (0.0, 0.0),
            total_concealed: 0,
        }
    }

    /// Frames concealed over this consumer's lifetime.
    #[must_use]
    pub const fn total_concealed(&self) -> u64 {
        self.total_concealed
    }

    /// Frames concealed in the gap currently in progress, or 0 outside a gap.
    #[must_use]
    pub const fn current_gap_frames(&self) -> u32 {
        if self.in_gap { self.gap_frames } else { 0 }
    }

    /// Forget all history. Called on a stream rebuild or a format change, where the old
    /// samples are not a plausible continuation of the new ones.
    pub fn reset(&mut self) {
        self.write = 0;
        self.filled = 0;
        self.order = 0;
        self.in_gap = false;
        self.gap_frames = 0;
        self.peak = 0.0;
        self.last = (0.0, 0.0);
        self.recovery_pos = 0;
        self.recovery_total = 0;
        self.last_out = (0.0, 0.0);
        self.left.hist.fill(0.0);
        self.right.hist.fill(0.0);
    }

    /// Arm a short raised-cosine fade from the most recent output sample (`last_out`)
    /// into incoming live audio after a deliberate playout trim or phase snap.
    pub fn arm_soft_transition(&mut self, sample_rate: u32) {
        let frames = ((u64::from(sample_rate.max(8_000)) * 2) / 1000).clamp(16, 384) as u32;
        self.in_gap = false;
        self.gap_frames = 0;
        self.order = 0;
        let (ll, lr) = self.last_out;
        self.last = (ll as f32, lr as f32);
        self.recovery_pos = 0;
        self.recovery_total = frames;
    }

    /// Record one real (non-concealed) frame. Two stores and an index bump — this is on
    /// the per-sample path of every receiver, so it does no arithmetic beyond that.
    #[inline]
    pub fn observe(&mut self, sample: (f64, f64)) {
        let l = sample.0 as f32;
        let r = sample.1 as f32;
        self.left.hist[self.write] = l;
        self.right.hist[self.write] = r;
        self.write = (self.write + 1) % HISTORY;
        if self.filled < HISTORY {
            self.filled += 1;
        }
        self.last = (l, r);
        self.last_out = sample;
        self.in_gap = false;
        self.recovery_pos = 0;
        self.recovery_total = 0;
    }

    /// Record one real frame and crossfade cleanly out of any preceding concealment gap
    /// or phase snap (`~2 ms` raised-cosine overlap), preventing audible boundary clicks.
    /// Cold-start pre-buffering (`filled == 0`) begins playout cleanly without smearing.
    #[inline]
    pub fn observe_recovered(&mut self, sample: (f64, f64), sample_rate: u32) -> (f64, f64) {
        if self.in_gap {
            self.in_gap = false;
            if self.filled > 0 {
                self.recovery_pos = 0;
                self.recovery_total =
                    ((u64::from(sample_rate.max(8_000)) * 2) / 1000).clamp(16, 384) as u32;
            } else {
                self.recovery_pos = 0;
                self.recovery_total = 0;
            }
        }

        let out = if self.recovery_pos < self.recovery_total {
            let pred = self.next_extrapolated_frame();
            let pos = self.recovery_pos + 1;
            self.recovery_pos = pos;
            let phase = f64::from(pos) / f64::from(self.recovery_total.max(1));
            let alpha = 0.5 - 0.5 * (core::f64::consts::PI * phase).cos();
            let inv = 1.0 - alpha;
            if self.recovery_pos >= self.recovery_total {
                self.recovery_pos = 0;
                self.recovery_total = 0;
            }
            (
                pred.0 * inv + sample.0 * alpha,
                pred.1 * inv + sample.1 * alpha,
            )
        } else {
            sample
        };

        let l = sample.0 as f32;
        let r = sample.1 as f32;
        self.left.hist[self.write] = l;
        self.right.hist[self.write] = r;
        self.write = (self.write + 1) % HISTORY;
        if self.filled < HISTORY {
            self.filled += 1;
        }
        self.last = (l, r);
        self.last_out = out;
        out
    }

    #[inline]
    fn next_extrapolated_frame(&mut self) -> (f64, f64) {
        let g = self.gain();
        self.gap_frames = self.gap_frames.saturating_add(1);
        if g <= 0.0 {
            return (0.0, 0.0);
        }
        if self.order == 0 {
            return (f64::from(self.last.0 * g), f64::from(self.last.1 * g));
        }
        let peak = f64::from(self.peak);
        let gd = f64::from(g);
        let l = Self::step(&mut self.left, self.order, peak);
        let r = Self::step(&mut self.right, self.order, peak);
        (l * gd, r * gd)
    }

    /// Produce one concealed frame. Fits the model on the first call of each gap.
    ///
    /// `sample_rate` is only used to convert the fade schedule into frames; passing a
    /// wrong-but-plausible rate changes the fade length, not the pitch of the fill.
    #[inline]
    pub fn conceal(&mut self, sample_rate: u32) -> (f64, f64) {
        if !self.in_gap {
            self.recovery_pos = 0;
            self.recovery_total = 0;
            self.begin_gap(sample_rate);
        }

        let g = self.gain();
        self.gap_frames = self.gap_frames.saturating_add(1);
        self.total_concealed = self.total_concealed.saturating_add(1);

        if g <= 0.0 {
            self.last_out = (0.0, 0.0);
            return (0.0, 0.0);
        }

        if self.order == 0 {
            // Degenerate path: not enough history to fit anything (a gap in the first few
            // milliseconds of a stream). Fade the last real sample, which is what the old
            // code did for *every* gap.
            let out = (f64::from(self.last.0 * g), f64::from(self.last.1 * g));
            self.last_out = out;
            return out;
        }

        let peak = f64::from(self.peak);
        let gd = f64::from(g);
        let l = Self::step(&mut self.left, self.order, peak);
        let r = Self::step(&mut self.right, self.order, peak);
        let out = (l * gd, r * gd);
        self.last_out = out;
        out
    }

    /// Envelope for the current gap position.
    #[inline]
    fn gain(&self) -> f32 {
        let n = self.gap_frames as f32;
        if n < self.hold_frames {
            return 1.0;
        }
        let t = (n - self.hold_frames) / self.fade_frames;
        if t >= 1.0 { 0.0 } else { 1.0 - t }
    }

    fn begin_gap(&mut self, sample_rate: u32) {
        self.in_gap = true;
        self.gap_frames = 0;
        let rate = f64::from(sample_rate.clamp(8_000, 768_000)) as f32;
        self.hold_frames = HOLD_MS * rate / 1000.0;
        self.fade_frames = (FADE_MS * rate / 1000.0).max(1.0);

        // Burg needs a few times the order to be conditioned. Below 4× fall back to the
        // faded hold rather than fitting a model to noise.
        let usable = self.filled;
        self.order = if usable >= 4 * 8 {
            (usable / 4).min(MAX_ORDER)
        } else {
            0
        };
        if self.order == 0 {
            self.peak = 0.0;
            return;
        }

        // Linearise the ring oldest-first into the forward scratch, and take the peak
        // while the data is already being walked.
        let mut peak = 0.0f32;
        for i in 0..usable {
            let idx = (self.write + HISTORY - usable + i) % HISTORY;
            let v = self.left.hist[idx];
            peak = peak.max(v.abs());
            self.fwd[i] = f64::from(v);
        }
        for i in 0..usable {
            let idx = (self.write + HISTORY - usable + i) % HISTORY;
            peak = peak.max(self.right.hist[idx].abs());
        }
        // A little headroom: an AR extrapolation of a rising waveform can legitimately
        // exceed the observed peak by a fraction without being wrong.
        self.peak = peak * 1.25;

        let order = self.order;
        let write = self.write;

        // Left is already in `fwd`.
        Self::fit(
            &mut self.fwd,
            &mut self.bwd,
            usable,
            order,
            &mut self.left.coeff,
        );
        Self::seed_tail(&self.left.hist, write, order, &mut self.left.tail);

        for i in 0..usable {
            let idx = (write + HISTORY - usable + i) % HISTORY;
            self.fwd[i] = f64::from(self.right.hist[idx]);
        }
        Self::fit(
            &mut self.fwd,
            &mut self.bwd,
            usable,
            order,
            &mut self.right.coeff,
        );
        Self::seed_tail(&self.right.hist, write, order, &mut self.right.tail);
    }

    /// Newest-first copy of the last `order` real samples.
    fn seed_tail(hist: &[f32; HISTORY], write: usize, order: usize, tail: &mut [f64; MAX_ORDER]) {
        for k in 0..order {
            tail[k] = f64::from(hist[(write + HISTORY - 1 - k) % HISTORY]);
        }
    }

    /// One extrapolated sample: `x[n] = -Σ a[k]·x[n-k]`, then shift the window.
    ///
    /// The loop runs to the *requested* order even when [`Self::fit`] settled on fewer —
    /// the unused coefficients are zero, and a branch-free fixed bound is cheaper on the
    /// audio thread than carrying the fitted length around.
    #[inline]
    fn step(ch: &mut Channel, order: usize, peak: f64) -> f64 {
        let mut acc = 0.0f64;
        for k in 0..order {
            acc -= ch.coeff[k + 1] * ch.tail[k];
        }
        // Burg is minimum-phase in exact arithmetic, so this clamp should never bind.
        // It is here because a fitted pole can sit within 1e-6 of the unit circle — an
        // observed radius of 0.999999 on a held tone — and rounding in a feedback loop
        // that close to marginal can walk the amplitude up over hundreds of samples. The
        // failure mode of an unclamped feedback loop on the audio thread is a full-scale
        // squeal, so it is bounded rather than trusted.
        let out = if acc.is_finite() {
            acc.clamp(-peak, peak)
        } else {
            0.0
        };
        let mut k = order - 1;
        while k > 0 {
            ch.tail[k] = ch.tail[k - 1];
            k -= 1;
        }
        ch.tail[0] = out;
        out
    }

    /// Burg's recursion. `x[..n]` is consumed as scratch.
    ///
    /// Writes `out[0] = 1.0` and `out[1..=order]` such that the prediction of `x[i]` is
    /// `-Σ out[k]·x[i-k]`.
    fn fit(
        x: &mut [f64; HISTORY],
        b: &mut [f64; HISTORY],
        n: usize,
        order: usize,
        out: &mut [f64; MAX_ORDER + 1],
    ) {
        out.fill(0.0);
        out[0] = 1.0;
        if n < 4 || order == 0 {
            return;
        }
        // `n - m - 2` is indexed below, so the recursion cannot run past `n - 2` orders.
        // Callers already keep `order ≤ n / 4`; this is the local invariant.
        let order = order.min(n - 2);

        let mut a = [0.0f64; MAX_ORDER + 1];
        let mut prev = [0.0f64; MAX_ORDER + 1];
        a[0] = 1.0;

        b[..n].copy_from_slice(&x[..n]);

        // Denominator: twice the energy, less the two endpoints that only appear in one
        // of the forward/backward sums.
        let mut den: f64 =
            2.0 * x[..n].iter().map(|v| v * v).sum::<f64>() - x[0] * x[0] - x[n - 1] * x[n - 1];

        // Order selection, and the reason this is not simply `for m in 0..order`. On a
        // signal a low order already explains — a held tone is the extreme case, rank 2 —
        // the residual energy collapses within a few orders and every further step fits
        // rounding noise, producing reflection coefficients pinned at ±1, i.e. poles on
        // the unit circle. Thirty of those stacked is an oscillator, not a model: it rails
        // the output at the peak clamp, alternating sign every sample.
        //
        // The stop condition is the residual going non-positive, which is a rounding
        // artefact by definition (it is a sum of squares) and is where the recursion stops
        // carrying information. `1e-14` of the initial energy rather than exactly zero
        // only guards against a denormal denominator. Note the two failure directions are
        // not symmetric and both were observed while writing this: stopping *too early*
        // (an earlier `1e-9` floor) truncated a 440 Hz tone to order 3, which put a
        // spurious pole at DC and estimated the tone at 428 Hz — a 2.6% pitch error that
        // drifts a full sample of phase every 40 samples. Stopping too late rails.
        let den0 = den;
        let floor = den0 * 1e-14;
        let mut fitted = 0usize;
        for m in 0..order {
            if !den.is_finite() || den <= floor {
                break;
            }
            // Forward and backward errors keep their original indexing across
            // iterations (rather than being shifted), so the backward term for lag
            // `m + 1` is `b[i - m - 1]`. Getting this to `b[i - 1]` builds a filter that
            // fits *something*, just not the signal — which is invisible except as a
            // prediction that does not track.
            let mut num = 0.0f64;
            for i in (m + 1)..n {
                num += x[i] * b[i - m - 1];
            }
            let k = -2.0 * num / den;
            if !k.is_finite() {
                break;
            }
            // Burg cannot produce |k| > 1 in exact arithmetic. It can land a hair over
            // on a rank-deficient window even in `f64`, so pull it inside the unit
            // circle rather than abandoning the remaining orders.
            let k = k.clamp(-0.999_999, 0.999_999);

            prev[..=order].copy_from_slice(&a[..=order]);
            for i in 1..=(m + 1) {
                a[i] = prev[i] + k * prev[m + 1 - i];
            }

            let mut i = n - 1;
            while i > m {
                let j = i - m - 1;
                let f_new = x[i] + k * b[j];
                b[j] += k * x[i];
                x[i] = f_new;
                i -= 1;
            }

            den = (1.0 - k * k) * den - x[m + 1] * x[m + 1] - b[n - m - 2] * b[n - m - 2];
            fitted = m + 1;
        }

        out[..=fitted].copy_from_slice(&a[..=fitted]);
    }

    /// Fill a whole block, for the block-based (browser) consumer.
    ///
    /// `left`/`right` are written in full. Equivalent to calling [`Self::conceal`] once
    /// per frame; kept as one call so the WASM kernel's underrun branch stays a single
    /// statement.
    pub fn conceal_block(&mut self, left: &mut [f32], right: &mut [f32], sample_rate: u32) {
        let n = left.len().min(right.len());
        for i in 0..n {
            let (l, r) = self.conceal(sample_rate);
            left[i] = l as f32;
            right[i] = r as f32;
        }
    }

    /// Record a block of real output, for the block-based consumer.
    ///
    /// Only the last [`HISTORY`] frames can matter, so a long block skips straight to its
    /// tail rather than walking samples that are about to be overwritten.
    pub fn observe_block(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        let start = n.saturating_sub(HISTORY);
        for i in start..n {
            self.observe((f64::from(left[i]), f64::from(right[i])));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::f32::consts::TAU;

    fn feed_sine(plc: &mut BurgConcealer, freq: f32, rate: f32, frames: usize, phase0: f32) -> f32 {
        let mut phase = phase0;
        for _ in 0..frames {
            let v = f64::from((phase * TAU).sin());
            plc.observe((v, v * 0.5));
            phase += freq / rate;
            if phase >= 1.0 {
                phase -= 1.0;
            }
        }
        phase
    }

    /// The headline claim: a gap in a sustained tone is filled with that tone, not with a
    /// held DC level and not with silence.
    ///
    /// Two horizons, because they are different claims. Over the first millisecond the
    /// fill has to be close enough that the splice is inaudible — that is the one that
    /// matters for a single lost packet (2.67 ms at 48 kHz, so most gaps are over before
    /// the model has drifted). Over 5 ms the AR frequency estimate, drawn from 10.7 ms of
    /// history, has accumulated phase error; ~7% RMS is the honest figure and the bound
    /// here is set just above it rather than at an aspirational number.
    #[test]
    fn conceals_a_sine_with_the_same_sine() {
        let rate = 48_000.0f32;
        let freq = 440.0f32;
        let mut plc = BurgConcealer::new();
        let mut phase = feed_sine(&mut plc, freq, rate, 1024, 0.0);

        let n = 240; // 5 ms, inside the unity-gain hold so no envelope is in the way
        let near = 48; // 1 ms
        let mut err = 0.0f32;
        let mut energy = 0.0f32;
        let mut near_err = 0.0f32;
        let mut near_energy = 0.0f32;
        for i in 0..n {
            let (l, _r) = plc.conceal(48_000);
            let truth = (phase * TAU).sin();
            let d = (l as f32 - truth) * (l as f32 - truth);
            err += d;
            energy += truth * truth;
            if i < near {
                near_err += d;
                near_energy += truth * truth;
            }
            phase += freq / rate;
            if phase >= 1.0 {
                phase -= 1.0;
            }
        }
        let near_nrmse = (near_err / near_energy).sqrt();
        assert!(
            near_nrmse < 0.02,
            "over the first millisecond the fill should track to within 2% RMS, got {near_nrmse}"
        );
        let nrmse = (err / energy).sqrt();
        assert!(
            nrmse < 0.10,
            "over 5 ms the fill should track to within 10% RMS, got {nrmse}"
        );
    }

    /// What the old `decay *= 0.999` path did wrong, stated as a test: the concealed
    /// output must have no significant DC component.
    #[test]
    fn concealment_has_no_dc_step() {
        let mut plc = BurgConcealer::new();
        // Offset-free tone; a correct fill of it averages to ~0 over whole cycles.
        feed_sine(&mut plc, 1_000.0, 48_000.0, 512, 0.0);
        let n = 480; // 10 ms = exactly 10 cycles at 1 kHz
        let mut sum = 0.0f64;
        let mut peak = 0.0f64;
        for _ in 0..n {
            let (l, _) = plc.conceal(48_000);
            sum += l;
            peak = peak.max(l.abs());
        }
        let mean = (sum / f64::from(n)).abs();
        assert!(peak > 0.1, "concealment produced near-silence, peak {peak}");
        assert!(
            mean < 0.05 * peak,
            "concealed block has a DC offset of {mean} against peak {peak}"
        );
    }

    /// A gap longer than the fade must end in true silence, and must never run away.
    #[test]
    fn long_gap_fades_to_silence_and_stays_bounded() {
        let mut plc = BurgConcealer::new();
        feed_sine(&mut plc, 220.0, 48_000.0, 512, 0.0);
        let total = (48_000.0 * (HOLD_MS + FADE_MS) / 1000.0) as usize + 480;
        let mut last = (0.0, 0.0);
        for _ in 0..total {
            last = plc.conceal(48_000);
            assert!(last.0.abs() <= 2.0, "concealment diverged: {last:?}");
        }
        assert_eq!(last, (0.0, 0.0), "gap past the fade window must be silent");
    }

    /// A real sample ends the gap, and the next gap gets a fresh envelope — otherwise one
    /// early loss would leave every later gap starting half-faded.
    #[test]
    fn a_real_sample_ends_the_gap() {
        let mut plc = BurgConcealer::new();
        feed_sine(&mut plc, 440.0, 48_000.0, 512, 0.0);
        for _ in 0..2_000 {
            let _ = plc.conceal(48_000);
        }
        assert!(plc.current_gap_frames() > 0);
        plc.observe((0.25, 0.25));
        assert_eq!(plc.current_gap_frames(), 0, "a real sample closed the gap");
        let (l, _) = plc.conceal(48_000);
        assert!(
            l.abs() > 0.0,
            "the next gap starts at unity gain, not faded out"
        );
    }

    /// Concealing before any audio has been seen must be silence, not a fitted model of
    /// zeros or a NaN.
    #[test]
    fn cold_start_conceals_silently() {
        let mut plc = BurgConcealer::new();
        for _ in 0..256 {
            let (l, r) = plc.conceal(48_000);
            assert_eq!((l, r), (0.0, 0.0));
        }
    }

    /// Noise is not predictable, but the fill must still be bounded and roughly the right
    /// level — the failure mode to avoid is a resonant squeal from a badly conditioned fit.
    #[test]
    fn noise_input_yields_bounded_output() {
        let mut plc = BurgConcealer::new();
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..HISTORY {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let v = f64::from((state >> 40) as u32) / f64::from(1u32 << 24) - 0.5;
            plc.observe((v, v));
        }
        let mut peak = 0.0f64;
        for _ in 0..480 {
            let (l, _) = plc.conceal(48_000);
            assert!(l.is_finite());
            peak = peak.max(l.abs());
        }
        assert!(peak < 1.0, "noise fill overshot its input range: {peak}");
    }

    /// The block API must agree with the per-sample one, since the browser uses one and
    /// the native receivers use the other and they are meant to sound the same.
    ///
    /// Bit-exact, not approximate: same inputs through the same code, so anything other
    /// than equality means one of the two wrappers has its own arithmetic.
    #[test]
    #[allow(clippy::float_cmp)]
    fn block_and_sample_apis_agree() {
        let mut a = BurgConcealer::new();
        let mut b = BurgConcealer::new();
        feed_sine(&mut a, 330.0, 48_000.0, 512, 0.0);
        let (mut sl, mut sr) = ([0.0f32; 512], [0.0f32; 512]);
        for i in 0..512 {
            let (l, r) = a.conceal(48_000);
            sl[i] = l as f32;
            sr[i] = r as f32;
        }

        feed_sine(&mut b, 330.0, 48_000.0, 512, 0.0);
        let (mut bl, mut br) = ([0.0f32; 512], [0.0f32; 512]);
        b.conceal_block(&mut bl, &mut br, 48_000);

        assert_eq!(sl, bl);
        assert_eq!(sr, br);
    }

    /// `observe_block` must keep the same tail the per-sample path would have.
    #[test]
    #[allow(clippy::float_cmp)]
    fn observe_block_matches_per_sample_observe() {
        let long: Vec<f32> = (0..HISTORY * 3)
            .map(|i| ((i as f32) * 0.01).sin())
            .collect();
        let mut a = BurgConcealer::new();
        for &v in &long {
            a.observe((f64::from(v), f64::from(v)));
        }
        let mut b = BurgConcealer::new();
        b.observe_block(&long, &long);

        let (mut al, mut ar) = ([0.0f32; 64], [0.0f32; 64]);
        let (mut bl, mut br) = ([0.0f32; 64], [0.0f32; 64]);
        a.conceal_block(&mut al, &mut ar, 48_000);
        b.conceal_block(&mut bl, &mut br, 48_000);
        assert_eq!(al, bl);
        assert_eq!(ar, br);
    }

    #[test]
    fn recovery_crossfade_smooths_out_of_phase_resumption() {
        let mut plc = BurgConcealer::new();
        feed_sine(&mut plc, 440.0, 48_000.0, 512, 0.0);
        let mut prev = 0.0f64;
        for _ in 0..240 {
            prev = plc.conceal(48_000).0;
        }
        // Resume with an intentionally opposite-polarity signal (-0.9) and verify
        // the recovery blend avoids an immediate >1.0 full-scale click step.
        let first_recovered = plc.observe_recovered((-0.9, -0.9), 48_000).0;
        let jump = (first_recovered - prev).abs();
        assert!(
            jump < 0.15,
            "first recovered sample jumped by {jump} against concealed sample {prev}"
        );
        let mut tail = 0.0f64;
        for _ in 0..120 {
            tail = plc.observe_recovered((-0.9, -0.9), 48_000).0;
        }
        assert!(
            (tail - (-0.9)).abs() < 1e-6,
            "recovery did not settle back to exact real samples: got {tail}"
        );
    }
}
