//! Golden wire vectors: the one place the 32-byte header's meaning is asserted
//! against hand-authored bytes rather than against another copy of the parser.
//!
//! R1. The layout had been restated in four places — `hifi-core/src/packet.rs`
//! (normative), `dsp-kernel/src/fat_kernel.rs`, the desktop hand-parser, and
//! `src/audio/PacketCodec.ts`. The TypeScript one read *every* flag out of byte 0,
//! which on the real wire is the constant RTP `V/P/X/CC` byte `0x90`. So its
//! `hasFec1` was unconditionally true, its payload length unconditionally halved,
//! and its format tag `0x90 & 0x1F = 0x10`, a format that does not exist. It could
//! not have decoded a single real packet, and nothing noticed for the life of the
//! file, because no test ever fed a real packet to it.
//!
//! The structural fix is that the restatements are deleted and this fixture is
//! shared: `tests/fixtures/wire_vectors.json` is loaded here, by
//! `tests/golden_vectors.test.js` against the shipped WebAssembly kernel, and by
//! the node suites. Any implementation that drifts fails against bytes, not
//! against its sibling.
//!
//! The fixture is **hand-authored from the spec and checked in**. There is
//! deliberately no generator in the tree: a fixture produced by the code under
//! test asserts only that the code agrees with itself, which is the exact failure
//! mode being fixed.

#![allow(clippy::float_cmp)] // Tolerances are explicit per vector; see `check_samples`.

use hifi_core::dsp::{decode_and_push, extract_primary_payload, AudioFormat, AudioRingBuffer};
use hifi_core::packet::{sequence_from_header, RtpPacket, RTP_HEADER_SIZE};
use serde_json::Value;

const FIXTURE: &str = include_str!("../../tests/fixtures/wire_vectors.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the wire fixture must be valid JSON")
}

fn bytes(v: &Value, name: &str) -> Vec<u8> {
    hex::decode(v["hex"].as_str().expect("every vector carries `hex`"))
        .unwrap_or_else(|e| panic!("vector {name} has malformed hex: {e}"))
}

/// Pull the samples back out of the ring the way the audio callback does.
///
/// Going through `decode_and_push` rather than a local copy of the decode arms is
/// the point: a mirror here would be a fifth restatement, and it would agree with
/// itself forever.
fn decode_frames(payload: &[u8], format: AudioFormat, frames: usize) -> Vec<(f64, f64)> {
    let ring = AudioRingBuffer::new(64);
    ring.set_target_buffer_ms(12);
    // Same reason as `bit_exactness.rs`: the startup gate trims the queue to the
    // target before the first frame, which is right for a live stream and fatal
    // for an exact comparison.
    ring.playback_started
        .store(true, std::sync::atomic::Ordering::Relaxed);

    decode_and_push(payload, Some(format), &ring, None, None, false, 0);

    let mut guard: Option<(Vec<f64>, usize)> = None;
    let mut plc = hifi_core::plc::BurgConcealer::new();
    (0..frames)
        .map(|_| ring.pop_stereo(&mut guard, &mut plc))
        .collect()
}

#[test]
fn every_golden_vector_parses_to_its_stated_header() {
    let f = fixture();
    assert_eq!(
        f["header_size"].as_u64(),
        Some(RTP_HEADER_SIZE as u64),
        "the fixture and the code must agree on the header size"
    );

    let vectors = f["vectors"].as_array().expect("`vectors` must be an array");
    assert!(
        vectors.len() >= 10,
        "the fixture must cover every format, not a sample of them"
    );

    for v in vectors {
        let name = v["name"].as_str().unwrap_or("<unnamed>");
        let raw = bytes(v, name);
        let e = &v["expect"];

        let pkt = RtpPacket::parse(&raw).unwrap_or_else(|| panic!("vector {name} must parse"));

        assert_eq!(pkt.seq, e["seq"].as_u64().unwrap(), "{name}: sequence");
        assert_eq!(
            u64::from(pkt.ssrc),
            e["ssrc"].as_u64().unwrap(),
            "{name}: ssrc"
        );
        assert_eq!(
            pkt.time_us,
            e["time_us"].as_u64().unwrap(),
            "{name}: time_us"
        );
        assert_eq!(
            u64::from(pkt.format_tag),
            e["format_byte"].as_u64().unwrap(),
            "{name}: whole format byte"
        );
        assert_eq!(
            u64::from(pkt.sample_rate),
            e["sample_rate"].as_u64().unwrap(),
            "{name}: sample rate"
        );
        assert_eq!(
            pkt.payload.len(),
            e["payload_len"].as_u64().unwrap() as usize,
            "{name}: payload length is whatever follows the fixed header — no flag shortens it"
        );

        // `sequence_from_header` is what the hot path calls before committing to a
        // full parse, so it has to agree with the full parse on every vector.
        assert_eq!(
            sequence_from_header(&raw),
            Some(pkt.seq),
            "{name}: the cheap sequence read must match the full parse"
        );

        let format = AudioFormat::from_tag(pkt.format_tag)
            .unwrap_or_else(|| panic!("vector {name} states a legal format"));
        assert_eq!(
            format as u64,
            e["format"].as_u64().unwrap(),
            "{name}: the format comes from the low nibble alone"
        );
    }
}

/// The flag nibble must not reach the decode arm. This is the invariant whose
/// violation is silent: nothing is lost, no counter moves, and the output is
/// full-scale noise at the wrong rate.
#[test]
fn the_high_nibble_never_selects_the_decode_arm() {
    let f = fixture();
    let vectors = f["vectors"].as_array().unwrap();
    let find = |name: &str| {
        vectors
            .iter()
            .find(|v| v["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("the fixture must keep the {name} vector"))
    };

    let plain = find("int16-4-frames");
    let flagged = find("int16-every-high-nibble-flag-set");
    let no_ptp = find("int16-no-ptp");

    // The three differ in the flag nibble and in `time_us`, and in nothing else.
    assert_ne!(
        plain["expect"]["format_byte"], flagged["expect"]["format_byte"],
        "the flagged vector must actually carry different flags, or it tests nothing"
    );

    let reference = {
        let raw = bytes(plain, "int16-4-frames");
        let p = RtpPacket::parse(&raw).unwrap();
        decode_frames(p.payload, AudioFormat::Pcm16, 4)
    };
    assert!(
        reference.iter().any(|(l, _)| l.abs() > 0.1),
        "the reference must carry audio, or the comparison is vacuous"
    );

    for v in [flagged, no_ptp] {
        let name = v["name"].as_str().unwrap();
        let raw = bytes(v, name);
        let p = RtpPacket::parse(&raw).unwrap();
        let format = AudioFormat::from_tag(p.format_tag).unwrap();
        assert_eq!(format, AudioFormat::Pcm16, "{name}: still int16");
        assert_eq!(
            p.payload.len(),
            16,
            "{name}: the payload is not shortened by a flag"
        );
        assert_eq!(
            decode_frames(p.payload, format, 4),
            reference,
            "{name}: the flag nibble changed the decoded audio"
        );
    }
}

#[test]
fn every_pcm_vector_decodes_to_its_stated_samples() {
    let f = fixture();
    for v in f["vectors"].as_array().unwrap() {
        let name = v["name"].as_str().unwrap();
        let e = &v["expect"];
        let Some(expected) = e["samples"].as_array() else {
            continue; // Opus and FLAC carry no expected PCM here.
        };

        let raw = bytes(v, name);
        let pkt = RtpPacket::parse(&raw).unwrap();
        let format = AudioFormat::from_tag(pkt.format_tag).unwrap();
        let payload = extract_primary_payload(pkt.payload, format);

        let frame_size = format
            .pcm_frame_size()
            .unwrap_or_else(|| panic!("{name} states PCM samples for a non-PCM format"));
        let frames = payload.len() / frame_size;
        assert_eq!(
            frames,
            e["frame_count"].as_u64().unwrap() as usize,
            "{name}: frame count is payload length over this format's stride"
        );
        assert_eq!(frames, expected.len(), "{name}: fixture self-consistency");

        let tol = e["tolerance"].as_f64().unwrap();
        let got = decode_frames(payload, format, frames);
        for (i, (frame, want)) in got.iter().zip(expected).enumerate() {
            let wl = want[0].as_f64().unwrap();
            let wr = want[1].as_f64().unwrap();
            assert!(
                (frame.0 - wl).abs() <= tol,
                "{name} frame {i} left: expected {wl}, got {} (tolerance {tol})",
                frame.0
            );
            assert!(
                (frame.1 - wr).abs() <= tol,
                "{name} frame {i} right: expected {wr}, got {} (tolerance {tol})",
                frame.1
            );
        }
    }
}

/// Opus carries its own little-endian `u16` length ahead of the encoded frame.
/// Every other format's primary payload is the whole payload — S0-2 removed the
/// `/2` and `/3` parity splits, and `main-receiver.ts` kept them until R2.
#[test]
fn only_opus_has_an_inner_length_prefix() {
    let f = fixture();
    for v in f["vectors"].as_array().unwrap() {
        let name = v["name"].as_str().unwrap();
        let raw = bytes(v, name);
        let pkt = RtpPacket::parse(&raw).unwrap();
        let format = AudioFormat::from_tag(pkt.format_tag).unwrap();
        let primary = extract_primary_payload(pkt.payload, format);

        match v["expect"]["primary_payload_hex"].as_str() {
            Some(want) => assert_eq!(
                hex::encode(primary),
                want,
                "{name}: the Opus length prefix must be stripped and honoured"
            ),
            None => assert_eq!(
                primary.len(),
                pkt.payload.len(),
                "{name}: nothing but Opus may shorten the primary payload"
            ),
        }
    }
}

/// Malformed and unassigned inputs must be refused, not guessed at. The FLAC and
/// format-7 cases matter most: their payloads are *valid int16*, so an
/// implementation that falls through to a default arm plays them.
#[test]
fn every_reject_vector_is_refused() {
    let f = fixture();
    let rejects = f["rejects"].as_array().expect("`rejects` must be an array");
    assert!(rejects.len() >= 5, "keep the malformed-input coverage");

    for v in rejects {
        let name = v["name"].as_str().unwrap();
        let raw = bytes(v, name);
        let reason = v["reason"].as_str().unwrap_or("");

        match RtpPacket::parse(&raw) {
            None => {
                // Refused at the header, which is the outcome for the runt and the
                // two wrong RTP constants.
                assert!(
                    raw.len() < RTP_HEADER_SIZE || raw[0] != 0x90 || raw[1] != 0x60,
                    "{name} was refused for a reason the fixture does not describe"
                );
                // The cheap read has to agree, or the hot path admits a packet the
                // full parse would have thrown out.
                if raw.len() < RTP_HEADER_SIZE {
                    assert_eq!(
                        sequence_from_header(&raw),
                        None,
                        "{name}: a short buffer must not yield a sequence"
                    );
                }
            }
            Some(pkt) => {
                // A well-formed header can still be undecodable. Both remaining
                // cases are: an unassigned format nibble, and a header with no
                // payload behind it.
                if AudioFormat::from_tag(pkt.format_tag).is_none() {
                    continue;
                }
                assert!(
                    pkt.payload.is_empty(),
                    "{name} parsed and names a legal format, so it must be the \
                     empty-payload case, but it carries {} bytes ({reason})",
                    pkt.payload.len()
                );
            }
        }
    }
}

/// A payload that is not a whole number of frames must contribute only whole
/// frames and must not read past the end. `chunks_exact` gives this, and this test
/// is what stops someone replacing it with a manual index loop.
#[test]
fn a_ragged_payload_yields_only_whole_frames() {
    let f = fixture();
    let v = f["vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"].as_str() == Some("int24-2-frames"))
        .unwrap();
    let raw = bytes(v, "int24-2-frames");

    // int24 is 6 bytes a frame; lop off 1..=5 bytes and the first frame must still
    // decode identically and the partial tail must vanish.
    let full = RtpPacket::parse(&raw).unwrap();
    let first_frame = decode_frames(&full.payload[..6], AudioFormat::Pcm24, 1);

    for trim in 1..=5usize {
        let truncated = &raw[..raw.len() - trim];
        let pkt = RtpPacket::parse(truncated).unwrap();
        let frames = pkt.payload.len() / 6;
        assert_eq!(frames, 1, "trim {trim}: one whole frame survives");
        let got = decode_frames(pkt.payload, AudioFormat::Pcm24, 1);
        assert_eq!(
            got, first_frame,
            "trim {trim}: the surviving frame must be unchanged"
        );
    }
}
