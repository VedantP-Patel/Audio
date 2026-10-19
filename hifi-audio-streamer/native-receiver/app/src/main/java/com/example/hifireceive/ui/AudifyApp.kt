package com.example.hifireceive.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.unit.dp
import com.example.hifireceive.AudioEngine
import com.example.hifireceive.AudioMode
import com.example.hifireceive.ui.components.AnimatedBottomNav
import com.example.hifireceive.ui.components.ConnectErrorBanner
import com.example.hifireceive.ui.components.StreamHealthStrip
import com.example.hifireceive.ui.screens.IdleScreen
import com.example.hifireceive.ui.screens.ListeningScreen
import com.example.hifireceive.ui.screens.PlayerScreen
import com.example.hifireceive.ui.screens.ProfileScreen
import com.example.hifireceive.ui.screens.SoundCustomizationScreen
import com.example.hifireceive.ui.theme.AccentSoft
import com.example.hifireceive.ui.theme.Background

enum class AppState { Idle, Listening, Player, Sound, Profile }

@Composable
fun AudifyApp(
    audioEngine: AudioEngine,
    engineHandle: Long,
    connState: Int,
    /**
     * C3/U2: the measured state of the receive path, or null before the first
     * snapshot. Nullable on purpose — "not measured yet" is a state the strip has to
     * be able to show, and a default-constructed zero-filled value would render as a
     * perfectly healthy silent stream.
     */
    streamHealth: com.example.hifireceive.StreamHealth? = null,
    fftSpectrum: FloatArray,
    visualizerData: Float,
    liveLyrics: String,
    /**
     * C4/U3: the last connection failure, typed, or null. Rendered on its own banner
     * because the string this replaces was written into [liveLyrics] — which the idle
     * screen only shows while transcribing, so the app's one error message was invisible
     * in the state it was produced in.
     */
    connectFailure: com.example.hifireceive.ConnectFailure? = null,
    onDismissError: () -> Unit = {},
    onRetryConnect: (() -> Unit)? = null,
    isTranscribing: Boolean = false,
    onToggleTranscription: (Boolean) -> Unit = {},
    onClearTranscription: () -> Unit = {},
    activeMode: AudioMode,
    onModeChange: (AudioMode) -> Unit,
    customBufferMs: Int,
    onBufferChange: (Int) -> Unit,
    onConnect: () -> Unit,
    onDisconnect: () -> Unit
) {
    var selectedTab by remember { mutableIntStateOf(0) }

    val state = when {
        selectedTab == 2 -> AppState.Sound
        selectedTab == 4 -> AppState.Profile
        connState == 3 -> AppState.Player
        connState == 2 || connState == 1 -> AppState.Listening
        else -> AppState.Idle
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Background)
            .background(
                Brush.radialGradient(
                    colors = listOf(AccentSoft, Background),
                    center = Offset(500f, 300f),
                    radius = 900f,
                )
            ),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .padding(bottom = 85.dp) // Leave space for floating nav bar
        ) {
            AnimatedContent(
                targetState = state,
                transitionSpec = {
                    (fadeIn(animationSpec = tween(220, easing = FastOutSlowInEasing)) +
                            scaleIn(initialScale = 0.96f, animationSpec = tween(220, easing = FastOutSlowInEasing)))
                        .togetherWith(
                            fadeOut(animationSpec = tween(180, easing = FastOutSlowInEasing)) +
                                    scaleOut(targetScale = 1.02f, animationSpec = tween(180, easing = FastOutSlowInEasing))
                        )
                },
                label = "screen_transition"
            ) { targetState ->
                when (targetState) {
                    AppState.Sound -> SoundCustomizationScreen(
                        audioEngine = audioEngine,
                        engineHandle = engineHandle,
                        activeMode = activeMode,
                        onModeChange = onModeChange,
                        customBufferMs = customBufferMs,
                        onBufferChange = onBufferChange
                    )
                    AppState.Profile -> ProfileScreen(
                        activeMode = activeMode,
                        isTranscribing = isTranscribing,
                        onToggleTranscription = onToggleTranscription,
                        onNavigateToSound = { selectedTab = 2 }
                    )
                    AppState.Player -> PlayerScreen(
                        visualizerData = visualizerData,
                        liveLyrics = liveLyrics,
                        isTranscribing = isTranscribing,
                        onClearTranscription = onClearTranscription,
                        activeMode = activeMode,
                        onOpenProfile = { selectedTab = 2 },
                        onBack = onDisconnect
                    )
                    AppState.Listening -> ListeningScreen(
                        visualizerData = visualizerData,
                        liveLyrics = liveLyrics,
                        isTranscribing = isTranscribing
                    )
                    AppState.Idle -> IdleScreen(
                        activeMode = activeMode,
                        isTranscribing = isTranscribing,
                        liveLyrics = liveLyrics,
                        onOpenProfile = { selectedTab = 2 },
                        onIdentify = onConnect
                    )
                }
            }
        }

        // Floating pill nav pinned to the bottom.
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .windowInsetsPadding(WindowInsets.navigationBars)
                .padding(horizontal = 16.dp, vertical = 16.dp),
        ) {
            AnimatedBottomNav(
                selectedIndex = selectedTab,
                onSelect = { selectedTab = it },
            )
        }

        // Above the nav rather than at the top: the top of every screen is artwork or a
        // visualiser, and the strip has to be legible against a flat surface. Hidden
        // entirely when there is no engine — an empty strip claiming "idle —/—ms" is
        // one more unmeasured figure on screen, which is the defect C3 removes.
        StreamHealthStrip(
            health = streamHealth,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .windowInsetsPadding(WindowInsets.navigationBars)
                .padding(bottom = 88.dp, start = 16.dp, end = 16.dp),
        )

        // Top of the screen and above everything, in every state: a failure the user
        // has to act on should not be reachable only from the tab that produced it.
        ConnectErrorBanner(
            failure = connectFailure,
            onDismiss = onDismissError,
            onRetry = onRetryConnect,
            modifier = Modifier
                .align(Alignment.TopCenter)
                .statusBarsPadding()
                .padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
}
