package com.example.hifireceive

import android.content.Intent
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import android.net.wifi.WifiManager
import android.os.Build
import android.os.PowerManager


class AudioService : MediaSessionService() {
    private var mediaSession: MediaSession? = null
    private var player: ExoPlayer? = null
    
    private var multicastLock: WifiManager.MulticastLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var cpuWakeLock: PowerManager.WakeLock? = null

    override fun onCreate() {
        super.onCreate()
        
        // Initialize a dummy ExoPlayer so MediaSession doesn't complain about missing player
        player = ExoPlayer.Builder(this).build()
        // Do not set invalid MediaItem or call play(), otherwise ExoPlayer crashes/errors out.

        mediaSession = MediaSession.Builder(this, player!!).build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? {
        return mediaSession
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val wifiManager = applicationContext.getSystemService(WIFI_SERVICE) as WifiManager

        if (multicastLock == null) {
            multicastLock = wifiManager.createMulticastLock("HiFiMulticastLock")
            multicastLock?.setReferenceCounted(true)
        }
        if (multicastLock?.isHeld == false) {
            multicastLock?.acquire()
        }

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

        if (cpuWakeLock == null) {
            val powerManager = getSystemService(POWER_SERVICE) as PowerManager
            cpuWakeLock = powerManager.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "HiFiReceiver:CpuWakeLock")
            cpuWakeLock?.setReferenceCounted(false)
        }
        if (cpuWakeLock?.isHeld == false) {
            cpuWakeLock?.acquire(10 * 60 * 1000L) // 10 minutes timeout
        }

        // Manually start foreground notification to ensure the service stays alive
        val channel = android.app.NotificationChannel(
            "audio_channel",
            "HiFi Lossless Audio",
            android.app.NotificationManager.IMPORTANCE_LOW
        )
        val manager = getSystemService(android.app.NotificationManager::class.java)
        manager.createNotificationChannel(channel)

        val notification = androidx.core.app.NotificationCompat.Builder(this, "audio_channel")
            .setContentTitle("HiFi Engine Active")
            .setContentText("Receiving UDP Stream")
            .setSmallIcon(android.R.drawable.ic_media_play) // fallback icon
            .setOngoing(true)
            .build()
        startForeground(149, notification)

        super.onStartCommand(intent, flags, startId)
        return START_STICKY
    }

    override fun onDestroy() {
        mediaSession?.run {
            player.release()
            release()
            mediaSession = null
        }
        multicastLock?.let { if (it.isHeld) it.release() }
        wifiLock?.let { if (it.isHeld) it.release() }
        cpuWakeLock?.let { if (it.isHeld) it.release() }
        super.onDestroy()
    }
}
