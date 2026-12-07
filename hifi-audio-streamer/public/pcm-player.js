// src/audio-worklets/worklet-polyfills.ts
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
// src/dsp/dsp-kernel.js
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
		"./dsp-kernel_bg.js": {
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
// src/workers/path_coordinator.ts
var PathCoordinator = class {
	sampleRate;
	lastLossRate;
	lastJitterMs;
	lastRttMs;
	pqs;
	hasReading;
	constructor(options = {}) {
		this.sampleRate = options.sampleRate || 48e3;
		this.lastLossRate = 0;
		this.lastJitterMs = 0;
		this.lastRttMs = 0;
		this.pqs = 1;
		this.hasReading = false;
	}
	resetSequence() {
		this.lastJitterMs = 0;
		this.lastLossRate = 0;
	}
	/**
	* Feed RTT telemetry from the page's clock-offset message.
	* @param rttMs - Round-trip time in milliseconds.
	*/
	recordRtt(rttMs) {
		this.lastRttMs = .8 * this.lastRttMs + .2 * rttMs;
	}
	/**
	* Feed the buffer-depth spread the worklet already computes, as a jitter proxy.
	* @param spreadMs - Peak-to-peak buffer occupancy over the observation window.
	*/
	recordJitter(spreadMs) {
		if (!Number.isFinite(spreadMs) || spreadMs < 0) return;
		this.lastJitterMs = .9 * this.lastJitterMs + .1 * spreadMs;
	}
	/**
	* Evaluate one epoch from the decoder's own counters.
	*
	* @param received - packets decoded since the previous call.
	* @param lost - packets missing since the previous call.
	* @returns the updated summary, or `null` if the epoch was empty — an epoch
	*   with no packets at all is a stream that has not started or has stopped,
	*   and scoring it would report 100% loss for a link that is merely idle.
	*/
	recordEpoch(received, lost) {
		const total = received + lost;
		if (total === 0 || received === 0) return null;
		const lossRatePercent = lost / total * 100;
		this.lastLossRate = lossRatePercent;
		if (lossRatePercent === 0 && this.lastJitterMs <= 2 && this.lastRttMs <= 50) this.pqs = Math.min(1, this.pqs + .02);
		else {
			const penalty = lossRatePercent * .2 + this.lastJitterMs * .01 + (this.lastRttMs > 100 ? .05 : 0);
			this.pqs = Math.max(0, this.pqs - penalty);
		}
		if (lossRatePercent > 5 || this.lastJitterMs > 20) this.pqs = Math.min(this.pqs, .2);
		this.hasReading = true;
		return this.getSummary();
	}
	getSummary() {
		return {
			pqs: Number(this.pqs.toFixed(2)),
			lossRatePercent: Number(this.lastLossRate.toFixed(2)),
			jitterMs: Number(this.lastJitterMs.toFixed(2)),
			rttMs: Number(this.lastRttMs.toFixed(2))
		};
	}
};
// src/audio-worklets/drain-budget.ts
/**
* RT-08: the per-quantum decode allowance for the playback worklet's packet ring.
*
* `pcm-player`'s `drainIPC()` runs inside `process()`, which has 2.67 ms of wall
* clock for 128 frames at 48 kHz. Every packet it takes off the ring costs an
* AEAD open, a header parse, an anti-replay check, a jitter-buffer insert and a
* PCM or Opus decode. The loop used to run until the ring was empty, so the work
* one render quantum had to do was whatever the producer happened to have queued.
*
* The producer is the *main thread* (`_playerRingBuffer.push()` in
* `main-receiver.ts`), which makes that quantity a function of main-thread
* scheduling rather than of the network: one long task elsewhere on the page — a
* layout, a GC, a framework render — and every packet that arrived behind it is
* pushed in a single macrotask. The next quantum inherits all of them, overruns
* its deadline, and the output underruns. The arrival of *more* audio is what
* produces the click.
*
* This bounds that. Leftovers wait for the next quantum, 2.67 ms later, which is
* well inside the jitter buffer's target headroom (30 ms by default, 1 ms in the
* `audiophile` profile — see `TARGET_HEADROOM`).
*
* It cannot throttle the stream. Credit accrues by at least `floor` every quantum
* — 8 packets per 2.67 ms, about 3,000 a second, against the ~840 a second the
* sender emits at its highest packet rate (UDP PCM at 48 kHz) and ~200 for Opus.
* Sustained arrival above the floor is a stream this machine cannot decode at all.
*
* The decode still belongs off the render thread. Moving it is a larger change,
* because the jitter buffer, PLC, DSP and ASRC live in the same Wasm kernel as
* the decoder and splitting them needs a second, decoded-PCM ring. This bounds
* the damage until then, and reports it: see `rateEwma`, `backlogBytes` and
* `flushes` in the worklet's telemetry message.
*/
var DrainBudget = class {
	/** Packets always permitted, however little credit has accrued. */
	floor;
	/** Accrued allowance, in packets. */
	credit = 0;
	/** Arrivals per quantum, smoothed. The ceiling is derived from this. */
	rateEwma = 0;
	/** Times a backlog past half the ring forced an unbounded pass. */
	flushes = 0;
	/** Bytes left on the ring after the last pass. Zero in a healthy stream. */
	backlogBytes = 0;
	flushing = false;
	constructor(floor = 8) {
		this.floor = floor;
	}
	/**
	* The number of packets this quantum may decode.
	*
	* Returns `Infinity` once the backlog passes half the ring: at that point the
	* producer is about to overwrite packets this side has not decoded yet, and a
	* lost packet costs more than a late quantum. Reaching it means the stream was
	* already interrupted, and the work is bounded by the ring's capacity anyway.
	*/
	begin(backlogBytes, ringCapacity) {
		this.backlogBytes = backlogBytes;
		if (backlogBytes * 2 >= ringCapacity) {
			this.flushing = true;
			this.flushes++;
			return 1e400;
		}
		this.flushing = false;
		const ceiling = Math.max(this.floor * 2, this.rateEwma * 8);
		this.credit = Math.min(this.credit + this.floor + this.rateEwma, ceiling);
		return Math.max(this.floor, this.credit);
	}
	/**
	* Record what the quantum actually did. `backlogBytes` is what remains on the
	* ring afterwards.
	*
	* A flush is a recovery pass, not a measurement, so it neither earns credit
	* nor keeps it — and it does not feed `rateEwma` either. Draining a thousand
	* packets in one pass is not evidence that a thousand a quantum are arriving,
	* and letting it count as such would raise `ceiling` by an order of magnitude
	* for the next ~100 quanta: the bound would come off exactly when the render
	* thread has just demonstrated it cannot keep up.
	*/
	end(drained, backlogBytes) {
		if (this.flushing) this.credit = 0;
		else {
			this.credit = Math.max(0, this.credit - drained);
			this.rateEwma = this.rateEwma * .99 + drained * .01;
		}
		this.backlogBytes = backlogBytes;
	}
};
// src/audio-worklets/pcm-player.ts
var HighFidelityPCMPlayer = class extends AudioWorkletProcessor {
	sampleRateVal;
	streamSampleRate;
	scale;
	BUFFER_SIZE;
	useWasm;
	fatKernel;
	dspMemory;
	outViewL;
	outViewR;
	sharedBuffer;
	sharedPointers;
	sharedPayload;
	idxWriteHead;
	idxReadTail;
	pathCoordinator;
	profile;
	TARGET_HEADROOM;
	smoothedCount;
	framesSinceReport;
	framesSinceJitterUpdate;
	lastDroppedPackets;
	lastOutOfOrder;
	baseHeadroom;
	profileHeadroom;
	jitterStats;
	outputGain;
	clockOffsetMs;
	roomSyncOffsetMs;
	hasPerfClock;
	execMsEwma;
	appliedPpm;
	lastReportReceived;
	lastReportDropped;
	_prefixScratch;
	_prefixView;
	_destScratch;
	_drain;
	constructor() {
		super();
		this.sampleRateVal = typeof sampleRate !== "undefined" ? sampleRate : 48e3;
		this.streamSampleRate = 48e3;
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
		this.framesSinceJitterUpdate = 0;
		this.lastDroppedPackets = 0;
		this.lastOutOfOrder = 0;
		this.baseHeadroom = this.TARGET_HEADROOM;
		this.profileHeadroom = this.TARGET_HEADROOM;
		this.jitterStats = null;
		this.outputGain = 1;
		this.clockOffsetMs = 0;
		this.roomSyncOffsetMs = 0;
		this.hasPerfClock = typeof performance !== "undefined" && typeof performance.now === "function";
		this.execMsEwma = 0;
		this.appliedPpm = 0;
		this.lastReportReceived = 0;
		this.lastReportDropped = 0;
		this._prefixScratch = /* @__PURE__ */ new Uint8Array(4);
		this._prefixView = new DataView(this._prefixScratch.buffer);
		this._destScratch = /* @__PURE__ */ new Uint8Array(4096);
		this._drain = new DrainBudget(8);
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
	_updateStreamRate(packet) {
		if (packet.byteLength >= 32 && packet[0] === 144 && packet[1] === 96) {
			const rate = new DataView(packet.buffer, packet.byteOffset, packet.byteLength).getUint32(28, true);
			if (rate >= 8e3 && rate <= 384e3 && rate !== this.streamSampleRate) this.streamSampleRate = rate;
		}
	}
	handleMessage(e) {
		const data = e.data;
		if (!data) return;
		if (data instanceof ArrayBuffer) {
			if (this.useWasm && this.fatKernel) {
				const u8 = new Uint8Array(data);
				this._updateStreamRate(u8);
				this.fatKernel.push_packet(u8);
			}
			return;
		}
		if (data.type === "init-dsp-kernel" || data.command === "init-dsp-kernel") {
			if (data.wasmBytes || data.command === "init-dsp-kernel") try {
				const wasmModule = initSync(data.wasmBytes);
				this.dspMemory = wasmModule.memory;
				this.fatKernel = new FatKernel(this.BUFFER_SIZE);
				this.useWasm = true;
				this.refreshViews(true);
				this.fatKernel.set_sample_rate(this.sampleRateVal);
				if (data.cryptoKey) this.fatKernel.set_crypto_key(data.cryptoKey);
				if (data.firEnabled !== void 0) this.fatKernel.set_fir_enabled(data.firEnabled);
			} catch (e) {
				console.error("WASM FatKernel init failed:", e);
				this.useWasm = false;
			}
		} else if (data.type === "set-e2ee-key" || data.command === "set-e2ee-key") {
			if (data.key) this.fatKernel?.set_crypto_key(data.key);
		} else if (data.type === "sab-handoff" || data.type === "INIT_SHARED_BUFFER") {
			this.sharedBuffer = data.sharedBuffer;
			this.sharedPointers = new Uint32Array(this.sharedBuffer, 0, 64);
			this.sharedPayload = new Uint8Array(this.sharedBuffer, 256);
		} else if (data.type === "set-profile" || data.command === "set-profile") {
			this.profile = data.profile;
			const rates = {
				"audiophile": 128,
				"studio": 240,
				"low_latency": 960,
				"standard": 2400,
				"robust": 7200,
				"auto": 1440
			};
			this.TARGET_HEADROOM = (rates[this.profile] || 2400) * this.scale;
			const askedMs = Number(data.targetMs);
			if (Number.isFinite(askedMs) && askedMs > 0) {
				const RENDER_QUANTUM = 128;
				const asked = Math.round(askedMs / 1e3 * sampleRate);
				this.TARGET_HEADROOM = Math.max(RENDER_QUANTUM, asked);
			}
			this.baseHeadroom = this.TARGET_HEADROOM;
			this.profileHeadroom = this.TARGET_HEADROOM;
			if (this.useWasm && this.fatKernel && data.key) this.fatKernel.set_crypto_key(data.key);
		} else if (data.type === "reset" || data.command === "reset") {
			this.smoothedCount = this.TARGET_HEADROOM;
			this.jitterStats = null;
			this.framesSinceJitterUpdate = 0;
			this.pathCoordinator.resetSequence();
		} else if (data.type === "reset-sequence" || data.command === "reset-sequence") this.pathCoordinator.resetSequence();
		else if (data.type === "room-correction" || data.type === "fir-correction") {
			if (this.useWasm && this.fatKernel) {
				this.fatKernel.set_fir_enabled(data.enabled || data.firEnabled);
				if (data.tapsL && data.tapsR) this.fatKernel.set_fir_taps(data.tapsL, data.tapsR);
			}
		} else if (data.type === "ab" || data.command === "ab" || data.buffer) {
			const packet = data.ab || data.buffer;
			if (this.useWasm && this.fatKernel && packet) {
				const u8 = new Uint8Array(packet);
				this._updateStreamRate(u8);
				this.fatKernel.push_packet(u8);
			}
		} else if (data.type === "set-room-sync-offset" || data.command === "set-room-sync-offset") this.roomSyncOffsetMs = Number(data.offsetMs) || 0;
		else if (data.type === "set-clock-offset" || data.command === "set-clock-offset") {
			this.clockOffsetMs = Number(data.offsetMs) || 0;
			const rtt = Number(data.rttMs);
			if (Number.isFinite(rtt) && rtt > 0) this.pathCoordinator.recordRtt(rtt);
		} else if (data.type === "set-gain" || data.command === "set-gain") {
			const g = Number(data.gain);
			this.outputGain = Number.isFinite(g) ? Math.max(0, Math.min(4, g)) : 1;
		}
	}
	drainIPC() {
		if (!this.sharedBuffer || !this.sharedPointers || !this.sharedPayload || !this.useWasm || !this.fatKernel) return;
		const writeHead = Atomics.load(this.sharedPointers, this.idxWriteHead);
		let readTail = Atomics.load(this.sharedPointers, this.idxReadTail);
		const ringCapacity = this.sharedPayload.length;
		const prefix = this._prefixScratch;
		const prefixView = this._prefixView;
		const allowance = this._drain.begin(writeHead - readTail >>> 0, ringCapacity);
		let drained = 0;
		while (writeHead - readTail >>> 0 >= 4) {
			if (drained >= allowance) break;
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
			this._updateStreamRate(dest);
			this.fatKernel.push_packet(dest);
			drained++;
		}
		this._drain.end(drained, writeHead - readTail >>> 0);
	}
	process(_inputs, outputs, _parameters) {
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
			if (!this.jitterStats) this.jitterStats = {
				history: /* @__PURE__ */ new Float32Array(300),
				idx: 0,
				count: 0
			};
			this.jitterStats.history[this.jitterStats.idx] = buffered;
			this.jitterStats.idx = (this.jitterStats.idx + 1) % 300;
			if (this.jitterStats.count < 300) this.jitterStats.count++;
			const dropped = this.fatKernel.get_dropped_packets();
			const outOfOrder = this.fatKernel.get_out_of_order_packets();
			const lossEvents = dropped - this.lastDroppedPackets + (outOfOrder - this.lastOutOfOrder);
			this.lastDroppedPackets = dropped;
			this.lastOutOfOrder = outOfOrder;
			const defaultHeadroom = this.profileHeadroom || 1440 * this.scale;
			if (lossEvents > 0) this.baseHeadroom = Math.min(this.baseHeadroom + 480 * this.scale * lossEvents, 7200 * this.scale);
			else {
				const excess = this.baseHeadroom - defaultHeadroom;
				if (excess > 0) {
					const relative = excess * (128 / this.sampleRateVal / 2);
					this.baseHeadroom = Math.max(defaultHeadroom, this.baseHeadroom - Math.max(relative, 1 * this.scale));
				}
			}
			this.framesSinceJitterUpdate++;
			if (this.framesSinceJitterUpdate >= 60 && this.jitterStats.count > 50) {
				this.framesSinceJitterUpdate = 0;
				let jMin = this.jitterStats.history[0];
				let jMax = this.jitterStats.history[0];
				for (let i = 1; i < this.jitterStats.count; i++) {
					const val = this.jitterStats.history[i];
					if (val < jMin) jMin = val;
					if (val > jMax) jMax = val;
				}
				const jitterVariance = jMax - jMin;
				this.pathCoordinator.recordJitter(jitterVariance * 1e3 / this.sampleRateVal);
				const maxTarget = Math.min(this.baseHeadroom * 2, 7200 * this.scale);
				let dynamicTarget = this.baseHeadroom + jitterVariance * 1.25;
				dynamicTarget = Math.max(this.baseHeadroom, Math.min(dynamicTarget, maxTarget));
				this.TARGET_HEADROOM = this.TARGET_HEADROOM * .95 + dynamicTarget * .05;
			}
			let alpha = this.profile === "audiophile" || this.profile === "studio" || this.profile === "low_latency" ? .05 : .012;
			this.smoothedCount = (1 - alpha) * this.smoothedCount + alpha * buffered;
			const baseRatio = this.streamSampleRate > 0 && this.sampleRateVal > 0 ? this.streamSampleRate / this.sampleRateVal : 1;
			const syncTrimFrames = this.roomSyncOffsetMs * this.streamSampleRate / 1e3;
			const effectiveTarget = Math.max(128, this.TARGET_HEADROOM + syncTrimFrames);
			const isStudio = this.profile === "studio" || this.profile === "audiophile";
			const t0 = this.hasPerfClock ? performance.now() : 0;
			const appliedRatio = this.fatKernel.read_audio_block(frameCount, this.smoothedCount, effectiveTarget, baseRatio, isStudio);
			if (this.hasPerfClock) this.execMsEwma = this.execMsEwma * .95 + (performance.now() - t0) * .05;
			if (Number.isFinite(appliedRatio) && appliedRatio > 0 && baseRatio > 0) this.appliedPpm = (appliedRatio / baseRatio - 1) * 1e6;
			const gain = this.outputGain;
			if (gain === 1) {
				if (hasStereoOutput) for (let i = 0; i < frameCount; i++) {
					outL[i] = this.outViewL[i];
					outR[i] = this.outViewR[i];
				}
				else for (let i = 0; i < frameCount; i++) outL[i] = this.outViewL[i];
			} else if (hasStereoOutput) for (let i = 0; i < frameCount; i++) {
				outL[i] = this.outViewL[i] * gain;
				outR[i] = this.outViewR[i] * gain;
			}
			else for (let i = 0; i < frameCount; i++) outL[i] = this.outViewL[i] * gain;
			this.framesSinceReport += frameCount;
			if (this.framesSinceReport >= this.sampleRateVal * .5) {
				this.framesSinceReport = 0;
				const frameMs = 1e3 / this.sampleRateVal;
				const rxTotal = this.fatKernel.received_packets;
				const dropTotal = this.fatKernel.dropped_packets;
				const qos = this.pathCoordinator.recordEpoch(Math.max(0, rxTotal - this.lastReportReceived), Math.max(0, dropTotal - this.lastReportDropped));
				this.lastReportReceived = rxTotal;
				this.lastReportDropped = dropTotal;
				this.port.postMessage({
					type: "telemetry",
					bufferMs: +(buffered * frameMs).toFixed(1),
					targetMs: +(this.TARGET_HEADROOM * frameMs).toFixed(1),
					smoothedMs: +(this.smoothedCount * frameMs).toFixed(1),
					driftPpm: Math.round(this.appliedPpm),
					profile: this.profile,
					sampleRate: this.sampleRateVal,
					underruns: this.fatKernel.get_underruns(),
					droppedPackets: this.fatKernel.dropped_packets,
					concealedFrames: this.fatKernel.get_concealed_frames(),
					replayedPackets: this.fatKernel.replayed_packets,
					outOfOrderPackets: this.fatKernel.out_of_order_packets,
					receivedPackets: this.fatKernel.received_packets,
					truePeakDb: +this.fatKernel.get_true_peak_db().toFixed(1),
					tpL: +this.fatKernel.get_true_peak_l_db().toFixed(1),
					tpR: +this.fatKernel.get_true_peak_r_db().toFixed(1),
					drainRate: +this._drain.rateEwma.toFixed(2),
					drainBacklogBytes: this._drain.backlogBytes,
					drainFlushes: this._drain.flushes,
					outputGain: this.outputGain,
					clockOffsetMs: this.clockOffsetMs,
					roomSyncOffsetMs: this.roomSyncOffsetMs,
					...this.hasPerfClock ? {
						executionMs: +this.execMsEwma.toFixed(2),
						loadPercentage: Math.round(this.execMsEwma / (frameCount * frameMs) * 100)
					} : {},
					...qos ? {
						pqs: qos.pqs,
						linkLossPercent: qos.lossRatePercent,
						linkJitterMs: qos.jitterMs,
						linkRttMs: qos.rttMs
					} : {}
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
