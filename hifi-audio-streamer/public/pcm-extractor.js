// src/audio/worklet-polyfills.js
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
// public/wasm-pcm-extractor/wasm-pcm-extractor.js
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
	* @param {Float32Array | number[]} in_l
	* @param {Float32Array | number[]} in_r
	* @param {Float32Array} out_l
	* @param {Float32Array} out_r
	* @returns {number}
	*/
	process_block(in_l, in_r, out_l, out_r) {
		let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
		try {
			ptr0 = passArrayF32ToWasm0(in_l, wasm.__wbindgen_export3);
			len0 = WASM_VECTOR_LEN;
			ptr1 = passArrayF32ToWasm0(in_r, wasm.__wbindgen_export3);
			len1 = WASM_VECTOR_LEN;
			ptr2 = passArrayF32ToWasm0(out_l, wasm.__wbindgen_export3);
			len2 = WASM_VECTOR_LEN;
			ptr3 = passArrayF32ToWasm0(out_r, wasm.__wbindgen_export3);
			len3 = WASM_VECTOR_LEN;
		} catch (e) {
			if (ptr3) wasm.__wbindgen_export4(ptr3, len3 * 4, 4);
			if (ptr2) wasm.__wbindgen_export4(ptr2, len2 * 4, 4);
			if (ptr1) wasm.__wbindgen_export4(ptr1, len1 * 4, 4);
			if (ptr0) wasm.__wbindgen_export4(ptr0, len0 * 4, 4);
			throw e;
		}
		return wasm.asrcpllengine_process_block(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, out_l, ptr3, len3, out_r) >>> 0;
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
	get_target_buffer_ms() {
		return wasm.dspkernel_get_target_buffer_ms(this.__wbg_ptr);
	}
	/**
	* The louder of the two channels, in dBTP.
	*
	* Kept as the max for callers that want one number for a headroom warning. It is
	* **not** a per-channel reading, which is what [`Self::get_true_peak_l_db`] and
	* [`Self::get_true_peak_r_db`] are for — the worklet used to report this same
	* value as both `tpL` and `tpR`, so the right-channel meter was fiction on any
	* asymmetric material. Both channels were already tracked separately; only the
	* accessor was missing.
	* @returns {number}
	*/
	get_true_peak_db() {
		return wasm.dspkernel_get_true_peak_db(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_true_peak_l_db() {
		return wasm.dspkernel_get_true_peak_l_db(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_true_peak_r_db() {
		return wasm.dspkernel_get_true_peak_r_db(this.__wbg_ptr);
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
	* @param {boolean} apply_denoise
	* @returns {number}
	*/
	process_batch_capture(frames, apply_limiter, apply_denoise) {
		return wasm.dspkernel_process_batch_capture(this.__wbg_ptr, frames, apply_limiter, apply_denoise);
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
		const val3 = +frames;
		const val4 = +rate_ratio;
		const val5 = +use_sinc;
		let ptr0, len0, ptr1, len1;
		try {
			ptr0 = passArrayF32ToWasm0(out_l, wasm.__wbindgen_export3);
			len0 = WASM_VECTOR_LEN;
			ptr1 = passArrayF32ToWasm0(out_r, wasm.__wbindgen_export3);
			len1 = WASM_VECTOR_LEN;
		} catch (e) {
			if (ptr1) wasm.__wbindgen_export4(ptr1, len1 * 4, 4);
			if (ptr0) wasm.__wbindgen_export4(ptr0, len0 * 4, 4);
			throw e;
		}
		return wasm.dspkernel_process_batch_playback(this.__wbg_ptr, ptr0, len0, out_l, ptr1, len1, out_r, val3, val4, val5);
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
		const val3 = +frames;
		const val4 = +buffered_frames;
		const val5 = +target_headroom;
		const val6 = +base_rate_ratio;
		const val7 = +use_sinc;
		let ptr0, len0, ptr1, len1;
		try {
			ptr0 = passArrayF32ToWasm0(out_l, wasm.__wbindgen_export3);
			len0 = WASM_VECTOR_LEN;
			ptr1 = passArrayF32ToWasm0(out_r, wasm.__wbindgen_export3);
			len1 = WASM_VECTOR_LEN;
		} catch (e) {
			if (ptr1) wasm.__wbindgen_export4(ptr1, len1 * 4, 4);
			if (ptr0) wasm.__wbindgen_export4(ptr0, len0 * 4, 4);
			throw e;
		}
		return wasm.dspkernel_process_batch_playback_pll(this.__wbg_ptr, ptr0, len0, out_l, ptr1, len1, out_r, val3, val4, val5, val6, val7);
	}
	/**
	* @param {number} l
	* @param {number} r
	*/
	push_stereo(l, r) {
		wasm.dspkernel_push_stereo(this.__wbg_ptr, l, r);
	}
	/**
	* Pushes a batch of interleaved [L0, R0, L1, R1, ...] float samples into the ring buffer
	* with a single pointer modulo update at the end.
	* @param {Float32Array | number[]} interleaved
	*/
	push_stereo_interleaved_slice(interleaved) {
		const ptr0 = passArrayF32ToWasm0(interleaved, wasm.__wbindgen_export3);
		const len0 = WASM_VECTOR_LEN;
		wasm.dspkernel_push_stereo_interleaved_slice(this.__wbg_ptr, ptr0, len0);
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
	* @param {Float32Array | number[]} taps_l
	* @param {Float32Array | number[]} taps_r
	*/
	set_fir_taps(taps_l, taps_r) {
		let ptr0, len0, ptr1, len1;
		try {
			ptr0 = passArrayF32ToWasm0(taps_l, wasm.__wbindgen_export3);
			len0 = WASM_VECTOR_LEN;
			ptr1 = passArrayF32ToWasm0(taps_r, wasm.__wbindgen_export3);
			len1 = WASM_VECTOR_LEN;
		} catch (e) {
			if (ptr1) wasm.__wbindgen_export4(ptr1, len1 * 4, 4);
			if (ptr0) wasm.__wbindgen_export4(ptr0, len0 * 4, 4);
			throw e;
		}
		wasm.dspkernel_set_fir_taps(this.__wbg_ptr, ptr0, len0, ptr1, len1);
	}
	/**
	* @param {number} idx
	*/
	set_read_idx(idx) {
		wasm.dspkernel_set_read_idx(this.__wbg_ptr, idx);
	}
	/**
	* @param {number} ms
	*/
	set_target_buffer_ms(ms) {
		wasm.dspkernel_set_target_buffer_ms(this.__wbg_ptr, ms);
	}
	/**
	* @param {number} idx
	*/
	set_write_idx(idx) {
		wasm.dspkernel_set_write_idx(this.__wbg_ptr, idx);
	}
	/**
	* @returns {number}
	*/
	get target_buffer_ms() {
		return wasm.__wbg_get_dspkernel_target_buffer_ms(this.__wbg_ptr);
	}
	/**
	* @param {number} arg0
	*/
	set target_buffer_ms(arg0) {
		wasm.__wbg_set_dspkernel_target_buffer_ms(this.__wbg_ptr, arg0);
	}
};
if (Symbol.dispose) DspKernel.prototype[Symbol.dispose] = DspKernel.prototype.free;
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
	* @param {Uint8Array | number[]} peer_pub_bytes
	* @returns {Uint8Array}
	*/
	derive_shared_secret(peer_pub_bytes) {
		try {
			let ptr, retptr, ptr0, len0;
			try {
				ptr = this.__destroy_into_raw();
				retptr = wasm.__wbindgen_add_to_stack_pointer(-16) >>> 0;
				ptr0 = passArray8ToWasm0(peer_pub_bytes, wasm.__wbindgen_export3);
				len0 = WASM_VECTOR_LEN;
			} catch (e) {
				if (ptr0) wasm.__wbindgen_export4(ptr0, len0 * 1, 1);
				if (ptr) wasm.__wbg_ecdhkeypair_free(ptr, 1);
				throw e;
			}
			wasm.ecdhkeypair_derive_shared_secret(retptr, ptr, ptr0, len0);
			var r0 = getDataViewMemory0().getInt32(retptr + 0, true);
			var r1 = getDataViewMemory0().getInt32(retptr + 4, true);
			var r2 = getDataViewMemory0().getInt32(retptr + 8, true);
			if (getDataViewMemory0().getInt32(retptr + 12, true)) throw takeFromExternrefTable0(r2);
			var v2 = getArrayU8FromWasm0(r0, r1).slice();
			wasm.__wbindgen_export4(r0, r1 * 1, 1);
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
			const retptr = wasm.__wbindgen_add_to_stack_pointer(-16) >>> 0;
			wasm.ecdhkeypair_get_public_key(retptr, this.__wbg_ptr);
			var r0 = getDataViewMemory0().getInt32(retptr + 0, true);
			var r1 = getDataViewMemory0().getInt32(retptr + 4, true);
			var v1 = getArrayU8FromWasm0(r0, r1).slice();
			wasm.__wbindgen_export4(r0, r1 * 1, 1);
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
var ExtractorKernel = class {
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
	* Stop sealing captured packets.
	*/
	clear_crypto_key() {
		wasm.extractorkernel_clear_crypto_key(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_output_ptr() {
		return wasm.extractorkernel_get_output_ptr(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_ring_l_ptr() {
		return wasm.extractorkernel_get_ring_l_ptr(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_ring_r_ptr() {
		return wasm.extractorkernel_get_ring_r_ptr(this.__wbg_ptr) >>> 0;
	}
	/**
	* Whether captured packets are currently being sealed. Exposed so the UI can
	* show the real state instead of assuming a key took effect.
	* @returns {boolean}
	*/
	is_encrypted() {
		return wasm.extractorkernel_is_encrypted(this.__wbg_ptr) !== 0;
	}
	/**
	* Whether quantisation noise is currently being shaped.
	* @returns {boolean}
	*/
	is_noise_shaping() {
		return wasm.extractorkernel_is_noise_shaping(this.__wbg_ptr) !== 0;
	}
	/**
	* @param {number} capacity
	* @param {number} sample_rate
	* @param {number} mode_tag
	* @param {number} ssrc
	*/
	constructor(capacity, sample_rate, mode_tag, ssrc) {
		const ret = wasm.extractorkernel_new(capacity, sample_rate, mode_tag, ssrc);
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
		return wasm.extractorkernel_process_block(this.__wbg_ptr, frames, apply_limiter, ptp_time) >>> 0;
	}
	/**
	* The sequence number the *next* packet will carry.
	*
	* Returned as `f64` because the counter is 48-bit and JS numbers hold that
	* exactly, where a `u64` would force BigInt marshalling into a worklet hot
	* path.
	* @returns {number}
	*/
	sequence() {
		return wasm.extractorkernel_sequence(this.__wbg_ptr);
	}
	/**
	* Install the 32-byte room key, hex-encoded, so captured packets are sealed
	* with the same AEAD every other sender uses. Returns `false` for anything
	* that is not exactly 64 hex characters.
	*
	* CRYPTO-02: the AEAD key is not the room key but an HKDF output salted with
	* this sender's own SSRC, which every receiver re-derives from the header. A
	* sender has exactly one SSRC for its lifetime, so it derives once here rather
	* than caching per packet the way a receiver must.
	* @param {string} hex_key
	* @returns {boolean}
	*/
	set_crypto_key(hex_key) {
		const ptr0 = passStringToWasm0(hex_key, wasm.__wbindgen_export3, wasm.__wbindgen_export6);
		const len0 = WASM_VECTOR_LEN;
		return wasm.extractorkernel_set_crypto_key(this.__wbg_ptr, ptr0, len0) !== 0;
	}
	/**
	* S0-2: retained as a no-op so the JS caller does not have to change in
	* lockstep. XOR parity is gone from the wire; loss recovery is NACK/RTX.
	* @param {number} _redundancy
	*/
	set_fec_redundancy(_redundancy) {
		wasm.extractorkernel_set_fec_redundancy(this.__wbg_ptr, _redundancy);
	}
	/**
	* @param {number} mode_tag
	*/
	set_mode(mode_tag) {
		wasm.extractorkernel_set_mode(this.__wbg_ptr, mode_tag);
	}
	/**
	* Turn quantisation-noise shaping on or off. See `noise_shaping`.
	*
	* Switching resets the filter state: the feedback history is only meaningful
	* to a loop that is running, and resuming with a two-sample-old error term
	* would put a step into the noise floor.
	* @param {boolean} enabled
	*/
	set_noise_shaping(enabled) {
		wasm.extractorkernel_set_noise_shaping(this.__wbg_ptr, enabled);
	}
};
if (Symbol.dispose) ExtractorKernel.prototype[Symbol.dispose] = ExtractorKernel.prototype.free;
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
	* Forget the installed key; subsequent packets are parsed as cleartext.
	*/
	clear_crypto_key() {
		wasm.fatkernel_clear_crypto_key(this.__wbg_ptr);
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
	* Frames of concealed audio produced since construction. Distinct from
	* [`Self::get_underruns`], which counts outages rather than their length — a
	* receiver with one long stall and one with a hundred short ones look identical
	* in the underrun count and nothing alike here.
	* @returns {number}
	*/
	get_concealed_frames() {
		return wasm.fatkernel_get_concealed_frames(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_dropped_packets() {
		return wasm.fatkernel_get_dropped_packets(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_out_of_order_packets() {
		return wasm.fatkernel_get_out_of_order_packets(this.__wbg_ptr) >>> 0;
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
	* Packets that authenticated but had a sequence number already seen — a
	* duplicate from FEC or multipath, or a deliberate replay.
	* @returns {number}
	*/
	get_replayed_packets() {
		return wasm.fatkernel_get_replayed_packets(this.__wbg_ptr) >>> 0;
	}
	/**
	* @returns {number}
	*/
	get_target_buffer_ms() {
		return wasm.fatkernel_get_target_buffer_ms(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_true_peak_db() {
		return wasm.fatkernel_get_true_peak_db(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_true_peak_l_db() {
		return wasm.fatkernel_get_true_peak_l_db(this.__wbg_ptr);
	}
	/**
	* @returns {number}
	*/
	get_true_peak_r_db() {
		return wasm.fatkernel_get_true_peak_r_db(this.__wbg_ptr);
	}
	/**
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
	* @param {Uint8Array | number[]} packet_data
	*/
	push_packet(packet_data) {
		const ptr0 = passArray8ToWasm0(packet_data, wasm.__wbindgen_export3);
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
	* Install the 32-byte room key, hex-encoded. Returns `false` if the string
	* is not exactly 64 hex characters — the previous version walked the input
	* in pairs and *skipped* anything that failed to parse, so a typo'd or
	* truncated key produced a short key and a silent authentication failure on
	* every packet instead of an error the caller could see.
	*
	* CRYPTO-02: what is stored is the room key, not an AEAD key. The key that
	* actually opens a packet is derived from it and the sender's SSRC when the
	* packet arrives — see `hifi_core::packet::session_cipher`.
	* @param {string} hex_key
	* @returns {boolean}
	*/
	set_crypto_key(hex_key) {
		const ptr0 = passStringToWasm0(hex_key, wasm.__wbindgen_export3, wasm.__wbindgen_export6);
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
	* @param {Float32Array | number[]} l
	* @param {Float32Array | number[]} r
	*/
	set_fir_taps(l, r) {
		let ptr0, len0, ptr1, len1;
		try {
			ptr0 = passArrayF32ToWasm0(l, wasm.__wbindgen_export3);
			len0 = WASM_VECTOR_LEN;
			ptr1 = passArrayF32ToWasm0(r, wasm.__wbindgen_export3);
			len1 = WASM_VECTOR_LEN;
		} catch (e) {
			if (ptr1) wasm.__wbindgen_export4(ptr1, len1 * 4, 4);
			if (ptr0) wasm.__wbindgen_export4(ptr0, len0 * 4, 4);
			throw e;
		}
		wasm.fatkernel_set_fir_taps(this.__wbg_ptr, ptr0, len0, ptr1, len1);
	}
	/**
	* @param {number} idx
	*/
	set_read_idx(idx) {
		wasm.fatkernel_set_read_idx(this.__wbg_ptr, idx);
	}
	/**
	* Tell the kernel the rate its output is being consumed at. Used for the
	* concealment hold/fade schedule only; it does **not** resample.
	* @param {number} rate
	*/
	set_sample_rate(rate) {
		wasm.fatkernel_set_sample_rate(this.__wbg_ptr, rate);
	}
	/**
	* @param {number} ms
	*/
	set_target_buffer_ms(ms) {
		wasm.fatkernel_set_target_buffer_ms(this.__wbg_ptr, ms);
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
	get replayed_packets() {
		return wasm.__wbg_get_fatkernel_replayed_packets(this.__wbg_ptr) >>> 0;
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
	set replayed_packets(arg0) {
		wasm.__wbg_set_fatkernel_replayed_packets(this.__wbg_ptr, arg0);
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
		"./wasm-pcm-extractor_bg.js": {
			__proto__: null,
			__wbg___wbindgen_copy_to_typed_array_680b191e71920dc1: function(arg0, arg1, arg2) {
				new Uint8Array(arg2.buffer, arg2.byteOffset, arg2.byteLength).set(getArrayU8FromWasm0(arg0, arg1));
			},
			__wbg___wbindgen_is_function_741ff2bb612836f5: function(arg0) {
				return typeof arg0 === "function";
			},
			__wbg___wbindgen_is_object_8b968c3ab8e96595: function(arg0) {
				const val = arg0;
				return typeof val === "object" && val !== null;
			},
			__wbg___wbindgen_is_string_fc456fee5d3317de: function(arg0) {
				return typeof arg0 === "string";
			},
			__wbg___wbindgen_is_undefined_be5b34249ff1fc15: function(arg0) {
				return arg0 === void 0;
			},
			__wbg___wbindgen_throw_4c88d8bf264fd984: function(arg0, arg1) {
				throw new Error(getStringFromWasm0(arg0, arg1));
			},
			__wbg_call_a410eb4b59ed5965: function() {
				return handleError(function(arg0, arg1, arg2) {
					return arg0.call(arg1, arg2);
				}, arguments);
			},
			__wbg_crypto_23f565a907d30078: function(arg0) {
				return arg0.crypto;
			},
			__wbg_getRandomValues_2dd18d196cda08aa: function() {
				return handleError(function(arg0, arg1) {
					globalThis.crypto.getRandomValues(getArrayU8FromWasm0(arg0, arg1));
				}, arguments);
			},
			__wbg_getRandomValues_d2908e0b99612b91: function() {
				return handleError(function(arg0, arg1) {
					arg0.getRandomValues(arg1);
				}, arguments);
			},
			__wbg_length_186163212ffe79c3: function(arg0) {
				return arg0.length;
			},
			__wbg_msCrypto_d5f06fad6bf1409b: function(arg0) {
				return arg0.msCrypto;
			},
			__wbg_new_with_length_01b143a7e5dd5a3e: function(arg0) {
				return new Uint8Array(arg0 >>> 0);
			},
			__wbg_node_86166ff8ce1f2002: function(arg0) {
				return arg0.node;
			},
			__wbg_process_91f425a63f58e399: function(arg0) {
				return arg0.process;
			},
			__wbg_prototypesetcall_13162965d1fe7aa3: function(arg0, arg1, arg2) {
				Uint8Array.prototype.set.call(getArrayU8FromWasm0(arg0, arg1), arg2);
			},
			__wbg_randomFillSync_34b023059e3363de: function() {
				return handleError(function(arg0, arg1) {
					arg0.randomFillSync(arg1);
				}, arguments);
			},
			__wbg_require_9a7d8cc2e1d275c0: function() {
				return handleError(function() {
					return module.require;
				}, arguments);
			},
			__wbg_static_accessor_GLOBAL_THIS_003ee833af9699fc: function() {
				const ret = typeof globalThis === "undefined" ? void 0 : globalThis;
				return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
			},
			__wbg_static_accessor_GLOBAL_e4293fb22cbe77da: function() {
				const ret = typeof global === "undefined" ? void 0 : global;
				return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
			},
			__wbg_static_accessor_SELF_53bb20457401453d: function() {
				const ret = typeof self === "undefined" ? void 0 : self;
				return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
			},
			__wbg_static_accessor_WINDOW_b5e0810bfecb7feb: function() {
				const ret = typeof window === "undefined" ? void 0 : window;
				return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
			},
			__wbg_subarray_58f388a9247ac0bb: function(arg0, arg1, arg2) {
				return arg0.subarray(arg1 >>> 0, arg2 >>> 0);
			},
			__wbg_versions_6e128a981b0df859: function(arg0) {
				return arg0.versions;
			},
			__wbindgen_generic_0000000000000001: function(arg0, arg1) {
				return getArrayU8FromWasm0(arg0, arg1);
			},
			__wbindgen_generic_0000000000000002: function(arg0, arg1) {
				return getStringFromWasm0(arg0, arg1);
			},
			__wbindgen_init_externref_table: function() {
				const table = wasm.__wbindgen_externrefs;
				table.set(0, void 0);
				table.set(1024, void 0);
				table.set(1025, null);
				table.set(1026, true);
				table.set(1027, false);
			}
		}
	};
}
var AsrcPllEngineFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_asrcpllengine_free(ptr, 1));
var DspKernelFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_dspkernel_free(ptr, 1));
var EbuR128LoudnessMeterFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_ebur128loudnessmeter_free(ptr, 1));
var EcdhKeypairFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_ecdhkeypair_free(ptr, 1));
var ExtractorKernelFinalization = typeof FinalizationRegistry === "undefined" ? {
	register: () => {},
	unregister: () => {}
} : new FinalizationRegistry((ptr) => wasm.__wbg_extractorkernel_free(ptr, 1));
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
function addToExternrefTable0(obj) {
	const idx = wasm.__wbindgen_export2();
	wasm.__wbindgen_externrefs.set(idx, obj);
	return idx;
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
	ptr = ptr >>> 0;
	return decodeText(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}
var cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
	if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
	return cachedUint8ArrayMemory0;
}
function handleError(f, args) {
	try {
		return f.apply(this, args);
	} catch (e) {
		const idx = addToExternrefTable0(e);
		wasm.__wbindgen_export(idx);
	}
}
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
function takeFromExternrefTable0(idx) {
	const value = wasm.__wbindgen_externrefs.get(idx);
	wasm.__wbindgen_export5(idx);
	return value;
}
var cachedTextDecoder = new TextDecoder("utf-8", { ignoreBOM: true });
cachedTextDecoder.decode();
var MAX_SAFARI_DECODE_BYTES = 0x7ff00000;
var numBytesDecoded = 0;
function decodeText(bytes) {
	numBytesDecoded += bytes.length;
	if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
		cachedTextDecoder = new TextDecoder("utf-8", { ignoreBOM: true });
		cachedTextDecoder.decode();
		numBytesDecoded = bytes.length;
	}
	return cachedTextDecoder.decode(bytes);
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
	wasm.__wbindgen_start();
	return wasm;
}
function initSync(module) {
	if (wasm !== void 0) return wasm;
	if (module !== void 0) {
		if (Object.getPrototypeOf(module) === Object.prototype) ({module} = module);
		else console.warn("using deprecated parameters for `initSync()`; pass a single object instead");
	}
	const imports = __wbg_get_imports();
	if (!(module instanceof WebAssembly.Module)) module = new WebAssembly.Module(module);
	return __wbg_finalize_init(new WebAssembly.Instance(module, imports), module);
}
// src/audio/PCMExtractorWorklet.ts
var wasmMemory = null;
var kernel = null;
var inPtrL = 0;
var inPtrR = 0;
var HighFidelityPCMExtractor = class extends AudioWorkletProcessor {
	constructor(options) {
		super();
		const opts = options && options.processorOptions ? options.processorOptions : {};
		this.modeTag = opts.mode === "float32" ? 1 : opts.mode === "int24" ? 4 : 0;
		this.sampleRateVal = typeof sampleRate !== "undefined" ? sampleRate : opts.sampleRate || 48e3;
		this.sampleRateCode = Math.round(this.sampleRateVal);
		this.BATCH_SIZE = opts.batchSize || 60;
		this.ssrc = opts.ssrc !== void 0 && opts.ssrc !== null ? opts.ssrc >>> 0 : Math.floor(Math.random() * 0xffffffff) >>> 0;
		this.pendingCryptoKey = typeof opts.cryptoKey === "string" ? opts.cryptoKey : null;
		this.port.onmessage = (e) => this.handleMessage(e.data);
	}
	handleMessage(data) {
		if (data.command === "init-dsp-kernel" && data.wasmBytes) try {
			wasmMemory = initSync(data.wasmBytes).memory;
			kernel = new ExtractorKernel(this.BATCH_SIZE, this.sampleRateCode, this.modeTag, this.ssrc);
			inPtrL = kernel.get_ring_l_ptr();
			inPtrR = kernel.get_ring_r_ptr();
			if (this.pendingCryptoKey) {
				this.applyCryptoKey(this.pendingCryptoKey);
				this.pendingCryptoKey = null;
			}
			this.port.postMessage({
				type: "WASM_LOADED",
				ssrc: this.ssrc
			});
		} catch (e) {
			console.error("Failed to load wasm-pcm-extractor:", e);
		}
		if (data.mode) {
			this.modeTag = data.mode === "float32" ? 1 : data.mode === "int24" ? 4 : 0;
			if (kernel) kernel.set_mode(this.modeTag);
		}
		if (data.fecRedundancy !== void 0) {
			if (kernel) kernel.set_fec_redundancy(data.fecRedundancy);
		}
		if (data.command === "set-e2ee-key" || data.command === "set-crypto-key") {
			if (data.key) {
				if (kernel) this.applyCryptoKey(data.key);
				else this.pendingCryptoKey = data.key;
			} else {
				this.pendingCryptoKey = null;
				if (kernel) kernel.clear_crypto_key();
				this.port.postMessage({
					type: "CRYPTO_STATE",
					encrypted: false
				});
			}
		}
	}
	applyCryptoKey(hexKey) {
		const ok = kernel.set_crypto_key(hexKey);
		this.port.postMessage({
			type: "CRYPTO_STATE",
			encrypted: kernel.is_encrypted(),
			error: ok ? null : "Room key must be exactly 64 hex characters"
		});
	}
	process(inputs) {
		if (!kernel || !inputs[0]?.[0]) return true;
		const L = inputs[0][0];
		const R = inputs[0][1] ?? inputs[0][0];
		const frameCount = L.length;
		new Float32Array(wasmMemory.buffer, inPtrL, frameCount).set(L);
		new Float32Array(wasmMemory.buffer, inPtrR, frameCount).set(R);
		let ptpTimeUs = 0;
		if (typeof performance !== "undefined" && performance.timeOrigin) {
			const epochMs = performance.timeOrigin + (typeof currentTime !== "undefined" ? currentTime * 1e3 : 0);
			ptpTimeUs = Math.round(epochMs * 1e3);
		} else ptpTimeUs = Date.now() * 1e3;
		const byteLen = kernel.process_block(frameCount, false, ptpTimeUs);
		if (byteLen > 0) {
			const outPtr = kernel.get_output_ptr();
			const packet = new Uint8Array(wasmMemory.buffer, outPtr, byteLen).slice();
			this.port.postMessage(packet.buffer, [packet.buffer]);
		}
		return true;
	}
};
registerProcessor("pcm-extractor", HighFidelityPCMExtractor);
