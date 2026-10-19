package com.example.hifireceive.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.example.hifireceive.StreamHealth
import com.example.hifireceive.ui.theme.SurfaceElevated
import com.example.hifireceive.ui.theme.TextMuted

/**
 * C3/U2: the one surface that tells a listener whether the session is working.
 *
 * Before this the Android app displayed no measured figure at all — not the rate, not
 * the format, not the buffer depth, not loss — so a stream that was arriving and being
 * discarded looked exactly like a stream that was playing. Everything shown here is a
 * reading taken by [StreamHealth.parse]; nothing is a nominal or configured value, and
 * where a reading does not exist yet the strip says so rather than printing a zero.
 *
 * Deliberately one line and monospaced: the digits change once a second, and a
 * proportional font makes a settling buffer figure jitter horizontally, which reads as
 * instability in the stream rather than in the typography.
 */
@Composable
fun StreamHealthStrip(health: StreamHealth?, modifier: Modifier = Modifier) {
    if (health == null) return

    // Green only when audio is actually flowing. "connected" alone is not enough:
    // the pre-buffer gate can be closed, which is silence, and amber is the honest
    // colour for that.
    val dot = when {
        health.isLive && (health.lossPerSec ?: 0.0) < 1.0 -> Color(0xFF3DDC84)
        health.isLive -> Color(0xFFFFB020)
        health.state == "connected" || health.state == "listening" -> Color(0xFFFFB020)
        else -> TextMuted
    }

    Row(
        modifier = modifier
            .background(SurfaceElevated, RoundedCornerShape(10.dp))
            .padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(modifier = Modifier.size(7.dp).background(dot, CircleShape))
        // Not [StreamHealth.summaryLine]: that is ~85 characters, which does not fit
        // one phone line at a legible size, and a truncated status line silently drops
        // whichever field happens to be last. This carries the same readings in the
        // room a phone actually has, and keeps the "no reading yet" distinction.
        Text(
            text = health.compactLine(),
            color = TextMuted,
            fontSize = 10.sp,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
        )
    }
}
