package com.audify.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.audify.ui.components.AnimatedBottomNav
import com.audify.ui.components.defaultNavItems

@Composable
fun BottomNavDemoScreen() {
    var selected by remember { mutableIntStateOf(0) }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF050508)),
    ) {
        // Content area reflects the active tab.
        Box(
            modifier = Modifier.fillMaxSize(),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = defaultNavItems[selected].label,
                color = Color(0xFFF5F5F7),
                fontSize = 34.sp,
                fontWeight = FontWeight.Bold,
            )
        }

        // Floating pill nav pinned to the bottom.
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .windowInsetsPadding(WindowInsets.navigationBars)
                .padding(horizontal = 16.dp, vertical = 20.dp),
        ) {
            AnimatedBottomNav(
                selectedIndex = selected,
                onSelect = { selected = it },
            )
        }
    }
}

@Preview(showBackground = true, backgroundColor = 0xFF050508, widthDp = 400, heightDp = 780)
@Composable
private fun BottomNavDemoPreview() {
    BottomNavDemoScreen()
}
