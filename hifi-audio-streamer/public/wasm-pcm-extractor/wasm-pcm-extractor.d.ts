/* tslint:disable */
/* eslint-disable */

/**
 * Continuous Asynchronous Sample Rate Conversion (ASRC) Engine.
 */
export class AsrcPllEngine {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Get current active PPM drift compensation offset.
     */
    get_current_ppm(): number;
    /**
     * Get current fractional phase increment (`1.0 + ppm * 1e-6`).
     */
    get_phase_increment(): number;
    constructor(sample_rate: number);
    /**
     * Process input stereo sample block (`in_l`, `in_r`) and write continuous resampled
     * output into (`out_l`, `out_r`). Returns number of output samples generated.
     */
    process_block(in_l: Float32Array, in_r: Float32Array, out_l: Float32Array, out_r: Float32Array): number;
    /**
     * Set continuous PPM drift compensation offset (e.g., `+150.0` or `-150.0` PPM).
     */
    set_ppm_offset(ppm: number): void;
    /**
     * Set base resampling ratio (e.g., input 48000.0, output 44100.0)
     */
    set_ratio(input_rate: number, output_rate: number): void;
    in_rate: number;
}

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
    get_capacity(): number;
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
    /**
     * Proportional-Integral (PI) Clock Drift Recovery Loop
     */
    process_batch_playback_pll(out_l: Float32Array, out_r: Float32Array, frames: number, buffered_frames: number, target_headroom: number, base_rate_ratio: number, use_sinc: boolean): number;
    /**
     * Pre-computes the 4x true-peak oversampler: a Hann-windowed sinc low-pass prototype
     * (cutoff at the base-rate Nyquist) decomposed into `TP_PHASES` polyphase branches of
     * `TP_TAPS` coefficients. Phase 0 reproduces the input sample; phases 1..3 reconstruct the
     * three inter-sample points, so the true peak (ITU-R BS.1770-4) is max(|y|) over all phases.
     */
    push_stereo(l: number, r: number): void;
    /**
     * Enable or disable the 4096-tap FIR room correction.
     */
    set_fir_enabled(enabled: boolean): void;
    /**
     * Loads 4096 custom FIR taps. Taps are automatically reversed internally for optimal SIMD dot product.
     */
    set_fir_taps(taps_l: Float32Array, taps_r: Float32Array): void;
    set_read_idx(idx: number): void;
    set_write_idx(idx: number): void;
    xor_recover_batch(primary: Uint8Array, parity: Uint8Array, out: Uint8Array): number;
}

/**
 * Background Worker Orchestrator structure managing offscreen worker state and ring pointers.
 */
export class DspWorkerOrchestrator {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Get count of packets recovered via SIMD XOR parity inside the offscreen worker.
     */
    get_fec_recovered_count(): bigint;
    /**
     * Get total count of packets processed by the offscreen worker.
     */
    get_processed_count(): bigint;
    constructor(audio_ring_cap: number);
    /**
     * Set 6-band room acoustic calibration biquad coefficients for background processing.
     */
    set_room_correction(enabled: boolean, coeffs: Float32Array): void;
    /**
     * Decode raw datagram packet, apply background biquad room correction if active,
     * and push decoded float stereo samples into the target `alignas(64)` SPSC SharedArrayBuffer.
     * Returns number of stereo samples pushed.
     *
     * `ring_header_ptr` points to the 64-byte aligned header of the SharedArrayBuffer:
     *   offset 0: write_head (u32)
     *   offset 16: read_tail (u32)
     *   offset 32: capacity (u32)
     *   offset 64: payload start (Float32Array interleaving L/R or byte payload)
     */
    worker_decode_and_push(packet_data: Uint8Array, ring_header_ptr: number, ring_payload_ptr: number, ring_payload_cap_samples: number): number;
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

export class EcdhKeypair {
    free(): void;
    [Symbol.dispose](): void;
    derive_shared_secret(peer_pub_bytes: Uint8Array): Uint8Array;
    get_public_key(): Uint8Array;
    constructor();
}

export class ExtractorKernel {
    free(): void;
    [Symbol.dispose](): void;
    get_output_ptr(): number;
    get_ring_l_ptr(): number;
    get_ring_r_ptr(): number;
    constructor(capacity: number, sample_rate: number, mode_tag: number);
    /**
     * Process a batch of captured frames, apply limiter/DC block/dither,
     * quantize, add FEC parity, and build the packet.
     * Returns the length of the written packet in bytes.
     */
    process_block(frames: number, apply_limiter: boolean, ptp_time: number): number;
    set_fec_redundancy(redundancy: number): void;
    set_mode(mode_tag: number): void;
}

/**
 * The monolithic Fat Kernel instance wrapping DSP, Crypto, and Jitter Buffer
 */
export class FatKernel {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Returns the number of samples currently available in the ring buffer for playback.
     * This is the primary metric used by the AudioWorklet PLL to measure buffer health.
     */
    get_buffered_samples(): number;
    get_output_l_ptr(): number;
    get_output_r_ptr(): number;
    get_read_idx(): number;
    get_true_peak_db(): number;
    /**
     * Returns the total number of audio underruns (buffer starvation events).
     */
    get_underruns(): number;
    constructor(capacity: number);
    /**
     * Receives a raw network UDP packet from JavaScript
     */
    push_packet(packet_data: Uint8Array): void;
    /**
     * Pulls ready audio frames out of the DLL tracker
     */
    read_audio_block(frames: number, smoothed_count: number, target_count: number, ratio: number, is_studio: boolean): number;
    set_crypto_key(hex_key: string): boolean;
    set_fir_enabled(enabled: boolean): void;
    set_fir_taps(l: Float32Array, r: Float32Array): void;
    set_read_idx(idx: number): void;
    dropped_packets: number;
    out_of_order_packets: number;
    received_packets: number;
    recovered_packets: number;
    underrun_count: number;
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
 * Zero-GC Packet Pool struct holding linear memory slabs.
 */
export class WasmPacketPool {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Allocate next sequential slot from the ring automatically. Returns `(slot_id, ptr)`.
     */
    acquire_next_slot(): number;
    /**
     * Acquire next available circular slot and return pointer to its 1,500-byte memory block.
     * Returns 0 if slot is out of bounds (should never happen with modular arithmetic).
     */
    acquire_slot(slot_id: number): number;
    /**
     * Get raw pointer to the base of the entire slab buffer in Wasm linear memory.
     */
    get_pool_base_ptr(): number;
    /**
     * Get fixed size of each slab in bytes (1,500).
     */
    get_slab_size(): number;
    /**
     * Get total number of slots in the pool (1,024).
     */
    get_slot_count(): number;
    /**
     * Check if a given slot index is currently marked active.
     */
    is_slot_active(slot_id: number): boolean;
    constructor();
    /**
     * Release previously acquired slot back to the zero-GC pool.
     */
    release_slot(slot_id: number): void;
}

/**
 * **OPT-3: Batch 16-bit TPDF + 2nd-order E-weighted noise-shaped dithering**
 * Processes `frames` stereo pairs from `src_l` / `src_r` (f32),
 * writing interleaved signed 16-bit LE PCM into `dst` (u8).
 *
 * Returns the updated PRNG seed.
 */
export function batch_dither_int16(frames: number, src_l_ptr: number, src_r_ptr: number, dst_ptr: number, seed_lo: number, seed_hi: number): bigint;

/**
 * **OPT-3: Batch 24-bit TPDF + 2nd-order noise-shaped dithering**
 * Processes `frames` stereo pairs from `src_l` / `src_r` (f32),
 * writing interleaved 24-bit little-endian PCM into `dst` (u8).
 *
 * Called from JavaScript AudioWorklet via WASM memory:
 * ```js
 * kernel.batch_dither_int24(frames, srcLPtr, srcRPtr, dstPtr, seed)
 * ```
 *
 * Returns the updated PRNG seed (u64 packed as two u32s via the i64 ABI).
 */
export function batch_dither_int24(frames: number, src_l_ptr: number, src_r_ptr: number, dst_ptr: number, seed_lo: number, seed_hi: number): bigint;

export function decrypt_master_key(shared_secret: Uint8Array, ciphertext: Uint8Array): Uint8Array;

export function encrypt_master_key(shared_secret: Uint8Array, master_key: Uint8Array): Uint8Array;

/**
 * SIMD XOR batch recovery function exposed directly to JavaScript / Wasm linear memory.
 */
export function simd_xor_recover_batch(primary: Uint8Array, parity: Uint8Array, out: Uint8Array): number;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_asrcpllengine_free: (a: number, b: number) => void;
    readonly __wbg_audiocrypto_free: (a: number, b: number) => void;
    readonly __wbg_dspkernel_free: (a: number, b: number) => void;
    readonly __wbg_dspworkerorchestrator_free: (a: number, b: number) => void;
    readonly __wbg_ebur128loudnessmeter_free: (a: number, b: number) => void;
    readonly __wbg_ecdhkeypair_free: (a: number, b: number) => void;
    readonly __wbg_fatkernel_free: (a: number, b: number) => void;
    readonly __wbg_get_asrcpllengine_in_rate: (a: number) => number;
    readonly __wbg_get_fatkernel_dropped_packets: (a: number) => number;
    readonly __wbg_get_fatkernel_out_of_order_packets: (a: number) => number;
    readonly __wbg_get_fatkernel_received_packets: (a: number) => number;
    readonly __wbg_get_fatkernel_recovered_packets: (a: number) => number;
    readonly __wbg_get_fatkernel_underrun_count: (a: number) => number;
    readonly __wbg_get_stereosample_l: (a: number) => number;
    readonly __wbg_get_stereosample_r: (a: number) => number;
    readonly __wbg_hrtfbinauralengine_free: (a: number, b: number) => void;
    readonly __wbg_roomcorrectionfilter_free: (a: number, b: number) => void;
    readonly __wbg_set_asrcpllengine_in_rate: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_dropped_packets: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_out_of_order_packets: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_received_packets: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_recovered_packets: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_underrun_count: (a: number, b: number) => void;
    readonly __wbg_set_stereosample_l: (a: number, b: number) => void;
    readonly __wbg_set_stereosample_r: (a: number, b: number) => void;
    readonly __wbg_spectraldenoiser_free: (a: number, b: number) => void;
    readonly __wbg_stereosample_free: (a: number, b: number) => void;
    readonly __wbg_wasmpacketpool_free: (a: number, b: number) => void;
    readonly asrcpllengine_get_current_ppm: (a: number) => number;
    readonly asrcpllengine_get_phase_increment: (a: number) => number;
    readonly asrcpllengine_new: (a: number) => number;
    readonly asrcpllengine_process_block: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number) => number;
    readonly asrcpllengine_set_ppm_offset: (a: number, b: number) => void;
    readonly asrcpllengine_set_ratio: (a: number, b: number, c: number) => void;
    readonly audiocrypto_decrypt_frame: (a: number, b: number, c: number, d: number) => void;
    readonly audiocrypto_encrypt_frame: (a: number, b: number, c: number, d: number) => void;
    readonly audiocrypto_from_key: (a: number, b: number) => number;
    readonly batch_dither_int16: (a: number, b: number, c: number, d: number, e: number, f: number) => bigint;
    readonly batch_dither_int24: (a: number, b: number, c: number, d: number, e: number, f: number) => bigint;
    readonly decrypt_master_key: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly dspkernel_get_capacity: (a: number) => number;
    readonly dspkernel_get_limiter_gain_db: (a: number) => number;
    readonly dspkernel_get_read_idx: (a: number) => number;
    readonly dspkernel_get_ring_l_ptr: (a: number) => number;
    readonly dspkernel_get_ring_r_ptr: (a: number) => number;
    readonly dspkernel_get_true_peak_db: (a: number) => number;
    readonly dspkernel_get_write_idx: (a: number) => number;
    readonly dspkernel_new: (a: number) => number;
    readonly dspkernel_process_batch_capture: (a: number, b: number, c: number) => number;
    readonly dspkernel_process_batch_playback: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => number;
    readonly dspkernel_process_batch_playback_pll: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => number;
    readonly dspkernel_push_stereo: (a: number, b: number, c: number) => void;
    readonly dspkernel_set_fir_enabled: (a: number, b: number) => void;
    readonly dspkernel_set_fir_taps: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly dspkernel_set_read_idx: (a: number, b: number) => void;
    readonly dspkernel_set_write_idx: (a: number, b: number) => void;
    readonly dspkernel_xor_recover_batch: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => number;
    readonly dspworkerorchestrator_get_fec_recovered_count: (a: number) => bigint;
    readonly dspworkerorchestrator_get_processed_count: (a: number) => bigint;
    readonly dspworkerorchestrator_new: (a: number) => number;
    readonly dspworkerorchestrator_set_room_correction: (a: number, b: number, c: number, d: number) => void;
    readonly dspworkerorchestrator_worker_decode_and_push: (a: number, b: number, c: number, d: number, e: number, f: number) => number;
    readonly ebur128loudnessmeter_get_integrated_lufs: (a: number) => number;
    readonly ebur128loudnessmeter_get_phase_correlation: (a: number) => number;
    readonly ebur128loudnessmeter_get_short_term_lufs: (a: number) => number;
    readonly ebur128loudnessmeter_new: () => number;
    readonly ebur128loudnessmeter_process_sample: (a: number, b: number, c: number) => void;
    readonly ecdhkeypair_derive_shared_secret: (a: number, b: number, c: number, d: number) => void;
    readonly ecdhkeypair_get_public_key: (a: number, b: number) => void;
    readonly ecdhkeypair_new: () => number;
    readonly encrypt_master_key: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly fatkernel_get_buffered_samples: (a: number) => number;
    readonly fatkernel_get_output_l_ptr: (a: number) => number;
    readonly fatkernel_get_output_r_ptr: (a: number) => number;
    readonly fatkernel_get_read_idx: (a: number) => number;
    readonly fatkernel_get_true_peak_db: (a: number) => number;
    readonly fatkernel_get_underruns: (a: number) => number;
    readonly fatkernel_new: (a: number) => number;
    readonly fatkernel_push_packet: (a: number, b: number, c: number) => void;
    readonly fatkernel_read_audio_block: (a: number, b: number, c: number, d: number, e: number, f: number) => number;
    readonly fatkernel_set_crypto_key: (a: number, b: number, c: number) => number;
    readonly fatkernel_set_fir_enabled: (a: number, b: number) => void;
    readonly fatkernel_set_fir_taps: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly fatkernel_set_read_idx: (a: number, b: number) => void;
    readonly hrtfbinauralengine_new: () => number;
    readonly hrtfbinauralengine_process_binaural: (a: number, b: number, c: number) => number;
    readonly hrtfbinauralengine_set_spatial_width: (a: number, b: number) => void;
    readonly roomcorrectionfilter_new: () => number;
    readonly roomcorrectionfilter_process_calibration: (a: number, b: number, c: number) => number;
    readonly roomcorrectionfilter_set_band_coeffs: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly roomcorrectionfilter_set_enabled: (a: number, b: number) => void;
    readonly simd_xor_recover_batch: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => number;
    readonly spectraldenoiser_new: () => number;
    readonly spectraldenoiser_process_channel: (a: number, b: number, c: number) => number;
    readonly spectraldenoiser_set_threshold: (a: number, b: number) => void;
    readonly stereosample_new: (a: number, b: number) => number;
    readonly wasmpacketpool_acquire_next_slot: (a: number) => number;
    readonly wasmpacketpool_acquire_slot: (a: number, b: number) => number;
    readonly wasmpacketpool_get_pool_base_ptr: (a: number) => number;
    readonly wasmpacketpool_get_slab_size: (a: number) => number;
    readonly wasmpacketpool_get_slot_count: (a: number) => number;
    readonly wasmpacketpool_is_slot_active: (a: number, b: number) => number;
    readonly wasmpacketpool_new: () => number;
    readonly wasmpacketpool_release_slot: (a: number, b: number) => void;
    readonly __wbg_extractorkernel_free: (a: number, b: number) => void;
    readonly extractorkernel_get_output_ptr: (a: number) => number;
    readonly extractorkernel_get_ring_l_ptr: (a: number) => number;
    readonly extractorkernel_get_ring_r_ptr: (a: number) => number;
    readonly extractorkernel_new: (a: number, b: number, c: number) => number;
    readonly extractorkernel_process_block: (a: number, b: number, c: number, d: number) => number;
    readonly extractorkernel_set_fec_redundancy: (a: number, b: number) => void;
    readonly extractorkernel_set_mode: (a: number, b: number) => void;
    readonly __wbindgen_export: (a: number) => void;
    readonly __wbindgen_export2: (a: number, b: number) => number;
    readonly __wbindgen_add_to_stack_pointer: (a: number) => number;
    readonly __wbindgen_export3: (a: number, b: number, c: number) => void;
    readonly __wbindgen_export4: (a: number, b: number, c: number, d: number) => number;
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
