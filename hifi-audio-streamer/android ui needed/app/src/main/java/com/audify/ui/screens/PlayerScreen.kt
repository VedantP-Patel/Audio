package com.audify.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.audify.ui.theme.Accent
import com.audify.ui.theme.Background
import com.audify.ui.theme.SurfaceElevated
import com.audify.ui.theme.TextMuted
import com.audify.ui.theme.TextPrimary
import com.audify.ui.theme.White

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
fun PlayerScreen(onBack: () -> Unit) {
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
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.ArrowBack,
                    contentDescription = "Back",
                    tint = TextPrimary,
                    modifier = Modifier.clickable(onClick = onBack),
                )
            }
        }

        // Album hero
        item {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 20.dp)
                    .aspectRatio(1f)
                    .clip(RoundedCornerShape(24.dp))
                    .background(
                        Brush.linearGradient(listOf(Color(0xFFE94F8A), Color(0xFFFF5252), Color(0xFFF5D76E)))
                    ),
            )
            Spacer(Modifier.height(20.dp))
            Text("Sugar", style = MaterialTheme.typography.displayLarge, color = TextPrimary)
            Text("Maroon 5", style = MaterialTheme.typography.titleMedium, color = TextMuted)
            Spacer(Modifier.height(20.dp))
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
                        text = if (added) "Added to Playlist" else "Add to Playlist",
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
                    text = "TOP SONGS",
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
            .padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Text(
            text = index.toString(),
            color = TextMuted,
            fontSize = 14.sp,
            modifier = Modifier.size(width = 18.dp, height = 20.dp),
        )
        Box(
            modifier = Modifier
                .size(52.dp)
                .clip(RoundedCornerShape(10.dp))
                .background(Brush.linearGradient(track.gradient)),
        )
        Column(modifier = Modifier.weight(1f)) {
            Text(track.title, color = TextPrimary, fontWeight = FontWeight.Medium, fontSize = 15.sp)
            Text(track.artist, color = TextMuted, fontSize = 13.sp)
        }
        Icon(
            imageVector = Icons.Filled.PlayArrow,
            contentDescription = "Play ${track.title}",
            tint = TextMuted,
        )
    }
}
