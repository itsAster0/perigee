package dev.perigee.builtins

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TriStateCheckbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.builtins.generated.CheckboxChecked
import dev.perigee.builtins.generated.CheckboxCodec
import dev.perigee.builtins.generated.CheckboxOnChangeChecked
import dev.perigee.builtins.generated.CheckboxProps
import dev.perigee.builtins.generated.ChipCodec
import dev.perigee.builtins.generated.ChipProps
import dev.perigee.builtins.generated.ChipVariant
import dev.perigee.builtins.generated.IconButtonCodec
import dev.perigee.builtins.generated.IconButtonProps
import dev.perigee.builtins.generated.IconButtonVariant
import dev.perigee.builtins.generated.IconCodec
import dev.perigee.builtins.generated.IconProps
import dev.perigee.builtins.generated.RadioCodec
import dev.perigee.builtins.generated.RadioProps
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope

private val ICON_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 24f, 24f)
private val ICON_BUTTON_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)
private val CHECKBOX_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)
private val RADIO_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)
private val CHIP_METRICS = ChipVariant.entries.associate { variant ->
    val extraEnd = if (variant == ChipVariant.Input) 30f else 16f
    val extraStart = if (variant == ChipVariant.Filter) 28f else 16f
    "chip.${variant.name.lowercase()}" to ControlMetrics(Edges(extraStart, 8f, extraEnd, 8f), 56f, 40f)
}

internal fun composeIconGlyph(name: String): String = when (name.trim().lowercase().replace('_', '-')) {
    "+", "add", "plus" -> "+"
    "minus" -> "-"
    "x", "close" -> "×"
    "check", "done" -> "✓"
    "chevron-right" -> "›"
    "chevron-down" -> "⌄"
    "chevron-up" -> "⌃"
    "arrow-left", "back" -> "←"
    "arrow-right", "forward" -> "→"
    "star" -> "★"
    "heart" -> "♥"
    "more", "more-horizontal" -> "⋯"
    "more-vertical" -> "⋮"
    "menu" -> "≡"
    else -> name.trim().take(2).ifEmpty { "•" }
}

internal object IconBinding : ComponentBinding<IconProps> {
    override val codec = IconCodec
    override val id = "@perigee/material-icon"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name")
    override val metrics = mapOf("icon" to ICON_METRICS)

    @Composable
    override fun Render(node: NodeScope<IconProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val tint = props.color?.let(theme::resolve) ?: theme.resolve(ColorRole.Surface, ColorPart.Ink)
        Box(
            modifier = modifier.semantics { props.label?.let { contentDescription = it } },
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = composeIconGlyph(props.name),
                color = tint,
                fontSize = (props.size * 0.72).toFloat().coerceIn(10f, 48f).sp,
                fontWeight = if (props.filled) FontWeight.Bold else FontWeight.Medium,
            )
        }
    }
}

internal object IconButtonBinding : ComponentBinding<IconButtonProps> {
    override val codec = IconButtonCodec
    override val id = "@perigee/material-icon-button"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = IconButtonVariant.entries.map { it.name.lowercase() }
    override val metrics = mapOf("icon_button" to ICON_BUTTON_METRICS)

    @Composable
    override fun Render(node: NodeScope<IconButtonProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val accent = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val accentInk = theme.resolve(ColorRole.Accent, ColorPart.Ink)
        val surface = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        val surfaceInk = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val bg = when (props.variant) {
            IconButtonVariant.Standard -> if (props.selected) theme.palette.tonal else surface.copy(alpha = 0f)
            IconButtonVariant.Filled -> if (props.selected) accent else theme.palette.tonal
            IconButtonVariant.Tonal -> theme.palette.tonal
            IconButtonVariant.Outlined -> if (props.selected) surfaceInk else surface.copy(alpha = 0f)
        }
        val fg = when (props.variant) {
            IconButtonVariant.Standard -> if (props.selected) theme.palette.tonalInk else surfaceInk
            IconButtonVariant.Filled -> if (props.selected) accentInk else accent
            IconButtonVariant.Tonal -> theme.palette.tonalInk
            IconButtonVariant.Outlined -> if (props.selected) surface else surfaceInk
        }
        val shape = if (props.selected) RoundedCornerShape(12.dp) else CircleShape
        val borderMod = if (props.variant == IconButtonVariant.Outlined && !props.selected) {
            Modifier.border(1.dp, theme.palette.outline, shape)
        } else {
            Modifier
        }
        Box(
            modifier = modifier
                .size(40.dp)
                .clip(shape)
                .background(bg)
                .then(borderMod)
                .semantics {
                    role = Role.Button
                    contentDescription = props.label ?: props.icon
                }
                .clickable(enabled = !props.disabled) { emitter.emit(IconButtonCodec.onPress()) },
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = composeIconGlyph(props.icon),
                color = fg.copy(alpha = if (props.disabled) 0.38f else 1f),
                fontWeight = if (props.selected) FontWeight.Bold else FontWeight.Medium,
            )
        }
    }
}

internal object CheckboxBinding : ComponentBinding<CheckboxProps> {
    override val codec = CheckboxCodec
    override val id = "@perigee/material-checkbox"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "checked", "disabled", "focus", "keyboard", "toggle")
    override val metrics = mapOf("checkbox" to CHECKBOX_METRICS)

    @Composable
    override fun Render(node: NodeScope<CheckboxProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val state = when (props.checked) {
            CheckboxChecked.Off -> ToggleableState.Off
            CheckboxChecked.On -> ToggleableState.On
            CheckboxChecked.Mixed -> ToggleableState.Indeterminate
        }
        val next = when (props.checked) {
            CheckboxChecked.Off, CheckboxChecked.Mixed -> CheckboxOnChangeChecked.On
            CheckboxChecked.On -> CheckboxOnChangeChecked.Off
        }
        TriStateCheckbox(
            state = state,
            onClick = { emitter.emit(CheckboxCodec.onChange(next)) },
            modifier = modifier.semantics { props.label?.let { contentDescription = it } },
            enabled = !props.disabled,
            colors = CheckboxDefaults.colors(
                checkedColor = theme.resolve(ColorRole.Accent, ColorPart.Fill),
                checkmarkColor = theme.resolve(ColorRole.Accent, ColorPart.Ink),
                uncheckedColor = theme.palette.outline,
            ),
        )
    }
}

internal object RadioBinding : ComponentBinding<RadioProps> {
    override val codec = RadioCodec
    override val id = "@perigee/material-radio"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "selection")
    override val metrics = mapOf("radio" to RADIO_METRICS)

    @Composable
    override fun Render(node: NodeScope<RadioProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        RadioButton(
            selected = props.selected,
            onClick = { emitter.emit(RadioCodec.onSelect()) },
            modifier = modifier.semantics { props.label?.let { contentDescription = it } },
            enabled = !props.disabled,
            colors = RadioButtonDefaults.colors(
                selectedColor = theme.resolve(ColorRole.Accent, ColorPart.Fill),
                unselectedColor = theme.palette.outline,
            ),
        )
    }
}

internal object ChipBinding : ComponentBinding<ChipProps> {
    override val codec = ChipCodec
    override val id = "@perigee/material-chip"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = ChipVariant.entries.map { it.name.lowercase() }
    override val metrics = CHIP_METRICS

    @Composable
    override fun Render(node: NodeScope<ChipProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val shape = if (props.selected) RoundedCornerShape(percent = 50) else RoundedCornerShape(8.dp)
        val bg = if (props.selected) theme.palette.tonal else theme.resolve(ColorRole.Surface, ColorPart.Fill)
        val fg = (if (props.selected) theme.palette.tonalInk else theme.resolve(ColorRole.Surface, ColorPart.Ink))
            .copy(alpha = if (props.disabled) 0.38f else 1f)
        val borderMod = if (!props.selected) Modifier.border(1.dp, theme.palette.outline.copy(alpha = 0.5f), shape) else Modifier
        Row(
            modifier = modifier
                .clip(shape)
                .background(bg)
                .then(borderMod)
                .semantics {
                    role = Role.Button
                    selected = props.selected
                    contentDescription = props.label
                }
                .clickable(enabled = !props.disabled) { emitter.emit(ChipCodec.onPress()) }
                .padding(horizontal = 12.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (props.variant == ChipVariant.Filter && props.selected) {
                Text(text = "✓", color = fg, fontWeight = FontWeight.Bold)
            } else if (!props.icon.isNullOrBlank()) {
                Text(text = composeIconGlyph(props.icon), color = fg)
            }
            Text(
                text = props.label,
                color = fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                fontWeight = if (props.selected) FontWeight.SemiBold else FontWeight.Medium,
            )
            if (props.dismissible) {
                Text(
                    text = "×",
                    color = fg,
                    modifier = Modifier.clickable(enabled = !props.disabled) { emitter.emit(ChipCodec.onDismiss()) },
                )
            }
        }
    }
}
