use core::f64;
use dsp_kernel::DspKernel;
use hifi_core::packet::{AEAD_TAG_SIZE, RTP_HEADER_SIZE};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct ExtractorKernel {
    dsp: DspKernel,
    out_buf: Vec<u8>,
    mode_tag: u8,
    sample_rate_code: u32,
    seq: u64,
    ssrc: u32,

    /// Room cipher + nonce prefix, or `None` for a cleartext stream.
    ///
    /// The web capture path had no encryption at all: every other sender in the
    /// project (desktop broadcast, server capture) seals the payload, and every
    /// receiver that has a key installed rejects a packet with no tag — so a
    /// browser broadcasting into an E2EE room produced audio nobody could play.
    crypto: Option<hifi_core::packet::PacketCipher>,

    // Legacy DC blocking filter states (if needed for integer modes without DspKernel limiter)
    dc_x_l: f32,
    dc_y_l: f32,
    dc_x_r: f32,
    dc_y_r: f32,
    dc_coeff: f32,

    // TPDF Dither state
    lcg_state: u32,

    /// Second-order error-feedback noise shaper state, per channel, in LSB units.
    ///
    /// `e1` is the previous quantisation error and `e2` the one before it, both
    /// measured across the quantiser and expressed as a fraction of one output
    /// LSB. Holding them dimensionless is what lets `set_mode` switch between
    /// int16 and int24 without the stored error meaning something 256× too large
    /// in the new format.
    ///
    /// This state has to live on the kernel rather than inside the quantise loop.
    /// The shaper is an IIR filter over the error history: reset it per block and
    /// the feedback path is truncated every 128 frames — roughly 375 times a
    /// second — which is exactly the situation the filter exists to avoid. A dead
    /// `batch_dither_int16`/`batch_dither_int24` pair in dsp-kernel did precisely
    /// that (`NoiseShaper::new()` inside the function body), and also wrote the
    /// shaped *dither* into the error history where the quantisation error should
    /// have gone, then immediately clobbered it. Both are deleted; this is the
    /// live path and the only one.
    ns_e1_l: f32,
    ns_e2_l: f32,
    ns_e1_r: f32,
    ns_e2_r: f32,

    /// Whether to shape the quantisation noise or leave it flat.
    ///
    /// On by default: at 16 bits the flat TPDF floor sits right where hearing is
    /// most sensitive, and tilting it upward by 12 dB/octave moves most of it
    /// above 10 kHz. Total noise *power* rises — |1 − z⁻¹|² peaks at +12 dB — but
    /// perceived noise drops, which is the entire trade. Exposed so it can be
    /// A/B'd and so a measurement run can ask for an untilted floor.
    noise_shaping: bool,
}

#[wasm_bindgen]
impl ExtractorKernel {
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new(capacity: usize, sample_rate: u32, mode_tag: u8, ssrc: u32) -> Self {
        // High pass filter coefficient at ~10Hz
        let dc_coeff = 1.0 - (10.0 * 2.0 * core::f32::consts::PI / (sample_rate as f32));

        Self {
            dsp: DspKernel::new(capacity),
            out_buf: vec![0; 4096], // Pre-allocate max expected packet size
            mode_tag,
            sample_rate_code: sample_rate,
            seq: 0,
            ssrc,
            crypto: None,

            dc_x_l: 0.0,
            dc_y_l: 0.0,
            dc_x_r: 0.0,
            dc_y_r: 0.0,
            dc_coeff,

            lcg_state: 123456789,

            ns_e1_l: 0.0,
            ns_e2_l: 0.0,
            ns_e1_r: 0.0,
            ns_e2_r: 0.0,
            noise_shaping: true,
        }
    }

    pub fn get_ring_l_ptr(&mut self) -> *mut f32 {
        self.dsp.get_ring_l_ptr()
    }

    pub fn get_ring_r_ptr(&mut self) -> *mut f32 {
        self.dsp.get_ring_r_ptr()
    }

    #[must_use]
    pub fn get_output_ptr(&self) -> *const u8 {
        self.out_buf.as_ptr()
    }

    pub fn set_mode(&mut self, mode_tag: u8) {
        // Clear the noise shaper when the output word length changes. The error
        // history is stored in LSB units, so a stale term is at worst half an LSB
        // of the new format and could simply be left alone — but a format switch
        // is a discontinuity in the output anyway, and starting the filter from
        // rest there is one less thing that can ring across it.
        if mode_tag != self.mode_tag {
            self.reset_noise_shaper();
        }
        self.mode_tag = mode_tag;
    }

    /// Turn quantisation-noise shaping on or off. See `noise_shaping`.
    ///
    /// Switching resets the filter state: the feedback history is only meaningful
    /// to a loop that is running, and resuming with a two-sample-old error term
    /// would put a step into the noise floor.
    pub fn set_noise_shaping(&mut self, enabled: bool) {
        if enabled != self.noise_shaping {
            self.reset_noise_shaper();
        }
        self.noise_shaping = enabled;
    }

    /// Whether quantisation noise is currently being shaped.
    #[must_use]
    pub fn is_noise_shaping(&self) -> bool {
        self.noise_shaping
    }

    fn reset_noise_shaper(&mut self) {
        self.ns_e1_l = 0.0;
        self.ns_e2_l = 0.0;
        self.ns_e1_r = 0.0;
        self.ns_e2_r = 0.0;
    }

    /// S0-2: retained as a no-op so the JS caller does not have to change in
    /// lockstep. XOR parity is gone from the wire; loss recovery is NACK/RTX.
    #[allow(clippy::unused_self)]
    pub fn set_fec_redundancy(&mut self, _redundancy: u8) {}

    /// Install the 32-byte room key, hex-encoded, so captured packets are sealed
    /// with the same AEAD every other sender uses. Returns `false` for anything
    /// that is not exactly 64 hex characters.
    ///
    /// CRYPTO-02: the AEAD key is not the room key but an HKDF output salted with
    /// this sender's own SSRC, which every receiver re-derives from the header. A
    /// sender has exactly one SSRC for its lifetime, so it derives once here rather
    /// than caching per packet the way a receiver must.
    pub fn set_crypto_key(&mut self, hex_key: &str) -> bool {
        match hifi_core::packet::key_from_hex(hex_key) {
            Some(key) => {
                self.crypto = Some(hifi_core::packet::session_cipher(&key, self.ssrc));
                true
            }
            None => false,
        }
    }

    /// Stop sealing captured packets.
    pub fn clear_crypto_key(&mut self) {
        self.crypto = None;
    }

    /// Whether captured packets are currently being sealed. Exposed so the UI can
    /// show the real state instead of assuming a key took effect.
    #[must_use]
    pub fn is_encrypted(&self) -> bool {
        self.crypto.is_some()
    }

    /// The sequence number the *next* packet will carry.
    ///
    /// Returned as `f64` because the counter is 48-bit and JS numbers hold that
    /// exactly, where a `u64` would force BigInt marshalling into a worklet hot
    /// path.
    #[must_use]
    pub fn sequence(&self) -> f64 {
        self.seq as f64
    }

    #[inline(always)]
    fn next_lcg(lcg_state: &mut u32) -> f32 {
        *lcg_state = lcg_state.wrapping_mul(1664525).wrapping_add(1013904223);
        (*lcg_state >> 9) as f32 * 1.192_092_9e-7 // [0, 1) float
    }

    /// One dithered, optionally noise-shaped quantisation step.
    ///
    /// `sample` and `dither` are in normalised float units (−1.0…+1.0); `scale`,
    /// `floor_code` and `ceil_code` describe the target integer format. `e1`/`e2`
    /// are this channel's error history **in LSB units** and are advanced in place.
    ///
    /// The loop is the textbook error-feedback form:
    ///
    /// ```text
    ///   v = x − (2·e₁ − e₂)      feedback of past quantisation error
    ///   w = v + d                dither added at the quantiser input
    ///   y = round(w)             the quantiser
    ///   e = y − w                error measured *across* the quantiser
    /// ```
    ///
    /// which gives `Y = X + D + E·(1 − z⁻¹)²`: the dither stays flat and does its
    /// decorrelating job, and only the quantisation error is tilted upward.
    /// Measuring `e` against `w` rather than against the original `x` is the part
    /// that makes the loop actually cancel — against `x` it would fold the dither
    /// and the feedback back in and the filter would not be a noise shaper at all.
    ///
    /// Two guards keep it stable, which an unbounded 2nd-order loop is not:
    /// the feedback term is clamped, and so is the stored error. Without them a
    /// clipped sample injects an error of arbitrary size — the clamp turns the
    /// quantiser hard-nonlinear — and the loop rings on it for as long as it takes
    /// to decay, which at these coefficients is audible.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn quantise(
        sample: f32,
        dither: f32,
        scale: f32,
        floor_code: f32,
        ceil_code: f32,
        shaping: bool,
        e1: &mut f32,
        e2: &mut f32,
    ) -> i32 {
        if !shaping {
            // Bit-identical to the pre-shaper path, so `set_noise_shaping(false)`
            // is a real A/B and not a different quantiser.
            return ((sample + dither) * scale)
                .clamp(floor_code, ceil_code)
                .round() as i32;
        }
        let lsb = 1.0 / scale;
        // ±2 LSB: the natural magnitude of `2·e₁ − e₂` when |e| ≤ ½ LSB, so the
        // clamp is inert in normal operation and only bites after a clip.
        let feedback = (2.0 * *e1 - *e2).clamp(-2.0, 2.0) * lsb;
        let v = sample - feedback;
        let w = (v + dither) * scale; // in codes, pre-rounding
        let y = w.clamp(floor_code, ceil_code).round();
        *e2 = *e1;
        *e1 = (y - w).clamp(-1.0, 1.0);
        y as i32
    }

    /// Process a batch of captured frames, apply limiter/DC block/dither,
    /// quantize, add FEC parity, and build the packet.
    /// Returns the length of the written packet in bytes.
    pub fn process_block(&mut self, frames: usize, apply_limiter: bool, ptp_time: f64) -> usize {
        if frames == 0 {
            return 0;
        }

        self.dsp.set_write_idx(0);
        self.dsp.process_batch_capture(frames, apply_limiter, false);

        // Calculate payload size based on mode
        let frame_size = match self.mode_tag {
            1 | 3 => 8, // float32/64 -> we send float32 (8 bytes per stereo frame)
            4 => 6,     // int24 (6 bytes)
            _ => 4,     // int16 (4 bytes)
        };
        let payload_len = frames * frame_size;

        // S0-2: the XOR parity blocks are gone from every sender. No receiver had a
        // decoder for them — `extract_primary_payload` read the primary and dropped
        // the rest, and the browser kernel's reconstruction path never had a packet
        // to reconstruct from because the desktop receiver is the only consumer of
        // this stream. They cost 2–3× the payload for nothing.
        let header_len = RTP_HEADER_SIZE;
        let total_bytes = header_len
            + payload_len
            // Sealing appends one Poly1305 tag. Reserve it here so the buffer is
            // never grown from inside the `process()` callback.
            + (if self.crypto.is_some() { AEAD_TAG_SIZE } else { 0 });

        if self.out_buf.len() < total_bytes {
            self.out_buf.resize(total_bytes, 0);
        }

        let mut flags = self.mode_tag;
        flags |= 0x20; // has_ptp

        let ptp_time_u64 = ptp_time as u64;

        // One implementation of the layout, shared with every other sender. This
        // used to be twelve hand-written stores, and the copy here still wrote the
        // pre-BLOCK-01 `seq >> 32` in bytes 28..32 long after the desktop and
        // server senders had been corrected to `seq >> 16`.
        hifi_core::packet::write_rtp_header(
            &mut self.out_buf,
            flags,
            self.sample_rate_code,
            self.seq,
            ptp_time_u64,
            self.ssrc,
        );

        // Quantize and write payload
        // Note: dsp.get_ring_l_ptr() gives a pointer, but in Rust we can just access the memory safely
        // since we own it. But dsp does not expose ring_l natively. We can use unsafe slice,
        // or just add a method to DspKernel. Wait, we can use unsafe to access the pointer.
        let l_ptr = self.dsp.get_ring_l_ptr();
        let r_ptr = self.dsp.get_ring_r_ptr();

        let l_slice = unsafe { core::slice::from_raw_parts(l_ptr, frames) };
        let r_slice = unsafe { core::slice::from_raw_parts(r_ptr, frames) };

        let payload_start = header_len;
        let payload_slice = &mut self.out_buf[payload_start..payload_start + payload_len];

        let mut lcg_state = self.lcg_state;
        let mut dc_x_l = self.dc_x_l;
        let mut dc_y_l = self.dc_y_l;
        let mut dc_x_r = self.dc_x_r;
        let mut dc_y_r = self.dc_y_r;
        let dc_coeff = self.dc_coeff;
        // Copied out for the loop and written back below, like every other filter
        // state here — but unlike the rest these must survive between blocks, or
        // the shaper is reset ~375 times a second and does nothing.
        let shaping = self.noise_shaping;
        let mut ns_e1_l = self.ns_e1_l;
        let mut ns_e2_l = self.ns_e2_l;
        let mut ns_e1_r = self.ns_e1_r;
        let mut ns_e2_r = self.ns_e2_r;

        if self.mode_tag == 1 || self.mode_tag == 3 {
            // Float32
            for i in 0..frames {
                let l_bytes = l_slice[i].to_le_bytes();
                let r_bytes = r_slice[i].to_le_bytes();
                let off = i * 8;
                payload_slice[off..off + 4].copy_from_slice(&l_bytes);
                payload_slice[off + 4..off + 8].copy_from_slice(&r_bytes);
            }
        } else if self.mode_tag == 4 {
            // Int24 with TPDF dither
            let dither_scale = 1.0 / 8388608.0;
            for i in 0..frames {
                let tpdf_l = (Self::next_lcg(&mut lcg_state) - Self::next_lcg(&mut lcg_state))
                    * dither_scale;
                let tpdf_r = (Self::next_lcg(&mut lcg_state) - Self::next_lcg(&mut lcg_state))
                    * dither_scale;

                let mut y_l = l_slice[i];
                let mut y_r = r_slice[i];
                if !apply_limiter {
                    y_l = y_l - dc_x_l + dc_coeff * dc_y_l;
                    y_r = y_r - dc_x_r + dc_coeff * dc_y_r;
                    dc_x_l = l_slice[i];
                    dc_y_l = y_l;
                    dc_x_r = r_slice[i];
                    dc_y_r = y_r;
                }

                // `.round()`, not a bare `as i32`: the cast truncates toward zero,
                // which gives the code around silence a deadband two LSB wide and
                // biases every other code by half an LSB. That turns the TPDF
                // dither above into decoration — at low level the truncation error
                // is correlated with the signal, which is audible as crossover
                // distortion rather than as a flat noise floor. Every native
                // sender already rounds (see hifi-streamer-desktop/src/lib.rs).
                // The rounding, the clamp and the noise-shaping loop now live in
                // one place so the two integer branches cannot drift apart.
                let int_l = Self::quantise(
                    y_l,
                    tpdf_l,
                    8_388_607.0,
                    -8_388_608.0,
                    8_388_607.0,
                    shaping,
                    &mut ns_e1_l,
                    &mut ns_e2_l,
                );
                let int_r = Self::quantise(
                    y_r,
                    tpdf_r,
                    8_388_607.0,
                    -8_388_608.0,
                    8_388_607.0,
                    shaping,
                    &mut ns_e1_r,
                    &mut ns_e2_r,
                );

                let off = i * 6;
                payload_slice[off] = (int_l & 0xFF) as u8;
                payload_slice[off + 1] = ((int_l >> 8) & 0xFF) as u8;
                payload_slice[off + 2] = ((int_l >> 16) & 0xFF) as u8;

                payload_slice[off + 3] = (int_r & 0xFF) as u8;
                payload_slice[off + 4] = ((int_r >> 8) & 0xFF) as u8;
                payload_slice[off + 5] = ((int_r >> 16) & 0xFF) as u8;
            }
        } else {
            // Int16 with TPDF dither
            let dither_scale = 1.0 / 32768.0;
            for i in 0..frames {
                let tpdf_l = (Self::next_lcg(&mut lcg_state) - Self::next_lcg(&mut lcg_state))
                    * dither_scale;
                let tpdf_r = (Self::next_lcg(&mut lcg_state) - Self::next_lcg(&mut lcg_state))
                    * dither_scale;

                let mut y_l = l_slice[i];
                let mut y_r = r_slice[i];
                if !apply_limiter {
                    y_l = y_l - dc_x_l + dc_coeff * dc_y_l;
                    y_r = y_r - dc_x_r + dc_coeff * dc_y_r;
                    dc_x_l = l_slice[i];
                    dc_y_l = y_l;
                    dc_x_r = r_slice[i];
                    dc_y_r = y_r;
                }

                // See the note in the int24 branch: truncation would leave a
                // two-LSB deadband at zero and make the dither inaudible-by-design.
                let int_l = Self::quantise(
                    y_l,
                    tpdf_l,
                    32_767.0,
                    -32_768.0,
                    32_767.0,
                    shaping,
                    &mut ns_e1_l,
                    &mut ns_e2_l,
                );
                let int_r = Self::quantise(
                    y_r,
                    tpdf_r,
                    32_767.0,
                    -32_768.0,
                    32_767.0,
                    shaping,
                    &mut ns_e1_r,
                    &mut ns_e2_r,
                );

                let off = i * 4;
                payload_slice[off] = (int_l & 0xFF) as u8;
                payload_slice[off + 1] = ((int_l >> 8) & 0xFF) as u8;
                payload_slice[off + 2] = (int_r & 0xFF) as u8;
                payload_slice[off + 3] = ((int_r >> 8) & 0xFF) as u8;
            }
        }

        // Write states back
        self.lcg_state = lcg_state;
        self.dc_x_l = dc_x_l;
        self.dc_y_l = dc_y_l;
        self.dc_x_r = dc_x_r;
        self.dc_y_r = dc_y_r;
        self.ns_e1_l = ns_e1_l;
        self.ns_e2_l = ns_e2_l;
        self.ns_e1_r = ns_e1_r;
        self.ns_e2_r = ns_e2_r;

        let cur_offset = payload_start + payload_len;

        // Seal last: the sealed region is everything after the header, which is
        // exactly what `decrypt_packet_if_needed` authenticates.
        let mut final_len = cur_offset;
        if let Some((cipher, key_prefix)) = &self.crypto {
            match hifi_core::packet::seal_payload_in_place(
                &mut self.out_buf,
                cur_offset - RTP_HEADER_SIZE,
                cipher,
                key_prefix,
                self.seq,
            ) {
                Some(sealed) => final_len = sealed,
                // Unreachable given the head-room reserved above, but dropping the
                // packet is the only safe failure: emitting it unsealed would leak
                // audio out of a room the user asked to be encrypted.
                None => return 0,
            }
        }

        self.seq = self.seq.wrapping_add(1);

        final_len
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hifi_core::packet::{
        RoomCipher, RtpPacket, decrypt_packet_if_needed, sequence_from_header,
    };

    const KEY_HEX: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
    const SSRC: u32 = 0xDEAD_BEEF;

    fn fill_ring(kernel: &mut ExtractorKernel, frames: usize) {
        let l = kernel.get_ring_l_ptr();
        let r = kernel.get_ring_r_ptr();
        // Safety: `DspKernel::new(4096)` allocated both rings with at least
        // `frames` slots, and nothing else holds a reference to them here.
        unsafe {
            for i in 0..frames {
                let t = i as f32 / frames as f32;
                *l.add(i) = t * 0.5;
                *r.add(i) = t * -0.5;
            }
        }
    }

    /// Zero both rings. Silence is the right stimulus for a noise-floor
    /// measurement: whatever comes out of `process_block` is then entirely
    /// dither plus quantisation error, with no signal to separate from it.
    fn silence_ring(kernel: &mut ExtractorKernel, frames: usize) {
        let l = kernel.get_ring_l_ptr();
        let r = kernel.get_ring_r_ptr();
        // Safety: as `fill_ring` — the rings hold at least `frames` slots and
        // nothing else refers to them here.
        unsafe {
            for i in 0..frames {
                *l.add(i) = 0.0;
                *r.add(i) = 0.0;
            }
        }
    }

    /// Pull the left channel out of an int16 stereo payload.
    fn left_channel_int16(payload: &[u8]) -> Vec<i16> {
        payload
            .chunks_exact(4)
            .map(|f| i16::from_le_bytes([f[0], f[1]]))
            .collect()
    }

    /// `assert_eq!` on floats trips `clippy::float_cmp`, which this workspace
    /// denies. "The shaper history was cleared" and "it carried over untouched"
    /// are bit-exact claims rather than tolerance ones, so compare the bits.
    fn assert_bits_eq(actual: f32, expected: f32, what: &str) {
        assert_eq!(
            actual.to_bits(),
            expected.to_bits(),
            "{what} (got {actual}, want {expected})"
        );
    }

    /// Mean power per bin over the DFT bins `k_lo..k_hi`, by Goertzel.
    ///
    /// Averaging a band rather than reading one bin is what makes the assertions
    /// below stable: a single periodogram bin of a noise process has 100 %
    /// relative standard deviation, and ~100 bins brings that to ~10 %.
    fn band_power(x: &[i16], k_lo: usize, k_hi: usize) -> f64 {
        let n = x.len();
        let mut total = 0.0;
        for k in k_lo..k_hi {
            let w = 2.0 * core::f64::consts::PI * k as f64 / n as f64;
            let c = 2.0 * w.cos();
            let mut s1 = 0.0f64;
            let mut s2 = 0.0f64;
            for &v in x {
                let s = f64::from(v) + c * s1 - s2;
                s2 = s1;
                s1 = s;
            }
            total += s1 * s1 + s2 * s2 - c * s1 * s2;
        }
        total / (k_hi - k_lo) as f64
    }

    /// Capture `blocks × frames` int16 left-channel samples from a fresh kernel.
    fn capture_int16_floor(shaping: bool, blocks: usize, frames: usize) -> Vec<i16> {
        let mut kernel = ExtractorKernel::new(4096, 48_000, 0, SSRC);
        kernel.set_noise_shaping(shaping);
        let mut out = Vec::with_capacity(blocks * frames);
        for b in 0..blocks {
            silence_ring(&mut kernel, frames);
            let len = kernel.process_block(frames, false, (b * 1_000) as f64);
            assert_eq!(len, RTP_HEADER_SIZE + frames * 4);
            out.extend(left_channel_int16(&kernel.out_buf[RTP_HEADER_SIZE..len]));
        }
        out
    }

    #[test]
    fn a_sealed_packet_authenticates_and_parses() {
        const FRAMES: usize = 128;
        let mut kernel = ExtractorKernel::new(4096, 48_000, 0, SSRC);
        assert!(kernel.set_crypto_key(KEY_HEX));
        assert!(kernel.is_encrypted());
        fill_ring(&mut kernel, FRAMES);

        let seq = kernel.sequence() as u64;
        let len = kernel.process_block(FRAMES, false, 1_234_567.0);
        assert_eq!(len, RTP_HEADER_SIZE + FRAMES * 4 + AEAD_TAG_SIZE);

        let mut packet = kernel.out_buf[..len].to_vec();
        // The receiver reads the sequence number out of the header before it can
        // build a nonce, so that has to survive sealing (it is the AAD).
        assert_eq!(sequence_from_header(&packet), Some(seq));

        // CRYPTO-02: the receive side holds the *room* key and derives the session
        // key from the SSRC in the header, which is the whole point of the change —
        // if the sender derived from a different SSRC than it stamped, this fails.
        let cipher = Some(RoomCipher::from_hex(KEY_HEX).expect("valid key"));
        let plain_len =
            decrypt_packet_if_needed(&mut packet, &cipher, seq).expect("packet authenticates");
        assert_eq!(plain_len, RTP_HEADER_SIZE + FRAMES * 4);

        let parsed = RtpPacket::parse(&packet[..plain_len]).expect("parses");
        assert_eq!(parsed.seq, seq);
        assert_eq!(parsed.ssrc, SSRC);
        assert_eq!(parsed.sample_rate, 48_000);
        assert_eq!(parsed.payload.len(), FRAMES * 4);
    }

    #[test]
    fn a_forty_eight_bit_sequence_survives_the_header() {
        // Bytes 28..32 carry `seq >> 16`, not `seq >> 32`: this crate wrote the
        // latter long after every other sender had been corrected, which put a
        // browser's packets in a different sequence space from everyone else's.
        const FRAMES: usize = 64;
        let mut kernel = ExtractorKernel::new(4096, 48_000, 0, SSRC);
        kernel.seq = 0x0000_1234_5678_9ABC;
        fill_ring(&mut kernel, FRAMES);

        let len = kernel.process_block(FRAMES, false, 9.0);
        assert_eq!(len, RTP_HEADER_SIZE + FRAMES * 4);
        assert_eq!(
            sequence_from_header(&kernel.out_buf[..len]),
            Some(0x0000_1234_5678_9ABC)
        );
    }

    #[test]
    fn an_unsealed_packet_is_still_produced_without_a_key() {
        const FRAMES: usize = 64;
        let mut kernel = ExtractorKernel::new(4096, 48_000, 0, SSRC);
        assert!(!kernel.set_crypto_key("too short"));
        assert!(!kernel.is_encrypted());
        fill_ring(&mut kernel, FRAMES);

        let len = kernel.process_block(FRAMES, false, 7.0);
        assert_eq!(len, RTP_HEADER_SIZE + FRAMES * 4);
        assert!(RtpPacket::parse(&kernel.out_buf[..len]).is_some());

        assert!(kernel.set_crypto_key(KEY_HEX));
        kernel.clear_crypto_key();
        assert!(!kernel.is_encrypted());
    }

    #[test]
    fn every_packet_carries_exactly_one_sealed_payload() {
        // S0-2: this test used to assert that packets 3 and 4 were *three* payloads
        // long, because each carried two XOR parity copies inside the sealed region.
        // Nothing decoded them. Now the invariant is the one that matters: one
        // payload, and the AEAD covers all of it — including for a stream that has
        // run long enough that the old code would have started appending parity.
        const FRAMES: usize = 32;
        let payload = FRAMES * 4;
        let mut kernel = ExtractorKernel::new(4096, 48_000, 0, SSRC);
        assert!(kernel.set_crypto_key(KEY_HEX));
        kernel.set_fec_redundancy(2); // now a no-op; must not change the wire
        let cipher = Some(RoomCipher::from_hex(KEY_HEX).expect("valid key"));

        for _ in 0..4 {
            let seq = kernel.sequence() as u64;
            fill_ring(&mut kernel, FRAMES);
            let len = kernel.process_block(FRAMES, false, (1_000 + seq) as f64);
            assert_eq!(
                len,
                RTP_HEADER_SIZE + payload + AEAD_TAG_SIZE,
                "seq {seq} is not one payload plus one tag"
            );

            let mut packet = kernel.out_buf[..len].to_vec();
            let plain_len = decrypt_packet_if_needed(&mut packet, &cipher, seq)
                .unwrap_or_else(|| panic!("seq {seq} failed to authenticate"));
            assert_eq!(plain_len, RTP_HEADER_SIZE + payload);

            // The freed parity bits must not be set by this sender any more.
            assert_eq!(packet[24] & 0x40, 0, "seq {seq} still flags a parity copy");
        }
    }

    #[test]
    fn the_noise_shaper_state_survives_between_blocks() {
        // The defect this guards against is the one the deleted dsp-kernel dither
        // engine had: `NoiseShaper::new()` inside the per-block function body, so
        // the error history the filter exists to accumulate was cleared roughly
        // 375 times a second and the shaping did nothing.
        //
        // The check is exact rather than statistical. Every piece of state in the
        // quantise path — the LCG, the DC blocker, the shaper — is continuous
        // across blocks, and the input is silence, so 2048 frames taken as four
        // blocks of 512 must come out byte-identical to the same 2048 frames taken
        // in one go. Reset any one of those three per block and the two diverge.
        const FRAMES: usize = 512;
        const BLOCKS: usize = 4;

        let split = capture_int16_floor(true, BLOCKS, FRAMES);

        let mut whole_kernel = ExtractorKernel::new(4096, 48_000, 0, SSRC);
        silence_ring(&mut whole_kernel, BLOCKS * FRAMES);
        let len = whole_kernel.process_block(BLOCKS * FRAMES, false, 0.0);
        let whole = left_channel_int16(&whole_kernel.out_buf[RTP_HEADER_SIZE..len]);

        assert_eq!(split.len(), BLOCKS * FRAMES);
        assert_eq!(split, whole, "shaper (or dither) state was reset per block");

        // …and the payload has to actually contain something, or the equality
        // above would hold trivially for two runs of all-zero output.
        assert!(
            split.iter().any(|&s| s != 0),
            "dithered silence quantised to nothing at all"
        );
        assert!(
            whole_kernel.ns_e1_l.abs() > 0.0,
            "the shaper never wrote its error history back to the kernel"
        );
    }

    #[test]
    fn noise_shaping_tilts_the_error_spectrum_upward() {
        // The whole point of the error-feedback loop: `Y = X + D + E·(1 − z⁻¹)²`,
        // so the quantisation error is high-passed by |1 − z⁻¹|² — −17.7 dB at
        // 1 kHz, +5.7 dB at 20 kHz on a 48 kHz stream. Measured on the output of
        // the real path with silence in, which is where the audible claim lives.
        //
        // The absolute LF improvement is modest and that is not a bug: the ±1 LSB
        // TPDF dither is itself unshaped and dominates the floor, so it sets a
        // ceiling on what shaping the *error* alone can buy. The tilt — the ratio
        // between the two bands — is the thing that is unambiguous, so that is
        // what is asserted.
        const FRAMES: usize = 512;
        const BLOCKS: usize = 8; // 4096 samples => 11.72 Hz bins at 48 kHz

        let shaped = capture_int16_floor(true, BLOCKS, FRAMES);
        let flat = capture_int16_floor(false, BLOCKS, FRAMES);
        assert_eq!(shaped.len(), 4096);

        // 469–1406 Hz (where hearing is most sensitive) against 18.8–20.2 kHz.
        let (lo_bins, hi_bins) = ((40, 120), (1600, 1720));
        let shaped_tilt =
            band_power(&shaped, hi_bins.0, hi_bins.1) / band_power(&shaped, lo_bins.0, lo_bins.1);
        let flat_tilt =
            band_power(&flat, hi_bins.0, hi_bins.1) / band_power(&flat, lo_bins.0, lo_bins.1);

        assert!(
            flat_tilt > 0.7 && flat_tilt < 1.4,
            "an unshaped floor should be flat, got HF/LF = {flat_tilt:.3}"
        );
        // Measured on this deterministic stimulus: 8.47 shaped against 0.99 flat.
        // The thresholds sit at roughly half that, so they assert the effect is
        // present and large without being a tripwire on the exact coefficients.
        assert!(
            shaped_tilt > 4.0,
            "shaped HF/LF = {shaped_tilt:.3}, expected the error tilted well above 4×"
        );
        assert!(
            shaped_tilt > 4.0 * flat_tilt,
            "shaping barely changed the tilt: {shaped_tilt:.3} vs {flat_tilt:.3}"
        );

        // And the two really are different quantisers on the same input: the LCG
        // seed and the block sizes match, so identical output would mean the
        // `shaping` flag was never read.
        assert_ne!(shaped, flat);
    }

    #[test]
    fn toggling_the_shaper_or_the_word_length_clears_its_history() {
        // Resuming a second-order feedback loop with a two-sample-old error term
        // puts a step into the noise floor, and an error history stored in LSB
        // units means something 256× different after an int16 → int24 switch.
        const FRAMES: usize = 256;
        let mut kernel = ExtractorKernel::new(4096, 48_000, 0, SSRC);
        assert!(kernel.is_noise_shaping(), "shaping is on by default");

        silence_ring(&mut kernel, FRAMES);
        kernel.process_block(FRAMES, false, 0.0);
        assert!(kernel.ns_e1_l.abs() > 0.0);
        assert!(kernel.ns_e1_r.abs() > 0.0);

        kernel.set_noise_shaping(false);
        assert!(!kernel.is_noise_shaping());
        for e in [
            kernel.ns_e1_l,
            kernel.ns_e2_l,
            kernel.ns_e1_r,
            kernel.ns_e2_r,
        ] {
            assert_bits_eq(e, 0.0, "set_noise_shaping did not clear the history");
        }

        // Re-enable, accumulate again, then change word length.
        kernel.set_noise_shaping(true);
        silence_ring(&mut kernel, FRAMES);
        kernel.process_block(FRAMES, false, 1.0);
        assert!(kernel.ns_e1_l.abs() > 0.0);

        kernel.set_mode(4); // int16 -> int24
        for e in [
            kernel.ns_e1_l,
            kernel.ns_e2_l,
            kernel.ns_e1_r,
            kernel.ns_e2_r,
        ] {
            assert_bits_eq(e, 0.0, "set_mode did not clear the history");
        }
        // A no-op set_mode must not disturb a running loop.
        silence_ring(&mut kernel, FRAMES);
        kernel.process_block(FRAMES, false, 2.0);
        let running = kernel.ns_e1_l;
        assert!(running.abs() > 0.0);
        kernel.set_mode(4);
        assert_bits_eq(kernel.ns_e1_l, running, "a no-op set_mode reset the shaper");
    }
}
