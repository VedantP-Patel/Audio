package com.example.hifireceive.ui.screens

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.widget.Toast
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.ClosedCaption
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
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
    Track("Master Audio Output", "Direct 32-bit Float PCM", listOf(Color(0xFF6366F1), Color(0xFF38BDF8))),
    Track("Bypass Stream Channel", "AAudio Low Latency Pipeline", listOf(Color(0xFF10B981), Color(0xFF06B6D4))),
    Track("Studio Broadcast Host", "UDP Multicast 239.255.0.1:41234", listOf(Color(0xFF8B5CF6), Color(0xFFD946EF))),
)

@Composable
fun PlayerScreen(
    visualizerData: Float,
    liveLyrics: String,
    isTranscribing: Boolean = false,
    onClearTranscription: () -> Unit = {},
    activeMode: AudioMode,
    onOpenProfile: () -> Unit,
    onBack: () -> Unit
) {
    var playing by remember { mutableStateOf(true) }
    var added by remember { mutableStateOf(false) }
    val context = LocalContext.current

    LazyColumn(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp),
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

        // Hero Center Display: 3D Visualizer or Sound-to-Text Captions
        item {
            if (!isTranscribing) {
                // 3D Particle Visualizer
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 18.dp)
                        .aspectRatio(1.05f)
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
            } else {
                // Sound to Text / Live Subtitles Display (Enabled via Profile)
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 18.dp)
                        .height(260.dp)
                        .clip(RoundedCornerShape(20.dp))
                        .background(Color(0xFF0D0D1A))
                        .border(1.2.dp, Color(0xFF1E293B), RoundedCornerShape(20.dp))
                        .padding(16.dp)
                ) {
                    Column(modifier = Modifier.fillMaxSize()) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Surface(
                                color = Color(0xFF10B981).copy(alpha = 0.2f),
                                shape = RoundedCornerShape(6.dp)
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Icon(
                                        imageVector = Icons.Default.ClosedCaption,
                                        contentDescription = null,
                                        tint = Color(0xFF10B981),
                                        modifier = Modifier.size(14.dp)
                                    )
                                    Spacer(Modifier.width(4.dp))
                                    Text(
                                        text = "LIVE CAPTIONS (CC)",
                                        fontSize = 10.sp,
                                        fontWeight = FontWeight.Bold,
                                        color = Color(0xFF10B981)
                                    )
                                }
                            }

                            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                IconButton(
                                    onClick = {
                                        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                                        val clip = ClipData.newPlainText("Sound to Text", liveLyrics)
                                        clipboard.setPrimaryClip(clip)
                                        Toast.makeText(context, "Transcribed text copied!", Toast.LENGTH_SHORT).show()
                                    },
                                    modifier = Modifier.size(28.dp)
                                ) {
                                    Icon(
                                        imageVector = Icons.Default.ContentCopy,
                                        contentDescription = "Copy Text",
                                        tint = TextMuted,
                                        modifier = Modifier.size(16.dp)
                                    )
                                }
                                IconButton(
                                    onClick = onClearTranscription,
                                    modifier = Modifier.size(28.dp)
                                ) {
                                    Icon(
                                        imageVector = Icons.Default.Clear,
                                        contentDescription = "Clear",
                                        tint = TextMuted,
                                        modifier = Modifier.size(16.dp)
                                    )
                                }
                            }
                        }

                        Spacer(Modifier.height(14.dp))

                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .weight(1f),
                            contentAlignment = Alignment.Center
                        ) {
                            Text(
                                text = liveLyrics.ifEmpty { "Listening for speech & audio..." },
                                style = MaterialTheme.typography.titleLarge.copy(
                                    fontWeight = FontWeight.SemiBold,
                                    lineHeight = 28.sp
                                ),
                                color = if (liveLyrics.isNotEmpty()) TextPrimary else TextMuted,
                                textAlign = TextAlign.Start,
                                modifier = Modifier.fillMaxWidth()
                            )
                        }
                    }
                }
            }

            Spacer(Modifier.height(18.dp))

            // AI LYRICS / LIVE STREAM STATUS BANNER
            AnimatedContent(
                targetState = liveLyrics,
                transitionSpec = { fadeIn() togetherWith fadeOut() },
                label = "lyric_player"
            ) { text ->
                Text(
                    text = text.ifEmpty { "Lossless Audio Stream" },
                    style = MaterialTheme.typography.headlineSmall.copy(fontWeight = FontWeight.Bold),
                    color = TextPrimary,
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 8.dp)
                )
            }
            Spacer(Modifier.height(6.dp))
            Text("32-Bit 768kHz (UDP Direct Lossless)", style = MaterialTheme.typography.titleSmall, color = Accent)
            Spacer(Modifier.height(14.dp))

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
                        text = "Active Profile: ${activeMode.title}",
                        color = Color(0xFFCBD5E1),
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        text = "• Nahimic DSP",
                        color = Accent,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold
                    )
                }
            }
            Spacer(Modifier.height(20.dp))
        }

        // Playback Actions
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(60.dp)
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
                        .height(60.dp)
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
            Spacer(Modifier.height(28.dp))
        }

        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.Start,
            ) {
                Text(
                    text = "AUDIO STREAMS & ENDPOINTS",
                    style = MaterialTheme.typography.labelSmall,
                    color = TextMuted,
                )
            }
            Spacer(Modifier.height(10.dp))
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
            .height(60.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = "$index",
            style = MaterialTheme.typography.titleMedium,
            color = TextMuted,
            modifier = Modifier.width(30.dp),
        )
        Box(
            modifier = Modifier
                .size(44.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(Brush.linearGradient(track.gradient)),
        )
        Spacer(Modifier.width(14.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = track.title,
                style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Medium),
                color = TextPrimary,
                fontSize = 14.sp
            )
            Text(
                text = track.artist,
                style = MaterialTheme.typography.bodySmall,
                color = TextMuted,
                fontSize = 12.sp
            )
        }
        Icon(
            imageVector = Icons.Filled.PlayArrow,
            contentDescription = "Play ${track.title}",
            tint = TextMuted,
            modifier = Modifier.size(20.dp),
        )
    }
}
