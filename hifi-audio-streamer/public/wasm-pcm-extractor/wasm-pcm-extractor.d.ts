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
    process_block(in_l: Float32Array | number[], in_r: Float32Array | number[], out_l: Float32Array, out_r: Float32Array): number;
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
    get_target_buffer_ms(): number;
    /**
     * The louder of the two channels, in dBTP.
     *
     * Kept as the max for callers that want one number for a headroom warning. It is
     * **not** a per-channel reading, which is what [`Self::get_true_peak_l_db`] and
     * [`Self::get_true_peak_r_db`] are for — the worklet used to report this same
     * value as both `tpL` and `tpR`, so the right-channel meter was fiction on any
     * asymmetric material. Both channels were already tracked separately; only the
     * accessor was missing.
     */
    get_true_peak_db(): number;
    get_true_peak_l_db(): number;
    get_true_peak_r_db(): number;
    get_write_idx(): number;
    constructor(capacity: number);
    /**
     * Batch process capture samples sitting in ring_l/ring_r at [write_idx, write_idx + frames).
     * Applies true-peak limiter and advances write_idx in zero-GC Wasm linear memory.
     */
    process_batch_capture(frames: number, apply_limiter: boolean, apply_denoise: boolean): number;
    /**
     * Batch process playback samples into out_l/out_r using Lagrange or polyphase sinc interpolation.
     */
    process_batch_playback(out_l: Float32Array, out_r: Float32Array, frames: number, rate_ratio: number, use_sinc: boolean): number;
    /**
     * Proportional-Integral (PI) Clock Drift Recovery Loop
     */
    process_batch_playback_pll(out_l: Float32Array, out_r: Float32Array, frames: number, buffered_frames: number, target_headroom: number, base_rate_ratio: number, use_sinc: boolean): number;
    push_stereo(l: number, r: number): void;
    /**
     * Pushes a batch of interleaved [L0, R0, L1, R1, ...] float samples into the ring buffer
     * with a single pointer modulo update at the end.
     */
    push_stereo_interleaved_slice(interleaved: Float32Array | number[]): void;
    /**
     * Enable or disable the 4096-tap FIR room correction.
     */
    set_fir_enabled(enabled: boolean): void;
    /**
     * Loads 4096 custom FIR taps. Taps are automatically reversed internally for optimal SIMD dot product.
     */
    set_fir_taps(taps_l: Float32Array | number[], taps_r: Float32Array | number[]): void;
    set_read_idx(idx: number): void;
    set_target_buffer_ms(ms: number): void;
    set_write_idx(idx: number): void;
    target_buffer_ms: number;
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
    derive_shared_secret(peer_pub_bytes: Uint8Array | number[]): Uint8Array;
    get_public_key(): Uint8Array;
    constructor();
}

export class ExtractorKernel {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Stop sealing captured packets.
     */
    clear_crypto_key(): void;
    get_output_ptr(): number;
    get_ring_l_ptr(): number;
    get_ring_r_ptr(): number;
    /**
     * Whether captured packets are currently being sealed. Exposed so the UI can
     * show the real state instead of assuming a key took effect.
     */
    is_encrypted(): boolean;
    /**
     * Whether quantisation noise is currently being shaped.
     */
    is_noise_shaping(): boolean;
    constructor(capacity: number, sample_rate: number, mode_tag: number, ssrc: number);
    /**
     * Process a batch of captured frames, apply limiter/DC block/dither,
     * quantize, add FEC parity, and build the packet.
     * Returns the length of the written packet in bytes.
     */
    process_block(frames: number, apply_limiter: boolean, ptp_time: number): number;
    /**
     * The sequence number the *next* packet will carry.
     *
     * Returned as `f64` because the counter is 48-bit and JS numbers hold that
     * exactly, where a `u64` would force BigInt marshalling into a worklet hot
     * path.
     */
    sequence(): number;
    /**
     * Install the 32-byte room key, hex-encoded, so captured packets are sealed
     * with the same AEAD every other sender uses. Returns `false` for anything
     * that is not exactly 64 hex characters.
     *
     * CRYPTO-02: the AEAD key is not the room key but an HKDF output salted with
     * this sender's own SSRC, which every receiver re-derives from the header. A
     * sender has exactly one SSRC for its lifetime, so it derives once here rather
     * than caching per packet the way a receiver must.
     */
    set_crypto_key(hex_key: string): boolean;
    /**
     * S0-2: retained as a no-op so the JS caller does not have to change in
     * lockstep. XOR parity is gone from the wire; loss recovery is NACK/RTX.
     */
    set_fec_redundancy(_redundancy: number): void;
    set_mode(mode_tag: number): void;
    /**
     * Turn quantisation-noise shaping on or off. See `noise_shaping`.
     *
     * Switching resets the filter state: the feedback history is only meaningful
     * to a loop that is running, and resuming with a two-sample-old error term
     * would put a step into the noise floor.
     */
    set_noise_shaping(enabled: boolean): void;
}

/**
 * The monolithic Fat Kernel instance wrapping DSP, Crypto, and Jitter Buffer
 */
export class FatKernel {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Forget the installed key; subsequent packets are parsed as cleartext.
     */
    clear_crypto_key(): void;
    /**
     * Returns the number of samples currently available in the ring buffer for playback.
     * This is the primary metric used by the AudioWorklet PLL to measure buffer health.
     */
    get_buffered_samples(): number;
    /**
     * Frames of concealed audio produced since construction. Distinct from
     * [`Self::get_underruns`], which counts outages rather than their length — a
     * receiver with one long stall and one with a hundred short ones look identical
     * in the underrun count and nothing alike here.
     */
    get_concealed_frames(): number;
    get_dropped_packets(): number;
    get_out_of_order_packets(): number;
    get_output_l_ptr(): number;
    get_output_r_ptr(): number;
    get_read_idx(): number;
    /**
     * Packets that authenticated but had a sequence number already seen — a
     * duplicate from FEC or multipath, or a deliberate replay.
     */
    get_replayed_packets(): number;
    get_target_buffer_ms(): number;
    get_true_peak_db(): number;
    get_true_peak_l_db(): number;
    get_true_peak_r_db(): number;
    get_underruns(): number;
    constructor(capacity: number);
    /**
     * Receives a raw network UDP packet from JavaScript
     */
    push_packet(packet_data: Uint8Array | number[]): void;
    /**
     * Pulls ready audio frames out of the DLL tracker
     */
    read_audio_block(frames: number, smoothed_count: number, target_count: number, ratio: number, is_studio: boolean): number;
    /**
     * Install the 32-byte room key, hex-encoded. Returns `false` if the string
     * is not exactly 64 hex characters — the previous version walked the input
     * in pairs and *skipped* anything that failed to parse, so a typo'd or
     * truncated key produced a short key and a silent authentication failure on
     * every packet instead of an error the caller could see.
     *
     * CRYPTO-02: what is stored is the room key, not an AEAD key. The key that
     * actually opens a packet is derived from it and the sender's SSRC when the
     * packet arrives — see `hifi_core::packet::session_cipher`.
     */
    set_crypto_key(hex_key: string): boolean;
    set_fir_enabled(enabled: boolean): void;
    set_fir_taps(l: Float32Array | number[], r: Float32Array | number[]): void;
    set_read_idx(idx: number): void;
    /**
     * Tell the kernel the rate its output is being consumed at. Used for the
     * concealment hold/fade schedule only; it does **not** resample.
     */
    set_sample_rate(rate: number): void;
    set_target_buffer_ms(ms: number): void;
    dropped_packets: number;
    out_of_order_packets: number;
    received_packets: number;
    replayed_packets: number;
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

export function decrypt_master_key(shared_secret: Uint8Array | number[], ciphertext: Uint8Array | number[]): Uint8Array;

export function encrypt_master_key(shared_secret: Uint8Array | number[], master_key: Uint8Array | number[]): Uint8Array;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_asrcpllengine_free: (a: number, b: number) => void;
    readonly __wbg_dspkernel_free: (a: number, b: number) => void;
    readonly __wbg_ebur128loudnessmeter_free: (a: number, b: number) => void;
    readonly __wbg_ecdhkeypair_free: (a: number, b: number) => void;
    readonly __wbg_extractorkernel_free: (a: number, b: number) => void;
    readonly __wbg_fatkernel_free: (a: number, b: number) => void;
    readonly __wbg_get_asrcpllengine_in_rate: (a: number) => number;
    readonly __wbg_get_dspkernel_target_buffer_ms: (a: number) => number;
    readonly __wbg_get_fatkernel_dropped_packets: (a: number) => number;
    readonly __wbg_get_fatkernel_out_of_order_packets: (a: number) => number;
    readonly __wbg_get_fatkernel_received_packets: (a: number) => number;
    readonly __wbg_get_fatkernel_replayed_packets: (a: number) => number;
    readonly __wbg_get_fatkernel_underrun_count: (a: number) => number;
    readonly __wbg_get_stereosample_l: (a: number) => number;
    readonly __wbg_get_stereosample_r: (a: number) => number;
    readonly __wbg_hrtfbinauralengine_free: (a: number, b: number) => void;
    readonly __wbg_roomcorrectionfilter_free: (a: number, b: number) => void;
    readonly __wbg_set_asrcpllengine_in_rate: (a: number, b: number) => void;
    readonly __wbg_set_dspkernel_target_buffer_ms: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_dropped_packets: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_out_of_order_packets: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_received_packets: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_replayed_packets: (a: number, b: number) => void;
    readonly __wbg_set_fatkernel_underrun_count: (a: number, b: number) => void;
    readonly __wbg_set_stereosample_l: (a: number, b: number) => void;
    readonly __wbg_set_stereosample_r: (a: number, b: number) => void;
    readonly __wbg_spectraldenoiser_free: (a: number, b: number) => void;
    readonly __wbg_stereosample_free: (a: number, b: number) => void;
    readonly __wbg_wasmpacketpool_free: (a: number, b: number) => void;
    readonly asrcpllengine_get_current_ppm: (a: number) => number;
    readonly asrcpllengine_get_phase_increment: (a: number) => number;
    readonly asrcpllengine_new: (a: number) => number;
    readonly asrcpllengine_process_block: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: any, i: number, j: number, k: any) => number;
    readonly asrcpllengine_set_ppm_offset: (a: number, b: number) => void;
    readonly asrcpllengine_set_ratio: (a: number, b: number, c: number) => void;
    readonly decrypt_master_key: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly dspkernel_get_capacity: (a: number) => number;
    readonly dspkernel_get_limiter_gain_db: (a: number) => number;
    readonly dspkernel_get_read_idx: (a: number) => number;
    readonly dspkernel_get_ring_l_ptr: (a: number) => number;
    readonly dspkernel_get_ring_r_ptr: (a: number) => number;
    readonly dspkernel_get_target_buffer_ms: (a: number) => number;
    readonly dspkernel_get_true_peak_db: (a: number) => number;
    readonly dspkernel_get_true_peak_l_db: (a: number) => number;
    readonly dspkernel_get_true_peak_r_db: (a: number) => number;
    readonly dspkernel_get_write_idx: (a: number) => number;
    readonly dspkernel_new: (a: number) => number;
    readonly dspkernel_process_batch_capture: (a: number, b: number, c: number, d: number) => number;
    readonly dspkernel_process_batch_playback: (a: number, b: number, c: number, d: any, e: number, f: number, g: any, h: number, i: number, j: number) => number;
    readonly dspkernel_process_batch_playback_pll: (a: number, b: number, c: number, d: any, e: number, f: number, g: any, h: number, i: number, j: number, k: number, l: number) => number;
    readonly dspkernel_push_stereo: (a: number, b: number, c: number) => void;
    readonly dspkernel_push_stereo_interleaved_slice: (a: number, b: number, c: number) => void;
    readonly dspkernel_set_fir_enabled: (a: number, b: number) => void;
    readonly dspkernel_set_fir_taps: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly dspkernel_set_read_idx: (a: number, b: number) => void;
    readonly dspkernel_set_target_buffer_ms: (a: number, b: number) => void;
    readonly dspkernel_set_write_idx: (a: number, b: number) => void;
    readonly ebur128loudnessmeter_get_integrated_lufs: (a: number) => number;
    readonly ebur128loudnessmeter_get_phase_correlation: (a: number) => number;
    readonly ebur128loudnessmeter_get_short_term_lufs: (a: number) => number;
    readonly ebur128loudnessmeter_new: () => number;
    readonly ebur128loudnessmeter_process_sample: (a: number, b: number, c: number) => void;
    readonly ecdhkeypair_derive_shared_secret: (a: number, b: number, c: number, d: number) => void;
    readonly ecdhkeypair_get_public_key: (a: number, b: number) => void;
    readonly ecdhkeypair_new: () => number;
    readonly encrypt_master_key: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly extractorkernel_clear_crypto_key: (a: number) => void;
    readonly extractorkernel_get_output_ptr: (a: number) => number;
    readonly extractorkernel_get_ring_l_ptr: (a: number) => number;
    readonly extractorkernel_get_ring_r_ptr: (a: number) => number;
    readonly extractorkernel_is_encrypted: (a: number) => number;
    readonly extractorkernel_is_noise_shaping: (a: number) => number;
    readonly extractorkernel_new: (a: number, b: number, c: number, d: number) => number;
    readonly extractorkernel_process_block: (a: number, b: number, c: number, d: number) => number;
    readonly extractorkernel_sequence: (a: number) => number;
    readonly extractorkernel_set_crypto_key: (a: number, b: number, c: number) => number;
    readonly extractorkernel_set_fec_redundancy: (a: number, b: number) => void;
    readonly extractorkernel_set_mode: (a: number, b: number) => void;
    readonly extractorkernel_set_noise_shaping: (a: number, b: number) => void;
    readonly fatkernel_clear_crypto_key: (a: number) => void;
    readonly fatkernel_get_buffered_samples: (a: number) => number;
    readonly fatkernel_get_concealed_frames: (a: number) => number;
    readonly fatkernel_get_dropped_packets: (a: number) => number;
    readonly fatkernel_get_out_of_order_packets: (a: number) => number;
    readonly fatkernel_get_output_l_ptr: (a: number) => number;
    readonly fatkernel_get_output_r_ptr: (a: number) => number;
    readonly fatkernel_get_read_idx: (a: number) => number;
    readonly fatkernel_get_replayed_packets: (a: number) => number;
    readonly fatkernel_get_target_buffer_ms: (a: number) => number;
    readonly fatkernel_get_true_peak_db: (a: number) => number;
    readonly fatkernel_get_true_peak_l_db: (a: number) => number;
    readonly fatkernel_get_true_peak_r_db: (a: number) => number;
    readonly fatkernel_get_underruns: (a: number) => number;
    readonly fatkernel_new: (a: number) => number;
    readonly fatkernel_push_packet: (a: number, b: number, c: number) => void;
    readonly fatkernel_read_audio_block: (a: number, b: number, c: number, d: number, e: number, f: number) => number;
    readonly fatkernel_set_crypto_key: (a: number, b: number, c: number) => number;
    readonly fatkernel_set_fir_enabled: (a: number, b: number) => void;
    readonly fatkernel_set_fir_taps: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly fatkernel_set_read_idx: (a: number, b: number) => void;
    readonly fatkernel_set_sample_rate: (a: number, b: number) => void;
    readonly fatkernel_set_target_buffer_ms: (a: number, b: number) => void;
    readonly hrtfbinauralengine_new: () => number;
    readonly hrtfbinauralengine_process_binaural: (a: number, b: number, c: number) => number;
    readonly hrtfbinauralengine_set_spatial_width: (a: number, b: number) => void;
    readonly roomcorrectionfilter_new: () => number;
    readonly roomcorrectionfilter_process_calibration: (a: number, b: number, c: number) => number;
    readonly roomcorrectionfilter_set_band_coeffs: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly roomcorrectionfilter_set_enabled: (a: number, b: number) => void;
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
    readonly __wbindgen_export: (a: number) => void;
    readonly __wbindgen_export2: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_export3: (a: number, b: number) => number;
    readonly __wbindgen_export4: (a: number, b: number, c: number) => void;
    readonly __wbindgen_add_to_stack_pointer: (a: number) => number;
    readonly __wbindgen_export5: (a: number) => void;
    readonly __wbindgen_export6: (a: number, b: number, c: number, d: number) => number;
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
