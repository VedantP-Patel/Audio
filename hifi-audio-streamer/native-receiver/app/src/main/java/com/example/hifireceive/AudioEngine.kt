package com.example.hifireceive

class AudioEngine {
    companion object {
        var isNativeLoaded = false
        init {
            try {
                // C5 FIX: Added try/catch. Without this, a missing .so causes a hard
                // UnsatisfiedLinkError crash at class load time with no useful context.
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
    private external fun setSpatializerEnabledNative(handle: Long, enabled: Boolean)
    private external fun setLoudnessNormalizerEnabledNative(handle: Long, enabled: Boolean)
    private external fun setMinBufferFrames(handle: Long, frames: Int)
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
            setMinBufferFrames(handle, frames)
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
