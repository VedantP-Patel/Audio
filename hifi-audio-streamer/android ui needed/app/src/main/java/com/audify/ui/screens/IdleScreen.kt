package com.audify.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.audify.ui.components.MicButton
import com.audify.ui.components.ParticleSphere
import com.audify.ui.theme.TextMuted
import com.audify.ui.theme.TextPrimary

@Composable
fun IdleScreen(onIdentify: () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Top,
    ) {
        Spacer(Modifier.height(72.dp))
        Text(
            text = "Identifying songs",
            style = androidx.compose.material3.MaterialTheme.typography.headlineMedium,
            color = TextPrimary,
        )
        Spacer(Modifier.height(6.dp))
        Text(
            text = "Tap to start",
            style = androidx.compose.material3.MaterialTheme.typography.bodyMedium,
            color = TextMuted,
        )

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(1f)
                .padding(top = 24.dp),
            contentAlignment = Alignment.Center,
        ) {
            ParticleSphere(modifier = Modifier.fillMaxSize())
        }

        Spacer(Modifier.weight(1f))
        MicButton(label = "Tap to identify", active = false, onClick = onIdentify)
        Spacer(Modifier.height(48.dp))
    }
}
