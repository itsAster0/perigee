package dev.perigee.compose

import androidx.compose.foundation.shape.GenericShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.Shape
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
import dev.perigee.api.BorderStyle
import dev.perigee.api.Checked
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.Live
import dev.perigee.api.RoleOverride
import dev.perigee.api.ShapeKind
import dev.perigee.api.SharedProps
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

private fun composeOrganicPath(shape: ShapeKind, size: Size, inset: Float = 0f): Path? {
    val (lobes, innerRatio, smooth) = when (shape) {
        ShapeKind.Cookie9 -> Triple(9, 0.84, 0.65)
        ShapeKind.Cookie7 -> Triple(7, 0.78, 0.68)
        ShapeKind.Sunny -> Triple(8, 0.80, 0.30)
        ShapeKind.Clover4 -> Triple(4, 0.66, 0.75)
        ShapeKind.SoftBurst -> Triple(10, 0.78, 0.35)
        ShapeKind.Cookie12 -> Triple(12, 0.84, 0.68)
        ShapeKind.Cookie4 -> Triple(4, 0.72, 0.68)
        ShapeKind.Cookie6 -> Triple(6, 0.76, 0.68)
        ShapeKind.Clover8 -> Triple(8, 0.72, 0.72)
        ShapeKind.Oval -> Triple(2, 0.68, 0.80)
        ShapeKind.Diamond -> Triple(4, 0.68, 0.25)
        ShapeKind.Pentagon -> Triple(5, 0.82, 0.35)
        ShapeKind.Gem -> Triple(6, 0.78, 0.30)
        ShapeKind.Flower -> Triple(8, 0.74, 0.75)
        ShapeKind.Burst -> Triple(12, 0.72, 0.20)
        ShapeKind.Heart -> Triple(2, 0.75, 0.65)
        ShapeKind.Rect, ShapeKind.Pill -> return null
    }
    val w = (size.width - inset * 2f).coerceAtLeast(1f)
    val h = (size.height - inset * 2f).coerceAtLeast(1f)
    val cx = size.width * 0.5f
    val cy = size.height * 0.5f
    val outer = 0.5
    val inner = outer * innerRatio
    val mid = (outer + inner) * 0.5
    val amp = (outer - inner) * 0.5
    val path = Path()
    val samples = 72
    for (i in 0 until samples) {
        val theta = (2.0 * PI * i) / samples
        val wave = cos(lobes * theta)
        val shaped = if (smooth >= 0.5) {
            wave
        } else {
            val sharp = if (wave >= 0.0) Math.pow(wave, 0.72) else -Math.pow(-wave, 0.72)
            wave * smooth * 2.0 + sharp * (1.0 - smooth * 2.0)
        }
        val r = mid + amp * shaped
        val x = cx + (r * cos(theta)).toFloat() * w
        val y = cy + (r * sin(theta)).toFloat() * h
        if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
    }
    path.close()
    return path
}

private fun composeContainerShape(props: SharedProps): Shape = when (props.shape) {
    ShapeKind.Rect -> RoundedCornerShape(
        topStart = (props.radiusTopStart ?: props.radius).dp,
        topEnd = (props.radiusTopEnd ?: props.radius).dp,
        bottomEnd = (props.radiusBottomEnd ?: props.radius).dp,
        bottomStart = (props.radiusBottomStart ?: props.radius).dp,
    )
    ShapeKind.Pill -> RoundedCornerShape(percent = 50)
    else -> GenericShape { size, _ ->
        composeOrganicPath(props.shape, size)?.let { addPath(it) }
    }
}

/** What any component can have, whoever draws it. */
internal fun Modifier.shared(props: SharedProps, theme: ThemeScope): Modifier {
    if (props === NONE || props == NONE) return this
    var result = this
    val containerShape = composeContainerShape(props)
    if (props.elevation > 0.0) result = result.shadow(props.elevation.dp, containerShape)
    if (props.opacity < 1.0) result = result.graphicsLayer { alpha = props.opacity.toFloat() }
    if (props.background != null || props.borderWidth > 0) result = result.drawBehind { decorate(props, theme) }
    if (props.clip || (props.shape != ShapeKind.Rect && props.shape != ShapeKind.Pill)) {
        result = result.clip(containerShape)
    }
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
    val organic = composeOrganicPath(props.shape, size)
    if (organic != null) {
        props.background?.let { drawPath(organic, theme.resolve(it)) }
        val border = props.borderWidth.dp.roundToPx().toFloat()
        if (border > 0f) {
            val strokePath = composeOrganicPath(props.shape, size, inset = border * 0.5f) ?: organic
            val color = props.borderColor ?: ColorValue.Role(ColorRole.Surface, ColorPart.Ink)
            drawPath(strokePath, theme.resolve(color), style = Stroke(border.coerceAtMost(size.minDimension)))
        }
        return
    }
    val radius = if (props.shape == ShapeKind.Pill) {
        size.minDimension / 2f
    } else {
        props.radius.dp.toPx().coerceAtMost(size.minDimension / 2f).coerceAtLeast(0f)
    }
    props.background?.let { drawRoundRect(theme.resolve(it), cornerRadius = CornerRadius(radius)) }
    val border = props.borderWidth.dp.roundToPx().toFloat()
    borderGeometry(size, border, radius)?.let { geometry ->
        val color = props.borderColor ?: ColorValue.Role(ColorRole.Surface, ColorPart.Ink)
        val pathEffect = if (props.borderStyle == BorderStyle.Dashed) {
            PathEffect.dashPathEffect(
                floatArrayOf(
                    props.borderDash.dp.toPx().coerceAtLeast(1f),
                    props.borderGap.dp.toPx().coerceAtLeast(1f),
                ),
                0f,
            )
        } else {
            null
        }
        drawRoundRect(
            theme.resolve(color),
            topLeft = geometry.topLeft,
            size = geometry.size,
            cornerRadius = CornerRadius(geometry.cornerRadius),
            style = Stroke(geometry.strokeWidth, pathEffect = pathEffect),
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
            RoleOverride.Tab -> role = Role.Tab
            RoleOverride.Tablist -> {}
            RoleOverride.Radio -> role = Role.RadioButton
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
