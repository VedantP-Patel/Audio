//! S1-1: proof that the instrumented pipeline actually produces a trace.
//!
//! The stamp sites are scattered across three crates and two threads, and every
//! one of them is gated on `is_armed()`. A gate that is wired wrong, a `begin`
//! that clears a stamp taken before it, or a chunk that reaches the ring without
//! its sequence, all fail the same way: the numbers still look plausible, they
//! are simply not measuring the pipeline. So this drives a real packet through
//! `build_rtp_packet` → `parse_audio_packet` → `pop_stereo` and asserts on the
//! legs rather than on the plumbing.
//!
//! This lives in `tests/` rather than in a `#[cfg(test)]` module because
//! `trace::global()` is a process-wide singleton: arming it from a unit test would
//! arm it for every other test sharing the binary, and their packets would land in
//! the same slots. One integration binary gets its own process.

use hifi_core::dsp::{AudioFormat, AudioRingBuffer};
use hifi_core::trace::{Leg, Stage};

/// A Float32 stereo payload of `frames` frames, from the format tag the sender
/// would have written.
fn float32_payload(frames: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(frames * 8);
    for i in 0..frames {
        let v = (i as f32 * 0.001).sin() * 0.25;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&(-v).to_le_bytes());
    }
    out
}

#[test]
fn a_packet_carries_stamps_from_capture_to_render() {
    let tracer = hifi_core::trace::global();

    // Checked before arming, and in this test rather than its own: `arm` is
    // process-global, so two tests in one binary would race on it. Every stamp site
    // pays for this check, and a rig that records when it should not is a rig that
    // changes what it measures.
    assert!(
        !tracer.is_armed(),
        "the global trace must be disarmed until something arms it"
    );
    {
        let ring = AudioRingBuffer::new(256);
        let mut last_seq = None;
        let mut packet = Vec::new();
        hifi_core::packet::build_rtp_packet(
            &mut packet,
            AudioFormat::Float32 as u8,
            48_000,
            4_242,
            hifi_core::dsp::get_time_us(),
            1,
            &float32_payload(48),
            &None,
        );
        hifi_core::packet::parse_audio_packet(&packet, &ring, None, None, 4_242, &mut last_seq, 0);
        assert!(
            tracer.snapshot().iter().all(|t| t.seq != 4_242),
            "a disarmed trace recorded a packet"
        );
    }

    tracer.arm(true);

    let ring = AudioRingBuffer::new(1024);
    let mut last_seq = None;
    let seq = 7u64;

    // The sender's capture instant, and a receive instant 4 ms later. Both are
    // derived from one real clock read rather than from sleeps: the assertions below
    // are about ordering and attribution, and a test that sleeps to create an
    // interval measures the scheduler.
    // A capture instant 4 ms in the past and a receive instant of *now*: the
    // interval is planted rather than slept for, and it has to be planted in this
    // direction. Dating the receive 4 ms into the future instead would put it after
    // the decode stamp this test cannot control, and the resulting negative
    // `receive->decode` would be the test's own doing rather than a defect.
    let recv_us = hifi_core::dsp::get_time_us();
    let capture_us = recv_us - 4_000;

    let mut packet = Vec::new();
    hifi_core::packet::build_rtp_packet(
        &mut packet,
        AudioFormat::Float32 as u8,
        48_000,
        seq,
        capture_us,
        0xDEAD_BEEF,
        &float32_payload(240),
        &None,
    );

    hifi_core::packet::parse_audio_packet(
        &packet,
        &ring,
        None,
        None,
        seq,
        &mut last_seq,
        recv_us,
    );

    // Open the pre-buffer gate by hand. One packet is 5 ms of audio against a default
    // target of 12 ms — A1 made `record_network_delay` leave the target alone until it
    // has 16 arrivals to form a percentile from, so a single packet no longer moves it
    // — so the gate would hold this packet forever and `pop_stereo` would return
    // silence without ever consuming a chunk. Feeding more packets to satisfy the gate
    // would work too, but the gate is not what this test is about, and the trim loop
    // inside it *discards* chunks — which would silently be why no `Dequeue` stamp
    // appeared.
    ring.playback_started.store(true, std::sync::atomic::Ordering::Relaxed);

    // Drain the ring the way the Oboe callback does, then stamp `Render` as that
    // callback would. There is no Oboe here, so this is the one stamp the test
    // has to stand in for — and `current_chunk_seq` is exactly what the real
    // callback reads to do it, so the attribution path is still under test.
    let mut guard = None;
    let mut plc = hifi_core::plc::BurgConcealer::new();
    let mut frames = 0usize;
    // Bounded, not `while buffered_frames() > 0`: any future change that makes
    // `pop_stereo` decline to consume turns that condition into a hung test rather
    // than a failing one.
    for _ in 0..1_000 {
        if ring.buffered_frames() == 0 {
            break;
        }
        let _ = ring.pop_stereo(&mut guard, &mut plc);
        frames += 1;
    }
    assert_eq!(frames, 240, "the payload did not survive the decode");

    let played = ring.current_chunk_seq();
    assert_eq!(
        played, seq,
        "the ring lost the packet sequence between push and playout"
    );
    tracer.stamp(played, Stage::Render, hifi_core::dsp::get_time_us());

    let traces = tracer.snapshot();
    let t = traces
        .iter()
        .find(|t| t.seq == seq)
        .expect("the packet produced no trace record");

    // What a *receiver's* ring can know, and no more. `Encode` and `Transmit` are
    // stamped in the sender's own ring, in another process, and the 32-byte wire
    // header is fully packed — there is nowhere to carry them across until the
    // protocol gains a version byte (plan item S3-5). `Capture` crosses because it
    // *is* the header's `time_us`.
    //
    // Asserting the exact set rather than `is_complete()` is the point: it pins
    // which stages are expected to be missing, so the day they start arriving the
    // test says so instead of quietly passing.
    let stamped: Vec<&str> = Stage::ALL
        .iter()
        .filter(|s| t.at_us[s.index()].is_some())
        .map(|s| s.name())
        .collect();
    assert_eq!(
        stamped,
        vec!["capture", "receive", "decode", "enqueue", "dequeue", "render"],
        "the receive-side chain is not what the stamp sites should produce"
    );

    // Skew is 0 here (no PING/PONG ran), so the receive-side stamps stay in the
    // clock they were taken in and `capture->receive` is the 4 ms planted above.
    // `transmit->receive` is the leg that would normally carry this, and it cannot
    // be computed at all on the receive side — see the stage set asserted above.
    assert_eq!(
        t.at_us[Stage::Receive.index()].and_then(|r| t.at_us[Stage::Capture.index()].map(|c| r - c)),
        Some(4_000),
        "the planted network interval was not recovered"
    );

    // Every leg both of whose ends are stamped has to be non-negative, which is the
    // property that catches a stamp written into the wrong slot or a stage stamped
    // out of order. Legs touching `Encode`/`Transmit` are `None` here and skipped.
    let mut checked = 0usize;
    for leg in Leg::ALL {
        if let Some(us) = t.leg_us(leg) {
            assert!(us >= 0, "{} went backwards: {us} µs", leg.label());
            checked += 1;
        }
    }
    assert!(checked >= 4, "only {checked} legs were measurable");

    let total = t.total_us().expect("capture and render are both stamped");
    assert!(total >= 4_000, "total {total} µs excludes the network leg");
    assert!(
        total < 5_000_000,
        "total {total} µs is not a latency, it is a clock-domain error"
    );
    assert_eq!(tracer.late_stamps(), 0, "a stamp missed its slot");

    tracer.arm(false);
}
