package dev.perigee.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.drawable.ColorDrawable
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.widget.PopupWindow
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
import kotlin.math.max
import kotlin.math.min

/*
 * Material 3 Expressive composites: the flexible top app bar, button groups with overflow and the
 * FAB menu. Both View designs draw them from `Material3ColorTokens`, so one class serves both.
 */

private fun pipeList(raw: String): List<String> =
    if (raw.isBlank()) emptyList() else raw.split('|').map(String::trim)

// --- AppBar (`@perigee/app-bar`) ---

/**
 * One app bar size (`AppBarSmallTokens`, `AppBarMediumFlexibleTokens`,
 * `AppBarLargeFlexibleTokens`): container height with and without a subtitle, the title and
 * subtitle type, and the space under the text of the flexible bars.
 */
internal data class AppBarSizeSpec(
    val heightDp: Float,
    val subtitleHeightDp: Float,
    val title: ControlLabel,
    val subtitle: ControlLabel,
    /** Space under the text; `null` centers the text in the bar (the small bar). */
    val bottomPaddingDp: Float?,
) {
    /** The frame around the measured title, with or without the subtitle line. */
    fun metrics(withSubtitle: Boolean): ControlMetrics {
        val height = if (withSubtitle) subtitleHeightDp else heightDp
        val sub = if (withSubtitle) subtitle.lineHeightSp else 0f
        val (top, bottom) = when (bottomPaddingDp) {
            null -> {
                val free = ((height - title.lineHeightSp - sub) / 2f).coerceAtLeast(0f)
                free to free + sub
            }
            else -> (height - bottomPaddingDp - sub - title.lineHeightSp).coerceAtLeast(0f) to bottomPaddingDp + sub
        }
        return ControlMetrics(Edges(HORIZONTAL_DP, top, HORIZONTAL_DP, bottom), 0f, height, title)
    }

    companion object {
        /** `TopAppBarHorizontalPadding` (4) plus `TopAppBarTitleInset` (12). */
        const val HORIZONTAL_DP: Float = 16f
        const val TOP_ROW_DP: Float = 64f

        val Small = AppBarSizeSpec(
            64f, 64f,
            ControlLabel(sizeSp = 22f, lineHeightSp = 28f, trackingSp = 0f, weight = 400),
            ControlLabel(sizeSp = 12f, lineHeightSp = 16f, trackingSp = 0.5f, weight = 500),
            null,
        )
        val Medium = AppBarSizeSpec(
            112f, 136f,
            ControlLabel(sizeSp = 28f, lineHeightSp = 36f, trackingSp = 0f, weight = 400),
            ControlLabel(sizeSp = 14f, lineHeightSp = 20f, trackingSp = 0.1f, weight = 500),
            24f,
        )
        val Large = AppBarSizeSpec(
            120f, 152f,
            ControlLabel(sizeSp = 36f, lineHeightSp = 44f, trackingSp = 0f, weight = 400),
            ControlLabel(sizeSp = 16f, lineHeightSp = 24f, trackingSp = 0.15f, weight = 500),
            28f,
        )

        fun of(size: AppBarSize): AppBarSizeSpec = when (size) {
            AppBarSize.Small -> Small
            AppBarSize.Medium -> Medium
            AppBarSize.Large -> Large
        }
    }
}

internal fun appBarMetricKey(size: AppBarSize, withSubtitle: Boolean): String =
    "app_bar.${size.name.lowercase()}" + if (withSubtitle) ".subtitle" else ""

internal val VIEW_APP_BAR_METRICS: Map<String, ControlMetrics> = buildMap {
    for (size in AppBarSize.entries) {
        val spec = AppBarSizeSpec.of(size)
        put(appBarMetricKey(size, false), spec.metrics(false))
        put(appBarMetricKey(size, true), spec.metrics(true))
    }
}

/**
 * A top app bar. The small bar keeps the title in its 64dp row; the medium and large flexible bars
 * put actions in the top row and the title, with an optional subtitle, under them.
 */
open class PerigeeAppBarView(context: Context) : View(context) {
    protected var props: AppBarProps = AppBarCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var textEnv: ViewTextEnvironment? = null
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    private var emit: ((dev.perigee.api.EventPayload) -> Unit)? = null
    private var actions: List<String> = emptyList()

    /** -1 for none, 0 for the navigation icon, `1 + i` for action `i`. */
    private var pressedSlot: Int = -1
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val subtitlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val rectF = RectF()

    init {
        isClickable = true
    }

    open fun bindAppBar(node: ViewNodeScope<AppBarProps>) {
        props = node.props
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        rtlMirror = node.rtl
        emit = node::emit
        actions = pipeList(props.actions).filter(String::isNotEmpty)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.title,
                defaultRoleClassName = "android.widget.Toolbar",
                density = node.density,
            ),
        )
        invalidate()
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    private val hasNavigation: Boolean get() = props.navigation.isNotBlank()

    /** Center x of a touch slot: 0 for navigation, `1 + i` for action `i` counted from the end. */
    private fun slotCenterX(slot: Int): Float {
        val edge = 4f * hostDensity + 24f * hostDensity
        val step = 48f * hostDensity
        val fromStart = if (slot == 0) edge else width - edge - (actions.size - slot) * step
        return if (rtlMirror) width - fromStart else fromStart
    }

    private fun slotAt(x: Float, y: Float): Int {
        if (y > AppBarSizeSpec.TOP_ROW_DP * hostDensity) return -1
        val half = 24f * hostDensity
        if (hasNavigation && kotlin.math.abs(x - slotCenterX(0)) <= half) return 0
        for (i in actions.indices) {
            if (kotlin.math.abs(x - slotCenterX(i + 1)) <= half) return i + 1
        }
        return -1
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pressedSlot = slotAt(event.x, event.y)
                invalidate()
                return pressedSlot >= 0
            }
            MotionEvent.ACTION_UP -> {
                val slot = pressedSlot
                pressedSlot = -1
                invalidate()
                if (slot >= 0 && slotAt(event.x, event.y) == slot) {
                    if (slot == 0) emit?.invoke(AppBarCodec.onNavigate()) else emit?.invoke(AppBarCodec.onAction(slot - 1))
                    return true
                }
            }
            MotionEvent.ACTION_CANCEL -> {
                pressedSlot = -1
                invalidate()
            }
        }
        return super.onTouchEvent(event)
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val tokens = Material3ColorTokens.resolve(themeScope)
        val collapse = props.collapseProgress.toFloat().coerceIn(0f, 1f)
        val raised = props.scrolled || collapse > 0.05f
        fillPaint.color = props.containerColor?.let { themeScope.resolve(it) }
            ?: if (raised) tokens.surfaceContainer else tokens.surface
        canvas.drawRect(0f, 0f, w, h, fillPaint)

        val titleInk = props.titleColor?.let { themeScope.resolve(it) } ?: tokens.onSurface
        val d = hostDensity
        val rowCy = AppBarSizeSpec.TOP_ROW_DP * d / 2f
        val iconPx = 24f * d
        fun drawSlot(slot: Int, icon: String, color: Int) {
            val cx = slotCenterX(slot)
            if (pressedSlot == slot) {
                fillPaint.color = argbWithAlpha(color, 0.10f)
                canvas.drawCircle(cx, rowCy, 20f * d, fillPaint)
            }
            ViewVectorIcons.draw(canvas, icon, cx, rowCy, iconPx, color, false, iconPaint, titlePaint, iconPath, rectF)
        }
        if (hasNavigation) drawSlot(0, props.navigation, titleInk)
        actions.forEachIndexed { i, icon -> drawSlot(i + 1, icon, tokens.onSurfaceVariant) }

        val spec = AppBarSizeSpec.of(props.size)
        val subtitle = props.subtitle.takeIf(String::isNotBlank)
        val key = appBarMetricKey(props.size, subtitle != null)
        val env = textEnv
        val styles = env?.styles ?: ViewTextStyles.Default
        val titleStyle = resolveTextStyle(TextRecipe(TypeRole.Title, control = key), styles, env?.metrics?.controls ?: VIEW_APP_BAR_METRICS)
        val fontScale = env?.fontScale ?: 1f
        val expandedSizeSp = titleStyle.fontSizeSp
        val collapsedSizeSp = AppBarSizeSpec.Small.title.sizeSp
        val effectiveSizeSp = expandedSizeSp + (collapsedSizeSp - expandedSizeSp) * collapse
        titlePaint.textSize = spToPx(effectiveSizeSp, d, fontScale, env?.displayMetrics)
        titlePaint.typeface = resolvedLabelTypeface(env, titleStyle.fontWeight)
        titlePaint.letterSpacing = if (effectiveSizeSp > 0f) titleStyle.letterSpacingSp / effectiveSizeSp else 0f
        titlePaint.color = titleInk
        subtitlePaint.textSize = spToPx(spec.subtitle.sizeSp, d, fontScale, env?.displayMetrics)
        subtitlePaint.typeface = resolvedLabelTypeface(env, spec.subtitle.weight)
        subtitlePaint.letterSpacing = spec.subtitle.trackingSp / spec.subtitle.sizeSp
        subtitlePaint.color = tokens.onSurfaceVariant

        // The text box: the small bar keeps clear of the icons in its row; the flexible bars use
        // the full width under it.
        val inset = AppBarSizeSpec.HORIZONTAL_DP * d
        val small = spec.bottomPaddingDp == null
        val leading = if (small && hasNavigation) 52f * d else inset
        val trailing = if (small && actions.isNotEmpty()) 4f * d + actions.size * 48f * d else inset
        val boxW = (w - leading - trailing).coerceAtLeast(0f)
        val lineH = spToPx(titleStyle.lineHeightSp ?: spec.title.lineHeightSp, d, fontScale, env?.displayMetrics)
        val subLineH = if (subtitle != null) spToPx(spec.subtitle.lineHeightSp, d, fontScale, env?.displayMetrics) else 0f
        val layout = StaticLayout.Builder
            .obtain(props.title, 0, props.title.length, titlePaint, boxW.toInt().coerceAtLeast(1))
            .setAlignment(if (props.centered) Layout.Alignment.ALIGN_CENTER else Layout.Alignment.ALIGN_NORMAL)
            .setMaxLines(props.titleLines.coerceIn(1, 3))
            .setEllipsize(TextUtils.TruncateAt.END)
            .setLineSpacing(0f, 1f)
            .build()
        val titleH = layout.lineCount * lineH
        val textTop = if (small) {
            (h - titleH - subLineH) / 2f
        } else {
            h - spec.bottomPaddingDp * d - subLineH - titleH
        }
        val boxLeft = if (rtlMirror) trailing else leading
        canvas.save()
        canvas.translate(boxLeft, textTop)
        for (line in 0 until layout.lineCount) {
            val start = layout.getLineStart(line)
            val end = layout.getLineEnd(line)
            val text = if (line == layout.lineCount - 1 && layout.getEllipsisCount(line) > 0) {
                TextUtils.ellipsize(props.title.substring(start), titlePaint, boxW, TextUtils.TruncateAt.END).toString()
            } else {
                props.title.substring(start, end).trimEnd()
            }
            val fm = titlePaint.fontMetrics
            val baseline = line * lineH + lineH / 2f - (fm.ascent + fm.descent) / 2f
            drawLine(canvas, text, titlePaint, boxW, baseline)
        }
        if (subtitle != null) {
            val fm = subtitlePaint.fontMetrics
            val baseline = titleH + subLineH / 2f - (fm.ascent + fm.descent) / 2f
            val drawn = TextUtils.ellipsize(subtitle, subtitlePaint, boxW, TextUtils.TruncateAt.END).toString()
            drawLine(canvas, drawn, subtitlePaint, boxW, baseline)
        }
        canvas.restore()
    }

    private fun drawLine(canvas: Canvas, text: String, paint: TextPaint, boxW: Float, baseline: Float) {
        val textW = paint.measureText(text)
        val x = when {
            props.centered -> (boxW - textW) / 2f
            rtlMirror -> boxW - textW
            else -> 0f
        }
        canvas.drawText(text, x, baseline, paint)
    }
}

internal class ViewAppBarBinding(
    override val id: String = ViewBuiltinsPlugin.APP_BAR,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<AppBarProps> {
    override val codec = AppBarCodec
    override val behaviors = listOf("accessible_name", "toolbar")
    override val metrics = VIEW_APP_BAR_METRICS

    override fun createView(context: Context): View = PerigeeAppBarView(context)

    override fun updateView(view: View, node: ViewNodeScope<AppBarProps>) {
        (view as PerigeeAppBarView).bindAppBar(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<AppBarProps>) {
        (view as PerigeeAppBarView).refreshPalette(node.theme)
    }
}

// --- ButtonGroup (`@perigee/button-group`) ---

/** Where a button sits in a connected group, for its inner corners. */
enum class ConnectedPosition { Only, First, Middle, Last }

/**
 * A row of buttons laid out by the engine. A connected group tells its buttons where they sit, so
 * they round only their outer corners (`ConnectedButtonGroupSmallTokens`). With overflow, the
 * buttons that don't fit are hidden behind a trailing menu button that reports the first one.
 */
open class PerigeeButtonGroupView(context: Context) : PerigeeCanvasGroup(context) {
    protected var props: ButtonGroupProps = ButtonGroupCodec.initial
    private var emit: ((dev.perigee.api.EventPayload) -> Unit)? = null

    /** Index of the first hidden child, or `childCount` when all fit. */
    var firstHidden: Int = Int.MAX_VALUE
        private set
    private var overflowPressed = false
    private val overflowRect = RectF()
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconTextPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val iconRect = RectF()

    val isConnected: Boolean get() = props.connected

    open fun bindGroup(node: ViewNodeScope<ButtonGroupProps>) {
        val wasConnected = props.connected
        props = node.props
        emit = node::emit
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(node.shared, defaultRoleClassName = "android.widget.LinearLayout", density = node.density),
        )
        if (wasConnected != props.connected) {
            for (i in 0 until childCount) getChildAt(i).invalidate()
        }
        requestLayout()
        invalidate()
    }

    /** Where [child] sits among the shown buttons of a connected group, or `null`. */
    fun connectedPosition(child: View): ConnectedPosition? {
        if (!props.connected) return null
        val index = indexOfChild(child)
        if (index < 0) return null
        val last = min(childCount, firstHidden) - 1
        return when {
            last <= 0 -> ConnectedPosition.Only
            index == 0 -> ConnectedPosition.First
            index >= last -> ConnectedPosition.Last
            else -> ConnectedPosition.Middle
        }
    }

    /** How far [child] reaches from the leading edge, in px. */
    private fun reach(child: View): Int = if (rtlMirror) width - child.left else child.right

    override fun layoutManagedChildren(parentWidth: Int) {
        super.layoutManagedChildren(parentWidth)
        val before = firstHidden
        firstHidden = Int.MAX_VALUE
        overflowRect.setEmpty()
        if (props.overflow && childCount > 0) {
            val overflowW = (48f * hostDensity).toInt()
            val overflows = (0 until childCount).any { reach(getChildAt(it)) > parentWidth }
            if (overflows) {
                val gap = if (childCount > 1) {
                    val a = getChildAt(0)
                    val b = getChildAt(1)
                    if (rtlMirror) a.left - b.right else b.left - a.right
                } else {
                    0
                }.coerceAtLeast(0)
                var shown = 0
                while (shown < childCount && reach(getChildAt(shown)) + gap + overflowW <= parentWidth) shown++
                firstHidden = shown
                val start = if (shown == 0) 0 else reach(getChildAt(shown - 1)) + gap
                val left = if (rtlMirror) parentWidth - start - overflowW else start
                overflowRect.set(left.toFloat(), 0f, (left + overflowW).toFloat(), height.toFloat())
            }
        }
        for (i in 0 until childCount) {
            val hidden = i >= firstHidden
            getChildAt(i).importantForAccessibility = if (hidden) {
                View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
            } else {
                View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
            }
        }
        if (before != firstHidden) {
            for (i in 0 until childCount) getChildAt(i).invalidate()
            invalidate()
        }
    }

    override fun drawChild(canvas: Canvas, child: View, drawingTime: Long): Boolean {
        if (indexOfChild(child) >= firstHidden) return false
        return super.drawChild(canvas, child, drawingTime)
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        if (overflowRect.isEmpty) return
        val theme = themeScope ?: return
        val tokens = Material3ColorTokens.resolve(theme)
        val cx = overflowRect.centerX()
        val cy = overflowRect.centerY()
        val r = min(20f * hostDensity, overflowRect.height() / 2f)
        fillPaint.color = tokens.secondaryContainer
        canvas.drawCircle(cx, cy, r, fillPaint)
        if (overflowPressed) {
            fillPaint.color = argbWithAlpha(tokens.onSecondaryContainer, 0.10f)
            canvas.drawCircle(cx, cy, r, fillPaint)
        }
        ViewVectorIcons.draw(
            canvas, "more-vertical", cx, cy, 24f * hostDensity, tokens.onSecondaryContainer, false,
            iconPaint, iconTextPaint, iconPath, iconRect,
        )
    }

    override fun onInterceptTouchEvent(event: MotionEvent): Boolean {
        if (overflowRect.isEmpty) return false
        if (overflowRect.contains(event.x, event.y)) return true
        // Hidden buttons take no touches.
        for (i in firstHidden until childCount) {
            val c = getChildAt(i)
            if (event.x >= c.left && event.x < c.right && event.y >= c.top && event.y < c.bottom) return true
        }
        return false
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (overflowRect.isEmpty) return false
        val inside = overflowRect.contains(event.x, event.y)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                overflowPressed = inside
                invalidate()
                return inside
            }
            MotionEvent.ACTION_UP -> {
                val fire = overflowPressed && inside
                overflowPressed = false
                invalidate()
                if (fire) emit?.invoke(ButtonGroupCodec.onOverflow(firstHidden))
                return fire
            }
            MotionEvent.ACTION_CANCEL -> {
                overflowPressed = false
                invalidate()
            }
        }
        return overflowPressed
    }
}

internal class ViewButtonGroupBinding(
    override val id: String = ViewBuiltinsPlugin.BUTTON_GROUP,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<ButtonGroupProps> {
    override val codec = ButtonGroupCodec
    override val behaviors = listOf("accessible_name", "toolbar")

    override fun createView(context: Context): View = PerigeeButtonGroupView(context)

    override fun updateView(view: View, node: ViewNodeScope<ButtonGroupProps>) {
        (view as PerigeeButtonGroupView).bindGroup(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ButtonGroupProps>) {
        (view as PerigeeButtonGroupView).refreshSharedPalette()
    }
}

/**
 * Corner radii, clockwise from the top-left as `Path.addRoundRect` takes them, for a button at
 * [position] in a connected group: full outer corners, and `8dp` inner ones that shrink to `4dp`
 * when pressed and become full when checked.
 */
internal fun connectedButtonRadii(
    position: ConnectedPosition,
    heightPx: Float,
    density: Float,
    pressed: Float,
    checked: Boolean,
    rtl: Boolean,
): FloatArray {
    val outer = heightPx / 2f
    val rest = if (checked) outer else Material3ShapeScale.SMALL_DP * density
    val inner = rest + (Material3ShapeScale.EXTRA_SMALL_DP * density - rest) * pressed.coerceIn(0f, 1f)
    val (start, end) = when (position) {
        ConnectedPosition.Only -> outer to outer
        ConnectedPosition.First -> outer to inner
        ConnectedPosition.Middle -> inner to inner
        ConnectedPosition.Last -> inner to outer
    }
    val (left, right) = if (rtl) end to start else start to end
    return floatArrayOf(left, left, right, right, right, right, left, left)
}

// --- FabMenu (`@perigee/fab-menu`) ---

internal val VIEW_FAB_MENU_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 56f, 56f)

/** Container and content colors of the FAB menu's items and of its toggle, closed and open. */
internal data class FabMenuColors(
    val item: Int,
    val onItem: Int,
    val closed: Int,
    val onClosed: Int,
    val open: Int,
    val onOpen: Int,
)

internal fun resolveFabMenuColors(variant: FabMenuVariant, tokens: Material3ColorTokens): FabMenuColors = when (variant) {
    FabMenuVariant.Primary -> FabMenuColors(
        tokens.primaryContainer, tokens.onPrimaryContainer,
        tokens.primaryContainer, tokens.onPrimaryContainer, tokens.primary, tokens.onPrimary,
    )
    FabMenuVariant.Secondary -> FabMenuColors(
        tokens.secondaryContainer, tokens.onSecondaryContainer,
        tokens.secondaryContainer, tokens.onSecondaryContainer, tokens.secondary, tokens.onSecondary,
    )
    FabMenuVariant.Tertiary -> FabMenuColors(
        tokens.tertiaryContainer, tokens.onTertiaryContainer,
        tokens.tertiaryContainer, tokens.onTertiaryContainer, tokens.tertiary, tokens.onTertiary,
    )
}

/**
 * The FAB menu (`FabMenuBaselineTokens`, `ToggleFloatingActionButtonDefaults`): a 56dp toggle that
 * turns from a `16dp`-cornered container into a full circle with a close icon, and a column of
 * 56dp pill items, 4dp apart and 8dp above it, aligned to its end edge.
 */
open class PerigeeFabMenuView(context: Context) : View(context) {
    protected var props: FabMenuProps = FabMenuCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var textEnv: ViewTextEnvironment? = null
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    private var emit: ((dev.perigee.api.EventPayload) -> Unit)? = null
    internal var items: List<String> = emptyList()
        private set
    internal var icons: List<String> = emptyList()
        private set

    /** 0 closed, 1 open; springs between them. */
    internal var openProgress: Float = 0f
        private set
    private var animator: ValueAnimator? = null
    private var pressed = false
    private var popup: PopupWindow? = null
    private var itemsView: FabMenuItemsView? = null
    private var bound = false
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val rectF = RectF()

    init {
        isClickable = true
        isFocusable = true
    }

    open fun bindFabMenu(node: ViewNodeScope<FabMenuProps>) {
        val wasOpen = props.open
        props = node.props
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        rtlMirror = node.rtl
        emit = node::emit
        items = pipeList(props.items).filter(String::isNotEmpty)
        icons = pipeList(props.icons)
        bindClickAction(true) { emit?.invoke(FabMenuCodec.onToggle(!props.open)) }
        elevation = 6f * hostDensity
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label.ifBlank { if (props.open) "close" else props.icon },
                defaultRoleClassName = "android.widget.Button",
                interactive = true,
                density = node.density,
            ),
        )
        val target = if (props.open) 1f else 0f
        if (!bound || wasOpen == props.open || !isAttachedToWindow || !canRunViewAnimators()) {
            animator?.cancel()
            openProgress = target
        } else {
            animator?.cancel()
            val spring = Material3MotionScheme.ExpressiveFastSpatial
            animator = ValueAnimator.ofFloat(openProgress, target).apply {
                duration = spring.settledDurationMs()
                interpolator = spring.toInterpolator()
                addUpdateListener {
                    openProgress = it.animatedValue as Float
                    itemsView?.invalidate()
                    invalidate()
                }
                start()
            }
        }
        bound = true
        syncPopup()
        itemsView?.invalidate()
        invalidate()
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        itemsView?.invalidate()
        invalidate()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        post { syncPopup() }
    }

    override fun onDetachedFromWindow() {
        animator?.cancel()
        animator = null
        dismissPopup()
        super.onDetachedFromWindow()
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        if (changed) post { syncPopup() }
    }

    private fun dismissPopup() {
        popup?.dismiss()
        popup = null
        itemsView = null
    }

    /** Shows the items above the toggle while open; hides them once closed. */
    private fun syncPopup() {
        val show = props.open && items.isNotEmpty() && isAttachedToWindow && windowToken != null
        if (!show) {
            dismissPopup()
            return
        }
        val view = itemsView ?: FabMenuItemsView(context, this).also { itemsView = it }
        val (popupW, popupH) = view.contentSize()
        val anchor = IntArray(2)
        getLocationInWindow(anchor)
        val gap = (8f * hostDensity).toInt()
        val x = if (rtlMirror) anchor[0] else anchor[0] + width - popupW
        val y = anchor[1] - gap - popupH
        val window = popup
        if (window == null) {
            popup = PopupWindow(view, popupW, popupH, false).apply {
                isTouchable = true
                isOutsideTouchable = false
                isClippingEnabled = false
                setBackgroundDrawable(ColorDrawable(0))
                showAtLocation(this@PerigeeFabMenuView, Gravity.NO_GRAVITY, x, y)
            }
        } else {
            window.update(x, y, popupW, popupH)
        }
    }

    internal fun select(index: Int) {
        val label = items.getOrNull(index) ?: return
        emit?.invoke(FabMenuCodec.onSelect(label, index))
    }

    internal fun itemColors(): FabMenuColors = resolveFabMenuColors(props.variant, Material3ColorTokens.resolve(themeScope))

    internal fun labelStyle(): Pair<Float, Int> {
        val env = textEnv
        // `FabMenuBaselineTokens.ListItemLabelTextFont`: Title Medium, 16/24, weight 500.
        val sizePx = spToPx(16f, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        return sizePx to 500
    }

    internal val density: Float get() = hostDensity
    internal val rtl: Boolean get() = rtlMirror
    internal val textEnvironment: ViewTextEnvironment? get() = textEnv

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> pressed = true
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> pressed = false
        }
        invalidate()
        return super.onTouchEvent(event)
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val colors = itemColors()
        val t = openProgress.coerceIn(0f, 1f)
        val side = min(w, h)
        val size = min(side, 56f * hostDensity)
        val left = (w - size) / 2f
        val top = (h - size) / 2f
        rectF.set(left, top, left + size, top + size)
        // A 16dp corner (`FabBaselineTokens`) closed, a full circle open.
        val radius = 16f * hostDensity + (size / 2f - 16f * hostDensity) * t
        fillPaint.color = lerpArgb(colors.closed, colors.open, t)
        canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        val ink = lerpArgb(colors.onClosed, colors.onOpen, t)
        if (pressed) {
            fillPaint.color = argbWithAlpha(ink, 0.10f)
            canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        }
        // The icon turns a quarter while it changes to `close` (24dp closed, 20dp open).
        val icon = if (t < 0.5f) props.icon else "close"
        val iconPx = (24f + (20f - 24f) * t) * hostDensity
        canvas.save()
        canvas.rotate(90f * t, rectF.centerX(), rectF.centerY())
        ViewVectorIcons.draw(canvas, icon, rectF.centerX(), rectF.centerY(), iconPx, ink, false, iconPaint, textPaint, iconPath, RectF())
        canvas.restore()
    }
}

/** The column of FAB menu items shown in a popup above the toggle. */
internal class FabMenuItemsView(context: Context, private val owner: PerigeeFabMenuView) : View(context) {
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val rectF = RectF()
    private var pressedIndex = -1

    private val d: Float get() = owner.density
    private val rowH: Float get() = 56f * d
    private val between: Float get() = 4f * d

    private fun styleText() {
        val (sizePx, weight) = owner.labelStyle()
        textPaint.textSize = sizePx
        textPaint.typeface = resolvedLabelTypeface(owner.textEnvironment, weight)
    }

    private fun itemWidth(index: Int): Float {
        styleText()
        val hasIcon = owner.icons.getOrNull(index)?.isNotEmpty() == true
        val icon = if (hasIcon) 24f * d + 8f * d else 0f
        return 24f * d + icon + textPaint.measureText(owner.items[index]) + 24f * d
    }

    fun contentSize(): Pair<Int, Int> {
        val n = owner.items.size
        val w = (0 until n).maxOfOrNull(::itemWidth) ?: 0f
        val h = n * rowH + (n - 1).coerceAtLeast(0) * between
        return kotlin.math.ceil(w).toInt() to kotlin.math.ceil(h).toInt()
    }

    private fun rowTop(index: Int): Float = index * (rowH + between)

    private fun indexAt(x: Float, y: Float): Int {
        for (i in owner.items.indices) {
            val top = rowTop(i)
            if (y < top || y >= top + rowH) continue
            val iw = itemWidth(i)
            val left = if (owner.rtl) 0f else width - iw
            if (x >= left && x < left + iw) return i
        }
        return -1
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pressedIndex = indexAt(event.x, event.y)
                invalidate()
                return pressedIndex >= 0
            }
            MotionEvent.ACTION_UP -> {
                val i = pressedIndex
                pressedIndex = -1
                invalidate()
                if (i >= 0 && indexAt(event.x, event.y) == i) owner.select(i)
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                pressedIndex = -1
                invalidate()
            }
        }
        return false
    }

    override fun onDraw(canvas: Canvas) {
        val colors = owner.itemColors()
        val n = owner.items.size
        val t = owner.openProgress.coerceIn(0f, 1f)
        styleText()
        val fm = textPaint.fontMetrics
        for (i in 0 until n) {
            // Items nearest the toggle arrive first.
            val order = (n - 1 - i).toFloat()
            val local = ((t * (n + 1) - order) / 2f).coerceIn(0f, 1f)
            if (local <= 0f) continue
            val fullW = itemWidth(i)
            val iw = max(rowH, fullW * local)
            val top = rowTop(i)
            val left = if (owner.rtl) 0f else width - iw
            rectF.set(left, top, left + iw, top + rowH)
            fillPaint.color = argbWithAlpha(colors.item, local)
            canvas.drawRoundRect(rectF, rowH / 2f, rowH / 2f, fillPaint)
            if (pressedIndex == i) {
                fillPaint.color = argbWithAlpha(colors.onItem, 0.10f)
                canvas.drawRoundRect(rectF, rowH / 2f, rowH / 2f, fillPaint)
            }
            canvas.save()
            canvas.clipRect(rectF)
            val ink = argbWithAlpha(colors.onItem, local)
            val icon = owner.icons.getOrNull(i)?.takeIf(String::isNotEmpty)
            var x = if (owner.rtl) left + iw - 24f * d else left + 24f * d
            val cy = top + rowH / 2f
            if (icon != null) {
                val cx = if (owner.rtl) x - 12f * d else x + 12f * d
                ViewVectorIcons.draw(canvas, icon, cx, cy, 24f * d, ink, false, iconPaint, textPaint, iconPath, RectF())
                x = if (owner.rtl) x - 32f * d else x + 32f * d
            }
            textPaint.color = ink
            textPaint.textAlign = if (owner.rtl) Paint.Align.RIGHT else Paint.Align.LEFT
            canvas.drawText(owner.items[i], x, cy - (fm.ascent + fm.descent) / 2f, textPaint)
            canvas.restore()
        }
    }
}

internal class ViewFabMenuBinding(
    override val id: String = ViewBuiltinsPlugin.FAB_MENU,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<FabMenuProps> {
    override val codec = FabMenuCodec
    override val behaviors = listOf("accessible_name", "menu", "press", "toggle")
    override val metrics = mapOf("fab_menu" to VIEW_FAB_MENU_METRICS)

    override fun createView(context: Context): View = PerigeeFabMenuView(context)

    override fun updateView(view: View, node: ViewNodeScope<FabMenuProps>) {
        (view as PerigeeFabMenuView).bindFabMenu(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<FabMenuProps>) {
        (view as PerigeeFabMenuView).refreshPalette(node.theme)
    }
}

private fun lerpArgb(from: Int, to: Int, t: Float): Int {
    fun ch(shift: Int): Int {
        val a = (from ushr shift) and 0xFF
        val b = (to ushr shift) and 0xFF
        return (a + ((b - a) * t)).toInt().coerceIn(0, 255)
    }
    return (ch(24) shl 24) or (ch(16) shl 16) or (ch(8) shl 8) or ch(0)
}
