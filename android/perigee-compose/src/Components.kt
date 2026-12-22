package dev.perigee.builtins

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorProducer
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.MeasurePolicy
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsPropertyReceiver
import androidx.compose.ui.semantics.getTextLayoutResult
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.style.TextAlign as ComposeTextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.unit.constrainWidth
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.Flow
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.builtins.generated.ScrollAxis
import dev.perigee.builtins.generated.ScrollCodec
import dev.perigee.builtins.generated.ScrollProps
import dev.perigee.builtins.generated.TextAlign
import dev.perigee.builtins.generated.TextCodec
import dev.perigee.builtins.generated.TextDirection
import dev.perigee.builtins.generated.TextProps
import dev.perigee.builtins.generated.TextRole
import dev.perigee.builtins.generated.ViewCodec
import dev.perigee.builtins.generated.ViewProps
import dev.perigee.compose.Children
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.ComposeTextPort
import dev.perigee.compose.LocalTextEnvironment
import dev.perigee.compose.LocalTheme
import dev.perigee.compose.NodeScope
import dev.perigee.compose.PerigeePlugin
import dev.perigee.compose.PlatformRegistrar
import dev.perigee.compose.TextEnvironment
import dev.perigee.compose.ThemeScope
import dev.perigee.compose.annotated
import dev.perigee.compose.exactly
import dev.perigee.compose.measureAnnotated
import dev.perigee.compose.measureStyleFor
import dev.perigee.compose.overflow
import dev.perigee.compose.textStyleFor

/** Material 3 controls for the built-in components. */
class BuiltinsPlatformPlugin : PerigeePlugin {
    override val id: String = "@perigee/builtins"

    override fun register(registrar: PlatformRegistrar) {
        registrar.component(ViewBinding)
        registrar.component(TextBinding)
        registrar.component(MaterialButtonBinding)
        registrar.component(ScrollBinding)
        registrar.component(SwitchBinding)
        registrar.component(SliderBinding)
        registrar.component(ImageBinding)
        registrar.component(TextInputBinding)
        registrar.component(ListBinding)
        registrar.component(StackBinding)
        registrar.component(ScreenBinding)
        registrar.component(TabsBinding)
        registrar.component(SheetBinding)
        registrar.component(SegmentedBinding)
        registrar.component(ProgressBinding)
        registrar.component(LoadingIndicatorBinding)
        registrar.component(FloatingToolbarBinding)
        registrar.component(SplitButtonBinding)
        registrar.component(FabBinding)
        registrar.component(IconBinding)
        registrar.component(IconButtonBinding)
        registrar.component(CheckboxBinding)
        registrar.component(RadioBinding)
        registrar.component(ChipBinding)
        registrar.component(DialogBinding)
        registrar.component(SnackbarBinding)
        registrar.component(SearchBarBinding)
        registrar.component(MenuBinding)
        registrar.component(PickerBinding)
        registrar.component(NavRailBinding)
        registrar.component(PagerBinding)
        registrar.component(AppBarBinding)
        registrar.component(ButtonGroupBinding)
        registrar.component(FabMenuBinding)
        registrar.component(PdfBinding)
        registrar.component(WebBinding)
        registrar.component(CanvasBinding)
        registrar.component(OverlayBinding)
        registrar.component(CardBinding)
        registrar.component(BadgeBinding)
        registrar.component(DividerBinding)
        registrar.component(ListItemBinding)
        registrar.component(TooltipBinding)
        registrar.component(NavigationDrawerBinding)
        registrar.component(BottomAppBarBinding)
        registrar.component(CarouselBinding)
    }

    companion object {
        /** The controls that fit together. A registry that holds others too has to choose. */
        const val DESIGN: String = "@perigee/material"
    }
}

internal object ViewBinding : ComponentBinding<ViewProps> {
    override val codec = ViewCodec
    override val id = "@perigee/compose-view"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")

    @Composable
    override fun Render(node: NodeScope<ViewProps>, modifier: Modifier) {
        val emitter = node.emitter
        val press = if (emitter.handles(ViewCodec.ON_PRESS)) {
            Modifier.clickable(enabled = !node.props.disabled, role = Role.Button) { emitter.emit(ViewCodec.onPress()) }
        } else {
            Modifier
        }
        Children(node, modifier.then(press))
    }
}

internal fun TextProps.recipe() = TextRecipe(
    role = when (role) {
        TextRole.Body -> TypeRole.Body
        TextRole.Title -> TypeRole.Title
        TextRole.Label -> TypeRole.Label
        TextRole.Display -> TypeRole.Display
        TextRole.Headline -> TypeRole.Headline
    },
    size = size,
    weight = weight,
    tracking = tracking,
    leading = leading,
    direction = when (direction) {
        TextDirection.Content -> Flow.Content
        TextDirection.Ltr -> Flow.Ltr
        TextDirection.Rtl -> Flow.Rtl
    },
    tabularNums = tabularNums,
    emphasized = emphasized,
)

private val INK = ColorValue.Role(ColorRole.Surface, ColorPart.Ink)

internal fun textStyleForProps(props: TextProps, environment: TextEnvironment): TextStyle {
    val base = textStyleFor(props.recipe(), environment)
    val fontWeight = if (props.emphasized && props.weight == null) {
        androidx.compose.ui.text.font.FontWeight(((base.fontWeight?.weight ?: 400) + 150).coerceIn(500, 800))
    } else {
        base.fontWeight
    }
    return base.copy(
        fontWeight = fontWeight,
        fontFeatureSettings = if (props.tabularNums) "tnum" else base.fontFeatureSettings,
        textAlign = when (props.align) {
            TextAlign.Start -> ComposeTextAlign.Start
            TextAlign.Center -> ComposeTextAlign.Center
            TextAlign.End -> ComposeTextAlign.End
            TextAlign.Justify -> ComposeTextAlign.Justify
        },
    )
}

internal class TextStyleCache(props: TextProps, environment: TextEnvironment) {
    private var role: TextRole = props.role
    private var size: Double? = props.size
    private var weight: Int? = props.weight
    private var tracking: Double? = props.tracking
    private var leading: Double? = props.leading
    private var direction: TextDirection = props.direction
    private var align: TextAlign = props.align
    private var emphasized: Boolean = props.emphasized
    private var tabularNums: Boolean = props.tabularNums
    private var environment: TextEnvironment = environment
    private var style: TextStyle = textStyleForProps(props, environment)

    fun get(props: TextProps, environment: TextEnvironment): TextStyle {
        if (role != props.role ||
            size != props.size ||
            weight != props.weight ||
            tracking != props.tracking ||
            leading != props.leading ||
            direction != props.direction ||
            align != props.align ||
            emphasized != props.emphasized ||
            tabularNums != props.tabularNums ||
            this.environment !== environment
        ) {
            role = props.role
            size = props.size
            weight = props.weight
            tracking = props.tracking
            leading = props.leading
            direction = props.direction
            align = props.align
            emphasized = props.emphasized
            tabularNums = props.tabularNums
            this.environment = environment
            style = textStyleForProps(props, environment)
        }
        return style
    }
}

internal class TextLayoutHolder {
    var result: TextLayoutResult? = null
}

internal fun canUseCachedText(hasSpanColors: Boolean, align: TextAlign, port: ComposeTextPort?): Boolean =
    !hasSpanColors && align == TextAlign.Start && port != null

internal fun SemanticsPropertyReceiver.applyTextSemantics(
    text: AnnotatedString,
    layout: () -> TextLayoutResult?,
) {
    this.text = text
    getTextLayoutResult { out ->
        val current = layout() ?: return@getTextLayoutResult false
        out.add(current)
        true
    }
}

internal object TextBinding : ComponentBinding<TextProps> {
    override val codec = TextCodec
    override val id = "@perigee/compose-text"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name")

    @Composable
    override fun Render(node: NodeScope<TextProps>, modifier: Modifier) {
        val props = node.props
        val theme = LocalTheme.current
        val environment = LocalTextEnvironment.current()
        val spans = props.text.spans
        val hasSpanColors = remember(spans) {
            var colored = false
            for (i in spans.indices) {
                if (spans[i].color != null) {
                    colored = true
                    break
                }
            }
            colored
        }
        val text = if (hasSpanColors) {
            annotated(spans, theme::resolve)
        } else {
            remember(spans) { measureAnnotated(spans) }
        }
        val port = environment.port
        if (canUseCachedText(hasSpanColors, props.align, port)) {
            val activePort = port!!
            val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
            val recipe = remember(
                props.role, props.size, props.weight, props.tracking, props.leading, props.direction, props.tabularNums, props.emphasized,
            ) { props.recipe() }
            val style = remember(recipe, environment) { measureStyleFor(recipe, environment) }
            val holder = remember { TextLayoutHolder() }
            val measurePolicy = remember(
                activePort, environment, spans, recipe, props.ellipsis, props.maxLines, rtl, text, style,
            ) {
                MeasurePolicy { _, constraints ->
                    val layoutResult = activePort.resolveForDraw(
                        environment = environment,
                        spans = spans,
                        recipe = recipe,
                        ellipsis = props.ellipsis,
                        maxLines = props.maxLines,
                        rtl = rtl,
                        constraints = constraints,
                        annotated = text,
                        style = style,
                    )
                    holder.result = layoutResult
                    layout(
                        constraints.constrainWidth(layoutResult.size.width),
                        constraints.constrainHeight(layoutResult.size.height),
                    ) {}
                }
            }
            val colorValue = props.color ?: INK
            val drawModifier = remember(measurePolicy, theme, colorValue) {
                Modifier.drawBehind {
                    val layoutResult = holder.result ?: return@drawBehind
                    drawText(layoutResult, color = theme.resolve(colorValue))
                }
            }
            val semanticsModifier = remember(text, holder) {
                Modifier.semantics {
                    applyTextSemantics(text) { holder.result }
                }
            }
            Layout(
                modifier = modifier.then(semanticsModifier).then(drawModifier),
                measurePolicy = measurePolicy,
            )
            return
        }
        val styleCache = remember { TextStyleCache(props, environment) }
        val style = styleCache.get(props, environment)
        BasicText(
            text = text,
            modifier = modifier,
            style = style,
            overflow = overflow(props.ellipsis),
            maxLines = props.maxLines ?: Int.MAX_VALUE,
            // Asked while drawing.
            color = ColorProducer { theme.resolve(props.color ?: INK) },
        )
    }
}

private fun PaddingValues.metrics(minWidth: Dp, minHeight: Dp) = ControlMetrics(
    Edges(
        calculateStartPadding(LayoutDirection.Ltr).value, calculateTopPadding().value,
        calculateEndPadding(LayoutDirection.Ltr).value, calculateBottomPadding().value,
    ),
    minWidth.value, minHeight.value,
)

/** The metric that the descriptor names for a variant. */
internal fun ButtonVariant.metric() = "button.${name.lowercase()}"

internal fun ButtonVariant.recipe() = TextRecipe(TypeRole.Label, control = metric())

internal object MaterialButtonBinding : ComponentBinding<ButtonProps> {
    override val codec = ButtonCodec
    override val id = "@perigee/material-button"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = ButtonVariant.entries.map { it.name.lowercase() }

    private fun padding(variant: ButtonVariant) =
        if (variant == ButtonVariant.Plain) ButtonDefaults.TextButtonContentPadding else ButtonDefaults.ContentPadding

    override val metrics = ButtonVariant.entries.associate {
        it.metric() to padding(it).metrics(ButtonDefaults.MinWidth, ButtonDefaults.MinHeight)
    }

    @Composable
    override fun Render(node: NodeScope<ButtonProps>, modifier: Modifier) {
        val props = node.props
        val emitter = node.emitter
        val environment = LocalTextEnvironment.current()
        val look = look(props, LocalTheme.current)
        // The engine has decided the size. The touch area still reaches beyond a small button.
        CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
            Button(
                onClick = { emitter.emit(ButtonCodec.onPress()) },
                modifier = modifier,
                enabled = !props.disabled,
                colors = ButtonDefaults.buttonColors(containerColor = look.fill, contentColor = look.ink),
                elevation = null,
                border = look.border?.let {
                    BorderStroke(ButtonDefaults.outlinedButtonBorder(enabled = !props.disabled).width, it)
                },
                contentPadding = padding(props.variant),
            ) {
                Text(props.label, style = remember(props.variant, environment) {
                    textStyleFor(props.variant.recipe(), environment)
                })
            }
        }
    }
}

internal class ButtonLook(val fill: Color, val ink: Color, val border: Color?)

internal fun look(props: ButtonProps, theme: ThemeScope): ButtonLook {
    val role = if (props.destructive) ColorRole.Critical else ColorRole.Accent
    val fill = theme.resolve(role, ColorPart.Fill)
    val ink = theme.resolve(role, ColorPart.Ink)
    val palette = theme.palette
    if (props.checked && !props.destructive && props.variant != ButtonVariant.Filled) {
        return ButtonLook(fill, ink, null)
    }
    return when (props.variant) {
        ButtonVariant.Filled -> ButtonLook(fill, ink, null)
        ButtonVariant.Tonal -> when {
            // A theme gives one pair for each role, so use it as it is.
            theme.overrides(role) -> ButtonLook(fill, ink, null)
            props.destructive -> ButtonLook(palette.criticalTonal, palette.criticalTonalInk, null)
            else -> ButtonLook(palette.tonal, palette.tonalInk, null)
        }
        ButtonVariant.Outlined -> ButtonLook(Color.Transparent, fill, palette.outline)
        ButtonVariant.Plain -> ButtonLook(Color.Transparent, fill, null)
    }
}

internal object ScrollBinding : ComponentBinding<ScrollProps> {
    override val codec = ScrollCodec
    override val id = "@perigee/compose-scroll"
    override val design = BuiltinsPlatformPlugin.DESIGN
    override val behaviors = listOf("scroll")

    @Composable
    override fun Render(node: NodeScope<ScrollProps>, modifier: Modifier) {
        // The platform owns the offset. It belongs to the node, so a repair keeps it.
        val state = rememberScrollState()
        val emitter = node.emitter
        val density = LocalDensity.current.density.coerceAtLeast(0.01f).toDouble()
        val axis = node.props.axis
        LaunchedEffect(state, emitter, axis, density) {
            if (!emitter.handles(ScrollCodec.ON_SCROLL)) return@LaunchedEffect
            var prev = state.value
            snapshotFlow { state.value }.collect { current ->
                if (current != prev) {
                    val delta = (current - prev) / density
                    prev = current
                    val pos = current / density
                    if (axis == ScrollAxis.Vertical) {
                        emitter.emit(ScrollCodec.onScroll(0.0, pos, 0.0, delta))
                    } else {
                        emitter.emit(ScrollCodec.onScroll(pos, 0.0, delta, 0.0))
                    }
                }
            }
        }
        val scroll = when (axis) {
            ScrollAxis.Vertical -> Modifier.verticalScroll(state)
            ScrollAxis.Horizontal -> Modifier.horizontalScroll(state)
        }
        val extent = Modifier.layout { measurable, constraints ->
            val content = node.contentSize
            val width = content?.width ?: constraints.minWidth
            val height = content?.height ?: constraints.minHeight
            val placeable = measurable.measure(exactly(width, height))
            layout(width, height) { placeable.place(0, 0) }
        }
        Children(node, modifier.then(scroll).then(extent))
    }
}
