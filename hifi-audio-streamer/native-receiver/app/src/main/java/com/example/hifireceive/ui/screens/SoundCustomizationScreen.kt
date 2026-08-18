package com.example.hifireceive.ui.screens

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material.icons.filled.Equalizer
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.HeadsetMic
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.RecordVoiceOver
import androidx.compose.material.icons.filled.SpatialAudio
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.SportsEsports
import androidx.compose.material.icons.filled.SurroundSound
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.example.hifireceive.AudioEngine
import com.example.hifireceive.AudioMode
import com.example.hifireceive.ui.theme.*

/**
 * Nahimic-Style Sound Customization Screen.
 * Features:
 * - 5 Nahimic Sound Profiles: Smart, Music, Movie, Gaming, Communication
 * - Nahimic Acoustic Controls: Surround Sound, Voices, Bass, Treble, Volume Stabilizer, Night Mode
 * - Jitter / Lip-Sync Buffer Fine-Tuning (5ms - 120ms)
 */
@Composable
fun SoundCustomizationScreen(
    audioEngine: AudioEngine,
    engineHandle: Long,
    activeMode: AudioMode,
    onModeChange: (AudioMode) -> Unit,
    customBufferMs: Int,
    onBufferChange: (Int) -> Unit
) {
    val scrollState = rememberScrollState()

    // Master Volume Control
    var masterVolume by remember { mutableFloatStateOf(100f) }

    // Nahimic Acoustic States
    var surroundEnabled by remember { mutableStateOf(activeMode.spatializer) }
    var surroundLevel by remember { mutableFloatStateOf(75f) }

    var voicesEnabled by remember { mutableStateOf(activeMode == AudioMode.COMMUNICATION || activeMode == AudioMode.MOVIE) }
    var voicesLevel by remember { mutableFloatStateOf(60f) }

    var bassEnabled by remember { mutableStateOf(true) }
    var bassLevel by remember { mutableFloatStateOf(65f) }

    var trebleEnabled by remember { mutableStateOf(true) }
    var trebleLevel by remember { mutableFloatStateOf(50f) }

    var volumeStabilizerEnabled by remember { mutableStateOf(activeMode.normalizer) }
    var nightModeEnabled by remember { mutableStateOf(false) }

    val currentGains by remember(
        activeMode, nightModeEnabled, bassEnabled, bassLevel, 
        voicesEnabled, voicesLevel, trebleEnabled, trebleLevel
    ) {
        derivedStateOf {
            val gains = activeMode.eqGains.clone()
            if (nightModeEnabled) {
                gains[0] = (gains[0] - 4f).coerceIn(-12f, 12f)
                gains[1] = (gains[1] - 3f).coerceIn(-12f, 12f)
                gains[5] = (gains[5] + 2.5f).coerceIn(-12f, 12f)
                gains[6] = (gains[6] + 2.5f).coerceIn(-12f, 12f)
            } else {
                if (bassEnabled) {
                    val bassBoost = (bassLevel / 100f) * 6f
                    gains[0] = (gains[0] + bassBoost).coerceIn(-12f, 12f)
                    gains[1] = (gains[1] + bassBoost * 0.8f).coerceIn(-12f, 12f)
                    gains[2] = (gains[2] + bassBoost * 0.5f).coerceIn(-12f, 12f)
                }
                if (voicesEnabled) {
                    val voiceBoost = (voicesLevel / 100f) * 5f
                    gains[5] = (gains[5] + voiceBoost).coerceIn(-12f, 12f)
                    gains[6] = (gains[6] + voiceBoost).coerceIn(-12f, 12f)
                    gains[7] = (gains[7] + voiceBoost * 0.6f).coerceIn(-12f, 12f)
                }
                if (trebleEnabled) {
                    val trebleBoost = (trebleLevel / 100f) * 5f
                    gains[7] = (gains[7] + trebleBoost * 0.5f).coerceIn(-12f, 12f)
                    gains[8] = (gains[8] + trebleBoost).coerceIn(-12f, 12f)
                    gains[9] = (gains[9] + trebleBoost).coerceIn(-12f, 12f)
                }
            }
            gains
        }
    }

    // Helper to calculate and push final 10-band EQ curve to native Rust DSP
    fun applyDspTuning() {
        if (nightModeEnabled) {
            audioEngine.setLoudnessNormalizerEnabled(engineHandle, true)
        } else {
            audioEngine.setLoudnessNormalizerEnabled(engineHandle, volumeStabilizerEnabled)
        }
        audioEngine.setSpatializerEnabled(engineHandle, surroundEnabled && !nightModeEnabled)
        audioEngine.setEqGains(engineHandle, currentGains, true)
        audioEngine.setVolume(engineHandle, masterVolume / 100f)
    }

    LaunchedEffect(activeMode) {
        surroundEnabled = activeMode.spatializer
        voicesEnabled = activeMode == AudioMode.COMMUNICATION || activeMode == AudioMode.MOVIE
        volumeStabilizerEnabled = activeMode.normalizer
        applyDspTuning()
    }

    LaunchedEffect(masterVolume) {
        applyDspTuning()
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(scrollState)
            .padding(horizontal = 20.dp, vertical = 24.dp)
    ) {
        Spacer(Modifier.height(36.dp))

        // Screen Header
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth()
        ) {
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .clip(CircleShape)
                    .background(Color(0xFF1E1B4B)),
                contentAlignment = Alignment.Center
            ) {
                Icon(
                    imageVector = Icons.Default.GraphicEq,
                    contentDescription = "Sound Customization",
                    tint = Color(0xFF818CF8),
                    modifier = Modifier.size(24.dp)
                )
            }
            Spacer(Modifier.width(14.dp))
            Column {
                Text(
                    text = "Customize Your Sound",
                    style = MaterialTheme.typography.headlineSmall.copy(fontWeight = FontWeight.Bold),
                    color = TextPrimary
                )
                Text(
                    text = "Nahimic DSP audio profiles & acoustic controls",
                    style = MaterialTheme.typography.bodySmall,
                    color = TextMuted
                )
            }
        }

        Spacer(Modifier.height(18.dp))

        // Active Profile Status Card
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(18.dp))
                .background(
                    Brush.horizontalGradient(
                        listOf(Color(0xFF1E1B4B), Color(0xFF0F172A))
                    )
                )
                .border(
                    1.5.dp,
                    if (activeMode == AudioMode.SMART) Color(0xFF10B981) else (if (activeMode == AudioMode.MOVIE) Color(0xFF6366F1) else Accent),
                    RoundedCornerShape(18.dp)
                )
                .padding(16.dp)
        ) {
            Column {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Text(
                        text = "ACTIVE SOUND PROFILE",
                        style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 1.5.sp),
                        color = Color(0xFF818CF8),
                        fontWeight = FontWeight.Bold
                    )
                    Surface(
                        color = if (activeMode == AudioMode.SMART) Color(0xFF10B981) else Accent,
                        shape = RoundedCornerShape(8.dp)
                    ) {
                        Text(
                            text = activeMode.badge,
                            color = White,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.Bold,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp)
                        )
                    }
                }
                Spacer(Modifier.height(6.dp))
                Text(
                    text = activeMode.title,
                    style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold),
                    color = TextPrimary
                )
                Text(
                    text = activeMode.subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = Color(0xFFCBD5E1)
                )
            }
        }

        Spacer(Modifier.height(22.dp))

        // Master Volume Control
        Text(
            text = "MASTER VOLUME",
            style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 1.sp, fontWeight = FontWeight.Bold),
            color = TextMuted
        )
        Spacer(Modifier.height(10.dp))
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(Color(0xFF1E293B))
                .padding(16.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth()
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.VolumeUp,
                    contentDescription = "Volume",
                    tint = Accent,
                    modifier = Modifier.size(24.dp)
                )
                Spacer(Modifier.width(12.dp))
                Slider(
                    value = masterVolume,
                    onValueChange = { masterVolume = it },
                    valueRange = 0f..200f,
                    colors = SliderDefaults.colors(
                        thumbColor = Accent,
                        activeTrackColor = Accent,
                        inactiveTrackColor = Color(0xFF334155)
                    ),
                    modifier = Modifier.weight(1f)
                )
                Spacer(Modifier.width(12.dp))
                Text(
                    text = "${masterVolume.toInt()}%",
                    color = TextPrimary,
                    style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Bold),
                    modifier = Modifier.width(44.dp)
                )
            }
        }

        Spacer(Modifier.height(22.dp))

        // Nahimic Profile Quick Selectors (Compact 5-Profile Grid)
        Text(
            text = "SOUND PROFILES",
            style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 1.sp, fontWeight = FontWeight.Bold),
            color = TextMuted
        )
        Spacer(Modifier.height(10.dp))

        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                CompactProfileChip(
                    title = "Smart",
                    badge = "AI",
                    icon = Icons.Default.AutoAwesome,
                    isSelected = activeMode == AudioMode.SMART,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        onModeChange(AudioMode.SMART)
                        audioEngine.setAudioMode(engineHandle, AudioMode.SMART)
                        surroundEnabled = true
                        volumeStabilizerEnabled = true
                    }
                )
                CompactProfileChip(
                    title = "Music",
                    badge = "Hi-Fi",
                    icon = Icons.Default.MusicNote,
                    isSelected = activeMode == AudioMode.MUSIC,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        onModeChange(AudioMode.MUSIC)
                        audioEngine.setAudioMode(engineHandle, AudioMode.MUSIC)
                        surroundEnabled = false
                        volumeStabilizerEnabled = false
                    }
                )
                CompactProfileChip(
                    title = "Movie",
                    badge = "Cinema",
                    icon = Icons.Default.Movie,
                    isSelected = activeMode == AudioMode.MOVIE,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        onModeChange(AudioMode.MOVIE)
                        audioEngine.setAudioMode(engineHandle, AudioMode.MOVIE)
                        surroundEnabled = true
                        volumeStabilizerEnabled = true
                    }
                )
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                CompactProfileChip(
                    title = "Gaming",
                    badge = "15ms FPS",
                    icon = Icons.Default.SportsEsports,
                    isSelected = activeMode == AudioMode.GAMING,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        onModeChange(AudioMode.GAMING)
                        audioEngine.setAudioMode(engineHandle, AudioMode.GAMING)
                        surroundEnabled = true
                        volumeStabilizerEnabled = false
                    }
                )
                CompactProfileChip(
                    title = "Communication",
                    badge = "Voice",
                    icon = Icons.Default.HeadsetMic,
                    isSelected = activeMode == AudioMode.COMMUNICATION,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        onModeChange(AudioMode.COMMUNICATION)
                        audioEngine.setAudioMode(engineHandle, AudioMode.COMMUNICATION)
                        surroundEnabled = false
                        volumeStabilizerEnabled = true
                        voicesEnabled = true
                    }
                )
                CompactProfileChip(
                    title = "USB Direct",
                    badge = "0-Lag",
                    icon = Icons.Default.Speed,
                    isSelected = activeMode == AudioMode.ULTRA_USB,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        onModeChange(AudioMode.ULTRA_USB)
                        audioEngine.setAudioMode(engineHandle, AudioMode.ULTRA_USB)
                        surroundEnabled = true
                        volumeStabilizerEnabled = false
                        voicesEnabled = false
                    }
                )
            }
        }

        Spacer(Modifier.height(26.dp))

        // Nahimic Acoustic Enhancements
        Text(
            text = "ACOUSTIC TUNING",
            style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 1.sp, fontWeight = FontWeight.Bold),
            color = TextMuted
        )
        Spacer(Modifier.height(10.dp))

        // 1. Surround Sound
        AcousticSliderCard(
            title = "Surrounding Sound",
            subtitle = "3D binaural headphone soundstage immersion",
            icon = Icons.Default.SurroundSound,
            isEnabled = surroundEnabled,
            onToggle = {
                surroundEnabled = it
                applyDspTuning()
            },
            level = surroundLevel,
            onLevelChange = {
                surroundLevel = it
                applyDspTuning()
            }
        )

        Spacer(Modifier.height(10.dp))

        // 2. Voices (Dialogue Clarity)
        AcousticSliderCard(
            title = "Voices",
            subtitle = "Dialogue isolation & vocal presence enhancer",
            icon = Icons.Default.RecordVoiceOver,
            isEnabled = voicesEnabled,
            onToggle = {
                voicesEnabled = it
                applyDspTuning()
            },
            level = voicesLevel,
            onLevelChange = {
                voicesLevel = it
                applyDspTuning()
            }
        )

        Spacer(Modifier.height(10.dp))

        // 3. Bass Boost
        AcousticSliderCard(
            title = "Bass",
            subtitle = "Deep harmonic low-end punch and sub-rumble",
            icon = Icons.AutoMirrored.Filled.VolumeUp,
            isEnabled = bassEnabled,
            onToggle = {
                bassEnabled = it
                applyDspTuning()
            },
            level = bassLevel,
            onLevelChange = {
                bassLevel = it
                applyDspTuning()
            }
        )

        Spacer(Modifier.height(10.dp))

        // 4. Treble Clarity
        AcousticSliderCard(
            title = "Treble",
            subtitle = "High-frequency brilliance & crisp instrument details",
            icon = Icons.Default.Tune,
            isEnabled = trebleEnabled,
            onToggle = {
                trebleEnabled = it
                applyDspTuning()
            },
            level = trebleLevel,
            onLevelChange = {
                trebleLevel = it
                applyDspTuning()
            }
        )

        Spacer(Modifier.height(10.dp))

        // 5. Volume Stabilizer
        AcousticToggleCard(
            title = "Volume Stabilizer",
            subtitle = "Auto-levels loud explosions and quiet whisper scenes",
            icon = Icons.Default.Equalizer,
            isChecked = volumeStabilizerEnabled,
            onCheckedChange = {
                volumeStabilizerEnabled = it
                applyDspTuning()
            }
        )

        Spacer(Modifier.height(10.dp))

        // 6. Night Mode
        AcousticToggleCard(
            title = "Night Mode",
            subtitle = "Suppresses heavy sub-bass & loud spikes for late-night listening",
            icon = Icons.Default.Bedtime,
            isChecked = nightModeEnabled,
            badge = if (nightModeEnabled) "ACTIVE" else null,
            onCheckedChange = {
                nightModeEnabled = it
                applyDspTuning()
            }
        )

        Spacer(Modifier.height(26.dp))

        // Lip-Sync & Jitter Buffer Tuning
        Text(
            text = "LIP-SYNC & JITTER BUFFER",
            style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 1.sp, fontWeight = FontWeight.Bold),
            color = TextMuted
        )
        Spacer(Modifier.height(10.dp))

        Surface(
            color = SurfaceElevated,
            shape = RoundedCornerShape(16.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(modifier = Modifier.padding(16.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            imageVector = Icons.Default.Speed,
                            contentDescription = null,
                            tint = Color(0xFF60A5FA),
                            modifier = Modifier.size(20.dp)
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = "Target Latency Buffer",
                            style = MaterialTheme.typography.titleSmall,
                            color = TextPrimary,
                            fontWeight = FontWeight.SemiBold
                        )
                    }
                    Text(
                        text = "${customBufferMs} ms",
                        style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.Bold),
                        color = Color(0xFF60A5FA)
                    )
                }

                Slider(
                    value = customBufferMs.toFloat(),
                    onValueChange = {
                        val v = it.toInt()
                        onBufferChange(v)
                        audioEngine.setCustomBufferMs(engineHandle, v)
                    },
                    valueRange = 5f..120f,
                    steps = 22,
                    colors = SliderDefaults.colors(
                        thumbColor = Accent,
                        activeTrackColor = Accent,
                        inactiveTrackColor = Color(0xFF27273A)
                    )
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text("5ms (Ultra Lip-Sync)", fontSize = 11.sp, color = TextMuted)
                    Text("120ms (Max Stability)", fontSize = 11.sp, color = TextMuted)
                }
            }
        }

        Spacer(Modifier.height(16.dp))
        
        // 10-Band EQ Curve Visualizer
        EqVisualizerCard(currentGains)

        Spacer(Modifier.height(48.dp))
    }
}

@Composable
fun CompactProfileChip(
    title: String,
    badge: String,
    icon: ImageVector,
    isSelected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    val borderColor by animateColorAsState(
        targetValue = if (isSelected) Accent else Color(0xFF1E1E2D),
        animationSpec = tween(300),
        label = "border"
    )
    val bgColor by animateColorAsState(
        targetValue = if (isSelected) Color(0xFF13132B) else SurfaceElevated,
        animationSpec = tween(300),
        label = "bg"
    )

    Surface(
        color = bgColor,
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .border(1.5.dp, borderColor, RoundedCornerShape(12.dp))
            .clickable { onClick() }
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 12.dp, horizontal = 10.dp),
            horizontalAlignment = Alignment.CenterHorizontally
        ) {
            Icon(
                imageVector = icon,
                contentDescription = title,
                tint = if (isSelected) Accent else TextMuted,
                modifier = Modifier.size(22.dp)
            )
            Spacer(Modifier.height(4.dp))
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.Bold),
                color = TextPrimary,
                fontSize = 12.sp
            )
            Text(
                text = badge,
                color = if (isSelected) Accent else TextMuted,
                fontSize = 10.sp,
                fontWeight = FontWeight.SemiBold
            )
        }
    }
}

@Composable
fun AcousticSliderCard(
    title: String,
    subtitle: String,
    icon: ImageVector,
    isEnabled: Boolean,
    onToggle: (Boolean) -> Unit,
    level: Float,
    onLevelChange: (Float) -> Unit
) {
    Surface(
        color = SurfaceElevated,
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(modifier = Modifier.padding(16.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.weight(1f)) {
                    Icon(
                        imageVector = icon,
                        contentDescription = title,
                        tint = if (isEnabled) Accent else TextMuted,
                        modifier = Modifier.size(24.dp)
                    )
                    Spacer(Modifier.width(12.dp))
                    Column {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                            color = TextPrimary
                        )
                        Text(
                            text = subtitle,
                            style = MaterialTheme.typography.bodySmall,
                            color = TextMuted,
                            fontSize = 11.sp
                        )
                    }
                }
                Switch(
                    checked = isEnabled,
                    onCheckedChange = onToggle,
                    colors = SwitchDefaults.colors(
                        checkedThumbColor = White,
                        checkedTrackColor = Accent,
                        uncheckedThumbColor = Color(0xFF94A3B8),
                        uncheckedTrackColor = Color(0xFF1E1E2D)
                    )
                )
            }

            if (isEnabled) {
                Spacer(Modifier.height(8.dp))
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Slider(
                        value = level,
                        onValueChange = onLevelChange,
                        valueRange = 0f..100f,
                        modifier = Modifier.weight(1f),
                        colors = SliderDefaults.colors(
                            thumbColor = Accent,
                            activeTrackColor = Accent,
                            inactiveTrackColor = Color(0xFF27273A)
                        )
                    )
                    Spacer(Modifier.width(10.dp))
                    Text(
                        text = "${level.toInt()}%",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        color = Accent,
                        modifier = Modifier.width(36.dp)
                    )
                }
            }
        }
    }
}

@Composable
fun AcousticToggleCard(
    title: String,
    subtitle: String,
    icon: ImageVector,
    isChecked: Boolean,
    badge: String? = null,
    onCheckedChange: (Boolean) -> Unit
) {
    Surface(
        color = SurfaceElevated,
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth()
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.weight(1f)
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = title,
                    tint = if (isChecked) (if (badge != null) Color(0xFFF59E0B) else Accent) else TextMuted,
                    modifier = Modifier.size(24.dp)
                )
                Spacer(Modifier.width(12.dp))
                Column {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                            color = TextPrimary
                        )
                        if (badge != null) {
                            Spacer(Modifier.width(6.dp))
                            Surface(
                                color = Color(0xFFF59E0B).copy(alpha = 0.2f),
                                shape = RoundedCornerShape(4.dp)
                            ) {
                                Text(
                                    text = badge,
                                    color = Color(0xFFF59E0B),
                                    fontSize = 9.sp,
                                    fontWeight = FontWeight.Bold,
                                    modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp)
                                )
                            }
                        }
                    }
                    Text(
                        text = subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted,
                        fontSize = 11.sp
                    )
                }
            }
            Switch(
                checked = isChecked,
                onCheckedChange = onCheckedChange,
                colors = SwitchDefaults.colors(
                    checkedThumbColor = White,
                    checkedTrackColor = if (badge != null) Color(0xFFF59E0B) else Accent,
                    uncheckedThumbColor = Color(0xFF94A3B8),
                    uncheckedTrackColor = Color(0xFF1E1E2D)
                )
            )
        }
    }
}


@Composable
fun EqVisualizerCard(gains: FloatArray) {
    val freqs = listOf("31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k")
    
    Card(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(16.dp),
        colors = CardDefaults.cardColors(containerColor = Color(0xFF1E1B4B))
    ) {
        Column(modifier = Modifier.padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    imageVector = Icons.Default.GraphicEq,
                    contentDescription = null,
                    tint = Color(0xFF10B981),
                    modifier = Modifier.size(20.dp)
                )
                Spacer(Modifier.width(8.dp))
                Text(
                    text = "Exact 10-Band EQ Curve",
                    style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold),
                    color = TextPrimary
                )
            }
            Spacer(Modifier.height(4.dp))
            Text(
                text = "Live view of DSP parametric gains across frequencies.",
                style = MaterialTheme.typography.bodySmall,
                color = TextMuted
            )
            
            Spacer(Modifier.height(24.dp))
            
            Row(
                modifier = Modifier.fillMaxWidth().height(120.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.Bottom
            ) {
                gains.forEachIndexed { index, gain ->
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Bottom,
                        modifier = Modifier.weight(1f)
                    ) {
                        // Max gain is +12dB, Min is -12dB. Range is 24dB.
                        val normalizedHeight = ((gain + 12f) / 24f).coerceIn(0f, 1f)
                        val heightDp = 80.dp * normalizedHeight
                        
                        Box(
                            modifier = Modifier
                                .width(12.dp)
                                .height(heightDp.coerceAtLeast(4.dp))
                                .clip(RoundedCornerShape(topStart = 4.dp, topEnd = 4.dp))
                                .background(
                                    Brush.verticalGradient(
                                        colors = listOf(Color(0xFF34D399), Color(0xFF059669))
                                    )
                                )
                        )
                        Spacer(Modifier.height(8.dp))
                        Text(
                            text = freqs[index],
                            style = MaterialTheme.typography.labelSmall.copy(fontSize = 10.sp),
                            color = TextMuted
                        )
                        Text(
                            text = "${if(gain>0) "+" else ""}${gain.toInt()}",
                            style = MaterialTheme.typography.labelSmall.copy(fontSize = 9.sp, fontWeight = FontWeight.Bold),
                            color = if(gain > 0) Color(0xFF34D399) else if(gain < 0) Color(0xFFF87171) else TextMuted
                        )
                    }
                }
            }
        }
    }
}
