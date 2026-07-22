/* tslint:disable */
/* eslint-disable */

export class AudioCrypto {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Decrypt one frame produced by `encrypt_frame`. Returns None if the packet is too short,
     * fails authentication (tampered/wrong key), or is a replay/out-of-order counter.
     */
    decrypt_frame(packet: Uint8Array): Uint8Array | undefined;
    /**
     * Encrypt one frame. Output layout: `counter_le64 (8 bytes) || ciphertext+tag`.
     * The 8-byte counter prefix is authenticated as associated data so it cannot be
     * tampered with in transit. Returns None only on the (practically impossible) AEAD error.
     */
    encrypt_frame(plaintext: Uint8Array): Uint8Array | undefined;
    /**
     * Construct from a 32-byte (256-bit) room key. Returns None if the key is the wrong length.
     * (A static builder rather than a `constructor`, because wasm-bindgen constructors cannot
     * return `Option`.)
     */
    static from_key(key_bytes: Uint8Array): AudioCrypto | undefined;
}

/**
 * Core DSP Kernel structure managing linear memory ring buffers and multi-mode interpolation engine.
 */
export class DspKernel {
    free(): void;
    [Symbol.dispose](): void;
    get_dynamic_headroom_ms(): number;
    get_limiter_gain_db(): number;
    get_read_idx(): number;
    /**
     * Returns raw memory pointer for Left ring buffer (zero-copy transfer from JS AudioWorklet).
     */
    get_ring_l_ptr(): number;
    /**
     * Returns raw memory pointer for Right ring buffer (zero-copy transfer from JS AudioWorklet).
     */
    get_ring_r_ptr(): number;
    get_sigma_rtt_ms(): number;
    get_true_peak_db(): number;
    get_write_idx(): number;
    constructor(capacity: number);
    /**
     * Batch process capture samples sitting in ring_l/ring_r at [write_idx, write_idx + frames).
     * Applies true-peak limiter and advances write_idx in zero-GC Wasm linear memory.
     */
    process_batch_capture(frames: number, apply_limiter: boolean): number;
    /**
     * Batch process playback samples into out_l/out_r using Lagrange or polyphase sinc interpolation.
     */
    process_batch_playback(out_l: Float32Array, out_r: Float32Array, frames: number, rate_ratio: number, use_sinc: boolean): number;
    set_read_idx(idx: number): void;
    set_write_idx(idx: number): void;
    /**
     * Kalman Filter / Delay-Locked Loop (DLL) adaptive jitter tracking inside Wasm.
     */
    update_kalman_dll(jitter_error_ms: number, base_block_ms: number): number;
    xor_recover_batch(primary: Uint8Array, parity: Uint8Array, out: Uint8Array): number;
}

/**
 * ITU-R BS.1770-4 / EBU R128 Loudness & Phase Correlation Metering Kernel.
 */
export class EbuR128LoudnessMeter {
    free(): void;
    [Symbol.dispose](): void;
    get_integrated_lufs(): number;
    get_phase_correlation(): number;
    get_short_term_lufs(): number;
    constructor();
    /**
     * Process a stereo sample through ITU-R BS.1770 K-weighting filters and update energy/phase correlation.
     */
    process_sample(l: number, r: number): void;
}

/**
 * 3D Binaural HRTF Spatializer using KEMAR/MIT impulse response convolution crossfeed.
 */
export class HrtfBinauralEngine {
    free(): void;
    [Symbol.dispose](): void;
    constructor();
    process_binaural(l: number, r: number): StereoSample;
    set_spatial_width(width: number): void;
}

/**
 * 6-Band Cascaded Biquad Room Acoustic Calibration Filter applied during Sonar EQ compensation.
 */
export class RoomCorrectionFilter {
    free(): void;
    [Symbol.dispose](): void;
    constructor();
    process_calibration(l: number, r: number): StereoSample;
    /**
     * Set biquad coefficients for a specific correction band index (0..5).
     */
    set_band_coeffs(band: number, b0: number, b1: number, b2: number, a1: number, a2: number): void;
    set_enabled(enabled: boolean): void;
}

/**
 * Real-Time Adaptive Spectral & Noise-Gate Denoiser for Microphone Capture.
 */
export class SpectralDenoiser {
    free(): void;
    [Symbol.dispose](): void;
    constructor();
    /**
     * Process single sample per channel with soft knee downward expander + 1-pole HF smoothing below threshold.
     */
    process_channel(channel: number, sample: number): number;
    set_threshold(threshold: number): void;
}

/**
 * Stereo sample output struct for Wasm ABI compatibility.
 */
export class StereoSample {
    free(): void;
    [Symbol.dispose](): void;
    constructor(l: number, r: number);
    l: number;
    r: number;
}

/**
 * SIMD XOR batch recovery function exposed directly to JavaScript / Wasm linear memory.
 */
export function simd_xor_recover_batch(primary: Uint8Array, parity: Uint8Array, out: Uint8Array): number;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_audiocrypto_free: (a: number, b: number) => void;
    readonly __wbg_dspkernel_free: (a: number, b: number) => void;
    readonly __wbg_ebur128loudnessmeter_free: (a: number, b: number) => void;
    readonly __wbg_get_stereosample_l: (a: number) => number;
    readonly __wbg_get_stereosample_r: (a: number) => number;
    readonly __wbg_hrtfbinauralengine_free: (a: number, b: number) => void;
    readonly __wbg_roomcorrectionfilter_free: (a: number, b: number) => void;
    readonly __wbg_set_stereosample_l: (a: number, b: number) => void;
    readonly __wbg_set_stereosample_r: (a: number, b: number) => void;
    readonly __wbg_spectraldenoiser_free: (a: number, b: number) => void;
    readonly __wbg_stereosample_free: (a: number, b: number) => void;
    readonly audiocrypto_decrypt_frame: (a: number, b: number, c: number) => [number, number];
    readonly audiocrypto_encrypt_frame: (a: number, b: number, c: number) => [number, number];
    readonly audiocrypto_from_key: (a: number, b: number) => number;
    readonly dspkernel_get_dynamic_headroom_ms: (a: number) => number;
    readonly dspkernel_get_limiter_gain_db: (a: number) => number;
    readonly dspkernel_get_read_idx: (a: number) => number;
    readonly dspkernel_get_ring_l_ptr: (a: number) => number;
    readonly dspkernel_get_ring_r_ptr: (a: number) => number;
    readonly dspkernel_get_sigma_rtt_ms: (a: number) => number;
    readonly dspkernel_get_true_peak_db: (a: number) => number;
    readonly dspkernel_get_write_idx: (a: number) => number;
    readonly dspkernel_new: (a: number) => number;
    readonly dspkernel_process_batch_capture: (a: number, b: number, c: number) => number;
    readonly dspkernel_process_batch_playback: (a: number, b: number, c: number, d: any, e: number, f: number, g: any, h: number, i: number, j: number) => number;
    readonly dspkernel_set_read_idx: (a: number, b: number) => void;
    readonly dspkernel_set_write_idx: (a: number, b: number) => void;
    readonly dspkernel_update_kalman_dll: (a: number, b: number, c: number) => number;
    readonly dspkernel_xor_recover_batch: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: any) => number;
    readonly ebur128loudnessmeter_get_integrated_lufs: (a: number) => number;
    readonly ebur128loudnessmeter_get_phase_correlation: (a: number) => number;
    readonly ebur128loudnessmeter_get_short_term_lufs: (a: number) => number;
    readonly ebur128loudnessmeter_new: () => number;
    readonly ebur128loudnessmeter_process_sample: (a: number, b: number, c: number) => void;
    readonly hrtfbinauralengine_new: () => number;
    readonly hrtfbinauralengine_process_binaural: (a: number, b: number, c: number) => number;
    readonly hrtfbinauralengine_set_spatial_width: (a: number, b: number) => void;
    readonly roomcorrectionfilter_new: () => number;
    readonly roomcorrectionfilter_process_calibration: (a: number, b: number, c: number) => number;
    readonly roomcorrectionfilter_set_band_coeffs: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly roomcorrectionfilter_set_enabled: (a: number, b: number) => void;
    readonly simd_xor_recover_batch: (a: number, b: number, c: number, d: number, e: number, f: number, g: any) => number;
    readonly spectraldenoiser_new: () => number;
    readonly spectraldenoiser_process_channel: (a: number, b: number, c: number) => number;
    readonly spectraldenoiser_set_threshold: (a: number, b: number) => void;
    readonly stereosample_new: (a: number, b: number) => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
