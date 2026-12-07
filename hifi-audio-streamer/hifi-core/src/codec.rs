use opus::{Application, Channels, Decoder, Encoder};

use crate::error::HifiCoreError;

pub struct OpusEncoderWrapper {
    encoder: Encoder,
    /// Whether the encoder is in a mode that actually emits LBRR. See [`Self::new`].
    in_band_fec: bool,
}

/// Above this bitrate Opus runs CELT-only, where LBRR — the redundant copy of the
/// previous frame that "in-band FEC" means — is not produced at all. Requesting it
/// anyway is not free: `set_packet_loss_perc` spends bitrate on robustness the
/// decoder can never claim back.
const MAX_FEC_BITRATE: u32 = 64_000;

impl OpusEncoderWrapper {
    /// `is_low_latency` selects the codec's delay/quality tier, and is the reason
    /// this parameter exists.
    ///
    /// S0-3: it used to be ignored. `Application::Audio` was forced for every
    /// caller, with a comment claiming it kept SILK active "which is required for
    /// in-band FEC" — then `Fullband` and 256 kbit/s were set immediately after,
    /// which puts the encoder in CELT-only, where there is no LBRR to be had. So
    /// the low-latency profile paid `Audio`'s ~6.5 ms lookahead instead of
    /// `RestrictedLowdelay`'s ~2.5 ms, and got nothing for it: the FEC it was
    /// spending that delay on was never encoded, while the receiver's decoder went
    /// on asking for it on every sequence gap.
    ///
    /// Now: low latency means `RestrictedLowdelay` and no FEC. FEC is enabled only
    /// when the bitrate is low enough for SILK to actually emit it — see
    /// [`Self::in_band_fec`], which callers should consult rather than assuming.
    pub fn new(
        sample_rate: u32,
        bitrate: u32,
        is_low_latency: bool,
    ) -> Result<Self, HifiCoreError> {
        let app = if is_low_latency {
            // `opus::Application::LowDelay` is the crate's name for
            // OPUS_APPLICATION_RESTRICTED_LOWDELAY.
            Application::LowDelay
        } else {
            Application::Audio
        };
        let mut encoder = Encoder::new(sample_rate, Channels::Stereo, app)
            .map_err(|e| HifiCoreError::OpusInit(e.to_string()))?;

        // FEC and low latency are mutually exclusive here: `RestrictedLowdelay`
        // disables SILK outright, so there is no mode in which a low-latency stream
        // can carry LBRR.
        let in_band_fec = !is_low_latency && bitrate <= MAX_FEC_BITRATE;

        let _ = encoder.set_bitrate(opus::Bitrate::Bits(bitrate as i32));
        // Wideband keeps the encoder in SILK, which is what produces LBRR. Asking
        // for Fullband here is what silently disabled FEC before.
        let _ = encoder.set_bandwidth(if in_band_fec {
            opus::Bandwidth::Wideband
        } else {
            opus::Bandwidth::Fullband
        });
        let _ = encoder.set_inband_fec(in_band_fec);
        // Zero when FEC is off: a non-zero loss percentage still costs bitrate to
        // redundancy that is never emitted.
        let _ = encoder.set_packet_loss_perc(if in_band_fec { 5 } else { 0 });

        Ok(Self {
            encoder,
            in_band_fec,
        })
    }

    /// Whether this encoder actually emits in-band FEC.
    ///
    /// A receiver should only ask its Opus decoder for FEC data on a sequence gap
    /// if the sender said yes here; otherwise the decode fails and the concealment
    /// path runs anyway, one wasted decode later.
    #[must_use]
    pub fn in_band_fec(&self) -> bool {
        self.in_band_fec
    }

    /// Update the target bitrate in bits per second without recreating the encoder.
    pub fn set_bitrate(&mut self, bitrate: u32) {
        let clamped = bitrate.clamp(24_000, 510_000);
        let _ = self
            .encoder
            .set_bitrate(opus::Bitrate::Bits(clamped as i32));
    }

    pub fn encode_vec_float(
        &mut self,
        input: &[f32],
        max_size: usize,
    ) -> Result<Vec<u8>, HifiCoreError> {
        self.encoder
            .encode_vec_float(input, max_size)
            .map_err(|e| HifiCoreError::OpusEncode(e.to_string()))
    }

    /// Encode one frame into a caller-owned buffer, replacing its contents.
    ///
    /// RT-06: [`Self::encode_vec_float`] allocates a fresh `Vec` for every frame,
    /// and the desktop sender emits a 5 ms Opus frame — 200 a second — from its
    /// capture callback. `malloc` on an audio thread can block on an allocator
    /// lock held by any other thread in the process, which is a glitch, not a
    /// slowdown.
    ///
    /// `out` is grown to `max_size` if it is smaller and then truncated to the
    /// encoded length, so a buffer that has been through this once never
    /// reallocates again. The zero-fill that `resize` performs is not wasted work
    /// worth avoiding: it is a few hundred nanoseconds against an allocator call
    /// with an unbounded tail.
    pub fn encode_float_into(
        &mut self,
        input: &[f32],
        max_size: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), HifiCoreError> {
        if out.len() < max_size {
            out.resize(max_size, 0);
        }
        let written = self
            .encoder
            .encode_float(input, &mut out[..max_size])
            .map_err(|e| HifiCoreError::OpusEncode(e.to_string()))?;
        out.truncate(written);
        Ok(())
    }
}

pub struct OpusDecoderWrapper {
    decoder: Decoder,
}

impl OpusDecoderWrapper {
    pub fn new(sample_rate: u32) -> Result<Self, HifiCoreError> {
        let decoder = Decoder::new(sample_rate, Channels::Stereo)
            .map_err(|e| HifiCoreError::OpusInit(e.to_string()))?;
        Ok(Self { decoder })
    }

    pub fn decode_float(
        &mut self,
        input: &[u8],
        output: &mut [f32],
        fec: bool,
    ) -> Result<usize, HifiCoreError> {
        self.decoder
            .decode_float(input, output, fec)
            .map_err(|e| HifiCoreError::OpusDecode(e.to_string()))
    }
}

pub struct FlacEncoderWrapper {
    encoder: libflac_rs::Encoder,
    header: Vec<u8>,
    /// Quantised interleaved PCM, reused across calls by [`Self::encode_float_into`].
    pcm: Vec<i32>,
}

/// Quantise interleaved `f32` into `pcm`, replacing its contents.
///
/// `.round()` before the cast: `as i32` truncates toward zero, which adds a
/// half-LSB bias to every sample and a two-LSB deadband around silence before
/// FLAC ever sees the data.
fn quantise_into(input: &[f32], bits_per_sample: u32, pcm: &mut Vec<i32>) {
    let (multiplier, min_val) = if bits_per_sample == 24 {
        (8_388_607.0_f32, -8_388_608.0_f32)
    } else {
        (32_767.0_f32, -32_768.0_f32)
    };
    pcm.clear();
    pcm.reserve(input.len());
    for &v in input {
        pcm.push((v * multiplier).clamp(min_val, multiplier).round() as i32);
    }
}

impl FlacEncoderWrapper {
    pub fn new(sample_rate: u32, bits_per_sample: u32) -> Result<Self, HifiCoreError> {
        let config = libflac_rs::EncoderConfig::new(2, bits_per_sample, sample_rate);
        let encoder = libflac_rs::Encoder::new(config);

        // Cache the 42-byte FLAC stream header (fLaC + STREAMINFO block)
        let header = encoder.encode_with_metadata(&[], &[]);

        Ok(Self {
            encoder,
            header,
            pcm: Vec::new(),
        })
    }

    /// Encode one frame into a caller-owned buffer, replacing its contents.
    ///
    /// RT-06, matching [`OpusEncoderWrapper::encode_float_into`]. The desktop
    /// sender calls this from its capture callback, where an allocator call can
    /// block on a lock held by any other thread in the process — a glitch rather
    /// than a slowdown. Of the three allocations the `Vec`-returning entry point
    /// made per frame, this removes two: the quantised PCM scratch is owned by the
    /// encoder and stops reallocating after the first frame, and the header and
    /// frames go straight into `out` instead of into a temporary the caller then
    /// had to copy out of.
    ///
    /// The third is inside `libflac_rs::Encoder::encode_frames`, which returns an
    /// owned `Vec<u8>` and has no in-place entry point; removing it means patching
    /// that crate. It is the one that matters least here — FLAC runs on
    /// 4096-frame chunks, about a dozen a second, against Opus's two hundred.
    pub fn encode_float_into(
        &mut self,
        input: &[f32],
        out: &mut Vec<u8>,
    ) -> Result<(), HifiCoreError> {
        quantise_into(input, self.encoder.config().bits_per_sample, &mut self.pcm);

        // Raw FLAC frame(s), no container headers.
        let frames = self.encoder.encode_frames(&self.pcm);

        // The STREAMINFO header is prepended so symphonia can decode each packet
        // independently.
        out.clear();
        out.reserve(self.header.len() + frames.len());
        out.extend_from_slice(&self.header);
        out.extend_from_slice(&frames);
        Ok(())
    }

    /// As [`Self::encode_float_into`], allocating the result. For tests, examples
    /// and other non-realtime callers; the sender's capture callback uses the
    /// in-place form.
    pub fn encode_vec_float(&self, input: &[f32]) -> Result<Vec<u8>, HifiCoreError> {
        let mut pcm = Vec::new();
        quantise_into(input, self.encoder.config().bits_per_sample, &mut pcm);

        let frames = self.encoder.encode_frames(&pcm);

        let mut res = Vec::with_capacity(self.header.len() + frames.len());
        res.extend_from_slice(&self.header);
        res.extend_from_slice(&frames);

        Ok(res)
    }
}

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub struct FlacDecoderWrapper {
    decoder: Option<Box<dyn symphonia::core::codecs::Decoder>>,
    sample_buf: Option<SampleBuffer<f32>>,
}

impl Default for FlacDecoderWrapper {
    fn default() -> Self {
        Self::new()
    }
}

impl FlacDecoderWrapper {
    #[must_use]
    pub fn new() -> Self {
        Self {
            decoder: None,
            sample_buf: None,
        }
    }

    pub fn decode_float(
        &mut self,
        input: &[u8],
        output: &mut [f32],
    ) -> Result<usize, HifiCoreError> {
        if self.decoder.is_none() {
            let src = std::io::Cursor::new(input.to_vec());
            let mss =
                MediaSourceStream::new(Box::new(ReadOnlySource::new(src)), Default::default());

            let mut hint = Hint::new();
            hint.with_extension("flac");

            let format_opts = FormatOptions {
                enable_gapless: false,
                ..Default::default()
            };
            let metadata_opts = MetadataOptions::default();

            let probed = symphonia::default::get_probe()
                .format(&hint, mss, &format_opts, &metadata_opts)
                .map_err(|e| HifiCoreError::FlacDecode(e.to_string()))?;

            let track = probed
                .format
                .default_track()
                .ok_or(HifiCoreError::FlacDecode("No track found".to_string()))?;
            let decoder = symphonia::default::get_codecs()
                .make(&track.codec_params, &DecoderOptions::default())
                .map_err(|e| HifiCoreError::FlacDecode(e.to_string()))?;

            self.decoder = Some(decoder);
        }

        if input.len() < 42 {
            return Err(HifiCoreError::FlacDecode(
                "Input too short for FLAC header".to_string(),
            ));
        }
        let packet = symphonia::core::formats::Packet::new_from_slice(0, 0, 0, &input[42..]);
        let Some(decoder) = self.decoder.as_mut() else {
            return Err(HifiCoreError::FlacDecode(
                "FLAC decoder was not initialised".to_string(),
            ));
        };
        let decoded = decoder
            .decode(&packet)
            .map_err(|e| HifiCoreError::FlacDecode(e.to_string()))?;

        if self
            .sample_buf
            .as_ref()
            .is_none_or(|b| b.capacity() < decoded.capacity())
        {
            self.sample_buf = Some(SampleBuffer::<f32>::new(
                decoded.capacity() as u64,
                *decoded.spec(),
            ));
        }

        let Some(sample_buf) = self.sample_buf.as_mut() else {
            return Err(HifiCoreError::FlacDecode(
                "FLAC sample buffer was not allocated".to_string(),
            ));
        };
        sample_buf.copy_interleaved_ref(decoded);

        let samples = sample_buf.samples();
        let len = std::cmp::min(samples.len(), output.len());
        output[..len].copy_from_slice(&samples[..len]);

        Ok(len / 2) // return number of frames
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::*;

    #[test]
    fn test_flac_encode() {
        let wrapper = FlacEncoderWrapper::new(48000, 16).unwrap();
        let input = vec![0.0f32; 100];
        let encoded = wrapper.encode_vec_float(&input).unwrap();
        println!("Encoded size: {}", encoded.len());
        assert!(!encoded.is_empty(), "Encoded size is 0!");
    }

    /// RT-06. The sender's capture callback uses `encode_float_into`, so it has to
    /// produce exactly what the allocating path produced — a difference here is a
    /// wire-format change no receiver would report as such — and its scratch has to
    /// stop growing, which is the entire reason the method exists.
    #[test]
    fn flac_encode_into_matches_and_stops_allocating() {
        let mut enc = FlacEncoderWrapper::new(48000, 24).unwrap();
        let reference = FlacEncoderWrapper::new(48000, 24).unwrap();

        // Two chunks the desktop sender's 4096-frame stereo path would emit, with
        // full-scale and out-of-range samples so the clamp and the rounding are
        // both exercised rather than only the silence the older test covered.
        let mut a = Vec::with_capacity(4096 * 2);
        for i in 0..4096 * 2 {
            a.push(((i as f32) * 0.001).sin() * 1.5);
        }
        let b: Vec<f32> = a.iter().rev().copied().collect();

        let mut out = Vec::new();
        for chunk in [&a, &b, &a] {
            enc.encode_float_into(chunk, &mut out).unwrap();
            assert_eq!(
                out,
                reference.encode_vec_float(chunk).unwrap(),
                "the in-place path must be byte-identical to the allocating one"
            );
        }

        // `pcm` is sized on the first call and reused from then on. `out` likewise:
        // the caller owns it across frames, and a capacity that keeps growing would
        // mean an allocator call on the audio thread every frame.
        let pcm_cap = enc.pcm.capacity();
        let out_cap = out.capacity();
        assert!(pcm_cap >= 4096 * 2);
        for _ in 0..50 {
            enc.encode_float_into(&a, &mut out).unwrap();
            assert_eq!(enc.pcm.capacity(), pcm_cap, "the PCM scratch reallocated");
            assert_eq!(out.capacity(), out_cap, "the output buffer reallocated");
        }
    }
}
