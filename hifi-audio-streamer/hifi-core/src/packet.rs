// `parse_audio_packet` — the only consumer of these — is
// `#[cfg(not(target_arch = "wasm32"))]`, so importing them on wasm32 was four
// unused-import warnings in every WASM build.
#[cfg(not(target_arch = "wasm32"))]
use crate::dsp::{AudioFormat, AudioRingBuffer, extract_primary_payload};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, AeadInOut, KeyInit, Payload},
};
use hkdf::Hkdf;
use sha2::Sha256;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::Ordering;

/// Replay/duplicate suppression over a 512-packet sliding window.
///
/// This used to *guess* the high bits of the sequence number with an SRTP-style
/// rollover-counter heuristic, because the wire format only carried the low 16
/// bits (see `sequence_from_header` for what changed). Guessing was wrong in two
/// ways that both broke E2EE outright, since the AEAD nonce is derived from the
/// full sequence number:
///
/// * A receiver that joined mid-stream started its rollover counter at zero, so
///   its reconstruction was short by `65536 × wraps` forever — every packet
///   failed authentication for anyone who tuned in after the first 65 536
///   packets (~78 s at 840 pps).
/// * A loss burst of ≥ 32 768 packets moved the heuristic the wrong way and
///   desynchronised it permanently.
///
/// The full sequence number is now on the wire, so this type just tracks what it
/// has already seen.
pub struct DuplicateFilter {
    highest_seq: u64,
    /// Bit *i* marks `highest_seq - i` as seen. Bit 0 is `highest_seq` itself.
    bitmap: [u64; 8],
    initialized: bool,
}

impl Default for DuplicateFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl DuplicateFilter {
    /// How far back a reordered packet may arrive and still be distinguished
    /// from an ancient replay: 512 packets ≈ 610 ms at 840 pps.
    pub const WINDOW: u64 = 512;

    #[must_use]
    pub fn new() -> Self {
        Self {
            highest_seq: 0,
            bitmap: [0; 8],
            initialized: false,
        }
    }

    /// Forget the stream. Call on a re-key or a deliberate restart, where the
    /// sender's counter legitimately goes back to zero — without this, a fresh
    /// stream starting at seq 0 behind an old high-water mark is discarded whole.
    pub fn reset(&mut self) {
        self.highest_seq = 0;
        self.bitmap = [0; 8];
        self.initialized = false;
    }

    /// Record `seq` and report whether it had already been seen.
    ///
    /// Anything older than [`Self::WINDOW`] behind the high-water mark is
    /// reported as a duplicate: it cannot be distinguished from a replay, and at
    /// that age it is far too late to play out anyway.
    ///
    /// Call this **after** the packet has authenticated. The sequence number is
    /// covered by the AEAD tag, so before that it is attacker-controlled, and one
    /// forged packet claiming a far-future sequence would advance the high-water
    /// mark and make every genuine packet behind it look like a replay.
    pub fn is_duplicate(&mut self, seq: u64) -> bool {
        if !self.initialized {
            self.initialized = true;
            self.highest_seq = seq;
            self.bitmap = [0; 8];
            self.bitmap[0] = 1;
            return false;
        }

        if seq > self.highest_seq {
            let advance = seq - self.highest_seq;
            if advance >= Self::WINDOW {
                self.bitmap = [0; 8];
            } else {
                shift_bitmap_left(&mut self.bitmap, advance as usize);
            }
            self.highest_seq = seq;
            self.bitmap[0] |= 1;
            return false;
        }

        let age = self.highest_seq - seq;
        if age >= Self::WINDOW {
            return true;
        }
        let (word, bit) = ((age / 64) as usize, age % 64);
        let mask = 1u64 << bit;
        if self.bitmap[word] & mask != 0 {
            return true;
        }
        self.bitmap[word] |= mask;
        false
    }
}

fn shift_bitmap_left(bitmap: &mut [u64; 8], by: usize) {
    let words = by / 64;
    let bits = by % 64;
    if words > 0 {
        for i in (words..8).rev() {
            bitmap[i] = bitmap[i - words];
        }
        for slot in bitmap.iter_mut().take(words.min(8)) {
            *slot = 0;
        }
    }
    if bits > 0 {
        let mut carry = 0u64;
        for word in bitmap.iter_mut() {
            let new_carry = *word >> (64 - bits);
            *word = (*word << bits) | carry;
            carry = new_carry;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
use crate::codec::{FlacDecoderWrapper, OpusDecoderWrapper};

pub const RTP_HEADER_SIZE: usize = 32;

/// Widest sequence number the header can carry: 16 bits in the RTP `seq` field
/// plus the 32-bit rollover counter in the extension. 2^48 packets is ~10^10
/// years at 840 pps, so this is a formality rather than a limit.
pub const MAX_SEQ: u64 = (1 << 48) - 1;

/// Recover the full sequence number from a packet header.
///
/// BLOCK-01: bytes 28..32 used to hold `seq >> 32` while bytes 2..4 held
/// `seq & 0xFFFF`, so **bits 16..32 were never transmitted at all**. Receivers
/// papered over the gap by guessing the missing bits from a local rollover
/// counter, which is unrecoverably wrong for anyone who joins mid-stream — and
/// since the AEAD nonce is derived from the sequence number, wrong bits mean
/// every packet fails authentication. The field now holds `seq >> 16`, so the
/// wire carries the whole 48-bit counter and no receiver has to infer anything.
#[must_use]
pub fn sequence_from_header(packet: &[u8]) -> Option<u64> {
    if packet.len() < RTP_HEADER_SIZE {
        return None;
    }
    let seq_low = u16::from_be_bytes([packet[2], packet[3]]);
    let seq_high = u32::from_be_bytes([packet[28], packet[29], packet[30], packet[31]]);
    Some((u64::from(seq_high) << 16) | u64::from(seq_low))
}

/// Size of the Poly1305 authentication tag appended to an encrypted payload.
pub const AEAD_TAG_SIZE: usize = 16;

/// Offset of the format byte in the RTP extension: flags in the high nibble,
/// [`AudioFormat`](crate::AudioFormat) tag in the low one.
pub const FORMAT_BYTE_OFFSET: usize = 24;

/// Set on the format byte of a sealed packet.
///
/// Without it there is nothing on the wire that distinguishes ciphertext from
/// PCM. A receiver holding no room key returned the datagram untouched from
/// [`decrypt_packet_if_needed`] and handed 16 bytes of Poly1305 tag plus a
/// payload of ciphertext to the sample decoder, which played it: uniformly
/// distributed bytes read as full-scale samples, i.e. digital white noise at
/// whatever rate the (cleartext) header claims, straight into headphones. Nor
/// can the condition be inferred from the length — a sealed int16 payload is
/// `frames * 4 + 16` bytes, still a whole number of frames.
///
/// The flag is stamped by [`seal_payload_in_place`] *before* the AEAD call, so it
/// is covered by the tag along with the rest of the header and cannot be flipped
/// in flight without failing authentication. `0x10` is one of the two bits of the
/// high nibble left over now that S0-2 has retired the XOR parity copies
/// (`0x40` is free, `0x20` marks a PTP timestamp, `0x80` is
/// [`FLAG_INBAND_FEC`]).
pub const FORMAT_FLAG_ENCRYPTED: u8 = 0x10;

/// Set when an Opus payload carries in-band LBRR redundancy for the *previous*
/// frame, so a receiver that sees a sequence gap may usefully ask its decoder to
/// recover from it.
///
/// S0-2 freed this bit (it used to mark the first XOR parity copy) and S0-3 gave it
/// a real meaning: whether LBRR exists depends on encoder settings the receiver
/// cannot see — `RESTRICTED_LOWDELAY` disables SILK, and therefore LBRR, outright.
/// Without this flag the receiver guessed, and on the low-latency profile it always
/// guessed wrong.
pub const FLAG_INBAND_FEC: u8 = 0x80;

/// Length of the per-session nonce prefix that pads the sequence number out to
/// XChaCha's 24-byte nonce.
pub const NONCE_PREFIX_SIZE: usize = 16;

/// The session cipher plus its nonce prefix, as every endpoint holds it.
///
/// Named so that crates which only need to *carry* one (the WASM capture path)
/// do not have to depend on `chacha20poly1305` directly. Build one with
/// [`session_cipher`], never from a room key directly.
pub type PacketCipher = (XChaCha20Poly1305, [u8; NONCE_PREFIX_SIZE]);

/// HKDF context string. Changing it changes every key on the wire.
const KDF_INFO: &[u8] = b"hifi-audio-streamer/v9 session key+nonce-prefix";

/// Derive one session's cipher from the room key and the sender's SSRC.
///
/// CRYPTO-02. The room key used to *be* the AEAD key at every endpoint, and the
/// nonce prefix was literally `room_key[0..16]`. Two things were wrong with that
/// beyond the nonce reuse CRYPTO-01 fixed by binding the SSRC into the nonce:
///
/// 1. Half the AEAD key was being used as public nonce material. It is never put
///    on the wire — the nonce is reconstructed from the header at both ends — so
///    nothing leaked, but the invariant that kept it secret was "no code path
///    ever transmits or logs a nonce", which is not an invariant a wire format
///    should rest on. The prefix is now the tail of an HKDF output and carries no
///    key material at all.
/// 2. The room key was used directly for the audio AEAD *and* fed to the ECDH
///    handshake's own HKDF as a salt. One secret in two protocols with no domain
///    separation is how cross-protocol attacks start; [`KDF_INFO`] separates
///    this use from every other.
///
/// `salt = ssrc` gives each session its own key, so a key recovered from one
/// session's ciphertext (by cryptanalysis, a side channel, or a memory dump of a
/// receiver) does not open any other session in the room, and so a receiver
/// holding one session's cipher cannot forge packets that authenticate as
/// another's. HKDF's extract step means the derivation is not invertible: the
/// session key does not reveal the room key.
///
/// What this does **not** fix: the SSRC is 32 bits, so two sessions can draw the
/// same one, and they then derive the same key *and* the same nonces — the
/// CRYPTO-01 reuse, at birthday probability (~1% across 10^4 sessions sharing a
/// room key for their lifetime). Closing that needs more session entropy than
/// the 32-byte header carries today, so it is a wire-format change, not a
/// derivation change.
#[must_use]
pub fn session_cipher(room_key: &[u8; 32], ssrc: u32) -> PacketCipher {
    let mut okm = [0u8; 32 + NONCE_PREFIX_SIZE];
    // `expand` only fails past 255 hash blocks; 48 bytes is one and a half.
    Hkdf::<Sha256>::new(Some(&ssrc.to_be_bytes()), room_key)
        .expand(KDF_INFO, &mut okm)
        .expect("48 bytes is well inside HKDF-SHA256's output limit");

    let mut key = [0u8; 32];
    key.copy_from_slice(&okm[..32]);
    let mut prefix = [0u8; NONCE_PREFIX_SIZE];
    prefix.copy_from_slice(&okm[32..]);
    (XChaCha20Poly1305::new((&key).into()), prefix)
}

/// Decode a 64-character hex room key.
///
/// Strict: a key of the wrong length, or with a single non-hex character, is
/// rejected outright. The WASM kernel previously walked the string in pairs and
/// *skipped* whatever failed to parse, so a truncated key silently produced a
/// short one and then failed authentication on every packet with no diagnostic.
///
/// Shared by [`RoomCipher::from_hex`] on the receive side and by senders, which
/// derive a single [`session_cipher`] from their own SSRC instead of holding a
/// `RoomCipher`, so that the parsing cannot drift between the two.
#[must_use]
pub fn key_from_hex(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.as_bytes();
    if hex.len() != 64 {
        return None;
    }
    let mut key = [0u8; 32];
    for (byte, pair) in key.iter_mut().zip(hex.chunks_exact(2)) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        *byte = ((hi << 4) | lo) as u8;
    }
    Some(key)
}

/// A room key, plus the session cipher last derived from it.
///
/// A sender knows its own SSRC and could derive once, but a receiver learns it
/// from each packet — and on a shared room key it may see several senders. So the
/// receive path holds the room key and derives on demand, caching the last SSRC
/// it saw: a stream from one sender costs one HKDF for its whole lifetime, and
/// alternating senders cost one per packet, which is a few microseconds against
/// the AEAD that follows it.
///
/// S3-2: the cache lives behind its own `RwLock` so that [`Self::for_ssrc`] — and
/// therefore [`decrypt_packet_if_needed`] — needs only `&self`. It used to take
/// `&mut self`, which forced every caller to hold an *exclusive* lock on the whole
/// cipher for the duration of a decrypt. On the receiver that meant a write lock
/// taken 840–1700 times a second, on the highest-priority thread in the process,
/// serialising the UDP and TCP paths against each other and against the control
/// thread that installs keys. The steady state now takes a shared read lock and the
/// exclusive one only when the SSRC actually changes, which for one stream is once.
pub struct RoomCipher {
    room_key: [u8; 32],
    cached: std::sync::RwLock<Option<(u32, std::sync::Arc<PacketCipher>)>>,
}

impl RoomCipher {
    #[must_use]
    pub fn new(room_key: [u8; 32]) -> Self {
        Self {
            room_key,
            cached: std::sync::RwLock::new(None),
        }
    }

    /// As [`key_from_hex`], wrapped.
    #[must_use]
    pub fn from_hex(hex: &str) -> Option<Self> {
        Some(Self::new(key_from_hex(hex)?))
    }

    /// Whether two instances hold the same room key.
    ///
    /// Receivers use this to tell "the player re-installed the key it already had"
    /// from a genuine re-key, which has to flush the jitter buffer. The key bytes
    /// themselves are deliberately not exposed; a plain comparison is enough here
    /// because both operands are already in this process's memory — nothing an
    /// attacker can time is being compared.
    #[must_use]
    pub fn has_same_key(&self, other: &Self) -> bool {
        self.room_key == other.room_key
    }

    /// The cipher for one SSRC, deriving it if it is not the cached one.
    ///
    /// Returns an `Arc` rather than a borrow: the cache is behind a lock, so no
    /// reference into it can outlive the guard. The clone is one atomic increment
    /// against the HKDF it avoids.
    #[must_use]
    pub fn for_ssrc(&self, ssrc: u32) -> std::sync::Arc<PacketCipher> {
        // Fast path: the same sender as last packet, shared lock only.
        if let Ok(guard) = self.cached.read()
            && let Some((cached_ssrc, cipher)) = guard.as_ref()
            && *cached_ssrc == ssrc
        {
            return cipher.clone();
        }

        let derived = std::sync::Arc::new(session_cipher(&self.room_key, ssrc));
        // A poisoned lock only means some other thread panicked mid-swap; the
        // derivation above is deterministic, so serving this packet from it is
        // correct whether or not the cache can be updated.
        if let Ok(mut guard) = self.cached.write() {
            *guard = Some((ssrc, derived.clone()));
        }
        derived
    }
}

/// The 24-byte XChaCha nonce for one packet: `seq(8) || ssrc(4) || prefix(12)`.
///
/// Every sender and receiver has to agree on the sequence number bit-for-bit —
/// which is exactly what BLOCK-01 broke — and now on the SSRC as well. Both come
/// straight out of the 32-byte header, which is also the AEAD's associated data,
/// so a tampered value fails authentication rather than producing a wrong nonce
/// nobody notices.
///
/// CRYPTO-01: the sequence number and the prefix used to be the whole nonce, and
/// the prefix was just `room_key[0..16]`. Two people broadcasting to the same room
/// key — or one person restarting a broadcast — both begin at `seq` 0 and
/// therefore encrypted different audio under identical (key, nonce) pairs. For a
/// stream cipher that hands an eavesdropper the XOR of the two plaintexts, and
/// Poly1305 additionally loses its one-time-key property, which is a forgery. The
/// SSRC is a per-session random 32-bit value already carried in the header (bytes
/// 8..12), so binding it into the nonce separates those keystreams with no extra
/// field on the wire and nothing to negotiate in signaling. It also makes a packet
/// captured from one session fail authentication when replayed into another.
///
/// The prefix contributes the remaining 12 bytes. It is public, and since
/// CRYPTO-02 it is HKDF output rather than key material — see [`session_cipher`],
/// which also makes it differ per session, so the whole nonce now varies with the
/// SSRC and not just its middle four bytes. The nonce's only requirement is that
/// no (key, nonce) pair repeats, and `(seq, ssrc)` is what delivers that.
#[must_use]
fn nonce_for_packet(seq: u64, ssrc_bytes: &[u8], key_prefix: &[u8; NONCE_PREFIX_SIZE]) -> XNonce {
    debug_assert_eq!(ssrc_bytes.len(), 4, "the SSRC field is 4 bytes");
    let mut nbuf = [0u8; 24];
    nbuf[0..8].copy_from_slice(&seq.to_le_bytes());
    nbuf[8..12].copy_from_slice(ssrc_bytes);
    nbuf[12..24].copy_from_slice(&key_prefix[..12]);
    XNonce::from(nbuf)
}

/// Byte range of the SSRC inside the RTP header, as [`write_rtp_header`] lays it
/// out. Named because [`nonce_for_packet`] now reads it on both sides.
const SSRC_RANGE: core::ops::Range<usize> = 8..12;

/// Write the 32-byte header for one packet into the start of `buf`.
///
/// Split out of [`build_rtp_packet`] because the WASM capture path
/// (`wasm-pcm-extractor`) quantises samples straight into its output buffer and
/// cannot afford the extra payload copy that `build_rtp_packet` needs — so it
/// used to carry its *own* transcription of this layout, which is how it ended up
/// still writing the pre-BLOCK-01 `seq >> 32` in bytes 28..32 after every other
/// sender had been fixed. There is now one implementation.
///
/// # Panics
/// If `buf` is shorter than [`RTP_HEADER_SIZE`].
pub fn write_rtp_header(
    buf: &mut [u8],
    format_flag: u8,
    sample_rate: u32,
    seq: u64,
    time_us: u64,
    ssrc: u32,
) {
    let buf = &mut buf[..RTP_HEADER_SIZE];

    // RTP base header.
    buf[0] = 0x90; // V=2, P=0, X=1, CC=0
    buf[1] = 0x60; // M=0, PT=96
    buf[2..4].copy_from_slice(&((seq & 0xFFFF) as u16).to_be_bytes());
    buf[4..8].copy_from_slice(&((time_us & 0xFFFF_FFFF) as u32).to_be_bytes());
    buf[8..12].copy_from_slice(&ssrc.to_be_bytes());

    // RTP extension header.
    buf[12..14].copy_from_slice(&0x1234u16.to_be_bytes()); // profile
    buf[14..16].copy_from_slice(&0x0004u16.to_be_bytes()); // length = 4 words
    buf[16..24].copy_from_slice(&time_us.to_le_bytes()); // absolute capture time
    buf[24] = format_flag;
    buf[25] = (sample_rate & 0xFF) as u8;
    buf[26] = ((sample_rate >> 8) & 0xFF) as u8;
    buf[27] = ((sample_rate >> 16) & 0xFF) as u8;

    // The high 32 bits of the 48-bit sequence number. See
    // `sequence_from_header`: this field used to hold `seq >> 32`, which left
    // bits 16..32 off the wire entirely.
    buf[28..32].copy_from_slice(&((seq >> 16) as u32).to_be_bytes());
}

/// Seal, in place, a packet already laid out as header + plaintext payload.
///
/// `buf` must have room for the tag as well — `RTP_HEADER_SIZE + payload_len +
/// AEAD_TAG_SIZE` bytes — because the sealed packet is 16 bytes longer than the
/// plaintext one. Returns the sealed length, or `None` if the buffer is too small.
///
/// Allocation-free (`encrypt_inout_detached`), because the WASM capture path
/// calls this from inside an `AudioWorkletProcessor.process` callback.
pub fn seal_payload_in_place(
    buf: &mut [u8],
    payload_len: usize,
    cipher: &XChaCha20Poly1305,
    key_prefix: &[u8; NONCE_PREFIX_SIZE],
    seq: u64,
) -> Option<usize> {
    let sealed_len = RTP_HEADER_SIZE + payload_len + AEAD_TAG_SIZE;
    if buf.len() < sealed_len {
        return None;
    }
    // Mark the packet as sealed before the header becomes associated data, so the
    // flag is authenticated rather than advisory. Every sender in the workspace
    // reaches the wire through this function (`build_rtp_packet` calls it, and the
    // WASM extractor calls it directly), so stamping here is what makes
    // `FORMAT_FLAG_ENCRYPTED` a reliable signal on the receive side.
    buf[FORMAT_BYTE_OFFSET] |= FORMAT_FLAG_ENCRYPTED;
    // The SSRC is already in the header this call is about to authenticate, so the
    // nonce takes it from there rather than being handed it separately — one less
    // parameter for a caller to get wrong, and it cannot disagree with the wire.
    let nonce = nonce_for_packet(seq, &buf[SSRC_RANGE], key_prefix);
    let (header, rest) = buf.split_at_mut(RTP_HEADER_SIZE);
    let tag = cipher
        .encrypt_inout_detached(&nonce, header, (&mut rest[..payload_len]).into())
        .ok()?;
    rest[payload_len..payload_len + AEAD_TAG_SIZE].copy_from_slice(&tag);
    Some(sealed_len)
}

pub struct RtpPacket<'a> {
    pub seq: u64,
    pub time_us: u64,
    pub ssrc: u32,
    pub format_tag: u8,
    pub sample_rate: u32,
    pub payload: &'a [u8],
}

impl<'a> RtpPacket<'a> {
    #[must_use]
    pub fn parse(packet: &'a [u8]) -> Option<Self> {
        if packet.len() < RTP_HEADER_SIZE {
            return None;
        }
        if packet[0] != 0x90 || packet[1] != 0x60 {
            return None;
        }
        let seq = sequence_from_header(packet)?;
        let ssrc = u32::from_be_bytes([packet[8], packet[9], packet[10], packet[11]]);

        let mut time_buf = [0u8; 8];
        time_buf.copy_from_slice(&packet[16..24]);
        let time_us = u64::from_le_bytes(time_buf);

        let format_tag = packet[24];
        let sample_rate =
            u32::from(packet[25]) | (u32::from(packet[26]) << 8) | (u32::from(packet[27]) << 16);

        Some(Self {
            seq,
            time_us,
            ssrc,
            format_tag,
            sample_rate,
            payload: &packet[RTP_HEADER_SIZE..],
        })
    }
}

/// Lay out and, when a cipher is given, seal one packet into `packet_buf`.
///
/// `cipher` is the *session* cipher — [`session_cipher`] with this sender's own
/// `ssrc`, derived once when the stream starts. Passing one derived from a
/// different SSRC than the `ssrc` argument produces packets no receiver can open,
/// since the receive side derives from the SSRC on the wire.
pub fn build_rtp_packet(
    packet_buf: &mut Vec<u8>,
    format_flag: u8,
    sample_rate: u32,
    seq: u64,
    time_us: u64,
    ssrc: u32,
    payload: &[u8],
    cipher: &Option<PacketCipher>,
) {
    let packet_size = RTP_HEADER_SIZE + payload.len() + if cipher.is_some() { 16 } else { 0 };
    if packet_buf.len() < packet_size {
        packet_buf.resize(packet_size, 0);
    }

    write_rtp_header(packet_buf, format_flag, sample_rate, seq, time_us, ssrc);
    packet_buf[RTP_HEADER_SIZE..RTP_HEADER_SIZE + payload.len()].copy_from_slice(payload);

    let mut final_size = RTP_HEADER_SIZE + payload.len();
    if let Some((c, key_prefix)) = cipher
        && let Some(sealed) = seal_payload_in_place(packet_buf, payload.len(), c, key_prefix, seq)
    {
        final_size = sealed;
    }
    packet_buf.truncate(final_size);
}

/// Whether a datagram advertises [`FORMAT_FLAG_ENCRYPTED`].
///
/// Cheap, allocation-free, and safe on a runt: a datagram too short to hold the
/// format byte cannot be a sealed packet either. Exposed because three receive
/// paths need the same answer for different reasons —
/// [`decrypt_packet_if_needed`] to decide whether to open it, a build with no
/// AEAD compiled in to decide whether to drop it, and the Android receiver to
/// count "this room is encrypted and I have no key" separately from a decode
/// failure. Duplicating the bit test in each of them is how they drift apart.
///
/// The answer is only *trustworthy* once the tag verifies — the header is
/// associated data, not ciphertext, so anyone can set the bit on a forgery. What
/// it cannot do is take a sealed packet and make it look like cleartext to a
/// receiver that holds the key.
#[must_use]
#[inline]
pub fn claims_sealed(payload: &[u8]) -> bool {
    payload.len() > FORMAT_BYTE_OFFSET && (payload[FORMAT_BYTE_OFFSET] & FORMAT_FLAG_ENCRYPTED) != 0
}

/// Authenticate-and-decrypt in place when E2EE is active.
///
/// Returns the new payload length, or `None` if the packet must be dropped.
///
/// The two sides must agree. A packet whose [`FORMAT_FLAG_ENCRYPTED`] bit is set
/// is dropped when no cipher is configured — playing it would mean decoding
/// ciphertext as samples — and a packet without the bit is dropped when one *is*,
/// so nobody can downgrade a sealed stream to cleartext by stripping the tag.
/// When neither side uses a key the payload is returned untouched. When one *is*
/// configured every packet must carry a 16-byte Poly1305 tag after the RTP
/// header — an undersized datagram is rejected rather than passed through.
///
/// CRYPTO-02: takes the room key rather than a cipher, because the AEAD key is now
/// derived per session and the SSRC that selects it is in the packet. `room` is
/// `&mut` for the derivation cache alone; the room key itself never changes here.
pub fn decrypt_packet_if_needed(
    payload: &mut [u8],
    room: &Option<RoomCipher>,
    seq: u64,
) -> Option<usize> {
    let size = payload.len();
    // Advertised on the wire, and authenticated below whenever a key is present.
    let claims_sealed = claims_sealed(payload);

    let Some(room) = room else {
        // No key. Cleartext still plays; ciphertext is dropped instead of being
        // handed to the sample decoder as full-scale noise. See
        // `FORMAT_FLAG_ENCRYPTED` for why this cannot be inferred from the length.
        if claims_sealed {
            return None;
        }
        return Some(size);
    };

    // A key is configured, so an unsealed packet is either a misconfigured sender
    // or someone stripping the tag to bypass authentication. Both are the same
    // decision, and making it here means the AEAD is never asked to treat
    // plaintext as ciphertext.
    if !claims_sealed {
        return None;
    }

    // BLOCK-02: this used to fall through to `Some(size)` for anything shorter
    // than header + tag, which meant an attacker could bypass authentication
    // completely by truncating the datagram — the frame was then handed on to
    // the decoder as cleartext audio. With a cipher configured there is no such
    // thing as a valid short packet.
    if size < RTP_HEADER_SIZE + AEAD_TAG_SIZE {
        return None;
    }

    let ssrc = u32::from_be_bytes(
        payload[SSRC_RANGE]
            .try_into()
            .expect("SSRC_RANGE is four bytes and the header is present"),
    );
    let session = room.for_ssrc(ssrc);
    let (cipher, key_prefix) = session.as_ref();
    let nonce = nonce_for_packet(seq, &ssrc.to_be_bytes(), key_prefix);

    let aad = &payload[0..RTP_HEADER_SIZE];
    let ct = &payload[RTP_HEADER_SIZE..size];

    match cipher.decrypt(&nonce, Payload { msg: ct, aad }) {
        Ok(pt) => {
            payload[RTP_HEADER_SIZE..RTP_HEADER_SIZE + pt.len()].copy_from_slice(&pt);
            Some(RTP_HEADER_SIZE + pt.len())
        }
        Err(_) => None,
    }
}

/// Decode one wire packet into the ring: validate, read the header, update the
/// delay statistics, and hand the payload to the codec.
///
/// `recv_us` is the wall-clock microsecond instant the bytes came off the socket,
/// used for [`crate::trace::Stage::Receive`]. Pass `0` when the caller has no such
/// instant (tests, offline replay) and the function's own clock read is used.
#[cfg(not(target_arch = "wasm32"))]
pub fn parse_audio_packet(
    packet: &[u8],
    ring: &AudioRingBuffer,
    mut opus_decoder: Option<&mut OpusDecoderWrapper>,
    flac_decoder: Option<&mut FlacDecoderWrapper>,
    seq: u64,
    last_seq: &mut Option<u64>,
    recv_us: u64,
) {
    ring.packets_recv.fetch_add(1, Ordering::Relaxed);

    if packet.len() < RTP_HEADER_SIZE {
        return;
    }

    // Validate RTP Header
    if packet[0] != 0x90 || packet[1] != 0x60 {
        return; // Drop corrupted / non-RTP packets
    }

    // Read extension data (NTP time, flags, sample rate)
    let mut ntp_buf = [0u8; 8];
    ntp_buf.copy_from_slice(&packet[16..24]);
    let sender_ts = u64::from_le_bytes(ntp_buf);
    let current_time_us = crate::dsp::get_time_us();

    // A1/M3: the arrival pair goes to the buffer controller *uncorrected*. The offset
    // is still loaded, but only for the trace's skew field and for the playout
    // deadline — never to size the buffer. See `record_network_delay`: subtracting the
    // offset here is what put the field run's ≈48 ms of clock error into
    // `target_buffer_ms` and, through it, into the too-late drop.
    let clock_offset = ring.clock_offset_us.load(Ordering::Relaxed);

    let flags = packet[24];

    let format = match AudioFormat::from_tag(flags) {
        Some(f) => f,
        None => return, // Drop unknown format packets
    };
    ring.stream_bit_depth.store(format as u8, Ordering::Relaxed);

    let is_opus = matches!(format, AudioFormat::Opus);
    ring.record_network_delay(sender_ts, current_time_us, is_opus);

    // S1-1: open this packet's trace entry. `sender_ts` is the wire header's
    // `time_us`, which the sender takes at capture-callback entry — so it *is*
    // `Stage::Capture`, and `begin` is what makes `capture->receive` a real
    // cross-host leg rather than two unrelated numbers.
    //
    // The skew is republished per packet because it is the same estimate
    // `network_delay_us` above was just corrected with; keeping the trace on a
    // different (or stale) skew than the buffer controller would make the two
    // disagree about the same packet. It is one relaxed store.
    //
    // `Receive` is passed in rather than read here: `begin` *clears* the slot, so a
    // stamp taken at the socket and written before this point would be erased. The
    // caller's instant is also the honest one — between it and here sit the decrypt
    // and the header parse, which belong to the receiver, not to the network.
    let tracer = crate::trace::global();
    if tracer.is_armed() {
        tracer.set_clock_skew_us(clock_offset);
        tracer.begin(seq, sender_ts);
        tracer.stamp(
            seq,
            crate::trace::Stage::Receive,
            if recv_us == 0 {
                current_time_us
            } else {
                recv_us
            },
        );
    }

    let sample_rate =
        u32::from(packet[25]) | (u32::from(packet[26]) << 8) | (u32::from(packet[27]) << 16);
    if sample_rate > 0 {
        ring.stream_sample_rate
            .store(sample_rate, Ordering::Relaxed);
    }

    // S0-2/S0-3: only ask the Opus decoder to recover the previous frame from LBRR
    // when the sender said it encoded LBRR. This used to fire on every sequence gap
    // regardless, so on the low-latency profile — where `RESTRICTED_LOWDELAY`
    // disables SILK and therefore LBRR entirely — every gap ran a decode against
    // redundancy that did not exist.
    let mut fec_decode = false;
    if flags & FLAG_INBAND_FEC != 0
        && let Some(last) = *last_seq
        && seq > last + 1
        && seq.wrapping_sub(last) < 256
    {
        fec_decode = true;
    }
    *last_seq = Some(seq);

    let payload_start = RTP_HEADER_SIZE;
    if packet.len() <= payload_start {
        return;
    }
    let full_payload = &packet[payload_start..];

    let primary = extract_primary_payload(full_payload, format);
    // Log packet arrival for on-device debugging
    log::trace!(
        "recv pkt fmt={:?} sr={} payload={} seq={}",
        format,
        sample_rate,
        primary.len(),
        seq
    );

    if fec_decode
        && matches!(format, AudioFormat::Opus)
        && let Some(dec) = opus_decoder.as_deref_mut()
    {
        // The LBRR copy reconstructs the *previous* packet's audio, so it is pushed
        // untagged for tracing while retaining the approximate sender timeline timestamp.
        crate::dsp::decode_and_push_with_ts(
            full_payload,
            Some(format),
            ring,
            Some(dec),
            None,
            true,
            AudioRingBuffer::UNTAGGED,
            sender_ts.saturating_sub(20_000),
        );
    }
    crate::dsp::decode_and_push_with_ts(
        primary,
        Some(format),
        ring,
        opus_decoder,
        flac_decoder,
        false,
        seq,
        sender_ts,
    );
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a panicking test is a failing test")]
mod tests {
    use super::*;
    use chacha20poly1305::KeyInit;
    use chacha20poly1305::aead::AeadInOut;
    use proptest::prelude::*;

    #[test]
    fn golden_header_bytes() {
        // Pins the on-wire layout. Any change here is a compatibility break and
        // must be made in every producer and consumer at once: the desktop
        // broadcaster, the server's capture path, the web extractor worklet, the
        // Android receiver, and the WASM kernel.
        let mut buf = Vec::new();
        build_rtp_packet(
            &mut buf,
            0x01,
            48_000,
            0x0000_1234_5678_9ABC,
            0x0102_0304_0506_0708,
            0xDEAD_BEEF,
            &[0xAA, 0xBB, 0xCC, 0xDD],
            &None,
        );

        assert_eq!(buf.len(), RTP_HEADER_SIZE + 4);
        #[rustfmt::skip]
        let expected: [u8; 36] = [
            0x90, 0x60,                         // V=2 X=1, PT=96
            0x9A, 0xBC,                         // seq & 0xFFFF, big-endian
            0x05, 0x06, 0x07, 0x08,             // RTP timestamp = time_us low 32, BE
            0xDE, 0xAD, 0xBE, 0xEF,             // SSRC
            0x12, 0x34,                         // extension profile
            0x00, 0x04,                         // extension length, 4 words
            0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, // time_us, u64 LE
            0x01,                               // format tag
            0x80, 0xBB, 0x00,                   // sample rate 48000, 24-bit LE
            0x12, 0x34, 0x56, 0x78,             // seq >> 16, u32 BE
            0xAA, 0xBB, 0xCC, 0xDD,             // payload
        ];
        assert_eq!(buf.as_slice(), expected.as_slice());
        assert_eq!(sequence_from_header(&buf), Some(0x0000_1234_5678_9ABC));
    }

    #[test]
    fn duplicate_filter_tolerates_reordering_inside_the_window() {
        let mut f = DuplicateFilter::new();
        // Arrive badly out of order, but all within one window.
        for seq in [10u64, 8, 12, 9, 11, 7, 13] {
            assert!(
                !f.is_duplicate(seq),
                "{seq} arrives out of order but is new"
            );
        }
        for seq in [7u64, 8, 9, 10, 11, 12, 13] {
            assert!(f.is_duplicate(seq), "{seq} was already seen");
        }
        // A gap inside the window is still open.
        assert!(!f.is_duplicate(6));
        assert!(f.is_duplicate(6));
    }

    #[test]
    fn duplicate_filter_survives_a_forward_jump_bigger_than_the_window() {
        let mut f = DuplicateFilter::new();
        assert!(!f.is_duplicate(5));
        // A long outage: the bitmap must clear rather than keep stale bits that
        // would reject fresh sequence numbers.
        assert!(!f.is_duplicate(5 + 10_000));
        assert!(!f.is_duplicate(5 + 10_000 - 1));
        assert!(f.is_duplicate(5 + 10_000));
        assert!(
            f.is_duplicate(5),
            "the old sequence is far outside the window"
        );
    }

    #[test]
    fn duplicate_filter_reset_forgets_the_stream() {
        let mut f = DuplicateFilter::new();
        assert!(!f.is_duplicate(9_000));
        assert!(f.is_duplicate(9_000));
        f.reset();
        // A re-keyed sender starts counting from zero again; without the reset its
        // whole stream sits a window behind the old high-water mark and is dropped.
        assert!(!f.is_duplicate(0));
        assert!(f.is_duplicate(0));
    }

    #[test]
    fn sequence_survives_a_round_trip_across_the_whole_range() {
        // BLOCK-01 regression: bits 16..32 must reach the receiver. Every value
        // here failed before the rollover field was widened.
        for seq in [
            0u64,
            1,
            0xFFFF,
            0x1_0000,
            0x1_2345,
            0xFFFF_FFFF,
            0x1_0000_0000,
            0xABCD_1234_5678,
            MAX_SEQ,
        ] {
            let mut buf = Vec::new();
            build_rtp_packet(&mut buf, 0x01, 48_000, seq, 0, 1, &[0u8; 8], &None);
            assert_eq!(
                sequence_from_header(&buf),
                Some(seq),
                "seq {seq:#x} did not survive the header"
            );
            let parsed = RtpPacket::parse(&buf).expect("valid packet");
            assert_eq!(parsed.seq, seq);
        }
    }

    #[test]
    fn sequence_from_header_rejects_runts() {
        for len in 0..RTP_HEADER_SIZE {
            assert_eq!(sequence_from_header(&vec![0u8; len]), None);
        }
        assert!(sequence_from_header(&[0u8; RTP_HEADER_SIZE]).is_some());
    }

    /// The whole point of putting the sequence number on the wire: a receiver
    /// that starts listening at packet 200 000 must derive the same nonce as the
    /// sender, which the old rollover-guessing filter could not do.
    #[test]
    fn a_late_joining_receiver_decrypts_successfully() {
        const SSRC: u32 = 1;
        let key = [7u8; 32];
        // CRYPTO-02: the sender derives once from its own SSRC, the receiver from
        // the SSRC it reads off each packet.
        let cipher = Some(session_cipher(&key, SSRC));
        let room = Some(RoomCipher::new(key));

        let mut filter = DuplicateFilter::new();
        for seq in [200_000u64, 200_001, 1_000_000, 0xFFFF_FFFF + 5] {
            let mut buf = Vec::new();
            build_rtp_packet(&mut buf, 0x01, 48_000, seq, 0, SSRC, &[0x42; 64], &cipher);

            let recovered = sequence_from_header(&buf).expect("header present");
            assert_eq!(recovered, seq);
            assert!(!filter.is_duplicate(recovered));

            let size = decrypt_packet_if_needed(&mut buf, &room, recovered)
                .expect("late joiner must authenticate");
            assert_eq!(&buf[RTP_HEADER_SIZE..size], &[0x42; 64]);
        }
    }

    #[test]
    fn in_place_sealing_matches_build_rtp_packet() {
        // The WASM capture path lays out header + payload itself and then calls
        // `seal_payload_in_place`; the desktop and server paths call
        // `build_rtp_packet`. If those two ever diverge by a byte, one of the two
        // broadcasters stops being decodable. Assert they are the same packet.
        const SSRC: u32 = 0xCAFE_BABE;
        let key = [0x5Au8; 32];
        let session = session_cipher(&key, SSRC);
        let cipher = Some(session_cipher(&key, SSRC));
        let payload: Vec<u8> = (0..96u16).map(|i| (i * 7) as u8).collect();
        let seq = 0x1234_5678_9ABCu64;
        let time_us = 0x0102_0304_0506_0708u64;

        let mut reference = Vec::new();
        build_rtp_packet(
            &mut reference,
            0x84,
            96_000,
            seq,
            time_us,
            SSRC,
            &payload,
            &cipher,
        );

        // Oversized on purpose: the extractor's output buffer is a reused arena,
        // so the helper has to work without it being exactly packet-sized.
        let mut arena = vec![0u8; 4096];
        write_rtp_header(&mut arena, 0x84, 96_000, seq, time_us, SSRC);
        arena[RTP_HEADER_SIZE..RTP_HEADER_SIZE + payload.len()].copy_from_slice(&payload);
        let sealed = seal_payload_in_place(&mut arena, payload.len(), &session.0, &session.1, seq)
            .expect("the arena is large enough");

        assert_eq!(sealed, reference.len());
        assert_eq!(&arena[..sealed], reference.as_slice());

        let room = Some(RoomCipher::new(key));
        let size = decrypt_packet_if_needed(&mut arena[..sealed], &room, seq)
            .expect("in-place sealed packet must authenticate");
        assert_eq!(&arena[RTP_HEADER_SIZE..size], payload.as_slice());
    }

    #[test]
    fn duplicate_filter_accepts_reorder_and_rejects_replay() {
        let mut f = DuplicateFilter::new();
        assert!(!f.is_duplicate(100));
        assert!(f.is_duplicate(100), "exact repeat is a duplicate");
        assert!(!f.is_duplicate(103), "a gap is not a duplicate");
        assert!(!f.is_duplicate(101), "reordered within the window is fresh");
        assert!(!f.is_duplicate(102));
        assert!(f.is_duplicate(101), "second copy of a reordered packet");
        assert!(f.is_duplicate(103));

        // Beyond the window a packet is indistinguishable from a replay.
        assert!(!f.is_duplicate(103 + DuplicateFilter::WINDOW));
        assert!(f.is_duplicate(103));
        assert!(f.is_duplicate(0));
    }

    #[test]
    fn hex_room_keys_are_decoded_strictly() {
        let hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let key = key_from_hex(hex).expect("64 hex chars is a valid key");
        // Big-endian pairs, in order — this is the byte string every endpoint has to
        // agree on, since it is the HKDF input keying material.
        for (i, b) in key.iter().enumerate() {
            assert_eq!(usize::from(*b), i);
        }
        // Case-insensitive.
        assert_eq!(key_from_hex(&hex.to_uppercase()), Some(key));

        // Wrong length, or one bad character in an otherwise valid key.
        assert!(key_from_hex("").is_none());
        assert!(key_from_hex(&"a".repeat(63)).is_none());
        assert!(key_from_hex(&"a".repeat(65)).is_none());
        let mut bad = "a".repeat(64);
        bad.replace_range(31..32, "z");
        assert!(key_from_hex(&bad).is_none());

        // `RoomCipher::from_hex` is the same parser, and rejects the same inputs —
        // the WASM receiver reaches the room key only through it.
        assert!(RoomCipher::from_hex(hex).is_some());
        assert!(RoomCipher::from_hex(&bad).is_none());
        assert!(
            RoomCipher::from_hex(hex)
                .expect("valid")
                .has_same_key(&RoomCipher::new(key)),
            "the hex and byte constructors must produce the same room key"
        );
        assert!(
            !RoomCipher::from_hex(hex)
                .expect("valid")
                .has_same_key(&RoomCipher::new([0u8; 32]))
        );
    }

    #[test]
    fn a_hex_key_and_its_bytes_produce_the_same_packet() {
        // Whichever way an endpoint was handed the room key, the packet on the
        // wire has to be identical.
        const SSRC: u32 = 2;
        let key = [0xABu8; 32];
        let from_bytes = Some(session_cipher(&key, SSRC));
        let from_hex = key_from_hex(&"ab".repeat(32)).map(|k| session_cipher(&k, SSRC));
        assert!(from_hex.is_some());

        let mut a = Vec::new();
        let mut b = Vec::new();
        build_rtp_packet(
            &mut a,
            0x01,
            48_000,
            99,
            1,
            SSRC,
            &[0x7Fu8; 40],
            &from_bytes,
        );
        build_rtp_packet(&mut b, 0x01, 48_000, 99, 1, SSRC, &[0x7Fu8; 40], &from_hex);
        assert_eq!(a, b);
    }

    #[test]
    fn sealing_refuses_a_buffer_with_no_room_for_the_tag() {
        let cipher = XChaCha20Poly1305::new(&[0u8; 32].into());
        // Exactly header + payload — one tag short, so there is nowhere to put
        // the Poly1305 tag and the caller must be told rather than shipping an
        // unauthenticated packet.
        let mut buf = vec![0u8; RTP_HEADER_SIZE + 32];
        assert!(seal_payload_in_place(&mut buf, 32, &cipher, &[0u8; 16], 1).is_none());

        let mut buf = vec![0u8; RTP_HEADER_SIZE + 32 + AEAD_TAG_SIZE];
        assert_eq!(
            seal_payload_in_place(&mut buf, 32, &cipher, &[0u8; 16], 1),
            Some(RTP_HEADER_SIZE + 32 + AEAD_TAG_SIZE)
        );
    }

    #[test]
    fn duplicate_filter_survives_a_jump_that_clears_the_window() {
        let mut f = DuplicateFilter::new();
        assert!(!f.is_duplicate(1));
        assert!(!f.is_duplicate(1 + DuplicateFilter::WINDOW * 4));
        assert!(f.is_duplicate(1 + DuplicateFilter::WINDOW * 4));
        assert!(!f.is_duplicate(2 + DuplicateFilter::WINDOW * 4));
    }

    proptest! {
        /// A monotonic sender never produces a duplicate, whatever the window
        /// arithmetic does at word boundaries.
        #[test]
        fn monotonic_sequences_are_never_duplicates(start in 0u64..1_000_000, step in 1u64..600) {
            let mut f = DuplicateFilter::new();
            let mut seq = start;
            for _ in 0..200 {
                prop_assert!(!f.is_duplicate(seq));
                seq += step;
            }
        }
    }

    #[test]
    fn test_decrypt_packet_if_needed_success() {
        let room_key = [1u8; 32];

        let mut packet = vec![0u8; 100];
        for i in 0..100 {
            packet[i] = i as u8;
        }

        let seq = 42u64;
        // Byte 24 already happens to be 0x18 from the fill above, so the sealed
        // flag is set — this makes that explicit rather than incidental.
        packet[FORMAT_BYTE_OFFSET] |= FORMAT_FLAG_ENCRYPTED;
        // CRYPTO-02: the AEAD key is the HKDF output for the SSRC in the header, not
        // the room key. Sealing by hand rather than through `build_rtp_packet` keeps
        // this a test of the decrypt path alone.
        let ssrc = u32::from_be_bytes(packet[SSRC_RANGE].try_into().expect("four bytes"));
        let (cipher, key_prefix) = session_cipher(&room_key, ssrc);
        // The nonce binds the SSRC from the header (bytes 8..12), so it comes from
        // the same helper the sender uses rather than being transcribed here.
        let nonce = nonce_for_packet(seq, &packet[SSRC_RANGE], &key_prefix);

        let mut aad = [0u8; 32];
        aad.copy_from_slice(&packet[0..32]);
        let tag = cipher
            .encrypt_inout_detached(&nonce, &aad, (&mut packet[32..]).into())
            .unwrap();
        packet.extend_from_slice(&tag);

        let room = Some(RoomCipher::new(room_key));

        let size = decrypt_packet_if_needed(&mut packet, &room, seq);
        assert_eq!(size, Some(100));

        for i in 0..100 {
            assert_eq!(packet[i], i as u8);
        }
    }

    #[test]
    fn test_decrypt_packet_if_needed_wrong_key() {
        let room_key = [1u8; 32];

        let mut packet = vec![0u8; 100];
        let seq = 42u64;
        // Sealed packets carry the flag, and it is part of the AAD. Set it before
        // the tag is computed, exactly as `seal_payload_in_place` does.
        packet[FORMAT_BYTE_OFFSET] |= FORMAT_FLAG_ENCRYPTED;
        let ssrc = u32::from_be_bytes(packet[SSRC_RANGE].try_into().expect("four bytes"));
        let (cipher, key_prefix) = session_cipher(&room_key, ssrc);
        let nonce = nonce_for_packet(seq, &packet[SSRC_RANGE], &key_prefix);
        let mut aad = [0u8; 32];
        aad.copy_from_slice(&packet[0..32]);
        let tag = cipher
            .encrypt_inout_detached(&nonce, &aad, (&mut packet[32..]).into())
            .unwrap();
        packet.extend_from_slice(&tag);

        let room = Some(RoomCipher::new([9u8; 32]));

        let size = decrypt_packet_if_needed(&mut packet, &room, seq);
        assert_eq!(size, None);
    }

    #[test]
    fn test_decrypt_packet_if_needed_corrupt_data() {
        let room_key = [1u8; 32];

        let mut packet = vec![0u8; 100];
        let seq = 42u64;
        packet[FORMAT_BYTE_OFFSET] |= FORMAT_FLAG_ENCRYPTED;
        let ssrc = u32::from_be_bytes(packet[SSRC_RANGE].try_into().expect("four bytes"));
        let (cipher, key_prefix) = session_cipher(&room_key, ssrc);
        let nonce = nonce_for_packet(seq, &packet[SSRC_RANGE], &key_prefix);
        let mut aad = [0u8; 32];
        aad.copy_from_slice(&packet[0..32]);
        let tag = cipher
            .encrypt_inout_detached(&nonce, &aad, (&mut packet[32..]).into())
            .unwrap();
        packet.extend_from_slice(&tag);

        packet[50] ^= 0xFF;

        let room = Some(RoomCipher::new(room_key));
        let size = decrypt_packet_if_needed(&mut packet, &room, seq);
        assert_eq!(size, None);
    }

    #[test]
    fn test_decrypt_rejects_undersized_packet_when_e2ee_active() {
        // BLOCK-02 regression: with a cipher configured, anything too short to
        // hold header + Poly1305 tag must be dropped, not returned as cleartext.
        let room = Some(RoomCipher::new([1u8; 32]));

        for len in [0usize, 1, 32, RTP_HEADER_SIZE + 15] {
            let mut packet = vec![0u8; len];
            // Claim to be sealed wherever the byte exists, so the rejection under
            // test is the length check and not the flag check below it.
            if len > FORMAT_BYTE_OFFSET {
                packet[FORMAT_BYTE_OFFSET] = FORMAT_FLAG_ENCRYPTED;
            }
            assert_eq!(
                decrypt_packet_if_needed(&mut packet, &room, 42),
                None,
                "a {len}-byte packet was accepted without authentication"
            );
        }

        // Without a cipher the same packets pass through untouched.
        for len in [0usize, 32, RTP_HEADER_SIZE + 15] {
            let mut packet = vec![0u8; len];
            assert_eq!(decrypt_packet_if_needed(&mut packet, &None, 42), Some(len));
        }
    }

    #[test]
    fn two_senders_sharing_a_room_key_do_not_share_a_keystream() {
        // CRYPTO-01. The nonce was `seq || key[0..16]`, so it depended on nothing
        // but the key and the counter. Two people broadcasting into the same room —
        // or one person restarting a broadcast — both start at seq 0, so identical
        // (key, nonce) pairs encrypted different audio. XChaCha20 is a stream
        // cipher: XOR the two ciphertexts and the keys cancel, leaving the XOR of
        // the two plaintexts. Poly1305 also loses its one-time-key property, which
        // is a forgery, not just a confidentiality loss. The SSRC is per-session and
        // already in the header, so it now separates the two — since CRYPTO-02 in
        // the key as well as the nonce.
        const SSRC_A: u32 = 0x1111_1111;
        const SSRC_B: u32 = 0x2222_2222;
        let key = [0x33u8; 32];
        let payload = [0x5Au8; 128];

        let mut a = Vec::new();
        let mut b = Vec::new();
        // Same room key, same sequence number, same payload, same everything but SSRC.
        let cipher_a = Some(session_cipher(&key, SSRC_A));
        let cipher_b = Some(session_cipher(&key, SSRC_B));
        build_rtp_packet(&mut a, 0x01, 48_000, 0, 0, SSRC_A, &payload, &cipher_a);
        build_rtp_packet(&mut b, 0x01, 48_000, 0, 0, SSRC_B, &payload, &cipher_b);

        let ct_a = &a[RTP_HEADER_SIZE..a.len() - AEAD_TAG_SIZE];
        let ct_b = &b[RTP_HEADER_SIZE..b.len() - AEAD_TAG_SIZE];
        assert_eq!(ct_a.len(), payload.len());
        assert_ne!(ct_a, ct_b, "two SSRCs must not produce the same keystream");

        // The concrete attack: with a shared keystream, ct_a ^ ct_b is p_a ^ p_b,
        // which for the same plaintext is all zeros. It must not be.
        assert!(
            ct_a.iter().zip(ct_b).any(|(x, y)| x != y),
            "identical plaintexts must not encrypt identically under one key"
        );

        // And each still decrypts, from *one* receiver holding only the room key —
        // which also exercises the derivation cache flipping between two senders.
        let room = Some(RoomCipher::new(key));
        for packet in [&mut a, &mut b] {
            let seq = sequence_from_header(packet).expect("header present");
            let size = decrypt_packet_if_needed(packet, &room, seq).expect("authentic");
            assert_eq!(&packet[RTP_HEADER_SIZE..size], payload.as_slice());
        }
    }

    /// CRYPTO-02: the AEAD key itself is per-session, not just the nonce.
    ///
    /// Before this, the room key *was* the AEAD key at every endpoint and the nonce
    /// prefix was `room_key[0..16]` — so every session in a room shared one key, and
    /// half of that key was doing duty as public nonce material.
    #[test]
    fn each_session_gets_its_own_key_and_nonce_prefix() {
        let room_key = [0x6Bu8; 32];
        let (_, prefix_a) = session_cipher(&room_key, 1);
        let (_, prefix_b) = session_cipher(&room_key, 2);

        // The prefix is public. It must be HKDF output, not the room key's first
        // half, and it must differ per session.
        assert_ne!(prefix_a, prefix_b, "the nonce prefix must be per-session");
        assert_ne!(
            prefix_a.as_slice(),
            &room_key[..NONCE_PREFIX_SIZE],
            "the nonce prefix must not be key material"
        );

        // Deterministic: two endpoints deriving from the same (room key, SSRC) must
        // land on the same session key, or nothing decodes.
        let mut one = Vec::new();
        let mut again = Vec::new();
        let payload = [0x24u8; 96];
        for (buf, cipher) in [
            (&mut one, session_cipher(&room_key, 7)),
            (&mut again, session_cipher(&room_key, 7)),
        ] {
            build_rtp_packet(buf, 0x01, 48_000, 5, 0, 7, &payload, &Some(cipher));
        }
        assert_eq!(one, again, "the derivation must be deterministic");

        // The keys are genuinely different, not merely the nonces: seal the same
        // payload at the same sequence under session 7's key but stamp session 8's
        // SSRC. The nonce a receiver builds would differ anyway, so to isolate the
        // key, compare ciphertexts produced with each session's cipher over an
        // identical header.
        let mut with_7 = Vec::new();
        let mut with_8 = Vec::new();
        build_rtp_packet(
            &mut with_7,
            0x01,
            48_000,
            5,
            0,
            7,
            &payload,
            &Some(session_cipher(&room_key, 7)),
        );
        build_rtp_packet(
            &mut with_8,
            0x01,
            48_000,
            5,
            0,
            7, // same header, so the same nonce
            &payload,
            &Some(session_cipher(&room_key, 8)),
        );
        assert_eq!(
            with_7[..RTP_HEADER_SIZE],
            with_8[..RTP_HEADER_SIZE],
            "the headers must match, so only the key differs"
        );
        assert_ne!(
            with_7[RTP_HEADER_SIZE..],
            with_8[RTP_HEADER_SIZE..],
            "the same nonce under two session keys must not give the same ciphertext"
        );

        // A receiver derives from the header, so session 8's key over session 7's
        // header authenticates as nothing.
        let room = Some(RoomCipher::new(room_key));
        assert_eq!(
            decrypt_packet_if_needed(&mut with_8.clone(), &room, 5),
            None,
            "a packet sealed with another session's key must not authenticate"
        );
        assert!(
            decrypt_packet_if_needed(&mut with_7, &room, 5).is_some(),
            "and the correctly-derived one must"
        );

        // A different room key gives a different session key for the same SSRC.
        let other_room = Some(RoomCipher::new([0x6Cu8; 32]));
        let mut copy = Vec::new();
        build_rtp_packet(
            &mut copy,
            0x01,
            48_000,
            5,
            0,
            7,
            &payload,
            &Some(session_cipher(&room_key, 7)),
        );
        assert_eq!(
            decrypt_packet_if_needed(&mut copy, &other_room, 5),
            None,
            "the room key must still be what gates access"
        );
    }

    #[test]
    fn a_packet_replayed_into_another_session_fails_authentication() {
        // A consequence of binding the SSRC into the nonce: a datagram captured
        // from one broadcast cannot be injected into another that happens to share
        // the room key, even at a sequence the target has not reached. Rewriting the
        // SSRC does not help — it is associated data, so the tag covers it, and
        // since CRYPTO-02 it also selects a different key.
        let key = [0x44u8; 32];
        let cipher = Some(session_cipher(&key, 0xAAAA_AAAA));
        let mut from_session_a = Vec::new();
        build_rtp_packet(
            &mut from_session_a,
            0x01,
            48_000,
            9,
            0,
            0xAAAA_AAAA,
            &[0x11u8; 64],
            &cipher,
        );

        let room = Some(RoomCipher::new(key));
        let mut forged = from_session_a.clone();
        forged[SSRC_RANGE].copy_from_slice(&0xBBBB_BBBBu32.to_be_bytes());
        assert_eq!(
            decrypt_packet_if_needed(&mut forged, &room, 9),
            None,
            "an SSRC rewrite must fail the tag"
        );
        // The unmodified capture still opens, so the rejection above is the rewrite
        // and not a stale cache entry from it.
        assert!(decrypt_packet_if_needed(&mut from_session_a, &room, 9).is_some());
    }

    #[test]
    fn a_sealed_packet_is_dropped_by_a_receiver_with_no_key() {
        // CRYPTO-03: `decrypt_packet_if_needed` used to return `Some(size)` for any
        // packet at all when `cipher_opt` was `None`, so a listener who had not
        // entered the room key received ciphertext plus a Poly1305 tag and played
        // it. Uniform random bytes decode as full-scale samples in every PCM
        // layout: digital white noise at listening volume. The length gives nothing
        // away either — sealed int16 is `frames * 4 + 16`, still a whole number of
        // frames — which is why the flag has to be on the wire.
        let cipher = Some(session_cipher(&[0x5Cu8; 32], 1));
        let mut sealed = Vec::new();
        build_rtp_packet(&mut sealed, 0x01, 48_000, 77, 0, 1, &[0x11u8; 128], &cipher);

        assert_ne!(
            sealed[FORMAT_BYTE_OFFSET] & FORMAT_FLAG_ENCRYPTED,
            0,
            "sealing must advertise itself in the format byte"
        );
        assert_eq!(
            sealed[FORMAT_BYTE_OFFSET] & 0x0F,
            0x01,
            "and must not disturb the format tag in the low nibble"
        );

        let mut keyless = sealed.clone();
        assert_eq!(
            decrypt_packet_if_needed(&mut keyless, &None, 77),
            None,
            "a keyless receiver must drop ciphertext rather than play it"
        );

        // Cleartext from a sender with no key still plays for the same receiver.
        let mut clear = Vec::new();
        build_rtp_packet(&mut clear, 0x01, 48_000, 77, 0, 1, &[0x11u8; 128], &None);
        assert_eq!(
            clear[FORMAT_BYTE_OFFSET] & FORMAT_FLAG_ENCRYPTED,
            0,
            "an unsealed packet must not claim to be sealed"
        );
        let clear_len = clear.len();
        assert_eq!(
            decrypt_packet_if_needed(&mut clear, &None, 77),
            Some(clear_len)
        );
    }

    #[test]
    fn claims_sealed_is_safe_on_short_datagrams() {
        // Three receive paths ask this question, one of them (`FatKernel` built
        // without `e2ee`) before any length validation has happened, so a runt
        // must answer `false` rather than index past the end.
        for len in 0..=FORMAT_BYTE_OFFSET {
            assert!(
                !claims_sealed(&vec![0xFF; len]),
                "a {len}-byte datagram cannot carry a format byte, let alone a sealed payload"
            );
        }

        let mut just_long_enough = vec![0u8; FORMAT_BYTE_OFFSET + 1];
        assert!(!claims_sealed(&just_long_enough));
        just_long_enough[FORMAT_BYTE_OFFSET] = FORMAT_FLAG_ENCRYPTED;
        assert!(claims_sealed(&just_long_enough));

        // The other flags in the high nibble must not be mistaken for this one.
        for other in [0x80u8, 0x40, 0x20] {
            let mut p = vec![0u8; FORMAT_BYTE_OFFSET + 1];
            p[FORMAT_BYTE_OFFSET] = other | 0x04; // fec/ptp flag over an int24 tag
            assert!(
                !claims_sealed(&p),
                "flag {other:#04x} is not the sealed bit"
            );
        }
    }

    #[test]
    fn the_sealed_flag_cannot_be_stripped_or_forged() {
        let key = [0x77u8; 32];
        let cipher = Some(session_cipher(&key, 1));
        let room = Some(RoomCipher::new(key));
        let mut sealed = Vec::new();
        build_rtp_packet(&mut sealed, 0x04, 96_000, 5, 0, 1, &[0x22u8; 64], &cipher);

        // The flag lives in the header, and the header is the AAD, so clearing it
        // in flight is a forgery: authentication fails even before the `None`
        // returned by the flag check itself would have applied.
        let mut stripped = sealed.clone();
        stripped[FORMAT_BYTE_OFFSET] &= !FORMAT_FLAG_ENCRYPTED;
        assert_eq!(
            decrypt_packet_if_needed(&mut stripped, &room, 5),
            None,
            "a downgrade to cleartext must not be accepted by a keyed receiver"
        );

        // The mirror image: cleartext injected into a keyed session. Without the
        // flag it is refused outright; with the flag forged onto it, the AEAD
        // refuses it. Either way the decoder never sees it.
        let mut clear = Vec::new();
        build_rtp_packet(&mut clear, 0x04, 96_000, 5, 0, 1, &[0x22u8; 64], &None);
        let mut forged = clear.clone();
        assert_eq!(decrypt_packet_if_needed(&mut clear, &room, 5), None);
        forged[FORMAT_BYTE_OFFSET] |= FORMAT_FLAG_ENCRYPTED;
        forged.resize(forged.len() + AEAD_TAG_SIZE, 0);
        assert_eq!(decrypt_packet_if_needed(&mut forged, &room, 5), None);

        // And the untampered packet still round-trips.
        let size = decrypt_packet_if_needed(&mut sealed, &room, 5).expect("intact packet");
        assert_eq!(&sealed[RTP_HEADER_SIZE..size], &[0x22u8; 64]);
    }

    proptest! {
        #[test]
        fn fuzz_parse_audio_packet(data in prop::collection::vec(any::<u8>(), 0..2000)) {
            let ring = AudioRingBuffer::new(1024);
            let mut opus_decoder = OpusDecoderWrapper::new(48000).unwrap();
            let mut flac_decoder = FlacDecoderWrapper::new();
            let mut last_seq = None;

            parse_audio_packet(
                &data,
                &ring,
                Some(&mut opus_decoder),
                Some(&mut flac_decoder),
                42, // Dummy seq
                &mut last_seq,
                0,
            );
        }
    }
}
