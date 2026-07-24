/* @ts-self-types="./dsp-kernel.d.ts" */

/**
 * Continuous Asynchronous Sample Rate Conversion (ASRC) Engine.
 */
export class AsrcPllEngine {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        AsrcPllEngineFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_asrcpllengine_free(ptr, 0);
    }
    /**
     * Get current active PPM drift compensation offset.
     * @returns {number}
     */
    get_current_ppm() {
        // FIX(Bug 14): Guard all public methods against use-after-free (ptr === 0).
        if (this.__wbg_ptr === 0) throw new Error('AsrcPllEngine has been freed');
        const ret = wasm.asrcpllengine_get_current_ppm(this.__wbg_ptr);
        return ret;
    }
    /**
     * Get current fractional phase increment (`1.0 + ppm * 1e-6`).
     * @returns {number}
     */
    get_phase_increment() {
        if (this.__wbg_ptr === 0) throw new Error('AsrcPllEngine has been freed');
        const ret = wasm.asrcpllengine_get_phase_increment(this.__wbg_ptr);
        return ret;
    }
    /**
     * @param {number} sample_rate
     */
    constructor(sample_rate) {
        const ret = wasm.asrcpllengine_new(sample_rate);
        this.__wbg_ptr = ret;
        AsrcPllEngineFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Process input stereo sample block (`in_l`, `in_r`) and write continuous resampled
     * output into (`out_l`, `out_r`). Returns number of output samples generated.
     * @param {Float32Array} in_l
     * @param {Float32Array} in_r
     * @param {Float32Array} out_l
     * @param {Float32Array} out_r
     * @returns {number}
     */
    process_block(in_l, in_r, out_l, out_r) {
        if (this.__wbg_ptr === 0) throw new Error('AsrcPllEngine has been freed');
        const ptr0 = passArrayF32ToWasm0(in_l, wasm.__wbindgen_malloc);
        const len0 = in_l.length;
        const ptr1 = passArrayF32ToWasm0(in_r, wasm.__wbindgen_malloc);
        const len1 = in_r.length;
        // FIX(Bug 4): out_l/out_r are pure outputs — allocate Wasm memory only, do NOT copy
        // JS content in.  The previous passArrayF32ToWasm0 call wasted O(frames) copies and
        // contributed to the input-slice leak (Bug 3).
        const len2 = out_l.length;
        const ptr2 = (wasm.__wbindgen_malloc(len2 * 4, 4)) >>> 0;
        const len3 = out_r.length;
        const ptr3 = (wasm.__wbindgen_malloc(len3 * 4, 4)) >>> 0;
        const ret = wasm.asrcpllengine_process_block(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3);
        // FIX(Bug 3): Free input slices — Wasm borrows &[f32] by reference and does NOT own them.
        // Omitting these calls leaks `len * 4` bytes of Wasm heap per call.
        wasm.__wbindgen_free(ptr0, len0 * 4, 4);
        wasm.__wbindgen_free(ptr1, len1 * 4, 4);
        const count = ret >>> 0;
        // Acquire a fresh typed-array view in case any of the malloc calls above triggered
        // memory.grow, which detaches the previously cached ArrayBuffer.
        const mem = getFloat32ArrayMemory0();
        out_l.set(mem.subarray(ptr2 / 4, ptr2 / 4 + count));
        out_r.set(mem.subarray(ptr3 / 4, ptr3 / 4 + count));
        // Free output buffers now that we've copied the results back to JS.
        wasm.__wbindgen_free(ptr2, len2 * 4, 4);
        wasm.__wbindgen_free(ptr3, len3 * 4, 4);
        return count;
    }
    /**
     * Set continuous PPM drift compensation offset (e.g., `+150.0` or `-150.0` PPM).
     * @param {number} ppm
     */
    set_ppm_offset(ppm) {
        if (this.__wbg_ptr === 0) throw new Error('AsrcPllEngine has been freed');
        wasm.asrcpllengine_set_ppm_offset(this.__wbg_ptr, ppm);
    }
}
if (Symbol.dispose) AsrcPllEngine.prototype[Symbol.dispose] = AsrcPllEngine.prototype.free;

export class AudioCrypto {
    static __wrap(ptr) {
        const obj = Object.create(AudioCrypto.prototype);
        obj.__wbg_ptr = ptr;
        AudioCryptoFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        AudioCryptoFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_audiocrypto_free(ptr, 0);
    }
    /**
     * Decrypt one frame produced by `encrypt_frame`. Returns None if the packet is too short,
     * fails authentication (tampered/wrong key), or is a replay/out-of-order counter.
     * @param {Uint8Array} packet
     * @returns {Uint8Array | undefined}
     */
    decrypt_frame(packet) {
        if (this.__wbg_ptr === 0) throw new Error('AudioCrypto has been freed');
        const ptr0 = passArray8ToWasm0(packet, wasm.__wbindgen_malloc);
        const len0 = packet.length;
        const ret = wasm.audiocrypto_decrypt_frame(this.__wbg_ptr, ptr0, len0);
        // FIX(Bug 3): Free the borrowed input slice after Wasm returns.
        wasm.__wbindgen_free(ptr0, len0 * 1, 1);
        let v2;
        if (ret[0] !== 0) {
            v2 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v2;
    }
    /**
     * Encrypt one frame. Output layout: `counter_le64 (8 bytes) || ciphertext+tag`.
     * The 8-byte counter prefix is authenticated as associated data so it cannot be
     * tampered with in transit. Returns None only on the (practically impossible) AEAD error.
     * @param {Uint8Array} plaintext
     * @returns {Uint8Array | undefined}
     */
    encrypt_frame(plaintext) {
        if (this.__wbg_ptr === 0) throw new Error('AudioCrypto has been freed');
        const ptr0 = passArray8ToWasm0(plaintext, wasm.__wbindgen_malloc);
        const len0 = plaintext.length;
        const ret = wasm.audiocrypto_encrypt_frame(this.__wbg_ptr, ptr0, len0);
        // FIX(Bug 3): Free the borrowed input slice after Wasm returns.
        wasm.__wbindgen_free(ptr0, len0 * 1, 1);
        let v2;
        if (ret[0] !== 0) {
            v2 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v2;
    }
    /**
     * Construct from a 32-byte (256-bit) room key. Returns None if the key is the wrong length.
     * (A static builder rather than a `constructor`, because wasm-bindgen constructors cannot
     * return `Option`.)
     * @param {Uint8Array} key_bytes
     * @returns {AudioCrypto | undefined}
     */
    static from_key(key_bytes) {
        const ptr0 = passArray8ToWasm0(key_bytes, wasm.__wbindgen_malloc);
        const len0 = key_bytes.length;
        const ret = wasm.audiocrypto_from_key(ptr0, len0);
        // FIX(Bug 3): Free the borrowed input slice after Wasm returns.
        wasm.__wbindgen_free(ptr0, len0 * 1, 1);
        return ret === 0 ? undefined : AudioCrypto.__wrap(ret);
    }
}
if (Symbol.dispose) AudioCrypto.prototype[Symbol.dispose] = AudioCrypto.prototype.free;

/**
 * Core DSP Kernel structure managing linear memory ring buffers and multi-mode interpolation engine.
 */
export class DspKernel {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        DspKernelFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_dspkernel_free(ptr, 0);
    }
    /**
     * @returns {number}
     */
    get_dynamic_headroom_ms() {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_get_dynamic_headroom_ms(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_limiter_gain_db() {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_get_limiter_gain_db(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_read_idx() {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_get_read_idx(this.__wbg_ptr);
        // FIX(Bug 10): Apply >>> 0 to treat Wasm i32 as unsigned, consistent with get_write_idx.
        // Without this, ring indices > 2^31 return negative values, breaking arithmetic like
        // (write_idx - read_idx) that assumes both are non-negative.
        return ret >>> 0;
    }
    /**
     * Returns raw memory pointer for Left ring buffer (zero-copy transfer from JS AudioWorklet).
     * @returns {number}
     */
    get_ring_l_ptr() {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_get_ring_l_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Returns raw memory pointer for Right ring buffer (zero-copy transfer from JS AudioWorklet).
     * @returns {number}
     */
    get_ring_r_ptr() {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_get_ring_r_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get_sigma_rtt_ms() {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_get_sigma_rtt_ms(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_true_peak_db() {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_get_true_peak_db(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_write_idx() {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_get_write_idx(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @param {number} capacity
     */
    constructor(capacity) {
        const ret = wasm.dspkernel_new(capacity);
        this.__wbg_ptr = ret;
        DspKernelFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Batch process capture samples sitting in ring_l/ring_r at [write_idx, write_idx + frames).
     * Applies true-peak limiter and advances write_idx in zero-GC Wasm linear memory.
     * @param {number} frames
     * @param {boolean} apply_limiter
     * @returns {number}
     */
    process_batch_capture(frames, apply_limiter) {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_process_batch_capture(this.__wbg_ptr, frames, apply_limiter);
        return ret;
    }
    /**
     * Batch process playback samples into out_l/out_r using Lagrange or polyphase sinc interpolation.
     * @param {Float32Array} out_l
     * @param {Float32Array} out_r
     * @param {number} frames
     * @param {number} rate_ratio
     * @param {boolean} use_sinc
     * @returns {number}
     */
    process_batch_playback(out_l, out_r, frames, rate_ratio, use_sinc) {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        // FIX(Bug 4): Allocate output buffers without copying JS content — Wasm overwrites them.
        const len0 = out_l.length;
        const ptr0 = (wasm.__wbindgen_malloc(len0 * 4, 4)) >>> 0;
        const len1 = out_r.length;
        const ptr1 = (wasm.__wbindgen_malloc(len1 * 4, 4)) >>> 0;
        const ret = wasm.dspkernel_process_batch_playback(this.__wbg_ptr, ptr0, len0, ptr1, len1, frames, rate_ratio, use_sinc);
        // FIX(Bug 2): Apply >>> 0 so a Wasm error sentinel (-1 as i32) doesn't produce a huge
        // negative index in subarray(), which would silently return an empty view and zero out
        // the output buffers with no exception.
        const count = ret >>> 0;
        const mem = getFloat32ArrayMemory0();
        out_l.set(mem.subarray(ptr0 / 4, ptr0 / 4 + count));
        out_r.set(mem.subarray(ptr1 / 4, ptr1 / 4 + count));
        // FIX(Bug 3): Free output buffers after copying results back to JS.
        wasm.__wbindgen_free(ptr0, len0 * 4, 4);
        wasm.__wbindgen_free(ptr1, len1 * 4, 4);
        return count;
    }
    /**
     * Enable or disable the 4096-tap FIR room correction.
     * @param {boolean} enabled
     */
    set_fir_enabled(enabled) {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        wasm.dspkernel_set_fir_enabled(this.__wbg_ptr, enabled);
    }
    /**
     * Loads 4096 custom FIR taps. Taps are automatically reversed internally for optimal SIMD dot product.
     * @param {Float32Array} taps_l
     * @param {Float32Array} taps_r
     */
    set_fir_taps(taps_l, taps_r) {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ptr0 = passArrayF32ToWasm0(taps_l, wasm.__wbindgen_malloc);
        const len0 = taps_l.length;
        const ptr1 = passArrayF32ToWasm0(taps_r, wasm.__wbindgen_malloc);
        const len1 = taps_r.length;
        wasm.dspkernel_set_fir_taps(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        // FIX(Bug 3): Free borrowed input slices.
        wasm.__wbindgen_free(ptr0, len0 * 4, 4);
        wasm.__wbindgen_free(ptr1, len1 * 4, 4);
    }
    /**
     * @param {number} idx
     */
    set_read_idx(idx) {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        wasm.dspkernel_set_read_idx(this.__wbg_ptr, idx);
    }
    /**
     * @param {number} idx
     */
    set_write_idx(idx) {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        wasm.dspkernel_set_write_idx(this.__wbg_ptr, idx);
    }
    /**
     * Kalman Filter / Delay-Locked Loop (DLL) adaptive jitter tracking inside Wasm.
     * @param {number} jitter_error_ms
     * @param {number} base_block_ms
     * @returns {number}
     */
    update_kalman_dll(jitter_error_ms, base_block_ms) {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ret = wasm.dspkernel_update_kalman_dll(this.__wbg_ptr, jitter_error_ms, base_block_ms);
        return ret;
    }
    /**
     * @param {Uint8Array} primary
     * @param {Uint8Array} parity
     * @param {Uint8Array} out
     * @returns {number}
     */
    xor_recover_batch(primary, parity, out) {
        if (this.__wbg_ptr === 0) throw new Error('DspKernel has been freed');
        const ptr0 = passArray8ToWasm0(primary, wasm.__wbindgen_malloc);
        const len0 = primary.length;
        const ptr1 = passArray8ToWasm0(parity, wasm.__wbindgen_malloc);
        const len1 = parity.length;
        // FIX(Bug 5): `out` is a pure output buffer — allocate only, do NOT copy JS content in.
        const len2 = out.length;
        const ptr2 = (wasm.__wbindgen_malloc(len2 * 1, 1)) >>> 0;
        const ret = wasm.dspkernel_xor_recover_batch(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2);
        // FIX(Bug 3): Free borrowed input slices immediately after the call.
        wasm.__wbindgen_free(ptr0, len0 * 1, 1);
        wasm.__wbindgen_free(ptr1, len1 * 1, 1);
        const count = ret >>> 0;
        out.set(getUint8ArrayMemory0().subarray(ptr2, ptr2 + count));
        // FIX(Bug 3): Free output buffer after copying results back to JS.
        wasm.__wbindgen_free(ptr2, len2 * 1, 1);
        return count;
    }
}
if (Symbol.dispose) DspKernel.prototype[Symbol.dispose] = DspKernel.prototype.free;

/**
 * Background Worker Orchestrator structure managing offscreen worker state and ring pointers.
 */
export class DspWorkerOrchestrator {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        DspWorkerOrchestratorFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_dspworkerorchestrator_free(ptr, 0);
    }
    /**
     * Get count of packets recovered via SIMD XOR parity inside the offscreen worker.
     * @returns {bigint}
     */
    get_fec_recovered_count() {
        if (this.__wbg_ptr === 0) throw new Error('DspWorkerOrchestrator has been freed');
        const ret = wasm.dspworkerorchestrator_get_fec_recovered_count(this.__wbg_ptr);
        return BigInt.asUintN(64, ret);
    }
    /**
     * Get total count of packets processed by the offscreen worker.
     * @returns {bigint}
     */
    get_processed_count() {
        if (this.__wbg_ptr === 0) throw new Error('DspWorkerOrchestrator has been freed');
        const ret = wasm.dspworkerorchestrator_get_processed_count(this.__wbg_ptr);
        return BigInt.asUintN(64, ret);
    }
    /**
     * @param {number} audio_ring_cap
     */
    constructor(audio_ring_cap) {
        const ret = wasm.dspworkerorchestrator_new(audio_ring_cap);
        this.__wbg_ptr = ret;
        DspWorkerOrchestratorFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Set 6-band room acoustic calibration biquad coefficients for background processing.
     * @param {boolean} enabled
     * @param {Float32Array} coeffs
     */
    set_room_correction(enabled, coeffs) {
        if (this.__wbg_ptr === 0) throw new Error('DspWorkerOrchestrator has been freed');
        const ptr0 = passArrayF32ToWasm0(coeffs, wasm.__wbindgen_malloc);
        const len0 = coeffs.length;
        wasm.dspworkerorchestrator_set_room_correction(this.__wbg_ptr, enabled, ptr0, len0);
        // FIX(Bug 3): Free borrowed input slice.
        wasm.__wbindgen_free(ptr0, len0 * 4, 4);
    }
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
     * @param {Uint8Array} packet_data
     * @param {number} ring_header_ptr
     * @param {number} ring_payload_ptr
     * @param {number} ring_payload_cap_samples
     * @returns {number}
     */
    worker_decode_and_push(packet_data, ring_header_ptr, ring_payload_ptr, ring_payload_cap_samples) {
        if (this.__wbg_ptr === 0) throw new Error('DspWorkerOrchestrator has been freed');
        const ptr0 = passArray8ToWasm0(packet_data, wasm.__wbindgen_malloc);
        const len0 = packet_data.length;
        const ret = wasm.dspworkerorchestrator_worker_decode_and_push(this.__wbg_ptr, ptr0, len0, ring_header_ptr, ring_payload_ptr, ring_payload_cap_samples);
        // FIX(Bug 3): Free borrowed input slice.
        wasm.__wbindgen_free(ptr0, len0 * 1, 1);
        return ret >>> 0;
    }
}
if (Symbol.dispose) DspWorkerOrchestrator.prototype[Symbol.dispose] = DspWorkerOrchestrator.prototype.free;

/**
 * ITU-R BS.1770-4 / EBU R128 Loudness & Phase Correlation Metering Kernel.
 */
export class EbuR128LoudnessMeter {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        EbuR128LoudnessMeterFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_ebur128loudnessmeter_free(ptr, 0);
    }
    /**
     * @returns {number}
     */
    get_integrated_lufs() {
        if (this.__wbg_ptr === 0) throw new Error('EbuR128LoudnessMeter has been freed');
        const ret = wasm.ebur128loudnessmeter_get_integrated_lufs(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_phase_correlation() {
        if (this.__wbg_ptr === 0) throw new Error('EbuR128LoudnessMeter has been freed');
        const ret = wasm.ebur128loudnessmeter_get_phase_correlation(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_short_term_lufs() {
        if (this.__wbg_ptr === 0) throw new Error('EbuR128LoudnessMeter has been freed');
        const ret = wasm.ebur128loudnessmeter_get_short_term_lufs(this.__wbg_ptr);
        return ret;
    }
    constructor() {
        const ret = wasm.ebur128loudnessmeter_new();
        this.__wbg_ptr = ret;
        EbuR128LoudnessMeterFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Process a stereo sample through ITU-R BS.1770 K-weighting filters and update energy/phase correlation.
     * @param {number} l
     * @param {number} r
     */
    process_sample(l, r) {
        if (this.__wbg_ptr === 0) throw new Error('EbuR128LoudnessMeter has been freed');
        wasm.ebur128loudnessmeter_process_sample(this.__wbg_ptr, l, r);
    }
}
if (Symbol.dispose) EbuR128LoudnessMeter.prototype[Symbol.dispose] = EbuR128LoudnessMeter.prototype.free;

/**
 * 3D Binaural HRTF Spatializer using KEMAR/MIT impulse response convolution crossfeed.
 */
export class HrtfBinauralEngine {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        HrtfBinauralEngineFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_hrtfbinauralengine_free(ptr, 0);
    }
    constructor() {
        const ret = wasm.hrtfbinauralengine_new();
        this.__wbg_ptr = ret;
        HrtfBinauralEngineFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * @param {number} l
     * @param {number} r
     * @returns {{ l: number, r: number }}
     */
    process_binaural(l, r) {
        if (this.__wbg_ptr === 0) throw new Error('HrtfBinauralEngine has been freed');
        const ptr = wasm.hrtfbinauralengine_process_binaural(this.__wbg_ptr, l, r) >>> 0;
        // FIX(Bug 13): Avoid creating a full StereoSample JS wrapper for a value that is
        // immediately destroyed.  The original path did: Object.create() + FinalizationRegistry
        // .register() + two separate Wasm getter calls + .free() — a total of 5+ operations per
        // sample.  Instead, call the Wasm getters directly on the raw pointer and free inline.
        // This reduces overhead to 3 Wasm calls with no GC-registry churn at sample rate.
        const outL = wasm.__wbg_get_stereosample_l(ptr);
        const outR = wasm.__wbg_get_stereosample_r(ptr);
        wasm.__wbg_stereosample_free(ptr, 0);
        return { l: outL, r: outR };
    }
    /**
     * @param {number} width
     */
    set_spatial_width(width) {
        if (this.__wbg_ptr === 0) throw new Error('HrtfBinauralEngine has been freed');
        wasm.hrtfbinauralengine_set_spatial_width(this.__wbg_ptr, width);
    }
}
if (Symbol.dispose) HrtfBinauralEngine.prototype[Symbol.dispose] = HrtfBinauralEngine.prototype.free;

/**
 * 6-Band Cascaded Biquad Room Acoustic Calibration Filter applied during Sonar EQ compensation.
 */
export class RoomCorrectionFilter {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        RoomCorrectionFilterFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_roomcorrectionfilter_free(ptr, 0);
    }
    constructor() {
        const ret = wasm.roomcorrectionfilter_new();
        this.__wbg_ptr = ret;
        RoomCorrectionFilterFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * @param {number} l
     * @param {number} r
     * @returns {{ l: number, r: number }}
     */
    process_calibration(l, r) {
        if (this.__wbg_ptr === 0) throw new Error('RoomCorrectionFilter has been freed');
        const ptr = wasm.roomcorrectionfilter_process_calibration(this.__wbg_ptr, l, r) >>> 0;
        // FIX(Bug 13): Same optimization as HrtfBinauralEngine.process_binaural — avoid
        // StereoSample JS wrapper overhead on every sample.
        const outL = wasm.__wbg_get_stereosample_l(ptr);
        const outR = wasm.__wbg_get_stereosample_r(ptr);
        wasm.__wbg_stereosample_free(ptr, 0);
        return { l: outL, r: outR };
    }
    /**
     * Set biquad coefficients for a specific correction band index (0..5).
     * @param {number} band
     * @param {number} b0
     * @param {number} b1
     * @param {number} b2
     * @param {number} a1
     * @param {number} a2
     */
    set_band_coeffs(band, b0, b1, b2, a1, a2) {
        if (this.__wbg_ptr === 0) throw new Error('RoomCorrectionFilter has been freed');
        wasm.roomcorrectionfilter_set_band_coeffs(this.__wbg_ptr, band, b0, b1, b2, a1, a2);
    }
    /**
     * @param {boolean} enabled
     */
    set_enabled(enabled) {
        if (this.__wbg_ptr === 0) throw new Error('RoomCorrectionFilter has been freed');
        wasm.roomcorrectionfilter_set_enabled(this.__wbg_ptr, enabled);
    }
}
if (Symbol.dispose) RoomCorrectionFilter.prototype[Symbol.dispose] = RoomCorrectionFilter.prototype.free;

/**
 * Real-Time Adaptive Spectral & Noise-Gate Denoiser for Microphone Capture.
 */
export class SpectralDenoiser {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SpectralDenoiserFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_spectraldenoiser_free(ptr, 0);
    }
    constructor() {
        const ret = wasm.spectraldenoiser_new();
        this.__wbg_ptr = ret;
        SpectralDenoiserFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Process single sample per channel with soft knee downward expander + 1-pole HF smoothing below threshold.
     * @param {number} channel
     * @param {number} sample
     * @returns {number}
     */
    process_channel(channel, sample) {
        if (this.__wbg_ptr === 0) throw new Error('SpectralDenoiser has been freed');
        const ret = wasm.spectraldenoiser_process_channel(this.__wbg_ptr, channel, sample);
        return ret;
    }
    /**
     * @param {number} threshold
     */
    set_threshold(threshold) {
        if (this.__wbg_ptr === 0) throw new Error('SpectralDenoiser has been freed');
        wasm.spectraldenoiser_set_threshold(this.__wbg_ptr, threshold);
    }
}
if (Symbol.dispose) SpectralDenoiser.prototype[Symbol.dispose] = SpectralDenoiser.prototype.free;

/**
 * Stereo sample output struct for Wasm ABI compatibility.
 */
export class StereoSample {
    static __wrap(ptr) {
        const obj = Object.create(StereoSample.prototype);
        obj.__wbg_ptr = ptr;
        StereoSampleFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        StereoSampleFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_stereosample_free(ptr, 0);
    }
    /**
     * @returns {number}
     */
    get l() {
        if (this.__wbg_ptr === 0) throw new Error('StereoSample has been freed');
        const ret = wasm.__wbg_get_stereosample_l(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get r() {
        if (this.__wbg_ptr === 0) throw new Error('StereoSample has been freed');
        const ret = wasm.__wbg_get_stereosample_r(this.__wbg_ptr);
        return ret;
    }
    /**
     * @param {number} arg0
     */
    set l(arg0) {
        if (this.__wbg_ptr === 0) throw new Error('StereoSample has been freed');
        wasm.__wbg_set_stereosample_l(this.__wbg_ptr, arg0);
    }
    /**
     * @param {number} arg0
     */
    set r(arg0) {
        if (this.__wbg_ptr === 0) throw new Error('StereoSample has been freed');
        wasm.__wbg_set_stereosample_r(this.__wbg_ptr, arg0);
    }
    /**
     * @param {number} l
     * @param {number} r
     */
    constructor(l, r) {
        const ret = wasm.stereosample_new(l, r);
        this.__wbg_ptr = ret;
        StereoSampleFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
}
if (Symbol.dispose) StereoSample.prototype[Symbol.dispose] = StereoSample.prototype.free;

/**
 * Zero-GC Packet Pool struct holding linear memory slabs.
 */
export class WasmPacketPool {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        WasmPacketPoolFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_wasmpacketpool_free(ptr, 0);
    }
    /**
     * Allocate next sequential slot from the ring automatically.
     * Returns the Wasm linear memory pointer to the slot's 1,500-byte memory block.
     * FIX(Bug 11): Corrected docstring — this returns a single pointer (u32), not a (slot_id, ptr) tuple.
     * @returns {number}
     */
    acquire_next_slot() {
        if (this.__wbg_ptr === 0) throw new Error('WasmPacketPool has been freed');
        const ret = wasm.wasmpacketpool_acquire_next_slot(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Acquire next available circular slot and return pointer to its 1,500-byte memory block.
     * Returns 0 if slot is out of bounds (should never happen with modular arithmetic).
     * @param {number} slot_id
     * @returns {number}
     */
    acquire_slot(slot_id) {
        if (this.__wbg_ptr === 0) throw new Error('WasmPacketPool has been freed');
        const ret = wasm.wasmpacketpool_acquire_slot(this.__wbg_ptr, slot_id);
        return ret >>> 0;
    }
    /**
     * Get raw pointer to the base of the entire slab buffer in Wasm linear memory.
     * @returns {number}
     */
    get_pool_base_ptr() {
        if (this.__wbg_ptr === 0) throw new Error('WasmPacketPool has been freed');
        const ret = wasm.wasmpacketpool_get_pool_base_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Get fixed size of each slab in bytes (1,500).
     * @returns {number}
     */
    get_slab_size() {
        if (this.__wbg_ptr === 0) throw new Error('WasmPacketPool has been freed');
        const ret = wasm.wasmpacketpool_get_slab_size(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Get total number of slots in the pool (1,024).
     * @returns {number}
     */
    get_slot_count() {
        if (this.__wbg_ptr === 0) throw new Error('WasmPacketPool has been freed');
        const ret = wasm.wasmpacketpool_get_slot_count(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Check if a given slot index is currently marked active.
     * @param {number} slot_id
     * @returns {boolean}
     */
    is_slot_active(slot_id) {
        if (this.__wbg_ptr === 0) throw new Error('WasmPacketPool has been freed');
        const ret = wasm.wasmpacketpool_is_slot_active(this.__wbg_ptr, slot_id);
        return ret !== 0;
    }
    constructor() {
        const ret = wasm.wasmpacketpool_new();
        this.__wbg_ptr = ret;
        WasmPacketPoolFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Release previously acquired slot back to the zero-GC pool.
     * @param {number} slot_id
     */
    release_slot(slot_id) {
        if (this.__wbg_ptr === 0) throw new Error('WasmPacketPool has been freed');
        wasm.wasmpacketpool_release_slot(this.__wbg_ptr, slot_id);
    }
}
if (Symbol.dispose) WasmPacketPool.prototype[Symbol.dispose] = WasmPacketPool.prototype.free;

/**
 * SIMD XOR batch recovery function exposed directly to JavaScript / Wasm linear memory.
 * @param {Uint8Array} primary
 * @param {Uint8Array} parity
 * @param {Uint8Array} out
 * @returns {number}
 */
export function simd_xor_recover_batch(primary, parity, out) {
    const ptr0 = passArray8ToWasm0(primary, wasm.__wbindgen_malloc);
    const len0 = primary.length;
    const ptr1 = passArray8ToWasm0(parity, wasm.__wbindgen_malloc);
    const len1 = parity.length;
    // FIX(Bug 5): `out` is a pure output buffer — allocate only, do NOT copy JS content in.
    const len2 = out.length;
    const ptr2 = (wasm.__wbindgen_malloc(len2 * 1, 1)) >>> 0;
    const ret = wasm.simd_xor_recover_batch(ptr0, len0, ptr1, len1, ptr2, len2);
    // FIX(Bug 3): Free borrowed input slices immediately after the call.
    wasm.__wbindgen_free(ptr0, len0 * 1, 1);
    wasm.__wbindgen_free(ptr1, len1 * 1, 1);
    const count = ret >>> 0;
    out.set(getUint8ArrayMemory0().subarray(ptr2, ptr2 + count));
    // FIX(Bug 3): Free output buffer after copying results back to JS.
    wasm.__wbindgen_free(ptr2, len2 * 1, 1);
    return count;
}

function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg___wbindgen_copy_to_typed_array_4db0cbe2cc60dbee: function(arg0, arg1, arg2) {
            new Uint8Array(arg2.buffer, arg2.byteOffset, arg2.byteLength).set(getArrayU8FromWasm0(arg0, arg1));
        },
        __wbg___wbindgen_throw_344f42d3211c4765: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbindgen_init_externref_table: function() {
            const table = wasm.__wbindgen_externrefs;
            const offset = table.grow(4);
            // Slot 0 is the canonical wasm-bindgen null/undefined sentinel — always undefined.
            table.set(0, undefined);
            table.set(offset + 0, undefined);
            table.set(offset + 1, null);
            table.set(offset + 2, true);
            table.set(offset + 3, false);
        },
    };
    return {
        __proto__: null,
        "./dsp-kernel_bg.js": import0,
    };
}

const AsrcPllEngineFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_asrcpllengine_free(ptr, 1));
const AudioCryptoFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_audiocrypto_free(ptr, 1));
const DspKernelFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_dspkernel_free(ptr, 1));
const DspWorkerOrchestratorFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_dspworkerorchestrator_free(ptr, 1));
const EbuR128LoudnessMeterFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_ebur128loudnessmeter_free(ptr, 1));
const HrtfBinauralEngineFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_hrtfbinauralengine_free(ptr, 1));
const RoomCorrectionFilterFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_roomcorrectionfilter_free(ptr, 1));
const SpectralDenoiserFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_spectraldenoiser_free(ptr, 1));
const StereoSampleFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_stereosample_free(ptr, 1));
const WasmPacketPoolFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_wasmpacketpool_free(ptr, 1));

function getArrayU8FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    // FIX(Bug 12): Removed dead `ptr / 1` division (no-op). Use ptr directly.
    return getUint8ArrayMemory0().subarray(ptr, ptr + len);
}

let cachedFloat32ArrayMemory0 = null;
function getFloat32ArrayMemory0() {
    if (cachedFloat32ArrayMemory0 === null || cachedFloat32ArrayMemory0.byteLength === 0) {
        cachedFloat32ArrayMemory0 = new Float32Array(wasm.memory.buffer);
    }
    return cachedFloat32ArrayMemory0;
}

function getStringFromWasm0(ptr, len) {
    return decodeText(ptr >>> 0, len);
}

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function passArray8ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 1, 1) >>> 0;
    getUint8ArrayMemory0().set(arg, ptr / 1);
    return ptr;
}

function passArrayF32ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 4, 4) >>> 0;
    getFloat32ArrayMemory0().set(arg, ptr / 4);
    return ptr;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true });
// Warm up the decoder so it eagerly allocates its internal state before first use.
cachedTextDecoder.decode();
// FIX(Bug 6): Safari has a TextDecoder memory bug that accumulates retained memory proportional
// to cumulative decoded bytes. The original threshold (2,146,435,072 ≈ 2 GB) was unreachable in
// practice because this path only decodes short Wasm error strings, meaning the counter grew
// forever and the reset never fired.  Lowered to 100 MB so the workaround actually triggers if
// this path is ever exercised beyond trivial error reporting.
const MAX_SAFARI_DECODE_BYTES = 100_000_000;
let numBytesDecoded = 0;
function decodeText(ptr, len) {
    numBytesDecoded += len;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true });
        cachedTextDecoder.decode();
        numBytesDecoded = 0;
    }
    return cachedTextDecoder.decode(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedFloat32ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    wasm.__wbindgen_start();
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module.clone(), imports);
            } catch (e) {
                const validResponse = module.ok && expectedResponseType(module.type);

                if (validResponse && module.headers.get('Content-Type') !== 'application/wasm') {
                    console.warn("`WebAssembly.instantiateStreaming` failed because your server does not serve Wasm with `application/wasm` MIME type. Falling back to `WebAssembly.instantiate` which is slower. Original error:\n", e);

                } else { throw e; }
            }
        }

        const bytes = await module.arrayBuffer();
        return await WebAssembly.instantiate(bytes, imports);
    } else {
        const instance = await WebAssembly.instantiate(module, imports);

        if (instance instanceof WebAssembly.Instance) {
            return { instance, module };
        } else {
            return instance;
        }
    }

    function expectedResponseType(type) {
        switch (type) {
            case 'basic': case 'cors': case 'default': return true;
        }
        return false;
    }
}

function initSync(module) {
    if (wasm !== undefined) return wasm;


    if (module !== undefined) {
        if (Object.getPrototypeOf(module) === Object.prototype) {
            ({module} = module)
        } else {
            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')
        }
    }

    const imports = __wbg_get_imports();
    if (!(module instanceof WebAssembly.Module)) {
        module = new WebAssembly.Module(module);
    }
    const instance = new WebAssembly.Instance(module, imports);
    return __wbg_finalize_init(instance, module);
}

async function __wbg_init(module_or_path) {
    if (wasm !== undefined) return wasm;


    if (module_or_path !== undefined) {
        if (Object.getPrototypeOf(module_or_path) === Object.prototype) {
            ({module_or_path} = module_or_path)
        } else {
            console.warn('using deprecated parameters for the initialization function; pass a single object instead')
        }
    }

    if (module_or_path === undefined) {
        module_or_path = new URL('dsp-kernel_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const resolved = await module_or_path;
    // FIX(Bug 7): Check response.ok before handing to WebAssembly.instantiate.  Without this,
    // a 404 or 503 response surfaces as a cryptic "invalid magic number" WebAssembly compile
    // error with no URL information, making it very hard to diagnose missing .wasm files.
    if (resolved instanceof Response && !resolved.ok) {
        throw new Error(`Failed to fetch WebAssembly module: HTTP ${resolved.status} ${resolved.statusText} (${resolved.url})`);
    }
    const { instance, module } = await __wbg_load(resolved, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
