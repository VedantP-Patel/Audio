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
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.*
import androidx.compose.animation.core.*
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.automirrored.filled.ShowChart
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.*
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.*
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import androidx.core.content.ContextCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.core.content.edit
import kotlin.time.Duration.Companion.milliseconds

object DS {
    val Bg = Color(0xFF0F0F12)
    val Surface = Color(0xFF1C1C21)
    val SurfaceElevated = Color(0xFF25252C)
    val TextPrimary = Color(0xFFFFFFFF)
    val TextSecondary = Color(0xFFA0A0A5)
    val Divider = Color(0xFF2C2C35)
    val AccentCyan = Color(0xFF06B6D4)
    val AccentGreen = Color(0xFF10B981)
    val AccentAmber = Color(0xFFF59E0B)
}



val EQ_FREQUENCIES = listOf("31Hz", "62Hz", "125Hz", "250Hz", "500Hz", "1kHz", "2kHz", "4kHz", "8kHz", "16kHz")

val EQ_PRESETS = mapOf(
    "Flat" to floatArrayOf(0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
    "Bass Boost" to floatArrayOf(6f, 5f, 4f, 2f, 0f, 0f, 0f, 1f, 2f, 3f),
    "Treble Boost" to floatArrayOf(0f, 0f, 0f, 1f, 2f, 3f, 5f, 6f, 7f, 8f),
    "Audiophile" to floatArrayOf(3f, 2f, 1f, 0f, -1f, 1f, 2f, 3f, 4f, 5f),
    "Vocal Boost" to floatArrayOf(-2f, -1f, 0f, 3f, 5f, 5f, 4f, 2f, 0f, -1f)
)

private fun normalizeReceiverAddress(input: String): String {
    val trimmed = input.trim()
    if (trimmed.isEmpty()) return trimmed

    val hostPart = trimmed.substringBeforeLast(":", trimmed)
    val portPart = trimmed.substringAfterLast(":", "")
    if (hostPart.isEmpty()) return trimmed

    val hasExplicitPort = portPart.isNotEmpty() && portPart.toIntOrNull() != null
    return if (hasExplicitPort) hostPart else trimmed
}

class MainActivity : ComponentActivity() {
    private val audioEngine = AudioEngine()
    private var engineHandle: Long = 0L
    private var wakeLock: PowerManager.WakeLock? = null

    private val requestPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        
        try {
            actionBar?.hide()
        } catch (_: Exception) {}
        
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                requestPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
        
        val powerManager = getSystemService(POWER_SERVICE) as PowerManager
        wakeLock = powerManager.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "HiFiStreamer::AudioEngineWakeLock")

        setContent {
            val context = LocalContext.current
            // MIUI/HyperOS FIX: Dynamic colors cause black-on-black on Xiaomi phones.
            // The app has its own carefully curated DS color system — always use it.
            val colors = darkColorScheme(
                background = DS.Bg, surface = DS.Surface,
                onBackground = DS.TextPrimary, onSurface = DS.TextPrimary,
                primary = DS.AccentCyan
            )

            MaterialTheme(colorScheme = colors) {
                MainUI(
                    audioEngine, 
                    engineHandle, 
                    onEngineHandleChange = { engineHandle = it },
                    onStartService = { ip, depth ->
                        // C2 FIX: Acquire WakeLock without a hard timeout so it doesn't drain
                        // battery if killed, but won't auto-release while streaming.
                        try {
                            wakeLock?.acquire(10 * 60 * 1000L) // 10 minutes timeout
                        } catch (_: Exception) {}
                        val serviceIntent = Intent(context, AudioService::class.java).apply {
                            putExtra("IP_ADDRESS", ip)
                            putExtra("BIT_DEPTH", depth)
                        }
                        context.startForegroundService(serviceIntent)
                    },
                    onStopService = {
                        if (wakeLock?.isHeld == true) wakeLock?.release()
                        val serviceIntent = Intent(context, AudioService::class.java)
                        context.stopService(serviceIntent)
                    }
                )
            }
        }
    }

    @android.annotation.SuppressLint("WakelockTimeout", "Wakelock")
    override fun onDestroy() {
        super.onDestroy()
        if (engineHandle != 0L) audioEngine.stopEngine(engineHandle)
        if (wakeLock?.isHeld == true) wakeLock?.release()
        val serviceIntent = Intent(this, AudioService::class.java)
        stopService(serviceIntent)
    }
}

@Composable
fun MainUI(
    audioEngine: AudioEngine, 
    initialHandle: Long, 
    onEngineHandleChange: (Long) -> Unit,
    onStartService: (String, String) -> Unit,
    onStopService: () -> Unit
) {
    // H4 FIX: isConnected is now a computed property based entirely on engineHandle != 0L
    val currentContext   = LocalContext.current
    val prefs            = currentContext.getSharedPreferences("HiFiPrefs", Context.MODE_PRIVATE)
    var showFullscreen   by remember { mutableStateOf(false) }
    var engineHandle     by remember { mutableLongStateOf(initialHandle) }
    var selectedTab      by remember { mutableIntStateOf(0) }
    var ipAddress        by remember { mutableStateOf(prefs.getString("lastIp", "192.168.1.50")!!) }
    var e2eeKey          by remember { mutableStateOf(prefs.getString("lastKey", "")!!) }
    var masterVolume     by remember { mutableFloatStateOf(1.0f) }

    
    // Level 2/3 DSP states
    var eqEnabled        by remember { mutableStateOf(true) }
    var spatializerOn    by remember { mutableStateOf(false) }
    var normalizerOn     by remember { mutableStateOf(false) }
    var isDsdActive      by remember { mutableStateOf(false) }
    var eqGains          by remember { mutableStateOf(floatArrayOf(0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f)) }
    var selectedPreset   by remember { mutableStateOf("Flat") }
    
    // Polling states
    var connState        by remember { mutableIntStateOf(0) }
    var visualizerData   by remember { mutableFloatStateOf(0f) }
    var jitterBufferFrames by remember { mutableIntStateOf(prefs.getInt("jitterFrames", 96)) }
    // H5 FIX: Use pre-allocated arrays instead of generating new FloatArray every frame
    val fftSpectrum      = remember { FloatArray(16) }
    val streamStats      = remember { FloatArray(4) }
    
    val logLines         = remember { mutableStateListOf<String>() }
    var connectionLost   by remember { mutableStateOf(false) }  // shown when auto-disconnect fires
    
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            val myPid = android.os.Process.myPid()
            val pidStr = myPid.toString()
            val process = Runtime.getRuntime().exec(arrayOf("logcat", "-v", "brief"))
            val reader = java.io.BufferedReader(java.io.InputStreamReader(process.inputStream))
            val chunk = mutableListOf<String>()
            var lastUpdate = System.currentTimeMillis()
            try {
                while (isActive) {
                    val line = reader.readLine() ?: break
                    val beforeColon = line.substringBefore(":", "")
                    val isPidLine = Regex("""\(\s*$pidStr\s*\)""").containsMatchIn(beforeColon)
                    if (isPidLine) chunk.add(line)
                    val now = System.currentTimeMillis()
                    if (now - lastUpdate > 250) {
                        if (chunk.isNotEmpty()) {
                            val snapshot = chunk.toList(); chunk.clear()
                            withContext(Dispatchers.Main) {
                                logLines.addAll(snapshot)
                                if (logLines.size > 1000) logLines.subList(0, logLines.size - 1000).clear()
                            }
                        }
                        lastUpdate = now
                    }
                }
            } catch (_: Exception) {}
        }
    }
    
    val isConnected      = engineHandle != 0L
    val accentColor      = DS.AccentCyan
    val scope            = rememberCoroutineScope()
    
    // Poll JNI telemetry & DSD status at ~30fps when connected
    LaunchedEffect(engineHandle) {
        connectionLost = false
        var timeoutTicks = 0
        var currentRunningSampleRate = 0
        while (isActive && engineHandle != 0L) {
            connState = audioEngine.getConnectionState(engineHandle)
            audioEngine.getFftSpectrumData(engineHandle, fftSpectrum)
            audioEngine.getStreamStats(engineHandle, streamStats)
            isDsdActive = audioEngine.isDsdActive(engineHandle)
            visualizerData = audioEngine.getVisualizerData(engineHandle)
            
            val newRate = audioEngine.getStreamSampleRate()
            if (newRate > 0 && currentRunningSampleRate != 0 && newRate != currentRunningSampleRate) {
                // Dynamic Sample Rate change detected! Tear down and rebuild Oboe stream seamlessly.
                audioEngine.rebuildAudioStream(newRate)
            }
            if (newRate > 0) {
                currentRunningSampleRate = newRate
            }
            
            // Auto-disconnect after 30s of stuck reconnecting (900 ticks × 33ms)
            if (connState == 1) {
                timeoutTicks++
                if (timeoutTicks > 900) {
                    audioEngine.stopEngine(engineHandle)
                    engineHandle = 0L
                    onEngineHandleChange(0L)
                    onStopService()
                    connectionLost = true  // show Retry banner instead of silently dying
                }
            } else {
                timeoutTicks = 0
            }
            delay(33.milliseconds)
        }
        if (engineHandle == 0L) {
            connState = 0; visualizerData = 0f
            fftSpectrum.fill(0f); streamStats.fill(0f); isDsdActive = false
        }
    }

    // ─── Scaffold with proper bottom navigation bar ───────────────────────────
    Scaffold(
        containerColor = DS.Bg,
        bottomBar = {
            if (!showFullscreen) {
                NavigationBar(
                    containerColor = DS.Surface,
                    tonalElevation = 0.dp,
                    modifier = Modifier.height(64.dp)
                ) {
                    val tabData = listOf(
                        Triple(Icons.Default.PlayArrow, "Play", 0),
                        Triple(Icons.Default.GraphicEq, "EQ", 1),
                        Triple(Icons.Default.Router, "Sources", 2),
                        Triple(Icons.AutoMirrored.Filled.ShowChart, "Stats", 3),
                        Triple(Icons.Default.Settings, "Config", 4),
                        Triple(Icons.AutoMirrored.Filled.List, "Logs", 5)
                    )
                    tabData.forEach { (icon, label, idx) ->
                        NavigationBarItem(
                            selected = selectedTab == idx,
                            onClick = { selectedTab = idx },
                            icon = { Icon(icon, label, modifier = Modifier.size(22.dp)) },
                            label = { Text(label, fontSize = 9.sp) },
                            colors = NavigationBarItemDefaults.colors(
                                selectedIconColor = accentColor,
                                selectedTextColor = accentColor,
                                unselectedIconColor = DS.TextSecondary,
                                unselectedTextColor = DS.TextSecondary,
                                indicatorColor = accentColor.copy(alpha = 0.15f)
                            )
                        )
                    }
                }
            }
        }
    ) { innerPadding ->
        Box(Modifier.fillMaxSize().padding(innerPadding)) {
            if (showFullscreen) {
                FullscreenVisualizer(accentColor, visualizerData, fftSpectrum) { showFullscreen = false }
            } else {
                Column(Modifier.fillMaxSize().statusBarsPadding()) {
                    Spacer(Modifier.height(6.dp))

                    // ── Top Header ───────────────────────────────────────────
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 18.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text("Hi-Fi Core Level 3", color = DS.TextPrimary, fontSize = 20.sp, fontWeight = FontWeight.Bold)
                        if (isDsdActive) {
                            Box(
                                Modifier.clip(RoundedCornerShape(6.dp)).background(DS.AccentAmber)
                                    .padding(horizontal = 6.dp, vertical = 2.dp)
                            ) { Text("DoP / DSD", color = Color.Black, fontSize = 10.sp, fontWeight = FontWeight.ExtraBold) }
                        }
                        // Connection-lost banner (inline with title)
                        if (connectionLost) {
                            TextButton(onClick = {
                                connectionLost = false
                                val h = audioEngine.startEngine(ipAddress)
                                if (h != 0L) {
                                    engineHandle = h; onEngineHandleChange(h)
                                    audioEngine.setEncryptionKey(h, e2eeKey)
                                    audioEngine.setVolume(h, masterVolume)
                                    audioEngine.setEqGains(h, eqGains, eqEnabled)
                                    audioEngine.setSpatializerEnabled(h, spatializerOn)
                                    audioEngine.setLoudnessNormalizerEnabled(h, normalizerOn)
                                    onStartService(ipAddress, "Dynamic")
                                }
                            }) {
                                Icon(Icons.Default.Refresh, "Retry", tint = DS.AccentAmber, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(4.dp))
                                Text("Connection Lost — Retry", color = DS.AccentAmber, fontSize = 12.sp, fontWeight = FontWeight.Bold)
                            }
                        }
                    }

                    HorizontalDivider(color = DS.Divider, thickness = 1.dp, modifier = Modifier.padding(top = 8.dp))

                    // ── Page title ───────────────────────────────────────────
                    val pageTitle = listOf("Listen Now","10-Band Equalizer","Audio Sources","Live Diagnostics","Engine Settings","System Logs")[selectedTab]
                    AnimatedContent(pageTitle, transitionSpec = {
                        (slideInVertically { -18 } + fadeIn(tween(200)))
                            .togetherWith(slideOutVertically { 18 } + fadeOut(tween(140)))
                    }, label = "title") { t ->
                        Text(
                            t, color = DS.TextPrimary, fontSize = 26.sp, fontWeight = FontWeight.ExtraBold,
                            letterSpacing = (-0.5).sp,
                            modifier = Modifier.padding(horizontal = 18.dp, vertical = 10.dp)
                        )
                    }

                    // ── Tab content ──────────────────────────────────────────
                    if (selectedTab == 5) {
                        LogsTab(accentColor, logLines,
                            modifier = Modifier.fillMaxSize().padding(horizontal = 18.dp).padding(bottom = 8.dp))
                    } else {
                        val scroll = rememberScrollState()
                        Column(
                            Modifier.fillMaxSize().verticalScroll(scroll)
                                .padding(horizontal = 18.dp).padding(bottom = 8.dp)
                        ) {
                            Crossfade(selectedTab, animationSpec = tween(180), label = "tabs") { tab ->
                                when (tab) {
                                    0 -> {
                                        var connectError by remember { mutableStateOf(false) }
                                        var isDiscovering by remember { mutableStateOf(false) }
                                        ListenNowTab(
                                            accent = accentColor,
                                            isConnected = isConnected,
                                            connState = connState,
                                            isDsdActive = isDsdActive,
                                            fftSpectrum = fftSpectrum,
                                            ipAddress = ipAddress,
                                            onIpChange = { ipAddress = it; connectError = false; prefs.edit { putString("lastIp", it) } },
                                            e2eeKey = e2eeKey,
                                            onKeyChange = { e2eeKey = it; prefs.edit { putString("lastKey", it) }; if (engineHandle != 0L) audioEngine.setEncryptionKey(engineHandle, it) },
                                            onToggleConnection = {
                                                if (!isConnected) {
                                                    val normalizedIp = normalizeReceiverAddress(ipAddress)
                                                    val ipValid = normalizedIp.matches(Regex("""^\d{1,3}(\.\d{1,3}){3}$""")) || normalizedIp.matches(Regex("""^[A-Za-z0-9.-]+$"""))
                                                    if (!ipValid) { connectError = true; return@ListenNowTab }
                                                    connectError = false
                                                    val h = audioEngine.startEngine(normalizedIp)
                                                    if (h != 0L) {
                                                        engineHandle = h; onEngineHandleChange(h)
                                                        audioEngine.setEncryptionKey(h, e2eeKey)
                                                        audioEngine.setVolume(h, masterVolume)
                                                        audioEngine.setEqGains(h, eqGains, eqEnabled)
                                                        audioEngine.setSpatializerEnabled(h, spatializerOn)
                                                        audioEngine.setLoudnessNormalizerEnabled(h, normalizerOn)
                                                        onStartService(normalizedIp, "Dynamic")
                                                    } else { connectError = true }
                                                } else {
                                                    audioEngine.stopEngine(engineHandle)
                                                    engineHandle = 0L; onEngineHandleChange(0L); onStopService()
                                                }
                                            },
                                            connectError = connectError,
                                            masterVolume = masterVolume,
                                            onVolChange = { masterVolume = it; if (engineHandle != 0L) audioEngine.setVolume(engineHandle, it) },

                                            isDiscovering = isDiscovering,
                                            onDiscover = {
                                                isDiscovering = true
                                                val appCtx = currentContext.applicationContext
                                                scope.launch(Dispatchers.IO) {
                                                    val wifi = appCtx.getSystemService(Context.WIFI_SERVICE) as android.net.wifi.WifiManager
                                                    val lock = wifi.createMulticastLock("HiFiDiscover")
                                                    lock.setReferenceCounted(false)
                                                    lock.acquire()
                                                    
                                                    val found = audioEngine.discoverBroadcasterIp()
                                                    
                                                    if (lock.isHeld) {
                                                        lock.release()
                                                    }
                                                    
                                                    withContext(Dispatchers.Main) {
                                                        isDiscovering = false
                                                        if (found.isNotEmpty()) {
                                                            ipAddress = normalizeReceiverAddress(found)
                                                            connectError = false
                                                            prefs.edit { putString("lastIp", ipAddress) }
                                                        } else {
                                                            connectError = true
                                                        }
                                                    }
                                                }
                                            },
                                            onShowFullscreen = { showFullscreen = true }
                                        )
                                    }
                                    1 -> EqualizerTab(
                                        accentColor, eqEnabled, { eqEnabled = it; if (engineHandle != 0L) audioEngine.setEqGains(engineHandle, eqGains, it) },
                                        spatializerOn, { spatializerOn = it; if (engineHandle != 0L) audioEngine.setSpatializerEnabled(engineHandle, it) },
                                        normalizerOn, { normalizerOn = it; if (engineHandle != 0L) audioEngine.setLoudnessNormalizerEnabled(engineHandle, it) },
                                        eqGains, selectedPreset,
                                        { presetName, gains -> selectedPreset = presetName; eqGains = gains.clone(); if (engineHandle != 0L) audioEngine.setEqGains(engineHandle, eqGains, eqEnabled) },
                                        { bandIdx, gainVal -> val ng = eqGains.clone(); ng[bandIdx] = gainVal; eqGains = ng; selectedPreset = "Custom"; if (engineHandle != 0L) audioEngine.setEqGains(engineHandle, ng, eqEnabled) }
                                    )
                                    2 -> SourcesTab(ipAddress, {
                                        ipAddress = it; prefs.edit { putString("lastIp", it) }; selectedTab = 0
                                    }, accentColor)
                                    3 -> DiagnosticsTab(isConnected, connState, isDsdActive, streamStats, accentColor, audioEngine)
                                    4 -> SettingsTab(accentColor, jitterBufferFrames) { newFrames ->
                                        jitterBufferFrames = newFrames
                                        prefs.edit { putInt("jitterFrames", newFrames) }
                                        if (engineHandle != 0L) audioEngine.setJitterBufferFrames(engineHandle, newFrames)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun ListenNowTab(
    accent: Color, isConnected: Boolean, connState: Int, isDsdActive: Boolean, fftSpectrum: FloatArray,
    ipAddress: String, onIpChange: (String) -> Unit,
    e2eeKey: String, onKeyChange: (String) -> Unit,
    onToggleConnection: () -> Unit,
    connectError: Boolean,
    masterVolume: Float, onVolChange: (Float) -> Unit,
    isDiscovering: Boolean, onDiscover: () -> Unit,
    onShowFullscreen: () -> Unit
) {
    Column {
        Box(
            Modifier.fillMaxWidth().height(190.dp).clip(RoundedCornerShape(20.dp))
                .background(DS.Surface).clickable { onShowFullscreen() }
        ) {
            Canvas(modifier = Modifier.fillMaxSize()) {
                val barWidth = size.width / 16f
                for (i in 0 until 16) {
                    val amp = (fftSpectrum.getOrElse(i) { 0f }).coerceIn(0f, 1f)
                    val barHeight = amp * size.height * 0.8f
                    drawRect(
                        color = accent.copy(alpha = 0.35f + amp * 0.5f),
                        topLeft = Offset(i * barWidth + 2f, size.height - barHeight),
                        size = Size(barWidth - 4f, barHeight)
                    )
                }
            }
            
            Column(Modifier.padding(16.dp)) {
                Row(verticalAlignment=Alignment.CenterVertically) {
                    Box(Modifier.size(10.dp).clip(CircleShape).background(
                        if(connState==2) DS.AccentGreen else if(connState==1) DS.AccentAmber else Color.Red
                    ))
                    Spacer(Modifier.width(8.dp))
                    Text(if(isConnected) {
                        when(connState) {
                            1 -> "Starting Native Engine..."
                            2 -> "Listening for UDP Stream..."
                            3 -> if (isDsdActive) "Direct Stream Digital (DoP Native)" else "Receiving Bit-Perfect Stereo Audio"
                            else -> "Connecting Native Engine..."
                        }
                    } else "Audio Streamer Idle", color=if(connState==1||connState==2) DS.AccentAmber else if (connState==3) accent else DS.TextSecondary, fontWeight=FontWeight.Bold)
                }
                
                Row(verticalAlignment = Alignment.Bottom) {
                    OutlinedTextField(
                        value = ipAddress,
                        onValueChange = onIpChange,
                        label = { Text("Broadcaster Target IP", color = if (connectError) Color(0xFFEF4444) else DS.TextSecondary) },
                        isError = connectError,
                        supportingText = if (connectError) {{
                            Text("Invalid IP or engine failed to start", color = Color(0xFFEF4444), fontSize = 11.sp)
                        }} else null,
                        modifier = Modifier.weight(1f).padding(top = 12.dp),
                        colors = TextFieldDefaults.colors(
                            focusedContainerColor = Color.Transparent,
                            unfocusedContainerColor = Color.Transparent,
                            focusedTextColor = DS.TextPrimary,
                            unfocusedTextColor = DS.TextPrimary,
                            errorContainerColor = Color.Transparent
                        )
                    )
                    Spacer(Modifier.width(8.dp))
                    Button(
                        onClick = onDiscover,
                        enabled = !isDiscovering && !isConnected,
                        colors = ButtonDefaults.buttonColors(containerColor = DS.SurfaceElevated, contentColor = accent),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.height(56.dp).padding(bottom = if(connectError) 18.dp else 0.dp)
                    ) {
                        if (isDiscovering) {
                            CircularProgressIndicator(modifier = Modifier.size(20.dp), color = accent, strokeWidth = 2.dp)
                        } else {
                            Text("Discover")
                        }
                    }
                }
            }
        }
        Spacer(Modifier.height(16.dp))
        
        Text("Precision Bit-Depth Quality", color=DS.TextSecondary, fontSize=14.sp, fontWeight=FontWeight.Bold)
        OutlinedTextField(
            value = e2eeKey,
            onValueChange = onKeyChange,
            label = { Text("E2EE Key (Optional, 64-char Hex)", color = DS.TextSecondary) },
            modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
            colors = TextFieldDefaults.colors(
                focusedContainerColor = Color.Transparent,
                unfocusedContainerColor = Color.Transparent,
                focusedTextColor = DS.TextPrimary,
                unfocusedTextColor = DS.TextPrimary,
                errorContainerColor = Color.Transparent
            )
        )

        Spacer(Modifier.height(24.dp))
        Text("Master Output Level (De-zippering 64-Bit Ramping & Soft Limiter)", color=DS.TextSecondary, fontSize=12.sp)
        Slider(value = masterVolume, onValueChange = onVolChange, colors = SliderDefaults.colors(thumbColor=accent, activeTrackColor=accent))

        Spacer(Modifier.height(16.dp))
        Button(
            onClick = onToggleConnection,
            modifier = Modifier.fillMaxWidth().height(54.dp),
            shape = RoundedCornerShape(14.dp),
            colors = ButtonDefaults.buttonColors(containerColor = if (isConnected) Color(0xFFEF4444) else accent)
        ) {
            Text(if (isConnected) "STOP AUDIO ENGINE" else "CONNECT LOSSLESS STEREO STREAM", fontSize = 15.sp, fontWeight = FontWeight.ExtraBold)
        }
    }
}

@Suppress("SpellCheckingInspection")
@Composable
fun EqualizerTab(
    accent: Color,
    enabled: Boolean, onToggleEnabled: (Boolean)->Unit,
    spatializerOn: Boolean, onToggleSpatializer: (Boolean)->Unit,
    normalizerOn: Boolean, onToggleNormalizer: (Boolean)->Unit,
    gains: FloatArray,
    selectedPreset: String, onSelectPreset: (String, FloatArray)->Unit,
    onGainChange: (Int, Float)->Unit
) {
    Column {
        Row(Modifier.fillMaxWidth(), horizontalArrangement=Arrangement.SpaceBetween, verticalAlignment=Alignment.CenterVertically) {
            Text("10-Band Parametric EQ", color=DS.TextPrimary, fontWeight=FontWeight.Bold, fontSize=16.sp)
            Row(verticalAlignment=Alignment.CenterVertically) {
                Text(if (enabled) "ENABLED" else "BYPASS", color=if(enabled) accent else DS.TextSecondary, fontSize=12.sp, fontWeight=FontWeight.Bold)
                Spacer(Modifier.width(8.dp))
                Switch(checked = enabled, onCheckedChange = onToggleEnabled)
            }
        }

        Spacer(Modifier.height(10.dp))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Card(
                shape = RoundedCornerShape(12.dp),
                colors = CardDefaults.cardColors(containerColor = DS.Surface),
                modifier = Modifier.weight(1f)
            ) {
                Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                    Column(Modifier.weight(1f)) {
                        Text("3D Spatializer", color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 12.sp)
                        Text("Binaural HRTF", color = DS.TextSecondary, fontSize = 10.sp)
                    }
                    Switch(checked = spatializerOn, onCheckedChange = onToggleSpatializer)
                }
            }
            Card(
                shape = RoundedCornerShape(12.dp),
                colors = CardDefaults.cardColors(containerColor = DS.Surface),
                modifier = Modifier.weight(1f)
            ) {
                Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                    Column(Modifier.weight(1f)) {
                        Text("LUFS Normalizer", color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 12.sp)
                        Text("EBU R128 (-14LUFS)", color = DS.TextSecondary, fontSize = 10.sp)
                    }
                    Switch(checked = normalizerOn, onCheckedChange = onToggleNormalizer)
                }
            }
        }
        
        Spacer(Modifier.height(10.dp))
        Text("Equalizer Presets", color=DS.TextSecondary, fontSize=13.sp)
        Spacer(Modifier.height(6.dp))
        
        LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            items(EQ_PRESETS.keys.toList()) { presetName ->
                val isSel = selectedPreset == presetName
                FilterChip(
                    selected = isSel,
                    onClick = { EQ_PRESETS[presetName]?.let { onSelectPreset(presetName, it) } },
                    label = { Text(presetName) },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = accent,
                        selectedLabelColor = Color.Black
                    )
                )
            }
        }
        
        Spacer(Modifier.height(14.dp))
        
        Box(
            Modifier.fillMaxWidth().height(260.dp).clip(RoundedCornerShape(16.dp)).background(DS.Surface).padding(8.dp)
        ) {
            // Cubic Bezier Spline EQ Curve Render
            Canvas(modifier = Modifier.fillMaxSize()) {
                val stepX = size.width / 9f
                val path = Path()
                for (i in 0 until 10) {
                    val gain = gains.getOrElse(i) { 0f }
                    // Map gain -18 to +18 to Canvas Y
                    val normY = (1f - (gain + 18f) / 36f) * (size.height - 40f) + 20f
                    val posX = i * stepX
                    if (i == 0) {
                        path.moveTo(posX, normY)
                    } else {
                        val prevX = (i - 1) * stepX
                        val prevGain = gains.getOrElse(i - 1) { 0f }
                        val prevY = (1f - (prevGain + 18f) / 36f) * (size.height - 40f) + 20f
                        val controlX1 = prevX + stepX * 0.5f
                        val controlX2 = posX - stepX * 0.5f
                        path.cubicTo(controlX1, prevY, controlX2, normY, posX, normY)
                    }
                }
                drawPath(path, color = accent.copy(alpha = 0.6f), style = Stroke(width = 3.dp.toPx(), cap = StrokeCap.Round))
            }
            
            Row(
                Modifier.fillMaxSize(),
                horizontalArrangement = Arrangement.SpaceEvenly
            ) {
                EQ_FREQUENCIES.forEachIndexed { idx, freq ->
                    val gain = gains.getOrElse(idx) { 0f }
                    Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.weight(1f)) {
                        Text(String.format(java.util.Locale.US, "%+.0fdB", gain), color = if(gain!=0f) accent else DS.TextSecondary, fontSize = 9.sp)
                        Spacer(Modifier.height(4.dp))
                        Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                            Slider(
                                value = gain,
                                onValueChange = { onGainChange(idx, it) },
                                valueRange = -18f..18f,
                                enabled = enabled,
                                modifier = Modifier.graphicsLayer {
                                    rotationZ = 270f
                                    transformOrigin = TransformOrigin(0.5f, 0.5f)
                                }.width(180.dp),
                                colors = SliderDefaults.colors(thumbColor=accent, activeTrackColor=accent)
                            )
                        }
                        Spacer(Modifier.height(4.dp))
                        Text(freq, color = DS.TextPrimary, fontSize = 10.sp, fontWeight = FontWeight.Bold)
                    }
                }
            }
        }
    }
}

@Composable
fun SourcesTab(ipAddress: String, onSelectIp: (String)->Unit, accent: Color) {
    val presetSources = listOf(
        Triple("Localhost (Loopback)", "127.0.0.1", "Direct local process testing"),
        Triple("USB Tethering (RNDIS)", "192.168.42.129", "Ultra-low latency tethered link"),
        Triple("Wi-Fi Hotspot Host", "192.168.137.1", "Direct peer-to-peer mobile hotspot"),
        Triple("LAN Broadcaster Node", "192.168.1.50", "Home Wi-Fi router network endpoint")
    )
    
    Column {
        Text("Audio Broadcaster Endpoints", color=DS.TextSecondary, fontSize=13.sp)
        Spacer(Modifier.height(12.dp))
        
        presetSources.forEach { (name, ip, desc) ->
            Card(
                onClick = { onSelectIp(ip) },
                modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                shape = RoundedCornerShape(14.dp),
                colors = CardDefaults.cardColors(containerColor = if (ip == ipAddress) DS.SurfaceElevated else DS.Surface),
                border = if (ip == ipAddress) BorderStroke(1.dp, accent) else null
            ) {
                Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.Share, contentDescription = null, tint = accent)
                    Spacer(Modifier.width(16.dp))
                    Column(Modifier.weight(1f)) {
                        Text(name, color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 15.sp)
                        Text("$ip — $desc", color = DS.TextSecondary, fontSize = 12.sp)
                    }
                    Icon(Icons.AutoMirrored.Filled.ArrowForward, contentDescription = null, tint = DS.TextSecondary)
                }
            }
        }
    }
}

@Composable
fun DiagnosticsTab(isConnected: Boolean, connState: Int, isDsdActive: Boolean, stats: FloatArray, accentColor: Color, audioEngine: AudioEngine) {
    val jitter = stats.getOrElse(0) { 0f }
    val packets = stats.getOrElse(1) { 0f }
    val drops = stats.getOrElse(2) { 0f }
    val latencyMs = stats.getOrElse(3) { 0f }
    
    Column {
        Text("Real-Time Telemetry Dashboard", color=DS.TextSecondary, fontSize=13.sp)
        Spacer(Modifier.height(12.dp))
        
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MetricCard("Latency", String.format(java.util.Locale.US, "%.1f ms", latencyMs), accentColor, Modifier.weight(1f))
            MetricCard("Buffer Depth", String.format(java.util.Locale.US, "%.0f frames", jitter), DS.AccentCyan, Modifier.weight(1f))
        }
        
        Spacer(Modifier.height(8.dp))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MetricCard("Packets Received", String.format(java.util.Locale.US, "%.0f", packets), DS.AccentGreen, Modifier.weight(1f))
            MetricCard("Dropped Frames", String.format(java.util.Locale.US, "%.0f", drops), DS.AccentAmber, Modifier.weight(1f))
        }
        
        Spacer(Modifier.height(14.dp))
        
        Card(
            shape = RoundedCornerShape(14.dp),
            colors = CardDefaults.cardColors(containerColor = DS.Surface),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(Modifier.padding(16.dp)) {
                Text("Native Engine Status", color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 15.sp)
                Spacer(Modifier.height(8.dp))
                DiagnosticRow("Audio API", "Android Oboe / AAudio (Exclusive)")
                DiagnosticRow("Output Channels", "2 Channel Bit-Perfect Stereo")
                DiagnosticRow("Sampling Rate", "48,000 Hz Studio Standard")
                DiagnosticRow("DSD Native Mode", if (isDsdActive) "Active (DoP 1-Bit Stream)" else "Inactive (PCM / Float)")
                val bitDepth = if (isConnected) audioEngine.getStreamBitDepth() else "Waiting for stream..."
                val sampleRate = if (isConnected) "${audioEngine.getStreamSampleRate()} Hz" else "Waiting for stream..."
                DiagnosticRow("Bit-Depth Engine", bitDepth)
                DiagnosticRow("Hardware Sample Rate", sampleRate)
                DiagnosticRow("Engine State", if (connState==3) "Receiving Active UDP Stream" else if(connState==2) "Listening / Waiting" else "Init / Idle")
            }
        }
    }
}

@Composable
fun MetricCard(title: String, value: String, valueColor: Color, modifier: Modifier = Modifier) {
    Box(
        modifier.clip(RoundedCornerShape(14.dp)).background(DS.Surface).padding(14.dp)
    ) {
        Column {
            Text(title, color = DS.TextSecondary, fontSize = 11.sp)
            Spacer(Modifier.height(4.dp))
            Text(value, color = valueColor, fontSize = 18.sp, fontWeight = FontWeight.ExtraBold)
        }
    }
}

@Composable
fun DiagnosticRow(label: String, value: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 3.dp), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, color = DS.TextSecondary, fontSize = 12.sp)
        Text(value, color = DS.TextPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
fun SettingsTab(accent: Color, jitterFrames: Int, onJitterChanged: (Int) -> Unit) {
    // M3 FIX: Removed duplicate EQ controls that were present on the main EQ tab.
    Column {
        Text("Audio Engine Configuration", color=DS.TextSecondary, fontSize=13.sp)
        Spacer(Modifier.height(12.dp))
        
        Card(
            shape = RoundedCornerShape(14.dp),
            colors = CardDefaults.cardColors(containerColor = DS.Surface),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(Modifier.padding(16.dp)) {
                Text("System & Connection", color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 15.sp)
                Spacer(Modifier.height(10.dp))
                Text("Version: 1.0 (Build 2)\nAudio API: Oboe AAudio\nFormat: Floating Point 64-bit Core", color = DS.TextSecondary, fontSize = 13.sp)
                
                Spacer(Modifier.height(20.dp))
                Text("Jitter Buffer Latency", color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 15.sp)
                Spacer(Modifier.height(4.dp))
                Text("Controls the minimum internal buffering (in frames). Lower is faster, higher is more stable.", color = DS.TextSecondary, fontSize = 13.sp)
                Spacer(Modifier.height(8.dp))
                Text("$jitterFrames frames (${String.format(java.util.Locale.US, "%.1f", jitterFrames / 48.0)} ms)", color = accent, fontWeight = FontWeight.Bold, fontSize = 14.sp)
                Slider(
                    value = jitterFrames.toFloat(),
                    onValueChange = { onJitterChanged(it.toInt()) },
                    valueRange = 10f..2400f,
                    colors = SliderDefaults.colors(thumbColor = accent, activeTrackColor = accent)
                )
            }
        }
    }
}

@Composable
fun FullscreenVisualizer(accent: Color, visualizerData: Float, fftSpectrum: FloatArray, onClose: ()->Unit) {
    Box(Modifier.fillMaxSize().background(Color.Black).clickable { onClose() }, contentAlignment = Alignment.Center) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val barWidth = size.width / 16f
            for (i in 0 until 16) {
                val amp = (fftSpectrum.getOrElse(i) { 0f }).coerceIn(0f, 1f)
                val barHeight = amp * size.height * 0.85f
                drawRect(
                    color = accent.copy(alpha = 0.4f + amp * 0.55f),
                    topLeft = Offset(i * barWidth + 3f, size.height - barHeight),
                    size = Size(barWidth - 6f, barHeight)
                )
            }
        }
        val sizeAnim by animateFloatAsState(
            targetValue = 120f + (visualizerData * 350f), 
            animationSpec = spring(dampingRatio = Spring.DampingRatioMediumBouncy)
        )
        Box(Modifier.size(sizeAnim.dp).clip(CircleShape).background(accent.copy(alpha=0.75f)))
        Text("TAP ANYWHERE TO CLOSE VISUALIZER", color=Color.White.copy(alpha=0.6f), modifier=Modifier.align(Alignment.BottomCenter).padding(36.dp), fontSize=12.sp, fontWeight=FontWeight.Bold)
    }
}

@Composable
fun LogsTab(accent: Color, logLines: MutableList<String>, modifier: Modifier = Modifier) {
    val listState = androidx.compose.foundation.lazy.rememberLazyListState()
    @Suppress("DEPRECATION")
    val clipboardManager = LocalClipboardManager.current
    var selectedFilter by remember { mutableStateOf("All") }
    
    // Auto-scroll to bottom when new lines arrive
    LaunchedEffect(logLines.size) {
        if (logLines.isNotEmpty()) {
            listState.animateScrollToItem(logLines.size - 1)
        }
    }
    
    val filteredLogs = remember(logLines.size, selectedFilter) {
        when (selectedFilter) {
            "Error" -> logLines.filter { it.contains(" E/") || it.contains(" E ") || it.contains("FATAL") }
            "Warn" -> logLines.filter { it.contains(" W/") || it.contains(" W ") }
            "Info" -> logLines.filter { it.contains(" I/") || it.contains(" I ") }
            else -> logLines.toList()
        }
    }
    
    Column(modifier) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text("Application & Native DSP Logs", color = DS.TextSecondary, fontSize = 13.sp)
            Row {
                TextButton(onClick = { logLines.clear() }, contentPadding = PaddingValues(4.dp)) {
                    Text("Clear", fontSize = 11.sp, color = DS.TextSecondary)
                }
                TextButton(onClick = { 
                    clipboardManager.setText(AnnotatedString(logLines.joinToString("\n")))
                }, contentPadding = PaddingValues(4.dp)) {
                    Icon(Icons.Default.ContentCopy, "Copy", modifier = Modifier.size(14.dp), tint = accent)
                    Spacer(Modifier.width(4.dp))
                    Text("Copy All", fontSize = 11.sp, color = accent)
                }
            }
        }
        
        Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf("All", "Info", "Warn", "Error").forEach { filter ->
                val selected = selectedFilter == filter
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(16.dp))
                        .background(if (selected) accent.copy(alpha = 0.2f) else DS.Surface)
                        .border(1.dp, if (selected) accent else Color.Transparent, RoundedCornerShape(16.dp))
                        .clickable { selectedFilter = filter }
                        .padding(horizontal = 12.dp, vertical = 6.dp)
                ) {
                    Text(filter, fontSize = 11.sp, color = if (selected) accent else DS.TextSecondary)
                }
            }
        }
        
        Box(
            Modifier
                .fillMaxSize()
                .clip(RoundedCornerShape(14.dp))
                .background(DS.Surface)
                .padding(12.dp)
        ) {
            if (filteredLogs.isEmpty()) {
                Text(
                    if (logLines.isEmpty()) "Waiting for logs...\n\nLogs will appear here when the audio engine is running." else "No logs match the current filter.",
                    color = DS.TextSecondary,
                    fontSize = 12.sp,
                    modifier = Modifier.align(Alignment.Center)
                )
            } else {
                androidx.compose.foundation.lazy.LazyColumn(
                    state = listState,
                    modifier = Modifier.fillMaxSize()
                ) {
                    items(filteredLogs) { line ->
                        val isError = line.contains(" E/") || line.contains(" E ") || line.contains("FATAL")
                        val isWarn = line.contains(" W/") || line.contains(" W ")
                        val color = when {
                            isError -> Color(0xFFEF4444)
                            isWarn -> DS.AccentAmber
                            line.contains(" I/") -> DS.TextPrimary
                            else -> DS.TextSecondary
                        }
                        
                        Box(modifier = Modifier
                            .fillMaxWidth()
                            .background(if (isError) Color(0xFFEF4444).copy(alpha=0.1f) else Color.Transparent)
                            .padding(horizontal = 2.dp, vertical = 1.dp)
                        ) {
                            Text(
                                text = line,
                                color = color,
                                fontSize = 10.sp, // Slightly larger, was 9sp
                                fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace,
                                lineHeight = 13.sp
                            )
                        }
                    }
                }
            }
        }
    }
}

