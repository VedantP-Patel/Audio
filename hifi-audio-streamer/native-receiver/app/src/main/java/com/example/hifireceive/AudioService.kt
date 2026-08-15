package com.example.hifireceive

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.net.wifi.WifiManager
import android.os.Build
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService

class AudioService : MediaSessionService() {
    private var mediaSession: MediaSession? = null
    private var player: ExoPlayer? = null
    
    private var multicastLock: WifiManager.MulticastLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var cpuWakeLock: PowerManager.WakeLock? = null

    override fun onCreate() {
        super.onCreate()
        
        player = ExoPlayer.Builder(this).build()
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

        val ipAddress = intent?.getStringExtra("IP_ADDRESS") ?: "Local Network"
        val bitDepth = intent?.getStringExtra("BIT_DEPTH") ?: "32-Bit Float"

        val channel = NotificationChannel(
            "audio_channel",
            "Hi-Fi Studio Lossless Audio",
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = "Maintains persistent low-latency audio stream playback"
            setShowBadge(false)
        }
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(channel)

        val openAppIntent = Intent(this, MainActivity::class.java).apply {
            setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        val pendingIntent = PendingIntent.getActivity(
            this, 0, openAppIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        val notification = NotificationCompat.Builder(this, "audio_channel")
            .setContentTitle("Hi-Fi Studio Engine Active")
            .setContentText("Connected: $ipAddress ($bitDepth)")
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentIntent(pendingIntent)
            .setOngoing(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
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
