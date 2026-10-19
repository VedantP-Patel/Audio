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
        manualFallbackIp: String = ""
    ): String = withContext(Dispatchers.IO) {
        val wifiManager = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
        val multicastLock = wifiManager?.createMulticastLock("HiFiBroadcasterDiscovery")?.apply {
            setReferenceCounted(true)
            try { acquire() } catch (_: Exception) {}
        }

        try {
            // Tier -1: Direct RNDIS IP bypass from intent
            if (manualFallbackIp.isNotBlank() && isServerPortOpen(manualFallbackIp, 500)) {
                Log.i(TAG, "Fast-path connected to provided Intent IP: $manualFallbackIp")
                return@withContext manualFallbackIp
            }

            // Tier 0: Check ADB USB Tunnels directly with generous timeout
            try {
                Socket().use { socket ->
                    socket.connect(InetSocketAddress("127.0.0.1", 3000), 1000)
                    Log.i(TAG, "Discovered broadcaster via ADB USB Tunnel!")
                    return@withContext "127.0.0.1"
                }
            } catch (e: Exception) {
                Log.d(TAG, "ADB USB Tunnel not detected")
            }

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

            // Tier 2: gateway / peer candidates from the active link and, when no
            // network is validated (local-only AP, PC hotspot, USB tether), from the
            // interface addresses themselves.
            val gateways = getGatewayIps(context)
            for (gw in gateways) {
                if (!isLocalSelfIp(gw) && isServerPortOpen(gw, 150)) {
                    Log.i(TAG, "Discovered broadcaster at default gateway: $gw")
                    saveLastIp(context, gw)
                    return@withContext gw
                }
            }

            // Tier 3: Native UDP broadcast sniffing & mDNS
            val nativeFound = withTimeoutOrNull(5500) {
                val ip = audioEngine.discoverBroadcasterIp()
                if (ip == "127.0.0.1") {
                    ip
                } else if (ip.isNotBlank() && !isLocalSelfIp(ip) && isServerPortOpen(ip, 150)) {
                    ip
                } else {
                    null
                }
            }
            if (!nativeFound.isNullOrBlank()) {
                Log.i(TAG, "Discovered broadcaster via UDP/mDNS: $nativeFound")
                saveLastIp(context, nativeFound)
                return@withContext nativeFound
            }

            // Tier 4 (Parallel Subnet Sweep) has been removed to prevent 
            // 254 simultaneous TCP connections which exhausted the IO dispatcher.

            val finalFallback = if (manualFallbackIp.isNotBlank()) manualFallbackIp else ""
            if (finalFallback.isNotBlank()) {
                Log.w(TAG, "Discovery timed out, using fallback: $finalFallback")
                saveLastIp(context, finalFallback)
            } else {
                Log.w(TAG, "Discovery completely failed. Manual IP entry required.")
            }
            return@withContext finalFallback
        } finally {
            try {
                if (multicastLock?.isHeld == true) multicastLock.release()
            } catch (_: Exception) {}
        }
    }

    private fun getGatewayIps(context: Context): List<String> {
        val gateways = mutableListOf<String>()

        fun offer(ip: String?) {
            if (ip.isNullOrBlank() || ip == "0.0.0.0") return
            if (isLocalSelfIp(ip) || gateways.contains(ip)) return
            gateways.add(ip)
        }

        try {
            val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            val activeNetwork = cm?.activeNetwork
            val linkProps = cm?.getLinkProperties(activeNetwork)
            if (linkProps != null) {
                for (route in linkProps.routes) {
                    offer(route.gateway?.hostAddress)
                }
            }
        } catch (_: Exception) {}

        // Derived from the interfaces themselves rather than from `WifiManager`.
        //
        // This replaces a `wifiManager.dhcpInfo` block. That API is deprecated from
        // API 31, where it returns partly fabricated values, and it only ever
        // described the Wi-Fi link — it saw nothing of Ethernet or of the USB
        // tethering this app supports. It was also redundant with the routes above
        // whenever `activeNetwork` was non-null.
        //
        // The gap worth covering is the opposite one: `activeNetwork` is null when no
        // network has been validated, which is the normal state on a local-only
        // access point or a PC hotspot with no WAN — exactly where this receiver is
        // used. Then `linkProps` is null, there are no routes, and before this block
        // Tier 2 produced nothing at all. Interface addresses are still present, need
        // no permission, and cover every transport.
        try {
            val interfaces = java.net.NetworkInterface.getNetworkInterfaces()
            while (interfaces != null && interfaces.hasMoreElements()) {
                val iface = interfaces.nextElement()
                if (iface.isLoopback || !iface.isUp) continue
                for (ifAddr in iface.interfaceAddresses) {
                    val addr = ifAddr.address
                    if (addr !is java.net.Inet4Address) continue
                    val prefix = ifAddr.networkPrefixLength.toInt()
                    // A /31 or /32 has no room for a gateway convention, and anything
                    // shorter than /16 would put the candidates far outside the LAN.
                    if (prefix < 16 || prefix > 30) continue

                    val self = ipv4ToInt(addr.address) ?: continue
                    val mask = -1 shl (32 - prefix)
                    val network = self and mask
                    val broadcast = network or mask.inv()

                    // The first host address: the near-universal gateway convention,
                    // and on a /30 point-to-point link — how RNDIS tethering is
                    // configured — one of only two hosts, so it is the peer exactly.
                    offer(ipv4ToString(network + 1))
                    // The other /30 host, when the phone itself holds the first.
                    if (prefix == 30) offer(ipv4ToString(network + 2))
                    // Second convention, seen on consumer routers.
                    if (prefix <= 29) offer(ipv4ToString(broadcast - 1))
                }
            }
        } catch (_: Exception) {}

        return gateways
    }

    private fun ipv4ToInt(bytes: ByteArray): Int? {
        if (bytes.size != 4) return null
        return (bytes[0].toInt() and 0xFF shl 24) or
            (bytes[1].toInt() and 0xFF shl 16) or
            (bytes[2].toInt() and 0xFF shl 8) or
            (bytes[3].toInt() and 0xFF)
    }

    private fun ipv4ToString(v: Int): String = String.format(
        "%d.%d.%d.%d",
        (v ushr 24) and 0xFF,
        (v ushr 16) and 0xFF,
        (v ushr 8) and 0xFF,
        v and 0xFF
    )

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
                    // Exact match only. This used to also accept
                    // `addr.hostAddress.startsWith(ip)`, which makes the phone's own
                    // `192.168.1.10` report the router's `192.168.1.1` as itself — so
                    // the one Tier 2 candidate most likely to be right was silently
                    // discarded on any network where the phone's address extends the
                    // gateway's as a string. There is no case where a *prefix* of a
                    // local address is also a local address.
                    if (addr.hostAddress == ip) return true
                }
            }
            false
        } catch (_: Exception) {
            false
        }
    }

    // `getAllLocalSubnetPrefixes` stood here. Its only caller was the Tier 4
    // parallel subnet sweep, removed because 254 simultaneous connects exhausted
    // the IO dispatcher; it also assumed a /24 by truncating at the last dot,
    // which the prefix-length arithmetic in `getGatewayIps` now does properly.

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
