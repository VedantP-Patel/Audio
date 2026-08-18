package com.example.hifireceive.ui.screens

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.example.hifireceive.AudioMode
import com.example.hifireceive.ui.components.MicButton
import com.example.hifireceive.ui.components.ParticleSphere
import com.example.hifireceive.ui.theme.TextMuted
import com.example.hifireceive.ui.theme.TextPrimary

@Composable
fun IdleScreen(
    activeMode: AudioMode,
    isTranscribing: Boolean = false,
    liveLyrics: String = "",
    onOpenProfile: () -> Unit,
    onIdentify: () -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Top,
    ) {
        Spacer(Modifier.height(36.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.End
        ) {
            Surface(
                onClick = onOpenProfile,
                color = Color(0xFF1E1B4B),
                shape = RoundedCornerShape(12.dp)
            ) {
                Text(
                    text = "🎬 ${activeMode.badge}",
                    color = Color(0xFF818CF8),
                    fontWeight = FontWeight.Bold,
                    fontSize = 12.sp,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp)
                )
            }
        }

        Spacer(Modifier.height(20.dp))
        Text(
            text = "Ready to Stream",
            style = MaterialTheme.typography.headlineMedium.copy(fontWeight = FontWeight.Bold),
            color = TextPrimary,
        )
        Spacer(Modifier.height(6.dp))
        Text(
            text = "Tap to connect & stream lossless audio",
            style = MaterialTheme.typography.bodyMedium,
            color = TextMuted,
        )

        if (isTranscribing && liveLyrics.isNotEmpty()) {
            Spacer(Modifier.height(20.dp))
            Surface(
                color = Color(0xFF0F172A),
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
                        label = "idle_transcription"
                    ) { text ->
                        Text(
                            text = text,
                            style = MaterialTheme.typography.titleMedium.copy(
                                fontWeight = FontWeight.SemiBold,
                                lineHeight = 24.sp
                            ),
                            color = TextPrimary,
                            textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                }
            }
        } else {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(1f)
                    .padding(top = 24.dp),
                contentAlignment = Alignment.Center,
            ) {
                ParticleSphere(modifier = Modifier.fillMaxSize())
            }
        }

        Spacer(Modifier.weight(1f))
        MicButton(label = "Tap to Stream", active = false, onClick = onIdentify)
        Spacer(Modifier.height(48.dp))
    }
}
