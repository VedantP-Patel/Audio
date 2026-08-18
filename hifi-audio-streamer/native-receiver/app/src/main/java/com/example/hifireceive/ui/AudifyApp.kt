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
    fftSpectrum: FloatArray,
    visualizerData: Float,
    liveLyrics: String,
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
    }
}
