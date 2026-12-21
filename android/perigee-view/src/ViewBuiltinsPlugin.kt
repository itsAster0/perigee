package dev.perigee.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.animation.LinearInterpolator
import android.widget.OverScroller
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.SharedProps
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ButtonShape
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.builtins.generated.ScrollAxis
import dev.perigee.builtins.generated.ScrollCodec
import dev.perigee.builtins.generated.ScrollContentInset
import dev.perigee.builtins.generated.ScrollProps
import dev.perigee.builtins.generated.TextCodec
import dev.perigee.builtins.generated.TextProps
import dev.perigee.builtins.generated.ViewCodec
import dev.perigee.builtins.generated.ViewProps
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Pure Android View built-in controls for all 30 standard Perigee components (zero Compose, zero Material).
 * Uses the exact same public [PerigeeViewPlugin] / [ViewComponentBinding] API as external plugins.
 */
class ViewBuiltinsPlugin : PerigeeViewPlugin {
    override val id: String = "@perigee/view-builtins"

    override fun register(registrar: ViewPlatformRegistrar) {
        registrar.component(ViewBoxBinding)
        registrar.component(ViewTextBinding)
        registrar.component(ViewButtonBinding)
        registrar.component(ViewScrollBinding)
        registrar.component(ViewImageBinding)
        registrar.component(ViewSwitchBinding)
        registrar.component(ViewSliderBinding)
        registrar.component(ViewTextInputBinding)
        registrar.component(ViewListBinding)
        registrar.component(ViewStackBinding)
        registrar.component(ViewScreenBinding)
        registrar.component(ViewTabsBinding)
        registrar.component(ViewSheetBinding)
        registrar.component(ViewSegmentedBinding)
        registrar.component(ViewProgressBinding)
        registrar.component(ViewLoadingIndicatorBinding)
        registrar.component(ViewFloatingToolbarBinding)
        registrar.component(ViewSplitButtonBinding)
        registrar.component(ViewFabBinding)
        registrar.component(ViewIconBinding)
        registrar.component(ViewIconButtonBinding)
        registrar.component(ViewCheckboxBinding)
        registrar.component(ViewRadioBinding)
        registrar.component(ViewChipBinding)
        registrar.component(ViewDialogBinding())
        registrar.component(ViewSnackbarBinding())
        registrar.component(ViewSearchBarBinding())
        registrar.component(ViewMenuBinding())
        registrar.component(ViewPickerBinding())
        registrar.component(ViewNavRailBinding())
    }

    companion object {
        const val DESIGN: String = "android-view"
        const val VIEW: String = "@perigee/view-box"
        const val TEXT: String = "@perigee/view-text"
        const val BUTTON: String = "@perigee/view-button"
        const val SCROLL: String = "@perigee/view-scroll"
        const val IMAGE: String = "@perigee/view-image"
        const val SWITCH: String = "@perigee/view-switch"
        const val SLIDER: String = "@perigee/view-slider"
        const val TEXT_INPUT: String = "@perigee/view-text-input"
        const val LIST: String = "@perigee/view-list"
        const val STACK: String = "@perigee/view-stack"
        const val SCREEN: String = "@perigee/view-screen"
        const val TABS: String = "@perigee/view-tabs"
        const val SHEET: String = "@perigee/view-sheet"
        const val SEGMENTED: String = "@perigee/view-segmented"
        const val PROGRESS: String = "@perigee/view-progress"
        const val LOADING_INDICATOR: String = "@perigee/view-loading-indicator"
        const val FLOATING_TOOLBAR: String = "@perigee/view-floating-toolbar"
        const val SPLIT_BUTTON: String = "@perigee/view-split-button"
        const val FAB: String = "@perigee/view-fab"
        const val ICON: String = "@perigee/view-icon"
        const val ICON_BUTTON: String = "@perigee/view-icon-button"
        const val CHECKBOX: String = "@perigee/view-checkbox"
        const val RADIO: String = "@perigee/view-radio"
        const val CHIP: String = "@perigee/view-chip"
        const val DIALOG: String = "@perigee/view-dialog"
        const val SNACKBAR: String = "@perigee/view-snackbar"
        const val SEARCH_BAR: String = "@perigee/view-search-bar"
        const val MENU: String = "@perigee/view-menu"
        const val PICKER: String = "@perigee/view-picker"
        const val NAV_RAIL: String = "@perigee/view-nav-rail"
    }
}

internal fun ButtonVariant.metricKey(): String = "button.${name.lowercase()}"

internal fun ButtonVariant.textRecipe(): TextRecipe = TextRecipe(TypeRole.Label, control = metricKey())

internal data class ViewButtonColors(val fill: Int, val ink: Int, val border: Int?)

internal fun resolveButtonColors(props: ButtonProps, theme: ViewTheme): ViewButtonColors {
    val role = if (props.destructive) ColorRole.Critical else ColorRole.Accent
    val fill = theme.resolve(role, ColorPart.Fill)
    val ink = theme.resolve(role, ColorPart.Ink)
    val palette = theme.palette
    return when (props.variant) {
        ButtonVariant.Filled -> ViewButtonColors(fill, ink, null)
        ButtonVariant.Tonal -> when {
            theme.overrides(role) -> ViewButtonColors(fill, ink, null)
            props.destructive -> ViewButtonColors(palette.criticalTonal, palette.criticalTonalInk, null)
            else -> ViewButtonColors(palette.tonal, palette.tonalInk, null)
        }
        ButtonVariant.Outlined -> ViewButtonColors(0x00000000, fill, palette.outline)
        ButtonVariant.Plain -> ViewButtonColors(0x00000000, fill, null)
    }
}

private val DEFAULT_INK = ColorValue.Role(ColorRole.Surface, ColorPart.Ink)

/**
 * Applies click listener and clickability in the exact order Android `View.java` requires:
 * `View.setOnClickListener` unconditionally calls `setClickable(true)` even when passed `null`,
 * so `setClickable` MUST always be invoked *after* `setOnClickListener`.
 */
internal fun applyClickActionOrder(
    clickable: Boolean,
    hasAction: Boolean,
    setListener: (Boolean) -> Unit,
    setClickable: (Boolean) -> Unit,
) {
    if (clickable && hasAction) {
        setListener(true)
        setClickable(true)
    } else {
        setListener(false)
        setClickable(false)
    }
}

internal fun View.bindClickAction(clickable: Boolean, action: (() -> Unit)?) {
    applyClickActionOrder(
        clickable = clickable,
        hasAction = action != null,
        setListener = { attach ->
            if (attach && action != null) {
                setOnClickListener { action() }
            } else {
                setOnClickListener(null)
            }
        },
        setClickable = { value -> isClickable = value },
    )
}

/** Retained View for `@perigee/view`: box decoration, clip, tap press and TalkBack accessibility. */
open class PerigeeBoxView(context: Context) : PerigeeCanvasGroup(context) {
    private var pressHandler: (() -> Unit)? = null

    fun bindBox(node: ViewNodeScope<ViewProps>) {
        val props = node.props
        val shared = node.shared
        val clickable = node.emitter.handles(ViewCodec.ON_PRESS)
        isEnabled = !props.disabled
        applySharedStyle(shared, node.theme, node.density)
        if (clickable && !props.disabled) {
            pressHandler = { node.emit(ViewCodec.onPress()) }
            bindClickAction(clickable = true) { pressHandler?.invoke() }
        } else {
            pressHandler = null
            bindClickAction(clickable = false, action = null)
        }
        val a11y = resolveAccessibilityMetadata(
            shared = shared,
            defaultRoleClassName = if (clickable) "android.widget.Button" else null,
            interactive = clickable,
            enabled = !props.disabled,
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
    }
}

internal object ViewBoxBinding : ViewComponentBinding<ViewProps> {
    override val codec = ViewCodec
    override val id = ViewBuiltinsPlugin.VIEW
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")

    override fun createView(context: Context): View = PerigeeBoxView(context)

    override fun updateView(view: View, node: ViewNodeScope<ViewProps>) {
        (view as PerigeeBoxView).bindBox(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ViewProps>) {
        (view as PerigeeBoxView).refreshSharedPalette()
    }
}

/**
 * Retained text view that draws the exact engine-measured [android.text.StaticLayout] or
 * [android.text.BoringLayout] from [ViewTextLayoutCache] directly onto [Canvas] with zero
 * duplicate measurement, and re-tints via `invalidate()` alone on palette switches.
 */
class PerigeeTextView(context: Context) : View(context) {
    private var props: TextProps = TextCodec.initial
    private var sharedProps: SharedProps = SharedProps()
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var textEnv: ViewTextEnvironment? = null
    private var hostDensity: Float = 1f
    private var hostRtl: Boolean = false
    private val decoration = BoxDecorationPainter()

    // Cached layout reference for the current width so repeated draws need zero map lookups too.
    private var cachedLayout: Layout? = null
    private var cachedLayoutWidth: Int = -1
    private var cachedSpansColored: Boolean = false

    var relayoutCount: Long = 0L
        private set

    var invalidateCount: Long = 0L
        private set

    override fun requestLayout() {
        relayoutCount += 1L
        super.requestLayout()
    }

    override fun invalidate() {
        invalidateCount += 1L
        super.invalidate()
    }

    fun bindText(node: ViewNodeScope<TextProps>) {
        val nextProps = node.props
        val nextEnv = node.textEnvironment
        val nextRtl = node.rtl
        val geometryChanged = props.text != nextProps.text ||
            props.role != nextProps.role ||
            props.size != nextProps.size ||
            props.weight != nextProps.weight ||
            props.tracking != nextProps.tracking ||
            props.leading != nextProps.leading ||
            props.align != nextProps.align ||
            props.direction != nextProps.direction ||
            props.maxLines != nextProps.maxLines ||
            props.ellipsis != nextProps.ellipsis ||
            props.emphasized != nextProps.emphasized ||
            props.tabularNums != nextProps.tabularNums ||
            textEnv !== nextEnv ||
            hostRtl != nextRtl

        props = nextProps
        sharedProps = node.shared
        themeScope = node.theme
        textEnv = nextEnv
        hostDensity = node.density
        hostRtl = nextRtl

        if (geometryChanged) {
            cachedLayout = null
            cachedLayoutWidth = -1
            cachedSpansColored = props.text.spans.any { it.color != null }
        }

        val targetAlpha = sharedProps.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha

        val a11y = resolveAccessibilityMetadata(
            shared = sharedProps,
            defaultLabel = props.text.plain.takeIf { it.isNotEmpty() },
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
        invalidate()
    }

    /** Palette-only update: drops only colored-span overlay cache and calls `invalidate()` (zero relayout). */
    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        if (cachedSpansColored) {
            cachedLayout = null
            cachedLayoutWidth = -1
        }
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width
        val h = height
        if (w <= 0 || h <= 0) return

        decoration.drawBackground(canvas, w.toFloat(), h.toFloat(), sharedProps, themeScope, hostDensity)

        val save = if (sharedProps.clip) {
            canvas.save().also { decoration.applyClip(canvas, w.toFloat(), h.toFloat(), sharedProps, hostDensity) }
        } else {
            -1
        }

        val layout = resolveDrawLayout(w)
        if (layout != null) {
            val ink = themeScope.resolve(props.color ?: DEFAULT_INK)
            layout.paint.color = ink
            layout.draw(canvas)
        }

        if (save >= 0) {
            canvas.restoreToCount(save)
        }
        decoration.drawBorder(canvas, w.toFloat(), h.toFloat(), sharedProps, themeScope, hostDensity)
    }

    private fun resolveDrawLayout(widthPx: Int): Layout? {
        if (cachedLayout != null && cachedLayoutWidth == widthPx) {
            return cachedLayout
        }
        val env = textEnv ?: return null
        val recipe = props.toTextRecipe()
        val spans = props.text.spans

        if (!cachedSpansColored && !props.emphasized && !props.tabularNums) {
            val shaped = env.port?.resolveForDraw(
                environment = env,
                spans = spans,
                recipe = recipe,
                ellipsis = props.ellipsis,
                maxLines = props.maxLines,
                rtl = hostRtl,
                widthPx = widthPx,
                align = props.align,
            )
            val layout = shaped?.layout
            if (layout != null) {
                cachedLayout = layout
                cachedLayoutWidth = widthPx
                return layout
            }
        }

        // Colored spans, emphasized weight, or tabular numerals build a dedicated StaticLayout.
        val baseResolved = resolveTextStyle(recipe, env.styles)
        val resolved = baseResolved.copy(
            fontWeight = if (props.emphasized && props.weight == null) {
                (baseResolved.fontWeight + 150).coerceIn(500, 800)
            } else {
                baseResolved.fontWeight
            },
            fontFeatureSettings = if (props.tabularNums) {
                ViewTextStyles.appendFeature(baseResolved.fontFeatureSettings, "tnum")
            } else {
                baseResolved.fontFeatureSettings
            },
        )
        val paint = buildTextPaint(
            resolved = resolved,
            density = env.density,
            fontScale = env.fontScale,
            displayMetrics = env.displayMetrics,
            color = themeScope.resolve(props.color ?: DEFAULT_INK),
        )
        val text = buildTextCharSequence(
            spans = spans,
            density = env.density,
            fontScale = env.fontScale,
            displayMetrics = env.displayMetrics,
            paintColor = themeScope::resolve,
        )
        val leadingPx = resolved.lineHeightSp?.let {
            spToPx(it, env.density, env.fontScale, env.displayMetrics)
        }
        val layout = StaticLayout.Builder.obtain(text, 0, text.length, paint, widthPx)
            .setAlignment(layoutAlignment(props.align, hostRtl))
            .setTextDirection(textDirectionHeuristic(resolved.direction, hostRtl))
            .setIncludePad(false)
            .setMaxLines(props.maxLines?.coerceAtLeast(1) ?: Int.MAX_VALUE)
            .apply {
                if (props.ellipsis) {
                    setEllipsize(TextUtils.TruncateAt.END)
                    setEllipsizedWidth(widthPx)
                }
                if (leadingPx != null && leadingPx > 0f) {
                    val fm = paint.fontMetrics
                    val naturalLineHeight = (fm.descent - fm.ascent).coerceAtLeast(1f)
                    val spacingAdd = (leadingPx - naturalLineHeight).coerceAtLeast(0f)
                    setLineSpacing(spacingAdd, 1f)
                }
                if (props.align == dev.perigee.builtins.generated.TextAlign.Justify) {
                    setJustificationMode(Layout.JUSTIFICATION_MODE_INTER_WORD)
                }
            }
            .build()
        cachedLayout = layout
        cachedLayoutWidth = widthPx
        return layout
    }
}

internal object ViewTextBinding : ViewComponentBinding<TextProps> {
    override val codec = TextCodec
    override val id = ViewBuiltinsPlugin.TEXT
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name")

    override fun createView(context: Context): View = PerigeeTextView(context)

    override fun updateView(view: View, node: ViewNodeScope<TextProps>) {
        (view as PerigeeTextView).bindText(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<TextProps>) {
        (view as PerigeeTextView).refreshPalette(node.theme)
    }
}

/** Pure Android View button with filled/tonal/outlined/plain variants, press feedback, and 48dp a11y target. */
class PerigeeButtonView(context: Context) : View(context) {
    private var props: ButtonProps = ButtonCodec.initial
    private var sharedProps: SharedProps = SharedProps()
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var textEnv: ViewTextEnvironment? = null
    private var hostDensity: Float = 1f
    private var pressedVisual: Boolean = false
    private var onPressCallback: (() -> Unit)? = null

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val rectF = RectF()

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindButton(node: ViewNodeScope<ButtonProps>) {
        props = node.props
        sharedProps = node.shared
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        onPressCallback = { node.emit(ButtonCodec.onPress()) }

        isEnabled = !props.disabled
        bindClickAction(!props.disabled) {
            if (!props.disabled) onPressCallback?.invoke()
        }

        val targetAlpha = sharedProps.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha

        val a11y = resolveAccessibilityMetadata(
            shared = sharedProps,
            defaultLabel = props.label,
            defaultRoleClassName = "android.widget.Button",
            interactive = true,
            enabled = !props.disabled,
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.disabled) {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    pressedVisual = true
                    invalidate()
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (pressedVisual) {
                        pressedVisual = false
                        invalidate()
                    }
                }
            }
        }
        return super.onTouchEvent(event)
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val colors = resolveButtonColors(props, themeScope)
        val fade = when {
            props.disabled -> 0.38f
            pressedVisual -> 0.82f
            else -> 1f
        }
        val radius = if (props.shape == ButtonShape.Square && !props.checked) {
            (12f * hostDensity).coerceAtMost(h / 2f)
        } else {
            (h / 2f).coerceAtMost(20f * hostDensity)
        }

        val resolvedFill = if (props.checked && colors.fill == 0) themeScope.resolve(ColorRole.Accent, ColorPart.Fill) else colors.fill
        val resolvedInk = if (props.checked && colors.fill == 0) themeScope.resolve(ColorRole.Accent, ColorPart.Ink) else colors.ink

        if (resolvedFill != 0) {
            fillPaint.color = argbWithAlpha(resolvedFill, fade)
            rectF.set(0f, 0f, w, h)
            canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        } else if (pressedVisual && !props.disabled) {
            fillPaint.color = argbWithAlpha(resolvedInk, 0.12f)
            rectF.set(0f, 0f, w, h)
            canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        }

        val border = when {
            isFocused -> (2f * hostDensity) to themeScope.palette.surfaceInk
            colors.border != null -> (1f * hostDensity) to argbWithAlpha(colors.border, fade)
            else -> null
        }
        if (border != null) {
            val (bw, bc) = border
            computeBorderGeometry(w, h, bw, radius)?.let { g ->
                strokePaint.color = bc
                strokePaint.strokeWidth = g.strokeWidth
                rectF.set(g.left, g.top, g.right, g.bottom)
                canvas.drawRoundRect(rectF, g.cornerRadius, g.cornerRadius, strokePaint)
            }
        }

        val env = textEnv
        val style = resolveTextStyle(props.variant.textRecipe(), env?.styles ?: ViewTextStyles.Default)
        val textSizePx = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        labelPaint.textSize = textSizePx
        labelPaint.color = argbWithAlpha(resolvedInk, fade)
        val fm = labelPaint.fontMetrics
        val baseline = h / 2f - (fm.ascent + fm.descent) / 2f
        if (props.icon.isNotEmpty()) {
            val iconSize = (18f * hostDensity).coerceAtMost(h * 0.55f)
            val gap = 6f * hostDensity
            val textW = labelPaint.measureText(props.label)
            val totalW = iconSize + gap + textW
            val startX = (w - totalW) * 0.5f
            ViewVectorIcons.draw(
                canvas, props.icon, startX + iconSize * 0.5f, h * 0.5f, iconSize,
                argbWithAlpha(resolvedInk, fade), props.checked, iconPaint, labelPaint, iconPath, rectF,
            )
            labelPaint.textAlign = Paint.Align.LEFT
            canvas.drawText(props.label, startX + iconSize + gap, baseline, labelPaint)
            labelPaint.textAlign = Paint.Align.CENTER
        } else {
            canvas.drawText(props.label, w / 2f, baseline, labelPaint)
        }
    }
}

internal object ViewButtonBinding : ViewComponentBinding<ButtonProps> {
    override val codec = ButtonCodec
    override val id = ViewBuiltinsPlugin.BUTTON
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = ButtonVariant.entries.map { it.name.lowercase() }

    override val metrics: Map<String, ControlMetrics> = ButtonVariant.entries.associate { variant ->
        val horizontal = if (variant == ButtonVariant.Plain) 12f else 24f
        variant.metricKey() to ControlMetrics(
            inset = Edges(horizontal, 8f, horizontal, 8f),
            minWidth = 58f,
            minHeight = 48f,
        )
    }

    override fun createView(context: Context): View = PerigeeButtonView(context)

    override fun updateView(view: View, node: ViewNodeScope<ButtonProps>) {
        (view as PerigeeButtonView).bindButton(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ButtonProps>) {
        (view as PerigeeButtonView).refreshPalette(node.theme)
    }
}

/**
 * Pure Android [ViewGroup] scroll container owning its own scroll offset and native [OverScroller]
 * fling physics, placing children inside [contentGroup] at `Place.content`.
 */
open class PerigeeScrollView(
    context: Context,
    val contentGroup: PerigeeCanvasGroup = PerigeeCanvasGroup(context),
) : ViewGroup(context) {
    protected var scrollAxis: ScrollAxis = ScrollAxis.Vertical
    protected var contentInset: ScrollContentInset = ScrollContentInset.None
    protected var contentWidthPx: Int = 0
    protected var contentHeightPx: Int = 0
    private val scroller = OverScroller(context)
    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop
    private val minFlingVelocity = ViewConfiguration.get(context).scaledMinimumFlingVelocity
    private val maxFlingVelocity = ViewConfiguration.get(context).scaledMaximumFlingVelocity
    private var velocityTracker: VelocityTracker? = null
    private var lastTouchX: Float = 0f
    private var lastTouchY: Float = 0f
    private var dragging: Boolean = false

    private var sharedProps: SharedProps = SharedProps()
    private var themeScope: ViewTheme? = null
    private var hostDensity: Float = 1f
    private val decoration = BoxDecorationPainter()

    // Pull-to-refresh state (vertical axis only when `on_refresh` is bound or `refreshing = true`).
    private var isRefreshing: Boolean = false
    private var onRefreshCallback: (() -> Unit)? = null
    private var pullOffsetPx: Float = 0f
    private var pullingToRefresh: Boolean = false
    private var refreshSpinnerAngle: Float = 0f
    private var refreshAnimator: ValueAnimator? = null
    private val refreshBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val refreshArcPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
    }
    private val refreshArcRect = RectF()

    init {
        setWillNotDraw(false)
        clipChildren = true
        addView(contentGroup, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
    }

    fun bindScroll(node: ViewNodeScope<ScrollProps>) {
        scrollAxis = node.props.axis
        val nextInset = node.props.contentInset
        val content = node.contentSize
        val nextW = (content?.width ?: node.rect.width).coerceAtLeast(0)
        val nextH = (content?.height ?: node.rect.height).coerceAtLeast(0)
        val extentChanged = nextW != contentWidthPx || nextH != contentHeightPx || nextInset != contentInset
        contentInset = nextInset
        contentWidthPx = nextW
        contentHeightPx = nextH
        applyContainerShared(node.shared, node.theme, node.density)
        configureRefresh(
            refreshing = node.props.refreshing,
            onRefresh = if (node.emitter.handles(ScrollCodec.ON_REFRESH)) {
                { node.emit(ScrollCodec.onRefresh()) }
            } else {
                null
            },
        )
        if (extentChanged) {
            requestLayout()
            clampScrollOffset()
        }
    }

    protected fun configureRefresh(refreshing: Boolean, onRefresh: (() -> Unit)?) {
        val wasRefreshing = isRefreshing
        isRefreshing = refreshing
        onRefreshCallback = onRefresh
        if (refreshing && !wasRefreshing) {
            startRefreshSpinner()
        } else if (!refreshing && wasRefreshing) {
            stopRefreshSpinner()
            pullOffsetPx = 0f
            invalidate()
        }
    }

    private fun startRefreshSpinner() {
        if (refreshAnimator != null || !isAttachedToWindow || !canRunViewAnimators()) return
        refreshAnimator = ValueAnimator.ofFloat(0f, 360f).apply {
            duration = 950L
            repeatCount = ValueAnimator.INFINITE
            interpolator = LinearInterpolator()
            addUpdateListener { anim ->
                refreshSpinnerAngle = anim.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    private fun stopRefreshSpinner() {
        refreshAnimator?.cancel()
        refreshAnimator = null
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        if (isRefreshing) startRefreshSpinner()
    }

    override fun onDetachedFromWindow() {
        stopRefreshSpinner()
        super.onDetachedFromWindow()
    }

    protected fun applyContainerShared(shared: SharedProps, theme: ViewTheme, density: Float) {
        sharedProps = shared
        themeScope = theme
        hostDensity = density
        val targetAlpha = shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha
        applyViewAccessibility(this, resolveAccessibilityMetadata(shared, density = density))
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    private fun safeAreaExtraBottomPx(): Int {
        if (contentInset != ScrollContentInset.SafeArea || scrollAxis != ScrollAxis.Vertical) return 0
        val insets = runCatching { rootWindowInsets }.getOrNull() ?: return 0
        return if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.R) {
            insets.getInsets(android.view.WindowInsets.Type.systemBars()).bottom
        } else {
            @Suppress("DEPRECATION")
            insets.systemWindowInsetBottom
        }.coerceAtLeast(0)
    }

    private fun safeAreaExtraHorizontalPx(): Int {
        if (contentInset != ScrollContentInset.SafeArea || scrollAxis != ScrollAxis.Horizontal) return 0
        val insets = runCatching { rootWindowInsets }.getOrNull() ?: return 0
        return if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.R) {
            val bars = insets.getInsets(android.view.WindowInsets.Type.systemBars())
            (bars.left + bars.right).coerceAtLeast(0)
        } else {
            @Suppress("DEPRECATION")
            (insets.systemWindowInsetLeft + insets.systemWindowInsetRight).coerceAtLeast(0)
        }
    }

    protected fun maxScrollX(): Int = (contentWidthPx + safeAreaExtraHorizontalPx() - width).coerceAtLeast(0)
    protected fun maxScrollY(): Int = (contentHeightPx + safeAreaExtraBottomPx() - height).coerceAtLeast(0)

    protected fun clampScrollOffset() {
        val targetX = if (scrollAxis == ScrollAxis.Horizontal) scrollX.coerceIn(0, maxScrollX()) else 0
        val targetY = if (scrollAxis == ScrollAxis.Vertical) scrollY.coerceIn(0, maxScrollY()) else 0
        if (targetX != scrollX || targetY != scrollY) {
            scrollTo(targetX, targetY)
        }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val h = MeasureSpec.getSize(heightMeasureSpec)
        setMeasuredDimension(w, h)
        val cw = (contentWidthPx + safeAreaExtraHorizontalPx()).coerceAtLeast(w)
        val ch = (contentHeightPx + safeAreaExtraBottomPx()).coerceAtLeast(h)
        contentGroup.measure(
            MeasureSpec.makeMeasureSpec(cw, MeasureSpec.EXACTLY),
            MeasureSpec.makeMeasureSpec(ch, MeasureSpec.EXACTLY),
        )
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val w = (r - l).coerceAtLeast(0)
        val h = (b - t).coerceAtLeast(0)
        val cw = (contentWidthPx + safeAreaExtraHorizontalPx()).coerceAtLeast(w)
        val ch = (contentHeightPx + safeAreaExtraBottomPx()).coerceAtLeast(h)
        contentGroup.layout(0, 0, cw, ch)
        clampScrollOffset()
    }

    override fun onInterceptTouchEvent(ev: MotionEvent): Boolean {
        when (ev.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (!scroller.isFinished) scroller.abortAnimation()
                lastTouchX = ev.x
                lastTouchY = ev.y
                dragging = false
            }
            MotionEvent.ACTION_MOVE -> {
                val dx = abs(ev.x - lastTouchX)
                val dy = abs(ev.y - lastTouchY)
                val shouldScroll = if (scrollAxis == ScrollAxis.Horizontal) {
                    dx > touchSlop && dx > dy && maxScrollX() > 0
                } else {
                    val canPullRefresh = onRefreshCallback != null && scrollY == 0 && (ev.y - lastTouchY) > touchSlop
                    dy > touchSlop && dy > dx && (maxScrollY() > 0 || canPullRefresh)
                }
                if (shouldScroll) {
                    dragging = true
                    lastTouchX = ev.x
                    lastTouchY = ev.y
                    return true
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> dragging = false
        }
        return dragging
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val tracker = velocityTracker ?: VelocityTracker.obtain().also { velocityTracker = it }
        tracker.addMovement(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (!scroller.isFinished) scroller.abortAnimation()
                lastTouchX = event.x
                lastTouchY = event.y
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                val rawDx = lastTouchX - event.x
                val rawDy = lastTouchY - event.y
                lastTouchX = event.x
                lastTouchY = event.y
                if (scrollAxis == ScrollAxis.Vertical && onRefreshCallback != null && scrollY == 0 && (rawDy < 0f || pullingToRefresh)) {
                    val maxPull = 88f * hostDensity
                    pullOffsetPx = (pullOffsetPx - rawDy * 0.5f).coerceIn(0f, maxPull)
                    pullingToRefresh = pullOffsetPx > 0f
                    invalidate()
                    if (pullingToRefresh) return true
                }
                val dx = rawDx.roundToInt()
                val dy = rawDy.roundToInt()
                val nextX = if (scrollAxis == ScrollAxis.Horizontal) (scrollX + dx).coerceIn(0, maxScrollX()) else 0
                val nextY = if (scrollAxis == ScrollAxis.Vertical) (scrollY + dy).coerceIn(0, maxScrollY()) else 0
                scrollTo(nextX, nextY)
                onScrollPositionChanged(moving = true)
                return true
            }
            MotionEvent.ACTION_UP -> {
                if (pullingToRefresh) {
                    val trigger = pullOffsetPx >= 60f * hostDensity && !isRefreshing
                    pullingToRefresh = false
                    pullOffsetPx = 0f
                    if (trigger) onRefreshCallback?.invoke()
                    recycleVelocityTracker()
                    dragging = false
                    invalidate()
                    return true
                }
                tracker.computeCurrentVelocity(1000, maxFlingVelocity.toFloat())
                val vx = if (scrollAxis == ScrollAxis.Horizontal) (-tracker.xVelocity).roundToInt() else 0
                val vy = if (scrollAxis == ScrollAxis.Vertical) (-tracker.yVelocity).roundToInt() else 0
                if (abs(vx) >= minFlingVelocity || abs(vy) >= minFlingVelocity) {
                    scroller.fling(scrollX, scrollY, vx, vy, 0, maxScrollX(), 0, maxScrollY())
                    postInvalidateOnAnimation()
                } else {
                    onScrollPositionChanged(moving = false)
                }
                recycleVelocityTracker()
                dragging = false
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                pullingToRefresh = false
                pullOffsetPx = 0f
                recycleVelocityTracker()
                dragging = false
                onScrollPositionChanged(moving = false)
                invalidate()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    override fun computeScroll() {
        if (scroller.computeScrollOffset()) {
            scrollTo(scroller.currX, scroller.currY)
            onScrollPositionChanged(moving = !scroller.isFinished)
            postInvalidateOnAnimation()
        }
    }

    protected open fun onScrollPositionChanged(moving: Boolean) {}

    private fun recycleVelocityTracker() {
        velocityTracker?.recycle()
        velocityTracker = null
    }

    override fun onDraw(canvas: Canvas) {
        val theme = themeScope
        if (theme != null && sharedProps.background != null && width > 0 && height > 0) {
            val save = canvas.save()
            canvas.translate(scrollX.toFloat(), scrollY.toFloat())
            decoration.drawBackground(
                canvas,
                width.toFloat(),
                height.toFloat(),
                sharedProps,
                theme,
                hostDensity,
            )
            canvas.restoreToCount(save)
        }
        super.onDraw(canvas)
    }

    override fun dispatchDraw(canvas: Canvas) {
        val w = width
        val h = height
        if (w <= 0 || h <= 0) return
        val viewport = scrollViewportClipRect(scrollX, scrollY, w, h)
        val save = canvas.save()
        val sx = viewport.x.toFloat()
        val sy = viewport.y.toFloat()
        if (sharedProps.radius > 0.0) {
            canvas.translate(sx, sy)
            decoration.applyClip(canvas, viewport.width.toFloat(), viewport.height.toFloat(), sharedProps, hostDensity)
            canvas.translate(-sx, -sy)
        } else {
            canvas.clipRect(sx, sy, sx + viewport.width.toFloat(), sy + viewport.height.toFloat())
        }
        super.dispatchDraw(canvas)
        if ((isRefreshing || pullOffsetPx > 2f * hostDensity) && scrollAxis == ScrollAxis.Vertical) {
            drawRefreshIndicator(canvas, sx, sy, viewport.width.toFloat())
        }
        canvas.restoreToCount(save)
        val theme = themeScope
        if (theme != null && sharedProps.borderWidth > 0.0) {
            val borderSave = canvas.save()
            canvas.translate(sx, sy)
            decoration.drawBorder(canvas, viewport.width.toFloat(), viewport.height.toFloat(), sharedProps, theme, hostDensity)
            canvas.restoreToCount(borderSave)
        }
    }

    private fun drawRefreshIndicator(canvas: Canvas, sx: Float, sy: Float, viewportW: Float) {
        val theme = themeScope ?: return
        val tokens = Material3ColorTokens.resolve(theme)
        val radius = 20f * hostDensity
        val progress = if (isRefreshing) 1f else (pullOffsetPx / (60f * hostDensity)).coerceIn(0f, 1f)
        val cx = sx + viewportW * 0.5f
        val cy = sy + if (isRefreshing) 30f * hostDensity else min(pullOffsetPx * 0.65f, 44f * hostDensity)
        refreshBgPaint.color = tokens.surfaceContainerHigh
        canvas.drawCircle(cx, cy, radius, refreshBgPaint)
        refreshArcPaint.color = tokens.primary
        refreshArcPaint.strokeWidth = 2.6f * hostDensity
        val arcR = 9f * hostDensity
        refreshArcRect.set(cx - arcR, cy - arcR, cx + arcR, cy + arcR)
        val startAngle = if (isRefreshing) refreshSpinnerAngle else -90f + progress * 120f
        val sweepAngle = if (isRefreshing) 240f else (30f + progress * 240f)
        canvas.drawArc(refreshArcRect, startAngle, sweepAngle, false, refreshArcPaint)
    }
}

internal fun scrollViewportClipRect(scrollX: Int, scrollY: Int, width: Int, height: Int): dev.perigee.api.PxRect =
    dev.perigee.api.PxRect(scrollX, scrollY, width.coerceAtLeast(0), height.coerceAtLeast(0))

internal object ViewScrollBinding : ViewComponentBinding<ScrollProps> {
    override val codec = ScrollCodec
    override val id = ViewBuiltinsPlugin.SCROLL
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("scroll")

    override fun createView(context: Context): View = PerigeeScrollView(context)

    override fun updateView(view: View, node: ViewNodeScope<ScrollProps>) {
        (view as PerigeeScrollView).bindScroll(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ScrollProps>) {
        (view as PerigeeScrollView).refreshPalette(node.theme)
    }

    override fun childContainer(view: View): PerigeeCanvasGroup = (view as PerigeeScrollView).contentGroup
}
