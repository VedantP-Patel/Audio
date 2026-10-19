//! Bit-exactness harness: the gate every future change to the sample path has to
//! pass through.
//!
//! Two things are being defended here, and they are different.
//!
//! The first is the product claim. The UI offers a "bit-perfect" listening path,
//! and until now nothing checked that a sample handed to the receiver comes out
//! the other side unaltered. `DspEngine` has a genuine bypass, so the claim is
//! true for the DSP stage — but it is only true for the *pipeline* if every other
//! stage is also transparent, and one of them is not (see
//! [`asrc_at_unity_ratio_is_not_bit_perfect`]).
//!
//! The second is the refactor gate. The plan's Phase 3 replaces the per-sample
//! receive loop with block processing and the `f64` ring with `f32`. Both are
//! meant to be arithmetic-preserving, and both are the kind of change that can
//! silently alter the signal by an inaudible amount that nonetheless means the
//! rewrite is not the thing it replaced. So the neutral chain's output is hashed
//! and the hash is asserted: any change to the sample path fails this test and
//! has to be justified deliberately rather than discovered later.
//!
//! The fixture is generated rather than committed. A WAV in git is a binary blob
//! nobody can review, and the interesting content — full-scale square edges, DC,
//! a sweep, denormals — is easier to read as the code that produces it.

#![allow(clippy::float_cmp)] // The entire point of this file is exact comparison.

use hifi_core::dsp::{AudioRingBuffer, DspEngine};
use hifi_core::measure::Correlator;

const SR: f64 = 48_000.0;
const FRAMES: usize = 24_000;
const CHUNK_FRAMES: usize = 480;

/// A signal built to catch the failures that a sine wave hides.
///
/// * A sweep, for anything phase- or interpolation-related.
/// * Full-scale square edges, which is where a limiter or a saturating cast shows
///   up first.
/// * A DC segment, which is what the underrun concealment inserts and what a
///   mean-removing stage would eat.
/// * Denormal-magnitude samples, because an implementation that flushes them to
///   zero for speed is making an audible-in-aggregate change and should have to
///   say so.
fn known_signal() -> Vec<(f32, f32)> {
    let mut out = Vec::with_capacity(FRAMES);
    for i in 0..FRAMES {
        let t = i as f64 / SR;
        let seg = i * 5 / FRAMES;
        let (l, r) = match seg {
            0 => {
                let f = 200.0 + 8_000.0 * t;
                ((std::f64::consts::TAU * f * t).sin() * 0.5, (std::f64::consts::TAU * f * t).cos() * 0.5)
            }
            1 => {
                // Full-scale square: ±1.0 exactly, alternating every 24 frames.
                let s = if (i / 24) % 2 == 0 { 1.0 } else { -1.0 };
                (s, -s)
            }
            2 => (0.75, -0.75),
            3 => {
                // Smallest normal f32 and one denormal, alternating.
                let s = if i % 2 == 0 { f64::from(f32::MIN_POSITIVE) } else { 1e-42 };
                (s, -s)
            }
            _ => {
                let a = (std::f64::consts::TAU * 997.0 * t).sin() * 0.3;
                let b = (std::f64::consts::TAU * 1_499.0 * t).sin() * 0.3;
                (a + b, a - b)
            }
        };
        out.push((l as f32, r as f32));
    }
    out
}

/// FNV-1a over the raw bit patterns of the samples.
///
/// Bit patterns, not values: `-0.0 == 0.0` compares equal but is not the same
/// sample, and a refactor that turns one into the other has changed the output.
fn hash_samples(samples: &[(f32, f32)]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for (l, r) in samples {
        for b in l.to_bits().to_le_bytes().into_iter().chain(r.to_bits().to_le_bytes()) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

fn temp_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(name)
}

#[test]
fn the_wav_fixture_survives_disk_exactly() {
    // If this fails, every other assertion here is measuring hound rather than the
    // pipeline.
    let signal = known_signal();
    let path = temp_path("hifi_bitexact_fixture.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: SR as u32,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    {
        let mut w = hound::WavWriter::create(&path, spec).expect("create");
        for (l, r) in &signal {
            w.write_sample(*l).expect("l");
            w.write_sample(*r).expect("r");
        }
        w.finalize().expect("finalize");
    }
    let mut reader = hound::WavReader::open(&path).expect("open");
    let back: Vec<f32> = reader.samples::<f32>().map(|s| s.expect("sample")).collect();
    assert_eq!(back.len(), signal.len() * 2);
    for (i, (l, r)) in signal.iter().enumerate() {
        assert_eq!(back[i * 2].to_bits(), l.to_bits(), "left {i}");
        assert_eq!(back[i * 2 + 1].to_bits(), r.to_bits(), "right {i}");
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_neutral_dsp_engine_returns_its_input_untouched() {
    // Not "within an epsilon": the bypass in `process_32bit` returns the arguments,
    // and a change that routes a neutral engine through the filter cascade instead
    // would still pass an epsilon check while no longer being bit-perfect.
    let mut dsp = DspEngine::new(SR);
    for (l, r) in known_signal() {
        let (ol, or) = dsp.process_32bit(l, r);
        assert_eq!(ol.to_bits(), l.to_bits(), "left channel altered at {l}");
        assert_eq!(or.to_bits(), r.to_bits(), "right channel altered at {r}");
    }
}

#[test]
fn enabling_any_stage_makes_the_engine_non_transparent() {
    // The inverse assertion. Without it, a bypass that is stuck on would pass the
    // test above and silently disable EQ for everyone.
    let signal = known_signal();
    let mut dsp = DspEngine::new(SR);
    dsp.set_eq_enabled(true);
    dsp.set_eq_gains(&[6.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -6.0]);
    let mut changed = 0usize;
    for (l, r) in &signal {
        let (ol, _) = dsp.process_32bit(*l, *r);
        if ol.to_bits() != l.to_bits() {
            changed += 1;
        }
    }
    assert!(
        changed > signal.len() / 2,
        "an EQ with ±6 dB of gain changed only {changed} of {} samples",
        signal.len()
    );
}

/// Push and pop in lockstep, the way the real pipeline does, and return the output.
///
/// Lockstep matters: pushing the whole signal first would exceed the ring's
/// hard-overrun threshold (`6 x target`) and the ring would correctly evict, which
/// is a different behaviour from the one under test.
fn ring_round_trip(signal: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let ring = AudioRingBuffer::new(64);
    ring.set_target_buffer_ms(12);
    // The startup gate trims the queue down to the target before the first frame,
    // discarding whatever arrived early. That is correct for a live stream and
    // fatal for an exactness comparison, so start past it.
    ring.playback_started
        .store(true, std::sync::atomic::Ordering::Relaxed);

    let mut guard: Option<(Vec<f64>, usize)> = None;
    let mut plc = hifi_core::plc::BurgConcealer::new();
    let mut out = Vec::with_capacity(signal.len());
    for block in signal.chunks(CHUNK_FRAMES) {
        let mut chunk = ring.get_free_chunk(block.len() * 2);
        for (l, r) in block {
            chunk.push(f64::from(*l));
            chunk.push(f64::from(*r));
        }
        ring.push_chunk(chunk);
        for _ in 0..block.len() {
            let (l, r) = ring.pop_stereo(&mut guard, &mut plc);
            out.push((l as f32, r as f32));
        }
    }
    out
}

#[test]
fn the_ring_returns_every_sample_once_and_unaltered() {
    let signal = known_signal();
    let out = ring_round_trip(&signal);
    assert_eq!(out.len(), signal.len(), "frame count must survive the ring");
    for (i, ((el, er), (al, ar))) in signal.iter().zip(&out).enumerate() {
        assert_eq!(al.to_bits(), el.to_bits(), "left drifted at frame {i}");
        assert_eq!(ar.to_bits(), er.to_bits(), "right drifted at frame {i}");
    }
}

#[test]
fn the_neutral_receive_chain_is_bit_perfect_end_to_end() {
    // Ring -> neutral DSP -> f32 out, which is exactly what the Oboe callback does
    // minus the resampler. This is the configuration the "bit-perfect" claim is
    // about, and it holds.
    let signal = known_signal();
    let mut dsp = DspEngine::new(SR);
    let mut out = Vec::with_capacity(signal.len());
    for (l, r) in ring_round_trip(&signal) {
        out.push(dsp.process_32bit(l, r));
    }
    assert_eq!(out.len(), signal.len());
    for (i, ((el, er), (al, ar))) in signal.iter().zip(&out).enumerate() {
        assert_eq!(al.to_bits(), el.to_bits(), "left altered at frame {i}");
        assert_eq!(ar.to_bits(), er.to_bits(), "right altered at frame {i}");
    }
}

/// The hash of the neutral chain's output — the gate for the Phase 3 rewrites.
///
/// This is the input signal's own hash, because the neutral chain is transparent.
/// Asserting it separately is not redundant: it pins the *fixture* as well as the
/// path, so a change to `known_signal` cannot quietly weaken every test in this
/// file at once.
const NEUTRAL_CHAIN_HASH: u64 = 0xb5fd_516f_a3ec_3b71;

#[test]
fn the_neutral_chain_hash_is_the_fixture_hash() {
    let signal = known_signal();
    let mut dsp = DspEngine::new(SR);
    let out: Vec<(f32, f32)> = ring_round_trip(&signal)
        .into_iter()
        .map(|(l, r)| dsp.process_32bit(l, r))
        .collect();
    let got = hash_samples(&out);
    println!("neutral chain hash: {got:#018x}  fixture hash: {:#018x}", hash_samples(&signal));
    assert_eq!(got, hash_samples(&signal), "the neutral chain is no longer transparent");
    if NEUTRAL_CHAIN_HASH != 0 {
        assert_eq!(got, NEUTRAL_CHAIN_HASH, "the fixture itself changed");
    }
}

/// The resampler is the reason the pipeline is not bit-perfect even when nothing
/// asks it to resample.
///
/// `AsrcPllEngine` is constructed unconditionally on the receiver and stays in the
/// path at a ratio of exactly 1.0. A sinc resampler at unity ratio is still a
/// convolution: it has group delay, and its output is a filtered version of its
/// input rather than its input. So the honest statement of the current behaviour is
/// "transparent to about −80 dBFS", not "bit-perfect".
///
/// The numbers are asserted rather than merely printed so that the Phase 3 change
/// that adds a unity-ratio bypass has something to flip, and so that a regression
/// which makes the resampler *worse* is caught. When the bypass lands, this test
/// becomes an equality assertion and its name loses the negation.
#[test]
fn asrc_at_unity_ratio_is_not_bit_perfect() {
    use hifi_core::asrc::AsrcPllEngine;

    let signal = known_signal();
    let mut asrc = AsrcPllEngine::new(SR as f32);
    asrc.set_ratio(SR as f32, SR as f32);
    asrc.set_ppm_offset(0.0);

    let mut src = signal.iter().copied();
    let mut out = Vec::with_capacity(signal.len());
    for _ in 0..signal.len() {
        let (l, r) = asrc.process_sample(|| {
            let (l, r) = src.next().unwrap_or((0.0, 0.0));
            (f64::from(l), f64::from(r))
        });
        out.push((l as f32, r as f32));
    }

    // Compare like with like. A sinc resampler has group delay, so the output is a
    // shifted copy; comparing index-for-index measures the shift, not the fidelity,
    // and on the square-wave segment that reads as a deviation of ~2.0 — which
    // looks like catastrophe and is actually just latency. Find the shift the same
    // way the latency rig does.
    let refmono: Vec<f32> = signal.iter().map(|(l, _)| *l).collect();
    let outmono: Vec<f32> = out.iter().map(|(l, _)| *l).collect();
    let mut corr = Correlator::new(refmono.len() + outmono.len());
    let est = corr
        .find_delay(&refmono, &outmono, SR)
        .expect("correlator sized for the fixture");
    let shift = est.samples.round() as usize;
    println!(
        "unity-ratio ASRC group delay: {shift} samples ({:.3} ms), confidence {:.0}x",
        est.ms, est.peak_to_rms
    );
    assert!(
        shift < 512,
        "a unity-ratio resampler should not delay by {shift} samples; \
         that is a configuration error, not group delay"
    );

    // Deviation is measured on the two-tone tail only. The square-wave segment
    // makes any sinc resampler overshoot by design — that is the filter doing its
    // job, and folding it in would turn this tripwire into a test of Gibbs.
    let start = 4 * FRAMES / 5 + 256;
    let end = FRAMES - shift - 256;
    let mut worst = 0.0f64;
    let mut exact = 0usize;
    for i in start..end {
        let d = (f64::from(out[i + shift].0) - f64::from(signal[i].0)).abs();
        worst = worst.max(d);
        if out[i + shift].0.to_bits() == signal[i].0.to_bits() {
            exact += 1;
        }
    }
    let worst_db = 20.0 * worst.max(1e-12).log10();
    println!(
        "unity-ratio ASRC: worst deviation {worst:.3e} ({worst_db:.1} dBFS) over the \
         two-tone tail, {exact} of {} samples bit-identical",
        end - start
    );

    assert!(
        exact < (end - start) / 2,
        "the resampler appears transparent now — if a unity-ratio bypass was added, \
         invert this test rather than deleting it"
    );
    // −60 dBFS is not a quality target, it is a tripwire: it catches the resampler
    // being grossly misconfigured, as distinct from merely not being transparent.
    assert!(
        worst_db < -60.0,
        "unity-ratio resampling deviates by {worst_db:.1} dBFS on smooth material, \
         which is not interpolation error, it is broken"
    );
}
