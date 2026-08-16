package com.audify.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.Percent
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.ShoppingBasket
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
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

/** The default Audify tabs: Home, Search, Offers, Cart, Profile. */
val defaultNavItems = listOf(
    NavItem("Home", Icons.Outlined.Home),
    NavItem("Search", Icons.Outlined.Search),
    NavItem("Offers", Icons.Outlined.Percent),
    NavItem("Cart", Icons.Outlined.ShoppingBasket),
    NavItem("Profile", Icons.Outlined.Person),
)

private val BarColor = Color(0xFF14141C)
private val InactiveIcon = Color(0xFF8A8A96)
private val PillColor = Color(0xFFFFFFFF)
private val PillContent = Color(0xFF14141C)

/**
 * Animated pill bottom navigation. The selected item expands into a white
 * pill with an icon + label while the rest collapse to muted icons.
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
            val selected = index == selectedIndex
            // Selected item claims more space; others share the remainder.
            val weight by animateFloatAsState(
                targetValue = if (selected) 2.4f else 1f,
                animationSpec = tween(durationMillis = 350, easing = FastOutSlowInEasing),
                label = "weight",
            )
            NavTab(
                item = item,
                selected = selected,
                onClick = { onSelect(index) },
                modifier = Modifier.weight(weight),
            )
        }
    }
}

@Composable
private fun NavTab(
    item: NavItem,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val bg by animateColorAsState(
        targetValue = if (selected) PillColor else Color.Transparent,
        animationSpec = tween(350, easing = FastOutSlowInEasing),
        label = "bg",
    )
    val iconTint by animateColorAsState(
        targetValue = if (selected) PillContent else InactiveIcon,
        animationSpec = tween(350),
        label = "tint",
    )

    Box(
        modifier = modifier
            .height(48.dp)
            .clip(RoundedCornerShape(percent = 50))
            .background(bg)
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Icon(
                imageVector = item.icon,
                contentDescription = item.label,
                tint = iconTint,
                modifier = Modifier
                    .padding(end = if (selected) 8.dp else 0.dp)
                    .width(22.dp)
                    .height(22.dp),
            )
            AnimatedVisibility(
                visible = selected,
                enter = fadeIn(tween(250)) + expandHorizontally(tween(300, easing = FastOutSlowInEasing)),
                exit = fadeOut(tween(150)) + shrinkHorizontally(tween(250)),
            ) {
                Text(
                    text = item.label,
                    color = PillContent,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                )
            }
        }
    }
}
