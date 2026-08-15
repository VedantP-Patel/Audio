package com.audify.ui.screens

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.audify.ui.components.MicButton
import com.audify.ui.components.SoundMesh
import com.audify.ui.theme.Accent
import com.audify.ui.theme.TextMuted
import com.audify.ui.theme.TextPrimary
import kotlinx.coroutines.delay

private val lyrics = listOf(
    "Your sugar…",
    "Yes please…",
    "Won't you come and put it down on me…",
    "I'm right here 'cause I need…",
    "Little love, little love…",
)

@Composable
fun ListeningScreen() {
    var lyricIndex by remember { mutableIntStateOf(0) }

    LaunchedEffect(Unit) {
        while (true) {
            delay(900)
            lyricIndex = (lyricIndex + 1) % lyrics.size
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(80.dp))
        Text(
            text = "Listening…",
            style = MaterialTheme.typography.headlineMedium,
            color = TextPrimary,
        )
        Spacer(Modifier.height(6.dp))
        Text(
            text = "Live lyrics",
            style = MaterialTheme.typography.labelSmall,
            color = Accent,
        )

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(220.dp)
                .padding(top = 32.dp),
        ) {
            SoundMesh(modifier = Modifier.fillMaxSize())
        }

        Spacer(Modifier.height(32.dp))
        AnimatedContent(
            targetState = lyricIndex,
            transitionSpec = { fadeIn() togetherWith fadeOut() },
            label = "lyric",
        ) { idx ->
            Text(
                text = lyrics[idx],
                style = MaterialTheme.typography.titleMedium,
                color = TextPrimary,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        Spacer(Modifier.weight(1f))
        MicButton(label = "Listening…", active = true, onClick = {})
        Spacer(Modifier.height(48.dp))
    }
}
