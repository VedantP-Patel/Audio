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

    external fun startEngine(ip: String, bitDepth: String): Long
    external fun stopEngine(handle: Long)
    external fun setVolume(handle: Long, volume: Float)
    external fun setEqGains(handle: Long, gains: FloatArray, enabled: Boolean)
    external fun setSpatializerEnabled(handle: Long, enabled: Boolean)
    external fun setLoudnessNormalizerEnabled(handle: Long, enabled: Boolean)
    external fun isDsdActive(handle: Long): Boolean
    external fun getConnectionState(handle: Long): Int
    external fun getVisualizerData(handle: Long): Float
    // H5 FIX: Use pre-allocated arrays passed from Kotlin to eliminate per-frame GC allocations
    external fun getFftSpectrumData(handle: Long, output: FloatArray)
    external fun getStreamStats(handle: Long, output: FloatArray)
    // Scans the local network for a HiFi broadcaster via UDP multicast.
    // Blocks for up to 3 seconds; returns the broadcaster IP string or "" if not found.
    // Must be called on a background thread (use Dispatchers.IO coroutine).
    external fun discoverBroadcasterIp(): String
}
