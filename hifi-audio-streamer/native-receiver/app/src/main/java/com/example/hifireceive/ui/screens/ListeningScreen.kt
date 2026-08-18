package com.example.hifireceive.ui.screens

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ClosedCaption
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.example.hifireceive.ui.components.MicButton
import com.example.hifireceive.ui.components.SoundMesh
import com.example.hifireceive.ui.theme.Accent
import com.example.hifireceive.ui.theme.TextMuted
import com.example.hifireceive.ui.theme.TextPrimary

@Composable
fun ListeningScreen(
    visualizerData: Float,
    liveLyrics: String,
    isTranscribing: Boolean = false
) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(50.dp))
        Text(
            text = "Listening to Stream…",
            style = MaterialTheme.typography.headlineMedium.copy(fontWeight = FontWeight.Bold),
            color = TextPrimary,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            text = if (isTranscribing) "Live Sound-to-Text (CC) Active" else "UDP Multicast 41234",
            style = MaterialTheme.typography.labelSmall,
            color = if (isTranscribing) Color(0xFF10B981) else Accent,
        )

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(200.dp)
                .padding(top = 20.dp),
        ) {
            SoundMesh(modifier = Modifier.fillMaxSize())
        }

        Spacer(Modifier.height(24.dp))

        Surface(
            color = Color(0xFF141424),
            shape = RoundedCornerShape(16.dp),
            modifier = Modifier
                .fillMaxWidth()
                .height(140.dp)
        ) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(16.dp),
                contentAlignment = Alignment.Center
            ) {
                AnimatedContent(
                    targetState = liveLyrics,
                    transitionSpec = { fadeIn() togetherWith fadeOut() },
                    label = "lyric",
                ) { text ->
                    Text(
                        text = text.ifEmpty { "Lossless Audio Stream" },
                        style = MaterialTheme.typography.titleMedium.copy(
                            fontWeight = FontWeight.SemiBold,
                            lineHeight = 24.sp
                        ),
                        color = TextPrimary,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }

        Spacer(Modifier.weight(1f))
        MicButton(label = "Direct Audio Stream Active", active = true, onClick = {})
        Spacer(Modifier.height(36.dp))
    }
}
