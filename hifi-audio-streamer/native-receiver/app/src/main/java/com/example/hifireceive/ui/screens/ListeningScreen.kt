package com.example.hifireceive.ui.screens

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
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.example.hifireceive.ui.components.MicButton
import com.example.hifireceive.ui.components.SoundMesh
import com.example.hifireceive.ui.theme.Accent
import com.example.hifireceive.ui.theme.TextMuted
import com.example.hifireceive.ui.theme.TextPrimary

@Composable
fun ListeningScreen(visualizerData: Float, liveLyrics: String) {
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
            // Using visualizerData to animate the mesh, although the mesh might handle its own animation, 
            // we can pass it if we modify SoundMesh, or just leave it.
            SoundMesh(modifier = Modifier.fillMaxSize())
        }

        Spacer(Modifier.height(32.dp))
        AnimatedContent(
            targetState = liveLyrics,
            transitionSpec = { fadeIn() togetherWith fadeOut() },
            label = "lyric",
        ) { text ->
            Text(
                text = text,
                style = MaterialTheme.typography.titleMedium,
                color = TextPrimary,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        Spacer(Modifier.weight(1f))
        MicButton(label = "Connecting to Stream…", active = true, onClick = {})
        Spacer(Modifier.height(48.dp))
    }
}
