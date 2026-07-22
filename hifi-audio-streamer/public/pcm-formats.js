// Shared PCM Format Definitions and Pure Helper Functions
// Used by both audio worklets (pcm-extractor.js, pcm-player.js) and unit tests to ensure zero drift.

const FORMAT_TAGS = {
    INT16: 0,
    FLOAT32: 1,
    RESERVED: 2,
    FLOAT64: 3,
    INT24: 4
};

/**
 * Unpacks three little-endian bytes of a 24-bit signed integer into a normalized float [-1.0, 1.0]
 * Correctly sign-extends little-endian 24-bit samples without precision loss or bit shift collisions.
 */
function unpackInt24(b0, b1, b2, invScale = 1.0 / 8388608.0) {
    let v = b0 | (b1 << 8) | (b2 << 16);
    if (v & 0x800000) v -= 0x1000000;
    return v * invScale;
}

/**
 * Packs a normalized float [-1.0, 1.0] into three little-endian bytes representing a 24-bit signed integer [-8388608, 8388607].
 */
function packInt24(floatVal) {
    let s = Math.max(-1.0, Math.min(1.0, floatVal));
    let val = s < 0 ? s * 0x800000 : s * 0x7FFFFF;
    let intVal = Math.round(val) & 0xFFFFFF;
    return [intVal & 0xFF, (intVal >> 8) & 0xFF, (intVal >> 16) & 0xFF];
}

/**
 * Packs exact integer sample rate in Hertz (0 to 16,777,215 Hz) into a 24-bit unsigned integer code.
 */
function packSampleRateCode(sampleRateVal) {
    return Math.round(sampleRateVal) & 0xFFFFFF;
}

/**
 * Unpacks three little-endian bytes into exact integer sample rate in Hertz.
 */
function unpackSampleRateCode(b1, b2, b3) {
    return (b1 | (b2 << 8) | (b3 << 16)) >>> 0;
}

/**
 * Computes modular 32-bit signed difference between seq and expectedSeq to cleanly handle uint32 wraparound.
 */
function checkSequenceDiff(seq, expectedSeq) {
    return ((seq - expectedSeq) | 0);
}

if (typeof module !== 'undefined' && module.exports) {
    module.exports = {
        FORMAT_TAGS,
        unpackInt24,
        packInt24,
        packSampleRateCode,
        unpackSampleRateCode,
        checkSequenceDiff
    };
}
if (typeof globalThis !== 'undefined') {
    globalThis.PCMFormats = {
        FORMAT_TAGS,
        unpackInt24,
        packInt24,
        packSampleRateCode,
        unpackSampleRateCode,
        checkSequenceDiff
    };
}
export {
    FORMAT_TAGS,
    unpackInt24,
    packInt24,
    packSampleRateCode,
    unpackSampleRateCode,
    checkSequenceDiff
};
