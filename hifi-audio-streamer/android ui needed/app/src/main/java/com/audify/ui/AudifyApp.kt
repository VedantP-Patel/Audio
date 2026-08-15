package com.audify.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.core.tween
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import com.audify.ui.screens.IdleScreen
import com.audify.ui.screens.ListeningScreen
import com.audify.ui.screens.PlayerScreen
import com.audify.ui.theme.AccentSoft
import com.audify.ui.theme.Background
import kotlinx.coroutines.delay

private enum class AppState { Idle, Listening, Player }

@Composable
fun AudifyApp() {
    var state by remember { mutableStateOf(AppState.Idle) }

    // Auto-resolve the match after listening for a moment.
    LaunchedEffect(state) {
        if (state == AppState.Listening) {
            delay(4500)
            state = AppState.Player
        }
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
        AnimatedContent(
            targetState = state,
            transitionSpec = { fadeIn(tween(450)) togetherWith fadeOut(tween(450)) },
            label = "appState",
        ) { s ->
            when (s) {
                AppState.Idle -> IdleScreen(onIdentify = { state = AppState.Listening })
                AppState.Listening -> ListeningScreen()
                AppState.Player -> PlayerScreen(onBack = { state = AppState.Idle })
            }
        }
    }
}
