const fs = require('fs');

let p1 = fs.readFileSync('src/audio/PCMExtractorWorklet.ts', 'utf8');
p1 = p1.replace(/class HighFidelityPCMExtractor extends AudioWorkletProcessor \{/, `declare var AudioWorkletProcessor: any;
declare var sampleRate: number;
declare var currentTime: number;

class HighFidelityPCMExtractor extends AudioWorkletProcessor {
    denoiseEnabled: boolean; port: any; dspLoudness: boolean; dspDenoiser: any; _explicitMode: string | null;`);
p1 = p1.replace(/mode: 'float64' \| 'float32' \| 'int24' \| 'int16'/, `mode: 'float64' | 'float32' | 'int24' | 'int16' | 'hybrid' | string`);
// Also fix Uint8Array<ArrayBufferLike> type error
p1 = p1.replace(/new Uint8Array<ArrayBufferLike>/g, 'new Uint8Array');
fs.writeFileSync('src/audio/PCMExtractorWorklet.ts', p1);

let p2 = fs.readFileSync('src/audio/PCMPlayerWorklet.ts', 'utf8');
p2 = p2.replace(/class HighFidelityPCMPlayer extends AudioWorkletProcessor \{/, `declare var AudioWorkletProcessor: any;
declare var sampleRate: number;
declare var currentTime: number;

class HighFidelityPCMPlayer extends AudioWorkletProcessor {
    packetQueue: Map<number, any>; lastSampleL: number; lastSampleR: number; prevSampleR: number;
    readStep: number; profile: string; stableFrames: number; TARGET_HEADROOM: number;
    underrunCount: number; truePeakL: number; truePeakR: number; framesSinceReport: number;
    lastPqsEvaluateMs: number; activeDriftPpm: number; outputGain: number; limiterGain: number;
    lufsShortTerm: number; lufsIntegrated: number; phaseCorrelation: number; realignCount: number; port: any;`);
fs.writeFileSync('src/audio/PCMPlayerWorklet.ts', p2);
