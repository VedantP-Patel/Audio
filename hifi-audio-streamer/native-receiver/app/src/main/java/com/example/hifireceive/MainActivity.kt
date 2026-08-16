package com.example.hifireceive

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.core.content.ContextCompat
import com.example.hifireceive.ui.AudifyApp
import com.example.hifireceive.ui.theme.AudifyTheme
import com.example.hifireceive.ui.theme.Background
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlin.time.Duration.Companion.milliseconds

class MainActivity : ComponentActivity() {
    private val audioEngine = AudioEngine()
    private var engineHandle: Long = 0L
    private var wakeLock: PowerManager.WakeLock? = null

    private val requestPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        try { actionBar?.hide() } catch (_: Exception) {}

        val permissions = mutableListOf<String>()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            permissions.add(Manifest.permission.POST_NOTIFICATIONS)
        }
        
        val missing = permissions.filter { 
            ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED 
        }
        if (missing.isNotEmpty()) {
            requestPermissionLauncher.launch(missing.toTypedArray())
        }

        val powerManager = getSystemService(POWER_SERVICE) as PowerManager
        wakeLock = powerManager.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "HiFiStreamer::AudioEngineWakeLock")

        setContent {
            AudifyTheme {
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = Background,
                ) {
                    val scope = rememberCoroutineScope()
                    var liveLyrics by remember { mutableStateOf("Ready to Stream") }
                    
                    var connState by remember { mutableIntStateOf(0) }
                    var visualizerData by remember { mutableFloatStateOf(0f) }
                    val fftSpectrum = remember { FloatArray(28) }
                    var activeMode by remember { mutableStateOf(AudioMode.MOVIE) }
                    var customBufferMs by remember { mutableIntStateOf(15) }

                    // 30 FPS Polling Loop for the new UI's ParticleSphere
                    var currentSampleRate by remember { mutableIntStateOf(0) }
                    LaunchedEffect(engineHandle) {
                        currentSampleRate = 0
                        while (isActive && engineHandle != 0L) {
                            connState = audioEngine.getConnectionState(engineHandle)
                            audioEngine.getFftSpectrumData(engineHandle, fftSpectrum)
                            visualizerData = audioEngine.getVisualizerData(engineHandle)

                            val newRate = audioEngine.getStreamSampleRate()
                            if (newRate > 0 && newRate != currentSampleRate) {
                                currentSampleRate = newRate
                                audioEngine.rebuildAudioStream(newRate)
                            }
                            
                            delay(33.milliseconds)
                        }
                    }

                    AudifyApp(
                        audioEngine = audioEngine,
                        engineHandle = engineHandle,
                        connState = connState,
                        fftSpectrum = fftSpectrum,
                        visualizerData = visualizerData,
                        liveLyrics = liveLyrics,
                        activeMode = activeMode,
                        onModeChange = { 
                            activeMode = it
                            customBufferMs = it.bufferMs
                            if (engineHandle != 0L) audioEngine.setAudioMode(engineHandle, it)
                        },
                        customBufferMs = customBufferMs,
                        onBufferChange = { 
                            customBufferMs = it
                            if (engineHandle != 0L) audioEngine.setCustomBufferMs(engineHandle, it)
                        },
                        onConnect = {
                            liveLyrics = "Scanning network..."
                            scope.launch(kotlinx.coroutines.Dispatchers.IO) {
                                val ip = NetworkDiscovery.discoverBroadcaster(this@MainActivity, audioEngine, "10.39.12.236")
                                
                                kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Main) {
                                    val h = audioEngine.startEngine(ip)
                                    if (h != 0L) {
                                        engineHandle = h
                                        audioEngine.setAudioMode(h, activeMode)
                                        startForegroundService(Intent(this@MainActivity, AudioService::class.java).apply {
                                            putExtra("IP_ADDRESS", ip)
                                        })
                                        try { wakeLock?.acquire(10 * 60 * 1000L) } catch (_: Exception) {}
                                        
                                        liveLyrics = "Lossless Hi-Fi Streaming"
                                    } else {
                                        liveLyrics = "Failed to connect to $ip"
                                    }
                                }
                            }
                        },
                        onDisconnect = {
                            audioEngine.stopEngine(engineHandle)
                            engineHandle = 0L
                            connState = 0
                            stopService(Intent(this@MainActivity, AudioService::class.java))
                            if (wakeLock?.isHeld == true) wakeLock?.release()
                            liveLyrics = "Ready to Stream"
                        }
                    )
                }
            }
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        if (engineHandle != 0L) audioEngine.stopEngine(engineHandle)
        if (wakeLock?.isHeld == true) wakeLock?.release()
        stopService(Intent(this, AudioService::class.java))
    }
}

