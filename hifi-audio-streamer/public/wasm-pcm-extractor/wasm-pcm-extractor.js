/* @ts-self-types="./wasm-pcm-extractor.d.ts" */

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
        const ret = wasm.asrcpllengine_get_current_ppm(this.__wbg_ptr);
        return ret;
    }
    /**
     * Get current fractional phase increment (`1.0 + ppm * 1e-6`).
     * @returns {number}
     */
    get_phase_increment() {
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
        const ptr0 = passArrayF32ToWasm0(in_l, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF32ToWasm0(in_r, wasm.__wbindgen_export2);
        const len1 = WASM_VECTOR_LEN;
        var ptr2 = passArrayF32ToWasm0(out_l, wasm.__wbindgen_export2);
        var len2 = WASM_VECTOR_LEN;
        var ptr3 = passArrayF32ToWasm0(out_r, wasm.__wbindgen_export2);
        var len3 = WASM_VECTOR_LEN;
        const ret = wasm.asrcpllengine_process_block(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, addHeapObject(out_l), ptr3, len3, addHeapObject(out_r));
        return ret >>> 0;
    }
    /**
     * Set continuous PPM drift compensation offset (e.g., `+150.0` or `-150.0` PPM).
     * @param {number} ppm
     */
    set_ppm_offset(ppm) {
        wasm.asrcpllengine_set_ppm_offset(this.__wbg_ptr, ppm);
    }
    /**
     * Set base resampling ratio (e.g., input 48000.0, output 44100.0)
     * @param {number} input_rate
     * @param {number} output_rate
     */
    set_ratio(input_rate, output_rate) {
        wasm.asrcpllengine_set_ratio(this.__wbg_ptr, input_rate, output_rate);
    }
    /**
     * @returns {number}
     */
    get in_rate() {
        const ret = wasm.__wbg_get_asrcpllengine_in_rate(this.__wbg_ptr);
        return ret;
    }
    /**
     * @param {number} arg0
     */
    set in_rate(arg0) {
        wasm.__wbg_set_asrcpllengine_in_rate(this.__wbg_ptr, arg0);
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
        try {
            const retptr = wasm.__wbindgen_add_to_stack_pointer(-16);
            const ptr0 = passArray8ToWasm0(packet, wasm.__wbindgen_export2);
            const len0 = WASM_VECTOR_LEN;
            wasm.audiocrypto_decrypt_frame(retptr, this.__wbg_ptr, ptr0, len0);
            var r0 = getDataViewMemory0().getInt32(retptr + 4 * 0, true);
            var r1 = getDataViewMemory0().getInt32(retptr + 4 * 1, true);
            let v2;
            if (r0 !== 0) {
                v2 = getArrayU8FromWasm0(r0, r1).slice();
                wasm.__wbindgen_export3(r0, r1 * 1, 1);
            }
            return v2;
        } finally {
            wasm.__wbindgen_add_to_stack_pointer(16);
        }
    }
    /**
     * Encrypt one frame. Output layout: `counter_le64 (8 bytes) || ciphertext+tag`.
     * The 8-byte counter prefix is authenticated as associated data so it cannot be
     * tampered with in transit. Returns None only on the (practically impossible) AEAD error.
     * @param {Uint8Array} plaintext
     * @returns {Uint8Array | undefined}
     */
    encrypt_frame(plaintext) {
        try {
            const retptr = wasm.__wbindgen_add_to_stack_pointer(-16);
            const ptr0 = passArray8ToWasm0(plaintext, wasm.__wbindgen_export2);
            const len0 = WASM_VECTOR_LEN;
            wasm.audiocrypto_encrypt_frame(retptr, this.__wbg_ptr, ptr0, len0);
            var r0 = getDataViewMemory0().getInt32(retptr + 4 * 0, true);
            var r1 = getDataViewMemory0().getInt32(retptr + 4 * 1, true);
            let v2;
            if (r0 !== 0) {
                v2 = getArrayU8FromWasm0(r0, r1).slice();
                wasm.__wbindgen_export3(r0, r1 * 1, 1);
            }
            return v2;
        } finally {
            wasm.__wbindgen_add_to_stack_pointer(16);
        }
    }
    /**
     * Construct from a 32-byte (256-bit) room key. Returns None if the key is the wrong length.
     * (A static builder rather than a `constructor`, because wasm-bindgen constructors cannot
     * return `Option`.)
     * @param {Uint8Array} key_bytes
     * @returns {AudioCrypto | undefined}
     */
    static from_key(key_bytes) {
        const ptr0 = passArray8ToWasm0(key_bytes, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.audiocrypto_from_key(ptr0, len0);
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
    get_capacity() {
        const ret = wasm.dspkernel_get_capacity(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get_limiter_gain_db() {
        const ret = wasm.dspkernel_get_limiter_gain_db(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_read_idx() {
        const ret = wasm.dspkernel_get_read_idx(this.__wbg_ptr);
        return ret;
    }
    /**
     * Returns raw memory pointer for Left ring buffer (zero-copy transfer from JS AudioWorklet).
     * @returns {number}
     */
    get_ring_l_ptr() {
        const ret = wasm.dspkernel_get_ring_l_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Returns raw memory pointer for Right ring buffer (zero-copy transfer from JS AudioWorklet).
     * @returns {number}
     */
    get_ring_r_ptr() {
        const ret = wasm.dspkernel_get_ring_r_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get_true_peak_db() {
        const ret = wasm.dspkernel_get_true_peak_db(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_write_idx() {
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
        var ptr0 = passArrayF32ToWasm0(out_l, wasm.__wbindgen_export2);
        var len0 = WASM_VECTOR_LEN;
        var ptr1 = passArrayF32ToWasm0(out_r, wasm.__wbindgen_export2);
        var len1 = WASM_VECTOR_LEN;
        const ret = wasm.dspkernel_process_batch_playback(this.__wbg_ptr, ptr0, len0, addHeapObject(out_l), ptr1, len1, addHeapObject(out_r), frames, rate_ratio, use_sinc);
        return ret;
    }
    /**
     * Proportional-Integral (PI) Clock Drift Recovery Loop
     * @param {Float32Array} out_l
     * @param {Float32Array} out_r
     * @param {number} frames
     * @param {number} buffered_frames
     * @param {number} target_headroom
     * @param {number} base_rate_ratio
     * @param {boolean} use_sinc
     * @returns {number}
     */
    process_batch_playback_pll(out_l, out_r, frames, buffered_frames, target_headroom, base_rate_ratio, use_sinc) {
        var ptr0 = passArrayF32ToWasm0(out_l, wasm.__wbindgen_export2);
        var len0 = WASM_VECTOR_LEN;
        var ptr1 = passArrayF32ToWasm0(out_r, wasm.__wbindgen_export2);
        var len1 = WASM_VECTOR_LEN;
        const ret = wasm.dspkernel_process_batch_playback_pll(this.__wbg_ptr, ptr0, len0, addHeapObject(out_l), ptr1, len1, addHeapObject(out_r), frames, buffered_frames, target_headroom, base_rate_ratio, use_sinc);
        return ret;
    }
    /**
     * Pre-computes the 4x true-peak oversampler: a Hann-windowed sinc low-pass prototype
     * (cutoff at the base-rate Nyquist) decomposed into `TP_PHASES` polyphase branches of
     * `TP_TAPS` coefficients. Phase 0 reproduces the input sample; phases 1..3 reconstruct the
     * three inter-sample points, so the true peak (ITU-R BS.1770-4) is max(|y|) over all phases.
     * @param {number} l
     * @param {number} r
     */
    push_stereo(l, r) {
        wasm.dspkernel_push_stereo(this.__wbg_ptr, l, r);
    }
    /**
     * Enable or disable the 4096-tap FIR room correction.
     * @param {boolean} enabled
     */
    set_fir_enabled(enabled) {
        wasm.dspkernel_set_fir_enabled(this.__wbg_ptr, enabled);
    }
    /**
     * Loads 4096 custom FIR taps. Taps are automatically reversed internally for optimal SIMD dot product.
     * @param {Float32Array} taps_l
     * @param {Float32Array} taps_r
     */
    set_fir_taps(taps_l, taps_r) {
        const ptr0 = passArrayF32ToWasm0(taps_l, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF32ToWasm0(taps_r, wasm.__wbindgen_export2);
        const len1 = WASM_VECTOR_LEN;
        wasm.dspkernel_set_fir_taps(this.__wbg_ptr, ptr0, len0, ptr1, len1);
    }
    /**
     * @param {number} idx
     */
    set_read_idx(idx) {
        wasm.dspkernel_set_read_idx(this.__wbg_ptr, idx);
    }
    /**
     * @param {number} idx
     */
    set_write_idx(idx) {
        wasm.dspkernel_set_write_idx(this.__wbg_ptr, idx);
    }
    /**
     * @param {Uint8Array} primary
     * @param {Uint8Array} parity
     * @param {Uint8Array} out
     * @returns {number}
     */
    xor_recover_batch(primary, parity, out) {
        const ptr0 = passArray8ToWasm0(primary, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArray8ToWasm0(parity, wasm.__wbindgen_export2);
        const len1 = WASM_VECTOR_LEN;
        var ptr2 = passArray8ToWasm0(out, wasm.__wbindgen_export2);
        var len2 = WASM_VECTOR_LEN;
        const ret = wasm.dspkernel_xor_recover_batch(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, addHeapObject(out));
        return ret >>> 0;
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
        const ret = wasm.dspworkerorchestrator_get_fec_recovered_count(this.__wbg_ptr);
        return BigInt.asUintN(64, ret);
    }
    /**
     * Get total count of packets processed by the offscreen worker.
     * @returns {bigint}
     */
    get_processed_count() {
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
        const ptr0 = passArrayF32ToWasm0(coeffs, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        wasm.dspworkerorchestrator_set_room_correction(this.__wbg_ptr, enabled, ptr0, len0);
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
        const ptr0 = passArray8ToWasm0(packet_data, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.dspworkerorchestrator_worker_decode_and_push(this.__wbg_ptr, ptr0, len0, ring_header_ptr, ring_payload_ptr, ring_payload_cap_samples);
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
        const ret = wasm.ebur128loudnessmeter_get_integrated_lufs(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_phase_correlation() {
        const ret = wasm.ebur128loudnessmeter_get_phase_correlation(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_short_term_lufs() {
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
        wasm.ebur128loudnessmeter_process_sample(this.__wbg_ptr, l, r);
    }
}
if (Symbol.dispose) EbuR128LoudnessMeter.prototype[Symbol.dispose] = EbuR128LoudnessMeter.prototype.free;

export class EcdhKeypair {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        EcdhKeypairFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_ecdhkeypair_free(ptr, 0);
    }
    /**
     * @param {Uint8Array} peer_pub_bytes
     * @returns {Uint8Array}
     */
    derive_shared_secret(peer_pub_bytes) {
        try {
            const ptr = this.__destroy_into_raw();
            const retptr = wasm.__wbindgen_add_to_stack_pointer(-16);
            const ptr0 = passArray8ToWasm0(peer_pub_bytes, wasm.__wbindgen_export2);
            const len0 = WASM_VECTOR_LEN;
            wasm.ecdhkeypair_derive_shared_secret(retptr, ptr, ptr0, len0);
            var r0 = getDataViewMemory0().getInt32(retptr + 4 * 0, true);
            var r1 = getDataViewMemory0().getInt32(retptr + 4 * 1, true);
            var r2 = getDataViewMemory0().getInt32(retptr + 4 * 2, true);
            var r3 = getDataViewMemory0().getInt32(retptr + 4 * 3, true);
            if (r3) {
                throw takeObject(r2);
            }
            var v2 = getArrayU8FromWasm0(r0, r1).slice();
            wasm.__wbindgen_export3(r0, r1 * 1, 1);
            return v2;
        } finally {
            wasm.__wbindgen_add_to_stack_pointer(16);
        }
    }
    /**
     * @returns {Uint8Array}
     */
    get_public_key() {
        try {
            const retptr = wasm.__wbindgen_add_to_stack_pointer(-16);
            wasm.ecdhkeypair_get_public_key(retptr, this.__wbg_ptr);
            var r0 = getDataViewMemory0().getInt32(retptr + 4 * 0, true);
            var r1 = getDataViewMemory0().getInt32(retptr + 4 * 1, true);
            var v1 = getArrayU8FromWasm0(r0, r1).slice();
            wasm.__wbindgen_export3(r0, r1 * 1, 1);
            return v1;
        } finally {
            wasm.__wbindgen_add_to_stack_pointer(16);
        }
    }
    constructor() {
        const ret = wasm.ecdhkeypair_new();
        this.__wbg_ptr = ret;
        EcdhKeypairFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
}
if (Symbol.dispose) EcdhKeypair.prototype[Symbol.dispose] = EcdhKeypair.prototype.free;

export class ExtractorKernel {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ExtractorKernelFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_extractorkernel_free(ptr, 0);
    }
    /**
     * @returns {number}
     */
    get_output_ptr() {
        const ret = wasm.extractorkernel_get_output_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get_ring_l_ptr() {
        const ret = wasm.extractorkernel_get_ring_l_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get_ring_r_ptr() {
        const ret = wasm.extractorkernel_get_ring_r_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @param {number} capacity
     * @param {number} sample_rate
     * @param {number} mode_tag
     */
    constructor(capacity, sample_rate, mode_tag) {
        const ret = wasm.extractorkernel_new(capacity, sample_rate, mode_tag);
        this.__wbg_ptr = ret;
        ExtractorKernelFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Process a batch of captured frames, apply limiter/DC block/dither,
     * quantize, add FEC parity, and build the packet.
     * Returns the length of the written packet in bytes.
     * @param {number} frames
     * @param {boolean} apply_limiter
     * @param {number} ptp_time
     * @returns {number}
     */
    process_block(frames, apply_limiter, ptp_time) {
        const ret = wasm.extractorkernel_process_block(this.__wbg_ptr, frames, apply_limiter, ptp_time);
        return ret >>> 0;
    }
    /**
     * @param {number} redundancy
     */
    set_fec_redundancy(redundancy) {
        wasm.extractorkernel_set_fec_redundancy(this.__wbg_ptr, redundancy);
    }
    /**
     * @param {number} mode_tag
     */
    set_mode(mode_tag) {
        wasm.extractorkernel_set_mode(this.__wbg_ptr, mode_tag);
    }
}
if (Symbol.dispose) ExtractorKernel.prototype[Symbol.dispose] = ExtractorKernel.prototype.free;

/**
 * The monolithic Fat Kernel instance wrapping DSP, Crypto, and Jitter Buffer
 */
export class FatKernel {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        FatKernelFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_fatkernel_free(ptr, 0);
    }
    /**
     * Returns the number of samples currently available in the ring buffer for playback.
     * This is the primary metric used by the AudioWorklet PLL to measure buffer health.
     * @returns {number}
     */
    get_buffered_samples() {
        const ret = wasm.fatkernel_get_buffered_samples(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_output_l_ptr() {
        const ret = wasm.fatkernel_get_output_l_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get_output_r_ptr() {
        const ret = wasm.fatkernel_get_output_r_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get_read_idx() {
        const ret = wasm.fatkernel_get_read_idx(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get_true_peak_db() {
        const ret = wasm.fatkernel_get_true_peak_db(this.__wbg_ptr);
        return ret;
    }
    /**
     * Returns the total number of audio underruns (buffer starvation events).
     * @returns {number}
     */
    get_underruns() {
        const ret = wasm.fatkernel_get_underruns(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @param {number} capacity
     */
    constructor(capacity) {
        const ret = wasm.fatkernel_new(capacity);
        this.__wbg_ptr = ret;
        FatKernelFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Receives a raw network UDP packet from JavaScript
     * @param {Uint8Array} packet_data
     */
    push_packet(packet_data) {
        const ptr0 = passArray8ToWasm0(packet_data, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        wasm.fatkernel_push_packet(this.__wbg_ptr, ptr0, len0);
    }
    /**
     * Pulls ready audio frames out of the DLL tracker
     * @param {number} frames
     * @param {number} smoothed_count
     * @param {number} target_count
     * @param {number} ratio
     * @param {boolean} is_studio
     * @returns {number}
     */
    read_audio_block(frames, smoothed_count, target_count, ratio, is_studio) {
        const ret = wasm.fatkernel_read_audio_block(this.__wbg_ptr, frames, smoothed_count, target_count, ratio, is_studio);
        return ret;
    }
    /**
     * @param {string} hex_key
     * @returns {boolean}
     */
    set_crypto_key(hex_key) {
        const ptr0 = passStringToWasm0(hex_key, wasm.__wbindgen_export2, wasm.__wbindgen_export4);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.fatkernel_set_crypto_key(this.__wbg_ptr, ptr0, len0);
        return ret !== 0;
    }
    /**
     * @param {boolean} enabled
     */
    set_fir_enabled(enabled) {
        wasm.fatkernel_set_fir_enabled(this.__wbg_ptr, enabled);
    }
    /**
     * @param {Float32Array} l
     * @param {Float32Array} r
     */
    set_fir_taps(l, r) {
        const ptr0 = passArrayF32ToWasm0(l, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF32ToWasm0(r, wasm.__wbindgen_export2);
        const len1 = WASM_VECTOR_LEN;
        wasm.fatkernel_set_fir_taps(this.__wbg_ptr, ptr0, len0, ptr1, len1);
    }
    /**
     * @param {number} idx
     */
    set_read_idx(idx) {
        wasm.fatkernel_set_read_idx(this.__wbg_ptr, idx);
    }
    /**
     * @returns {number}
     */
    get dropped_packets() {
        const ret = wasm.__wbg_get_fatkernel_dropped_packets(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get out_of_order_packets() {
        const ret = wasm.__wbg_get_fatkernel_out_of_order_packets(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get received_packets() {
        const ret = wasm.__wbg_get_fatkernel_received_packets(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get recovered_packets() {
        const ret = wasm.__wbg_get_fatkernel_recovered_packets(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @returns {number}
     */
    get underrun_count() {
        const ret = wasm.__wbg_get_fatkernel_underrun_count(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @param {number} arg0
     */
    set dropped_packets(arg0) {
        wasm.__wbg_set_fatkernel_dropped_packets(this.__wbg_ptr, arg0);
    }
    /**
     * @param {number} arg0
     */
    set out_of_order_packets(arg0) {
        wasm.__wbg_set_fatkernel_out_of_order_packets(this.__wbg_ptr, arg0);
    }
    /**
     * @param {number} arg0
     */
    set received_packets(arg0) {
        wasm.__wbg_set_fatkernel_received_packets(this.__wbg_ptr, arg0);
    }
    /**
     * @param {number} arg0
     */
    set recovered_packets(arg0) {
        wasm.__wbg_set_fatkernel_recovered_packets(this.__wbg_ptr, arg0);
    }
    /**
     * @param {number} arg0
     */
    set underrun_count(arg0) {
        wasm.__wbg_set_fatkernel_underrun_count(this.__wbg_ptr, arg0);
    }
}
if (Symbol.dispose) FatKernel.prototype[Symbol.dispose] = FatKernel.prototype.free;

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
     * @returns {StereoSample}
     */
    process_binaural(l, r) {
        const ret = wasm.hrtfbinauralengine_process_binaural(this.__wbg_ptr, l, r);
        return StereoSample.__wrap(ret);
    }
    /**
     * @param {number} width
     */
    set_spatial_width(width) {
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
     * @returns {StereoSample}
     */
    process_calibration(l, r) {
        const ret = wasm.roomcorrectionfilter_process_calibration(this.__wbg_ptr, l, r);
        return StereoSample.__wrap(ret);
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
        wasm.roomcorrectionfilter_set_band_coeffs(this.__wbg_ptr, band, b0, b1, b2, a1, a2);
    }
    /**
     * @param {boolean} enabled
     */
    set_enabled(enabled) {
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
        const ret = wasm.spectraldenoiser_process_channel(this.__wbg_ptr, channel, sample);
        return ret;
    }
    /**
     * @param {number} threshold
     */
    set_threshold(threshold) {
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
        const ret = wasm.__wbg_get_stereosample_l(this.__wbg_ptr);
        return ret;
    }
    /**
     * @returns {number}
     */
    get r() {
        const ret = wasm.__wbg_get_stereosample_r(this.__wbg_ptr);
        return ret;
    }
    /**
     * @param {number} arg0
     */
    set l(arg0) {
        wasm.__wbg_set_stereosample_l(this.__wbg_ptr, arg0);
    }
    /**
     * @param {number} arg0
     */
    set r(arg0) {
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
     * Allocate next sequential slot from the ring automatically. Returns `(slot_id, ptr)`.
     * @returns {number}
     */
    acquire_next_slot() {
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
        const ret = wasm.wasmpacketpool_acquire_slot(this.__wbg_ptr, slot_id);
        return ret >>> 0;
    }
    /**
     * Get raw pointer to the base of the entire slab buffer in Wasm linear memory.
     * @returns {number}
     */
    get_pool_base_ptr() {
        const ret = wasm.wasmpacketpool_get_pool_base_ptr(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Get fixed size of each slab in bytes (1,500).
     * @returns {number}
     */
    get_slab_size() {
        const ret = wasm.wasmpacketpool_get_slab_size(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Get total number of slots in the pool (1,024).
     * @returns {number}
     */
    get_slot_count() {
        const ret = wasm.wasmpacketpool_get_slot_count(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Check if a given slot index is currently marked active.
     * @param {number} slot_id
     * @returns {boolean}
     */
    is_slot_active(slot_id) {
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
        wasm.wasmpacketpool_release_slot(this.__wbg_ptr, slot_id);
    }
}
if (Symbol.dispose) WasmPacketPool.prototype[Symbol.dispose] = WasmPacketPool.prototype.free;

/**
 * **OPT-3: Batch 16-bit TPDF + 2nd-order E-weighted noise-shaped dithering**
 * Processes `frames` stereo pairs from `src_l` / `src_r` (f32),
 * writing interleaved signed 16-bit LE PCM into `dst` (u8).
 *
 * Returns the updated PRNG seed.
 * @param {number} frames
 * @param {number} src_l_ptr
 * @param {number} src_r_ptr
 * @param {number} dst_ptr
 * @param {number} seed_lo
 * @param {number} seed_hi
 * @returns {bigint}
 */
export function batch_dither_int16(frames, src_l_ptr, src_r_ptr, dst_ptr, seed_lo, seed_hi) {
    const ret = wasm.batch_dither_int16(frames, src_l_ptr, src_r_ptr, dst_ptr, seed_lo, seed_hi);
    return BigInt.asUintN(64, ret);
}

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
 * @param {number} frames
 * @param {number} src_l_ptr
 * @param {number} src_r_ptr
 * @param {number} dst_ptr
 * @param {number} seed_lo
 * @param {number} seed_hi
 * @returns {bigint}
 */
export function batch_dither_int24(frames, src_l_ptr, src_r_ptr, dst_ptr, seed_lo, seed_hi) {
    const ret = wasm.batch_dither_int24(frames, src_l_ptr, src_r_ptr, dst_ptr, seed_lo, seed_hi);
    return BigInt.asUintN(64, ret);
}

/**
 * @param {Uint8Array} shared_secret
 * @param {Uint8Array} ciphertext
 * @returns {Uint8Array}
 */
export function decrypt_master_key(shared_secret, ciphertext) {
    try {
        const retptr = wasm.__wbindgen_add_to_stack_pointer(-16);
        const ptr0 = passArray8ToWasm0(shared_secret, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArray8ToWasm0(ciphertext, wasm.__wbindgen_export2);
        const len1 = WASM_VECTOR_LEN;
        wasm.decrypt_master_key(retptr, ptr0, len0, ptr1, len1);
        var r0 = getDataViewMemory0().getInt32(retptr + 4 * 0, true);
        var r1 = getDataViewMemory0().getInt32(retptr + 4 * 1, true);
        var r2 = getDataViewMemory0().getInt32(retptr + 4 * 2, true);
        var r3 = getDataViewMemory0().getInt32(retptr + 4 * 3, true);
        if (r3) {
            throw takeObject(r2);
        }
        var v3 = getArrayU8FromWasm0(r0, r1).slice();
        wasm.__wbindgen_export3(r0, r1 * 1, 1);
        return v3;
    } finally {
        wasm.__wbindgen_add_to_stack_pointer(16);
    }
}

/**
 * @param {Uint8Array} shared_secret
 * @param {Uint8Array} master_key
 * @returns {Uint8Array}
 */
export function encrypt_master_key(shared_secret, master_key) {
    try {
        const retptr = wasm.__wbindgen_add_to_stack_pointer(-16);
        const ptr0 = passArray8ToWasm0(shared_secret, wasm.__wbindgen_export2);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArray8ToWasm0(master_key, wasm.__wbindgen_export2);
        const len1 = WASM_VECTOR_LEN;
        wasm.encrypt_master_key(retptr, ptr0, len0, ptr1, len1);
        var r0 = getDataViewMemory0().getInt32(retptr + 4 * 0, true);
        var r1 = getDataViewMemory0().getInt32(retptr + 4 * 1, true);
        var r2 = getDataViewMemory0().getInt32(retptr + 4 * 2, true);
        var r3 = getDataViewMemory0().getInt32(retptr + 4 * 3, true);
        if (r3) {
            throw takeObject(r2);
        }
        var v3 = getArrayU8FromWasm0(r0, r1).slice();
        wasm.__wbindgen_export3(r0, r1 * 1, 1);
        return v3;
    } finally {
        wasm.__wbindgen_add_to_stack_pointer(16);
    }
}

/**
 * SIMD XOR batch recovery function exposed directly to JavaScript / Wasm linear memory.
 * @param {Uint8Array} primary
 * @param {Uint8Array} parity
 * @param {Uint8Array} out
 * @returns {number}
 */
export function simd_xor_recover_batch(primary, parity, out) {
    const ptr0 = passArray8ToWasm0(primary, wasm.__wbindgen_export2);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArray8ToWasm0(parity, wasm.__wbindgen_export2);
    const len1 = WASM_VECTOR_LEN;
    var ptr2 = passArray8ToWasm0(out, wasm.__wbindgen_export2);
    var len2 = WASM_VECTOR_LEN;
    const ret = wasm.simd_xor_recover_batch(ptr0, len0, ptr1, len1, ptr2, len2, addHeapObject(out));
    return ret >>> 0;
}
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg___wbindgen_copy_to_typed_array_4db0cbe2cc60dbee: function(arg0, arg1, arg2) {
            new Uint8Array(getObject(arg2).buffer, getObject(arg2).byteOffset, getObject(arg2).byteLength).set(getArrayU8FromWasm0(arg0, arg1));
        },
        __wbg___wbindgen_is_function_1ff95bcc5517c252: function(arg0) {
            const ret = typeof(getObject(arg0)) === 'function';
            return ret;
        },
        __wbg___wbindgen_is_object_a27215656b807791: function(arg0) {
            const val = getObject(arg0);
            const ret = typeof(val) === 'object' && val !== null;
            return ret;
        },
        __wbg___wbindgen_is_string_ea5e6cc2e4141dfe: function(arg0) {
            const ret = typeof(getObject(arg0)) === 'string';
            return ret;
        },
        __wbg___wbindgen_is_undefined_c05833b95a3cf397: function(arg0) {
            const ret = getObject(arg0) === undefined;
            return ret;
        },
        __wbg___wbindgen_throw_344f42d3211c4765: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbg_call_a6e5c5dce5018821: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = getObject(arg0).call(getObject(arg1), getObject(arg2));
            return addHeapObject(ret);
        }, arguments); },
        __wbg_crypto_38df2bab126b63dc: function(arg0) {
            const ret = getObject(arg0).crypto;
            return addHeapObject(ret);
        },
        __wbg_getRandomValues_c44a50d8cfdaebeb: function() { return handleError(function (arg0, arg1) {
            getObject(arg0).getRandomValues(getObject(arg1));
        }, arguments); },
        __wbg_getRandomValues_cc7f052a444bb2ce: function() { return handleError(function (arg0, arg1) {
            globalThis.crypto.getRandomValues(getArrayU8FromWasm0(arg0, arg1));
        }, arguments); },
        __wbg_length_1f0964f4a5e2c6d8: function(arg0) {
            const ret = getObject(arg0).length;
            return ret;
        },
        __wbg_msCrypto_bd5a034af96bcba6: function(arg0) {
            const ret = getObject(arg0).msCrypto;
            return addHeapObject(ret);
        },
        __wbg_new_with_length_e6785c33c8e4cce8: function(arg0) {
            const ret = new Uint8Array(arg0 >>> 0);
            return addHeapObject(ret);
        },
        __wbg_node_84ea875411254db1: function(arg0) {
            const ret = getObject(arg0).node;
            return addHeapObject(ret);
        },
        __wbg_process_44c7a14e11e9f69e: function(arg0) {
            const ret = getObject(arg0).process;
            return addHeapObject(ret);
        },
        __wbg_prototypesetcall_4770620bbe4688a0: function(arg0, arg1, arg2) {
            Uint8Array.prototype.set.call(getArrayU8FromWasm0(arg0, arg1), getObject(arg2));
        },
        __wbg_randomFillSync_6c25eac9869eb53c: function() { return handleError(function (arg0, arg1) {
            getObject(arg0).randomFillSync(takeObject(arg1));
        }, arguments); },
        __wbg_require_b4edbdcf3e2a1ef0: function() { return handleError(function () {
            const ret = module.require;
            return addHeapObject(ret);
        }, arguments); },
        __wbg_static_accessor_GLOBAL_4ef717fb391d88b7: function() {
            const ret = typeof global === 'undefined' ? null : global;
            return isLikeNone(ret) ? 0 : addHeapObject(ret);
        },
        __wbg_static_accessor_GLOBAL_THIS_8d1badc68b5a74f4: function() {
            const ret = typeof globalThis === 'undefined' ? null : globalThis;
            return isLikeNone(ret) ? 0 : addHeapObject(ret);
        },
        __wbg_static_accessor_SELF_146583524fe1469b: function() {
            const ret = typeof self === 'undefined' ? null : self;
            return isLikeNone(ret) ? 0 : addHeapObject(ret);
        },
        __wbg_static_accessor_WINDOW_f2829a2234d7819e: function() {
            const ret = typeof window === 'undefined' ? null : window;
            return isLikeNone(ret) ? 0 : addHeapObject(ret);
        },
        __wbg_subarray_3ed232c8a6baee09: function(arg0, arg1, arg2) {
            const ret = getObject(arg0).subarray(arg1 >>> 0, arg2 >>> 0);
            return addHeapObject(ret);
        },
        __wbg_versions_276b2795b1c6a219: function(arg0) {
            const ret = getObject(arg0).versions;
            return addHeapObject(ret);
        },
        __wbindgen_cast_0000000000000001: function(arg0, arg1) {
            // Cast intrinsic for `Ref(Slice(U8)) -> NamedExternref("Uint8Array")`.
            const ret = getArrayU8FromWasm0(arg0, arg1);
            return addHeapObject(ret);
        },
        __wbindgen_cast_0000000000000002: function(arg0, arg1) {
            // Cast intrinsic for `Ref(String) -> Externref`.
            const ret = getStringFromWasm0(arg0, arg1);
            return addHeapObject(ret);
        },
        __wbindgen_object_clone_ref: function(arg0) {
            const ret = getObject(arg0);
            return addHeapObject(ret);
        },
        __wbindgen_object_drop_ref: function(arg0) {
            takeObject(arg0);
        },
    };
    return {
        __proto__: null,
        "./wasm-pcm-extractor_bg.js": import0,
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
const EcdhKeypairFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_ecdhkeypair_free(ptr, 1));
const ExtractorKernelFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_extractorkernel_free(ptr, 1));
const FatKernelFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_fatkernel_free(ptr, 1));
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

function addHeapObject(obj) {
    if (heap_next === heap.length) heap.push(heap.length + 1);
    const idx = heap_next;
    heap_next = heap[idx];

    heap[idx] = obj;
    return idx;
}

function dropObject(idx) {
    if (idx < 1028) return;
    heap[idx] = heap_next;
    heap_next = idx;
}

function getArrayU8FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint8ArrayMemory0().subarray(ptr / 1, ptr / 1 + len);
}

let cachedDataViewMemory0 = null;
function getDataViewMemory0() {
    if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || (cachedDataViewMemory0.buffer.detached === undefined && cachedDataViewMemory0.buffer !== wasm.memory.buffer)) {
        cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
    }
    return cachedDataViewMemory0;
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

function getObject(idx) { return heap[idx]; }

function handleError(f, args) {
    try {
        return f.apply(this, args);
    } catch (e) {
        wasm.__wbindgen_export(addHeapObject(e));
    }
}

let heap = new Array(1024).fill(undefined);
heap.push(undefined, null, true, false);

let heap_next = heap.length;

function isLikeNone(x) {
    return x === undefined || x === null;
}

function passArray8ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 1, 1) >>> 0;
    getUint8ArrayMemory0().set(arg, ptr / 1);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArrayF32ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 4, 4) >>> 0;
    getFloat32ArrayMemory0().set(arg, ptr / 4);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passStringToWasm0(arg, malloc, realloc) {
    if (realloc === undefined) {
        const buf = cachedTextEncoder.encode(arg);
        const ptr = malloc(buf.length, 1) >>> 0;
        getUint8ArrayMemory0().subarray(ptr, ptr + buf.length).set(buf);
        WASM_VECTOR_LEN = buf.length;
        return ptr;
    }

    let len = arg.length;
    let ptr = malloc(len, 1) >>> 0;

    const mem = getUint8ArrayMemory0();

    let offset = 0;

    for (; offset < len; offset++) {
        const code = arg.charCodeAt(offset);
        if (code > 0x7F) break;
        mem[ptr + offset] = code;
    }
    if (offset !== len) {
        if (offset !== 0) {
            arg = arg.slice(offset);
        }
        ptr = realloc(ptr, len, len = offset + arg.length * 3, 1) >>> 0;
        const view = getUint8ArrayMemory0().subarray(ptr + offset, ptr + len);
        const ret = cachedTextEncoder.encodeInto(arg, view);

        offset += ret.written;
        ptr = realloc(ptr, len, offset, 1) >>> 0;
    }

    WASM_VECTOR_LEN = offset;
    return ptr;
}

function takeObject(idx) {
    const ret = getObject(idx);
    dropObject(idx);
    return ret;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true });
cachedTextDecoder.decode();
const MAX_SAFARI_DECODE_BYTES = 2146435072;
let numBytesDecoded = 0;
function decodeText(ptr, len) {
    numBytesDecoded += len;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true });
        cachedTextDecoder.decode();
        numBytesDecoded = len;
    }
    return cachedTextDecoder.decode(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

const cachedTextEncoder = new TextEncoder();

if (!('encodeInto' in cachedTextEncoder)) {
    cachedTextEncoder.encodeInto = function (arg, view) {
        const buf = cachedTextEncoder.encode(arg);
        view.set(buf);
        return {
            read: arg.length,
            written: buf.length
        };
    };
}

let WASM_VECTOR_LEN = 0;

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedDataViewMemory0 = null;
    cachedFloat32ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module, imports);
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
        module_or_path = new URL('wasm-pcm-extractor_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
