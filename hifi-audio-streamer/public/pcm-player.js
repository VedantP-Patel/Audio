//#region src/audio-worklets/worklet-polyfills.ts
if (typeof TextDecoder === "undefined") globalThis.TextDecoder = class {
	decode(bytes) {
		if (!bytes) return "";
		let result = "", i = 0;
		const len = bytes.length;
		while (i < len) {
			let byte1 = bytes[i++];
			if (byte1 < 128) {
				result += String.fromCharCode(byte1);
				continue;
			}
			let byte2 = bytes[i++];
			if ((byte1 & 224) === 192) {
				result += String.fromCharCode((byte1 & 31) << 6 | byte2 & 63);
				continue;
			}
			let byte3 = bytes[i++];
			if ((byte1 & 240) === 224) {
				result += String.fromCharCode((byte1 & 15) << 12 | (byte2 & 63) << 6 | byte3 & 63);
				continue;
			}
			let byte4 = bytes[i++];
			let cp = (byte1 & 7) << 18 | (byte2 & 63) << 12 | (byte3 & 63) << 6 | byte4 & 63;
			cp -= 65536;
			result += String.fromCharCode(55296 + (cp >> 10), 56320 + (cp & 1023));
		}
		return result;
	}
};
if (typeof TextEncoder === "undefined") globalThis.TextEncoder = class {
	encode(str) {
		const bytes = [];
		for (let i = 0; i < str.length; i++) {
			let code = str.charCodeAt(i);
			if (code < 128) bytes.push(code);
			else if (code < 2048) bytes.push(192 | code >> 6, 128 | code & 63);
			else bytes.push(224 | code >> 12, 128 | code >> 6 & 63, 128 | code & 63);
		}
		return new Uint8Array(bytes);
	}
};
//#endregion
//#region src/dsp/dsp-kernel.js
/**
* Continuous Asynchronous Sample Rate Conversion (ASRC) Engine.
*/
var AsrcPllEngine = class {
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
		return wasm.asrcpllengine_get_current_ppm(this.__wbg_ptr);
	}
	/**
	* Get current fractional phase increment (`1.0 + ppm * 1e-6`).
	* @returns {number}
	*/
	get_phase_increment() {
		return wasm.asrcpllengine_get_phase_increment(this.__wbg_ptr);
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
		return wasm.asrcpllengine_process_block(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, addHeapObject(out_l), ptr3, len3, addHeapObject(out_r)) >>> 0;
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
		return wasm.__wbg_get_asrcpllengine_in_rate(this.__wbg_ptr);
	}
	/**
	* @param {number} arg0
	*/
	set in_rate(arg0) {
		wasm.__wbg_set_asrcpllengine_in_rate(this.__wbg_ptr, arg0);
	}
};
if (Symbol.dispose) AsrcPllEngine.prototype[Symbol.dispose] = AsrcPllEngine.prototype.free;
var AudioCrypto = class AudioCrypto {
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
			var r0 = getDataViewMemory0().getInt32(retptr + 0, true);
			var r1 = getDataViewMemory0().getInt32(retptr + 4, true);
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
			var r0 = getDataViewMemory0().getInt32(retptr + 0, true);
			var r1 = getDataViewMemory0().getInt32(retptr + 4, true);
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
		return ret === 0 ? void 0 : AudioCrypto.__wrap(ret);
	}
};
if (Symbol.dispose) AudioCrypto.prototype[Symbol.dispose] = AudioCrypto.prototype.free;
/**
* Core DSP Kernel structure managing linear memory ring buffers and multi-mode interpolation engine.
*/
var DspKernel = class {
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
		return wasm.dspkernel_get_capacity(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_limiter_gain_db() {
		return wasm.dspkernel_get_limiter_gain_db(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_read_idx() {
		return wasm.dspkernel_get_read_idx(this.__wbg_ptr);
	}
	/**
	* Returns raw memory pointer for Left ring buffer (zero-copy transfer from JS AudioWorklet).
	* @returns {number}
	*/
	get_ring_l_ptr() {
		return wasm.dspkernel_get_ring_l_ptr(this.__wbg_ptr) >>> 0;
	}
	/**
	* Returns raw memory pointer for Right ring buffer (zero-copy transfer from JS AudioWorklet).
	* @returns {number}
	*/
	get_ring_r_ptr() {
		return wasm.dspkernel_get_ring_r_ptr(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_true_peak_db() {
		return wasm.dspkernel_get_true_peak_db(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_write_idx() {
		return wasm.dspkernel_get_write_idx(this.__wbg_ptr) >>> 0;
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
		return wasm.dspkernel_process_batch_capture(this.__wbg_ptr, frames, apply_limiter);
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
		return wasm.dspkernel_process_batch_playback(this.__wbg_ptr, ptr0, len0, addHeapObject(out_l), ptr1, len1, addHeapObject(out_r), frames, rate_ratio, use_sinc);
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
		return wasm.dspkernel_process_batch_playback_pll(this.__wbg_ptr, ptr0, len0, addHeapObject(out_l), ptr1, len1, addHeapObject(out_r), frames, buffered_frames, target_headroom, base_rate_ratio, use_sinc);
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
		return wasm.dspkernel_xor_recover_batch(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, addHeapObject(out)) >>> 0;
	}
};
if (Symbol.dispose) DspKernel.prototype[Symbol.dispose] = DspKernel.prototype.free;
/**
* Background Worker Orchestrator structure managing offscreen worker state and ring pointers.
*/
var DspWorkerOrchestrator = class {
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
		return wasm.dspworkerorchestrator_worker_decode_and_push(this.__wbg_ptr, ptr0, len0, ring_header_ptr, ring_payload_ptr, ring_payload_cap_samples) >>> 0;
	}
};
if (Symbol.dispose) DspWorkerOrchestrator.prototype[Symbol.dispose] = DspWorkerOrchestrator.prototype.free;
/**
* ITU-R BS.1770-4 / EBU R128 Loudness & Phase Correlation Metering Kernel.
*/
var EbuR128LoudnessMeter = class {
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
		return wasm.ebur128loudnessmeter_get_integrated_lufs(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_phase_correlation() {
		return wasm.ebur128loudnessmeter_get_phase_correlation(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_short_term_lufs() {
		return wasm.ebur128loudnessmeter_get_short_term_lufs(this.__wbg_ptr);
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
};
if (Symbol.dispose) EbuR128LoudnessMeter.prototype[Symbol.dispose] = EbuR128LoudnessMeter.prototype.free;
var EcdhKeypair = class {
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
			var r0 = getDataViewMemory0().getInt32(retptr + 0, true);
			var r1 = getDataViewMemory0().getInt32(retptr + 4, true);
			var r2 = getDataViewMemory0().getInt32(retptr + 8, true);
			if (getDataViewMemory0().getInt32(retptr + 12, true)) throw takeObject(r2);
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
			var r0 = getDataViewMemory0().getInt32(retptr + 0, true);
			var r1 = getDataViewMemory0().getInt32(retptr + 4, true);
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
};
if (Symbol.dispose) EcdhKeypair.prototype[Symbol.dispose] = EcdhKeypair.prototype.free;
/**
* The monolithic Fat Kernel instance wrapping DSP, Crypto, and Jitter Buffer
*/
var FatKernel = class {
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
		return wasm.fatkernel_get_buffered_samples(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_output_l_ptr() {
		return wasm.fatkernel_get_output_l_ptr(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_output_r_ptr() {
		return wasm.fatkernel_get_output_r_ptr(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_read_idx() {
		return wasm.fatkernel_get_read_idx(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_true_peak_db() {
		return wasm.fatkernel_get_true_peak_db(this.__wbg_ptr);
	}
	/**
	* Returns the total number of audio underruns (buffer starvation events).
	* @returns {number}
	*/
	get_underruns() {
		return wasm.fatkernel_get_underruns(this.__wbg_ptr) >>> 0;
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
		return wasm.fatkernel_read_audio_block(this.__wbg_ptr, frames, smoothed_count, target_count, ratio, is_studio);
	}
	/**
	* @param {string} hex_key
	* @returns {boolean}
	*/
	set_crypto_key(hex_key) {
		const ptr0 = passStringToWasm0(hex_key, wasm.__wbindgen_export2, wasm.__wbindgen_export4);
		const len0 = WASM_VECTOR_LEN;
		return wasm.fatkernel_set_crypto_key(this.__wbg_ptr, ptr0, len0) !== 0;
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
		return wasm.__wbg_get_fatkernel_dropped_packets(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get out_of_order_packets() {
		return wasm.__wbg_get_fatkernel_out_of_order_packets(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get received_packets() {
		return wasm.__wbg_get_fatkernel_received_packets(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get recovered_packets() {
		return wasm.__wbg_get_fatkernel_recovered_packets(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get underrun_count() {
		return wasm.__wbg_get_fatkernel_underrun_count(this.__wbg_ptr) >>> 0;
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
};
if (Symbol.dispose) FatKernel.prototype[Symbol.dispose] = FatKernel.prototype.free;
/**
* 3D Binaural HRTF Spatializer using KEMAR/MIT impulse response convolution crossfeed.
*/
var HrtfBinauralEngine = class {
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
};
if (Symbol.dispose) HrtfBinauralEngine.prototype[Symbol.dispose] = HrtfBinauralEngine.prototype.free;
/**
* 6-Band Cascaded Biquad Room Acoustic Calibration Filter applied during Sonar EQ compensation.
*/
var RoomCorrectionFilter = class {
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
};
if (Symbol.dispose) RoomCorrectionFilter.prototype[Symbol.dispose] = RoomCorrectionFilter.prototype.free;
/**
* Real-Time Adaptive Spectral & Noise-Gate Denoiser for Microphone Capture.
*/
var SpectralDenoiser = class {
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
		return wasm.spectraldenoiser_process_channel(this.__wbg_ptr, channel, sample);
	}
	/**
	* @param {number} threshold
	*/
	set_threshold(threshold) {
		wasm.spectraldenoiser_set_threshold(this.__wbg_ptr, threshold);
	}
};
if (Symbol.dispose) SpectralDenoiser.prototype[Symbol.dispose] = SpectralDenoiser.prototype.free;
/**
* Stereo sample output struct for Wasm ABI compatibility.
*/
var StereoSample = class StereoSample {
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
		return wasm.__wbg_get_stereosample_l(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get r() {
		return wasm.__wbg_get_stereosample_r(this.__wbg_ptr);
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
};
if (Symbol.dispose) StereoSample.prototype[Symbol.dispose] = StereoSample.prototype.free;
/**
* Zero-GC Packet Pool struct holding linear memory slabs.
*/
var WasmPacketPool = class {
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
		return wasm.wasmpacketpool_acquire_next_slot(this.__wbg_ptr) >>> 0;
	}
	/**
	* Acquire next available circular slot and return pointer to its 1,500-byte memory block.
	* Returns 0 if slot is out of bounds (should never happen with modular arithmetic).
	* @param {number} slot_id
	* @returns {number}
	*/
	acquire_slot(slot_id) {
		return wasm.wasmpacketpool_acquire_slot(this.__wbg_ptr, slot_id) >>> 0;
	}
	/**
	* Get raw pointer to the base of the entire slab buffer in Wasm linear memory.
	* @returns {number}
	*/
	get_pool_base_ptr() {
		return wasm.wasmpacketpool_get_pool_base_ptr(this.__wbg_ptr) >>> 0;
	}
	/**
	* Get fixed size of each slab in bytes (1,500).
	* @returns {number}
	*/
	get_slab_size() {
		return wasm.wasmpacketpool_get_slab_size(this.__wbg_ptr) >>> 0;
	}
	/**
	* Get total number of slots in the pool (1,024).
	* @returns {number}
	*/
	get_slot_count() {
		return wasm.wasmpacketpool_get_slot_count(this.__wbg_ptr) >>> 0;
	}
	/**
	* Check if a given slot index is currently marked active.
	* @param {number} slot_id
	* @returns {boolean}
	*/
	is_slot_active(slot_id) {
		return wasm.wasmpacketpool_is_slot_active(this.__wbg_ptr, slot_id) !== 0;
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
};
if (Symbol.dispose) WasmPacketPool.prototype[Symbol.dispose] = WasmPacketPool.prototype.free;
function __wbg_get_imports() {
	return {
		__proto__: null,
		"./dsp-kernel_bg.js": {
			__proto__: null,
			__wbg___wbindgen_copy_to_typed_array_4db0cbe2cc60dbee: function(arg0, arg1, arg2) {
				new Uint8Array(getObject(arg2).buffer, getObject(arg2).byteOffset, getObject(arg2).byteLength).set(getArrayU8FromWasm0(arg0, arg1));
			},
			__wbg___wbindgen_is_function_1ff95bcc5517c252: function(arg0) {
				return typeof getObject(arg0) === "function";
			},
			__wbg___wbindgen_is_object_a27215656b807791: function(arg0) {
				const val = getObject(arg0);
				return typeof val === "object" && val !== null;
			},
			__wbg___wbindgen_is_string_ea5e6cc2e4141dfe: function(arg0) {
				return typeof getObject(arg0) === "string";
			},
			__wbg___wbindgen_is_undefined_c05833b95a3cf397: function(arg0) {
				return getObject(arg0) === void 0;
			},
			__wbg___wbindgen_throw_344f42d3211c4765: function(arg0, arg1) {
				throw new Error(getStringFromWasm0(arg0, arg1));
			},
			__wbg_call_a6e5c5dce5018821: function() {
				return handleError(function(arg0, arg1, arg2) {
					return addHeapObject(getObject(arg0).call(getObject(arg1), getObject(arg2)));
				}, arguments);
			},
			__wbg_crypto_38df2bab126b63dc: function(arg0) {
				const ret = getObject(arg0).crypto;
				return addHeapObject(ret);
			},
			__wbg_getRandomValues_c44a50d8cfdaebeb: function() {
				return handleError(function(arg0, arg1) {
					getObject(arg0).getRandomValues(getObject(arg1));
				}, arguments);
			},
			__wbg_getRandomValues_cc7f052a444bb2ce: function() {
				return handleError(function(arg0, arg1) {
					globalThis.crypto.getRandomValues(getArrayU8FromWasm0(arg0, arg1));
				}, arguments);
			},
			__wbg_length_1f0964f4a5e2c6d8: function(arg0) {
				return getObject(arg0).length;
			},
			__wbg_msCrypto_bd5a034af96bcba6: function(arg0) {
				const ret = getObject(arg0).msCrypto;
				return addHeapObject(ret);
			},
			__wbg_new_with_length_e6785c33c8e4cce8: function(arg0) {
				return addHeapObject(new Uint8Array(arg0 >>> 0));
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
			__wbg_randomFillSync_6c25eac9869eb53c: function() {
				return handleError(function(arg0, arg1) {
					getObject(arg0).randomFillSync(takeObject(arg1));
				}, arguments);
			},
			__wbg_require_b4edbdcf3e2a1ef0: function() {
				return handleError(function() {
					const ret = module.require;
					return addHeapObject(ret);
				}, arguments);
			},
			__wbg_static_accessor_GLOBAL_4ef717fb391d88b7: function() {
				const ret = typeof global === "undefined" ? null : global;
				return isLikeNone(ret) ? 0 : addHeapObject(ret);
			},
			__wbg_static_accessor_GLOBAL_THIS_8d1badc68b5a74f4: function() {
				const ret = typeof globalThis === "undefined" ? null : globalThis;
				return isLikeNone(ret) ? 0 : addHeapObject(ret);
			},
			__wbg_static_accessor_SELF_146583524fe1469b: function() {
				const ret = typeof self === "undefined" ? null : self;
				return isLikeNone(ret) ? 0 : addHeapObject(ret);
			},
			__wbg_static_accessor_WINDOW_f2829a2234d7819e: function() {
				const ret = typeof window === "undefined" ? null : window;
				return isLikeNone(ret) ? 0 : addHeapObject(ret);
			},
			__wbg_subarray_3ed232c8a6baee09: function(arg0, arg1, arg2) {
				return addHeapObject(getObject(arg0).subarray(arg1 >>> 0, arg2 >>> 0));
			},
			__wbg_versions_276b2795b1c6a219: function(arg0) {
				const ret = getObject(arg0).versions;
				return addHeapObject(ret);
			},
			__wbindgen_cast_0000000000000001: function(arg0, arg1) {
				return addHeapObject(getArrayU8FromWasm0(arg0, arg1));
			},
			__wbindgen_cast_0000000000000002: function(arg0, arg1) {
				return addHeapObject(getStringFromWasm0(arg0, arg1));
			},
			__wbindgen_object_clone_ref: function(arg0) {
				return addHeapObject(getObject(arg0));
			},
			__wbindgen_object_drop_ref: function(arg0) {
				takeObject(arg0);
			}
		}
	};
}
var AsrcPllEngineFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_asrcpllengine_free(ptr, 1));
var AudioCryptoFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_audiocrypto_free(ptr, 1));
var DspKernelFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_dspkernel_free(ptr, 1));
var DspWorkerOrchestratorFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_dspworkerorchestrator_free(ptr, 1));
var EbuR128LoudnessMeterFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_ebur128loudnessmeter_free(ptr, 1));
var EcdhKeypairFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_ecdhkeypair_free(ptr, 1));
var FatKernelFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_fatkernel_free(ptr, 1));
var HrtfBinauralEngineFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_hrtfbinauralengine_free(ptr, 1));
var RoomCorrectionFilterFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_roomcorrectionfilter_free(ptr, 1));
var SpectralDenoiserFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_spectraldenoiser_free(ptr, 1));
var StereoSampleFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_stereosample_free(ptr, 1));
var WasmPacketPoolFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_wasmpacketpool_free(ptr, 1));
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
var cachedDataViewMemory0 = null;
function getDataViewMemory0() {
	if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || cachedDataViewMemory0.buffer.detached === void 0 && cachedDataViewMemory0.buffer !== wasm.memory.buffer) cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
	return cachedDataViewMemory0;
}
var cachedFloat32ArrayMemory0 = null;
function getFloat32ArrayMemory0() {
	if (cachedFloat32ArrayMemory0 === null || cachedFloat32ArrayMemory0.byteLength === 0) cachedFloat32ArrayMemory0 = new Float32Array(wasm.memory.buffer);
	return cachedFloat32ArrayMemory0;
}
function getStringFromWasm0(ptr, len) {
	return decodeText(ptr >>> 0, len);
}
var cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
	if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
	return cachedUint8ArrayMemory0;
}
function getObject(idx) {
	return heap[idx];
}
function handleError(f, args) {
	try {
		return f.apply(this, args);
	} catch (e) {
		wasm.__wbindgen_export(addHeapObject(e));
	}
}
var heap = new Array(1024).fill(void 0);
heap.push(void 0, null, true, false);
var heap_next = heap.length;
function isLikeNone(x) {
	return x === void 0 || x === null;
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
	if (realloc === void 0) {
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
		if (code > 127) break;
		mem[ptr + offset] = code;
	}
	if (offset !== len) {
		if (offset !== 0) arg = arg.slice(offset);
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
var cachedTextDecoder = new TextDecoder("utf-8", {
	ignoreBOM: true,
	fatal: true
});
cachedTextDecoder.decode();
var MAX_SAFARI_DECODE_BYTES = 2146435072;
var numBytesDecoded = 0;
function decodeText(ptr, len) {
	numBytesDecoded += len;
	if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
		cachedTextDecoder = new TextDecoder("utf-8", {
			ignoreBOM: true,
			fatal: true
		});
		cachedTextDecoder.decode();
		numBytesDecoded = len;
	}
	return cachedTextDecoder.decode(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}
var cachedTextEncoder = new TextEncoder();
if (!("encodeInto" in cachedTextEncoder)) cachedTextEncoder.encodeInto = function(arg, view) {
	const buf = cachedTextEncoder.encode(arg);
	view.set(buf);
	return {
		read: arg.length,
		written: buf.length
	};
};
var WASM_VECTOR_LEN = 0;
var wasm;
function __wbg_finalize_init(instance, module) {
	wasm = instance.exports;
	cachedDataViewMemory0 = null;
	cachedFloat32ArrayMemory0 = null;
	cachedUint8ArrayMemory0 = null;
	return wasm;
}
function initSync(module) {
	if (wasm !== void 0) return wasm;
	if (module !== void 0) if (Object.getPrototypeOf(module) === Object.prototype) ({module} = module);
	else console.warn("using deprecated parameters for `initSync()`; pass a single object instead");
	const imports = __wbg_get_imports();
	if (!(module instanceof WebAssembly.Module)) module = new WebAssembly.Module(module);
	return __wbg_finalize_init(new WebAssembly.Instance(module, imports), module);
}
//#endregion
//#region src/workers/path_coordinator.ts
/**
* path_coordinator.js — Network QoS Coordinator & Dynamic Bitrate/Codec Shaping Engine
*
* Monitors real-time transport telemetry (packet loss rate, inter-arrival jitter, RTT,
* and multi-path deduplication rates) across WebTransport QUIC, WebRTC DataChannels, and TCP pipes.
* Dynamically signals `qos-adaptation` events to adjust FEC density (0%, 1:2, 1:1),
* codec selection (32-bit Float -> 24-bit PCM -> Hybrid Opus/PCM), and Kalman DLL target buffer
* depth automatically without dropping audio frames or tearing down connections.
*/
var PathCoordinator = class {
	constructor(options = {}) {
		this.onQosAdaptation = options.onQosAdaptation || (() => {});
		this.sampleRate = options.sampleRate || 48e3;
		this.currentTier = 1;
		this.fecDensity = "0%";
		this.lastLossRate = 0;
		this.lastJitterMs = 0;
		this.lastRttMs = 0;
		this.lastSeqSeen = 0;
		this.packetsReceived = 0;
		this.packetsDropped = 0;
		this.evaluationIntervalMs = options.intervalMs || 1e3;
		this.pqs = 1;
		this._intervalId = null;
	}
	start() {
		if (this._intervalId) return;
		this._intervalId = setInterval(() => this.evaluateMetrics(), this.evaluationIntervalMs);
	}
	stop() {
		if (this._intervalId) {
			clearInterval(this._intervalId);
			this._intervalId = null;
		}
	}
	/**
	* Feed per-packet sequence telemetry from transport listener (`receiver.html`).
	* @param {number} seq - Sequence number of arriving datagram packet.
	* @param {number} arrivalDeltaMs - Inter-arrival delta in milliseconds.
	*/
	recordPacketArrival(seq, arrivalDeltaMs = 2.67) {
		this.packetsReceived++;
		if (this.lastSeqSeen !== 0 && seq > this.lastSeqSeen + 1) {
			const gap = seq - this.lastSeqSeen - 1 >>> 0;
			if (gap < 100) this.packetsDropped += gap;
		}
		this.lastSeqSeen = seq;
		const expectedDelta = 128 / this.sampleRate * 1e3;
		const instantaneousJitter = Math.abs(arrivalDeltaMs - expectedDelta);
		this.lastJitterMs = .9 * this.lastJitterMs + .1 * instantaneousJitter;
	}
	/**
	* Feed RTT telemetry from STUN/ICE heartbeat or WebTransport QUIC statistics.
	* @param {number} rttMs - Round-trip time in milliseconds.
	*/
	recordRtt(rttMs) {
		this.lastRttMs = .8 * this.lastRttMs + .2 * rttMs;
	}
	/**
	* Periodic evaluation loop deciding whether to upgrade or downgrade QoS tier.
	*/
	evaluateMetrics() {
		const total = this.packetsReceived + this.packetsDropped;
		if (total === 0) return;
		if (this.packetsReceived === 0) {
			this.packetsReceived = 0;
			this.packetsDropped = 0;
			return;
		}
		const lossRatePercent = this.packetsDropped / total * 100;
		this.lastLossRate = lossRatePercent;
		this.packetsReceived = 0;
		this.packetsDropped = 0;
		if (lossRatePercent === 0 && this.lastJitterMs <= 2 && this.lastRttMs <= 50) this.pqs = Math.min(1, this.pqs + .02);
		else {
			const penalty = lossRatePercent * .2 + this.lastJitterMs * .01 + (this.lastRttMs > 100 ? .05 : 0);
			this.pqs = Math.max(0, this.pqs - penalty);
		}
		if (lossRatePercent > 5 || this.lastJitterMs > 20) this.pqs = Math.min(this.pqs, .2);
		let newTier = this.currentTier;
		let reason = "";
		if (this.currentTier === 1) {
			if (this.pqs < .4) {
				newTier = 3;
				reason = "PQS collapsed (<0.4)";
			} else if (this.pqs < .7) {
				newTier = 2;
				reason = "PQS degraded (<0.7)";
			}
		} else if (this.currentTier === 2) {
			if (this.pqs < .4) {
				newTier = 3;
				reason = "PQS degraded (<0.4)";
			} else if (this.pqs > .95) {
				newTier = 1;
				reason = "PQS stabilized (>0.95)";
			}
		} else if (this.currentTier === 3) {
			if (this.pqs > .95) {
				newTier = 1;
				reason = "PQS fully recovered (>0.95)";
			} else if (this.pqs > .7) {
				newTier = 2;
				reason = "PQS improved (>0.7)";
			}
		}
		let newFec = this.fecDensity;
		let newFormatTag = 1;
		if (newTier === 1) {
			newFec = "0%";
			newFormatTag = 1;
		} else if (newTier === 2) {
			newFec = "1:2";
			newFormatTag = 4;
		} else if (newTier === 3) {
			newFec = "1:1";
			newFormatTag = 5;
		}
		if (newTier !== this.currentTier || newFec !== this.fecDensity) {
			const oldTier = this.currentTier;
			this.currentTier = newTier;
			this.fecDensity = newFec;
			const adaptationPayload = {
				type: "qos-adaptation",
				oldTier,
				newTier,
				formatTag: newFormatTag,
				fecDensity: newFec,
				lossRatePercent: Number(lossRatePercent.toFixed(2)),
				jitterMs: Number(this.lastJitterMs.toFixed(2)),
				rttMs: Number(this.lastRttMs.toFixed(2)),
				reason
			};
			this.onQosAdaptation(adaptationPayload);
			if (typeof window !== "undefined") window.dispatchEvent(new CustomEvent("qos-adaptation", { detail: adaptationPayload }));
		}
	}
	getSummary() {
		return {
			tier: this.currentTier,
			fecDensity: this.fecDensity,
			lossRatePercent: Number(this.lastLossRate.toFixed(2)),
			jitterMs: Number(this.lastJitterMs.toFixed(2)),
			rttMs: Number(this.lastRttMs.toFixed(2)),
			pqs: Number(this.pqs.toFixed(2))
		};
	}
};
//#endregion
//#region src/audio-worklets/pcm-player.ts
var HighFidelityPCMPlayer = class extends AudioWorkletProcessor {
	constructor() {
		super();
		this.sampleRateVal = typeof sampleRate !== "undefined" ? sampleRate : 48e3;
		this.scale = Math.max(1, Math.round(this.sampleRateVal / 48e3));
		this.BUFFER_SIZE = Math.max(65536, Math.pow(2, Math.ceil(Math.log2(this.sampleRateVal * 1.5))));
		this.useWasm = false;
		this.fatKernel = null;
		this.dspMemory = null;
		this.outViewL = null;
		this.outViewR = null;
		this.sharedBuffer = null;
		this.sharedPointers = null;
		this.sharedPayload = null;
		this.idxWriteHead = 0;
		this.idxReadTail = 16;
		this.pathCoordinator = new PathCoordinator();
		this.profile = "auto";
		this.TARGET_HEADROOM = 1440 * this.scale;
		this.smoothedCount = this.TARGET_HEADROOM;
		this.framesSinceReport = 0;
		this._prefixScratch = /* @__PURE__ */ new Uint8Array(4);
		this._prefixView = new DataView(this._prefixScratch.buffer);
		this._destScratch = /* @__PURE__ */ new Uint8Array(4096);
		this.port.onmessage = this.handleMessage.bind(this);
	}
	refreshViews(force = false) {
		if (!this.useWasm || !this.fatKernel || !this.dspMemory) return false;
		const buffer = this.dspMemory.buffer;
		const ptrL = this.fatKernel.get_output_l_ptr();
		const ptrR = this.fatKernel.get_output_r_ptr();
		if (force || !this.outViewL || this.outViewL.buffer !== buffer || this.outViewL.byteLength === 0 || this.outViewL.byteOffset !== ptrL || this.outViewR.byteOffset !== ptrR) {
			this.outViewL = new Float32Array(buffer, ptrL, 2048);
			this.outViewR = new Float32Array(buffer, ptrR, 2048);
		}
		return true;
	}
	handleMessage(e) {
		const data = e.data;
		if (!data) return;
		if (data.type === "init-dsp-kernel") {
			if (data.wasmBytes) try {
				const wasmModule = initSync(data.wasmBytes);
				this.dspMemory = wasmModule.memory;
				this.fatKernel = new FatKernel(this.BUFFER_SIZE);
				this.useWasm = true;
				this.refreshViews(true);
				if (data.cryptoKey) this.fatKernel.set_crypto_key(data.cryptoKey);
				if (data.firEnabled !== void 0) this.fatKernel.set_fir_enabled(data.firEnabled);
			} catch (e) {
				console.error("WASM FatKernel init failed:", e);
				this.useWasm = false;
			}
		} else if (data.type === "sab-handoff") {
			this.sharedBuffer = data.sharedBuffer;
			this.sharedPointers = new Uint32Array(this.sharedBuffer, 0, 64);
			this.sharedPayload = new Uint8Array(this.sharedBuffer, 256);
		} else if (data.type === "set-profile") {
			this.profile = data.profile;
			const rates = {
				"studio": 240,
				"low_latency": 960,
				"standard": 2400,
				"robust": 7200,
				"auto": 1440
			};
			this.TARGET_HEADROOM = (rates[this.profile] || 2400) * this.scale;
			if (this.useWasm && this.fatKernel && data.key) this.fatKernel.set_crypto_key(data.key);
		} else if (data.type === "room-correction" || data.type === "fir-correction") {
			if (this.useWasm && this.fatKernel) {
				this.fatKernel.set_fir_enabled(data.enabled || data.firEnabled);
				if (data.tapsL && data.tapsR) this.fatKernel.set_fir_taps(data.tapsL, data.tapsR);
			}
		} else if (data.type === "ab") {
			if (this.useWasm && this.fatKernel && data.ab) {
				const u8 = new Uint8Array(data.ab);
				this.fatKernel.push_packet(u8);
			}
		}
	}
	drainIPC() {
		if (!this.sharedBuffer || !this.sharedPointers || !this.sharedPayload || !this.useWasm || !this.fatKernel) return;
		const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
		let readTail = Atomics.load(this.sharedPointers, this.idxReadTail);
		const ringCapacity = this.sharedPayload.length;
		const prefix = this._prefixScratch;
		const prefixView = this._prefixView;
		while (writeHead - readTail >>> 0 >= 4) {
			const prefixOffset = readTail % ringCapacity;
			if (prefixOffset + 4 <= ringCapacity) prefix.set(this.sharedPayload.subarray(prefixOffset, prefixOffset + 4));
			else {
				const firstPart = ringCapacity - prefixOffset;
				prefix.set(this.sharedPayload.subarray(prefixOffset, ringCapacity), 0);
				prefix.set(this.sharedPayload.subarray(0, 4 - firstPart), firstPart);
			}
			const len = prefixView.getUint32(0, true);
			if (len <= 8 || len > ringCapacity) {
				readTail += len > ringCapacity ? 4 : len + 4;
				Atomics.store(this.sharedPointers, this.idxReadTail, readTail);
				continue;
			}
			if (writeHead - readTail >>> 0 < len + 4) break;
			const payloadOffset = (readTail + 4) % ringCapacity;
			let dest;
			if (payloadOffset + len <= ringCapacity) dest = this.sharedPayload.subarray(payloadOffset, payloadOffset + len);
			else {
				if (this._destScratch.length < len) this._destScratch = new Uint8Array(len);
				const firstPart = ringCapacity - payloadOffset;
				this._destScratch.set(this.sharedPayload.subarray(payloadOffset, ringCapacity), 0);
				this._destScratch.set(this.sharedPayload.subarray(0, len - firstPart), firstPart);
				dest = this._destScratch.subarray(0, len);
			}
			readTail += len + 4;
			Atomics.store(this.sharedPointers, this.idxReadTail, readTail);
			this.fatKernel.push_packet(dest);
		}
	}
	process(inputs, outputs, parameters) {
		const output = outputs[0];
		if (!output || !output[0]) return true;
		this.drainIPC();
		this.refreshViews(false);
		const frameCount = output[0].length;
		const hasStereoOutput = output.length > 1;
		const outL = output[0];
		const outR = hasStereoOutput ? output[1] : output[0];
		if (this.useWasm && this.fatKernel && this.outViewL && this.outViewR) {
			const buffered = this.fatKernel.get_buffered_samples();
			this.smoothedCount = .988 * this.smoothedCount + .012 * buffered;
			let ratio = 1;
			const isStudio = this.profile === "studio";
			this.fatKernel.read_audio_block(frameCount, this.smoothedCount, this.TARGET_HEADROOM, ratio, isStudio);
			outL.set(this.outViewL.subarray(0, frameCount));
			if (hasStereoOutput) outR.set(this.outViewR.subarray(0, frameCount));
			this.framesSinceReport += frameCount;
			if (this.framesSinceReport >= this.sampleRateVal * .5) {
				this.framesSinceReport = 0;
				this.port.postMessage({
					type: "telemetry",
					bufferCount: buffered,
					readIdxFloat: this.fatKernel.get_read_idx(),
					readStep: 1,
					smoothedCount: this.smoothedCount,
					underrunCount: this.fatKernel.get_underruns(),
					realignCount: 0,
					tpL: this.fatKernel.get_true_peak_db(),
					tpR: this.fatKernel.get_true_peak_db(),
					dropped: this.fatKernel.dropped_packets,
					recovered: this.fatKernel.recovered_packets,
					ooo: this.fatKernel.out_of_order_packets,
					received: this.fatKernel.received_packets
				});
			}
		} else {
			outL.fill(0);
			if (hasStereoOutput) outR.fill(0);
		}
		return true;
	}
};
registerProcessor("pcm-player", HighFidelityPCMPlayer);
//#endregion
