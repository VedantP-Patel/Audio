package com.example.hifireceive.ui.components
import androidx.compose.runtime.getValue

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import com.example.hifireceive.ui.theme.Accent
import kotlin.math.PI
import kotlin.math.sin

/**
 * A stack of horizontal sine waves whose phase and amplitude animate,
 * forming a glowing electric-blue "sound mesh" during listening.
 */
@Composable
fun SoundMesh(
    modifier: Modifier = Modifier,
    lines: Int = 7,
) {
    val transition = rememberInfiniteTransition(label = "mesh")
    val phase by transition.animateFloat(
        initialValue = 0f,
        targetValue = (2 * PI).toFloat(),
        animationSpec = infiniteRepeatable(tween(2200, easing = LinearEasing)),
        label = "phase",
    )
    val amp by transition.animateFloat(
        initialValue = 0.5f,
        targetValue = 1.15f,
        animationSpec = infiniteRepeatable(tween(1400, easing = LinearEasing)),
        label = "amp",
    )

    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val midGap = h / (lines + 1)
        val steps = 64

        for (line in 1..lines) {
            val baseY = midGap * line
            // waves near the center have larger amplitude
            val distFromCenter = kotlin.math.abs(line - (lines + 1) / 2f)
            val envelope = 1f - (distFromCenter / (lines / 1.5f))
            val amplitude = (h * 0.06f) * amp * envelope.coerceIn(0.1f, 1f)

            val path = Path()
            for (i in 0..steps) {
                val t = i.toFloat() / steps
                val x = t * w
                val y = baseY + sin(t * PI.toFloat() * 4f + phase + line) * amplitude
                if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
            }

            val alpha = (0.12f + envelope.coerceIn(0f, 1f) * 0.55f)
            drawPath(
                path = path,
                color = Accent.copy(alpha = alpha),
                style = Stroke(width = 2f),
            )
        }
    }
}
