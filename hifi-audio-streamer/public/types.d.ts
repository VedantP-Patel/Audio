/**
 * High-Fidelity Audio Streamer v5.0.0 TypeScript Type Contracts
 * Strict interfaces across AudioWorklet, UI, and Backend boundaries.
 */

export interface DatagramHeaderFlags {
    hasFec1: boolean;
    hasFec2: boolean;
    hasPtpTimestamp: boolean;
    formatTag: number;
}

export interface DatagramHeader extends DatagramHeaderFlags {
    sampleRateCode: number;
    sequence: number;
}

export interface PtpAudioDatagram extends DatagramHeader {
    headerLength: number; // 8 or 16 bytes
    originTimeMs: number; // 64-bit microsecond precision timestamp
    payloadLength: number;
    frameCount: number;
}

export interface TelemetryReport {
    type: 'telemetry';
    bufferMs: number;
    targetMs: number;
    underruns: number;
    realigns: number;
    droppedPackets: number;
    receivedPackets: number;
    fecRecoveredPackets: number;
    outOfOrderPackets: number;
    hitlessDedup: number;
    ptpTransitMs: number;
    profile: string;
    gain: number;
    executionMs: number;
    budgetMs: number;
    loadPercentage: number;
    truePeakDb: number;
    limiterGainDb: number;
    lufsShortTerm: number;
    lufsIntegrated: number;
    phaseCorrelation: number;
}

export interface SpscRingHeader {
    writeHeadIndex: number;      // Offset 0 (alignas(64))
    readTailIndex: number;       // Offset 64 bytes (Index 16, alignas(64))
    ringCapacityIndex: number;   // Offset 128 bytes (Index 32)
    packetLenIndex: number;      // Offset 192 bytes (Index 48)
    sharedPayloadOffset: number; // Offset 256 bytes (Index 64)
}

export interface NetworkStatsPayload {
    burstLossRate: number;
    bandwidthEstimate: number;
    fecEnabled: boolean;
    rtt: number;
    jitter: number;
    packetsLost: number;
    hitlessDedup?: number;
    ptpTransitMs?: number;
}

export interface AudioWorkletProcessorOptions {
    mode: string;
    sampleRate: number;
    profile: string;
    batchSize?: number;
}
