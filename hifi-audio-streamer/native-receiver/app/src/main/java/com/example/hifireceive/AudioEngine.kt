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
        title = "Smart (Adaptive AI)",
        subtitle = "Intelligent dynamic auto-tuning for volume leveling, dialogue clarity & balanced bass.",
        bufferMs = 18,
        badge = "Smart AI",
        isLipSync = true,
        normalizer = true,
        spatializer = true,
        eqGains = floatArrayOf(2.0f, 2.5f, 1.5f, 0.0f, 0.0f, 1.0f, 1.5f, 2.0f, 2.5f, 2.0f)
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
        title = "Ultra Zero-Lag (USB/Direct)",
        subtitle = "Absolute minimum 8ms buffer. Use ONLY with USB tethering or PC Mobile Hotspot.",
        bufferMs = 8,
        badge = "8ms Ultra",
        isLipSync = true,
        normalizer = false,
        spatializer = true,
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

    private external fun startEngineNative(ip: String): Long
    private external fun stopEngineNative(handle: Long)
    private external fun setVolumeNative(handle: Long, volume: Float)
    private external fun setEqGainsNative(handle: Long, gains: FloatArray, enabled: Boolean)
    private external fun setDspModeNative(handle: Long, eqMode: Int)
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
            
            setEqGainsNative(handle, mode.eqGains, true)
        }
    }

    fun setCustomBufferMs(handle: Long, ms: Int) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed || handle == 0L) return
            setTargetBufferMs(handle, ms.coerceIn(5, 200))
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
    private external fun setEncryptionKeyNative(handle: Long, keyHex: String)
    private external fun resetJitterTargetNative(handle: Long)

    private val lock = Any()
    private var isDestroyed = false
    private var engineHandle = 0L

    fun startEngine(ip: String): Long {
        synchronized(lock) {
            if (!isNativeLoaded || engineHandle != 0L) return engineHandle
            isDestroyed = false
            engineHandle = startEngineNative(ip)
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

    fun setVolume(handle: Long, volume: Float) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            setVolumeNative(handle, volume)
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

    fun setEncryptionKey(handle: Long, keyHex: String) {
        synchronized(lock) {
            if (!isNativeLoaded || isDestroyed) return
            setEncryptionKeyNative(handle, keyHex)
        }
    }
}
