package com.example.hifireceive

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat

class AudioService : Service() {
    private var multicastLock: WifiManager.MulticastLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var cpuWakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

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
            // C4/U3: untimed, for the length of the session.
            //
            // This used to be `acquire(10 * 60 * 1000L)` — and `MainActivity` held a
            // *second* `PARTIAL_WAKE_LOCK` with the same 10-minute fuse — so a stream
            // left playing died partway through an album with no diagnostic, since the
            // acquire was wrapped in a swallowed catch. A timeout is the wrong tool for
            // a duration nobody can predict; the correct bound is the session, and the
            // release in `onDestroy` below is what enforces it. Safe because this is a
            // foreground service: if the user stops playback the service stops, and if
            // the process is killed the kernel releases the lock with it.
            cpuWakeLock?.acquire()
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

        return START_STICKY
    }

    override fun onDestroy() {
        multicastLock?.let { if (it.isHeld) it.release() }
        wifiLock?.let { if (it.isHeld) it.release() }
        cpuWakeLock?.let { if (it.isHeld) it.release() }
        super.onDestroy()
    }
}
