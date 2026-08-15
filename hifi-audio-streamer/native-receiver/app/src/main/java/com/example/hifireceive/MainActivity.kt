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
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.*
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.*
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.*
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import androidx.core.content.ContextCompat
import androidx.core.content.edit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.*
import kotlin.random.Random
import kotlin.time.Duration.Companion.milliseconds

// ─── AUDIO THEMES ────────────────────────────────────────────────────────────
enum class StudioTheme(
    val title: String,
    val primary: Color,
    val secondary: Color,
    val glow: Color
) {
    AURORA("Aurora Cyan", Color(0xFF00F2FE), Color(0xFF818CF8), Color(0xFF38BDF8)),
    TUBE_GLOW("McIntosh Tube", Color(0xFF00E5FF), Color(0xFFF59E0B), Color(0xFF38BDF8)),
    CYBERPUNK("Synthwave", Color(0xFFFF007F), Color(0xFF9D4EDD), Color(0xFFFF70A6)),
    MATRIX("Matrix Emerald", Color(0xFF10B981), Color(0xFF06B6D4), Color(0xFF34D399))
}

object DS {
    val VoidBg = Color(0xFF050811)
    val GlassCard = Color(0xF20E1526)
    val GlassCardElevated = Color(0xFF162139)
    val DockBackground = Color(0xF60B1222)
    val MilledWell = Color(0xFF070B16)

    val TextPure = Color(0xFFFFFFFF)
    val TextPrimary = Color(0xFFF1F5F9)
    val TextSecondary = Color(0xFF94A3B8)
    val TextMuted = Color(0xFF64748B)

    val EmeraldPulse = Color(0xFF10B981)
    val AmberWarmth = Color(0xFFF59E0B)
    val CrimsonRedline = Color(0xFFEF4444)
    val GoldMaster = Color(0xFFFBBF24)

    val Border = Color(0x1FFFFFFF)
    val BorderFocus = Color(0x9900F2FE)
    val Divider = Color(0x14FFFFFF)

    val GlassBorder = Brush.linearGradient(
        colors = listOf(Color(0x45FFFFFF), Color(0x0EFFFFFF), Color(0x2500F2FE), Color(0x06FFFFFF)),
        start = Offset(0f, 0f),
        end = Offset(400f, 400f)
    )

    val DockBorder = Brush.horizontalGradient(
        listOf(Color(0x35FFFFFF), Color(0x1500F2FE), Color(0x35FFFFFF))
    )

    val GoldBadgeBorder = Brush.horizontalGradient(
        listOf(Color(0xFFFFD166), Color(0xFFFFA751))
    )
}

val EQ_FREQUENCIES = listOf("31Hz", "62Hz", "125Hz", "250Hz", "500Hz", "1k", "2k", "4k", "8k", "16k")

val EQ_PRESETS = mapOf(
    "Reference Pure" to floatArrayOf(0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
    "Audiophile Pure" to floatArrayOf(2.5f, 1.5f, 0f, -0.5f, 0f, 0.5f, 1.5f, 2.5f, 3.5f, 4.5f),
    "Sub-Bass Impact" to floatArrayOf(7.0f, 5.5f, 4.0f, 2.0f, 0.5f, 0f, 0f, 1.0f, 2.0f, 3.0f),
    "Crystal Treble" to floatArrayOf(-1f, 0f, 0f, 1f, 2f, 3.5f, 5.5f, 7.0f, 8.5f, 9.5f),
    "Studio Vocalist" to floatArrayOf(-2.0f, -1.0f, 0f, 3.0f, 5.0f, 5.0f, 4.0f, 2.0f, 0f, -1.0f),
    "Spatial Gaming" to floatArrayOf(3.5f, 2.0f, -1f, 1.5f, 3.0f, 2.5f, 1.0f, 3.0f, 5.0f, 3.5f)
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
            val colors = darkColorScheme(
                background = DS.VoidBg,
                surface = DS.GlassCard,
                onBackground = DS.TextPrimary,
                onSurface = DS.TextPrimary,
                primary = Color(0xFF00F2FE)
            )

            MaterialTheme(colorScheme = colors) {
                MainUI(
                    audioEngine = audioEngine,
                    initialHandle = engineHandle,
                    onEngineHandleChange = { engineHandle = it },
                    onStartService = { ip, depth ->
                        try {
                            wakeLock?.acquire(10 * 60 * 1000L)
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
    val currentContext = LocalContext.current
    val prefs = currentContext.getSharedPreferences("HiFiPrefs", Context.MODE_PRIVATE)
    var showFullscreen by remember { mutableStateOf(false) }
    var engineHandle by remember { mutableLongStateOf(initialHandle) }

    val pagerState = rememberPagerState(pageCount = { 4 })
    val coroutineScope = rememberCoroutineScope()

    var activeTheme by remember {
        val savedThemeName = prefs.getString("theme", StudioTheme.AURORA.name) ?: StudioTheme.AURORA.name
        mutableStateOf(try { StudioTheme.valueOf(savedThemeName) } catch (_: Exception) { StudioTheme.AURORA })
    }

    var ipAddress by remember { mutableStateOf(prefs.getString("lastIp", "192.168.1.50") ?: "192.168.1.50") }
    var e2eeKey by remember { mutableStateOf(prefs.getString("lastKey", "") ?: "") }
    var masterVolume by remember { mutableFloatStateOf(prefs.getFloat("lastVol", 1.0f)) }
    var isMuted by remember { mutableStateOf(false) }

    // DSP States
    var eqEnabled by remember { mutableStateOf(true) }
    var spatializerOn by remember { mutableStateOf(false) }
    var normalizerOn by remember { mutableStateOf(false) }
    var isDsdActive by remember { mutableStateOf(false) }
    var eqGains by remember { mutableStateOf(floatArrayOf(0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f)) }
    var selectedPreset by remember { mutableStateOf("Reference Pure") }
    var visualizerMode by remember { mutableStateOf("Arc Reactor") } // "Arc Reactor", "McIntosh VU", "Aurora FFT", "Cathode CRT"

    // Telemetry Polling States
    var connState by remember { mutableIntStateOf(0) }
    var visualizerData by remember { mutableFloatStateOf(0f) }
    var jitterBufferFrames by remember { mutableIntStateOf(prefs.getInt("jitterFrames", 96)) }
    val fftSpectrum = remember { FloatArray(28) }
    val streamStats = remember { FloatArray(4) }

    val logLines = remember { mutableStateListOf<String>() }
    var connectionLost by remember { mutableStateOf(false) }

    // Throttled logcat reader (300ms batching)
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) {
            val myPid = android.os.Process.myPid().toString()
            try {
                val process = Runtime.getRuntime().exec(arrayOf("logcat", "-v", "brief"))
                val reader = java.io.BufferedReader(java.io.InputStreamReader(process.inputStream))
                val chunk = mutableListOf<String>()
                var lastUpdate = System.currentTimeMillis()
                while (isActive) {
                    val line = reader.readLine() ?: break
                    if (line.contains("($myPid)") || line.contains("HiFi") || line.contains("AudioEngine") || line.contains("Oboe")) {
                        chunk.add(line)
                    }
                    val now = System.currentTimeMillis()
                    if (now - lastUpdate > 300) {
                        if (chunk.isNotEmpty()) {
                            val snapshot = chunk.toList()
                            chunk.clear()
                            withContext(Dispatchers.Main) {
                                logLines.addAll(snapshot)
                                if (logLines.size > 500) {
                                    logLines.removeRange(0, logLines.size - 500)
                                }
                            }
                        }
                        lastUpdate = now
                    }
                }
            } catch (_: Exception) {}
        }
    }

    val isConnected = engineHandle != 0L
    val accentColor = activeTheme.primary

    // Audio polling loop (30 FPS)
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
                audioEngine.rebuildAudioStream(newRate)
            }
            if (newRate > 0) currentRunningSampleRate = newRate

            if (connState == 1) {
                timeoutTicks++
                if (timeoutTicks > 900) {
                    audioEngine.stopEngine(engineHandle)
                    engineHandle = 0L
                    onEngineHandleChange(0L)
                    onStopService()
                    connectionLost = true
                }
            } else {
                timeoutTicks = 0
            }
            delay(33.milliseconds)
        }
        if (engineHandle == 0L) {
            connState = 0
            visualizerData = 0f
            fftSpectrum.fill(0f)
            streamStats.fill(0f)
            isDsdActive = false
        }
    }

    Scaffold(
        containerColor = DS.VoidBg,
        bottomBar = {
            if (!showFullscreen) {
                FloatingIslandStudioDock(
                    currentPage = pagerState.currentPage,
                    onSelectPage = { page ->
                        coroutineScope.launch {
                            pagerState.animateScrollToPage(
                                page,
                                animationSpec = spring(
                                    dampingRatio = Spring.DampingRatioNoBouncy,
                                    stiffness = Spring.StiffnessMedium
                                )
                            )
                        }
                    },
                    accentColor = accentColor
                )
            }
        }
    ) { innerPadding ->
        Box(
            Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .drawBehind {
                    drawCircle(
                        brush = Brush.radialGradient(
                            colors = listOf(activeTheme.secondary.copy(alpha = 0.08f), Color.Transparent),
                            center = Offset(size.width * 0.2f, size.height * 0.12f),
                            radius = size.width * 0.75f
                        )
                    )
                    drawCircle(
                        brush = Brush.radialGradient(
                            colors = listOf(activeTheme.primary.copy(alpha = 0.06f), Color.Transparent),
                            center = Offset(size.width * 0.85f, size.height * 0.65f),
                            radius = size.width * 0.6f
                        )
                    )
                }
        ) {
            if (showFullscreen) {
                FullscreenVisualizer(accentColor, visualizerData, fftSpectrum, visualizerMode, activeTheme) { showFullscreen = false }
            } else {
                Column(Modifier.fillMaxSize()) {
                    // ── Dynamic Live Audio Island Header ──────────────────────
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 18.dp, vertical = 10.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        // Live Audio Island Capsule
                        Box(
                            Modifier
                                .clip(RoundedCornerShape(20.dp))
                                .background(DS.GlassCardElevated)
                                .border(1.dp, DS.Border, RoundedCornerShape(20.dp))
                                .padding(horizontal = 10.dp, vertical = 5.dp)
                        ) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Row(
                                    modifier = Modifier.height(12.dp),
                                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                                    verticalAlignment = Alignment.Bottom
                                ) {
                                    val bar1H = if (isConnected) (fftSpectrum.getOrElse(2) { 0.2f } * 10f).coerceIn(2f, 12f) else 3f
                                    val bar2H = if (isConnected) (fftSpectrum.getOrElse(6) { 0.4f } * 12f).coerceIn(3f, 12f) else 4f
                                    val bar3H = if (isConnected) (fftSpectrum.getOrElse(10) { 0.3f } * 10f).coerceIn(2f, 12f) else 2f

                                    Box(Modifier.width(2.5.dp).height(bar1H.dp).clip(RoundedCornerShape(1.dp)).background(accentColor))
                                    Box(Modifier.width(2.5.dp).height(bar2H.dp).clip(RoundedCornerShape(1.dp)).background(accentColor))
                                    Box(Modifier.width(2.5.dp).height(bar3H.dp).clip(RoundedCornerShape(1.dp)).background(accentColor))
                                }
                                Spacer(Modifier.width(7.dp))
                                Text(
                                    if (isConnected) "OBOE MMAP DIRECT" else "STANDBY",
                                    color = if (isConnected) accentColor else DS.TextMuted,
                                    fontSize = 10.sp,
                                    fontWeight = FontWeight.Black,
                                    letterSpacing = 0.5.sp
                                )
                            }
                        }

                        // Right side: Gold Badge & Theme Switcher
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            Box(
                                Modifier
                                    .clip(RoundedCornerShape(6.dp))
                                    .background(Color(0xFF221A06))
                                    .border(1.dp, DS.GoldBadgeBorder, RoundedCornerShape(6.dp))
                                    .padding(horizontal = 7.dp, vertical = 3.dp)
                            ) {
                                Text(
                                    if (isDsdActive) "DSD 1-BIT" else "32-BIT 768k",
                                    color = DS.GoldMaster,
                                    fontSize = 10.sp,
                                    fontWeight = FontWeight.Black,
                                    letterSpacing = 0.4.sp
                                )
                            }

                            Box(
                                Modifier
                                    .clip(RoundedCornerShape(8.dp))
                                    .background(DS.GlassCardElevated)
                                    .border(1.dp, DS.Border, RoundedCornerShape(8.dp))
                                    .clickable {
                                        val themes = StudioTheme.entries
                                        val nextIdx = (activeTheme.ordinal + 1) % themes.size
                                        activeTheme = themes[nextIdx]
                                        prefs.edit { putString("theme", activeTheme.name) }
                                    }
                                    .padding(horizontal = 7.dp, vertical = 4.dp)
                            ) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Box(Modifier.size(7.dp).clip(CircleShape).background(accentColor))
                                    Spacer(Modifier.width(4.dp))
                                    Text(activeTheme.title, color = DS.TextPrimary, fontSize = 10.sp, fontWeight = FontWeight.Bold)
                                }
                            }

                            if (connectionLost) {
                                TextButton(
                                    onClick = {
                                        connectionLost = false
                                        val h = audioEngine.startEngine(ipAddress)
                                        if (h != 0L) {
                                            engineHandle = h
                                            onEngineHandleChange(h)
                                            audioEngine.setEncryptionKey(h, e2eeKey)
                                            audioEngine.setVolume(h, if (isMuted) 0f else masterVolume)
                                            audioEngine.setEqGains(h, eqGains, eqEnabled)
                                            audioEngine.setSpatializerEnabled(h, spatializerOn)
                                            audioEngine.setLoudnessNormalizerEnabled(h, normalizerOn)
                                            onStartService(ipAddress, "Dynamic")
                                        }
                                    },
                                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp)
                                ) {
                                    Icon(Icons.Default.Refresh, "Retry", tint = DS.AmberWarmth, modifier = Modifier.size(13.dp))
                                    Spacer(Modifier.width(3.dp))
                                    Text("Retry", color = DS.AmberWarmth, fontSize = 11.sp, fontWeight = FontWeight.Bold)
                                }
                            }
                        }
                    }

                    HorizontalDivider(color = DS.Divider, thickness = 1.dp)

                    // ── 120 FPS Fluid Pager ──────────────────────────────────
                    HorizontalPager(
                        state = pagerState,
                        modifier = Modifier.fillMaxSize(),
                        beyondViewportPageCount = 1
                    ) { page ->
                        when (page) {
                            0 -> {
                                var connectError by remember { mutableStateOf(false) }
                                var isDiscovering by remember { mutableStateOf(false) }
                                val scroll0 = rememberScrollState()
                                Column(
                                    Modifier
                                        .fillMaxSize()
                                        .verticalScroll(scroll0)
                                        .padding(horizontal = 16.dp, vertical = 12.dp)
                                ) {
                                    ListenNowTab(
                                        accent = accentColor,
                                        activeTheme = activeTheme,
                                        isConnected = isConnected,
                                        connState = connState,
                                        isDsdActive = isDsdActive,
                                        fftSpectrum = fftSpectrum,
                                        visualizerData = visualizerData,
                                        visualizerMode = visualizerMode,
                                        onToggleVisualizerMode = {
                                            visualizerMode = when (visualizerMode) {
                                                "Arc Reactor" -> "McIntosh VU"
                                                "McIntosh VU" -> "Aurora FFT"
                                                "Aurora FFT" -> "Cathode CRT"
                                                else -> "Arc Reactor"
                                            }
                                        },
                                        ipAddress = ipAddress,
                                        onIpChange = {
                                            ipAddress = it
                                            connectError = false
                                            prefs.edit { putString("lastIp", it) }
                                        },
                                        e2eeKey = e2eeKey,
                                        onKeyChange = {
                                            e2eeKey = it
                                            prefs.edit { putString("lastKey", it) }
                                            if (engineHandle != 0L) audioEngine.setEncryptionKey(engineHandle, it)
                                        },
                                        onToggleConnection = {
                                            if (!isConnected) {
                                                val normalizedIp = normalizeReceiverAddress(ipAddress)
                                                val ipValid = normalizedIp.matches(Regex("""^\d{1,3}(\.\d{1,3}){3}$""")) || normalizedIp.matches(Regex("""^[A-Za-z0-9.-]+$"""))
                                                if (!ipValid) {
                                                    connectError = true
                                                    return@ListenNowTab
                                                }
                                                connectError = false
                                                val h = audioEngine.startEngine(normalizedIp)
                                                if (h != 0L) {
                                                    engineHandle = h
                                                    onEngineHandleChange(h)
                                                    audioEngine.setEncryptionKey(h, e2eeKey)
                                                    audioEngine.setVolume(h, if (isMuted) 0f else masterVolume)
                                                    audioEngine.setEqGains(h, eqGains, eqEnabled)
                                                    audioEngine.setSpatializerEnabled(h, spatializerOn)
                                                    audioEngine.setLoudnessNormalizerEnabled(h, normalizerOn)
                                                    onStartService(normalizedIp, "Dynamic")
                                                } else {
                                                    connectError = true
                                                }
                                            } else {
                                                audioEngine.stopEngine(engineHandle)
                                                engineHandle = 0L
                                                onEngineHandleChange(0L)
                                                onStopService()
                                            }
                                        },
                                        connectError = connectError,
                                        masterVolume = masterVolume,
                                        isMuted = isMuted,
                                        onToggleMute = {
                                            isMuted = !isMuted
                                            if (engineHandle != 0L) {
                                                audioEngine.setVolume(engineHandle, if (isMuted) 0f else masterVolume)
                                            }
                                        },
                                        onVolChange = {
                                            masterVolume = it
                                            prefs.edit { putFloat("lastVol", it) }
                                            if (engineHandle != 0L && !isMuted) {
                                                audioEngine.setVolume(engineHandle, it)
                                            }
                                        },
                                        isDiscovering = isDiscovering,
                                        onDiscover = {
                                            isDiscovering = true
                                            val appCtx = currentContext.applicationContext
                                            coroutineScope.launch(Dispatchers.IO) {
                                                val wifi = appCtx.getSystemService(Context.WIFI_SERVICE) as android.net.wifi.WifiManager
                                                val lock = wifi.createMulticastLock("HiFiDiscover")
                                                lock.setReferenceCounted(false)
                                                lock.acquire()

                                                val found = audioEngine.discoverBroadcasterIp()

                                                if (lock.isHeld) lock.release()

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
                            }
                            1 -> {
                                val scroll1 = rememberScrollState()
                                Column(
                                    Modifier
                                        .fillMaxSize()
                                        .verticalScroll(scroll1)
                                        .padding(horizontal = 16.dp, vertical = 12.dp)
                                ) {
                                    EqualizerTab(
                                        accent = accentColor,
                                        enabled = eqEnabled,
                                        onToggleEnabled = {
                                            eqEnabled = it
                                            if (engineHandle != 0L) audioEngine.setEqGains(engineHandle, eqGains, it)
                                        },
                                        spatializerOn = spatializerOn,
                                        onToggleSpatializer = {
                                            spatializerOn = it
                                            if (engineHandle != 0L) audioEngine.setSpatializerEnabled(engineHandle, it)
                                        },
                                        normalizerOn = normalizerOn,
                                        onToggleNormalizer = {
                                            normalizerOn = it
                                            if (engineHandle != 0L) audioEngine.setLoudnessNormalizerEnabled(engineHandle, it)
                                        },
                                        gains = eqGains,
                                        selectedPreset = selectedPreset,
                                        onSelectPreset = { presetName, gains ->
                                            selectedPreset = presetName
                                            eqGains = gains.clone()
                                            if (engineHandle != 0L) audioEngine.setEqGains(engineHandle, eqGains, eqEnabled)
                                        },
                                        onGainChange = { bandIdx, gainVal ->
                                            val ng = eqGains.clone()
                                            ng[bandIdx] = gainVal
                                            eqGains = ng
                                            selectedPreset = "Custom"
                                            if (engineHandle != 0L) audioEngine.setEqGains(engineHandle, ng, eqEnabled)
                                        }
                                    )
                                }
                            }
                            2 -> {
                                val scroll2 = rememberScrollState()
                                Column(
                                    Modifier
                                        .fillMaxSize()
                                        .verticalScroll(scroll2)
                                        .padding(horizontal = 16.dp, vertical = 12.dp)
                                ) {
                                    TelemetryTab(
                                        isConnected = isConnected,
                                        connState = connState,
                                        isDsdActive = isDsdActive,
                                        stats = streamStats,
                                        accentColor = accentColor,
                                        audioEngine = audioEngine,
                                        ipAddress = ipAddress,
                                        onSelectIp = {
                                            ipAddress = it
                                            prefs.edit { putString("lastIp", it) }
                                            coroutineScope.launch { pagerState.animateScrollToPage(0) }
                                        }
                                    )
                                }
                            }
                            3 -> {
                                Column(
                                    Modifier
                                        .fillMaxSize()
                                        .padding(horizontal = 16.dp, vertical = 12.dp)
                                ) {
                                    SystemTab(
                                        accent = accentColor,
                                        jitterFrames = jitterBufferFrames,
                                        onJitterChanged = { newFrames ->
                                            jitterBufferFrames = newFrames
                                            prefs.edit { putInt("jitterFrames", newFrames) }
                                            if (engineHandle != 0L) audioEngine.setJitterBufferFrames(engineHandle, newFrames)
                                        },
                                        logLines = logLines
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ── Floating Island Studio Dock ──────────────────────────────────────────────
@Composable
fun FloatingIslandStudioDock(
    currentPage: Int,
    onSelectPage: (Int) -> Unit,
    accentColor: Color
) {
    val haptic = LocalHapticFeedback.current

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(horizontal = 20.dp, vertical = 12.dp),
        contentAlignment = Alignment.Center
    ) {
        Surface(
            modifier = Modifier
                .fillMaxWidth()
                .height(64.dp),
            shape = RoundedCornerShape(32.dp),
            color = DS.DockBackground,
            border = BorderStroke(1.dp, DS.DockBorder),
            shadowElevation = 14.dp
        ) {
            Row(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 8.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                val dockItems = listOf(
                    Triple(Icons.Default.PlayArrow, "Studio", 0),
                    Triple(Icons.Default.GraphicEq, "Sculptor", 1),
                    Triple(Icons.AutoMirrored.Filled.ShowChart, "Telemetry", 2),
                    Triple(Icons.Default.Settings, "Engine", 3)
                )

                dockItems.forEach { (icon, label, idx) ->
                    val isSelected = currentPage == idx

                    val itemBgColor by animateColorAsState(
                        targetValue = if (isSelected) accentColor.copy(alpha = 0.16f) else Color.Transparent,
                        animationSpec = tween(200),
                        label = "dock_bg_$idx"
                    )

                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight()
                            .clip(RoundedCornerShape(24.dp))
                            .background(itemBgColor)
                            .border(
                                width = 1.dp,
                                color = if (isSelected) accentColor.copy(alpha = 0.45f) else Color.Transparent,
                                shape = RoundedCornerShape(24.dp)
                            )
                            .clickable(
                                indication = null,
                                interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }
                            ) {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                onSelectPage(idx)
                            },
                        contentAlignment = Alignment.Center
                    ) {
                        Column(
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.Center
                        ) {
                            Icon(
                                imageVector = icon,
                                contentDescription = label,
                                tint = if (isSelected) accentColor else DS.TextMuted,
                                modifier = Modifier.size(20.dp)
                            )
                            Spacer(Modifier.height(2.dp))
                            Text(
                                text = label,
                                color = if (isSelected) DS.TextPure else DS.TextMuted,
                                fontSize = 10.sp,
                                fontWeight = if (isSelected) FontWeight.Black else FontWeight.Medium,
                                letterSpacing = 0.2.sp
                            )
                        }
                    }
                }
            }
        }
    }
}

// ── Tab 0: Listen Now ────────────────────────────────────────────────────────
@Composable
fun ListenNowTab(
    accent: Color,
    activeTheme: StudioTheme,
    isConnected: Boolean,
    connState: Int,
    isDsdActive: Boolean,
    fftSpectrum: FloatArray,
    visualizerData: Float,
    visualizerMode: String,
    onToggleVisualizerMode: () -> Unit,
    ipAddress: String,
    onIpChange: (String) -> Unit,
    e2eeKey: String,
    onKeyChange: (String) -> Unit,
    onToggleConnection: () -> Unit,
    connectError: Boolean,
    masterVolume: Float,
    isMuted: Boolean,
    onToggleMute: () -> Unit,
    onVolChange: (Float) -> Unit,
    isDiscovering: Boolean,
    onDiscover: () -> Unit,
    onShowFullscreen: () -> Unit
) {
    val clipboardManager = LocalClipboardManager.current
    val haptic = LocalHapticFeedback.current

    // Smooth physics animated angle for the Arc Reactor & VU Needle
    val infiniteTransition = rememberInfiniteTransition(label = "living_canvas")
    val orbitRotation by infiniteTransition.animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(tween(20000, easing = LinearEasing), RepeatMode.Restart),
        label = "orbit"
    )

    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
        // ── 1. The Living Canvas Hero Deck ──────────────────────────────────
        Card(
            shape = RoundedCornerShape(22.dp),
            colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
            border = BorderStroke(1.dp, DS.GlassBorder),
            modifier = Modifier
                .fillMaxWidth()
                .height(215.dp)
                .clickable { onShowFullscreen() }
        ) {
            Box(Modifier.fillMaxSize()) {
                when (visualizerMode) {
                    "Arc Reactor" -> {
                        // 360° Stargate Arc Reactor Radial Spectrum with Particle Physics
                        Canvas(modifier = Modifier.fillMaxSize()) {
                            val center = Offset(size.width * 0.5f, size.height * 0.52f)
                            val baseRadius = size.height * 0.25f
                            val rayCount = 48
                            val radStep = (2f * Math.PI.toFloat()) / rayCount

                            // Central glowing holographic core
                            drawCircle(
                                brush = Brush.radialGradient(
                                    listOf(accent.copy(alpha = 0.45f), activeTheme.secondary.copy(alpha = 0.15f), Color.Transparent),
                                    center = center,
                                    radius = baseRadius * 1.8f
                                )
                            )

                            // Radiating 48 Laser Spikes
                            for (i in 0 until rayCount) {
                                val angle = i * radStep + (orbitRotation * Math.PI.toFloat() / 180f)
                                val amp = (fftSpectrum.getOrElse(i % 28) { 0.05f }).coerceIn(0.02f, 1f)
                                val rayLen = baseRadius + (amp * size.height * 0.28f)

                                val startX = center.x + cos(angle) * (baseRadius * 0.75f)
                                val startY = center.y + sin(angle) * (baseRadius * 0.75f)
                                val endX = center.x + cos(angle) * rayLen
                                val endY = center.y + sin(angle) * rayLen

                                val color = if (i % 2 == 0) accent else activeTheme.secondary

                                drawLine(
                                    color = color.copy(alpha = (0.3f + amp * 0.7f)),
                                    start = Offset(startX, startY),
                                    end = Offset(endX, endY),
                                    strokeWidth = 2.5.dp.toPx(),
                                    cap = StrokeCap.Round
                                )
                            }

                            // Inner rotating ring
                            drawCircle(
                                color = accent,
                                radius = baseRadius * 0.75f,
                                center = center,
                                style = Stroke(width = 1.5.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(12f, 8f), orbitRotation))
                            )
                        }
                    }
                    "McIntosh VU" -> {
                        // McIntosh Vintage Dual Analog Dial Face
                        Canvas(modifier = Modifier.fillMaxSize()) {
                            val meterW = size.width * 0.45f
                            val meterH = size.height * 0.65f
                            val topY = size.height * 0.22f

                            val meters = listOf(
                                Pair(size.width * 0.04f, fftSpectrum.getOrElse(4) { 0.1f }),
                                Pair(size.width * 0.51f, fftSpectrum.getOrElse(8) { 0.1f })
                            )

                            for ((mX, amp) in meters) {
                                val meterRect = Rect(mX, topY, mX + meterW, topY + meterH)

                                // Vintage Turquoise Blue Dial Glow
                                drawRoundRect(
                                    brush = Brush.verticalGradient(
                                        listOf(Color(0xFF033342), Color(0xFF021720)),
                                        startY = topY,
                                        endY = topY + meterH
                                    ),
                                    topLeft = Offset(meterRect.left, meterRect.top),
                                    size = Size(meterRect.width, meterRect.height),
                                    cornerRadius = CornerRadius(12.dp.toPx(), 12.dp.toPx())
                                )

                                // Dial scale arc
                                val pivot = Offset(meterRect.center.x, meterRect.bottom + 10.dp.toPx())
                                val needleAngle = -45f + (amp.coerceIn(0f, 1f) * 90f)
                                val rad = (needleAngle - 90f) * (Math.PI.toFloat() / 180f)
                                val needleLen = meterH * 0.85f
                                val needleEnd = Offset(pivot.x + cos(rad) * needleLen, pivot.y + sin(rad) * needleLen)

                                // Needle shadow
                                drawLine(
                                    color = Color.Black.copy(alpha = 0.5f),
                                    start = Offset(pivot.x + 2f, pivot.y + 2f),
                                    end = Offset(needleEnd.x + 2f, needleEnd.y + 2f),
                                    strokeWidth = 2.dp.toPx()
                                )
                                // Red/Cyan Illuminated Needle
                                drawLine(
                                    color = if (amp > 0.85f) DS.CrimsonRedline else DS.AmberWarmth,
                                    start = pivot,
                                    end = needleEnd,
                                    strokeWidth = 2.dp.toPx(),
                                    cap = StrokeCap.Round
                                )

                                // Pivot cap
                                drawCircle(color = Color(0xFF1E293B), radius = 6.dp.toPx(), center = pivot)
                                drawCircle(color = DS.AmberWarmth, radius = 2.dp.toPx(), center = pivot)
                            }
                        }
                    }
                    "Aurora FFT" -> {
                        // 28-Band Crystal FFT Spectrum
                        Canvas(modifier = Modifier.fillMaxSize()) {
                            val barCount = 28
                            val totalSpacing = (barCount - 1) * 2.dp.toPx()
                            val barWidth = (size.width - totalSpacing - 24.dp.toPx()) / barCount
                            val startX = 12.dp.toPx()

                            val barGradient = Brush.verticalGradient(
                                colors = listOf(accent, activeTheme.secondary, Color(0xFFF43F5E).copy(alpha = 0.3f)),
                                startY = size.height * 0.12f,
                                endY = size.height
                            )

                            for (i in 0 until barCount) {
                                val amp = (fftSpectrum.getOrElse(i) { 0f }).coerceIn(0f, 1f)
                                val barHeight = max(5.dp.toPx(), amp * size.height * 0.70f)
                                val x = startX + i * (barWidth + 2.dp.toPx())
                                val y = size.height - barHeight - 10.dp.toPx()

                                drawRoundRect(
                                    brush = barGradient,
                                    topLeft = Offset(x, y),
                                    size = Size(barWidth, barHeight),
                                    cornerRadius = CornerRadius(3.dp.toPx(), 3.dp.toPx())
                                )

                                if (amp > 0.04f) {
                                    drawRoundRect(
                                        color = accent,
                                        topLeft = Offset(x, max(6.dp.toPx(), y - 4.dp.toPx())),
                                        size = Size(barWidth, 2.dp.toPx()),
                                        cornerRadius = CornerRadius(1.dp.toPx(), 1.dp.toPx())
                                    )
                                }
                            }
                        }
                    }
                    else -> {
                        // Dual Cathode CRT Oscilloscope
                        Canvas(modifier = Modifier.fillMaxSize()) {
                            val centerY = size.height * 0.55f
                            val wavePathL = Path()
                            val wavePathR = Path()
                            val points = 72
                            val stepX = size.width / points

                            wavePathL.moveTo(0f, centerY)
                            wavePathR.moveTo(0f, centerY)
                            for (i in 0..points) {
                                val amp = (fftSpectrum.getOrElse(i % 28) { 0f }).coerceIn(0f, 1f)
                                val yL = centerY + sin(i * 0.32f) * amp * (size.height * 0.38f)
                                val yR = centerY + cos(i * 0.32f) * amp * (size.height * 0.32f)
                                wavePathL.lineTo(i * stepX, yL)
                                wavePathR.lineTo(i * stepX, yR)
                            }

                            drawPath(
                                path = wavePathR,
                                color = activeTheme.secondary.copy(alpha = 0.5f),
                                style = Stroke(width = 2.dp.toPx(), cap = StrokeCap.Round)
                            )
                            drawPath(
                                path = wavePathL,
                                brush = Brush.horizontalGradient(listOf(accent, activeTheme.secondary)),
                                style = Stroke(width = 2.8.dp.toPx(), cap = StrokeCap.Round)
                            )
                        }
                    }
                }

                // Control Overlay
                Column(
                    Modifier
                        .fillMaxSize()
                        .padding(14.dp),
                    verticalArrangement = Arrangement.SpaceBetween
                ) {
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            val statusColor = when {
                                !isConnected -> DS.TextMuted
                                connState == 3 -> DS.EmeraldPulse
                                connState == 2 -> accent
                                else -> DS.AmberWarmth
                            }
                            val statusText = when {
                                !isConnected -> "STANDBY"
                                connState == 3 -> if (isDsdActive) "DSD BIT-PERFECT" else "32-BIT LOSSLESS"
                                connState == 2 -> "CARRIER SEARCH"
                                else -> "CONNECTING"
                            }

                            Box(
                                Modifier
                                    .size(7.dp)
                                    .clip(CircleShape)
                                    .background(statusColor)
                            )
                            Spacer(Modifier.width(6.dp))
                            Text(
                                statusText,
                                color = statusColor,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                letterSpacing = 0.4.sp
                            )
                        }

                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                            Box(
                                modifier = Modifier
                                    .clip(RoundedCornerShape(8.dp))
                                    .background(DS.GlassCardElevated)
                                    .border(1.dp, DS.Border, RoundedCornerShape(8.dp))
                                    .clickable {
                                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                        onToggleVisualizerMode()
                                    }
                                    .padding(horizontal = 8.dp, vertical = 4.dp)
                            ) {
                                Text(
                                    visualizerMode,
                                    color = accent,
                                    fontSize = 10.sp,
                                    fontWeight = FontWeight.Black,
                                    letterSpacing = 0.3.sp
                                )
                            }

                            Icon(
                                Icons.Default.Fullscreen,
                                contentDescription = "Fullscreen",
                                tint = DS.TextSecondary,
                                modifier = Modifier.size(18.dp)
                            )
                        }
                    }

                    Text(
                        "Tap card for 120Hz fullscreen monitor",
                        color = DS.TextMuted,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier.align(Alignment.End)
                    )
                }
            }
        }

        // ── 2. Endpoint Connection Card with 1-Tap Quick Presets ────────────
        Card(
            shape = RoundedCornerShape(20.dp),
            colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
            border = if (connectError) BorderStroke(1.dp, DS.CrimsonRedline) else BorderStroke(1.dp, DS.GlassBorder),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    "BROADCASTER NETWORK ENDPOINT",
                    color = DS.TextMuted,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    letterSpacing = 1.sp
                )

                // Quick Connect Chips
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    val quickEndpoints = listOf(
                        Pair("Studio LAN", "192.168.1.50"),
                        Pair("USB Link (<1ms)", "192.168.42.129"),
                        Pair("Localhost", "127.0.0.1")
                    )
                    quickEndpoints.forEach { (label, ip) ->
                        val isSelected = ipAddress == ip
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .clip(RoundedCornerShape(8.dp))
                                .background(if (isSelected) accent.copy(alpha = 0.15f) else DS.GlassCardElevated)
                                .border(1.dp, if (isSelected) accent else DS.Border, RoundedCornerShape(8.dp))
                                .clickable {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    onIpChange(ip)
                                }
                                .padding(vertical = 5.dp),
                            contentAlignment = Alignment.Center
                        ) {
                            Text(
                                label,
                                color = if (isSelected) accent else DS.TextSecondary,
                                fontSize = 9.sp,
                                fontWeight = FontWeight.Bold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                }

                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    OutlinedTextField(
                        value = ipAddress,
                        onValueChange = onIpChange,
                        placeholder = { Text("192.168.1.50 or Hostname", color = DS.TextMuted, fontSize = 13.sp) },
                        leadingIcon = { Icon(Icons.Default.Router, null, tint = accent, modifier = Modifier.size(18.dp)) },
                        trailingIcon = {
                            IconButton(onClick = {
                                val clip = clipboardManager.getText()?.text?.trim()
                                if (!clip.isNullOrEmpty()) {
                                    onIpChange(normalizeReceiverAddress(clip))
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                }
                            }) {
                                Icon(Icons.Default.ContentPaste, contentDescription = "Paste IP", tint = DS.TextSecondary, modifier = Modifier.size(16.dp))
                            }
                        },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                        shape = RoundedCornerShape(12.dp),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = DS.BorderFocus,
                            unfocusedBorderColor = DS.Border,
                            focusedTextColor = DS.TextPure,
                            unfocusedTextColor = DS.TextPrimary,
                            focusedContainerColor = DS.MilledWell,
                            unfocusedContainerColor = DS.MilledWell
                        )
                    )

                    Button(
                        onClick = {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            onDiscover()
                        },
                        enabled = !isDiscovering && !isConnected,
                        colors = ButtonDefaults.buttonColors(containerColor = DS.GlassCardElevated, contentColor = accent),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.height(52.dp),
                        border = BorderStroke(1.dp, DS.GlassBorder)
                    ) {
                        if (isDiscovering) {
                            CircularProgressIndicator(modifier = Modifier.size(18.dp), color = accent, strokeWidth = 2.dp)
                        } else {
                            Icon(Icons.Default.Search, null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.width(4.dp))
                            Text("Scan", fontSize = 13.sp, fontWeight = FontWeight.Bold)
                        }
                    }
                }

                if (connectError) {
                    Text(
                        "Unable to reach broadcaster. Check Wi-Fi subnet or enter manual IP.",
                        color = DS.CrimsonRedline,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Medium
                    )
                }

                OutlinedTextField(
                    value = e2eeKey,
                    onValueChange = onKeyChange,
                    placeholder = { Text("E2EE Key (Optional, 64-char Hex)", color = DS.TextMuted, fontSize = 12.sp) },
                    leadingIcon = { Icon(Icons.Default.Lock, null, tint = DS.TextMuted, modifier = Modifier.size(16.dp)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(12.dp),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = DS.BorderFocus,
                        unfocusedBorderColor = DS.Border,
                        focusedTextColor = DS.TextPure,
                        unfocusedTextColor = DS.TextPrimary,
                        focusedContainerColor = DS.MilledWell,
                        unfocusedContainerColor = DS.MilledWell
                    )
                )
            }
        }

        // ── 3. Master Volume & Gain Card ────────────────────────────────────
        Card(
            shape = RoundedCornerShape(20.dp),
            colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
            border = BorderStroke(1.dp, DS.GlassBorder),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        "MASTER OUTPUT GAIN",
                        color = DS.TextMuted,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Bold,
                        letterSpacing = 1.sp
                    )

                    val dbStr = if (isMuted || masterVolume <= 0.001f) "-∞ dB (Muted)" else String.format(java.util.Locale.US, "%.1f dB", 20f * log10(masterVolume))
                    Text(
                        "${(masterVolume * 100).toInt()}% ($dbStr)",
                        color = if (isMuted) DS.CrimsonRedline else accent,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Monospace
                    )
                }

                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    IconButton(
                        onClick = {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            onToggleMute()
                        },
                        modifier = Modifier
                            .size(42.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(if (isMuted) DS.CrimsonRedline.copy(alpha = 0.25f) else DS.GlassCardElevated)
                            .border(1.dp, if (isMuted) DS.CrimsonRedline else DS.Border, RoundedCornerShape(10.dp))
                    ) {
                        Icon(
                            if (isMuted) Icons.AutoMirrored.Filled.VolumeOff else Icons.AutoMirrored.Filled.VolumeUp,
                            contentDescription = "Mute",
                            tint = if (isMuted) DS.CrimsonRedline else DS.TextPrimary,
                            modifier = Modifier.size(20.dp)
                        )
                    }

                    Slider(
                        value = masterVolume,
                        onValueChange = onVolChange,
                        valueRange = 0f..1.5f,
                        modifier = Modifier.weight(1f),
                        colors = SliderDefaults.colors(
                            thumbColor = if (isMuted) DS.TextMuted else accent,
                            activeTrackColor = if (isMuted) DS.TextMuted else accent,
                            inactiveTrackColor = DS.MilledWell
                        )
                    )
                }
            }
        }

        // ── 4. Main Action Connect Button ───────────────────────────────────
        Button(
            onClick = {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                onToggleConnection()
            },
            modifier = Modifier
                .fillMaxWidth()
                .height(54.dp),
            shape = RoundedCornerShape(16.dp),
            colors = ButtonDefaults.buttonColors(
                containerColor = if (isConnected) DS.CrimsonRedline else accent
            ),
            elevation = ButtonDefaults.buttonElevation(defaultElevation = 6.dp)
        ) {
            Icon(
                if (isConnected) Icons.Default.Stop else Icons.Default.PlayArrow,
                contentDescription = null,
                tint = Color.Black,
                modifier = Modifier.size(22.dp)
            )
            Spacer(Modifier.width(8.dp))
            Text(
                if (isConnected) "STOP RECEIVER ENGINE" else "CONNECT LOSSLESS AUDIO STREAM",
                color = Color.Black,
                fontSize = 13.sp,
                fontWeight = FontWeight.Black,
                letterSpacing = 0.5.sp
            )
        }
    }
}

// ── Tab 1: Studio Equalizer ──────────────────────────────────────────────────
@Composable
fun EqualizerTab(
    accent: Color,
    enabled: Boolean,
    onToggleEnabled: (Boolean) -> Unit,
    spatializerOn: Boolean,
    onToggleSpatializer: (Boolean) -> Unit,
    normalizerOn: Boolean,
    onToggleNormalizer: (Boolean) -> Unit,
    gains: FloatArray,
    selectedPreset: String,
    onSelectPreset: (String, FloatArray) -> Unit,
    onGainChange: (Int, Float) -> Unit
) {
    val haptic = LocalHapticFeedback.current

    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column {
                Text("10-BAND PARAMETRIC DSP", color = DS.TextPure, fontWeight = FontWeight.Black, fontSize = 16.sp, letterSpacing = (-0.3).sp)
                Text("64-Bit Cascaded Biquad Filters", color = DS.TextMuted, fontSize = 11.sp)
            }

            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    if (enabled) "ACTIVE" else "BYPASS",
                    color = if (enabled) accent else DS.TextMuted,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    letterSpacing = 0.5.sp
                )
                Spacer(Modifier.width(8.dp))
                Switch(
                    checked = enabled,
                    onCheckedChange = {
                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        onToggleEnabled(it)
                    },
                    colors = SwitchDefaults.colors(
                        checkedThumbColor = Color.Black,
                        checkedTrackColor = accent,
                        uncheckedThumbColor = DS.TextMuted,
                        uncheckedTrackColor = DS.GlassCardElevated
                    )
                )
            }
        }

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Card(
                shape = RoundedCornerShape(16.dp),
                colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
                border = BorderStroke(1.dp, DS.GlassBorder),
                modifier = Modifier.weight(1f)
            ) {
                Row(
                    Modifier.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Column(Modifier.weight(1f)) {
                        Text("3D Spatializer", color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 12.sp)
                        Text("Binaural HRTF", color = DS.TextMuted, fontSize = 10.sp)
                    }
                    Switch(
                        checked = spatializerOn,
                        onCheckedChange = {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onToggleSpatializer(it)
                        },
                        colors = SwitchDefaults.colors(checkedThumbColor = Color.Black, checkedTrackColor = Color(0xFF818CF8))
                    )
                }
            }

            Card(
                shape = RoundedCornerShape(16.dp),
                colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
                border = BorderStroke(1.dp, DS.GlassBorder),
                modifier = Modifier.weight(1f)
            ) {
                Row(
                    Modifier.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Column(Modifier.weight(1f)) {
                        Text("LUFS Normalizer", color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 12.sp)
                        Text("EBU R128 (-14LUFS)", color = DS.TextMuted, fontSize = 10.sp)
                    }
                    Switch(
                        checked = normalizerOn,
                        onCheckedChange = {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onToggleNormalizer(it)
                        },
                        colors = SwitchDefaults.colors(checkedThumbColor = Color.Black, checkedTrackColor = DS.EmeraldPulse)
                    )
                }
            }
        }

        LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            items(EQ_PRESETS.keys.toList()) { presetName ->
                val isSel = selectedPreset == presetName
                FilterChip(
                    selected = isSel,
                    onClick = {
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        EQ_PRESETS[presetName]?.let { onSelectPreset(presetName, it) }
                    },
                    label = { Text(presetName, fontSize = 12.sp, fontWeight = if (isSel) FontWeight.Bold else FontWeight.Medium) },
                    shape = RoundedCornerShape(10.dp),
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = accent,
                        selectedLabelColor = Color.Black,
                        containerColor = DS.GlassCardElevated,
                        labelColor = DS.TextSecondary
                    ),
                    border = FilterChipDefaults.filterChipBorder(
                        borderColor = if (isSel) accent else DS.Border,
                        enabled = true,
                        selected = isSel
                    )
                )
            }
        }

        Card(
            shape = RoundedCornerShape(20.dp),
            colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
            border = BorderStroke(1.dp, DS.GlassBorder),
            modifier = Modifier
                .fillMaxWidth()
                .height(300.dp)
        ) {
            Box(Modifier.fillMaxSize().padding(10.dp)) {
                Canvas(modifier = Modifier.fillMaxSize()) {
                    val stepX = size.width / (EQ_FREQUENCIES.size - 1)
                    val curvePath = Path()
                    val areaPath = Path()
                    val zeroY = size.height * 0.5f

                    val nodePoints = mutableListOf<Offset>()

                    for (i in 0 until 10) {
                        val gain = gains.getOrElse(i) { 0f }
                        val normY = (1f - (gain + 18f) / 36f) * (size.height - 50f) + 20f
                        val posX = i * stepX
                        nodePoints.add(Offset(posX, normY))

                        if (i == 0) {
                            curvePath.moveTo(posX, normY)
                            areaPath.moveTo(posX, zeroY)
                            areaPath.lineTo(posX, normY)
                        } else {
                            val prevX = (i - 1) * stepX
                            val prevGain = gains.getOrElse(i - 1) { 0f }
                            val prevY = (1f - (prevGain + 18f) / 36f) * (size.height - 50f) + 20f
                            val controlX1 = prevX + stepX * 0.5f
                            val controlX2 = posX - stepX * 0.5f
                            curvePath.cubicTo(controlX1, prevY, controlX2, normY, posX, normY)
                            areaPath.cubicTo(controlX1, prevY, controlX2, normY, posX, normY)
                        }

                        if (i == 9) {
                            areaPath.lineTo(posX, zeroY)
                            areaPath.close()
                        }
                    }

                    drawPath(
                        path = areaPath,
                        brush = Brush.verticalGradient(
                            colors = listOf(accent.copy(alpha = 0.28f), Color.Transparent),
                            startY = 0f,
                            endY = size.height
                        )
                    )

                    drawLine(
                        color = Color(0x28FFFFFF),
                        start = Offset(0f, zeroY),
                        end = Offset(size.width, zeroY),
                        strokeWidth = 1.dp.toPx()
                    )

                    drawPath(
                        path = curvePath,
                        color = if (enabled) accent else DS.TextMuted,
                        style = Stroke(width = 2.5.dp.toPx(), cap = StrokeCap.Round)
                    )

                    if (enabled) {
                        for (pt in nodePoints) {
                            drawCircle(color = accent, radius = 3.5.dp.toPx(), center = pt)
                            drawCircle(color = Color.White, radius = 1.5.dp.toPx(), center = pt)
                        }
                    }
                }

                Row(
                    Modifier.fillMaxSize(),
                    horizontalArrangement = Arrangement.SpaceEvenly
                ) {
                    EQ_FREQUENCIES.forEachIndexed { idx, freq ->
                        val gain = gains.getOrElse(idx) { 0f }
                        VerticalEqFader(
                            gain = gain,
                            onGainChange = { onGainChange(idx, it) },
                            freqLabel = freq,
                            enabled = enabled,
                            accent = accent,
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
            }
        }
    }
}

// ── Dedicated Touch-Optimized Vertical Fader ─────────────────────────────────
@Composable
fun VerticalEqFader(
    gain: Float,
    onGainChange: (Float) -> Unit,
    freqLabel: String,
    enabled: Boolean,
    accent: Color,
    modifier: Modifier = Modifier
) {
    val haptic = LocalHapticFeedback.current

    BoxWithConstraints(
        modifier = modifier.fillMaxHeight(),
        contentAlignment = Alignment.Center
    ) {
        val totalHeight = maxHeight
        val density = androidx.compose.ui.platform.LocalDensity.current

        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.SpaceBetween,
            modifier = Modifier.fillMaxHeight()
        ) {
            Text(
                text = String.format(java.util.Locale.US, "%+.0f", gain),
                color = if (gain != 0f && enabled) accent else DS.TextMuted,
                fontSize = 9.sp,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold
            )

            Box(
                Modifier
                    .weight(1f)
                    .width(28.dp)
                    .pointerInput(enabled) {
                        if (!enabled) return@pointerInput
                        detectVerticalDragGestures { change, dragAmount ->
                            change.consume()
                            val heightPx = with(density) { totalHeight.toPx() * 0.65f }
                            val deltaGain = -(dragAmount / heightPx) * 36f
                            val newGain = (gain + deltaGain).coerceIn(-18f, 18f)
                            val finalGain = if (newGain in -0.8f..0.8f) 0f else newGain
                            onGainChange(finalGain)
                        }
                    }
                    .pointerInput(enabled) {
                        if (!enabled) return@pointerInput
                        detectTapGestures(
                            onDoubleTap = {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                onGainChange(0f)
                            }
                        )
                    },
                contentAlignment = Alignment.Center
            ) {
                Box(
                    Modifier
                        .width(4.dp)
                        .fillMaxHeight(0.85f)
                        .clip(RoundedCornerShape(2.dp))
                        .background(DS.MilledWell)
                )

                val normPos = (1f - (gain + 18f) / 36f).coerceIn(0f, 1f)
                Box(
                    Modifier
                        .fillMaxHeight(0.85f)
                        .align(Alignment.Center)
                ) {
                    Box(
                        Modifier
                            .align(
                                BiasAlignment(
                                    horizontalBias = 0f,
                                    verticalBias = normPos * 2f - 1f
                                )
                            )
                            .size(width = 22.dp, height = 12.dp)
                            .clip(RoundedCornerShape(4.dp))
                            .background(if (enabled) (if (gain != 0f) accent else DS.TextPure) else DS.TextMuted)
                            .shadow(4.dp, RoundedCornerShape(4.dp))
                    )
                }
            }

            Text(
                text = freqLabel,
                color = DS.TextSecondary,
                fontSize = 9.sp,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                overflow = TextOverflow.Clip
            )
        }
    }
}

// ── Tab 2: Telemetry & Diagnostics ──────────────────────────────────────────
@Composable
fun TelemetryTab(
    isConnected: Boolean,
    connState: Int,
    isDsdActive: Boolean,
    stats: FloatArray,
    accentColor: Color,
    audioEngine: AudioEngine,
    ipAddress: String,
    onSelectIp: (String) -> Unit
) {
    val jitter = stats.getOrElse(0) { 0f }
    val packets = stats.getOrElse(1) { 0f }
    val drops = stats.getOrElse(2) { 0f }
    val latencyMs = stats.getOrElse(3) { 0f }

    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("REAL-TIME HARDWARE TELEMETRY", color = DS.TextMuted, fontSize = 10.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.sp)

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MetricTile("EST. LATENCY", String.format(java.util.Locale.US, "%.1f ms", latencyMs), accentColor, Modifier.weight(1f))
            MetricTile("BUFFER DEPTH", String.format(java.util.Locale.US, "%.0f fr", jitter), accentColor, Modifier.weight(1f))
        }

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MetricTile("PACKETS RX", String.format(java.util.Locale.US, "%,.0f", packets), DS.EmeraldPulse, Modifier.weight(1f))
            MetricTile("DROPPED FRAMES", String.format(java.util.Locale.US, "%,.0f", drops), if (drops > 0) DS.CrimsonRedline else DS.TextSecondary, Modifier.weight(1f))
        }

        Card(
            shape = RoundedCornerShape(20.dp),
            colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
            border = BorderStroke(1.dp, DS.GlassBorder),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Native Core Pipeline", color = DS.TextPure, fontWeight = FontWeight.Bold, fontSize = 14.sp)
                HorizontalDivider(color = DS.Divider, thickness = 1.dp)
                DiagnosticRow("Audio HAL API", "Android Oboe / AAudio (Exclusive MMAP)")
                DiagnosticRow("Channel Topology", "Discrete Bit-Perfect Stereo (L / R)")
                val bitDepth = if (isConnected) "${audioEngine.getStreamBitDepth()}-Bit Float (Lossless)" else "Auto-Negotiating"
                val sampleRate = if (isConnected) "${audioEngine.getStreamSampleRate()} Hz Studio Clock" else "48,000 Hz Default"
                DiagnosticRow("Bit-Depth Engine", bitDepth)
                DiagnosticRow("Hardware Rate", sampleRate)
                DiagnosticRow("DSD Native Engine", if (isDsdActive) "Active (DoP 1-Bit Bit-Perfect)" else "Standard PCM / Float")
                DiagnosticRow("Connection Status", when (connState) {
                    3 -> "Streaming UDP Audio"
                    2 -> "Listening for Carrier"
                    1 -> "Initializing Core"
                    else -> "Offline / Standby"
                })
            }
        }

        Text("FAST PRESET ENDPOINTS", color = DS.TextMuted, fontSize = 10.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.sp)
        val presetSources = listOf(
            Triple("Localhost (Loopback)", "127.0.0.1", "Direct local process testing"),
            Triple("USB Tethering (RNDIS)", "192.168.42.129", "Ultra-low latency wired link (<1ms)"),
            Triple("Wi-Fi Hotspot Host", "192.168.137.1", "Direct peer-to-peer mobile hotspot"),
            Triple("LAN Broadcaster Node", "192.168.1.50", "Home Wi-Fi router network endpoint")
        )

        presetSources.forEach { (name, ip, desc) ->
            Card(
                onClick = { onSelectIp(ip) },
                shape = RoundedCornerShape(14.dp),
                colors = CardDefaults.cardColors(containerColor = if (ip == ipAddress) DS.GlassCardElevated else DS.GlassCard),
                border = if (ip == ipAddress) BorderStroke(1.dp, accentColor) else BorderStroke(1.dp, DS.Border),
                modifier = Modifier.fillMaxWidth()
            ) {
                Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.Share, null, tint = if (ip == ipAddress) accentColor else DS.TextMuted, modifier = Modifier.size(20.dp))
                    Spacer(Modifier.width(12.dp))
                    Column(Modifier.weight(1f)) {
                        Text(name, color = DS.TextPrimary, fontWeight = FontWeight.Bold, fontSize = 13.sp)
                        Text("$ip — $desc", color = DS.TextMuted, fontSize = 11.sp)
                    }
                    Icon(Icons.AutoMirrored.Filled.ArrowForward, null, tint = DS.TextMuted, modifier = Modifier.size(16.dp))
                }
            }
        }
    }
}

@Composable
fun MetricTile(title: String, value: String, valueColor: Color, modifier: Modifier = Modifier) {
    Card(
        shape = RoundedCornerShape(16.dp),
        colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
        border = BorderStroke(1.dp, DS.GlassBorder),
        modifier = modifier
    ) {
        Column(Modifier.padding(14.dp)) {
            Text(title, color = DS.TextMuted, fontSize = 9.sp, fontWeight = FontWeight.Bold, letterSpacing = 0.5.sp)
            Spacer(Modifier.height(4.dp))
            Text(value, color = valueColor, fontSize = 17.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace)
        }
    }
}

@Composable
fun DiagnosticRow(label: String, value: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 2.dp), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, color = DS.TextMuted, fontSize = 12.sp)
        Text(value, color = DS.TextPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
    }
}

// ── Tab 3: System & Logs ────────────────────────────────────────────────────
@Composable
fun SystemTab(
    accent: Color,
    jitterFrames: Int,
    onJitterChanged: (Int) -> Unit,
    logLines: MutableList<String>
) {
    val listState = androidx.compose.foundation.lazy.rememberLazyListState()
    val clipboardManager = LocalClipboardManager.current
    var selectedFilter by remember { mutableStateOf("All") }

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

    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Card(
            shape = RoundedCornerShape(18.dp),
            colors = CardDefaults.cardColors(containerColor = DS.GlassCard),
            border = BorderStroke(1.dp, DS.GlassBorder),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text("Jitter Buffer Target", color = DS.TextPure, fontWeight = FontWeight.Bold, fontSize = 13.sp)
                    Text(
                        "$jitterFrames fr (${String.format(java.util.Locale.US, "%.1f ms", jitterFrames / 48.0)})",
                        color = accent,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp
                    )
                }

                Slider(
                    value = jitterFrames.toFloat(),
                    onValueChange = { onJitterChanged(it.toInt()) },
                    valueRange = 10f..1200f,
                    colors = SliderDefaults.colors(thumbColor = accent, activeTrackColor = accent, inactiveTrackColor = DS.MilledWell)
                )
            }
        }

        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                listOf("All", "Info", "Warn", "Error").forEach { filter ->
                    val selected = selectedFilter == filter
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(8.dp))
                            .background(if (selected) accent.copy(alpha = 0.2f) else DS.GlassCardElevated)
                            .border(1.dp, if (selected) accent else DS.Border, RoundedCornerShape(8.dp))
                            .clickable { selectedFilter = filter }
                            .padding(horizontal = 10.dp, vertical = 4.dp)
                    ) {
                        Text(filter, fontSize = 11.sp, color = if (selected) accent else DS.TextSecondary, fontWeight = FontWeight.SemiBold)
                    }
                }
            }

            Row {
                TextButton(onClick = { logLines.clear() }, contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp)) {
                    Text("Clear", fontSize = 11.sp, color = DS.TextMuted)
                }
                TextButton(
                    onClick = { clipboardManager.setText(AnnotatedString(logLines.joinToString("\n"))) },
                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp)
                ) {
                    Icon(Icons.Default.ContentCopy, "Copy", modifier = Modifier.size(13.dp), tint = accent)
                    Spacer(Modifier.width(3.dp))
                    Text("Copy", fontSize = 11.sp, color = accent)
                }
            }
        }

        Card(
            shape = RoundedCornerShape(16.dp),
            colors = CardDefaults.cardColors(containerColor = DS.MilledWell),
            border = BorderStroke(1.dp, DS.Border),
            modifier = Modifier.weight(1f).fillMaxWidth()
        ) {
            if (filteredLogs.isEmpty()) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    Text(
                        if (logLines.isEmpty()) "Waiting for system telemetry...\nDSP pipeline events will stream here." else "No logs match '$selectedFilter'.",
                        color = DS.TextMuted,
                        fontSize = 12.sp,
                        textAlign = TextAlign.Center
                    )
                }
            } else {
                androidx.compose.foundation.lazy.LazyColumn(
                    state = listState,
                    modifier = Modifier.fillMaxSize().padding(8.dp)
                ) {
                    items(filteredLogs) { line ->
                        val isError = line.contains(" E/") || line.contains(" E ") || line.contains("FATAL")
                        val isWarn = line.contains(" W/") || line.contains(" W ")
                        val color = when {
                            isError -> DS.CrimsonRedline
                            isWarn -> DS.AmberWarmth
                            line.contains(" I/") -> DS.TextPrimary
                            else -> DS.TextMuted
                        }

                        Text(
                            text = line,
                            color = color,
                            fontSize = 10.sp,
                            fontFamily = FontFamily.Monospace,
                            lineHeight = 13.sp,
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(if (isError) DS.CrimsonRedline.copy(alpha = 0.08f) else Color.Transparent)
                                .padding(horizontal = 4.dp, vertical = 1.dp)
                        )
                    }
                }
            }
        }
    }
}

// ── Hypnotic Fullscreen Living Canvas ─────────────────────────────────────────
@Composable
fun FullscreenVisualizer(
    accent: Color,
    visualizerData: Float,
    fftSpectrum: FloatArray,
    mode: String,
    activeTheme: StudioTheme,
    onClose: () -> Unit
) {
    val infiniteTransition = rememberInfiniteTransition(label = "hypnotic_fullscreen")
    val rot by infiniteTransition.animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(tween(25000, easing = LinearEasing), RepeatMode.Restart),
        label = "fs_rot"
    )

    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black)
            .clickable { onClose() },
        contentAlignment = Alignment.Center
    ) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val center = Offset(size.width * 0.5f, size.height * 0.5f)
            val baseRadius = size.height * 0.22f + (visualizerData * 120f)
            val rayCount = 64
            val radStep = (2f * Math.PI.toFloat()) / rayCount

            // Stardust Aurora bloom
            drawCircle(
                brush = Brush.radialGradient(
                    listOf(accent.copy(alpha = 0.5f), activeTheme.secondary.copy(alpha = 0.2f), Color.Transparent),
                    center = center,
                    radius = baseRadius * 2.2f
                )
            )

            // 64-Ray Starburst Arc Ring
            for (i in 0 until rayCount) {
                val angle = i * radStep + (rot * Math.PI.toFloat() / 180f)
                val amp = (fftSpectrum.getOrElse(i % 28) { 0.05f }).coerceIn(0.02f, 1f)
                val rayLen = baseRadius + (amp * size.height * 0.35f)

                val startX = center.x + cos(angle) * (baseRadius * 0.6f)
                val startY = center.y + sin(angle) * (baseRadius * 0.6f)
                val endX = center.x + cos(angle) * rayLen
                val endY = center.y + sin(angle) * rayLen

                val color = if (i % 3 == 0) accent else if (i % 3 == 1) activeTheme.secondary else Color(0xFFFF007F)

                drawLine(
                    color = color.copy(alpha = (0.25f + amp * 0.75f)),
                    start = Offset(startX, startY),
                    end = Offset(endX, endY),
                    strokeWidth = 3.dp.toPx(),
                    cap = StrokeCap.Round
                )
            }

            drawCircle(
                color = accent,
                radius = baseRadius * 0.6f,
                center = center,
                style = Stroke(width = 2.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(16f, 12f), rot))
            )
        }

        val sizeAnim by animateFloatAsState(
            targetValue = 110f + (visualizerData * 320f),
            animationSpec = spring(dampingRatio = Spring.DampingRatioMediumBouncy)
        )
        Box(
            Modifier
                .size(sizeAnim.dp)
                .clip(CircleShape)
                .background(accent.copy(alpha = 0.25f))
                .border(1.5.dp, accent, CircleShape)
        )

        Text(
            "TAP ANYWHERE TO RETURN",
            color = Color.White.copy(alpha = 0.45f),
            modifier = Modifier.align(Alignment.BottomCenter).padding(36.dp),
            fontSize = 12.sp,
            fontWeight = FontWeight.Black,
            letterSpacing = 1.2.sp
        )
    }
}
