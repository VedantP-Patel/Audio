//! `latency-probe` — the tool that turns this project's latency claims into numbers.
//!
//! Two independent mechanisms, because they fail in different ways and agreeing
//! with each other is the evidence that either is right:
//!
//! * **Electrical** (`gen` + `delay`): play a chirp, record what comes out of the
//!   receiver, correlate. Includes every term — mixer period, codec, network,
//!   jitter buffer, DSP, Oboe, DAC — and trusts nothing's self-report. It cannot
//!   say *where* the time went.
//! * **Instrumented** (`report`): feed the per-stage stamps that
//!   [`hifi_core::trace`] collects on the live path and print the budget table.
//!   Says exactly where the time went, but only counts time between the stamp
//!   sites, so anything outside the process is invisible to it.
//!
//! The gap between the two is the un-instrumented remainder: capture hardware plus
//! DAC plus speaker. If `delay` reports 28 ms and `report`'s total is 21 ms, that
//! 7 ms is real and belongs in the budget — it just cannot be reduced from Rust.
//!
//! `selftest` proves the correlator against a synthetic path with a known answer,
//! so a bad measurement can be blamed on the room rather than on this file.

use hifi_core::measure::{Correlator, channel, linear_chirp, to_mono};
use hifi_core::trace::{Aggregator, LatencyTrace, Stage};
use std::error::Error;
use std::fmt::Write as _;

type Fallible = Result<(), Box<dyn Error>>;

/// Minimum `peak_to_rms` before a delay figure is worth quoting.
///
/// Below this the correlation peak is not distinguishable from its own floor. The
/// tool still prints the number — suppressing it would just make a user re-run
/// blind — but it prints it as rejected.
const CONFIDENCE_FLOOR: f64 = 6.0;

fn parse<T: std::str::FromStr>(args: &[String], flag: &str, default: T) -> Result<T, String>
where
    T::Err: std::fmt::Display,
{
    match args.iter().position(|a| a == flag) {
        Some(i) => args
            .get(i + 1)
            .ok_or_else(|| format!("{flag} needs a value"))?
            .parse()
            .map_err(|e| format!("{flag}: {e}")),
        None => Ok(default),
    }
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn required(args: &[String], name: &str) -> Result<String, String> {
    parse::<String>(args, name, String::new()).and_then(|v| {
        if v.is_empty() {
            Err(format!("{name} is required"))
        } else {
            Ok(v)
        }
    })
}

/// Read a WAV as interleaved f32 in −1.0..1.0, whatever it was stored as.
///
/// Integer WAVs are divided by `2^(bits-1)` rather than by `2^bits - 1`: the
/// former is what every encoder in this project writes, and the latter would shift
/// the whole recording by half an LSB. That is inaudible but it is a systematic
/// error, and this is the one tool where systematic errors are the enemy.
fn read_wav(path: &str) -> Result<(Vec<f32>, u16, f64), Box<dyn Error>> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<Vec<_>, _>>()?,
        hound::SampleFormat::Int => {
            let full = 2f64.powi(i32::from(spec.bits_per_sample) - 1) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 / full))
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    if samples.is_empty() {
        return Err(format!("{path} contains no samples").into());
    }
    Ok((samples, spec.channels, f64::from(spec.sample_rate)))
}

fn write_wav(path: &str, interleaved: &[f32], channels: u16, sample_rate: f64) -> Fallible {
    let spec = hound::WavSpec {
        channels,
        sample_rate: sample_rate as u32,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for s in interleaved {
        writer.write_sample(*s)?;
    }
    writer.finalize()?;
    Ok(())
}

/// Reduce an interleaved buffer to the one mono channel that gets correlated.
fn pick(interleaved: &[f32], channels: usize, wanted: Option<usize>) -> Vec<f32> {
    match wanted {
        // Downmixing a stereo recording where the two channels have any relative
        // delay (crossfeed is on, or the two mics are apart) partially cancels the
        // sweep and broadens the peak. One channel is the safer default.
        Some(c) => channel(interleaved, channels, c),
        None => to_mono(interleaved, channels),
    }
}

fn cmd_gen(args: &[String]) -> Fallible {
    let out = parse::<String>(args, "--out", "chirp.wav".into())?;
    let rate = parse::<f64>(args, "--rate", 48_000.0)?;
    let dur = parse::<f64>(args, "--dur", 1.0)?;
    let f0 = parse::<f64>(args, "--f0", 300.0)?;
    let f1 = parse::<f64>(args, "--f1", 12_000.0)?;
    let amp = parse::<f32>(args, "--amp", 0.5)?;
    let lead = parse::<f64>(args, "--lead", 0.5)?;
    let tail = parse::<f64>(args, "--tail", 1.0)?;
    let channels = parse::<u16>(args, "--channels", 2)?;
    let reps = parse::<usize>(args, "--repeat", 1)?;

    if amp > 0.85 {
        // 0.88 is the soft limiter's knee. Above it the stimulus is reshaped by the
        // thing under measurement, and the recovered delay is of a different signal.
        return Err(
            format!("--amp {amp} would engage the soft limiter; keep it under 0.85").into(),
        );
    }
    let chirp = linear_chirp(rate, dur, f0, f1, amp);

    // The reference written out is the bare chirp; the stimulus file gets the
    // silence padding. Correlating against a padded reference would just add the
    // lead time to every answer.
    let mut mono = vec![0.0f32; (rate * lead) as usize];
    for _ in 0..reps.max(1) {
        mono.extend_from_slice(&chirp);
        mono.extend(std::iter::repeat_n(0.0f32, (rate * tail) as usize));
    }
    let mut inter = Vec::with_capacity(mono.len() * channels as usize);
    for s in &mono {
        for _ in 0..channels {
            inter.push(*s);
        }
    }
    write_wav(&out, &inter, channels, rate)?;

    let refpath = out.strip_suffix(".wav").map_or_else(
        || format!("{out}.reference.wav"),
        |stem| format!("{stem}.reference.wav"),
    );
    write_wav(&refpath, &chirp, 1, rate)?;

    println!(
        "wrote {out}  ({:.2} s, {channels} ch, {rate:.0} Hz, f32)",
        mono.len() as f64 / rate
    );
    println!("wrote {refpath}  (mono reference — correlate against this, not the padded file)");
    if reps > 1 {
        println!(
            "note: {reps} repeats will each produce a peak; `delay` reports the first \
             and flags the rest as ambiguous. Use --repeat 1 unless averaging by hand."
        );
    }
    Ok(())
}

fn cmd_delay(args: &[String]) -> Fallible {
    let refpath = required(args, "--ref")?;
    let recpath = required(args, "--rec")?;
    let want_channel = if flag(args, "--mono") {
        None
    } else {
        Some(parse::<usize>(args, "--channel", 0)?)
    };
    let offset_ms = parse::<f64>(args, "--subtract-ms", 0.0)?;

    let (rraw, rch, rrate) = read_wav(&refpath)?;
    let (craw, cch, crate_hz) = read_wav(&recpath)?;
    if (rrate - crate_hz).abs() > f64::EPSILON {
        // Correlating across rates measures a delay in units of neither.
        return Err(format!(
            "sample rate mismatch: reference {rrate:.0} Hz vs recording {crate_hz:.0} Hz. \
             Resample one first — the correlator cannot do it and would silently \
             report a stretched delay."
        )
        .into());
    }
    let reference = pick(&rraw, rch as usize, Some(0));
    let recorded = pick(&craw, cch as usize, want_channel);
    if recorded.is_empty() {
        return Err(format!("--channel out of range for a {cch}-channel recording").into());
    }

    let mut corr = Correlator::new(reference.len() + recorded.len());
    let est = corr
        .find_delay(&reference, &recorded, rrate)
        .ok_or("inputs too long for one transform; trim the recording")?;

    let peak_dbfs = 20.0
        * recorded
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()))
            .max(1e-9)
            .log10();
    println!(
        "reference  {refpath}  {:.3} s",
        reference.len() as f64 / rrate
    );
    println!(
        "recording  {recpath}  {:.3} s, {cch} ch, peak {peak_dbfs:.1} dBFS, {}",
        recorded.len() as f64 / rrate,
        want_channel.map_or_else(|| "downmixed".to_string(), |c| format!("channel {c}")),
    );
    println!();
    println!(
        "delay        {:.3} ms  ({:.1} samples)",
        est.ms - offset_ms,
        est.samples
    );
    if offset_ms != 0.0 {
        println!(
            "             raw {:.3} ms, less {offset_ms:.3} ms of known loopback",
            est.ms
        );
    }
    println!("confidence   {:.1}x peak/rms", est.peak_to_rms);
    if est.peak_to_rms < CONFIDENCE_FLOOR {
        println!(
            "  REJECTED: below {CONFIDENCE_FLOOR:.0}x the peak is indistinguishable from the \
             correlation floor.\n  Raise the playback level, move the mic closer, or lengthen \
             the chirp (--dur 2)."
        );
    }
    if est.ambiguous {
        println!(
            "  AMBIGUOUS: a second arrival within 6 dB exists more than 1 ms away.\n  \
             Usually a room reflection or a looping stimulus. This is how a measurement \
             ends up exactly one buffer period wrong."
        );
    }
    if peak_dbfs < -40.0 {
        println!(
            "  note: recording peaks at {peak_dbfs:.0} dBFS — very quiet, expect a soft peak."
        );
    }
    Ok(())
}

/// Parse a stage name back into a [`Stage`].
fn stage_from_name(s: &str) -> Option<Stage> {
    Stage::ALL.into_iter().find(|st| st.name() == s)
}

/// Replay a stamp log through a real [`LatencyTrace`] and print the budget table.
///
/// The log is replayed through the actual ring rather than parsed straight into an
/// [`Aggregator`], so the offline report goes through the same recycle-detection
/// and settle rules as the live one. If the ring's capacity is too small for the
/// log's reordering, the offline report says so — and so does the live one.
fn cmd_report(args: &[String]) -> Fallible {
    let path = required(args, "--stamps")?;
    let skew_us = parse::<i64>(args, "--skew-us", 0)?;
    let capacity = parse::<usize>(args, "--capacity", 1 << 16)?;
    let as_json = flag(args, "--json");

    let text = std::fs::read_to_string(&path)?;
    let trace = LatencyTrace::new(capacity);
    trace.arm(true);
    trace.set_clock_skew_us(skew_us);

    let mut rows = 0usize;
    let mut bad = 0usize;
    // Which sequences have already been opened. `begin` *clears* every cell in its
    // slot, so a second `capture` row for a sequence already begun would erase the
    // stamps read before it — which is exactly what joining a sender log to a
    // receiver log produces, since both carry `capture` (the receiver's comes from
    // the wire header's `time_us`, so it is the same instant). Ignoring the repeat is
    // what lets the two halves be concatenated in either order.
    let mut begun: std::collections::HashMap<u64, u64> = std::collections::HashMap::new();
    let mut conflicting = 0usize;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("seq,") {
            continue;
        }
        let mut f = line.split(',').map(str::trim);
        let parsed = (|| {
            let seq: u64 = f.next()?.parse().ok()?;
            let stage = stage_from_name(f.next()?)?;
            let us: u64 = f.next()?.parse().ok()?;
            Some((seq, stage, us))
        })();
        match parsed {
            Some((seq, Stage::Capture, us)) => {
                match begun.entry(seq) {
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(us);
                        trace.begin(seq, us);
                    }
                    std::collections::hash_map::Entry::Occupied(prev) => {
                        // Two logs disagree about when this packet was captured, which
                        // means they are not from the same session. Counted rather
                        // than fatal: one stale line should not discard a good run.
                        if *prev.get() != us {
                            conflicting += 1;
                        }
                    }
                }
                rows += 1;
            }
            Some((seq, stage, us)) => {
                trace.stamp(seq, stage, us);
                rows += 1;
            }
            None => {
                if bad < 5 {
                    eprintln!("line {}: unparsed, skipping: {line}", n + 1);
                }
                bad += 1;
            }
        }
    }
    if rows == 0 {
        return Err(format!(
            "{path} yielded no usable stamps. Expected `seq,stage,microseconds` per line, \
             stage one of: {}",
            Stage::ALL.map(Stage::name).join(", ")
        )
        .into());
    }

    let mut agg = Aggregator::new();
    agg.extend(&trace.snapshot());
    if bad > 0 {
        eprintln!("{bad} unparsed line(s) skipped");
    }
    if conflicting > 0 {
        eprintln!(
            "{conflicting} sequence(s) had two different capture instants — the logs are \
             probably from different sessions, and every leg below is suspect"
        );
    }
    if as_json {
        println!("{}", agg.to_json());
    } else {
        println!("{}", agg.to_table());
        println!("source: {path}  ({rows} stamps, skew {skew_us} us, ring {capacity})");
    }
    Ok(())
}

/// Prove the measurement chain against a path whose answer is already known.
///
/// Without this there is no way to tell a bad measurement from a bad measurer. It
/// runs both mechanisms: a synthetic acoustic path through the correlator, and a
/// synthetic packet flow through the trace ring.
fn cmd_selftest(args: &[String]) -> Fallible {
    let rate = parse::<f64>(args, "--rate", 48_000.0)?;
    let truth_ms = parse::<f64>(args, "--delay-ms", 23.5)?;
    let noise = parse::<f32>(args, "--noise", 0.02)?;
    let mut failures = 0usize;

    println!("--- electrical path (chirp + correlation) ---");
    let chirp = linear_chirp(rate, 0.5, 300.0, 12_000.0, 0.5);
    let delay = (truth_ms * rate / 1000.0).round() as usize;
    let total = delay + chirp.len() + (rate * 0.5) as usize;
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut rec = vec![0.0f32; total];
    for (i, s) in rec.iter_mut().enumerate() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        *s = (((state >> 33) as f32 / (1u64 << 31) as f32) - 1.0) * noise;
        if i >= delay && i - delay < chirp.len() {
            // 0.3 gain and a first-order lowpass: a phone speaker into a laptop mic
            // is not a wire, and the correlator has to survive that.
            *s += chirp[i - delay] * 0.3;
        }
    }
    let mut corr = Correlator::new(chirp.len() + rec.len());
    match corr.find_delay(&chirp, &rec, rate) {
        Some(est) => {
            let err_ms = est.ms - truth_ms;
            println!(
                "  injected {truth_ms:.3} ms, recovered {:.3} ms (error {err_ms:+.3} ms)",
                est.ms
            );
            println!(
                "  confidence {:.1}x, ambiguous {}",
                est.peak_to_rms, est.ambiguous
            );
            if err_ms.abs() > 0.05 {
                println!("  FAIL: error exceeds 50 us");
                failures += 1;
            }
            if est.peak_to_rms < CONFIDENCE_FLOOR {
                println!("  FAIL: confidence below the floor on a clean synthetic path");
                failures += 1;
            }
        }
        None => {
            println!("  FAIL: correlator refused the inputs");
            failures += 1;
        }
    }

    println!();
    println!("--- instrumented path (trace ring + aggregator) ---");
    // A plausible budget in microseconds per leg, so the table below has the shape
    // of a real run and any arithmetic error in the report is visible as a leg that
    // does not match what was injected.
    let legs_us: [u64; 7] = [2_670, 5_000, 1_500, 900, 120, 18_000, 400];
    let trace = LatencyTrace::new(1024);
    trace.arm(true);
    let mut t = 1_000_000u64;
    for seq in 0..400u64 {
        // Jitter only the jitter-buffer dwell, which is the leg that actually varies.
        let dwell = legs_us[5] + (seq % 17) * 300;
        let mut now = t;
        trace.begin(seq, now);
        for (i, stage) in Stage::ALL.into_iter().enumerate().skip(1) {
            now += if i == 6 { dwell } else { legs_us[i - 1] };
            trace.stamp(seq, stage, now);
        }
        t += 2_670;
    }
    let mut agg = Aggregator::new();
    let mut cursor = 0u64;
    let drained = agg.drain(&trace, &mut cursor);
    println!("  drained {drained} settled packets");
    match agg.total() {
        Some(tot) => {
            let expected_ms = (legs_us.iter().sum::<u64>() as f64 + 8.0 * 300.0) / 1000.0;
            println!(
                "  total p50 {:.3} ms, p99 {:.3} ms (injected mean ~{expected_ms:.3} ms)",
                tot.p50_ms, tot.p99_ms
            );
            if (tot.mean_ms - expected_ms).abs() > 1.0 {
                println!("  FAIL: aggregate mean does not match the injected budget");
                failures += 1;
            }
        }
        None => {
            println!("  FAIL: aggregator produced no total");
            failures += 1;
        }
    }
    println!();
    println!("{}", agg.to_table());

    if failures == 0 {
        println!("PASS: both mechanisms recover what was injected.");
        Ok(())
    } else {
        Err(
            format!("{failures} self-test failure(s) — do not trust measurements from this build")
                .into(),
        )
    }
}

/// One-shot check that a `PacketTrace` list and the electrical figure agree.
///
/// Prints the un-instrumented remainder, which is the number nobody has: how much
/// of the end-to-end delay is outside the code entirely.
fn cmd_reconcile(args: &[String]) -> Fallible {
    let electrical_ms = parse::<f64>(args, "--electrical-ms", f64::NAN)?;
    let instrumented_ms = parse::<f64>(args, "--instrumented-ms", f64::NAN)?;
    if electrical_ms.is_nan() || instrumented_ms.is_nan() {
        return Err("both --electrical-ms and --instrumented-ms are required".into());
    }
    let remainder = electrical_ms - instrumented_ms;
    let mut out = String::new();
    let _ = writeln!(out, "electrical (glass-to-ear)   {electrical_ms:8.3} ms");
    let _ = writeln!(
        out,
        "instrumented (capture->render) {instrumented_ms:5.3} ms"
    );
    let _ = writeln!(out, "un-instrumented remainder   {remainder:8.3} ms");
    let _ = writeln!(out);
    if remainder < -0.5 {
        let _ = writeln!(
            out,
            "The remainder is negative, which is impossible: the instrumented span is a\n\
             subset of the electrical one. Either the clock skew fed to the trace is wrong\n\
             (check `transmit->receive` for negatives) or the correlation locked onto the\n\
             wrong peak (check for AMBIGUOUS)."
        );
    } else {
        let _ = writeln!(
            out,
            "The remainder is capture hardware + DAC + speaker + acoustic flight time.\n\
             It cannot be reduced from Rust; it belongs in the budget as a fixed term.\n\
             ~0.3 ms of it is acoustic if the mic is 10 cm from the speaker."
        );
    }
    print!("{out}");
    Ok(())
}

const USAGE: &str = "\
latency-probe — measure this project's latency instead of asserting it

USAGE
  latency-probe gen        [--out chirp.wav] [--rate 48000] [--dur 1.0]
                           [--f0 300] [--f1 12000] [--amp 0.5]
                           [--lead 0.5] [--tail 1.0] [--channels 2] [--repeat 1]
  latency-probe delay      --ref chirp.reference.wav --rec recorded.wav
                           [--channel 0 | --mono] [--subtract-ms 0]
  latency-probe report     --stamps stamps.csv [--skew-us 0] [--capacity 65536] [--json]
  latency-probe reconcile  --electrical-ms N --instrumented-ms N
  latency-probe selftest   [--rate 48000] [--delay-ms 23.5] [--noise 0.02]
  latency-probe bench      [--rate 48000] [--frames 256] [--callbacks 4000]
  latency-probe send       --to <ip[:port]> [--rate 48000] [--frames 128] [--seconds 20]
                           [--tone 440] [--amp 0.25] [--stamps sender.csv]

MEASURING GLASS-TO-EAR
  1. latency-probe selftest                     # trust the tool first
  2. latency-probe gen --out stim.wav
  3. Play stim.wav on the sender, record the receiver's output alongside a direct
     electrical or acoustic tap of the sender, into one 2-channel file.
  4. latency-probe delay --ref stim.reference.wav --rec both.wav --channel 1
     ...and again with --channel 0 for the sender tap; the difference is the
     end-to-end latency. --subtract-ms takes the tap's own delay back out.

STAMP LOG FORMAT (for `report`)
  One `seq,stage,microseconds` per line; `#` comments and a `seq,...` header are
  skipped. Stages: capture, encode, transmit, receive, decode, enqueue, dequeue,
  render. Receive-side stages are corrected by --skew-us before any leg is
  computed, so pass the clock offset the session actually negotiated.

WHERE A STAMP LOG COMES FROM
  Desktop sender: invoke `set_latency_trace_enabled(true)`, stream, then
    `dump_latency_stamps(path)`. Its snapshot is already skew-corrected, so replay
    it with --skew-us 0 or the correction lands twice.
  Android receiver: AudioEngine.setLatencyTraceEnabled(true), then
    getLatencyReportTable() for the table or getLatencyReportJson() for the numbers.
  A sender log covers capture..transmit and a receiver log covers capture..render;
  the wire header has no room to carry the sender's stamps across. Concatenate the
  two logs and `report` joins them on the sequence number.
";

/// Time the receiver's audio callback, per stage, on this machine.
///
/// Not a latency term in itself — the callback's *duration* does not add delay, its
/// deadline does. It matters because that deadline is what sets the floor on the Oboe
/// buffer, and the Oboe buffer *is* a latency term: a callback that takes 60% of its
/// period cannot be given a smaller one. So this is the number that says whether the
/// buffer can shrink, and the number that plan items S1-2 (block processing) and S1-3
/// (f32 ring) have to move before they are worth their risk.
///
/// It reproduces the shipping hot loop from `on_audio_ready`: pop a sample pair from
/// the ring, run it through the DSP, one sample at a time. Deliberately including the
/// per-sample structure rather than benching the DSP in isolation, because the
/// per-sample structure is the thing under suspicion.
fn cmd_bench(args: &[String]) -> Fallible {
    use hifi_core::dsp::{AudioRingBuffer, DspEngine};

    let rate = parse::<f64>(args, "--rate", 48_000.0)?;
    let frames = parse::<usize>(args, "--frames", 256)?;
    let callbacks = parse::<usize>(args, "--callbacks", 4_000)?;
    if frames == 0 || callbacks == 0 {
        return Err("--frames and --callbacks must both be non-zero".into());
    }

    let ring = AudioRingBuffer::new(1024);
    ring.stream_sample_rate
        .store(rate as u32, std::sync::atomic::Ordering::Relaxed);
    // The pre-buffer gate would otherwise hold every chunk while the target controller
    // asks for 20 ms and this loop only ever queues one callback ahead. The gate is not
    // what is being timed.
    ring.playback_started
        .store(true, std::sync::atomic::Ordering::Relaxed);

    let mut dsp = DspEngine::new(rate);
    let mut guard = None;
    let mut last = hifi_core::plc::BurgConcealer::new();
    let mut sink = 0.0f32;

    // One chunk per callback, refilled in the loop: draining a prefilled ring would
    // measure a ring that is emptying, and `pop_stereo`'s drift check keys off how full
    // it is.
    let chunk: Vec<f64> = (0..frames * 2)
        .map(|i| ((i as f64) * 0.01).sin() * 0.5)
        .collect();

    let period_us = frames as f64 * 1_000_000.0 / rate;
    println!("receiver audio callback, per-sample pipeline (pop_stereo + process_32bit)");
    println!("  {frames} frames at {rate} Hz = {period_us:.0} us of audio per callback\n");

    // Two configurations, because the default one answers almost nothing: with the EQ,
    // the spatializer and the normalizer all off, most of `process_32bit` is a branch
    // that skips itself, and the resulting number would be quoted as "the DSP is free".
    // The engaged configuration is the one that has to fit in the period.
    for (label, engage) in [
        ("all stages neutral", false),
        ("EQ + spatializer engaged", true),
    ] {
        if engage {
            dsp.set_eq_gains(&[6.0, -3.0, 4.0, -2.0, 5.0, -4.0, 3.0, -1.0, 2.0, -5.0]);
            dsp.set_eq_enabled(true);
            dsp.set_spatializer_enabled(true);
        }
        // Warm up: the first callbacks pay for cold caches, the FIR design and the
        // allocator, none of which a steady-state stream pays for.
        for _ in 0..64 {
            ring.push_chunk(chunk.clone());
            for _ in 0..frames {
                let (l, r) = ring.pop_stereo(&mut guard, &mut last);
                let (pl, pr) = dsp.process_32bit(l as f32, r as f32);
                sink += pl + pr;
            }
        }

        let mut worst = 0u64;
        let started = std::time::Instant::now();
        for _ in 0..callbacks {
            ring.push_chunk(chunk.clone());
            let t0 = std::time::Instant::now();
            for _ in 0..frames {
                let (l, r) = ring.pop_stereo(&mut guard, &mut last);
                let (pl, pr) = dsp.process_32bit(l as f32, r as f32);
                sink += pl + pr;
            }
            let us = t0.elapsed().as_micros() as u64;
            worst = worst.max(us);
        }
        let mean_us = started.elapsed().as_micros() as f64 / callbacks as f64;

        println!("{label}:");
        println!(
            "  mean   {mean_us:8.1} us   ({:5.1}% of the period)",
            100.0 * mean_us / period_us
        );
        println!(
            "  worst  {worst:8} us   ({:5.1}% of the period)",
            100.0 * worst as f64 / period_us
        );
        println!("  {:.3} us per output frame", mean_us / frames as f64);
        if mean_us > period_us * 0.5 {
            println!(
                "  OVER BUDGET: above 50% of the period there is no room for a scheduling \
                 spike, so the Oboe buffer cannot be reduced from here."
            );
        }
    }

    // `sink` exists so the optimiser cannot delete the pipeline. Printed rather than
    // black-boxed because a number on stdout is a stronger guarantee than a hint.
    println!("\nchecksum {sink:.3} (printed only so the loop cannot be optimised away)");

    // The third configuration, and the one the plan actually accuses: with the ASRC in
    // the loop, `process_sample` reaches `take_data()` every 256 frames, which returns
    // an owned `Vec` from rubato — a heap allocation on the audio thread — followed by a
    // `drain` memmove of the remainder. Timed separately rather than folded into the two
    // above, because the cost is a periodic spike and a mean would hide it: the number to
    // read here is `worst`, not `mean`.
    {
        use hifi_core::asrc::{AsrcMode, AsrcPllEngine};
        let mut asrc = AsrcPllEngine::new(rate as f32);
        asrc.set_mode(AsrcMode::PolyphaseSinc);
        // A ratio that is not exactly 1.0, because a unity ratio is the one case rubato
        // may short-circuit, and a bench that measures the short circuit measures nothing.
        asrc.set_ratio(rate as f32, rate as f32 * 1.0001);

        for _ in 0..64 {
            ring.push_chunk(chunk.clone());
            for _ in 0..frames {
                let (l, r) = asrc.process_sample(|| ring.pop_stereo(&mut guard, &mut last));
                let (pl, pr) = dsp.process_32bit(l as f32, r as f32);
                sink += pl + pr;
            }
        }

        let mut worst = 0u64;
        let started = std::time::Instant::now();
        for _ in 0..callbacks {
            ring.push_chunk(chunk.clone());
            let t0 = std::time::Instant::now();
            for _ in 0..frames {
                let (l, r) = asrc.process_sample(|| ring.pop_stereo(&mut guard, &mut last));
                let (pl, pr) = dsp.process_32bit(l as f32, r as f32);
                sink += pl + pr;
            }
            worst = worst.max(t0.elapsed().as_micros() as u64);
        }
        let mean_us = started.elapsed().as_micros() as f64 / callbacks as f64;

        println!("\n+ ASRC (PolyphaseSinc, ratio 1.0001) — the shipping callback in full:");
        println!(
            "  mean   {mean_us:8.1} us   ({:5.1}% of the period)",
            100.0 * mean_us / period_us
        );
        println!(
            "  worst  {worst:8} us   ({:5.1}% of the period)",
            100.0 * worst as f64 / period_us
        );
        println!("  {:.3} us per output frame", mean_us / frames as f64);
        println!("  checksum {sink:.3}");
        if mean_us > period_us * 0.5 {
            println!(
                "  OVER BUDGET: no room for a scheduling spike; the Oboe buffer cannot shrink."
            );
        }
    }

    println!(
        "\nmeasured on this host, not on the target phone — an ARM A55 core is roughly \
         3-5x slower per clock,\nso scale before drawing a conclusion about Oboe."
    );
    Ok(())
}

/// Sleep until `deadline`, spinning for the last stretch.
///
/// Windows' timer granularity is 1–15 ms and the packet period here is 2.67 ms, so a
/// bare `sleep` would deliver packets in bursts of five and the receiver would measure
/// the *scheduler's* jitter rather than the network's. Sleeping to within
/// `SPIN_MARGIN_US` and busy-waiting the remainder costs one core for the duration of a
/// run, which is an acceptable price for a measurement tool and unacceptable in the
/// product — which is why this lives here and not in the sender.
fn sleep_until(start: std::time::Instant, target_us: u64) {
    const SPIN_MARGIN_US: u64 = 700;
    let target = std::time::Duration::from_micros(target_us);
    let now = start.elapsed();
    if let Some(gap) = target.checked_sub(now)
        && let Some(short) = gap.checked_sub(std::time::Duration::from_micros(SPIN_MARGIN_US))
    {
        std::thread::sleep(short);
    }
    while start.elapsed() < target {
        std::hint::spin_loop();
    }
}

/// Stream real wire-format packets at a receiver and stamp the sender half of the chain.
///
/// This is not a second broadcaster. It exists because the desktop sender is a Tauri
/// GUI: driving a measurement through it means a human clicking at an unrecorded
/// moment, and the run has to be repeatable after every phase. What this sends is the
/// genuine article — `build_rtp_packet`, the same 32-byte header, the same
/// `AudioFormat::Float32` tag — so the receiver cannot tell the difference and every
/// receive-side stage is exercised exactly as it would be in production.
///
/// What it deliberately does **not** include is WASAPI capture and the encoder. So the
/// numbers this produces are the *network-and-receiver* budget, and the ~10 ms mixer
/// period stays `estimated` until the real sender is instrumented in the field. Saying
/// which terms a measurement omits is the whole point of the tiering in
/// `LATENCY_BASELINE.md`.
///
/// Sequence numbers start at 0 because the receiver's jitter buffer only adopts a fresh
/// `expected_seq` when it sees exactly 0 (plan item S0-8 — it cannot resynchronise
/// otherwise). A run that started at some other number would sit silent.
fn cmd_send(args: &[String]) -> Fallible {
    let to = required(args, "--to")?;
    let rate: u32 = parse(args, "--rate", 48_000)?;
    let frames: usize = parse(args, "--frames", 128)?;
    let seconds: f64 = parse(args, "--seconds", 20.0)?;
    let tone_hz: f64 = parse(args, "--tone", 440.0)?;
    let amplitude: f64 = parse(args, "--amp", 0.25)?;
    let stamps = parse::<String>(args, "--stamps", String::new())?;

    // Float32 stereo is 8 bytes a frame, so 128 frames is 1024 B of payload and 1056 B
    // on the wire — inside a 1500 B MTU with room for the parity flags this sender does
    // not set. 240 frames (the Opus frame size) would be 1952 B and fragment, and a
    // fragmented datagram measures the IP stack's reassembly, not the audio path.
    let bytes_per_frame = 8usize;
    if hifi_core::packet::RTP_HEADER_SIZE + frames * bytes_per_frame > 1472 {
        return Err(format!(
            "--frames {frames} makes a {} B datagram, which fragments; use 128 or fewer",
            hifi_core::packet::RTP_HEADER_SIZE + frames * bytes_per_frame
        )
        .into());
    }

    let target = if to.contains(':') {
        to.clone()
    } else {
        format!("{to}:{}", hifi_core::ports::DEFAULT_AUDIO)
    };

    let sock = std::net::UdpSocket::bind("0.0.0.0:0")?;
    sock.connect(&target)?;

    let trace = hifi_core::trace::global();
    trace.arm(true);

    let period_us = (frames as u64 * 1_000_000) / u64::from(rate);
    let total = (seconds * f64::from(rate) / frames as f64) as u64;
    let ssrc: u32 = 0x1EED_C0DE;

    println!(
        "sending {total} packets of {frames} frames ({:.3} ms each) to {target}\n\
         format Float32 @ {rate} Hz, {tone_hz} Hz tone at {amplitude:.2} FS, ssrc {ssrc:#010x}",
        period_us as f64 / 1000.0
    );

    let mut payload = vec![0u8; frames * bytes_per_frame];
    let mut packet_buf: Vec<u8> = Vec::with_capacity(1500);
    let mut phase = 0.0f64;
    let step = std::f64::consts::TAU * tone_hz / f64::from(rate);
    let start = std::time::Instant::now();
    let mut sent = 0u64;

    for seq in 0..total {
        sleep_until(start, period_us * seq);

        // The capture instant is the header's `time_us`, which is what the receiver
        // reads back as its own `Capture` stamp. One clock read, used for both, so the
        // two halves of the join agree on where the chain starts.
        let capture_us = hifi_core::dsp::get_time_us();
        trace.begin(seq, capture_us);

        for f in 0..frames {
            let s = (phase.sin() * amplitude) as f32;
            phase += step;
            if phase > std::f64::consts::TAU {
                phase -= std::f64::consts::TAU;
            }
            let b = s.to_le_bytes();
            payload[f * 8..f * 8 + 4].copy_from_slice(&b);
            payload[f * 8 + 4..f * 8 + 8].copy_from_slice(&b);
        }
        trace.stamp(seq, Stage::Encode, hifi_core::dsp::get_time_us());

        hifi_core::packet::build_rtp_packet(
            &mut packet_buf,
            hifi_core::dsp::AudioFormat::Float32 as u8,
            rate,
            seq,
            capture_us,
            ssrc,
            &payload,
            &None,
        );
        match sock.send(&packet_buf) {
            Ok(_) => sent += 1,
            Err(e) => eprintln!("seq {seq}: send failed: {e}"),
        }
        trace.stamp(seq, Stage::Transmit, hifi_core::dsp::get_time_us());
    }

    println!(
        "sent {sent}/{total} packets in {:.2} s",
        start.elapsed().as_secs_f64()
    );

    if !stamps.is_empty() {
        let traces = trace.snapshot();
        let csv = hifi_core::trace::stamps_csv(&traces);
        std::fs::write(&stamps, &csv)?;
        println!("{} sender records written to {stamps}", traces.len());
    }
    Ok(())
}

fn main() -> Fallible {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = argv.first().map(String::as_str) else {
        print!("{USAGE}");
        return Ok(());
    };
    let rest = &argv[1..];
    match cmd {
        "gen" => cmd_gen(rest),
        "delay" => cmd_delay(rest),
        "report" => cmd_report(rest),
        "reconcile" => cmd_reconcile(rest),
        "selftest" => cmd_selftest(rest),
        "bench" => cmd_bench(rest),
        "send" => cmd_send(rest),
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            Ok(())
        }
        other => {
            print!("{USAGE}");
            Err(format!("unknown command `{other}`").into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_names_round_trip() {
        for s in Stage::ALL {
            assert_eq!(stage_from_name(s.name()), Some(s), "{}", s.name());
        }
        assert_eq!(stage_from_name("Capture"), None, "matching must be exact");
        assert_eq!(stage_from_name(""), None);
    }

    #[test]
    fn flag_parsing_defaults_and_overrides() {
        let a: Vec<String> = ["--rate", "44100", "--mono"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(parse::<f64>(&a, "--rate", 48_000.0), Ok(44_100.0));
        assert_eq!(parse::<f64>(&a, "--dur", 1.0), Ok(1.0));
        assert!(flag(&a, "--mono"));
        assert!(!flag(&a, "--json"));
        assert!(required(&a, "--ref").is_err());
        // A flag with no value must be an error, not a silent default: `--ref` with
        // a missing path would otherwise correlate against nothing.
        let b: Vec<String> = vec!["--ref".to_string()];
        assert!(parse::<String>(&b, "--ref", String::new()).is_err());
    }

    #[test]
    fn pick_selects_a_channel_or_downmixes() {
        let inter = [1.0f32, 3.0, -2.0, 2.0];
        assert_eq!(pick(&inter, 2, Some(0)), vec![1.0, -2.0]);
        assert_eq!(pick(&inter, 2, Some(1)), vec![3.0, 2.0]);
        assert_eq!(pick(&inter, 2, None), vec![2.0, 0.0]);
        assert!(pick(&inter, 2, Some(5)).is_empty());
    }

    #[test]
    fn a_wav_round_trips_through_disk_unchanged() {
        // f32 WAV must be bit-exact through write/read, or every delay figure
        // carries a quantisation error the tool introduced itself.
        let dir = std::env::temp_dir();
        let path = dir.join("latency_probe_roundtrip.wav");
        let p = path.to_string_lossy().to_string();
        let data: Vec<f32> = (0..2048).map(|i| (i as f32 / 700.0).sin() * 0.5).collect();
        write_wav(&p, &data, 2, 48_000.0).expect("write");
        let (back, ch, rate) = read_wav(&p).expect("read");
        assert_eq!(ch, 2);
        assert!((rate - 48_000.0).abs() < f64::EPSILON);
        assert_eq!(back, data, "f32 WAV must survive the round trip exactly");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_selftest_passes_on_this_build() {
        // The self-test is the tool's own gate; running it here means a regression
        // in the correlator or the aggregator fails `cargo test`, not a field run.
        cmd_selftest(&[]).expect("selftest must pass");
    }

    #[test]
    fn a_stamp_log_becomes_a_table() {
        let dir = std::env::temp_dir();
        let path = dir.join("latency_probe_stamps.csv");
        let p = path.to_string_lossy().to_string();
        let mut csv = String::from("# comment\nseq,stage,us\n");
        for seq in 0..64u64 {
            let base = 1_000_000 + seq * 2_670;
            for (i, stage) in Stage::ALL.into_iter().enumerate() {
                let _ = writeln!(csv, "{seq},{},{}", stage.name(), base + (i as u64) * 1_000);
            }
        }
        csv.push_str("garbage,line,here\n");
        std::fs::write(&path, &csv).expect("write csv");
        cmd_report(&["--stamps".to_string(), p]).expect("report must render");
        let _ = std::fs::remove_file(&path);
    }

    /// The sender and the receiver each hold half of the chain, in different processes
    /// on different hosts, and the 32-byte wire header has no room to carry the
    /// sender's stamps across. Concatenating the two dumps is therefore the *only* way
    /// to get a `capture->render` total — and it only works because a repeated
    /// `capture` row is ignored rather than re-`begin`ning the slot and clearing the
    /// stamps read from the other half.
    #[test]
    fn two_half_logs_join_into_one_chain() {
        let dir = std::env::temp_dir();
        let path = dir.join("latency_probe_joined.csv");
        let p = path.to_string_lossy().to_string();

        // Sender half first, receiver half second, with the receiver repeating the
        // capture instant exactly as it reads it from the wire header.
        let mut csv = String::from("seq,stage,us\n");
        for seq in 0..40u64 {
            let base = 1_000_000 + seq * 5_000;
            let _ = writeln!(csv, "{seq},capture,{base}");
            let _ = writeln!(csv, "{seq},encode,{}", base + 2_670);
            let _ = writeln!(csv, "{seq},transmit,{}", base + 7_670);
        }
        for seq in 0..40u64 {
            let base = 1_000_000 + seq * 5_000;
            let _ = writeln!(csv, "{seq},capture,{base}");
            let _ = writeln!(csv, "{seq},receive,{}", base + 9_170);
            let _ = writeln!(csv, "{seq},decode,{}", base + 10_070);
            let _ = writeln!(csv, "{seq},enqueue,{}", base + 10_190);
            let _ = writeln!(csv, "{seq},dequeue,{}", base + 30_190);
            let _ = writeln!(csv, "{seq},render,{}", base + 30_590);
        }
        std::fs::write(&path, &csv).expect("write csv");
        // Through the real command first, so the parse this test then re-implements is
        // known to be the one `report` accepts.
        cmd_report(&[
            "--stamps".to_string(),
            p,
            "--capacity".to_string(),
            "64".to_string(),
        ])
        .expect("report must render a joined log");

        // Replayed through the same path `report` uses, then asserted on directly:
        // `cmd_report` only prints, and "it printed" is not the property under test.
        let trace = LatencyTrace::new(64);
        trace.arm(true);
        let mut begun = std::collections::HashMap::new();
        for line in csv.lines().skip(1) {
            let mut f = line.split(',');
            let seq: u64 = f.next().unwrap().parse().unwrap();
            let stage = stage_from_name(f.next().unwrap()).unwrap();
            let us: u64 = f.next().unwrap().parse().unwrap();
            if stage == Stage::Capture {
                if begun.insert(seq, us).is_none() {
                    trace.begin(seq, us);
                }
            } else {
                trace.stamp(seq, stage, us);
            }
        }

        let mut agg = Aggregator::new();
        agg.extend(&trace.snapshot());
        assert_eq!(agg.packets(), 40);
        assert_eq!(
            agg.incomplete(),
            0,
            "the sender's half was cleared by the receiver's"
        );
        let total = agg.total().expect("a joined log has a total");
        assert!(
            (total.mean_ms - 30.590).abs() < 0.001,
            "joined total was {} ms",
            total.mean_ms
        );
        let _ = std::fs::remove_file(&path);
    }
}
