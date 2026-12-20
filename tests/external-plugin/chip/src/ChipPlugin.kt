package dev.example.chips

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.ColorProducer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import dev.example.chips.generated.*
import dev.perigee.api.*
import dev.perigee.compose.*

class ChipPlugin(
    val playerView: PlayerViewBinding = PlayerViewBinding(),
) : PerigeePlugin {
    override val id = "@example/chips"
    override fun register(registrar: PlatformRegistrar) {
        registrar.component(Chip)
        registrar.component(IslandBoxBinding)
        registrar.component(playerView)
    }
}

private object Chip : ComponentBinding<ChipProps> {
    override val codec = ChipCodec
    override val id = "@example/material-chip"
    override val design = "@perigee/material"
    override val behaviors = listOf("accessible_name", "focus", "keyboard", "press")
    private const val SIDE = 12f
    private const val ICON = 16f
    private const val GAP = 8f
    private const val END = 8f
    override val metrics = mapOf("chip" to ControlMetrics(
        Edges(SIDE + ICON + GAP, END, SIDE, END), 48f, 48f,
    ))

    @Composable
    override fun Render(node: NodeScope<ChipProps>, modifier: Modifier) {
        val theme = LocalTheme.current
        val props = node.props
        val emitter = node.emitter
        Row(
            modifier
                .clip(RoundedCornerShape(24.dp))
                .drawBehind { drawRect(theme.resolve(ColorRole.Accent, ColorPart.Fill)) }
                .clickable(role = Role.Button) { emitter.emit(ChipCodec.onPress()) }
                .padding(SIDE.dp, END.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Canvas(Modifier.size(ICON.dp)) {
                val ink = theme.resolve(ColorRole.Accent, ColorPart.Ink)
                val w = size.width
                val stroke = 2.dp.toPx()
                if (props.icon == ChipIcon.Add) {
                    drawLine(ink, Offset(0f, w/2), Offset(w, w/2), stroke)
                    drawLine(ink, Offset(w/2, 0f), Offset(w/2, w), stroke)
                } else {
                    drawLine(ink, Offset(0f, w/2), Offset(w/3, w*0.8f), stroke)
                    drawLine(ink, Offset(w/3, w*0.8f), Offset(w, w*0.2f), stroke)
                }
            }
            Spacer(Modifier.width(GAP.dp))
            val style = textStyleFor(TextRecipe(TypeRole.Label, control = "chip"))
            BasicText(
                props.label,
                style = style,
                color = ColorProducer { theme.resolve(ColorRole.Accent, ColorPart.Ink) },
            )
        }
    }
}
