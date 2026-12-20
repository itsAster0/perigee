package dev.perigee.compose

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.dp
import dev.perigee.api.Checked
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.Live
import dev.perigee.api.RoleOverride
import dev.perigee.api.SharedProps

/** What any component can have, whoever draws it. */
internal fun Modifier.shared(props: SharedProps, theme: ThemeScope): Modifier {
    if (props === NONE || props == NONE) return this
    var result = this
    if (props.opacity < 1.0) result = result.graphicsLayer { alpha = props.opacity.toFloat() }
    if (props.background != null || props.borderWidth > 0) result = result.drawBehind { decorate(props, theme) }
    if (props.clip) result = result.clip(RoundedCornerShape(props.radius.dp))
    return result.accessible(props)
}

private val NONE = SharedProps()

internal data class BorderGeometry(
    val topLeft: Offset,
    val size: Size,
    val cornerRadius: Float,
    val strokeWidth: Float,
)

internal fun borderGeometry(size: Size, border: Float, radius: Float): BorderGeometry? {
    if (border <= 0f || size.width <= 0f || size.height <= 0f) return null
    val inset = border / 2f
    val clampedRadius = radius.coerceAtMost(size.minDimension / 2f).coerceAtLeast(0f)
    return BorderGeometry(
        topLeft = Offset(inset.coerceAtMost(size.width / 2f), inset.coerceAtMost(size.height / 2f)),
        size = Size((size.width - border).coerceAtLeast(0f), (size.height - border).coerceAtLeast(0f)),
        cornerRadius = (clampedRadius - inset).coerceAtLeast(0f),
        strokeWidth = border.coerceAtMost(size.minDimension),
    )
}

/** Colours are looked up here, while drawing, so a new palette composes and measures nothing. */
private fun DrawScope.decorate(props: SharedProps, theme: ThemeScope) {
    val radius = props.radius.dp.toPx().coerceAtMost(size.minDimension / 2f).coerceAtLeast(0f)
    props.background?.let { drawRoundRect(theme.resolve(it), cornerRadius = CornerRadius(radius)) }
    val border = props.borderWidth.dp.roundToPx().toFloat()
    borderGeometry(size, border, radius)?.let { geometry ->
        val color = props.borderColor ?: ColorValue.Role(ColorRole.Surface, ColorPart.Ink)
        drawRoundRect(
            theme.resolve(color),
            topLeft = geometry.topLeft,
            size = geometry.size,
            cornerRadius = CornerRadius(geometry.cornerRadius),
            style = Stroke(geometry.strokeWidth),
        )
    }
}

private fun Modifier.accessible(props: SharedProps): Modifier {
    if (props.hidden) return clearAndSetSemantics {}
    val plain = props.label == null && props.value == null && props.role == RoleOverride.Auto && !props.selected &&
        props.checked == Checked.None && !props.group && props.live == Live.Off
    if (plain) return this
    return semantics(mergeDescendants = props.group) {
        props.label?.let { contentDescription = it }
        props.value?.let { stateDescription = it }
        when (props.role) {
            RoleOverride.Button, RoleOverride.Link -> role = Role.Button
            RoleOverride.Image -> role = Role.Image
            RoleOverride.Heading -> heading()
            RoleOverride.Auto, RoleOverride.None -> {}
        }
        if (props.selected) selected = true
        when (props.checked) {
            Checked.None -> {}
            Checked.Off -> toggleableState = ToggleableState.Off
            Checked.On -> toggleableState = ToggleableState.On
            Checked.Mixed -> toggleableState = ToggleableState.Indeterminate
        }
        when (props.live) {
            Live.Off -> {}
            Live.Polite -> liveRegion = LiveRegionMode.Polite
            Live.Assertive -> liveRegion = LiveRegionMode.Assertive
        }
    }
}
