use alloc::vec;
use alloc::vec::Vec;

// The `wasm_bindgen` *attribute* has to be in scope for the `cfg_attr`s below to
// resolve. Without this import the crate does not compile for
// wasm32-unknown-unknown at all — which went unnoticed because CI only ever
// checked the host target.
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

// The receive path uses the one wire format the rest of the project speaks
// (`hifi_core::packet`): XChaCha20-Poly1305 over the payload, 32-byte header as
// associated data, nonce derived from the packet sequence number. `AudioCrypto`
// (lib.rs) is a *different*, incompatible framing and is deliberately not used
// here — see the BLOCK-03 note on `push_packet`.
use crate::DspKernel;

const MAX_REORDER_WINDOW: usize = 128;

/// Refuse a payload larger than this rather than store part of it.
///
/// This was 1500 and the slot was a fixed `[u8; 1500]` that `insert` filled with
/// `payload.len().min(MAX_PAYLOAD_SIZE)` — a silent truncation. Anything bigger
/// was played as misframed audio: a 240-frame float32 payload (1920 B) became
/// 1500/8 = 187 frames, and a truncated FEC payload also breaks the
/// `primary_len = payload_len / 3` split below, so the "primary" third was
/// really part parity. The desktop sender streams 480-frame chunks over TCP
/// (`hifi-streamer-desktop/src/lib.rs`), which is 1920 B at int16 and 7680 B at
/// float64 — every one of those packets was corrupted on arrival here.
///
/// 480 frames × 16 B/frame × 3 FEC copies = 23 040 B is the largest packet any
/// sender in this repository can produce, so nothing legitimate reaches this
/// cap; it exists to bound what a hostile peer can make the buffer hold.
const MAX_PAYLOAD_SIZE: usize = 32768;

/// Payloads are owned per slot rather than inlined, so a slot costs what its
/// packet actually needs. A fixed array sized for the worst case would have
/// meant `MAX_REORDER_WINDOW * MAX_PAYLOAD_SIZE` = 4 MiB resident in every
/// AudioWorklet; the buffers here grow to the size the stream actually uses and
/// are reused in place by [`JitterBuffer::insert`].
#[derive(Clone, Default)]
pub struct PacketSlot {
    pub valid: bool,
    pub seq: u32,
    pub format_tag: u8,
    pub payload: Vec<u8>,
}

pub struct JitterBuffer {
    slots: Vec<PacketSlot>,
    pub expected_seq: Option<u32>,
    pub highest_seq: Option<u32>,
}

impl JitterBuffer {
    pub fn new() -> Self {
        Self {
            slots: vec![PacketSlot::default(); MAX_REORDER_WINDOW],
            expected_seq: None,
            highest_seq: None,
        }
    }

    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            slot.valid = false;
        }
    }

    /// Forget the stream entirely, sequence expectations included.
    ///
    /// [`Self::clear`] only invalidates the slots, which is right for a resync
    /// inside one stream. On a re-key the *sender* changes and its counter starts
    /// at zero again: a stale `expected_seq` of, say, 4 leaves the new stream's
    /// packet 0 sitting in a slot that is never drained — `insert` only
    /// resynchronises on a jump of more than 256, so a small backwards step
    /// stalls playback instead.
    pub fn reset(&mut self) {
        self.clear();
        self.expected_seq = None;
        self.highest_seq = None;
    }

    pub fn insert(&mut self, seq: u32, format_tag: u8, payload: &[u8]) {
        // Storing part of a packet is worse than storing none of it: the decoder
        // downstream reads whatever it is given as whole frames. `push_packet`
        // counts this; here it is only a backstop for other callers.
        if payload.len() > MAX_PAYLOAD_SIZE {
            return;
        }

        if let Some(expected) = self.expected_seq {
            let diff = (seq as i32).wrapping_sub(expected as i32);
            if diff.abs() > 256 {
                self.clear();
                self.expected_seq = Some(seq);
            } else if diff < 0 && diff < -(MAX_REORDER_WINDOW as i32) {
                return; // Too old
            }
        } else {
            self.expected_seq = Some(seq);
            self.highest_seq = Some(seq);
        }

        if let Some(highest) = self.highest_seq {
            if (seq as i32).wrapping_sub(highest as i32) > 0 {
                self.highest_seq = Some(seq);
            }
        } else {
            self.highest_seq = Some(seq);
        }

        let idx = (seq as usize) % MAX_REORDER_WINDOW;
        let slot = &mut self.slots[idx];
        slot.valid = true;
        slot.seq = seq;
        slot.format_tag = format_tag;
        // Overwriting in place keeps the slot's allocation: a stream of one
        // packet size settles into no allocation at all after the first cycle.
        slot.payload.clear();
        slot.payload.extend_from_slice(payload);
    }

    pub fn take(&mut self, seq: u32) -> Option<PacketSlot> {
        let idx = (seq as usize) % MAX_REORDER_WINDOW;
        if self.slots[idx].valid && self.slots[idx].seq == seq {
            self.slots[idx].valid = false;
            let mut ret = PacketSlot::default();
            core::mem::swap(&mut ret, &mut self.slots[idx]);
            Some(ret)
        } else {
            None
        }
    }

    pub fn peek(&self, seq: u32) -> Option<&PacketSlot> {
        let idx = (seq as usize) % MAX_REORDER_WINDOW;
        if self.slots[idx].valid && self.slots[idx].seq == seq {
            Some(&self.slots[idx])
        } else {
            None
        }
    }
}

/// The monolithic Fat Kernel instance wrapping DSP, Crypto, and Jitter Buffer
#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct FatKernel {
    dsp: DspKernel,
    /// The room key, plus the per-session cipher last derived from it, exactly as
    /// every other receiver holds it (`hifi_core::packet::RoomCipher`). CRYPTO-02:
    /// a receiver cannot build the AEAD key until a packet arrives, because the key
    /// is derived from the sender's SSRC.
    #[cfg(feature = "e2ee")]
    crypto: Option<hifi_core::packet::RoomCipher>,
    jitter: JitterBuffer,
    /// Anti-replay / de-duplication over the 48-bit sequence counter, the same
    /// `hifi_core` filter the native receivers use. Without it one captured
    /// datagram, re-sent, resynchronises the jitter buffer and costs an audible
    /// dropout — no key required, and the AEAD cannot tell it from the original.
    replay: hifi_core::packet::DuplicateFilter,
    /// Scratch copy of the datagram being decrypted, reused across packets.
    /// `push_packet` runs on the audio thread, and a `to_vec()` per packet put a
    /// heap allocation in that path for no reason.
    recv_buf: Vec<u8>,
    // Counters
    pub received_packets: u32,
    pub dropped_packets: u32,
    pub replayed_packets: u32,
    // C6/M7: `recovered_packets` used to sit here. Nothing in the workspace ever
    // incremented it, and the only thing that could have — `xor_recover_batch` — had no
    // caller and no parity stream to work from since S0-2. The browser UI reported
    // "0 recovered" truthfully by accident; it now reports concealed frames, which is
    // what actually happens to a lost packet. See [`Self::get_concealed_frames`].
    pub out_of_order_packets: u32,
    pub underrun_count: u32,

    // Shared memory pointer for direct WebAudio output
    output_l: Vec<f32>,
    output_r: Vec<f32>,

    target_buffer_ms: f64,

    /// C6/M7: the browser's packet-loss concealment, which until now did not exist —
    /// the underrun path wrote `fill(0.0)` and returned, so every gap was bounded by
    /// two full-amplitude discontinuities. Same [`hifi_core::plc::BurgConcealer`] the
    /// native ring uses, so the two platforms conceal identically rather than each
    /// wrongly in its own way.
    plc: hifi_core::plc::BurgConcealer,
    /// C6/M7 + S0-7: the re-prebuffer gate. The native ring has re-armed its prebuffer
    /// on underrun since S0-7; this kernel had no notion of "started" at all, so a
    /// browser that underran once resumed into a still-empty ring on the very next
    /// callback and underran again — a burst of gaps 2.67 ms apart instead of one.
    /// Starts `false`, which is also the correct cold-start behaviour.
    playback_started: bool,
    /// Nominal output rate, used *only* to resolve the concealer's hold/fade schedule
    /// into frames — 10 ms of hold is 480 frames at 48 kHz and 441 at 44.1. The kernel is
    /// otherwise rate-unaware (that is M8/C7's problem, not this one), so it defaults to
    /// 48 kHz and the host corrects it via [`Self::set_sample_rate`] when it knows
    /// better. Getting it wrong by 9% mis-times a fade; it does not mis-tune the buffer.
    sample_rate: u32,
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl FatKernel {
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen(constructor))]
    pub fn new(capacity: usize) -> Self {
        Self {
            dsp: DspKernel::new(capacity),
            #[cfg(feature = "e2ee")]
            crypto: None,
            jitter: JitterBuffer::new(),
            replay: hifi_core::packet::DuplicateFilter::new(),
            recv_buf: Vec::new(),
            received_packets: 0,
            dropped_packets: 0,
            replayed_packets: 0,
            out_of_order_packets: 0,
            underrun_count: 0,
            output_l: vec![0.0; 2048],
            output_r: vec![0.0; 2048],
            target_buffer_ms: 5.0,
            plc: hifi_core::plc::BurgConcealer::new(),
            playback_started: false,
            sample_rate: 48_000,
        }
    }

    /// Install the 32-byte room key, hex-encoded. Returns `false` if the string
    /// is not exactly 64 hex characters — the previous version walked the input
    /// in pairs and *skipped* anything that failed to parse, so a typo'd or
    /// truncated key produced a short key and a silent authentication failure on
    /// every packet instead of an error the caller could see.
    ///
    /// CRYPTO-02: what is stored is the room key, not an AEAD key. The key that
    /// actually opens a packet is derived from it and the sender's SSRC when the
    /// packet arrives — see `hifi_core::packet::session_cipher`.
    pub fn set_crypto_key(&mut self, hex_key: &str) -> bool {
        #[cfg(feature = "e2ee")]
        {
            match hifi_core::packet::RoomCipher::from_hex(hex_key) {
                Some(room) => {
                    // Re-installing the *same* key is a no-op, not a restart. The
                    // player calls this again on every profile change, and treating
                    // that as a re-key would flush the jitter buffer — an audible
                    // dropout every time the user touches the latency slider.
                    let same = self
                        .crypto
                        .as_ref()
                        .is_some_and(|current| current.has_same_key(&room));
                    self.crypto = Some(room);
                    if !same {
                        // A new key means a new sender, whose counter starts at zero
                        // again; keeping the old window would reject its whole
                        // stream, and keeping the old `expected_seq` would stall it.
                        self.replay.reset();
                        self.jitter.reset();
                    }
                    true
                }
                None => false,
            }
        }
        // Without the `e2ee` feature there is no cipher to install, so report the
        // failure rather than pretending the stream is protected.
        #[cfg(not(feature = "e2ee"))]
        {
            let _ = hex_key;
            false
        }
    }

    /// Forget the installed key; subsequent packets are parsed as cleartext.
    pub fn clear_crypto_key(&mut self) {
        #[cfg(feature = "e2ee")]
        {
            // Only a real transition counts as a restart, for the same reason
            // `set_crypto_key` ignores an unchanged key.
            if self.crypto.take().is_some() {
                self.replay.reset();
                self.jitter.reset();
            }
        }
    }

    pub fn get_output_l_ptr(&self) -> *const f32 {
        self.output_l.as_ptr()
    }

    pub fn get_output_r_ptr(&self) -> *const f32 {
        self.output_r.as_ptr()
    }

    pub fn get_target_buffer_ms(&self) -> f64 {
        self.target_buffer_ms
    }

    pub fn set_target_buffer_ms(&mut self, ms: f64) {
        self.target_buffer_ms = ms;
    }

    /// Receives a raw network UDP packet from JavaScript
    pub fn push_packet(&mut self, packet_data: &[u8]) {
        self.received_packets += 1;

        // The sequence number is read from the cleartext header *before*
        // decryption, because it is what the AEAD nonce is derived from — and it
        // is covered by the tag as associated data, so a tampered value cannot
        // survive authentication.
        let Some(seq) = hifi_core::packet::sequence_from_header(packet_data) else {
            self.dropped_packets += 1;
            return;
        };

        // A packet that cannot fit a slot is rejected here rather than clipped by
        // the jitter buffer: half a packet decodes as misframed audio, and half a
        // FEC payload also skews the `payload_len / 3` primary/parity split.
        if packet_data.len() > hifi_core::packet::RTP_HEADER_SIZE + MAX_PAYLOAD_SIZE {
            self.dropped_packets += 1;
            return;
        }

        self.recv_buf.clear();
        self.recv_buf.extend_from_slice(packet_data);

        // 1. Authenticate and decrypt. Everything below reads
        // `self.recv_buf[..size]`, which is shorter than the datagram by the AEAD
        // tag whenever the payload was sealed.
        //
        // BLOCK-03: this used to run `AudioCrypto::decrypt_frame`, a second and
        // incompatible framing (`counter_le64 || ChaCha20-Poly1305(entire
        // packet)`) whose nonce counter restarts at zero every time a key is
        // installed — so re-keying with the same room key reused the keystream.
        // Every sender in this repository writes
        // `hifi_core::packet::build_rtp_packet` instead: XChaCha20-Poly1305 over
        // the payload only, with the 32-byte header as associated data and the
        // nonce derived from the packet sequence number. Using the shared code
        // path means this receiver can actually decode them.
        #[cfg(feature = "e2ee")]
        let size = {
            let Some(plain_size) =
                hifi_core::packet::decrypt_packet_if_needed(&mut self.recv_buf, &self.crypto, seq)
            else {
                self.dropped_packets += 1;
                return;
            };
            plain_size
        };
        #[cfg(not(feature = "e2ee"))]
        let size = {
            // A build without the `e2ee` feature has no way to open a sealed packet,
            // so the only choice is to play it or drop it — and playing ciphertext
            // means full-scale noise. The flag is in the header, which the sender
            // authenticates, so this is reliable; see `FORMAT_FLAG_ENCRYPTED`.
            if hifi_core::packet::claims_sealed(&self.recv_buf) {
                self.dropped_packets += 1;
                return;
            }
            self.recv_buf.len()
        };

        // 1b. Reject duplicates and replays, but only now — the sequence number is
        // only trustworthy once the tag over it has verified. A replayed packet is
        // authentic by construction, and letting one through is not merely
        // redundant: `JitterBuffer::insert` resynchronises on any sequence more
        // than 256 away from what it expects, so one old datagram re-sent flushes
        // the buffer and drops audio. Counted separately from `dropped_packets`,
        // which means "arrived and was unusable".
        if self.replay.is_duplicate(seq) {
            self.replayed_packets = self.replayed_packets.saturating_add(1);
            return;
        }

        // 2. Parse RTP Header
        let rtp = match hifi_core::packet::RtpPacket::parse(&self.recv_buf[..size]) {
            Some(p) => p,
            None => {
                self.dropped_packets += 1;
                return;
            }
        };

        let format_tag = rtp.format_tag;
        let payload = rtp.payload;

        // A payload too short to frame one sample of its declared format produces
        // no audio *and used to produce no counter either*. Every arm of
        // `decode_payload_to_dsp` sizes itself as `payload.len() / stride`, which is
        // zero for an empty or sub-frame payload, so each decode loop ran zero times
        // and the packet simply vanished: `get_buffered_samples()` stayed at 0,
        // `get_dropped_packets()` stayed at 0, and nothing in `StreamHealth` could
        // say why the stream was silent. The `header-only-no-payload` vector in
        // `tests/fixtures/wire_vectors.json` is exactly that shape — a well-formed
        // 32-byte header with nothing behind it — and it is checked in both
        // `tests/golden_vectors.test.js` (Test 5) and `every_reject_vector_is_refused`
        // on the Rust side.
        //
        // Rejected *here* rather than at decode so it never claims a jitter-buffer
        // slot: a header-only datagram that advanced `expected_seq` would make the
        // real packet carrying that sequence arrive as a late duplicate.
        //
        // `pcm_frame_size` is `None` for Opus and FLAC, whose frames have no fixed
        // size; those fall through to the trailing arm of `decode_payload_to_dsp`,
        // which counts them for its own reason (no decoder in this kernel).
        if let Some(stride) = hifi_core::dsp::AudioFormat::from_tag(format_tag)
            .and_then(hifi_core::dsp::AudioFormat::pcm_frame_size)
            && payload.len() < stride
        {
            self.dropped_packets = self.dropped_packets.saturating_add(1);
            return;
        }

        // The jitter buffer is keyed on 32 bits; the full 48-bit counter only
        // matters for the nonce, and wrap-relative comparisons below are done
        // with `wrapping_*`.
        let seq32 = seq as u32;

        if let Some(expected) = self.jitter.expected_seq {
            let diff = (seq32 as i32).wrapping_sub(expected as i32);
            if diff < 0 && diff >= -(MAX_REORDER_WINDOW as i32) {
                self.out_of_order_packets += 1;
            }
        }

        // 3. Insert into Jitter Buffer
        self.jitter.insert(seq32, format_tag, payload);

        // 4. Drain Buffer
        self.drain_jitter_buffer();
    }

    fn drain_jitter_buffer(&mut self) {
        let mut expected = match self.jitter.expected_seq {
            Some(s) => s,
            None => return,
        };

        // Drain up to MAX_REORDER_WINDOW frames
        let max_drain = MAX_REORDER_WINDOW;
        let mut drained = 0;

        while drained < max_drain {
            if let Some(slot) = self.jitter.take(expected) {
                // S0-2: the whole payload is the frame. There are no trailing parity
                // copies to strip, and no XOR reconstruction to attempt — senders
                // stopped emitting parity, and the only path that ever emitted it
                // (desktop over raw UDP) went to a receiver that discarded it. Loss
                // recovery is NACK/RTX.
                self.decode_payload_to_dsp(slot.format_tag, &slot.payload);
                expected = expected.wrapping_add(1);
            } else {
                // CRITICAL FIX: Prevent 341ms stall if packet is permanently lost.
                // If we have newer packets buffered (highest_seq is 4+ frames ahead), skip this missing packet!
                if let Some(highest) = self.jitter.highest_seq {
                    if (highest as i32).wrapping_sub(expected as i32) > 4 {
                        expected = expected.wrapping_add(1);
                        self.dropped_packets += 1;
                        continue;
                    }
                }

                break;
            }
            drained += 1;
        }

        self.jitter.expected_seq = Some(expected);
    }

    fn decode_payload_to_dsp(&mut self, format_tag: u8, payload: &[u8]) {
        const INV_32768: f32 = 1.0 / 32768.0;
        const INV_8388608: f32 = 1.0 / 8388608.0;
        const INV_2147483648: f32 = 1.0 / 2_147_483_648.0;

        // Only the low nibble is the format; the high bits are flags. This used to
        // compare the *whole* byte, so every packet from the browser sender — which
        // always sets `0x20` (has_ptp) — missed the int24 (`0x24`) and float32
        // (`0x21`) arms and fell through to the int16 branch. That read 6- and
        // 8-byte frames four bytes at a time: full-scale noise at 1.5x and 2x
        // speed, for every mode except int16. `0x80`/`0x40` (FEC parity present)
        // did the same to native senders. `hifi_core::dsp::AudioFormat::from_tag`
        // masks with `0x0F` for exactly this reason, and it is the authority on
        // what each value means.
        let mode = format_tag & 0x0F;

        // Decode PCM and push to `self.dsp`
        // 0 = 16-bit PCM, 1 = 32-bit Float, 2 = 32-bit PCM, 3 = 64-bit Float,
        // 4 = 24-bit PCM. 5 (Opus) and 6 (FLAC) need a decoder this kernel does
        // not carry, so they are dropped rather than played as noise.
        if mode == 1 {
            let frames = payload.len() / 8;
            let ptr = payload.as_ptr();
            let is_aligned = (ptr as usize).is_multiple_of(core::mem::align_of::<f32>());
            if is_aligned {
                // SAFETY: `is_aligned` was just checked against align_of::<f32>(),
                // and `frames * 2` floats occupy `frames * 8` bytes, which is
                // `payload.len()` rounded *down* to a multiple of 8 — so the slice
                // never extends past `payload`. clippy::cast_ptr_alignment cannot
                // see the runtime check, hence the scoped allow.
                #[allow(clippy::cast_ptr_alignment)]
                let float_slice =
                    unsafe { core::slice::from_raw_parts(ptr.cast::<f32>(), frames * 2) };
                self.dsp.push_stereo_interleaved_slice(float_slice);
            } else {
                for i in 0..frames {
                    let l_bits = u32::from_le_bytes([
                        payload[i * 8],
                        payload[i * 8 + 1],
                        payload[i * 8 + 2],
                        payload[i * 8 + 3],
                    ]);
                    let r_bits = u32::from_le_bytes([
                        payload[i * 8 + 4],
                        payload[i * 8 + 5],
                        payload[i * 8 + 6],
                        payload[i * 8 + 7],
                    ]);
                    self.dsp
                        .push_stereo(f32::from_bits(l_bits), f32::from_bits(r_bits));
                }
            }
        } else if mode == 4 {
            let frames = payload.len() / 6;
            for i in 0..frames {
                let l_raw = (payload[i * 6] as i32)
                    | ((payload[i * 6 + 1] as i32) << 8)
                    | ((payload[i * 6 + 2] as i32) << 16);
                let l_int = if (l_raw & 0x800000) != 0 {
                    l_raw | !0xFFFFFF
                } else {
                    l_raw
                };
                let r_raw = (payload[i * 6 + 3] as i32)
                    | ((payload[i * 6 + 4] as i32) << 8)
                    | ((payload[i * 6 + 5] as i32) << 16);
                let r_int = if (r_raw & 0x800000) != 0 {
                    r_raw | !0xFFFFFF
                } else {
                    r_raw
                };
                let l = (l_int as f32) * INV_8388608;
                let r = (r_int as f32) * INV_8388608;
                self.dsp.push_stereo(l, r);
            }
        } else if mode == 2 {
            // 32-bit PCM. Scaled by 2^31 rather than 2^31-1, matching
            // `hifi_core::dsp` — dividing by the odd value would let full-scale
            // negative expand past -1.0.
            let frames = payload.len() / 8;
            for i in 0..frames {
                let l_int = i32::from_le_bytes([
                    payload[i * 8],
                    payload[i * 8 + 1],
                    payload[i * 8 + 2],
                    payload[i * 8 + 3],
                ]);
                let r_int = i32::from_le_bytes([
                    payload[i * 8 + 4],
                    payload[i * 8 + 5],
                    payload[i * 8 + 6],
                    payload[i * 8 + 7],
                ]);
                self.dsp.push_stereo(
                    (l_int as f32) * INV_2147483648,
                    (r_int as f32) * INV_2147483648,
                );
            }
        } else if mode == 3 {
            // 64-bit float, 16 bytes per stereo frame. The ring is f32, so this
            // narrows on the way in — but it has to be *read* as f64 or every
            // sample is garbage.
            let frames = payload.len() / 16;
            for i in 0..frames {
                let mut lb = [0u8; 8];
                let mut rb = [0u8; 8];
                lb.copy_from_slice(&payload[i * 16..i * 16 + 8]);
                rb.copy_from_slice(&payload[i * 16 + 8..i * 16 + 16]);
                self.dsp
                    .push_stereo(f64::from_le_bytes(lb) as f32, f64::from_le_bytes(rb) as f32);
            }
        } else if mode == 0 {
            let frames = payload.len() / 4;
            for i in 0..frames {
                let l_int = i16::from_le_bytes([payload[i * 4], payload[i * 4 + 1]]);
                let r_int = i16::from_le_bytes([payload[i * 4 + 2], payload[i * 4 + 3]]);
                let l = (l_int as f32) * INV_32768;
                let r = (r_int as f32) * INV_32768;
                self.dsp.push_stereo(l, r);
            }
        } else {
            // Opus (5), FLAC (6) and anything undefined. This branch used to be the
            // int16 decoder, so a compressed stream — which the desktop sender will
            // happily send — was expanded as raw PCM: continuous full-scale noise.
            // There is no Opus or FLAC decoder in this kernel, so the honest
            // outcome is to drop the packet and let the caller see the count.
            self.dropped_packets = self.dropped_packets.saturating_add(1);
        }
    }

    /// Returns the number of samples currently available in the ring buffer for playback.
    /// This is the primary metric used by the AudioWorklet PLL to measure buffer health.
    pub fn get_buffered_samples(&self) -> f64 {
        let write = self.dsp.get_write_idx();
        let read = self.dsp.get_read_idx();
        let cap = self.dsp.get_capacity() as f64;
        let buffered = (write as f64) - read;
        // Handle ring-buffer wrap: if write is behind read, add capacity.
        if buffered < 0.0 {
            buffered + cap
        } else {
            buffered
        }
    }

    pub fn get_underruns(&self) -> u32 {
        self.underrun_count
    }

    pub fn get_dropped_packets(&self) -> u32 {
        self.dropped_packets
    }

    /// Packets that authenticated but had a sequence number already seen — a
    /// duplicate from FEC or multipath, or a deliberate replay.
    pub fn get_replayed_packets(&self) -> u32 {
        self.replayed_packets
    }

    pub fn get_out_of_order_packets(&self) -> u32 {
        self.out_of_order_packets
    }

    /// Pulls ready audio frames out of the DLL tracker
    pub fn read_audio_block(
        &mut self,
        frames: usize,
        smoothed_count: f64,
        target_count: f64,
        ratio: f64,
        is_studio: bool,
    ) -> f64 {
        if frames > self.output_l.len() {
            return 1.0;
        }

        // C6/M7 + S0-7. Three states, where there used to be two:
        //
        //  - not started: hold output until the ring has a whole target's worth of
        //    audio. Entered at construction and re-entered on every underrun, which is
        //    the gate this kernel was missing — resuming the instant one frame appears
        //    guarantees the next callback underruns too.
        //  - starved: conceal, count it once, and re-arm the gate.
        //  - running: render, and hand the rendered block to the concealer so the model
        //    it fits is the audio the user actually heard, not the ring's contents.
        //
        // Concealment in the first two cases rather than `fill(0.0)`: on a cold start the
        // concealer has no history and returns silence anyway, so this costs nothing there
        // and is a fade-and-extrapolate everywhere it matters.
        //
        // The gate's depth is `target_count` — the caller's *live* target in frames —
        // deliberately, not this struct's `target_buffer_ms`. Those are two different
        // numbers today: the worklet adapts `TARGET_HEADROOM` every callback and passes
        // it here, while nothing in the repository ever calls `set_target_buffer_ms`, so
        // that field has sat at its 5.0 default since it was written. Prebuffering to a
        // stale 5 ms while the controller is asking for 40 would re-arm the gate and then
        // release it below the depth the controller wants, which is a slow underrun loop
        // rather than a fix for one.
        let available = self.get_buffered_samples();
        // A non-finite or absurd target must not be able to wedge output off forever;
        // half the ring is the most that can ever be waited for.
        let ceiling = (self.dsp.get_capacity() as f64) * 0.5;
        let prebuffer = if target_count.is_finite() {
            target_count.clamp(frames as f64, ceiling.max(frames as f64))
        } else {
            frames as f64
        };

        if !self.playback_started {
            if available < prebuffer {
                self.plc.conceal_block(
                    &mut self.output_l[..frames],
                    &mut self.output_r[..frames],
                    self.sample_rate,
                );
                return 1.0;
            }
            self.playback_started = true;
        }

        if available < frames as f64 {
            // Counted on the running → starved transition only, matching the native
            // ring: a per-callback count would report the length of the outage rather
            // than the number of outages.
            self.underrun_count = self.underrun_count.saturating_add(1);
            self.playback_started = false;
            self.plc.conceal_block(
                &mut self.output_l[..frames],
                &mut self.output_r[..frames],
                self.sample_rate,
            );
            return 1.0;
        }

        let ratio = self.dsp.process_batch_playback_pll(
            &mut self.output_l,
            &mut self.output_r,
            frames,
            smoothed_count,
            target_count,
            ratio,
            is_studio,
        );
        self.plc
            .observe_block(&self.output_l[..frames], &self.output_r[..frames]);
        ratio
    }

    /// Tell the kernel the rate its output is being consumed at. Used for the
    /// concealment hold/fade schedule only; it does **not** resample.
    pub fn set_sample_rate(&mut self, rate: u32) {
        self.sample_rate = rate.clamp(8_000, 384_000);
    }

    /// Frames of concealed audio produced since construction. Distinct from
    /// [`Self::get_underruns`], which counts outages rather than their length — a
    /// receiver with one long stall and one with a hundred short ones look identical
    /// in the underrun count and nothing alike here.
    pub fn get_concealed_frames(&self) -> u32 {
        self.plc.total_concealed().min(u64::from(u32::MAX)) as u32
    }

    pub fn set_read_idx(&mut self, idx: f64) {
        self.dsp.set_read_idx(idx);
    }
    pub fn get_read_idx(&self) -> f64 {
        self.dsp.get_read_idx()
    }
    pub fn get_true_peak_db(&self) -> f32 {
        self.dsp.get_true_peak_db()
    }
    pub fn get_true_peak_l_db(&self) -> f32 {
        self.dsp.get_true_peak_l_db()
    }
    pub fn get_true_peak_r_db(&self) -> f32 {
        self.dsp.get_true_peak_r_db()
    }
    pub fn set_fir_enabled(&mut self, enabled: bool) {
        self.dsp.set_fir_enabled(enabled);
    }
    pub fn set_fir_taps(&mut self, l: &[f32], r: &[f32]) {
        self.dsp.set_fir_taps(l, r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_crypto_key_reports_failure_for_a_bad_key() {
        let mut kernel = FatKernel::new(4096);
        assert!(!kernel.set_crypto_key("not a key"));
        assert!(kernel.set_crypto_key(&"ab".repeat(32)));
        kernel.clear_crypto_key();
    }

    #[test]
    fn a_runt_packet_is_dropped_not_indexed_past_its_end() {
        // `push_packet` reads the sequence number out of the header before doing
        // anything else; anything shorter than a header has to be rejected there.
        let mut kernel = FatKernel::new(4096);
        kernel.push_packet(&[0u8; 8]);
        assert_eq!(kernel.received_packets, 1);
        assert_eq!(kernel.dropped_packets, 1);
    }

    /// Buffered frames as a whole number. The ring holds an exact count, but
    /// comparing the `f32` accessor against a literal trips `clippy::float_cmp`.
    fn buffered_frames(kernel: &FatKernel) -> usize {
        kernel.get_buffered_samples() as usize
    }

    /// One cleartext packet of `frames` silent stereo frames in `mode`.
    fn packet(mode: u8, frames: usize, bytes_per_frame: usize, seq: u64) -> Vec<u8> {
        let mut buf = Vec::new();
        hifi_core::packet::build_rtp_packet(
            &mut buf,
            // `0x20` is has_ptp, which the browser sender always sets: the format
            // is the low nibble, and only the low nibble.
            mode | 0x20,
            48_000,
            seq,
            0,
            0x1234_abcd,
            &alloc::vec![0u8; frames * bytes_per_frame],
            &None,
        );
        buf
    }

    #[test]
    fn the_format_is_the_low_nibble_not_the_whole_byte() {
        // Regression: `decode_payload_to_dsp` compared the whole format byte, so
        // every packet carrying a flag — has_ptp on all browser captures, FEC on
        // native ones — fell through to the int16 decoder. A 6-byte int24 frame
        // read four bytes at a time yields 1.5x the frames of noise.
        for (mode, bytes_per_frame) in [(0u8, 4usize), (1, 8), (2, 8), (3, 16), (4, 6)] {
            let mut kernel = FatKernel::new(65536);
            kernel.push_packet(&packet(mode, 240, bytes_per_frame, 0));
            assert_eq!(
                kernel.dropped_packets, 0,
                "mode {mode} must decode, not drop"
            );
            assert_eq!(
                buffered_frames(&kernel),
                240,
                "mode {mode} must yield exactly one frame per wire frame"
            );
        }
    }

    #[test]
    fn a_payload_larger_than_one_datagram_is_not_truncated() {
        // The jitter buffer used to hold `[u8; 1500]` per slot and fill it with
        // `payload.len().min(1500)`. The desktop sender streams 480-frame chunks
        // over TCP, so a float32 packet (3840 B) arrived, was clipped to 1500, and
        // played as 187 frames of misframed audio — silently, with no counter
        // moving. These are the real sizes that sender emits.
        for (mode, bytes_per_frame) in [(0u8, 4usize), (1, 8), (4, 6), (3, 16)] {
            let mut kernel = FatKernel::new(65536);
            kernel.push_packet(&packet(mode, 480, bytes_per_frame, 0));
            assert_eq!(kernel.dropped_packets, 0, "mode {mode} must decode");
            assert_eq!(
                buffered_frames(&kernel),
                480,
                "mode {mode} must keep every frame of a {}-byte payload",
                480 * bytes_per_frame
            );
        }
    }

    #[test]
    fn an_absurd_payload_is_dropped_and_counted() {
        // Past the cap the packet is refused outright rather than stored in part:
        // a clipped payload decodes as misframed audio, and a clipped FEC payload
        // also skews the `payload_len / 3` primary/parity split.
        let mut kernel = FatKernel::new(65536);
        let over_cap = (MAX_PAYLOAD_SIZE / 4) + 1;
        kernel.push_packet(&packet(0, over_cap, 4, 0));
        assert_eq!(kernel.dropped_packets, 1, "an oversize packet is dropped");
        assert_eq!(
            buffered_frames(&kernel),
            0,
            "and no part of it reaches the ring"
        );
    }

    #[test]
    fn a_compressed_payload_is_dropped_rather_than_played_as_noise() {
        // Opus (5) and FLAC (6) need a decoder this kernel does not carry. They
        // used to land in the int16 branch and expand to full-scale noise.
        for mode in [5u8, 6, 7] {
            let mut kernel = FatKernel::new(65536);
            kernel.push_packet(&packet(mode, 240, 4, 0));
            assert_eq!(kernel.dropped_packets, 1, "mode {mode} must be dropped");
            assert_eq!(buffered_frames(&kernel), 0);
        }
    }

    #[test]
    fn a_payload_too_short_to_frame_one_sample_is_counted_not_ignored() {
        // Regression, and the defect class rather than the instance: every decode
        // arm sizes itself `payload.len() / stride`, so a payload shorter than one
        // frame produced zero iterations and moved no counter at all. A 32-byte
        // header with nothing behind it — `header-only-no-payload` in
        // `tests/fixtures/wire_vectors.json` — was therefore indistinguishable from
        // a packet that never arrived, and the health strip could not say why the
        // stream was silent.
        //
        // Both ends of the range matter: an empty payload, and one byte short of a
        // single frame.
        for (mode, stride) in [(0u8, 4usize), (1, 8), (2, 8), (3, 16), (4, 6)] {
            for short_len in [0usize, stride - 1] {
                let mut kernel = FatKernel::new(65536);
                let mut buf = Vec::new();
                hifi_core::packet::build_rtp_packet(
                    &mut buf,
                    mode | 0x20,
                    48_000,
                    0,
                    0,
                    0x1234_abcd,
                    &alloc::vec![0u8; short_len],
                    &None,
                );
                kernel.push_packet(&buf);
                assert_eq!(
                    kernel.dropped_packets, 1,
                    "mode {mode} with a {short_len}-byte payload must be counted \
                     as dropped, not silently discarded"
                );
                assert_eq!(
                    buffered_frames(&kernel),
                    0,
                    "mode {mode} with a {short_len}-byte payload must not reach the ring"
                );
                assert_eq!(
                    kernel.get_underruns(),
                    0,
                    "mode {mode}: a rejected packet is not an underrun"
                );
            }
        }
    }

    #[test]
    fn a_replayed_packet_is_counted_and_does_not_reach_the_ring() {
        let mut kernel = FatKernel::new(65536);
        let first = packet(0, 240, 4, 0);
        let second = packet(0, 240, 4, 1);
        kernel.push_packet(&first);
        kernel.push_packet(&second);
        let buffered = buffered_frames(&kernel);
        assert_eq!(kernel.get_replayed_packets(), 0);

        kernel.push_packet(&first);
        kernel.push_packet(&second);
        assert_eq!(kernel.get_replayed_packets(), 2);
        assert_eq!(
            buffered_frames(&kernel),
            buffered,
            "a replay must not add audio"
        );
    }

    #[test]
    fn re_keying_lets_a_sender_start_over_at_sequence_zero() {
        let mut kernel = FatKernel::new(65536);
        assert!(kernel.set_crypto_key(&"ab".repeat(32)));
        for seq in 0..4 {
            kernel.push_packet(&sealed(0, 240, 4, seq, &"ab".repeat(32)));
        }
        let buffered = kernel.get_buffered_samples();
        assert!(buffered > 0.0);

        // New room key, new sender, sequence 0 again.
        assert!(kernel.set_crypto_key(&"cd".repeat(32)));
        kernel.push_packet(&sealed(0, 240, 4, 0, &"cd".repeat(32)));
        assert_eq!(kernel.get_replayed_packets(), 0);
        assert!(
            kernel.get_buffered_samples() > buffered,
            "the re-keyed stream must play"
        );
    }

    #[test]
    fn re_installing_the_same_key_does_not_flush_the_stream() {
        // The player re-sends the key on every profile change; treating that as a
        // re-key would drop the jitter buffer and with it the audio in flight.
        let key = "ab".repeat(32);
        let mut kernel = FatKernel::new(65536);
        assert!(kernel.set_crypto_key(&key));
        kernel.push_packet(&sealed(0, 240, 4, 0, &key));
        kernel.push_packet(&sealed(0, 240, 4, 1, &key));
        let buffered = kernel.get_buffered_samples();

        assert!(kernel.set_crypto_key(&key));
        // Same key: the window must still remember sequence 1.
        kernel.push_packet(&sealed(0, 240, 4, 1, &key));
        assert_eq!(kernel.get_replayed_packets(), 1);
        kernel.push_packet(&sealed(0, 240, 4, 2, &key));
        assert!(kernel.get_buffered_samples() > buffered);
    }

    /// One sealed packet of silent frames, built the way every sender builds them.
    fn sealed(mode: u8, frames: usize, bytes_per_frame: usize, seq: u64, hex_key: &str) -> Vec<u8> {
        const SSRC: u32 = 0x1234_abcd;
        let mut buf = Vec::new();
        hifi_core::packet::build_rtp_packet(
            &mut buf,
            mode | 0x20,
            48_000,
            seq,
            0,
            SSRC,
            &alloc::vec![0u8; frames * bytes_per_frame],
            // CRYPTO-02: a sender seals with the session cipher for its own SSRC,
            // which is the one the kernel re-derives from the header.
            &hifi_core::packet::key_from_hex(hex_key)
                .map(|key| hifi_core::packet::session_cipher(&key, SSRC)),
        );
        buf
    }

    /// One cleartext float32 packet carrying a 440 Hz tone, so the concealer has
    /// something to model. `packet()` above sends silence, which is indistinguishable
    /// from a broken concealer.
    fn tone_packet(frames: usize, seq: u64, phase: usize) -> Vec<u8> {
        let mut payload = alloc::vec::Vec::with_capacity(frames * 8);
        for i in 0..frames {
            let t = (phase + i) as f32 / 48_000.0;
            let s = (core::f32::consts::TAU * 440.0 * t).sin() * 0.5;
            payload.extend_from_slice(&s.to_le_bytes());
            payload.extend_from_slice(&s.to_le_bytes());
        }
        let mut buf = Vec::new();
        hifi_core::packet::build_rtp_packet(
            &mut buf,
            1 | 0x20,
            48_000,
            seq,
            0,
            0x1234_abcd,
            &payload,
            &None,
        );
        buf
    }

    /// C6/M7 + S0-7: the gate this kernel did not have.
    ///
    /// The three states have to be distinguishable from the outside, and the one that
    /// was broken is the third: after a starved callback the old code resumed on the
    /// very next one, whatever the ring held. With a 128-frame quantum and a 5 ms
    /// target that meant ~112 further underruns before the ring refilled, reported as
    /// 112 separate outages and heard as a buzz rather than one gap.
    #[test]
    fn an_underrun_re_arms_the_prebuffer_gate() {
        let mut kernel = FatKernel::new(65536);
        kernel.set_sample_rate(48_000);
        // The gate's depth is the *caller's* target, as the worklet passes it: 240 frames
        // is 5 ms at 48 kHz. `set_target_buffer_ms` deliberately has no effect here —
        // see the comment in `read_audio_block`.
        const TARGET: f64 = 240.0;

        // Cold start. Not enough to fill the target, so nothing is rendered — and it is
        // not counted as an underrun either, because nothing was playing to interrupt.
        kernel.push_packet(&tone_packet(128, 0, 0));
        kernel.read_audio_block(128, TARGET, TARGET, 1.0, false);
        assert_eq!(kernel.get_underruns(), 0, "a cold start is not an outage");
        assert!(
            kernel.get_concealed_frames() > 0,
            "the gate conceals rather than idling"
        );

        // Over target: playback starts and stays started while the ring holds up.
        kernel.push_packet(&tone_packet(240, 1, 128));
        let before = kernel.get_concealed_frames();
        kernel.read_audio_block(128, TARGET, TARGET, 1.0, false);
        assert_eq!(kernel.get_underruns(), 0);
        assert_eq!(
            before,
            kernel.get_concealed_frames(),
            "a served block conceals nothing"
        );

        // Drain it. 368 frames pushed, 128 consumed; two more blocks empty it.
        kernel.read_audio_block(128, TARGET, TARGET, 1.0, false);
        kernel.read_audio_block(128, TARGET, TARGET, 1.0, false);
        assert_eq!(
            kernel.get_underruns(),
            1,
            "one outage, counted on the transition"
        );

        // The gate is what this test exists for: a single frame arriving does not
        // restart playback, and the wait is not counted as further outages.
        kernel.push_packet(&tone_packet(8, 2, 368));
        kernel.read_audio_block(128, TARGET, TARGET, 1.0, false);
        assert_eq!(
            kernel.get_underruns(),
            1,
            "the gate held, so the outage was not re-counted 112 times"
        );

        // A full target's worth releases it.
        kernel.push_packet(&tone_packet(400, 3, 376));
        kernel.read_audio_block(128, TARGET, TARGET, 1.0, false);
        assert_eq!(kernel.get_underruns(), 1);
    }

    /// The defect M7 names for the browser: `fill(0.0)`. A gap bounded by two
    /// full-amplitude steps is the worst case for audibility because a step is
    /// broadband; concealment has to continue the waveform instead.
    #[test]
    fn a_starved_block_is_concealed_not_zeroed() {
        let mut kernel = FatKernel::new(65536);
        kernel.set_sample_rate(48_000);
        const TARGET: f64 = 240.0;

        // Fill well past the target and render enough blocks for the concealer to have
        // a window of real output to fit.
        for seq in 0..4u64 {
            kernel.push_packet(&tone_packet(240, seq, (seq as usize) * 240));
        }
        for _ in 0..7 {
            kernel.read_audio_block(128, TARGET, TARGET, 1.0, false);
        }

        // Now starve it and inspect what came out.
        let mut peak = 0.0f32;
        let mut sum = 0.0f32;
        loop {
            let before = kernel.get_concealed_frames();
            kernel.read_audio_block(128, TARGET, TARGET, 1.0, false);
            if kernel.get_concealed_frames() > before {
                break;
            }
        }
        for i in 0..128 {
            let l = kernel.output_l[i];
            peak = peak.max(l.abs());
            sum += l;
        }
        assert!(
            peak > 0.05,
            "the fill continued the tone rather than zeroing: peak {peak}"
        );
        assert!(peak < 2.0, "and stayed bounded: peak {peak}");
        // No DC step: the old native concealer decayed towards a constant offset and
        // the old browser one stepped straight to zero. Either shows up as a mean.
        assert!(
            (sum / 128.0).abs() < 0.3 * peak,
            "mean {} against peak {peak}",
            sum / 128.0
        );
    }
}
