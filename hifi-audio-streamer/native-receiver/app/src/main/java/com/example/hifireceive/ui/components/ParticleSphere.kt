package com.example.hifireceive.ui.components
import androidx.compose.runtime.getValue

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import com.example.hifireceive.ui.theme.Accent
import com.example.hifireceive.ui.theme.White
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import kotlin.random.Random

private data class P3(val x: Float, val y: Float, val z: Float)

/**
 * A rotating cloud of points distributed on a sphere, projected to 2D.
 * Depth controls point size and alpha so the sphere reads as 3D.
 */
@Composable
fun ParticleSphere(
    modifier: Modifier = Modifier,
    pointCount: Int = 520,
) {
    // Fibonacci-sphere distribution, generated once.
    val points = remember {
        val golden = PI * (3.0 - kotlin.math.sqrt(5.0))
        List(pointCount) { i ->
            val y = 1f - (i.toFloat() / (pointCount - 1)) * 2f
            val radius = kotlin.math.sqrt(1f - y * y)
            val theta = (golden * i).toFloat()
            P3(cos(theta) * radius, y, sin(theta) * radius)
        }
    }

    val transition = rememberInfiniteTransition(label = "sphere")
    val angle by transition.animateFloat(
        initialValue = 0f,
        targetValue = (2 * PI).toFloat(),
        animationSpec = infiniteRepeatable(tween(14000, easing = LinearEasing)),
        label = "angle",
    )
    val pulse by transition.animateFloat(
        initialValue = 0.92f,
        targetValue = 1.04f,
        animationSpec = infiniteRepeatable(tween(2600, easing = LinearEasing)),
        label = "pulse",
    )

    Canvas(modifier = modifier) {
        val cx = size.width / 2f
        val cy = size.height / 2f
        val r = (minOf(size.width, size.height) / 2f) * 0.82f * pulse

        val cosA = cos(angle)
        val sinA = sin(angle)

        points.forEach { p ->
            // rotate around Y axis
            val x = p.x * cosA - p.z * sinA
            val z = p.x * sinA + p.z * cosA
            val depth = (z + 1f) / 2f // 0 (back) .. 1 (front)

            val px = cx + x * r
            val py = cy + p.y * r

            val dotR = (0.6f + depth * 2.2f)
            val alpha = 0.15f + depth * 0.85f
            // blend accent into white toward the front
            val color = lerpColor(Accent, White, depth * 0.7f).copy(alpha = alpha)

            drawCircle(color = color, radius = dotR, center = Offset(px, py))
        }
    }
}

private fun lerpColor(a: Color, b: Color, t: Float): Color = Color(
    red = a.red + (b.red - a.red) * t,
    green = a.green + (b.green - a.green) * t,
    blue = a.blue + (b.blue - a.blue) * t,
    alpha = 1f,
)
