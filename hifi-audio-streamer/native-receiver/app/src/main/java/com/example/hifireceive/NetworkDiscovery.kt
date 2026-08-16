package com.example.hifireceive

import android.content.Context
import android.net.wifi.WifiManager
import android.util.Log
import kotlinx.coroutines.*
import java.net.InetSocketAddress
import java.net.Socket

object NetworkDiscovery {
    private const val TAG = "NetworkDiscovery"
    private const val PREFS_NAME = "hifi_prefs"
    private const val KEY_LAST_IP = "last_broadcaster_ip"

    fun getLastSavedIp(context: Context): String {
        return context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .getString(KEY_LAST_IP, "") ?: ""
    }

    fun saveLastIp(context: Context, ip: String) {
        if (ip.isNotBlank() && ip != "127.0.0.1") {
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_LAST_IP, ip.trim())
                .apply()
        }
    }

    suspend fun discoverBroadcaster(
        context: Context,
        audioEngine: AudioEngine,
        manualFallbackIp: String = ""
    ): String = withContext(Dispatchers.IO) {
        val wifiManager = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
        val multicastLock = wifiManager?.createMulticastLock("HiFiBroadcasterDiscovery")?.apply {
            setReferenceCounted(true)
            try { acquire() } catch (_: Exception) {}
        }

        try {
            // Tier 1: Check saved last IP or manual override first
            val savedIp = getLastSavedIp(context).ifBlank { manualFallbackIp }
            if (savedIp.isNotBlank() && isServerPortOpen(savedIp, 150)) {
                Log.i(TAG, "Fast-path connected to saved IP: $savedIp")
                return@withContext savedIp
            }

            // Tier 2: Check Gateway / DHCP Server IP (Common in Router / Hotspot setups)
            val dhcp = wifiManager?.dhcpInfo
            if (dhcp != null && dhcp.gateway != 0) {
                val gatewayIp = String.format(
                    "%d.%d.%d.%d",
                    dhcp.gateway and 0xFF,
                    (dhcp.gateway shr 8) and 0xFF,
                    (dhcp.gateway shr 16) and 0xFF,
                    (dhcp.gateway shr 24) and 0xFF
                )
                if (!isLocalSelfIp(gatewayIp) && isServerPortOpen(gatewayIp, 200)) {
                    Log.i(TAG, "Discovered broadcaster at gateway host: $gatewayIp")
                    saveLastIp(context, gatewayIp)
                    return@withContext gatewayIp
                }
            }

            // Tier 3: Native UDP broadcast sniffing & mDNS
            val nativeFound = withTimeoutOrNull(1200) {
                val ip = audioEngine.discoverBroadcasterIp()
                if (ip.isNotBlank() && !isLocalSelfIp(ip) && isServerPortOpen(ip, 200)) ip else null
            }
            if (!nativeFound.isNullOrBlank()) {
                Log.i(TAG, "Discovered broadcaster via UDP/mDNS: $nativeFound")
                saveLastIp(context, nativeFound)
                return@withContext nativeFound
            }

            // Tier 4: Parallel Subnet Sweep across local network interfaces
            val localPrefixes = getAllLocalSubnetPrefixes()
            for (prefix in localPrefixes) {
                val sweepResult = withTimeoutOrNull(1500) {
                    val jobs = (1..254).map { host ->
                        val target = "$prefix$host"
                        async(Dispatchers.IO) {
                            if (!isLocalSelfIp(target) && isServerPortOpen(target, 200)) {
                                target
                            } else {
                                null
                            }
                        }
                    }
                    jobs.firstNotNullOfOrNull { it.await() }
                }

                if (!sweepResult.isNullOrBlank()) {
                    Log.i(TAG, "Discovered broadcaster via subnet sweep on $prefix*: $sweepResult")
                    saveLastIp(context, sweepResult)
                    return@withContext sweepResult
                }
            }

            // Fallback to saved or hardcoded default
            val finalFallback = if (savedIp.isNotBlank() && !isLocalSelfIp(savedIp)) savedIp else "10.39.12.236"
            Log.w(TAG, "Discovery timed out, using fallback: $finalFallback")
            return@withContext finalFallback
        } finally {
            try {
                if (multicastLock?.isHeld == true) multicastLock.release()
            } catch (_: Exception) {}
        }
    }

    private fun isServerPortOpen(ip: String, timeoutMs: Int): Boolean {
        if (ip.isBlank() || ip == "127.0.0.1" || isLocalSelfIp(ip)) return false
        for (port in intArrayOf(3001, 3000, 3002)) {
            if (isPortOpen(ip, port, timeoutMs)) return true
        }
        return false
    }

    private fun isLocalSelfIp(ip: String): Boolean {
        if (ip == "127.0.0.1" || ip == "localhost" || ip == "::1") return true
        return try {
            val interfaces = java.net.NetworkInterface.getNetworkInterfaces() ?: return false
            for (iface in interfaces) {
                for (addr in iface.inetAddresses) {
                    if (addr.hostAddress == ip || addr.hostAddress?.startsWith(ip) == true) return true
                }
            }
            false
        } catch (_: Exception) {
            false
        }
    }

    private fun getAllLocalSubnetPrefixes(): List<String> {
        val prefixes = mutableListOf<String>()
        try {
            val interfaces = java.net.NetworkInterface.getNetworkInterfaces() ?: return prefixes
            for (iface in interfaces) {
                if (iface.isLoopback || !iface.isUp) continue
                for (addr in iface.inetAddresses) {
                    val host = addr.hostAddress ?: continue
                    if (host.contains(".") && !host.startsWith("127.")) {
                        val prefix = host.substringBeforeLast(".") + "."
                        if (!prefixes.contains(prefix)) {
                            prefixes.add(prefix)
                        }
                    }
                }
            }
        } catch (_: Exception) {}
        return prefixes
    }

    private fun isPortOpen(ip: String, port: Int, timeoutMs: Int): Boolean {
        return try {
            Socket().use { socket ->
                socket.connect(InetSocketAddress(ip, port), timeoutMs)
                true
            }
        } catch (_: Exception) {
            false
        }
    }
}
