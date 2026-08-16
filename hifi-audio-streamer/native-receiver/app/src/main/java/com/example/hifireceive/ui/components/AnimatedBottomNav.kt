package com.example.hifireceive.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.GraphicEq
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.ShoppingBasket
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** A single tab definition for [AnimatedBottomNav]. */
data class NavItem(
    val label: String,
    val icon: ImageVector,
)

/** The default Audify tabs: Home, Search, Sound, Cart, Profile. */
val defaultNavItems = listOf(
    NavItem("Home", Icons.Outlined.Home),
    NavItem("Search", Icons.Outlined.Search),
    NavItem("Sound", Icons.Outlined.GraphicEq),
    NavItem("Cart", Icons.Outlined.ShoppingBasket),
    NavItem("Profile", Icons.Outlined.Person),
)

private val BarColor = Color(0xFF14141C)
private val InactiveIcon = Color(0xFF8A8A96)
private val PillColor = Color(0xFFFFFFFF)
private val PillContent = Color(0xFF14141C)

/**
 * Animated pill bottom navigation.
 */
@Composable
fun AnimatedBottomNav(
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
    items: List<NavItem> = defaultNavItems,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(64.dp)
            .clip(RoundedCornerShape(percent = 50))
            .background(BarColor)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        items.forEachIndexed { index, item ->
            NavTab(
                item = item,
                selected = index == selectedIndex,
                onClick = { onSelect(index) },
            )
        }
    }
}

@Composable
private fun RowScope.NavTab(
    item: NavItem,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val weight by animateFloatAsState(
        targetValue = if (selected) 2.4f else 1f,
        animationSpec = tween(durationMillis = 300, easing = FastOutSlowInEasing),
        label = "weight",
    )
    val bg by animateColorAsState(
        targetValue = if (selected) PillColor else Color.Transparent,
        animationSpec = tween(300, easing = FastOutSlowInEasing),
        label = "bg",
    )
    val iconTint by animateColorAsState(
        targetValue = if (selected) PillContent else InactiveIcon,
        animationSpec = tween(300),
        label = "tint",
    )

    Box(
        modifier = Modifier
            .weight(weight)
            .height(50.dp)
            .clip(RoundedCornerShape(percent = 50))
            .background(bg)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
            modifier = Modifier.padding(horizontal = 4.dp)
        ) {
            Icon(
                imageVector = item.icon,
                contentDescription = item.label,
                tint = iconTint,
                modifier = Modifier
                    .padding(end = if (selected) 6.dp else 0.dp)
                    .size(22.dp),
            )
            if (selected) {
                Text(
                    text = item.label,
                    color = PillContent,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                )
            }
        }
    }
}
