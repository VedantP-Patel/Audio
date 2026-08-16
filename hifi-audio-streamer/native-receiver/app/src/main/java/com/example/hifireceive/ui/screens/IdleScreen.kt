package com.example.hifireceive.ui.screens

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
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
    onOpenProfile: () -> Unit,
    onIdentify: () -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 28.dp),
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
            text = "Identifying songs",
            style = MaterialTheme.typography.headlineMedium,
            color = TextPrimary,
        )
        Spacer(Modifier.height(6.dp))
        Text(
            text = "Tap to start",
            style = MaterialTheme.typography.bodyMedium,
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
