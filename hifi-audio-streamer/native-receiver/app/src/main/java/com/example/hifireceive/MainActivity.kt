package com.example.hifireceive

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.core.content.ContextCompat
import com.example.hifireceive.ui.AudifyApp
import com.example.hifireceive.ui.components.ConnectDialog
import com.example.hifireceive.ui.theme.AudifyTheme
import com.example.hifireceive.ui.theme.Background
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlin.time.Duration.Companion.milliseconds

class MainActivity : ComponentActivity() {

    private val audioEngine = AudioEngine()
    private var engineHandle by mutableLongStateOf(0L)
    private var sttManager: LiveSpeechToTextManager? = null

    /**
     * Where the session PIN is remembered between launches.
     *
     * The receiver needs a PIN to be relayed any unicast audio at all: the
     * server refuses to register a listener that cannot name a live room, so
     * without one this app hears only the multicast group — which most consumer
     * access points drop.
     */
    private fun storedPin(): String =
        getSharedPreferences("hifi_receive", MODE_PRIVATE).getString("session_pin", "").orEmpty()

    private fun storePin(pin: String) {
        getSharedPreferences("hifi_receive", MODE_PRIVATE)
            .edit()
            .putString("session_pin", pin)
            .apply()
    }

    /**
     * Where the room key is remembered between launches.
     *
     * Alongside the PIN because it is the same class of secret with the same
     * lifetime: the broadcaster shows both, and a receiver that has one and not
     * the other cannot play the stream. Since `FORMAT_FLAG_ENCRYPTED` a receiver
     * without the key drops every sealed packet rather than decoding ciphertext
     * into full-scale noise, so "no key" is silence, not distortion — which is why
     * it has to be asked for rather than inferred.
     */
    private fun storedRoomKey(): String =
        getSharedPreferences("hifi_receive", MODE_PRIVATE).getString("room_key", "").orEmpty()

    private fun storeRoomKey(key: String) {
        getSharedPreferences("hifi_receive", MODE_PRIVATE)
            .edit()
            .putString("room_key", key)
            .apply()
    }

    companion object {
        /**
         * Pull a 64-hex-character room key out of whatever the user pasted.
         *
         * The browser receiver takes its key from the `#key=` fragment of its own
         * URL, so that link — or the fragment, or the bare hex — is what people
         * have to hand. All three are accepted, and anything else returns "" so the
         * caller can say so instead of installing a key that will never open a
         * packet.
         */
        fun normalizeRoomKey(raw: String): String {
            var s = raw.trim()
            val marker = s.indexOf("key=")
            if (marker >= 0) s = s.substring(marker + 4)
            s = s.substringBefore('&').substringBefore('#').trim().lowercase()
            return if (s.length == 64 && s.all { it in '0'..'9' || it in 'a'..'f' }) s else ""
        }
    }

    private val requestPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { permissions ->
        // Permissions handled
    }

    /**
     * C4/U3: the microphone, asked for only if the user turns on transcription.
     *
     * `RECORD_AUDIO` used to be requested at launch, alongside notifications, by a
     * *playback* app. A receiver that opens with a microphone prompt is one a
     * meaningful fraction of users deny and a fraction of those uninstall, and it is a
     * store-review liability besides — the permission exists for one optional caption
     * feature that most listeners never enable. Now the prompt is the second half of
     * the user's own decision to enable it, which is the only context in which it
     * makes sense.
     *
     * [onMicPermissionResult] is set by the toggle immediately before launching, so the
     * grant resumes the action the user asked for rather than silently doing nothing.
     */
    private var onMicPermissionResult: ((Boolean) -> Unit)? = null

    private val requestMicLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        onMicPermissionResult?.invoke(granted)
        onMicPermissionResult = null
    }

    private fun hasMicPermission(): Boolean =
        ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // Notifications only. The foreground service cannot post its ongoing
        // notification without this on API 33+, and that notification is how a
        // background stream is visible and stoppable at all — so it is asked for up
        // front. The microphone is not: see [requestMicLauncher].
        val startupPerms = buildList {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                ContextCompat.checkSelfPermission(this@MainActivity, Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED
            ) {
                add(Manifest.permission.POST_NOTIFICATIONS)
            }
            if (Build.VERSION.SDK_INT >= 37 &&
                ContextCompat.checkSelfPermission(this@MainActivity, Manifest.permission.ACCESS_LOCAL_NETWORK)
                != PackageManager.PERMISSION_GRANTED
            ) {
                add(Manifest.permission.ACCESS_LOCAL_NETWORK)
            }
        }
        if (startupPerms.isNotEmpty()) {
            requestPermissionLauncher.launch(startupPerms.toTypedArray())
        }

        // C4/U3: no wake lock here.
        //
        // This activity used to hold a second `PARTIAL_WAKE_LOCK` alongside the one
        // `AudioService` holds, and both were acquired with a 10-minute timeout — so
        // playback died partway through an album, with the swallowed exception around
        // the acquire making a failure to take it invisible. The lock belongs to the
        // foreground service, which owns the session and releases it in `onDestroy`;
        // an activity that can be backgrounded at any moment is the wrong owner for a
        // lock that has to outlive being backgrounded.

        setContent {
            AudifyTheme {
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = Background,
                ) {
                    val scope = rememberCoroutineScope()

                    // C4/U3: three strings, because there were three writers.
                    //
                    // `liveLyrics` was status message, error message and speech
                    // transcript at once, and the transcript callback fires on every
                    // recognised word — so "Failed to connect to 192.168.1.4" lasted
                    // until the microphone heard anything, and the error the user needed
                    // was replaced by a caption. Separated by writer:
                    //   statusText     — what the app is doing. Only the app writes it.
                    //   connectFailure — why the last attempt failed, typed, with a
                    //                    remedy. Cleared on the next attempt, and shown
                    //                    on its own banner rather than borrowing a line
                    //                    the idle screen only renders while transcribing.
                    //   transcriptText — speech-to-text output. Only the STT callback
                    //                    writes it.
                    var statusText by remember { mutableStateOf("Ready to Stream") }
                    var connectFailure by remember { mutableStateOf<ConnectFailure?>(null) }
                    var transcriptText by remember { mutableStateOf("") }
                    var isTranscribing by remember { mutableStateOf(false) }

                    // Initialize Speech-to-Text Manager
                    DisposableEffect(Unit) {
                        sttManager = LiveSpeechToTextManager(this@MainActivity) { text, _ ->
                            transcriptText = text
                        }
                        onDispose {
                            sttManager?.destroy()
                            sttManager = null
                        }
                    }
                    
                    var connState by remember { mutableIntStateOf(0) }
                    var visualizerData by remember { mutableFloatStateOf(0f) }
                    val fftSpectrum = remember { FloatArray(28) }
                    val launchMode = intent.getStringExtra("TARGET_MODE")?.trim()
                    val launchIp = intent.getStringExtra("TARGET_IP")?.trim().orEmpty()
                    val isUsbSession = launchMode == "ULTRA_USB" || launchIp.contains("127.0.0.1") || launchIp.startsWith("192.168.42.")
                    var activeMode by remember { mutableStateOf(if (isUsbSession) AudioMode.ULTRA_USB else AudioMode.SMART) }
                    var customBufferMs by remember { mutableIntStateOf(if (isUsbSession) 3 else 12) }

                    // The PIN comes from the launcher intent when the desktop app
                    // starts this activity over adb, and is otherwise whatever the
                    // user last entered.
                    var sessionPin by remember {
                        mutableStateOf(
                            intent.getStringExtra("TARGET_PIN")?.trim().takeUnless { it.isNullOrBlank() }
                                ?: storedPin()
                        )
                    }
                    var pinPromptVisible by remember { mutableStateOf(false) }

                    // C4/U3: the address, which the UI previously had no way to carry.
                    // Intent extra first (the desktop launcher still works), then the
                    // last address that answered, then blank — meaning auto-discover.
                    var manualIp by remember {
                        mutableStateOf(
                            intent.getStringExtra("TARGET_IP")?.trim()
                                .takeUnless { it.isNullOrBlank() }
                                ?: NetworkDiscovery.getLastSavedIp(this@MainActivity)
                        )
                    }

                    // The room key travels the same two ways as the PIN: an intent
                    // extra from the desktop launcher, or whatever was last entered.
                    var roomKey by remember {
                        mutableStateOf(
                            normalizeRoomKey(intent.getStringExtra("TARGET_KEY").orEmpty())
                                .ifBlank { storedRoomKey() }
                        )
                    }
                    var keyPromptVisible by remember { mutableStateOf(false) }
                    var keyDraft by remember { mutableStateOf("") }
                    var keyError by remember { mutableStateOf(false) }
                    // The drop counter below is monotonic, so without a latch a
                    // cancelled dialog would reappear on the next poll tick, 33 ms
                    // later, forever. Reset per engine session.
                    var keyAlreadyRequested by remember { mutableStateOf(false) }

                    // One place that installs the key, so the connect path and the
                    // prompt cannot disagree about what "applied" means.
                    val applyRoomKey: (Long, String) -> Boolean = { h, key ->
                        if (h == 0L) {
                            false
                        } else if (key.isBlank()) {
                            // Explicitly clear, rather than leaving a previous room's
                            // key installed: with a key set, *cleartext* is what gets
                            // dropped, so a stale key silences an unencrypted stream.
                            audioEngine.setEncryptionKey(h, "")
                        } else {
                            audioEngine.setEncryptionKey(h, key).also { ok ->
                                statusText = if (ok) "Encrypted stream unlocked" else "Invalid room key"
                                if (!ok) connectFailure = ConnectFailure.RoomKeyMissing
                            }
                        }
                    }

                    // One connect routine for every entry point, so the PIN and the
                    // address can never be threaded through one of them and not the
                    // other.
                    //
                    // C4/U3: `ip` is what the user typed, or "" for auto-discover. Each
                    // failure below is a *different* one with a different remedy; the
                    // single "Failed to connect to $ip" this replaces was the same
                    // sentence for four unrelated causes, three of which are not the
                    // address.
                    val connect: (String, String) -> Unit = { pin, ip ->
                        connectFailure = null
                        statusText = if (ip.isBlank()) "Searching for broadcaster…" else "Connecting to $ip…"
                        scope.launch(kotlinx.coroutines.Dispatchers.IO) {
                            val resolved =
                                NetworkDiscovery.discoverBroadcaster(this@MainActivity, audioEngine, ip)
                            kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Main) {
                                if (resolved.isBlank()) {
                                    // Discovery found nothing *and* no address was
                                    // supplied. Distinct from an address that did not
                                    // answer: here the remedy is to supply one.
                                    statusText = "Ready to Stream"
                                    connectFailure = if (ip.isBlank()) {
                                        ConnectFailure.NoBroadcasterFound
                                    } else {
                                        ConnectFailure.Unreachable(ip)
                                    }
                                    return@withContext
                                }
                                val h = audioEngine.startEngine(this@MainActivity, resolved, pin)
                                if (h != 0L) {
                                    engineHandle = h
                                    // Before the mode is set and before the service
                                    // starts: packets can arrive the moment the engine
                                    // is up, and any that land without the cipher
                                    // installed are dropped for good.
                                    applyRoomKey(h, roomKey)
                                    audioEngine.setAudioMode(h, activeMode)
                                    startForegroundService(Intent(this@MainActivity, AudioService::class.java).apply {
                                        putExtra("IP_ADDRESS", resolved)
                                        putExtra("SESSION_PIN", pin)
                                    })
                                    // The session wake lock is the service's, taken
                                    // untimed for the life of the session. This activity
                                    // no longer holds a second one on a 10-minute fuse.
                                    NetworkDiscovery.saveLastIp(this@MainActivity, resolved)
                                    manualIp = resolved
                                    statusText = "Lossless Hi-Fi Streaming"
                                } else {
                                    // Discovery answered, so the network is fine and the
                                    // audio device is not. Sending the user to check
                                    // their router here would be the wrong advice.
                                    statusText = "Ready to Stream"
                                    connectFailure = ConnectFailure.EngineStartFailed(resolved)
                                }
                            }
                        }
                    }

                    if (pinPromptVisible) {
                        ConnectDialog(
                            initialPin = sessionPin,
                            initialIp = manualIp,
                            onDismiss = { pinPromptVisible = false },
                            onConnect = { pin, ip ->
                                sessionPin = pin
                                storePin(pin)
                                manualIp = ip
                                pinPromptVisible = false
                                connect(pin, ip)
                            },
                        )
                    }

                    if (keyPromptVisible) {
                        AlertDialog(
                            onDismissRequest = { keyPromptVisible = false },
                            title = { Text("Room Key Required") },
                            text = {
                                Column {
                                    Text(
                                        "This stream is encrypted. Paste the receiver link or " +
                                            "the 64-character key from the broadcaster."
                                    )
                                    OutlinedTextField(
                                        value = keyDraft,
                                        onValueChange = { keyDraft = it; keyError = false },
                                        singleLine = true,
                                        isError = keyError,
                                        label = { Text(if (keyError) "Not a valid key" else "Room key") }
                                    )
                                }
                            },
                            confirmButton = {
                                TextButton(
                                    enabled = keyDraft.isNotBlank(),
                                    onClick = {
                                        val normalized = normalizeRoomKey(keyDraft)
                                        if (normalized.isEmpty()) {
                                            // Keep the dialog open and say so, rather than
                                            // accepting a key that would silently drop
                                            // every packet of the stream.
                                            keyError = true
                                        } else if (applyRoomKey(engineHandle, normalized)) {
                                            roomKey = normalized
                                            storeRoomKey(normalized)
                                            keyPromptVisible = false
                                        } else {
                                            keyError = true
                                        }
                                    }
                                ) { Text("Unlock") }
                            },
                            dismissButton = {
                                TextButton(onClick = { keyPromptVisible = false }) { Text("Cancel") }
                            }
                        )
                    }

                    // Auto-connect if TARGET_IP is provided via intent
                    LaunchedEffect(Unit) {
                        val intentIp = intent.getStringExtra("TARGET_IP") ?: ""
                        if (intentIp.isNotBlank() && engineHandle == 0L) {
                            if (sessionPin.isNotBlank()) {
                                connect(sessionPin, intentIp)
                            } else {
                                pinPromptVisible = true
                            }
                        }
                    }

                    // S1-1: arm the latency trace from the launch intent and push the
                    // report to logcat, so a measurement run is scriptable over adb.
                    //
                    // There is no UI for this on purpose. The trace exists to produce a
                    // number for LATENCY_BASELINE.md, and a button would mean a human
                    // taps it at an unrecorded moment; an intent extra means the whole
                    // run — connect, arm, stream, read — is one adb invocation that can
                    // be repeated after every phase and compared against the last.
                    //
                    // Keyed on `engineHandle` rather than `Unit` because the stamp sites
                    // in the Oboe callback do not exist until the engine is up, so arming
                    // before that would just clear an empty ring.
                    LaunchedEffect(engineHandle) {
                        if (!intent.getBooleanExtra("TRACE_LATENCY", false)) return@LaunchedEffect
                        if (engineHandle == 0L) return@LaunchedEffect
                        audioEngine.setLatencyTraceEnabled(true)
                        android.util.Log.i("HIFI_TRACE", "latency trace armed")
                        while (isActive && engineHandle != 0L) {
                            // 1 s, not 5: the global trace ring is 1024 slots, and at
                            // 375 packets/s (128-frame Float32) that is 2.7 s of
                            // headroom. Draining every 5 s overwrote records before they
                            // were folded in, and the aggregator reported the holes as
                            // "missing from the sequence" — i.e. as packet loss that
                            // never happened. A poll well inside the ring's span is what
                            // keeps the loss count meaning loss.
                            kotlinx.coroutines.delay(1_000)
                            // Cumulative, so each dump supersedes the last rather than
                            // describing a 5 s window: a p99 over the packets since the
                            // previous line would be noise.
                            val table = audioEngine.getLatencyReportTable() ?: continue
                            android.util.Log.i("HIFI_TRACE", "\n$table")
                        }
                    }

                    // 30 FPS Polling Loop for Visualizer & Stats
                    var currentSampleRate by remember { mutableIntStateOf(0) }
                    LaunchedEffect(engineHandle) {
                        currentSampleRate = 0
                        keyAlreadyRequested = false
                        this@MainActivity.repeatOnLifecycle(Lifecycle.State.STARTED) {
                            while (isActive && engineHandle != 0L) {
                                connState = audioEngine.getConnectionState(engineHandle)
                                audioEngine.getFftSpectrumData(engineHandle, fftSpectrum)
                                visualizerData = audioEngine.getVisualizerData(engineHandle)

                                val newRate = audioEngine.getStreamSampleRate()
                                if (newRate > 0 && newRate != currentSampleRate) {
                                    currentSampleRate = newRate
                                    audioEngine.rebuildAudioStream(newRate)
                                }

                                // Sealed packets arriving with no key installed: the stream
                                // is up and every packet of it is being discarded, which is
                                // audibly identical to no stream at all. Ask for the key
                                // once rather than leaving a connected engine silent.
                                if (!keyPromptVisible && !keyAlreadyRequested &&
                                    audioEngine.getSealedWithoutKeyCount(engineHandle) > 0
                                ) {
                                    keyDraft = ""
                                    keyError = false
                                    keyAlreadyRequested = true
                                    keyPromptVisible = true
                                    statusText = "Encrypted stream — room key needed"
                                    connectFailure = ConnectFailure.RoomKeyMissing
                                }

                                delay(33.milliseconds)
                            }
                        }
                    }

                    // C3/U2: stream health, at 1 Hz and deliberately *not* folded into
                    // the loop above. `StreamHealth::snapshot` swaps its own
                    // previous-sample state to difference the loss counter, so the
                    // interval between calls *is* the measurement window: at 33 ms the
                    // rate would be one packet's worth of loss over a thirtieth of a
                    // second — noise with three significant figures. One second also
                    // keeps the digits readable, which a 30 Hz strip would not be.
                    var streamHealth by remember { mutableStateOf<StreamHealth?>(null) }
                    LaunchedEffect(engineHandle) {
                        streamHealth = null
                        var tick = 0
                        while (isActive && engineHandle != 0L) {
                            val h = audioEngine.getStreamHealth()
                            streamHealth = h
                            if (h != null && h.packets > 0) {
                                if (connectFailure is ConnectFailure.NoAudioAfterConnect) {
                                    connectFailure = null
                                }
                                if (tick % 5 == 0) {
                                    android.util.Log.i(
                                        "HiFiHealth",
                                        "fmt=${h.format} sr=${h.sampleRate} buf=${String.format("%.1f", h.bufferedMs)}/${String.format("%.0f", h.targetMs)}ms " +
                                            "outLat=${String.format("%.1f", h.outputLatencyMs)}ms " +
                                            "syncErr=${h.syncErrorUs}us grpDelay=${h.groupDelayMs}ms " +
                                            "drift=${h.driftPpm}ppm lost=${h.lostPackets} gaps=${h.gapSkips} " +
                                            "dwell=${String.format("%.1f", h.maxDwellMs)}ms ur=${h.underruns} " +
                                            "loss=${h.lossPerSec?.let { String.format("%.2f", it) } ?: "null"}/s pkts=${h.packets}"
                                    )
                                }
                            }
                            tick++
                            delay(1_000.milliseconds)
                        }
                    }

                    // C4/U3: the failure the app could not previously report at all —
                    // an engine that connected and never received anything.
                    //
                    // Almost always a stale or mistyped PIN: the server relays unicast
                    // audio only to listeners registered against a live room, so a
                    // receiver with the wrong PIN sits on the multicast group alone,
                    // which most access points filter. That state was indistinguishable
                    // from a working stream in the old UI, which reported "Lossless
                    // Hi-Fi Streaming" over silence indefinitely.
                    //
                    // Eight seconds because M6's cold-start window is measured in
                    // seconds — the radio leaving idle plus discovery plus the first
                    // pre-buffer fill — and a watchdog that fires inside that window
                    // would accuse the PIN of a fault the network was about to clear.
                    // Suppressed when packets *are* arriving but sealed with no key,
                    // since that has its own prompt and its own remedy.
                    LaunchedEffect(engineHandle) {
                        if (engineHandle == 0L) return@LaunchedEffect
                        delay(8_000.milliseconds)
                        val h = audioEngine.getStreamHealth()
                        if (engineHandle != 0L && h != null && h.packets == 0L &&
                            audioEngine.getSealedWithoutKeyCount(engineHandle) == 0
                        ) {
                            connectFailure = ConnectFailure.NoAudioAfterConnect(manualIp.ifBlank { "the broadcaster" })
                        }
                    }

                    // C4/U3: one resolution point for the display line, so the three
                    // writers above stay separated all the way to the screen. The
                    // transcript only wins while transcription is on; the error does not
                    // compete for this line at all — it has its own banner.
                    val displayLine = if (isTranscribing && transcriptText.isNotBlank()) {
                        transcriptText
                    } else {
                        statusText
                    }

                    AudifyApp(
                        audioEngine = audioEngine,
                        engineHandle = engineHandle,
                        connState = connState,
                        streamHealth = streamHealth,
                        fftSpectrum = fftSpectrum,
                        visualizerData = visualizerData,
                        liveLyrics = displayLine,
                        connectFailure = connectFailure,
                        onDismissError = { connectFailure = null },
                        onRetryConnect = {
                            connectFailure = null
                            pinPromptVisible = true
                        },
                        isTranscribing = isTranscribing,
                        onToggleTranscription = { enabled ->
                            if (enabled && !hasMicPermission()) {
                                // C4/U3: the microphone is asked for here, at the moment
                                // the user asks for the feature that needs it, and the
                                // toggle only latches on if it is granted.
                                onMicPermissionResult = { granted ->
                                    isTranscribing = granted
                                    if (granted) {
                                        sttManager?.startListening()
                                    } else {
                                        statusText = "Captions need microphone access"
                                    }
                                }
                                requestMicLauncher.launch(Manifest.permission.RECORD_AUDIO)
                            } else {
                                isTranscribing = enabled
                                if (enabled) sttManager?.startListening() else sttManager?.stopListening()
                            }
                        },
                        onClearTranscription = {
                            sttManager?.clearTranscript()
                            transcriptText = ""
                        },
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
                            // The dialog is the entry point even when a PIN is already
                            // stored: it is also where the address is entered, and on a
                            // network where discovery cannot work that field is the only
                            // way to connect at all.
                            connectFailure = null
                            pinPromptVisible = true
                        },
                        onDisconnect = {
                            audioEngine.stopEngine(engineHandle)
                            engineHandle = 0L
                            connState = 0
                            stopService(Intent(this@MainActivity, AudioService::class.java))
                            statusText = "Ready to Stream"
                            connectFailure = null
                        }
                    )
                }
            }
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        sttManager?.destroy()
        sttManager = null
        if (engineHandle != 0L) audioEngine.stopEngine(engineHandle)
        stopService(Intent(this, AudioService::class.java))
    }
}
