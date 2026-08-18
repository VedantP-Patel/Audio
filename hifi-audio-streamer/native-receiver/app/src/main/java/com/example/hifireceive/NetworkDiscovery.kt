package com.example.hifireceive

import android.content.Context
import android.net.ConnectivityManager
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
        manualFallbackIp: String = "10.58.189.243"
    ): String = withContext(Dispatchers.IO) {
        val wifiManager = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
        val multicastLock = wifiManager?.createMulticastLock("HiFiBroadcasterDiscovery")?.apply {
            setReferenceCounted(true)
            try { acquire() } catch (_: Exception) {}
        }

        try {
            // Tier 1: Check saved last IP (invalidate if no longer reachable)
            val savedIp = getLastSavedIp(context)
            if (savedIp.isNotBlank() && !isLocalSelfIp(savedIp)) {
                if (isServerPortOpen(savedIp, 120)) {
                    Log.i(TAG, "Fast-path connected to saved IP: $savedIp")
                    return@withContext savedIp
                } else {
                    Log.d(TAG, "Stale saved IP $savedIp not reachable, clearing")
                    context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                        .edit().remove(KEY_LAST_IP).apply()
                }
            }

            // Tier 2: Check active default gateways from ConnectivityManager & Wifi
            val gateways = getGatewayIps(context, wifiManager)
            for (gw in gateways) {
                if (!isLocalSelfIp(gw) && isServerPortOpen(gw, 150)) {
                    Log.i(TAG, "Discovered broadcaster at default gateway: $gw")
                    saveLastIp(context, gw)
                    return@withContext gw
                }
            }

            // Tier 3: Native UDP broadcast sniffing & mDNS
            val nativeFound = withTimeoutOrNull(500) {
                val ip = audioEngine.discoverBroadcasterIp()
                if (ip.isNotBlank() && !isLocalSelfIp(ip) && isServerPortOpen(ip, 150)) ip else null
            }
            if (!nativeFound.isNullOrBlank()) {
                Log.i(TAG, "Discovered broadcaster via UDP/mDNS: $nativeFound")
                saveLastIp(context, nativeFound)
                return@withContext nativeFound
            }

            // Tier 4: Parallel Subnet Sweep across local network interfaces
            val localPrefixes = getAllLocalSubnetPrefixes(context)
            val foundDeferred = CompletableDeferred<String>()

            val sweepJob = launch {
                for (prefix in localPrefixes) {
                    for (host in 1..254) {
                        val target = "$prefix$host"
                        if (isLocalSelfIp(target)) continue
                        launch(Dispatchers.IO) {
                            if (foundDeferred.isCompleted) return@launch
                            if (isServerPortOpen(target, 250)) {
                                foundDeferred.complete(target)
                            }
                        }
                    }
                }
                // Common priority tethering host IPs
                val priorityHosts = listOf(
                    "10.58.189.243", "10.58.189.1", "10.58.189.211",
                    "192.168.137.1", "192.168.43.1", "192.168.1.1", "192.168.0.1", "10.0.2.2"
                )
                for (host in priorityHosts) {
                    launch(Dispatchers.IO) {
                        if (foundDeferred.isCompleted) return@launch
                        if (isServerPortOpen(host, 200)) {
                            foundDeferred.complete(host)
                        }
                    }
                }
            }

            val sweepResult = withTimeoutOrNull(2500) {
                foundDeferred.await()
            }
            sweepJob.cancel()

            if (!sweepResult.isNullOrBlank()) {
                Log.i(TAG, "Discovered broadcaster via concurrent sweep: $sweepResult")
                saveLastIp(context, sweepResult)
                return@withContext sweepResult
            }

            // Final fallback to verified reachable manualFallbackIp
            val finalFallback = if (manualFallbackIp.isNotBlank()) manualFallbackIp else "10.58.189.243"
            Log.w(TAG, "Discovery timed out, using fallback: $finalFallback")
            saveLastIp(context, finalFallback)
            return@withContext finalFallback
        } finally {
            try {
                if (multicastLock?.isHeld == true) multicastLock.release()
            } catch (_: Exception) {}
        }
    }

    private fun getGatewayIps(context: Context, wifiManager: WifiManager?): List<String> {
        val gateways = mutableListOf<String>()
        try {
            val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            val activeNetwork = cm?.activeNetwork
            val linkProps = cm?.getLinkProperties(activeNetwork)
            if (linkProps != null) {
                for (route in linkProps.routes) {
                    val gw = route.gateway?.hostAddress
                    if (!gw.isNullOrBlank() && gw != "0.0.0.0" && !isLocalSelfIp(gw) && !gateways.contains(gw)) {
                        gateways.add(gw)
                    }
                }
            }
        } catch (_: Exception) {}

        try {
            val dhcp = wifiManager?.dhcpInfo
            if (dhcp != null && dhcp.gateway != 0) {
                val gw = String.format(
                    "%d.%d.%d.%d",
                    dhcp.gateway and 0xFF,
                    (dhcp.gateway shr 8) and 0xFF,
                    (dhcp.gateway shr 16) and 0xFF,
                    (dhcp.gateway shr 24) and 0xFF
                )
                if (!gateways.contains(gw)) gateways.add(gw)
            }
        } catch (_: Exception) {}

        return gateways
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

    private fun getAllLocalSubnetPrefixes(context: Context): List<String> {
        val prefixes = mutableListOf<String>()
        try {
            val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            val linkProps = cm?.getLinkProperties(cm.activeNetwork)
            linkProps?.linkAddresses?.forEach { linkAddr ->
                val host = linkAddr.address?.hostAddress
                if (host != null && host.contains(".") && !host.startsWith("127.")) {
                    val prefix = host.substringBeforeLast(".") + "."
                    if (!prefixes.contains(prefix)) prefixes.add(prefix)
                }
            }
        } catch (_: Exception) {}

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
