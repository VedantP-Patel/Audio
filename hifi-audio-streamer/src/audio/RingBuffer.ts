/**
 * The main thread → AudioWorklet packet ring.
 *
 * `main-receiver.ts` allocates the backing `SharedArrayBuffer`, keeps this object
 * on the main thread as the producer (`_playerRingBuffer.push()`), and hands the
 * same buffer to `pcm-player`'s `drainIPC()`, which is the consumer and reads the
 * header and payload directly rather than through this class.
 *
 * Two invariants make that split work, and both are enforced in the constructor
 * because the consumer cannot check them:
 *
 * 1. `writeHead` and `readTail` are free-running byte counters, never reduced.
 *    Occupancy is `(writeHead - readTail) >>> 0`, which is what lets the ring be
 *    full and empty at distinguishable states without a spare slot — but it is
 *    only correct while both counters wrap at exactly 2^32, which is why they live
 *    in an `Int32Array` and are stored back through `| 0`.
 *
 * 2. The payload capacity is a power of two. A byte offset is its counter reduced
 *    modulo the capacity, so the counter's wrap at 2^32 must land on offset 0 as
 *    well; that holds only when the capacity divides 2^32. At a non-power-of-two
 *    capacity the offset jumps by `2^32 % capacity` the first time a counter
 *    wraps, and from then on producer and consumer disagree about where every
 *    packet begins. That is not a theoretical limit: at the receiver's worst-case
 *    ~840 packets a second of ~500 bytes it is reached after ~2.8 hours of
 *    streaming, so a long listening session would hit it.
 */
export class RingBuffer {
    private sharedPointers: Int32Array;
    private sharedPayload: Uint8Array;
    public ringCapacity: number;
    /** `ringCapacity - 1`. Valid because the capacity is a power of two. */
    private mask: number;
    private idxWriteHead: number = 0;
    private idxReadTail: number;

    constructor(sharedBuffer: SharedArrayBuffer, isHeader64: boolean = false) {
        const headerInt32Count = isHeader64 ? 64 : 4;
        const payloadOffset = headerInt32Count * 4;

        this.sharedPointers = new Int32Array(sharedBuffer, 0, headerInt32Count);
        this.sharedPayload = new Uint8Array(sharedBuffer, payloadOffset);
        this.ringCapacity = this.sharedPayload.length;
        this.mask = this.ringCapacity - 1;
        this.idxReadTail = isHeader64 ? 16 : 1;

        // See invariant 2 above. Allocate the buffer as `header + 2^k` — for the
        // 64-slot header that is `256 + 512 * 1024`, as `main-receiver.ts` does.
        if (this.ringCapacity === 0 || (this.ringCapacity & this.mask) !== 0) {
            throw new RangeError(
                `RingBuffer payload capacity must be a non-zero power of two, got ${this.ringCapacity} ` +
                `(buffer ${sharedBuffer.byteLength} - ${payloadOffset} byte header). ` +
                `Byte offsets are counters reduced modulo the capacity, and the counters wrap at 2^32; ` +
                `unless the capacity divides 2^32 the producer and consumer diverge at the first wrap.`
            );
        }
    }

    /**
     * Push one packet, prefixed with its little-endian `u32` length.
     *
     * Allocates nothing. This runs on the main thread once per arriving packet —
     * up to ~840 times a second — and used to build a 4-byte `Uint8Array` and a
     * `DataView` over it on every call just to serialise the prefix, so a steady
     * stream produced ~1,700 short-lived objects a second whose only purpose was
     * to hold four bytes. Writing the bytes directly also removes the branch on
     * whether the prefix straddles the end of the ring, since each byte carries
     * its own mask.
     */
    public push(pktBytes: Uint8Array): boolean {
        const len = pktBytes.length;
        const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
        const readTail = Atomics.load(this.sharedPointers, this.idxReadTail);
        const freeSpace = this.ringCapacity - ((writeHead - readTail) >>> 0);

        if (len + 4 > freeSpace) {
            return false; // Queue full
        }

        const mask = this.mask;
        const payload = this.sharedPayload;
        const head = writeHead >>> 0;

        // `&` coerces through ToInt32 first, which keeps the low 32 bits, so this
        // stays correct for a counter past 2^31 and for `head + n` reaching 2^32.
        payload[head & mask] = len & 0xff;
        payload[(head + 1) & mask] = (len >>> 8) & 0xff;
        payload[(head + 2) & mask] = (len >>> 16) & 0xff;
        payload[(head + 3) & mask] = (len >>> 24) & 0xff;

        const payloadOffset = (head + 4) & mask;
        if (payloadOffset + len <= this.ringCapacity) {
            payload.set(pktBytes, payloadOffset);
        } else {
            const firstPart = this.ringCapacity - payloadOffset;
            payload.set(pktBytes.subarray(0, firstPart), payloadOffset);
            payload.set(pktBytes.subarray(firstPart), 0);
        }

        Atomics.store(this.sharedPointers, this.idxWriteHead, (writeHead + len + 4) | 0);
        Atomics.notify(this.sharedPointers, this.idxWriteHead, 1);
        return true;
    }

    /**
     * Pop one packet, or `null` if none is complete yet.
     *
     * Pass `dest` to reuse a buffer; the return value is then a `subarray` of it,
     * valid until the next pop. Without it a fresh `Uint8Array` is allocated, as
     * before. Reading the length prefix allocates nothing either way.
     */
    public pop(dest?: Uint8Array): Uint8Array | null {
        const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
        let readTail = Atomics.load(this.sharedPointers, this.idxReadTail);

        if (((writeHead - readTail) >>> 0) < 4) {
            return null; // Empty or not enough for prefix
        }

        const mask = this.mask;
        const payload = this.sharedPayload;
        const tail = readTail >>> 0;
        const len = (payload[tail & mask] |
            (payload[(tail + 1) & mask] << 8) |
            (payload[(tail + 2) & mask] << 16) |
            (payload[(tail + 3) & mask] << 24)) >>> 0;

        if (len <= 8 || len > this.ringCapacity) {
            // Corrupted length, skip packet
            readTail += (len > this.ringCapacity ? 4 : len + 4);
            Atomics.store(this.sharedPointers, this.idxReadTail, readTail | 0);
            return null;
        }

        if (((writeHead - readTail) >>> 0) < len + 4) {
            return null; // Payload not fully written yet
        }

        const out = dest !== undefined && dest.length >= len ? dest.subarray(0, len) : new Uint8Array(len);
        const payloadOffset = (tail + 4) & mask;
        if (payloadOffset + len <= this.ringCapacity) {
            out.set(payload.subarray(payloadOffset, payloadOffset + len));
        } else {
            const firstPart = this.ringCapacity - payloadOffset;
            out.set(payload.subarray(payloadOffset, this.ringCapacity), 0);
            out.set(payload.subarray(0, len - firstPart), firstPart);
        }

        readTail += len + 4;
        Atomics.store(this.sharedPointers, this.idxReadTail, readTail | 0);
        return out;
    }
}
