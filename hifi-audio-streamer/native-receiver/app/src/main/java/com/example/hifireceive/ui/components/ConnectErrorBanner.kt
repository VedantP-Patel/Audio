package com.example.hifireceive.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.example.hifireceive.ConnectFailure
import com.example.hifireceive.ui.theme.TextPrimary

/**
 * C4/U3: the surface a connection failure actually reaches the user on.
 *
 * The previous error path wrote into the same string the idle screen only rendered
 * *while transcribing*, so the one message the app produced when a connection failed was
 * invisible in the state the user was in when it failed. This sits above the screens, in
 * every state, and stays until dismissed or superseded — it is not a toast, because a
 * failure with a remedy in it is worth reading twice.
 */
@Composable
fun ConnectErrorBanner(
    failure: ConnectFailure?,
    onDismiss: () -> Unit,
    onRetry: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    if (failure == null) return

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(Color(0xFF2A1216), RoundedCornerShape(14.dp))
            .padding(horizontal = 14.dp, vertical = 10.dp),
    ) {
        Text(
            text = failure.message,
            style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
            color = Color(0xFFFF8A8A),
        )
        Text(
            text = failure.hint,
            style = MaterialTheme.typography.bodySmall,
            color = TextPrimary.copy(alpha = 0.72f),
            modifier = Modifier.padding(top = 2.dp),
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (onRetry != null) {
                TextButton(onClick = onRetry) { Text("Try again") }
            }
            TextButton(onClick = onDismiss) { Text("Dismiss") }
        }
    }
}
