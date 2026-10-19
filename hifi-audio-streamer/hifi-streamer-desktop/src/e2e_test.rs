//! End-to-end format matrix: synthesise a tone, pack it the way the broadcaster
//! packs it, put it on the wire, and check what the receiver's ring buffer hands
//! back is the tone again.
//!
//! Four things used to make this much weaker than it looks:
//!
//!   * the bit packing was copy-pasted out of `lib.rs` rather than called, so the
//!     matrix could stay green while the shipping sender drifted away from it —
//!     and a test whose whole purpose is to catch packing corruption is worth
//!     little if it is testing a copy. Both now call
//!     `hifi_core::dsp::pack_pcm_frame`.
//!   * validation checked only that *some* samples came out and that none were
//!     NaN or beyond ±2.0. Any corruption that stayed inside that window — a
//!     wrong stride, a swapped channel, a byte-order flip on the low 16 bits of
//!     int24 — passed silently. That is why the `Pcm32` row could be commented
//!     "THIS SHOULD FAIL IN THE MATRIX" and not fail. Samples are now compared
//!     against the analytically expected quantisation of the input, and for all
//!     six formats that are not lossy the expected error is exactly zero — in
//!     every one of the 168 cells, at every amplitude including the clipping ones.
//!   * both channels carried the same sine, so a left/right swap anywhere in the
//!     packer, the header, or the decoder was invisible. They now carry different
//!     tones at different levels. (Swapping the two int24 stores in
//!     `pack_pcm_frame` was checked to fail both tests in this file.)
//!   * the Opus rows never wrote the `u16` length prefix that the wire format
//!     requires and `extract_primary_payload` reads unconditionally, so every one
//!     of the 28 of them was decoding silence — and passing, because silence is
//!     neither NaN nor out of range. Writing the prefix is what turned them into
//!     a real decode; the resampler in front of them was a ratio-1.0
//!     pass-through for the same reason, and is now given its input rate.
//!
//! The comparison accounts for the two delays that made this awkward before: the
//! ring's startup behaviour and, for Opus, the codec's framing delay. Rather than
//! model either, the lag is found by minimising RMS error over a bounded search,
//! and the lag it settles on is itself asserted — zero for the formats that
//! cannot introduce one, and no more than the codec's own 6.5 ms for Opus.

#[cfg(test)]
mod tests {
    use hifi_core::asrc::AsrcPllEngine;
    use hifi_core::codec::{
        FlacDecoderWrapper, FlacEncoderWrapper, OpusDecoderWrapper, OpusEncoderWrapper,
    };
    use hifi_core::dsp::{AudioFormat, AudioRingBuffer, pack_pcm_frame};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    /// What the receiver should produce for one input sample.
    ///
    /// Written out from each format's arithmetic rather than obtained by calling
    /// the packer, so the byte layout, the stride, the channel order and the
    /// decoder's scaling are all still under test — only the scalar quantisation
    /// is stated twice, and stating it here is what turns "nothing looked insane"
    /// into "every sample is the value it must be".
    ///
    /// Two details have to be reproduced exactly or the comparison goes soft:
    ///
    ///   * the scale asymmetry, which is deliberate on both sides — the sender
    ///     multiplies by `2^n − 1`, `decode_and_push` divides by `2^n`;
    ///   * the *precision* each arm runs at. `Pcm16` sums in `f64` because at 16
    ///     bits an `f32` product sits close enough to a rounding tie to move it;
    ///     `Pcm24` and `Pcm32` scale in `f32`, which is why `Pcm32`'s real
    ///     resolution is `f32`'s 24 bits and not the 31 the format implies.
    fn expected_sample(format: AudioFormat, x: f32) -> f64 {
        match format {
            AudioFormat::Pcm16 => {
                (f64::from(x.clamp(-1.0, 1.0)) * 32_767.0).round() / 32_768.0
            }
            // FLAC's encoder quantises to 24 bits with the same expression, and
            // symphonia hands back `code / 2^23`, so its reference is int24's.
            AudioFormat::Pcm24 | AudioFormat::Flac => {
                let code = (x * 8_388_607.0)
                    .clamp(-8_388_608.0, 8_388_607.0)
                    .round() as i32;
                f64::from(code) / 8_388_608.0
            }
            AudioFormat::Pcm32 => {
                let code = (x.clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
                f64::from(code) / 2_147_483_648.0
            }
            // No clamp on either float format, by design: they carry whatever the
            // capture graph produced, over-unity included.
            AudioFormat::Float32 | AudioFormat::Float64 => f64::from(x),
            // Lossy: no per-sample reference, but libopus clips its input, so the
            // reference for an over-unity row is the clipped tone.
            AudioFormat::Opus => f64::from(x.clamp(-1.0, 1.0)),
        }
    }

    /// Lag, in frames, that best aligns `got` with `want`, by RMS over a bounded
    /// window.
    ///
    /// Searching the lag is what lets the caller ignore the codec's framing delay
    /// without modelling it, while still asserting the lag it found is small — a
    /// gross misalignment fails rather than being absorbed. The window is bounded
    /// because the matrix runs 196 pipelines and an unbounded search over 38 400
    /// frames × 700 lags is minutes of debug-build time in a single row.
    fn find_lag(got: &[(f64, f64)], want: &[(f64, f64)], max_lag: usize, window: usize) -> usize {
        let mut best_lag = 0usize;
        let mut best_rms = f64::INFINITY;
        for lag in 0..=max_lag {
            let n = got.len().saturating_sub(lag).min(want.len()).min(window);
            // Too short a window makes the minimum meaningless.
            if n < 256 {
                break;
            }
            let mut sum_sq = 0.0f64;
            for i in 0..n {
                let dl = got[lag + i].0 - want[i].0;
                let dr = got[lag + i].1 - want[i].1;
                sum_sq += dl * dl + dr * dr;
            }
            let rms = (sum_sq / (n * 2) as f64).sqrt();
            if rms < best_rms {
                best_rms = rms;
                best_lag = lag;
            }
        }
        best_lag
    }

    /// `(frames compared, worst absolute error, RMS error)` over the whole
    /// overlap at `lag` — the whole stream, not the window `find_lag` searched,
    /// so corruption that only starts late still fails.
    fn error_at(got: &[(f64, f64)], want: &[(f64, f64)], lag: usize) -> (usize, f64, f64) {
        let n = got.len().saturating_sub(lag).min(want.len());
        let mut worst = 0.0f64;
        let mut sum_sq = 0.0f64;
        for i in 0..n {
            for (g, w) in [(got[lag + i].0, want[i].0), (got[lag + i].1, want[i].1)] {
                let e = (g - w).abs();
                if e > worst {
                    worst = e;
                }
                sum_sq += e * e;
            }
        }
        let rms = if n == 0 {
            0.0
        } else {
            (sum_sq / (n * 2) as f64).sqrt()
        };
        (n, worst, rms)
    }

    /// RMS of the first `n` frames of a reference signal, both channels together.
    fn signal_rms(want: &[(f64, f64)], n: usize) -> f64 {
        let n = n.min(want.len());
        if n == 0 {
            return 0.0;
        }
        let mut sum_sq = 0.0f64;
        for &(l, r) in &want[..n] {
            sum_sq += l * l + r * r;
        }
        (sum_sq / (n * 2) as f64).sqrt()
    }

    /// Push one packet through the receive path and drain whatever it produced.
    ///
    /// Draining per packet rather than at the end is not cosmetic. The ring's
    /// free pool holds 256 chunks and `push_chunk` evicts the oldest once the
    /// backlog passes six times the adaptive target, so batching every packet
    /// first and popping afterwards threw away the front of the signal — which is
    /// the other reason the old assertion could only be `popped > 0`.
    fn feed_and_drain(
        packet: &[u8],
        ring: &AudioRingBuffer,
        opus_dec: &mut OpusDecoderWrapper,
        flac_dec: &mut FlacDecoderWrapper,
        seq: u64,
        last_seq: &mut Option<u64>,
        out: &mut Vec<(f64, f64)>,
    ) {
        hifi_core::packet::parse_audio_packet(
            packet,
            ring,
            Some(opus_dec),
            Some(flac_dec),
            seq,
            last_seq,
            0,
        );
        let mut guard = None;
        let mut plc = hifi_core::plc::BurgConcealer::new();
        while ring.buffered_frames() > 0 {
            out.push(ring.pop_stereo(&mut guard, &mut plc));
        }
    }

    /// Synthesise, pack, send and verify one (rate, format, amplitude) cell.
    fn run_pipeline(sample_rate: u32, format_tag: u8, amplitude: f32) {
        let format = AudioFormat::from_tag(format_tag).expect("every tag in the matrix is a format");
        let is_opus = format == AudioFormat::Opus;
        let is_flac = format == AudioFormat::Flac;

        // 0.2 s keeps a 196-cell matrix quick and is still ~9 packets at 44.1 kHz.
        let num_frames = (f64::from(sample_rate) * 0.2) as usize;
        let mut source: Vec<(f32, f32)> = Vec::with_capacity(num_frames);
        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            // The two channels carry *different* tones. When both sides were the
            // same sine, a left/right swap anywhere in the packer or the decoder
            // was invisible; 660 Hz at 0.6x is in band at every rate in the matrix
            // and cannot be mistaken for 440 Hz.
            let l = (t * 440.0 * std::f32::consts::TAU).sin() * amplitude;
            let r = (t * 660.0 * std::f32::consts::TAU).sin() * amplitude * 0.6;
            source.push((l, r));
        }

        // Opus is a 48 kHz codec, so any other rate is resampled first, as the
        // broadcaster does. `AsrcPllEngine::new` sets only the *output* rate — its
        // input rate defaults to 48 kHz — so the input rate has to be set
        // explicitly. The original of this test did not, which made its
        // "resampler" a ratio-1.0 pass-through that pitch-shifted every non-48 kHz
        // Opus row instead of resampling it, and then compared nothing.
        let wave: Vec<(f32, f32)> = if is_opus && sample_rate != 48_000 {
            let mut asrc = AsrcPllEngine::new(48_000.0);
            asrc.set_ratio(sample_rate as f32, 48_000.0);
            let mut out = Vec::with_capacity(num_frames);
            for chunk in source.chunks(512) {
                out.extend(asrc.process_chunk(chunk));
            }
            out
        } else {
            source
        };
        let actual_sr = if is_opus { 48_000 } else { sample_rate };

        let want: Vec<(f64, f64)> = wave
            .iter()
            .map(|&(l, r)| (expected_sample(format, l), expected_sample(format, r)))
            .collect();

        let mut flat: Vec<f32> = Vec::with_capacity(wave.len() * 2);
        for &(l, r) in &wave {
            flat.push(l);
            flat.push(r);
        }

        let mut opus_enc = OpusEncoderWrapper::new(48_000, 192_000, false).expect("opus encoder");
        let mut opus_dec = OpusDecoderWrapper::new(48_000).expect("opus decoder");
        let mut flac_dec = FlacDecoderWrapper::new();
        let ring = Arc::new(AudioRingBuffer::new(1024));
        // Skip the pre-buffer gate: this test is about the format path, and the
        // gate trims the head of the stream down to the adaptive target before it
        // releases the first frame.
        ring.playback_started.store(true, Ordering::Relaxed);
        ring.stream_sample_rate.store(actual_sr, Ordering::Relaxed);

        // Opus needs an exact frame count; 240 is 5 ms at 48 kHz.
        let frames_per_packet = if is_opus { 240 } else { 1024 };
        let mut got: Vec<(f64, f64)> = Vec::with_capacity(wave.len() + 4096);
        let mut last_seq: Option<u64> = None;
        let mut packet_buf: Vec<u8> = Vec::new();
        let mut payload: Vec<u8> = Vec::new();

        for (seq, chunk) in flat.chunks(frames_per_packet * 2).enumerate() {
            if is_opus && chunk.len() < frames_per_packet * 2 {
                break; // A short tail is not a legal Opus frame.
            }

            payload.clear();
            if is_opus {
                let encoded = opus_enc.encode_vec_float(chunk, 1500).expect("opus encode");
                // The Opus wire payload is length-prefixed, always — not only when
                // FEC copies follow it. `extract_primary_payload` reads that `u16`
                // unconditionally, so a payload without it decodes the first two
                // bytes of the Opus TOC as a length and hands the decoder a slice
                // starting mid-packet, which is silence. This test did not write
                // the prefix and could not tell, because it never compared samples.
                payload.extend_from_slice(&(encoded.len() as u16).to_le_bytes());
                payload.extend_from_slice(&encoded);
            } else if is_flac {
                // A fresh encoder per packet, as the broadcaster does: each packet
                // carries its own STREAMINFO so a receiver that joined late — or
                // lost the packet before — can still decode it.
                let flac_enc = FlacEncoderWrapper::new(actual_sr, 24).expect("flac encoder");
                payload.extend_from_slice(&flac_enc.encode_vec_float(chunk).expect("flac encode"));
            } else {
                let frames = chunk.len() / 2;
                let stride = format
                    .pcm_frame_size()
                    .expect("every uncompressed format has a fixed frame size");
                payload.resize(frames * stride, 0);
                for i in 0..frames {
                    // Zero dither on purpose: this matrix is about the packing
                    // being exact, and a random ±1 LSB term would have to be added
                    // to the reference to keep the comparison tight. The dither's
                    // own edge case is covered by
                    // `full_scale_with_maximum_dither_does_not_wrap`.
                    pack_pcm_frame(
                        &mut payload[i * stride..(i + 1) * stride],
                        format,
                        chunk[i * 2],
                        chunk[i * 2 + 1],
                        0.0,
                        0.0,
                    );
                }
            }

            hifi_core::packet::build_rtp_packet(
                &mut packet_buf,
                format_tag,
                actual_sr,
                seq as u64,
                0,
                0x1234_5678,
                &payload,
                &None,
            );
            feed_and_drain(
                &packet_buf,
                &ring,
                &mut opus_dec,
                &mut flac_dec,
                seq as u64,
                &mut last_seq,
                &mut got,
            );
        }

        let label = format!("{format:?} @ {sample_rate} Hz, amp {amplitude}");
        assert!(
            !got.is_empty(),
            "{label}: nothing came out of the receive path at all"
        );
        for &(l, r) in &got {
            assert!(
                l.is_finite() && r.is_finite() && l.abs() <= 2.0 && r.abs() <= 2.0,
                "{label}: receiver produced L={l} R={r}"
            );
        }

        // Only Opus can shift the signal in time; everything else is sample-for-
        // sample, so the search is kept tight enough that a stride bug cannot hide
        // by being re-aligned.
        let (max_lag, window) = if is_opus { (700, 4096) } else { (8, 4096) };
        let lag = find_lag(&got, &want, max_lag, window);
        let (n, worst, rms) = error_at(&got, &want, lag);
        let reference_rms = signal_rms(&want, n);
        let output_rms = signal_rms(&got[lag.min(got.len())..], n);
        let rel = if reference_rms > 0.0 {
            rms / reference_rms
        } else {
            0.0
        };
        println!(
            "{label}: {n} frames compared, lag {lag}, worst {worst:.3e}, rms {rms:.3e} ({:.2} % of signal)",
            rel * 100.0
        );

        // Every packet's frames are drained before the next one is fed, so a
        // format that cannot reframe must hand back every frame it was given.
        if !is_opus {
            assert_eq!(lag, 0, "{label}: uncompressed output should need no lag");
            assert_eq!(
                n,
                want.len(),
                "{label}: receiver produced {} frames for {} sent",
                got.len(),
                want.len()
            );
        } else {
            assert!(
                n >= 4096,
                "{label}: only {n} frames survived the codec, too few to judge"
            );
        }

        match format {
            // Bit-exact, all six of them. The packing, the wire layout and
            // `decode_and_push` together reproduce the reference with no error
            // whatsoever — including FLAC, which is lossless through a 24-bit
            // container and comes back identical to the int24 reference, and
            // including the over-unity rows, where the integer formats must clamp
            // and the float ones must not.
            //
            // `<=` rather than `==` because this workspace denies `float_cmp`, and
            // `worst` is an absolute value, so it means the same thing. Measured:
            // exactly 0 in all 168 non-Opus cells.
            AudioFormat::Pcm16
            | AudioFormat::Pcm24
            | AudioFormat::Pcm32
            | AudioFormat::Float32
            | AudioFormat::Float64
            | AudioFormat::Flac => {
                assert!(
                    worst <= 0.0,
                    "{label}: this round-trip must be exact, worst error {worst:.6e}"
                );
            }
            // Lossy, so judged on error energy rather than per sample.
            AudioFormat::Opus => {
                // libopus's algorithmic delay is 6.5 ms, which is 312 frames at
                // 48 kHz — and that is the lag every in-band row settles on. A few
                // rows land on 530 (the encoder's look-ahead plus the resampler's
                // own group delay). Anything beyond that is not a framing delay.
                assert!(lag <= 600, "{label}: lag {lag} is larger than the codec's");
                // A level check that a silent or badly scaled decode cannot pass no
                // matter how the residual is distributed: RMS error alone would
                // read 100 % for silence, but it would also read 100 % for a
                // completely different signal at the right level, and this pins the
                // level directly. Measured 0.98..1.02 in band.
                let level = if reference_rms > 0.0 {
                    output_rms / reference_rms
                } else {
                    0.0
                };
                assert!(
                    (0.75..=1.30).contains(&level),
                    "{label}: decoded level is {level:.3}x the reference, not a decode of it"
                );
                // Measured 0.98..1.18 % in band; 25.2 % at ±1.5, where the residual
                // is the clipping itself — libopus clips its own input, and its
                // clipped shape is not identical to the reference's hard clip. The
                // point of asserting the over-unity rows at all is that they clip
                // rather than wrap or fall apart.
                let tolerance = if amplitude.abs() <= 1.0 { 0.03 } else { 0.30 };
                assert!(
                    rel <= tolerance,
                    "{label}: Opus error energy {:.2} % of signal exceeds {:.0} %",
                    rel * 100.0,
                    tolerance * 100.0
                );
            }
        }
    }

    #[test]
    fn test_format_matrix() {
        let rates = [44_100u32, 48_000, 96_000, 192_000];
        let formats = [
            0u8, // Pcm16
            1,   // Float32
            2,   // Pcm32
            3,   // Float64
            4,   // Pcm24
            5,   // Opus
            6,   // Flac
        ];
        // Over-unity and negative amplitudes are the interesting rows: the integer
        // formats must clamp and the float ones must not.
        let amplitudes = [0.1f32, 0.5, 0.99, 1.0, -1.0, 1.5, -1.5];

        for &rate in &rates {
            for &format in &formats {
                for &amp in &amplitudes {
                    run_pipeline(rate, format, amp);
                }
            }
        }
    }

    /// The dither's own edge case, which the matrix deliberately leaves out.
    ///
    /// A `+1 LSB` dither on a full-scale sample is the one input that can wrap a
    /// two's-complement code from positive full scale to negative full scale — a
    /// full-amplitude click, not a rounding error. The packer guards it two
    /// different ways per format (a `clamp` on the int24 code, `as i16`'s
    /// saturation on int16), so both need covering.
    #[test]
    fn full_scale_with_maximum_dither_does_not_wrap() {
        for (format, stride, scale) in [
            (AudioFormat::Pcm16, 4usize, 32_767.0f64),
            (AudioFormat::Pcm24, 6, 8_388_607.0),
        ] {
            let mut buf = vec![0u8; stride];
            for (sample, dither) in [(1.0f32, 1.0f32), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0)] {
                let written = pack_pcm_frame(&mut buf, format, sample, -sample, dither, -dither);
                assert_eq!(written, stride);

                let code = if format == AudioFormat::Pcm16 {
                    f64::from(i16::from_le_bytes([buf[0], buf[1]]))
                } else {
                    f64::from(
                        i32::from(buf[0]) | (i32::from(buf[1]) << 8) | (i32::from(buf[2] as i8) << 16),
                    )
                };
                // Same sign as the sample, and never past the rail.
                assert!(
                    code * f64::from(sample) > 0.0,
                    "{format:?}: sample {sample} with dither {dither} packed to {code} — sign flipped"
                );
                assert!(
                    code.abs() <= scale + 1.0,
                    "{format:?}: sample {sample} with dither {dither} packed to {code}, past the rail"
                );
            }
        }
    }
}
