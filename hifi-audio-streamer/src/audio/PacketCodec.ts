export interface ParsedPacket {
    formatTag: number;
    hasFec1: boolean;
    hasFec2: boolean;
    hasPtp: boolean;
    headerLen: number;
    originTimeMs: number;
    sampleRateCode: number;
    payloadLen: number;
    frameCount: number;
    seq: number;
}

export class PacketCodec {
    /**
     * Parses the binary header of a packet and validates its geometry strictly.
     * Returns a safe parsed object, or null if the packet is malformed.
     */
    public static parseHeader(ab: ArrayBuffer): ParsedPacket | null {
        if (!ab || ab.byteLength <= 8) {
            return null; // A valid packet must be > 8 bytes.
        }

        const headerView = new Uint8Array(ab, 0, 8);
        const hasFec1 = (headerView[0] & 0x80) !== 0;
        const hasFec2 = (headerView[0] & 0x40) !== 0;
        const hasPtp = (headerView[0] & 0x20) !== 0;
        const formatTag = headerView[0] & 0x1F;
        
        // Strictly validate PTP lengths
        if (hasPtp && ab.byteLength < 16) {
            return null; // Malformed PTP packet
        }
        
        const headerLen = hasPtp ? 16 : 8;
        const originTimeMs = hasPtp ? new Float64Array(ab, 8, 1)[0] : 0;
        
        const sampleRateCode = (headerView[1] | (headerView[2] << 8) | (headerView[3] << 16)) >>> 0;
        const seq = (headerView[4] | (headerView[5] << 8) | (headerView[6] << 16) | (headerView[7] << 24)) >>> 0;
        
        let payloadLen = ab.byteLength - headerLen;
        if (payloadLen <= 0) {
            return null; // No payload
        }

        if (hasFec1 && hasFec2) {
            payloadLen = Math.floor(payloadLen / 3);
        } else if (hasFec1) {
            payloadLen = Math.floor(payloadLen / 2);
        }

        let frameCount = 0;
        if (formatTag === 3) {
            frameCount = payloadLen >> 4;
        } else if (formatTag === 4 || formatTag === 5) {
            frameCount = Math.floor(payloadLen / 6);
        } else if (formatTag === 1) {
            frameCount = payloadLen >> 3;
        } else {
            frameCount = payloadLen >> 2;
        }

        if (frameCount <= 0) {
            return null;
        }

        return {
            formatTag,
            hasFec1,
            hasFec2,
            hasPtp,
            headerLen,
            originTimeMs,
            sampleRateCode,
            payloadLen,
            frameCount,
            seq
        };
    }
}
