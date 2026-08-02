package com.example.hifireceive

class AudioEngine {
    companion object {
        init {
            try {
                // C5 FIX: Added try/catch. Without this, a missing .so causes a hard
                // UnsatisfiedLinkError crash at class load time with no useful context.
                System.loadLibrary("c++_shared")
                System.loadLibrary("hifi_receive_core")
            } catch (e: UnsatisfiedLinkError) {
                android.util.Log.e("AudioEngine", "Failed to load native libraries. Is c++_shared.so packaged?", e)
            }
        }
    }

    private external fun startEngineNative(ip: String, bitDepth: String): Long
    private external fun stopEngineNative(handle: Long)
    private external fun setVolumeNative(handle: Long, volume: Float)
    private external fun setEqGainsNative(handle: Long, gains: FloatArray, enabled: Boolean)
    private external fun setSpatializerEnabledNative(handle: Long, enabled: Boolean)
    private external fun setLoudnessNormalizerEnabledNative(handle: Long, enabled: Boolean)
    private external fun isDsdActiveNative(handle: Long): Boolean
    private external fun getConnectionStateNative(handle: Long): Int
    private external fun getVisualizerDataNative(handle: Long): Float
    private external fun getFftSpectrumDataNative(handle: Long, output: FloatArray)
    private external fun getStreamStatsNative(handle: Long, output: FloatArray)
    private external fun discoverBroadcasterIpNative(): String

    private val lock = Any()
    private var isDestroyed = false

    fun startEngine(ip: String, bitDepth: String): Long {
        synchronized(lock) {
            isDestroyed = false
            return startEngineNative(ip, bitDepth)
        }
    }

    fun stopEngine(handle: Long) {
        synchronized(lock) {
            if (isDestroyed) return
            stopEngineNative(handle)
            isDestroyed = true
        }
    }

    fun setVolume(handle: Long, volume: Float) {
        synchronized(lock) {
            if (isDestroyed) return
            setVolumeNative(handle, volume)
        }
    }

    fun setEqGains(handle: Long, gains: FloatArray, enabled: Boolean) {
        synchronized(lock) {
            if (isDestroyed) return
            setEqGainsNative(handle, gains, enabled)
        }
    }

    fun setSpatializerEnabled(handle: Long, enabled: Boolean) {
        synchronized(lock) {
            if (isDestroyed) return
            setSpatializerEnabledNative(handle, enabled)
        }
    }

    fun setLoudnessNormalizerEnabled(handle: Long, enabled: Boolean) {
        synchronized(lock) {
            if (isDestroyed) return
            setLoudnessNormalizerEnabledNative(handle, enabled)
        }
    }

    fun isDsdActive(handle: Long): Boolean {
        synchronized(lock) {
            if (isDestroyed) return false
            return isDsdActiveNative(handle)
        }
    }

    fun getConnectionState(handle: Long): Int {
        synchronized(lock) {
            if (isDestroyed) return 0
            return getConnectionStateNative(handle)
        }
    }

    fun getVisualizerData(handle: Long): Float {
        synchronized(lock) {
            if (isDestroyed) return 0f
            return getVisualizerDataNative(handle)
        }
    }

    fun getFftSpectrumData(handle: Long, output: FloatArray) {
        synchronized(lock) {
            if (isDestroyed) return
            getFftSpectrumDataNative(handle, output)
        }
    }

    fun getStreamStats(handle: Long, output: FloatArray) {
        synchronized(lock) {
            if (isDestroyed) return
            getStreamStatsNative(handle, output)
        }
    }

    fun discoverBroadcasterIp(): String {
        return discoverBroadcasterIpNative() // No handle required, blocks for 3s, safe to run unlocked
    }
}
