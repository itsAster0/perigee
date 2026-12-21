package dev.perigee.builtins

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlLabel
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.AppBarCodec
import dev.perigee.builtins.generated.AppBarProps
import dev.perigee.builtins.generated.AppBarSize
import dev.perigee.builtins.generated.ButtonGroupCodec
import dev.perigee.builtins.generated.ButtonGroupProps
import dev.perigee.builtins.generated.FabMenuCodec
import dev.perigee.builtins.generated.FabMenuProps
import dev.perigee.builtins.generated.FabMenuVariant
import dev.perigee.compose.Children
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import dev.perigee.compose.textStyleFor

private fun pipeList(raw: String): List<String> =
    if (raw.isBlank()) emptyList() else raw.split('|').map(String::trim)

// --- AppBar (`@perigee/app-bar`) ---

/** Heights, title and subtitle type and space under the text of the small, medium and large bars. */
private class AppBarSpec(
    val height: Float,
    val subtitleHeight: Float,
    val title: ControlLabel,
    val subtitle: ControlLabel,
    val bottomPadding: Float?,
)

private val APP_BAR_SPECS = mapOf(
    AppBarSize.Small to AppBarSpec(
        64f, 64f, ControlLabel(22f, 28f, 0f, 400), ControlLabel(12f, 16f, 0.5f, 500), null,
    ),
    AppBarSize.Medium to AppBarSpec(
        112f, 136f, ControlLabel(28f, 36f, 0f, 400), ControlLabel(14f, 20f, 0.1f, 500), 24f,
    ),
    AppBarSize.Large to AppBarSpec(
        120f, 152f, ControlLabel(36f, 44f, 0f, 400), ControlLabel(16f, 24f, 0.15f, 500), 28f,
    ),
)

private fun appBarKey(size: AppBarSize, subtitle: Boolean): String =
    "app_bar.${size.name.lowercase()}" + if (subtitle) ".subtitle" else ""

internal val APP_BAR_METRICS: Map<String, ControlMetrics> = buildMap {
    for ((size, spec) in APP_BAR_SPECS) {
        for (withSubtitle in listOf(false, true)) {
            val height = if (withSubtitle) spec.subtitleHeight else spec.height
            val sub = if (withSubtitle) spec.subtitle.lineHeightSp else 0f
            val (top, bottom) = when (val pad = spec.bottomPadding) {
                null -> ((height - spec.title.lineHeightSp - sub) / 2f).let { it to it + sub }
                else -> (height - pad - sub - spec.title.lineHeightSp) to pad + sub
            }
            put(appBarKey(size, withSubtitle), ControlMetrics(Edges(16f, top, 16f, bottom), 0f, height, spec.title))
        }
    }
}

internal object AppBarBinding : ComponentBinding<AppBarProps> {
    override val codec = AppBarCodec
    override val id = "@perigee/material-app-bar"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "toolbar")
    override val metrics = APP_BAR_METRICS

    @Composable
    override fun Render(node: NodeScope<AppBarProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val spec = APP_BAR_SPECS.getValue(props.size)
        val subtitle = props.subtitle.takeIf(String::isNotBlank)
        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val fill = if (props.scrolled) {
            theme.resolve(ColorRole.SurfaceContainer, ColorPart.Fill)
        } else {
            theme.resolve(ColorRole.Surface, ColorPart.Fill)
        }
        val labels = pipeList(props.actionLabels)
        val actions = pipeList(props.actions).filter(String::isNotEmpty)
        val titleStyle = textStyleFor(TextRecipe(TypeRole.Title, control = appBarKey(props.size, subtitle != null)))
        val small = spec.bottomPadding == null

        @Composable
        fun Slot(icon: String, label: String, onClick: () -> Unit) {
            Box(
                modifier = Modifier
                    .size(48.dp)
                    .clip(CircleShape)
                    .semantics {
                        role = Role.Button
                        contentDescription = label.ifBlank { icon }
                    }
                    .clickable(onClick = onClick),
                contentAlignment = Alignment.Center,
            ) {
                Text(text = composeIconGlyph(icon), color = ink, fontSize = 20.sp)
            }
        }

        @Composable
        fun Title(modifier: Modifier) {
            Column(modifier) {
                Text(
                    text = props.title,
                    style = titleStyle,
                    color = ink,
                    maxLines = props.titleLines.coerceIn(1, 3),
                    overflow = TextOverflow.Ellipsis,
                    textAlign = if (props.centered) TextAlign.Center else TextAlign.Start,
                    modifier = Modifier.fillMaxWidth().semantics { heading() },
                )
                if (subtitle != null) {
                    Text(
                        text = subtitle,
                        color = ink.copy(alpha = 0.72f),
                        fontSize = spec.subtitle.sizeSp.sp,
                        lineHeight = spec.subtitle.lineHeightSp.sp,
                        fontWeight = FontWeight(spec.subtitle.weight),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        textAlign = if (props.centered) TextAlign.Center else TextAlign.Start,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }

        Column(modifier.background(fill)) {
            Row(
                modifier = Modifier.fillMaxWidth().height(64.dp).padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (props.navigation.isNotBlank()) {
                    Slot(props.navigation, props.navigationLabel) { node.emitter.emit(AppBarCodec.onNavigate()) }
                }
                if (small) {
                    Title(Modifier.weight(1f).padding(horizontal = 12.dp))
                } else {
                    Spacer(Modifier.weight(1f))
                }
                actions.forEachIndexed { index, icon ->
                    Slot(icon, labels.getOrElse(index) { "" }) { node.emitter.emit(AppBarCodec.onAction(index)) }
                }
            }
            if (!small) {
                Spacer(Modifier.weight(1f))
                Title(Modifier.padding(start = 16.dp, end = 16.dp, bottom = spec.bottomPadding.dp))
            }
        }
    }
}

// --- ButtonGroup (`@perigee/button-group`) ---

/**
 * A row of buttons placed by the engine. This renderer clips what doesn't fit and keeps each
 * button's own shape; the View renderer draws connected shapes and the overflow button.
 */
internal object ButtonGroupBinding : ComponentBinding<ButtonGroupProps> {
    override val codec = ButtonGroupCodec
    override val id = "@perigee/material-button-group"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "toolbar")

    @Composable
    override fun Render(node: NodeScope<ButtonGroupProps>, modifier: Modifier) {
        Children(node, modifier.clipToBounds())
    }
}

// --- FabMenu (`@perigee/fab-menu`) ---

internal val FAB_MENU_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 56f, 56f)

internal object FabMenuBinding : ComponentBinding<FabMenuProps> {
    override val codec = FabMenuCodec
    override val id = "@perigee/material-fab-menu"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "menu", "press", "toggle")
    override val metrics = mapOf("fab_menu" to FAB_MENU_METRICS)

    @Composable
    override fun Render(node: NodeScope<FabMenuProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val accent = when (props.variant) {
            FabMenuVariant.Primary -> ColorRole.Accent
            FabMenuVariant.Secondary -> ColorRole.Secondary
            FabMenuVariant.Tertiary -> ColorRole.Tertiary
        }
        val container = theme.palette.tonal
        val onContainer = theme.palette.tonalInk
        val items = pipeList(props.items).filter(String::isNotEmpty)
        val icons = pipeList(props.icons)
        val shape = if (props.open) CircleShape else RoundedCornerShape(16.dp)
        Box(
            modifier = modifier
                .shadow(6.dp, shape)
                .clip(shape)
                .background(if (props.open) theme.resolve(accent, ColorPart.Fill) else container)
                .semantics {
                    role = Role.Button
                    contentDescription = props.label.ifBlank { if (props.open) "close" else props.icon }
                }
                .clickable { node.emitter.emit(FabMenuCodec.onToggle(!props.open)) },
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = composeIconGlyph(if (props.open) "close" else props.icon),
                color = if (props.open) theme.resolve(accent, ColorPart.Ink) else onContainer,
                fontSize = 22.sp,
            )
        }
        if (props.open && items.isNotEmpty()) {
            val rowPx = with(androidx.compose.ui.platform.LocalDensity.current) { (56.dp * items.size + 4.dp * (items.size - 1) + 8.dp).roundToPx() }
            Popup(alignment = Alignment.TopEnd, offset = IntOffset(0, -rowPx)) {
                Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    items.forEachIndexed { index, label ->
                        Row(
                            modifier = Modifier
                                .height(56.dp)
                                .shadow(6.dp, CircleShape)
                                .clip(CircleShape)
                                .background(container)
                                .clickable { node.emitter.emit(FabMenuCodec.onSelect(label, index)) }
                                .padding(horizontal = 24.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            icons.getOrNull(index)?.takeIf(String::isNotEmpty)?.let {
                                Text(text = composeIconGlyph(it), color = onContainer, fontSize = 20.sp)
                                Spacer(Modifier.size(8.dp))
                            }
                            Text(text = label, color = onContainer, fontSize = 16.sp, fontWeight = FontWeight.Medium, maxLines = 1)
                        }
                    }
                }
            }
        }
    }
}
