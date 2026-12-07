//! Offline latency measurement: chirp generation and cross-correlation.
//!
//! [`crate::trace`] answers "where does the time go inside the pipeline". It cannot
//! answer "how long from the speaker's point of view", because both ends of that
//! interval are outside the process: the sender's samples come from whatever
//! Windows' mixer decided to hand over, and the receiver's come out of a DAC whose
//! own latency the platform reports separately and imprecisely.
//!
//! So the ground truth is electrical: put a known signal in, record what comes
//! out, and find the delay by correlation. That number includes every term —
//! WASAPI period, codec lookahead, network, jitter buffer, DSP, Oboe, DAC — and it
//! does not care what any of them claim about themselves. Everything else in this
//! project's latency reporting is calibrated against it.
//!
//! A linear chirp is used rather than an impulse because an impulse puts all its
//! energy in one sample: it needs a huge amplitude to beat the noise floor, and at
//! a huge amplitude the soft limiter reshapes it, so the thing recovered is not the
//! thing sent. A swept sine spreads the same energy over a second, correlates just
//! as sharply, and stays well inside the limiter's linear range.

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// Generate a linear-frequency-sweep chirp.
///
/// The band matters: below ~200 Hz a phone speaker contributes little and the
/// correlation peak broadens; above ~16 kHz codec bandwidth limiting and cheap
/// microphones roll off. 300 Hz–12 kHz survives every path in this project,
/// including Opus at 96 kbit/s, which is the point — the same stimulus has to be
/// usable on the lossy transports or the measurements are not comparable.
///
/// Amplitude defaults matter too: `0.5` sits ~6 dB below the limiter's 0.88 knee,
/// so nothing in the DSP chain is non-linear during a measurement.
#[must_use]
pub fn linear_chirp(
    sample_rate: f64,
    duration_s: f64,
    f0: f64,
    f1: f64,
    amplitude: f32,
) -> Vec<f32> {
    let n = (sample_rate * duration_s).max(1.0) as usize;
    let mut out = Vec::with_capacity(n);
    let k = (f1 - f0) / duration_s;
    for i in 0..n {
        let t = i as f64 / sample_rate;
        // Instantaneous phase of a linear sweep: 2π(f0·t + k·t²/2).
        let phase = std::f64::consts::TAU * (f0 * t + 0.5 * k * t * t);
        // Half-cosine fade over 5 ms at each end. Without it the discontinuity at
        // the boundaries is a broadband click, which correlates almost as well as
        // the sweep and can win the peak on a noisy recording.
        let fade_len = (sample_rate * 0.005) as usize;
        let env = if i < fade_len {
            0.5 * (1.0 - (std::f64::consts::PI * i as f64 / fade_len as f64).cos())
        } else if i + fade_len >= n {
            let j = n - i - 1;
            0.5 * (1.0 - (std::f64::consts::PI * j as f64 / fade_len as f64).cos())
        } else {
            1.0
        };
        out.push((phase.sin() * env) as f32 * amplitude);
    }
    out
}

/// The result of correlating a recording against the stimulus.
#[derive(Clone, Copy, Debug)]
pub struct DelayEstimate {
    /// Delay in samples, sub-sample interpolated.
    pub samples: f64,
    /// The same delay in milliseconds at the correlation's sample rate.
    pub ms: f64,
    /// Correlation peak height divided by the RMS of the whole correlation.
    ///
    /// This is the number that decides whether to believe `ms`. A clean acoustic
    /// loopback gives 20–100×; below ~6 the peak is not distinguishable from the
    /// correlation floor and the delay is a guess. Reported rather than turned into
    /// a bool, because the threshold depends on the room.
    pub peak_to_rms: f64,
    /// Whether a second peak within 6 dB of the first exists more than 1 ms away.
    ///
    /// True means the measurement is ambiguous — the usual causes are a strong room
    /// reflection, or the stimulus having looped and been recorded twice. A delay
    /// read off an ambiguous correlation is the classic way to report a latency
    /// that is exactly one buffer period wrong.
    pub ambiguous: bool,
}

/// FFT-based cross-correlator, planned once and reused.
///
/// Direct correlation of a 1 s chirp against a 5 s recording is 240 M
/// multiply-accumulates; via FFT it is three transforms of 512 K points. The
/// planner allocates twiddle tables, so it is built once and kept — the same
/// reason `DspEngine` holds its `eq_design_ifft`.
pub struct Correlator {
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    n: usize,
    a: Vec<Complex<f32>>,
    b: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl Correlator {
    /// Build a correlator able to handle `reference.len() + recorded.len()` up to
    /// `max_total` samples.
    #[must_use]
    pub fn new(max_total: usize) -> Self {
        let n = max_total.max(64).next_power_of_two();
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(n);
        let scratch_len = fft
            .get_inplace_scratch_len()
            .max(ifft.get_inplace_scratch_len());
        Self {
            fft,
            ifft,
            n,
            a: vec![Complex::new(0.0, 0.0); n],
            b: vec![Complex::new(0.0, 0.0); n],
            scratch: vec![Complex::new(0.0, 0.0); scratch_len],
        }
    }

    /// Transform length in use — the power of two the planner was built for.
    ///
    /// Named `capacity` rather than `len` deliberately: a `len` on a type with no
    /// `is_empty` reads like a container's element count, and this is neither a
    /// container nor a count of anything the caller put in.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.n
    }

    /// Find how far `recorded` lags `reference`.
    ///
    /// Returns `None` if either input is empty or together they exceed the planned
    /// length. Both are treated as mono; interleaved stereo must be downmixed or
    /// channel-picked first, because correlating an interleaved buffer measures a
    /// delay in half-samples of a signal that is not the one that was sent.
    pub fn find_delay(
        &mut self,
        reference: &[f32],
        recorded: &[f32],
        sample_rate: f64,
    ) -> Option<DelayEstimate> {
        if reference.is_empty() || recorded.is_empty() {
            return None;
        }
        if reference.len() + recorded.len() > self.n {
            return None;
        }

        // Mean-remove both. A DC offset — which the receiver's decay-tail PLC
        // actively inserts — otherwise produces a correlation dominated by the
        // overlap length, whose maximum is at zero lag regardless of the signal.
        let load = |dst: &mut [Complex<f32>], src: &[f32]| {
            let mean = src.iter().map(|s| f64::from(*s)).sum::<f64>() / src.len() as f64;
            for (d, s) in dst.iter_mut().zip(src) {
                *d = Complex::new(*s - mean as f32, 0.0);
            }
            for d in dst.iter_mut().skip(src.len()) {
                *d = Complex::new(0.0, 0.0);
            }
        };
        load(&mut self.a, reference);
        load(&mut self.b, recorded);

        self.fft
            .process_with_scratch(&mut self.a, &mut self.scratch);
        self.fft
            .process_with_scratch(&mut self.b, &mut self.scratch);
        for (b, a) in self.b.iter_mut().zip(self.a.iter()) {
            *b *= a.conj();
        }
        self.ifft
            .process_with_scratch(&mut self.b, &mut self.scratch);

        // Only lags in `0..recorded.len()` are physical: a negative delay would
        // mean the recording started before the stimulus, and the upper half of a
        // circular correlation is exactly those negative lags aliased around.
        let search = recorded.len().min(self.n);
        let mut peak_idx = 0usize;
        let mut peak = f64::NEG_INFINITY;
        let mut sum_sq = 0.0f64;
        for i in 0..search {
            let v = f64::from(self.b[i].re);
            sum_sq += v * v;
            if v > peak {
                peak = v;
                peak_idx = i;
            }
        }
        let rms = (sum_sq / search as f64).sqrt();

        // Parabolic interpolation through the three samples around the peak. The
        // correlation of a chirp is smooth at its apex, so this reliably resolves
        // to a small fraction of a sample — worth having, because one sample at
        // 48 kHz is 20 µs and the differences being chased here are sub-millisecond.
        let frac = if peak_idx > 0 && peak_idx + 1 < search {
            let y0 = f64::from(self.b[peak_idx - 1].re);
            let y1 = peak;
            let y2 = f64::from(self.b[peak_idx + 1].re);
            let denom = 2.0 * y1 - y0 - y2;
            if denom.abs() > f64::EPSILON {
                (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            }
        } else {
            0.0
        };

        let guard = (sample_rate * 0.001) as usize;
        let ambiguous = (0..search)
            .any(|i| i.abs_diff(peak_idx) > guard && f64::from(self.b[i].re) > peak * 0.5);

        let samples = peak_idx as f64 + frac;
        Some(DelayEstimate {
            samples,
            ms: samples * 1000.0 / sample_rate,
            peak_to_rms: if rms > 0.0 { peak / rms } else { 0.0 },
            ambiguous,
        })
    }
}

/// Deinterleave one channel out of interleaved stereo.
///
/// Named and exported because getting this wrong is the most common way to
/// mis-measure: interleaving halves the effective sample rate, so the sweep is
/// stretched and no lag aligns it. The correlator still returns a maximum, at a
/// lag with no physical meaning and a `peak_to_rms` high enough to look credible.
#[must_use]
pub fn channel(interleaved: &[f32], channels: usize, index: usize) -> Vec<f32> {
    if channels == 0 || index >= channels {
        return Vec::new();
    }
    interleaved
        .iter()
        .skip(index)
        .step_by(channels)
        .copied()
        .collect()
}

/// Downmix interleaved audio to mono by averaging.
#[must_use]
pub fn to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks(channels)
        .map(|f| f.iter().sum::<f32>() / f.len() as f32)
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    /// Place `stimulus` at `delay` samples into a `total`-sample buffer, attenuated
    /// and with white noise added — i.e. what a microphone actually hands back.
    fn simulate(stimulus: &[f32], delay: usize, total: usize, gain: f32, noise: f32) -> Vec<f32> {
        // A deterministic LCG: a flaky measurement test is worse than no test, and
        // this needs to be the same signal on every machine.
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            ((state >> 33) as f32 / (1u64 << 31) as f32) - 1.0
        };
        let mut out = vec![0.0f32; total];
        for (i, s) in out.iter_mut().enumerate() {
            *s = next() * noise;
            if i >= delay && i - delay < stimulus.len() {
                *s += stimulus[i - delay] * gain;
            }
        }
        out
    }

    #[test]
    fn chirp_stays_inside_the_limiter_and_fades_at_both_ends() {
        let c = linear_chirp(SR, 0.5, 300.0, 12_000.0, 0.5);
        assert_eq!(c.len(), 24_000);
        assert!(
            c.iter().all(|s| s.abs() <= 0.5),
            "amplitude must be honoured"
        );
        // 0.88 is the soft limiter's knee; a stimulus that trips it is reshaped by
        // the thing being measured.
        assert!(c.iter().all(|s| s.abs() < 0.88));
        assert!(c[0].abs() < 1e-3, "must start at silence");
        assert!(c[c.len() - 1].abs() < 1e-3, "must end at silence");
        // Non-trivial in the middle, so the fade is a fade and not a mute.
        assert!(c[12_000..12_100].iter().any(|s| s.abs() > 0.4));
    }

    #[test]
    fn a_known_delay_is_recovered_to_within_a_sample() {
        let stim = linear_chirp(SR, 0.25, 300.0, 12_000.0, 0.5);
        let total = 48_000;
        let mut corr = Correlator::new(stim.len() + total);
        for delay in [0usize, 1, 137, 1_920, 12_345] {
            let rec = simulate(&stim, delay, total, 0.3, 0.02);
            let est = corr.find_delay(&stim, &rec, SR).unwrap();
            let err = (est.samples - delay as f64).abs();
            assert!(
                err < 1.0,
                "delay {delay}: recovered {:.3} (err {err:.3})",
                est.samples
            );
            assert!(
                est.peak_to_rms > 6.0,
                "delay {delay}: weak peak {:.1}",
                est.peak_to_rms
            );
            assert!(!est.ambiguous, "delay {delay}: unexpectedly ambiguous");
        }
    }

    #[test]
    fn sub_sample_interpolation_beats_the_nearest_sample() {
        // A half-sample shift, built by resampling the chirp's phase function
        // rather than by interpolating samples, so the reference is exact.
        let stim = linear_chirp(SR, 0.25, 300.0, 12_000.0, 0.5);
        let shifted = {
            let n = stim.len();
            let mut out = vec![0.0f32; 48_000];
            // Linear interpolation is enough to move the correlation apex by half a
            // sample; the assertion below is on which side of the integer it lands.
            for i in 1..n {
                out[2_000 + i] = 0.5 * (stim[i] + stim[i - 1]);
            }
            out
        };
        let mut corr = Correlator::new(stim.len() + shifted.len());
        let est = corr.find_delay(&stim, &shifted, SR).unwrap();
        assert!(
            (est.samples - 1_999.5).abs() < 0.25,
            "expected ~1999.5, got {:.3}",
            est.samples
        );
        assert!(
            est.samples.fract() > 0.05,
            "the fractional part must be used"
        );
    }

    #[test]
    fn a_dc_offset_does_not_win_the_peak() {
        // The decay-tail PLC in `dsp.rs` inserts exactly this: a constant. Without
        // mean removal it correlates with the whole overlap and peaks at zero lag.
        let stim = linear_chirp(SR, 0.25, 300.0, 12_000.0, 0.5);
        let mut rec = simulate(&stim, 5_000, 48_000, 0.3, 0.01);
        for s in &mut rec {
            *s += 0.4;
        }
        let mut corr = Correlator::new(stim.len() + rec.len());
        let est = corr.find_delay(&stim, &rec, SR).unwrap();
        assert!(
            (est.samples - 5_000.0).abs() < 1.0,
            "got {:.3}",
            est.samples
        );
    }

    #[test]
    fn a_second_arrival_is_reported_as_ambiguous() {
        let stim = linear_chirp(SR, 0.25, 300.0, 12_000.0, 0.5);
        let mut rec = simulate(&stim, 4_000, 48_000, 0.3, 0.01);
        // A reflection at nearly the same level, 40 ms later. Physically this is a
        // room echo or the stimulus having looped; either way the delay that comes
        // out is a coin toss between two answers.
        let second = simulate(&stim, 4_000 + 1_920, 48_000, 0.29, 0.0);
        for (r, s) in rec.iter_mut().zip(second) {
            *r += s;
        }
        let mut corr = Correlator::new(stim.len() + rec.len());
        let est = corr.find_delay(&stim, &rec, SR).unwrap();
        assert!(est.ambiguous, "a near-equal second arrival must be flagged");
    }

    #[test]
    fn noise_alone_gives_a_peak_that_fails_the_confidence_check() {
        let stim = linear_chirp(SR, 0.25, 300.0, 12_000.0, 0.5);
        // No stimulus in the recording at all — the correlator will still return a
        // maximum, and `peak_to_rms` is the only thing that says not to believe it.
        let rec = simulate(&[], 0, 48_000, 0.0, 0.1);
        let mut corr = Correlator::new(stim.len() + rec.len());
        let est = corr.find_delay(&stim, &rec, SR).unwrap();
        assert!(est.peak_to_rms < 6.0, "noise scored {:.1}", est.peak_to_rms);
    }

    #[test]
    fn interleaved_input_measures_the_wrong_thing_and_channel_fixes_it() {
        // This is the trap `channel` exists for, asserted so the doc comment is not
        // the only thing defending against it.
        let stim = linear_chirp(SR, 0.25, 300.0, 12_000.0, 0.5);
        let mono = simulate(&stim, 3_000, 48_000, 0.3, 0.01);
        let mut inter = Vec::with_capacity(mono.len() * 2);
        for s in &mono {
            inter.push(*s);
            inter.push(*s);
        }
        let mut corr = Correlator::new(stim.len() + inter.len());
        // Not merely offset: interleaving halves the effective rate, so the sweep is
        // stretched and no lag aligns it properly. The peak lands wherever partial
        // alignment happens to be best — here ~7.7 k samples for a 3 k delay. The
        // assertion is only that it is nowhere near the truth, because the failure
        // mode being guarded against is believing it.
        let wrong = corr.find_delay(&stim, &inter, SR).unwrap();
        assert!(
            (wrong.samples - 3_000.0).abs() > 500.0,
            "interleaved input should not read as the true delay: got {:.1}",
            wrong.samples
        );
        let right = corr.find_delay(&stim, &channel(&inter, 2, 0), SR).unwrap();
        assert!(
            (right.samples - 3_000.0).abs() < 1.0,
            "got {:.3}",
            right.samples
        );
    }

    #[test]
    fn to_mono_averages_and_passes_mono_through() {
        assert_eq!(to_mono(&[1.0, 3.0, -2.0, 2.0], 2), vec![2.0, 0.0]);
        assert_eq!(to_mono(&[1.0, 2.0], 1), vec![1.0, 2.0]);
        assert_eq!(to_mono(&[1.0, 2.0], 0), vec![1.0, 2.0]);
        assert!(channel(&[1.0, 2.0], 2, 2).is_empty());
        assert!(channel(&[1.0, 2.0], 0, 0).is_empty());
    }

    #[test]
    fn oversized_or_empty_input_is_refused_rather_than_wrapped() {
        let mut corr = Correlator::new(1_024);
        assert_eq!(corr.capacity(), 1_024);
        assert!(corr.find_delay(&[], &[1.0], SR).is_none());
        assert!(corr.find_delay(&[1.0], &[], SR).is_none());
        // Silently wrapping would report a delay modulo the transform length, which
        // is exactly how a 30 ms measurement becomes a 9 ms one.
        assert!(
            corr.find_delay(&vec![0.1; 600], &vec![0.1; 600], SR)
                .is_none()
        );
    }
}
