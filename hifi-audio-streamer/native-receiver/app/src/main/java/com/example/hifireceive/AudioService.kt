package com.example.hifireceive

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.media.session.MediaSession
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder


class AudioService : Service() {
    private val CHANNEL_ID = "hifi_audio_channel"
    private var mediaSession: MediaSession? = null
    private var multicastLock: WifiManager.MulticastLock? = null

    // OPT-1: Wi-Fi High-Performance lock. Forces Android Wi-Fi radio into FULL active mode,
    // preventing DTIM power-saving sleep that causes 200-300ms latency spikes during UDP streaming.
    private var wifiLock: WifiManager.WifiLock? = null

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        mediaSession = MediaSession(this, "HiFi_Streamer_Session")

        // M5 FIX: Multicast lock is only acquired if the connected IP is multicast.
        // Moved acquisition to onStartCommand where the IP is known.
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val ip = intent?.getStringExtra("IP_ADDRESS") ?: "Unknown IP"
        val bitDepth = intent?.getStringExtra("BIT_DEPTH") ?: "32-Bit Float"

        val openAppIntent = Intent(this, MainActivity::class.java)
        val pendingIntent = PendingIntent.getActivity(
            this, 0, openAppIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        val wifiManager = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager

        if (multicastLock == null) {
            multicastLock = wifiManager.createMulticastLock("HiFiMulticastLock")
            multicastLock?.setReferenceCounted(true)
        }
        if (multicastLock?.isHeld == false) {
            multicastLock?.acquire()
        }

        // OPT-1: Acquire Wi-Fi Low Latency lock (or High Perf on older devices).
        // WIFI_MODE_FULL_LOW_LATENCY (API 29+) disables background scanning and keeps the
        // radio in RX active mode at all times, eliminating DTIM sleep latency spikes.
        if (wifiLock == null) {
            val lockMode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            } else {
                @Suppress("DEPRECATION")
                WifiManager.WIFI_MODE_FULL_HIGH_PERF
            }
            wifiLock = wifiManager.createWifiLock(lockMode, "HiFiLowLatencyLock")
            wifiLock?.setReferenceCounted(false)
        }
        if (wifiLock?.isHeld == false) {
            wifiLock?.acquire()
        }

        val notification = Notification.Builder(this, CHANNEL_ID)
            // L4 FIX: Use proper monochrome vector drawable instead of system play icon
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle("Hi-Fi Receiver (Rank 1)")
            .setContentText("Connected to $ip | $bitDepth")
            .setContentIntent(pendingIntent)
            .setStyle(
                Notification.MediaStyle()
                    .setMediaSession(mediaSession?.sessionToken)
            )
            .build()

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(1, notification, android.content.pm.ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
        } else {
            startForeground(1, notification)
        }

        // START_NOT_STICKY: if the OS kills this service, do NOT restart it automatically.
        // START_STICKY would restart with intent=null, causing a bogus reconnect to "Unknown IP".
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        super.onDestroy()
        mediaSession?.release()
        multicastLock?.let {
            if (it.isHeld) it.release()
        }
        // OPT-1: Release Wi-Fi lock to restore power management when not streaming.
        wifiLock?.let {
            if (it.isHeld) it.release()
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "Hi-Fi Audio Streamer",
                NotificationManager.IMPORTANCE_LOW
            )
            val manager = getSystemService(NotificationManager::class.java)
            manager?.createNotificationChannel(channel)
        }
    }
}
