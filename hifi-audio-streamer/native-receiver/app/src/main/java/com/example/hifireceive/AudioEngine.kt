package com.example.hifireceive

enum class AudioMode(
    val title: String,
    val subtitle: String,
    val bufferMs: Int,
    val badge: String,
    val isLipSync: Boolean,
    val normalizer: Boolean,
    val spatializer: Boolean,
    val eqGains: FloatArray
) {
    SMART(
        title = "Smart (Pure Wireless)",
        subtitle = "Clean bit-accurate wireless output with flat neutral response and low-jitter buffering.",
        bufferMs = 12,
        badge = "Pure Wireless",
        isLipSync = true,
        normalizer = false,
        spatializer = false,
        eqGains = floatArrayOf(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f)
    ),
    MUSIC(
        title = "Music (Studio Hi-Fi)",
        subtitle = "Pure uncompressed acoustic clarity, warm mid-range, deep punchy lows & wide stereo imaging.",
        bufferMs = 50,
        badge = "Studio Hi-Fi",
        isLipSync = false,
        normalizer = false,
        spatializer = false,
        eqGains = floatArrayOf(3.0f, 2.5f, 1.0f, 0.0f, 0.0f, 0.5f, 1.0f, 2.0f, 3.0f, 3.5f)
    ),
    MOVIE(
        title = "Movie & Cinema",
        subtitle = "Minimal lip-sync latency (~20ms), dynamic dialogue isolation, and 3D immersive cinema surround soundstage.",
        bufferMs = 18,
        badge = "~20ms Cinema",
        isLipSync = true,
        normalizer = true,
        spatializer = true,
        eqGains = floatArrayOf(4.0f, 3.5f, 2.0f, 0.0f, 1.0f, 3.0f, 3.5f, 2.0f, 2.5f, 3.0f)
    ),
    GAMING(
        title = "Gaming (Positional Audio)",
        subtitle = "Ultra-low ~15ms end-to-end latency, elevated footstep & gunshot cues (2-6kHz) with reduced boominess.",
        bufferMs = 15,
        badge = "~15ms Gaming",
        isLipSync = true,
        normalizer = false,
        spatializer = true,
        eqGains = floatArrayOf(-1.0f, 0.0f, 1.0f, 0.5f, 1.5f, 3.0f, 4.5f, 4.0f, 3.0f, 1.5f)
    ),
    COMMUNICATION(
        title = "Communication & Voice",
        subtitle = "Crystal-clear speech intelligibility, low-end rumble suppression (<150Hz) and ambient noise isolation.",
        bufferMs = 15,
        badge = "Voice Isolation",
        isLipSync = true,
        normalizer = true,
        spatializer = false,
        eqGains = floatArrayOf(-6.0f, -4.0f, -2.0f, 1.0f, 3.0f, 4.5f, 5.0f, 3.5f, 1.0f, -2.0f)
    ),
    ULTRA_USB(
        title = "Bit-Perfect (Zero DSP)",
        subtitle = "Absolute minimum 3ms buffer. All DSP bypassed. True Bit-Perfect path.",
        bufferMs = 3,
        badge = "Bit-Perfect",
        isLipSync = true,
        normalizer = false,
        spatializer = false,
        eqGains = floatArrayOf(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f)
    )
}

class AudioEngine {
    companion object {
        var isNativeLoaded = false
        init {
            try {
                System.loadLibrary("c++_shared")
                System.loadLibrary("hifi_receive_core")
                isNativeLoaded = true
            } catch (e: UnsatisfiedLinkError) {
                android.util.Log.e("AudioEngine", "Failed to load native libraries. Is c++_shared.so packaged?", e)
            }
        }
    }

    private external fun startEngineNative(ip: String, pin: String): Long
    private external fun stopEngineNative(handle: Long)
    private external fun setVolumeNative(handle: Long, volume: Float)
    private external fun setEqGainsNative(handle: Long, gains: FloatArray, enabled: Boolean)
    private external fun setDspModeNative(handle: Long, eqMode: Int)
    private external fun setAudioProfileNative(handle: Long, profile: Int)
    private external fun setSpatializerEnabledNative(handle: Long, enabled: Boolean)
    private external fun setLoudnessNormalizerEnabledNative(handle: Long, enabled: Boolean)
    private external fun setTargetBufferMs(handle: Long, ms: Int)
    private external fun isDsdActiveNative(handle: Long): Boolean
    private external fun getConnectionStateNative(handle: Long): Int
    private external fun getVisualizerDataNative(handle: Long): Float
    private external fun getFftSpectrumDataNative(handle: Long, output: FloatArray)
    private external fun getStreamStatsNative(handle: Long, output: FloatArray)
    
    private external fun rebuildAudioStreamNative(handle: Long, newSampleRate: Int)
    
    fun rebuildAudioStream(newSampleRate: Int) {
        if (engineHandle != 0L) {
            rebuildAudioStreamNative(engineHandle, newSampleRate)
        }
    }

    fun setAudioMode(handle: Long, mode: AudioMode) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || handle == 0L) return
            setTargetBufferMs(handle, mode.bufferMs)
            setLoudnessNormalizerEnabledNative(handle, mode.normalizer)
            setSpatializerEnabledNative(handle, mode.spatializer)
            
            // Map AudioMode to EqMode for DSP Engine
            // Always use 0 (IirMinimumPhase) because 2048-tap FIR truncates bass frequencies and causes severe distortion.
            val eqMode = 0
            setDspModeNative(handle, eqMode)
            
            val profileId = when(mode) {
                AudioMode.MUSIC -> 1
                AudioMode.MOVIE -> 2
                else -> 0
            }
            setAudioProfileNative(handle, profileId)
            
            // True zero-DSP bit-perfect fastpath: disable EQ calculations when in ULTRA_USB or when gains are all 0dB
            val eqEnabled = mode != AudioMode.ULTRA_USB && mode.eqGains.any { it != 0.0f }
            setEqGainsNative(handle, mode.eqGains, eqEnabled)
        }
    }

    fun setCustomBufferMs(handle: Long, ms: Int) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || handle == 0L) return
            setTargetBufferMs(handle, ms.coerceIn(3, 200))
        }
    }

    fun setVolume(handle: Long, volume: Float) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || handle == 0L) return
            setVolumeNative(handle, volume)
        }
    }

    private external fun getStreamSampleRateNative(handle: Long): Int
    private external fun getStreamBitDepthNative(handle: Long): Int
    private external fun discoverBroadcasterIpNative(): String
    private external fun setEncryptionKeyNative(handle: Long, keyHex: String): Boolean
    private external fun getSealedWithoutKeyCountNative(handle: Long): Int
    private external fun resetJitterTargetNative(handle: Long)

    private external fun setLatencyTraceEnabledNative(enabled: Boolean)
    private external fun getLatencyReportJsonNative(): String?
    private external fun getLatencyReportTableNative(): String?
    private external fun getStreamHealthJsonNative(handle: Long): String?

    /**
     * S1-1: arm or disarm the end-to-end latency trace.
     *
     * Takes no handle because the trace ring is process-global, like the stamp sites
     * that feed it — they live inside the packet parser and the Oboe callback, not on
     * the engine. Either edge clears the accumulated report, so a number always
     * belongs to one measurement run.
     *
     * Off by default. While disarmed every stamp site costs one relaxed atomic load
     * and no clock read, which is why this is safe to leave in a shipping build.
     */
    fun setLatencyTraceEnabled(enabled: Boolean) {
        if (!isNativeLoaded) return
        setLatencyTraceEnabledNative(enabled)
    }

    /**
     * The cumulative latency report as JSON, or null if the native side could not
     * produce one.
     *
     * Cumulative across the whole armed run rather than per-poll: a p99 over the
     * handful of packets since the last call is noise. Difference the `packets` field
     * between calls if a rate is wanted.
     */
    fun getLatencyReportJson(): String? {
        if (!isNativeLoaded) return null
        return getLatencyReportJsonNative()
    }

    /** The same report as a fixed-width table, for logs and text views. */
    fun getLatencyReportTable(): String? {
        if (!isNativeLoaded) return null
        return getLatencyReportTableNative()
    }

    private val lock = Any()
    private var isDestroyed = false
    private var engineHandle = 0L
    private external fun getAudioThreadIdNative(handle: Long): Int

    private val scope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.Default)

    /**
     * @param pin the session PIN shown by the broadcaster. The server relays
     *   unicast audio only to receivers that registered with a PIN belonging to
     *   a live room, so an empty PIN leaves this receiver on the multicast group
     *   alone — which is silent whenever multicast is filtered by the AP.
     */
    fun startEngine(context: android.content.Context, ip: String, pin: String): Long {
        synchronized(lock) {
            if (!isNativeLoaded || engineHandle != 0L) return engineHandle
            isDestroyed = false
            engineHandle = startEngineNative(ip, pin)


            return engineHandle
        }
    }

    fun stopEngine(handle: Long) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            stopEngineNative(handle)
            isDestroyed = true
            engineHandle = 0L
        }
    }



    @Suppress("unused")
    fun resetJitterTarget(handle: Long) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            resetJitterTargetNative(handle)
        }
    }

    fun setEqGains(handle: Long, gains: FloatArray, enabled: Boolean) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            setEqGainsNative(handle, gains, enabled)
        }
    }

    fun setSpatializerEnabled(handle: Long, enabled: Boolean) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            setSpatializerEnabledNative(handle, enabled)
        }
    }

    fun setLoudnessNormalizerEnabled(handle: Long, enabled: Boolean) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            setLoudnessNormalizerEnabledNative(handle, enabled)
        }
    }

    fun setJitterBufferFrames(handle: Long, frames: Int) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            setTargetBufferMs(handle, frames / 48)
        }
    }

    fun isDsdActive(handle: Long): Boolean {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return false
            return isDsdActiveNative(handle)
        }
    }

    fun getConnectionState(handle: Long): Int {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return 0
            return getConnectionStateNative(handle)
        }
    }

    fun getVisualizerData(handle: Long): Float {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return 0f
            return getVisualizerDataNative(handle)
        }
    }

    fun getFftSpectrumData(handle: Long, output: FloatArray) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            getFftSpectrumDataNative(handle, output)
        }
    }

    fun getStreamStats(handle: Long, output: FloatArray) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            getStreamStatsNative(handle, output)
        }
    }

    /**
     * C3/U2: everything the status strip shows, in one lock-free snapshot.
     *
     * Distinct from [getLatencyReportJson], which is an armed diagnostic rig that
     * clears on both arm edges and costs a clock read per stamp site while running.
     * This is always on: it reads atomics the ring and the reorder buffer maintain
     * unconditionally, so it is safe to poll once a second for the whole session.
     *
     * Returns null when there is no engine. `lossPerSec` is null until two snapshots
     * have been taken — one sample is not a rate, and a 0 there would claim a clean
     * link before one had been measured.
     */
    fun getStreamHealth(): StreamHealth? {
        val json = synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || engineHandle == 0L) return null
            getStreamHealthJsonNative(engineHandle)
        } ?: return null
        return StreamHealth.parse(json)
    }

    fun getStreamSampleRate(): Int {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || engineHandle == 0L) return 0
            return getStreamSampleRateNative(engineHandle)
        }
    }

    fun getStreamBitDepth(): String {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || engineHandle == 0L) return "Unknown"
            val tag = getStreamBitDepthNative(engineHandle)
            return when (tag) {
                0 -> "16-Bit PCM"
                2 -> "32-Bit PCM"
                3 -> "64-Bit Float"
                4 -> "24-Bit PCM"
                1 -> "32-Bit Float"
                else -> "Waiting for stream..."
            }
        }
    }

    fun discoverBroadcasterIp(): String {
        synchronized(lock) {
            if (!isNativeLoaded) return ""
            return discoverBroadcasterIpNative()
        }
    }

    /**
     * Install the per-room E2EE key, or clear it with an empty string.
     *
     * @param keyHex the 64 hex characters the broadcaster puts in the `#key=`
     *   fragment of the receiver link. Case and surrounding whitespace do not
     *   matter.
     * @return false if the string was not a usable key, in which case nothing was
     *   installed. The caller has to surface that: a receiver with no cipher drops
     *   sealed packets rather than playing ciphertext as noise, so a mistyped key
     *   sounds exactly like a stream that never arrived.
     */
    fun setEncryptionKey(handle: Long, keyHex: String): Boolean {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || handle == 0L) return false
            return setEncryptionKeyNative(handle, keyHex)
        }
    }

    /**
     * Packets discarded so far because they were sealed and no room key is set.
     *
     * Above zero the stream is arriving, encrypted, and being thrown away — which
     * sounds exactly like no stream at all, so the UI watches this to ask for the
     * key instead of leaving the listener staring at a connected engine.
     */
    fun getSealedWithoutKeyCount(handle: Long): Int {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || handle == 0L) return 0
            return getSealedWithoutKeyCountNative(handle)
        }
    }
}

/**
 * C3/U2: what the receive path is actually doing, as the UI reads it.
 *
 * Mirrors `hifi_core::health::StreamHealth`. Nullable [lossPerSec] is load-bearing:
 * the native side sends `null` until it has two samples to difference, and a UI that
 * coerced that to 0 would be claiming a clean link before measuring one — the defect
 * this whole item exists to remove.
 */
data class StreamHealth(
    val state: String,
    val playing: Boolean,
    val sampleRate: Int,
    val format: String,
    val bufferedMs: Double,
    val targetMs: Double,
    val stddevMs: Double,
    val driftPpm: Int,
    val packets: Long,
    val lostPackets: Long,
    val gapSkips: Long,
    val resyncs: Long,
    val maxDwellMs: Double,
    val droppedFrames: Long,
    val underruns: Long,
    val outputLatencyMs: Double,
    val syncErrorUs: Long,
    val groupDelayMs: Long,
    val lossPerSec: Double?
) {
    /** True once a stream is actually flowing, as opposed to merely connected. */
    val isLive: Boolean get() = state == "connected" && playing

    /**
     * One line for a status strip, with no fabricated figures: fields that have not
     * been measured say so.
     */
    fun summaryLine(): String {
        val rate = if (sampleRate > 0) "%.1f kHz".format(sampleRate / 1000.0) else "no stream"
        val loss = lossPerSec?.let { "%.1f lost/s".format(it) } ?: "measuring"
        return "$state · $format $rate · buffer %.1f ms (target %.0f) · $loss · $underruns underruns"
            .format(bufferedMs, targetMs)
    }

    /**
     * The narrowest honest rendering: what a phone status strip has room for.
     *
     * [summaryLine] runs to ~85 characters, which does not fit one line at a legible
     * size on a phone, and truncating it drops whichever field happens to be last.
     * Same rule as the long form — an unmeasured field prints as `—`, never as 0.
     */
    fun compactLine(): String {
        val rate = if (sampleRate > 0) "%.1fk".format(sampleRate / 1000.0) else "—"
        val loss = lossPerSec?.let { "%.1f/s".format(it) } ?: "—"
        return "$format $rate · %.0f/%.0fms · loss $loss · %d ur".format(bufferedMs, targetMs, underruns)
    }

    companion object {
        fun parse(json: String): StreamHealth? {            return try {
                val o = org.json.JSONObject(json)
                if (!o.has("state")) return null
                StreamHealth(
                    state = o.optString("state", "unknown"),
                    playing = o.optBoolean("playing", false),
                    sampleRate = o.optInt("sampleRate", 0),
                    format = o.optString("format", "unknown"),
                    bufferedMs = o.optDouble("bufferedMs", 0.0),
                    targetMs = o.optDouble("targetMs", 0.0),
                    stddevMs = o.optDouble("stddevMs", 0.0),
                    driftPpm = o.optInt("driftPpm", 0),
                    packets = o.optLong("packets", 0L),
                    lostPackets = o.optLong("lostPackets", 0L),
                    gapSkips = o.optLong("gapSkips", 0L),
                    resyncs = o.optLong("resyncs", 0L),
                    maxDwellMs = o.optDouble("maxDwellMs", 0.0),
                    droppedFrames = o.optLong("droppedFrames", 0L),
                    underruns = o.optLong("underruns", 0L),
                    outputLatencyMs = o.optDouble("outputLatencyMs", 0.0),
                    syncErrorUs = o.optLong("syncErrorUs", 0L),
                    groupDelayMs = o.optLong("groupDelayMs", 0L),
                    // `isNull` rather than a default, so "not measured yet" survives
                    // the crossing instead of arriving as a confident zero.
                    lossPerSec = if (o.isNull("lossPerSec")) null else o.optDouble("lossPerSec")
                )
            } catch (_: org.json.JSONException) {
                null
            }
        }
    }
}
