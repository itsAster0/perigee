package dev.example.chips

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.ColorProducer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import dev.example.chips.generated.IslandBoxCodec
import dev.example.chips.generated.IslandBoxProps
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.PxSize
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import kotlin.math.max

/**
 * External island control demonstrating asynchronous self-measurement using only public
 * [NodeScope.reportSize] and [NodeScope.measureRev]. Measures intrinsic content without echoing
 * placement rects, and preserves measurement across paint-only `accent` updates.
 */
object IslandBoxBinding : ComponentBinding<IslandBoxProps> {
    override val codec = IslandBoxCodec
    override val id = "@example/material-island-box"
    override val design = "@perigee/material"
    override val behaviors = listOf("accessible_name", "press")

    private const val MIN_WIDTH_PX = 120
    private const val BASE_HEIGHT_PX = 48
    private const val CHAR_WIDTH_PX = 9
    private const val HORIZONTAL_PAD_PX = 24
    private const val TAG_EXTRA_HEIGHT_PX = 12

    /** Computes intrinsic pixel dimensions purely from layout-affecting props. */
    fun measureIntrinsic(props: IslandBoxProps): PxSize {
        val width = max(MIN_WIDTH_PX, HORIZONTAL_PAD_PX + props.text.length * CHAR_WIDTH_PX)
        val height = BASE_HEIGHT_PX + if (props.versionTag > 0) TAG_EXTRA_HEIGHT_PX else 0
        return PxSize(width, height)
    }

    @Composable
    override fun Render(node: NodeScope<IslandBoxProps>, modifier: Modifier) {
        val theme = LocalTheme.current
        val props = node.props
        val emitter = node.emitter
        val measureRev = node.measureRev

        // Keyed only on layout-relevant inputs (measureRev, text, versionTag); paint-only `accent`
        // changes do not trigger re-measurement or re-reporting, and placed rects are never echoed.
        LaunchedEffect(measureRev, props.text, props.versionTag) {
            if (measureRev != null) {
                val measured = measureIntrinsic(props)
                node.reportSize(measured.width, measured.height)
            }
        }

        Box(
            modifier
                .clip(RoundedCornerShape(12.dp))
                .drawBehind {
                    val fill = props.accent?.let(theme::resolve)
                        ?: theme.resolve(ColorRole.Accent, ColorPart.Fill)
                    drawRect(fill)
                }
                .clickable(role = Role.Button) { emitter.emit(IslandBoxCodec.onPress()) }
                .padding(horizontal = 12.dp, vertical = 8.dp),
            contentAlignment = Alignment.Center,
        ) {
            BasicText(
                text = props.text,
                color = ColorProducer { theme.resolve(ColorRole.Accent, ColorPart.Ink) },
            )
        }
    }
}
