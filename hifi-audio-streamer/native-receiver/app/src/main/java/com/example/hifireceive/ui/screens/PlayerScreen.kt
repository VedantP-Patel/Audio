package com.example.hifireceive.ui.screens

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.example.hifireceive.AudioMode
import com.example.hifireceive.ui.components.ParticleSphere
import com.example.hifireceive.ui.theme.*

data class Track(
    val title: String,
    val artist: String,
    val gradient: List<Color>,
)

private val topSongs = listOf(
    Track("Girls Like You", "Maroon 5", listOf(Color(0xFFF5A623), Color(0xFFD0021B))),
    Track("Moves Like Jagger", "Maroon 5", listOf(Color(0xFF0051FF), Color(0xFF7B2FF7))),
    Track("Memories", "Maroon 5", listOf(Color(0xFF2AA8A8), Color(0xFF3A3A44))),
)

@Composable
fun PlayerScreen(
    visualizerData: Float,
    liveLyrics: String,
    activeMode: AudioMode,
    onOpenProfile: () -> Unit,
    onBack: () -> Unit
) {
    var playing by remember { mutableStateOf(true) }
    var added by remember { mutableStateOf(false) }

    LazyColumn(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        item {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 24.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.ArrowBack,
                    contentDescription = "Disconnect",
                    tint = TextPrimary,
                    modifier = Modifier.clickable(onClick = onBack),
                )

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
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp)
                    )
                }
            }
        }

        // Visualizer / Live Lyrics Hero
        item {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 20.dp)
                    .aspectRatio(1f)
                    .clip(RoundedCornerShape(24.dp))
                    .background(
                        Brush.radialGradient(
                            listOf(Color(0x3300F2FE), Color(0x11818CF8), Color.Transparent),
                            radius = 600f
                        )
                    ),
                contentAlignment = Alignment.Center
            ) {
                ParticleSphere(modifier = Modifier.fillMaxSize())
            }
            Spacer(Modifier.height(24.dp))

            // AI LYRICS
            AnimatedContent(
                targetState = liveLyrics,
                transitionSpec = { fadeIn() togetherWith fadeOut() },
                label = "lyric_player"
            ) { text ->
                Text(
                    text = text.ifEmpty { "Lossless Audio Stream" },
                    style = MaterialTheme.typography.displaySmall.copy(fontWeight = FontWeight.Bold),
                    color = TextPrimary,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp)
                )
            }
            Spacer(Modifier.height(8.dp))
            Text("32-Bit 768kHz (UDP Direct)", style = MaterialTheme.typography.titleMedium, color = Accent)
            Spacer(Modifier.height(16.dp))

            Surface(
                onClick = onOpenProfile,
                color = Color(0xFF141424),
                shape = RoundedCornerShape(12.dp)
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 7.dp)
                ) {
                    Text(
                        text = "Active Mode: ${activeMode.title}",
                        color = Color(0xFFCBD5E1),
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        text = "• Change",
                        color = Accent,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold
                    )
                }
            }
            Spacer(Modifier.height(24.dp))
        }

        // Actions
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(64.dp)
                        .clip(CircleShape)
                        .background(White)
                        .clickable { playing = !playing },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = if (playing) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                        contentDescription = if (playing) "Pause" else "Play",
                        tint = Background,
                    )
                }

                Row(
                    modifier = Modifier
                        .height(64.dp)
                        .weight(1f)
                        .clip(CircleShape)
                        .background(if (added) Accent else SurfaceElevated)
                        .clickable { added = !added }
                        .padding(horizontal = 20.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Add,
                        contentDescription = null,
                        tint = if (added) White else TextPrimary,
                    )
                    Text(
                        text = if (added) "Saved to Library" else "Save to Library",
                        color = if (added) White else TextPrimary,
                        fontWeight = FontWeight.Medium,
                    )
                }
            }
            Spacer(Modifier.height(32.dp))
        }

        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.Start,
            ) {
                Text(
                    text = "RECENT AUDIO ENDPOINTS",
                    style = MaterialTheme.typography.labelSmall,
                    color = TextMuted,
                )
            }
            Spacer(Modifier.height(12.dp))
        }

        items(topSongs) { track ->
            TrackRow(index = topSongs.indexOf(track) + 1, track = track)
        }

        item { Spacer(Modifier.height(40.dp)) }
    }
}

@Composable
private fun TrackRow(index: Int, track: Track) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(64.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = "$index",
            style = MaterialTheme.typography.titleMedium,
            color = TextMuted,
            modifier = Modifier.width(32.dp),
        )
        Box(
            modifier = Modifier
                .size(48.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(Brush.linearGradient(track.gradient)),
        )
        Spacer(Modifier.width(14.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = track.title,
                style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Medium),
                color = TextPrimary,
            )
            Text(
                text = track.artist,
                style = MaterialTheme.typography.bodyMedium,
                color = TextMuted,
            )
        }
        Icon(
            imageVector = Icons.Filled.PlayArrow,
            contentDescription = "Play ${track.title}",
            tint = TextMuted,
            modifier = Modifier.size(22.dp),
        )
    }
}
