package dev.perigee.builtins

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.ColorProducer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.LocalTextEnvironment
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import dev.perigee.compose.PerigeePlugin
import dev.perigee.compose.PlatformRegistrar
import dev.perigee.compose.textStyleFor

/** A second button, without Material. It shows that an app can replace one control and keep the rest. */
class FoundationButtonPlugin : PerigeePlugin {
    companion object { const val BUTTON: String = "@perigee/foundation-button" }
    override val id: String = "@perigee/foundation"
    override fun register(registrar: PlatformRegistrar) = registrar.component(FoundationButtonBinding)
}

internal object FoundationButtonBinding : ComponentBinding<ButtonProps> {
    override val codec = ButtonCodec
    override val id = FoundationButtonPlugin.BUTTON
    override val design = "@perigee/foundation"
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = ButtonVariant.entries.map { it.name.lowercase() }

    private val SIDES = 16.dp
    private val ENDS = 10.dp
    private val SHAPE = RoundedCornerShape(8.dp)

    override val metrics = ButtonVariant.entries.associate {
        it.metric() to ControlMetrics(Edges(SIDES.value, ENDS.value, SIDES.value, ENDS.value), 48f, 48f)
    }

    @Composable
    override fun Render(node: NodeScope<ButtonProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val theme = LocalTheme.current
        val environment = LocalTextEnvironment.current()
        val source = remember { MutableInteractionSource() }
        val pressed by source.collectIsPressedAsState()
        val focused by source.collectIsFocusedAsState()
        val fade = if (props.disabled) 0.38f else if (pressed) 0.8f else 1f
        val border = when {
            focused -> Modifier.border(3.dp, theme.palette.surfaceInk, SHAPE)
            props.variant == ButtonVariant.Outlined -> Modifier.border(1.dp, theme.palette.outline, SHAPE)
            else -> Modifier
        }
        Box(
            modifier
                .clip(SHAPE)
                .drawBehind { look(props, theme).fill.let { drawRect(it, alpha = it.alpha * fade) } }
                .then(border)
                .clickable(source, indication = null, enabled = !props.disabled, role = Role.Button) {
                    emitter.emit(ButtonCodec.onPress())
                }
                .padding(SIDES, ENDS),
            contentAlignment = Alignment.Center,
        ) {
            BasicText(
                props.label,
                style = remember(props.variant, environment) { textStyleFor(props.variant.recipe(), environment) },
                color = ColorProducer { look(props, theme).ink.let { it.copy(alpha = it.alpha * fade) } },
            )
        }
    }
}
