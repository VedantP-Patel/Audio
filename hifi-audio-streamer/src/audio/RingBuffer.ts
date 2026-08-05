export class RingBuffer {
    private sharedPointers: Int32Array;
    private sharedPayload: Uint8Array;
    public ringCapacity: number;
    private idxWriteHead: number = 0;
    private idxReadTail: number;

    constructor(sharedBuffer: SharedArrayBuffer, isHeader64: boolean = false) {
        const headerInt32Count = isHeader64 ? 64 : 4;
        const payloadOffset = headerInt32Count * 4;
        
        this.sharedPointers = new Int32Array(sharedBuffer, 0, headerInt32Count);
        this.sharedPayload = new Uint8Array(sharedBuffer, payloadOffset);
        this.ringCapacity = this.sharedPayload.length;
        this.idxReadTail = isHeader64 ? 16 : 1;
    }

    /**
     * Pushes a raw packet into the ring buffer with a 4-byte length prefix.
     * Guaranteed lock-free and bounds-checked.
     */
    public push(pktBytes: Uint8Array): boolean {
        const len = pktBytes.length;
        const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
        const readTail = Atomics.load(this.sharedPointers, this.idxReadTail);
        const freeSpace = this.ringCapacity - ((writeHead - readTail) >>> 0);

        if (len + 4 > freeSpace) {
            return false; // Queue full
        }

        const prefixBytes = new Uint8Array(4);
        new DataView(prefixBytes.buffer).setUint32(0, len, true);
        
        // Write Prefix
        const offset = (writeHead >>> 0) % this.ringCapacity;
        if (offset + 4 <= this.ringCapacity) {
            this.sharedPayload.set(prefixBytes, offset);
        } else {
            const firstPart = this.ringCapacity - offset;
            this.sharedPayload.set(prefixBytes.subarray(0, firstPart), offset);
            this.sharedPayload.set(prefixBytes.subarray(firstPart), 0);
        }
        
        // Write Payload
        const payloadOffset = ((writeHead + 4) >>> 0) % this.ringCapacity;
        if (payloadOffset + len <= this.ringCapacity) {
            this.sharedPayload.set(pktBytes, payloadOffset);
        } else {
            const firstPart = this.ringCapacity - payloadOffset;
            this.sharedPayload.set(pktBytes.subarray(0, firstPart), payloadOffset);
            this.sharedPayload.set(pktBytes.subarray(firstPart), 0);
        }
        
        Atomics.store(this.sharedPointers, this.idxWriteHead, writeHead + len + 4);
        Atomics.notify(this.sharedPointers, this.idxWriteHead, 1);
        return true;
    }

    /**
     * Pops a packet from the ring buffer.
     * Returns the Uint8Array payload, or null if empty.
     */
    public pop(): Uint8Array | null {
        const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
        let readTail = Atomics.load(this.sharedPointers, this.idxReadTail);

        if (((writeHead - readTail) >>> 0) < 4) {
            return null; // Empty or not enough for prefix
        }

        // Read Prefix
        const prefixBytes = new Uint8Array(4);
        const prefixOffset = (readTail >>> 0) % this.ringCapacity;
        if (prefixOffset + 4 <= this.ringCapacity) {
            prefixBytes.set(this.sharedPayload.subarray(prefixOffset, prefixOffset + 4));
        } else {
            const firstPart = this.ringCapacity - prefixOffset;
            prefixBytes.set(this.sharedPayload.subarray(prefixOffset, this.ringCapacity), 0);
            prefixBytes.set(this.sharedPayload.subarray(0, 4 - firstPart), firstPart);
        }
        
        const len = new DataView(prefixBytes.buffer).getUint32(0, true);
        
        if (len <= 8 || len > this.ringCapacity) {
            // Corrupted length, skip packet
            readTail += (len > this.ringCapacity ? 4 : len + 4);
            Atomics.store(this.sharedPointers, this.idxReadTail, readTail);
            return null;
        }

        if (((writeHead - readTail) >>> 0) < len + 4) {
            return null; // Payload not fully written yet
        }
        
        // Read Payload
        const dest = new Uint8Array(len);
        const payloadOffset = ((readTail + 4) >>> 0) % this.ringCapacity;
        if (payloadOffset + len <= this.ringCapacity) {
            dest.set(this.sharedPayload.subarray(payloadOffset, payloadOffset + len));
        } else {
            const firstPart = this.ringCapacity - payloadOffset;
            dest.set(this.sharedPayload.subarray(payloadOffset, this.ringCapacity), 0);
            dest.set(this.sharedPayload.subarray(0, len - firstPart), firstPart);
        }
        
        readTail += len + 4;
        Atomics.store(this.sharedPointers, this.idxReadTail, readTail);
        return dest;
    }
}
