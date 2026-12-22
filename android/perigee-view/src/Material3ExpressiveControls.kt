package dev.perigee.view

import android.animation.ValueAnimator
import android.annotation.TargetApi
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Outline
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.RenderNode
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.text.TextPaint
import android.text.TextUtils
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.accessibility.AccessibilityNodeInfo
import android.view.animation.LinearInterpolator
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlLabel
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.FabCodec
import dev.perigee.builtins.generated.FabProps
import dev.perigee.builtins.generated.FabSize
import dev.perigee.builtins.generated.FloatingToolbarCodec
import dev.perigee.builtins.generated.FloatingToolbarProps
import dev.perigee.builtins.generated.LoadingIndicatorCodec
import dev.perigee.builtins.generated.LoadingIndicatorProps
import dev.perigee.builtins.generated.ProgressCodec
import dev.perigee.builtins.generated.ProgressProps
import dev.perigee.builtins.generated.ProgressVariant
import dev.perigee.builtins.generated.ScreenCodec
import dev.perigee.builtins.generated.ScreenProps
import dev.perigee.builtins.generated.SegmentedCodec
import dev.perigee.builtins.generated.SegmentedProps
import dev.perigee.builtins.generated.SheetCodec
import dev.perigee.builtins.generated.SheetProps
import dev.perigee.builtins.generated.SplitButtonCodec
import dev.perigee.builtins.generated.SplitButtonProps
import dev.perigee.builtins.generated.SplitButtonSize
import dev.perigee.builtins.generated.SplitButtonVariant
import dev.perigee.builtins.generated.TabsBarScroll
import dev.perigee.builtins.generated.TabsBarStyle
import dev.perigee.builtins.generated.TabsCodec
import dev.perigee.builtins.generated.TabsProps
import dev.perigee.builtins.generated.TextInputCodec
import dev.perigee.builtins.generated.TextInputProps
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

internal fun blendArgb(base: Int, overlay: Int, amount: Float): Int {
    val t = amount.coerceIn(0f, 1f)
    val inv = 1f - t
    val a = (((base ushr 24) and 0xFF) * inv + ((overlay ushr 24) and 0xFF) * t).roundToInt().coerceIn(0, 255)
    val r = (((base ushr 16) and 0xFF) * inv + ((overlay ushr 16) and 0xFF) * t).roundToInt().coerceIn(0, 255)
    val g = (((base ushr 8) and 0xFF) * inv + ((overlay ushr 8) and 0xFF) * t).roundToInt().coerceIn(0, 255)
    val b = ((base and 0xFF) * inv + (overlay and 0xFF) * t).roundToInt().coerceIn(0, 255)
    return (a shl 24) or (r shl 16) or (g shl 8) or b
}

internal fun computeExpressiveButtonCornerRadiusPx(
    visualHeightPx: Float,
    density: Float,
    pressProgress: Float,
): Float {
    val pill = (visualHeightPx / 2f).coerceAtLeast(0f)
    // Official ButtonSmallTokens: full pill at rest -> Small (8dp) when pressed.
    val pressed = (Material3ShapeScale.SMALL_DP * density).coerceAtMost(pill)
    val t = pressProgress.coerceIn(0f, 1f)
    return pill + (pressed - pill) * t
}

internal fun computeConnectedSegmentRadii(
    index: Int,
    count: Int,
    isSelected: Boolean,
    outerRadiusPx: Float,
    innerRadiusPx: Float,
    rtl: Boolean,
): FloatArray {
    if (isSelected || count <= 1) {
        return FloatArray(8) { outerRadiusPx }
    }
    val visualIndex = if (rtl) count - 1 - index else index
    val left = if (visualIndex == 0) outerRadiusPx else innerRadiusPx
    val right = if (visualIndex == count - 1) outerRadiusPx else innerRadiusPx
    return floatArrayOf(left, left, right, right, right, right, left, left)
}

internal data class FloatingPillBounds(
    val left: Float,
    val top: Float,
    val right: Float,
    val bottom: Float,
) {
    val width: Float get() = (right - left).coerceAtLeast(0f)
    val height: Float get() = (bottom - top).coerceAtLeast(0f)
    val centerY: Float get() = (top + bottom) * 0.5f
}

internal const val M3_FLOATING_TAB_BAR_DEFAULT_BOTTOM_MARGIN_DP: Float = 10f

internal fun computeFloatingPillBounds(
    viewWidthPx: Float,
    viewHeightPx: Float,
    tabCount: Int,
    density: Float,
    bottomSafeAreaPx: Float,
    bottomMarginDp: Float = M3_FLOATING_TAB_BAR_DEFAULT_BOTTOM_MARGIN_DP,
): FloatingPillBounds {
    val pillH = 62f * density
    val marginH = 12f * density
    val marginBottomPx = bottomMarginDp.coerceIn(0f, 64f) * density
    val floatBottom = marginBottomPx + bottomSafeAreaPx
    val maxAvailW = (viewWidthPx - marginH * 2f).coerceAtLeast(0f)
    val desiredW = (tabCount.coerceAtLeast(1) * 94f * density).coerceIn(216f * density, 388f * density)
    val pillW = desiredW.coerceAtMost(maxAvailW)
    val left = (viewWidthPx - pillW) / 2f
    val bottom = (viewHeightPx - floatBottom).coerceAtLeast(pillH)
    val top = (bottom - pillH).coerceAtLeast(0f)
    return FloatingPillBounds(left, top, left + pillW, bottom)
}

internal fun material3TabsContentClipBottomPx(
    viewHeightPx: Int,
    safeBottomPx: Float,
    edgeToEdge: Boolean,
): Float =
    if (edgeToEdge) {
        viewHeightPx.toFloat().coerceAtLeast(0f)
    } else {
        (viewHeightPx.toFloat() - safeBottomPx).coerceAtLeast(0f)
    }

internal fun isPointInFloatingPill(
    x: Float,
    y: Float,
    capsule: FloatingPillBounds,
    density: Float,
): Boolean =
    y >= capsule.top - 6f * density &&
        y <= capsule.bottom + 6f * density &&
        x >= capsule.left - 8f * density &&
        x <= capsule.right + 8f * density

internal fun hasEdgeToEdgeDescendant(group: ViewGroup): Boolean {
    for (i in 0 until group.childCount) {
        val child = group.getChildAt(i) ?: continue
        if (child.visibility == View.GONE) continue
        if (child is EdgeToEdgeHost && child.isEdgeToEdge) return true
        if (child is ViewGroup && hasEdgeToEdgeDescendant(child)) return true
    }
    return false
}

// --- Material 3 Expressive Floating Pill Navigation Bar (`@perigee/tabs`) ---

internal const val M3_FLOATING_TAB_BAR_RESERVE_DP: Float = 84f

/**
 * Floating pill tabs overlay scrolled child content (matching iOS Liquid Glass tabs and M3
 * Expressive floating nav bars), so `tabs.bar` reserves `0dp` inset and child content flows
 * cleanly beneath the translucent floating capsule while staying clipped above the system
 * navigation safe area.
 */
internal val M3_TABS_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, 0f, 0f, 0f),
    minWidth = 0f,
    minHeight = 0f,
)

/** `NavigationBarTokens.ContainerHeight`: the docked (short) navigation bar. */
internal const val M3_DOCKED_TAB_BAR_HEIGHT_DP: Float = 64f

/** A docked bar reserves its own height, so content ends above it. */
internal val M3_DOCKED_TABS_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, 0f, 0f, M3_DOCKED_TAB_BAR_HEIGHT_DP),
    minWidth = 0f,
    minHeight = M3_DOCKED_TAB_BAR_HEIGHT_DP,
)

/**
 * The docked bar's rect: full width and 64dp tall, lifted above the part of the view that sits
 * under the system navigation bar ([navOverlapPx]) while its container still fills that part.
 */
internal fun computeDockedBarBounds(
    viewWidthPx: Float,
    viewHeightPx: Float,
    density: Float,
    navOverlapPx: Float,
): FloatingPillBounds {
    val barH = M3_DOCKED_TAB_BAR_HEIGHT_DP * density
    val bottom = (viewHeightPx - navOverlapPx.coerceAtLeast(0f)).coerceAtLeast(barH.coerceAtMost(viewHeightPx))
    return FloatingPillBounds(0f, (bottom - barH).coerceAtLeast(0f), viewWidthPx, bottom)
}

internal data class Material3TabActivePillStyle(
    val fill: Int,
    val rim: Int,
    val ink: Int,
)

internal fun resolveMaterial3TabActivePillStyle(
    tokens: Material3ColorTokens,
    @Suppress("UNUSED_PARAMETER") useAccentOverride: Boolean,
    dark: Boolean,
): Material3TabActivePillStyle =
    if (dark) {
        Material3TabActivePillStyle(
            fill = argbWithAlpha(tokens.onSurface, 0.13f),
            rim = argbWithAlpha(tokens.onSurface, 0.10f),
            ink = tokens.onSurface,
        )
    } else {
        Material3TabActivePillStyle(
            fill = argbWithAlpha(tokens.primaryContainer, 0.72f),
            rim = argbWithAlpha(tokens.primary, 0.16f),
            ink = tokens.onPrimaryContainer,
        )
    }

private const val M3_TABS_BAR_ELEVATION_DP: Float = 10f

/**
 * A pill with the platform's own elevation shadow, as `Surface(shadowElevation)` draws it. It is a
 * render node inside its view's drawing, because only the pill casts a shadow and not the view.
 * API 29 and later, on hardware canvases.
 */
@TargetApi(Build.VERSION_CODES.Q)
private class ElevatedCapsule {
    private val node = RenderNode("perigee-tabs-bar")
    private val outline = Outline()

    fun draw(canvas: Canvas, bounds: RectF, elevationPx: Float, paint: Paint) {
        val w = bounds.width()
        val h = bounds.height()
        node.setPosition(0, 0, ceil(w).toInt(), ceil(h).toInt())
        node.elevation = elevationPx
        outline.setRoundRect(0, 0, w.roundToInt(), h.roundToInt(), h / 2f)
        outline.alpha = 1f
        node.setOutline(outline)
        node.beginRecording().drawRoundRect(0f, 0f, w, h, h / 2f, h / 2f, paint)
        node.endRecording()
        val save = canvas.save()
        canvas.translate(bounds.left, bounds.top)
        canvas.enableZ()
        canvas.drawRenderNode(node)
        canvas.disableZ()
        canvas.restoreToCount(save)
    }
}

internal fun tabsBarInteractive(barVisible: Boolean, tabCount: Int): Boolean = barVisible && tabCount > 0

/**
 * Material 3 Expressive Floating Pill Navigation Bar:
 * - Centered `62dp` full-pill floating capsule (`14dp` horizontal margin, floating `10dp` above
 *   system navigation safe area) with `~96%`-alpha `surfaceContainerHigh` tonal fill, `1dp`
 *   `outlineVariant` hairline rim, and the platform's `10dp` elevation shadow over scrolled content.
 * - Full-pill translucent active indicator (`5dp` inset) with a subtle `1dp` rim, driven by
 *   `MotionScheme.Expressive.FastSpatial` spring physics with subtle transition stretch and
 *   horizontal drag scrubbing across tabs.
 * - Clips child content cleanly above the bottom system navigation inset while allowing content
 *   to scroll underneath the floating pill.
 */
internal fun tabsBarInteractive(barVisible: Boolean, tabCount: Int): Boolean = barVisible && tabCount > 0

/** Computes settled slot after scrubbing along the tab bar (`current + velocity * 0.14` slots). */
internal fun computeScrubSettledSlot(currentSlot: Float, velocitySlotsPerSec: Float, count: Int): Int {
    if (count <= 1) return 0
    return (currentSlot + velocitySlotsPerSec * 0.14f).roundToInt().coerceIn(0, count - 1)
}

/** Accumulates 1:1 vertical scroll offset for `bar_scroll = "exit_always"` clamped to `[0, maxHidePx]`. */
internal fun accumulateBarScrollOffset(currentPx: Float, dyPx: Float, maxHidePx: Float): Float =
    (currentPx + dyPx).coerceIn(0f, maxHidePx.coerceAtLeast(0f))

/** Returns true when an `exit_always` tab bar has scrolled past the 50% snap threshold. */
internal fun shouldSnapBarHidden(offsetPx: Float, maxHidePx: Float): Boolean =
    maxHidePx > 0f && offsetPx >= maxHidePx * 0.5f

class Material3TabsView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: TabsProps = TabsCodec.initial
    private var tabs: List<String> = emptyList()
    private var tabIcons: List<String> = emptyList()
    private var tabIconPaths: List<String> = emptyList()
    private var tabBadges: List<String> = emptyList()
    private var textEnv: ViewTextEnvironment? = null
    private var onSelectCallback: ((String) -> Unit)? = null
    private var onLongPressCallback: ((String) -> Unit)? = null

    private var animatedTabIndex: Float = -1f
    private var transitionStretch: Float = 0f
    private var scrubLiftProgress: Float = 0f
    private var tabSlideAnimator: ValueAnimator? = null
    private var barVisibilityProgress: Float = 1f
    private var barVisibilityAnimator: ValueAnimator? = null
    private var barScrollOffsetPx: Float = 0f
    private var barScrollSnapAnimator: ValueAnimator? = null
    private var pressedTabIndex: Int = -1
    private var lastScrubbedSlotIndex: Int = -1
    private var scrubbing: Boolean = false
    private var longPressTriggered: Boolean = false
    private var touchDownX: Float = 0f
    private var touchDownY: Float = 0f
    private var velocityTracker: VelocityTracker? = null
    private val touchSlop: Int = runCatching { ViewConfiguration.get(context).scaledTouchSlop }.getOrDefault(12)
    private val longPressTimeoutMs: Long = runCatching { ViewConfiguration.getLongPressTimeout().toLong() }.getOrDefault(400L)
    private val longPressRunnable = Runnable {
        if (!scrubbing && pressedTabIndex in tabs.indices && onLongPressCallback != null) {
            longPressTriggered = true
            val tab = tabs[pressedTabIndex]
            pressedTabIndex = -1
            runCatching { performHapticFeedback(HapticFeedbackConstants.LONG_PRESS) }
            onLongPressCallback?.invoke(tab)
            invalidate()
        }
    }

    internal val isPagerLinked: Boolean get() = props.linkPager
    internal val isExitAlwaysBarScroll: Boolean get() = props.barScroll == TabsBarScroll.ExitAlways && props.barVisible

    private var barNode: ElevatedCapsule? = null
    private val barPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val rimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val indicatorPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val pressPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val badgePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val badgeRect = RectF()
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val badgeTextPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val pillRect = RectF()
    private val rimRect = RectF()
    private val indicatorRect = RectF()

    init {
        clipChildren = true
    }

    fun bindMaterial3Tabs(node: ViewNodeScope<TabsProps>) {
        val nextProps = node.props
        val nextTabs = parseViewTabLabels(nextProps.labels)
        val prevIndex = tabs.indexOf(props.selected)
        val nextIndex = nextTabs.indexOf(nextProps.selected)
        val visibilityChanged = nextProps.barVisible != props.barVisible

        props = nextProps
        tabs = nextTabs
        tabIcons = parseDelimitedListPreserveEmpty(nextProps.icons)
        tabIconPaths = parseDelimitedListPreserveEmpty(nextProps.iconPaths)
        tabBadges = parseDelimitedListPreserveEmpty(nextProps.badges)
        textEnv = node.textEnvironment
        onSelectCallback = { tab -> node.emit(TabsCodec.onSelect(tab)) }
        onLongPressCallback = if (node.emitter.handles(TabsCodec.ON_LONG_PRESS)) {
            { tab -> node.emit(TabsCodec.onLongPress(tab)) }
        } else {
            null
        }
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))

        if (!nextProps.barVisible || nextProps.barScroll != TabsBarScroll.ExitAlways) {
            barScrollSnapAnimator?.cancel()
            barScrollSnapAnimator = null
            barScrollOffsetPx = 0f
        }
        if (!nextProps.barVisible) {
            cancelPendingLongPress()
            scrubbing = false
            scrubLiftProgress = 0f
            pressedTabIndex = -1
            transitionStretch = 0f
        }
        if (visibilityChanged) {
            animateBarVisibility(nextProps.barVisible)
        } else if (barVisibilityAnimator == null) {
            barVisibilityProgress = if (nextProps.barVisible) 1f else 0f
        }
        if (prevIndex != nextIndex && barScrollOffsetPx > 0f) {
            snapBarScrollOffset(0f)
        }
        if (!scrubbing) {
            animateIndicator(prevIndex, nextIndex)
        }
        invalidate()
    }

    private fun cancelPendingLongPress() {
        removeCallbacks(longPressRunnable)
    }

    private fun findLinkedPager(): PerigeePagerView? {
        if (!props.linkPager) return null
        val queue = ArrayDeque<ViewGroup>()
        queue.add(this)
        while (queue.isNotEmpty()) {
            val group = queue.removeFirst()
            for (i in 0 until group.childCount) {
                val child = group.getChildAt(i)
                if (child is PerigeePagerView) return child
                if (child is ViewGroup && child !is Material3TabsView) {
                    queue.add(child)
                }
            }
        }
        return null
    }

    internal fun onLinkedPagerScrolled(fractionalPage: Float) {
        if (!props.linkPager || scrubbing || tabs.isEmpty()) return
        tabSlideAnimator?.cancel()
        tabSlideAnimator = null
        val clamped = fractionalPage.coerceIn(0f, tabs.lastIndex.toFloat())
        val frac = clamped - kotlin.math.floor(clamped)
        animatedTabIndex = clamped
        transitionStretch = (sin(frac * PI).toFloat().coerceAtLeast(0f)) * 0.35f
        invalidate()
    }

    private fun maxBarHidePx(): Float {
        val capsule = floatingCapsule()
        return (capsule.height + bottomSafeAreaPx() + props.barBottomMargin.toFloat() * hostDensity + 24f * hostDensity)
            .coerceAtLeast(1f)
    }

    internal fun onNestedScrollDelta(dyPx: Float, scrollY: Int) {
        if (!isExitAlwaysBarScroll) return
        barScrollSnapAnimator?.cancel()
        barScrollSnapAnimator = null
        val maxHide = maxBarHidePx()
        barScrollOffsetPx = if (scrollY <= 0) {
            0f
        } else {
            accumulateBarScrollOffset(barScrollOffsetPx, dyPx, maxHide)
        }
        invalidate()
    }

    internal fun onNestedScrollSettled(scrollY: Int) {
        if (!isExitAlwaysBarScroll) return
        val maxHide = maxBarHidePx()
        val target = if (scrollY <= 0) {
            0f
        } else if (shouldSnapBarHidden(barScrollOffsetPx, maxHide)) {
            maxHide
        } else {
            0f
        }
        snapBarScrollOffset(target)
    }

    private fun snapBarScrollOffset(targetPx: Float) {
        barScrollSnapAnimator?.cancel()
        barScrollSnapAnimator = null
        if (!isAttachedToWindow || !canRunViewAnimators() || abs(barScrollOffsetPx - targetPx) < 0.5f) {
            barScrollOffsetPx = targetPx
            invalidate()
            return
        }
        val start = barScrollOffsetPx
        val spring = Material3MotionScheme.StandardFastSpatial
        barScrollSnapAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = spring.settledDurationMs()
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                val t = anim.animatedValue as Float
                barScrollOffsetPx = (start + (targetPx - start) * t).coerceIn(0f, maxBarHidePx())
                invalidate()
            }
            start()
        }
    }

    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)
        if (onLongPressCallback != null && tabs.isNotEmpty()) {
            info.isLongClickable = true
            info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_LONG_CLICK)
        }
    }

    override fun performAccessibilityAction(action: Int, arguments: android.os.Bundle?): Boolean {
        if (action == AccessibilityNodeInfo.ACTION_LONG_CLICK && onLongPressCallback != null && tabs.isNotEmpty()) {
            val targetTab = props.selected.takeIf { it in tabs } ?: tabs.first()
            onLongPressCallback?.invoke(targetTab)
            return true
        }
        return super.performAccessibilityAction(action, arguments)
    }

    private fun animateBarVisibility(visible: Boolean) {
        barVisibilityAnimator?.cancel()
        barVisibilityAnimator = null
        val target = if (visible) 1f else 0f
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            barVisibilityProgress = target
            return
        }
        val start = barVisibilityProgress
        val spring = Material3MotionScheme.ExpressiveFastSpatial
        barVisibilityAnimator = ValueAnimator.ofFloat(start, target).apply {
            duration = spring.settledDurationMs()
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                barVisibilityProgress = (anim.animatedValue as Float).coerceIn(0f, 1f)
                invalidate()
            }
            start()
        }
    }

    private fun animateIndicator(prevIndex: Int, nextIndex: Int) {
        tabSlideAnimator?.cancel()
        tabSlideAnimator = null
        if (nextIndex < 0 || prevIndex < 0 || prevIndex == nextIndex || !isAttachedToWindow || !canRunViewAnimators()) {
            animatedTabIndex = nextIndex.toFloat()
            transitionStretch = 0f
            return
        }
        val start = if (animatedTabIndex >= 0f) animatedTabIndex else prevIndex.toFloat()
        val spring = Material3MotionScheme.ExpressiveFastSpatial
        tabSlideAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = spring.settledDurationMs()
            interpolator = spring.toInterpolator()
            addUpdateListener { animator ->
                val p = animator.animatedValue as Float
                animatedTabIndex = start + (nextIndex.toFloat() - start) * p
                val rawFrac = animator.animatedFraction
                transitionStretch = sin(rawFrac * PI).toFloat().coerceAtLeast(0f)
                invalidate()
            }
            start()
        }
    }

    override fun onDetachedFromWindow() {
        cancelPendingLongPress()
        velocityTracker?.recycle()
        velocityTracker = null
        tabSlideAnimator?.cancel()
        tabSlideAnimator = null
        barVisibilityAnimator?.cancel()
        barVisibilityAnimator = null
        barScrollSnapAnimator?.cancel()
        barScrollSnapAnimator = null
        super.onDetachedFromWindow()
    }

    private fun bottomSafeAreaPx(): Float {
        val insets = runCatching { rootWindowInsets }.getOrNull() ?: return 0f
        val rawBottom = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            insets.getInsets(WindowInsets.Type.navigationBars()).bottom
        } else {
            @Suppress("DEPRECATION")
            insets.systemWindowInsetBottom
        }
        val maxReserve = (height - M3_FLOATING_TAB_BAR_RESERVE_DP * hostDensity).coerceAtLeast(0f)
        return rawBottom.toFloat().coerceIn(0f, maxReserve)
    }

    private val docked: Boolean get() = props.barStyle == TabsBarStyle.Docked

    /** How far this view reaches under the system navigation bar, in pixels. */
    private fun navOverlapPx(): Float {
        val navBottom = bottomSafeAreaPx()
        if (navBottom <= 0f) return 0f
        val root = rootView ?: return 0f
        val location = IntArray(2)
        getLocationInWindow(location)
        val windowBottom = root.height.toFloat()
        val viewBottom = location[1] + height.toFloat()
        return (viewBottom - (windowBottom - navBottom)).coerceIn(0f, navBottom)
    }

    private fun floatingCapsule(): FloatingPillBounds =
        if (docked) {
            computeDockedBarBounds(width.toFloat(), height.toFloat(), hostDensity, navOverlapPx())
        } else {
            computeFloatingPillBounds(
                width.toFloat(),
                height.toFloat(),
                tabs.size,
                hostDensity,
                bottomSafeAreaPx(),
                props.barBottomMargin.toFloat(),
            )
        }

    private fun cellInsetPx(): Float = if (docked) 0f else 5f * hostDensity

    private fun tabIndexAt(x: Float, capsule: FloatingPillBounds): Int {
        if (tabs.isEmpty() || capsule.width <= 0f) return -1
        val inset = cellInsetPx()
        val innerLeft = capsule.left + inset
        val innerW = (capsule.width - inset * 2f).coerceAtLeast(1f)
        val cellW = innerW / tabs.size.toFloat()
        val raw = ((x - innerLeft) / cellW).toInt().coerceIn(0, tabs.lastIndex)
        return if (rtlMirror) tabs.lastIndex - raw else raw
    }

    private fun continuousTabPosition(x: Float, capsule: FloatingPillBounds): Float {
        if (tabs.size <= 1 || capsule.width <= 0f) return 0f
        val inset = cellInsetPx()
        val innerLeft = capsule.left + inset
        val innerW = (capsule.width - inset * 2f).coerceAtLeast(1f)
        val cellW = innerW / tabs.size.toFloat()
        val raw = ((x - innerLeft) / cellW - 0.5f).coerceIn(0f, tabs.lastIndex.toFloat())
        return if (rtlMirror) tabs.lastIndex.toFloat() - raw else raw
    }

    private fun isPointInFloatingBar(x: Float, y: Float, capsule: FloatingPillBounds): Boolean {
        if (isExitAlwaysBarScroll && barScrollOffsetPx >= maxBarHidePx() * 0.85f) return false
        val adjustedY = y - barScrollOffsetPx
        return if (docked) adjustedY >= capsule.top && y <= height.toFloat() else isPointInFloatingPill(x, adjustedY, capsule, hostDensity)
    }

    override fun onInterceptTouchEvent(event: MotionEvent): Boolean {
        if (!tabsBarInteractive(props.barVisible, tabs.size) || width <= 0 || height <= 0) {
            return super.onInterceptTouchEvent(event)
        }
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            val capsule = floatingCapsule()
            if (isPointInFloatingBar(event.x, event.y, capsule)) {
                return true
            }
        }
        return super.onInterceptTouchEvent(event)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!tabsBarInteractive(props.barVisible, tabs.size) || width <= 0 || height <= 0) {
            return super.onTouchEvent(event)
        }
        val capsule = floatingCapsule()
        val inBar = isPointInFloatingBar(event.x, event.y, capsule)
        if (inBar || pressedTabIndex >= 0 || scrubbing || longPressTriggered) {
            val tracker = velocityTracker ?: VelocityTracker.obtain().also { velocityTracker = it }
            tracker.addMovement(event)
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    if (inBar) {
                        touchDownX = event.x
                        touchDownY = event.y
                        pressedTabIndex = tabIndexAt(event.x, capsule)
                        lastScrubbedSlotIndex = pressedTabIndex
                        scrubbing = false
                        longPressTriggered = false
                        cancelPendingLongPress()
                        if (onLongPressCallback != null && pressedTabIndex in tabs.indices) {
                            postDelayed(longPressRunnable, longPressTimeoutMs)
                        }
                        invalidate()
                        return true
                    }
                }
                MotionEvent.ACTION_MOVE -> {
                    if (longPressTriggered) return true
                    if (pressedTabIndex >= 0 || scrubbing) {
                        val movedX = abs(event.x - touchDownX)
                        val movedY = abs(event.y - touchDownY)
                        if (movedX > touchSlop || movedY > touchSlop) {
                            cancelPendingLongPress()
                        }
                        if (!scrubbing && movedX > touchSlop) {
                            scrubbing = true
                            scrubLiftProgress = 1f
                            tabSlideAnimator?.cancel()
                            tabSlideAnimator = null
                        }
                        if (scrubbing) {
                            val slot = continuousTabPosition(event.x, capsule)
                            animatedTabIndex = slot
                            transitionStretch = 0.65f
                            val nearestSlot = slot.roundToInt().coerceIn(0, tabs.lastIndex)
                            if (nearestSlot != lastScrubbedSlotIndex) {
                                lastScrubbedSlotIndex = nearestSlot
                                val tickHaptic = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                                    HapticFeedbackConstants.SEGMENT_TICK
                                } else {
                                    HapticFeedbackConstants.CLOCK_TICK
                                }
                                runCatching { performHapticFeedback(tickHaptic) }
                            }
                            pressedTabIndex = nearestSlot
                            findLinkedPager()?.scrubToFractionalPage(slot)
                            invalidate()
                        }
                        return true
                    }
                }
                MotionEvent.ACTION_UP -> {
                    cancelPendingLongPress()
                    val wasLongPress = longPressTriggered
                    longPressTriggered = false
                    val wasScrubbing = scrubbing
                    scrubbing = false
                    scrubLiftProgress = 0f
                    pressedTabIndex = -1
                    transitionStretch = 0f
                    if (wasLongPress) {
                        velocityTracker?.recycle()
                        velocityTracker = null
                        invalidate()
                        return true
                    }
                    val idx = if (wasScrubbing) {
                        tracker.computeCurrentVelocity(1000)
                        val inset = cellInsetPx()
                        val innerW = (capsule.width - inset * 2f).coerceAtLeast(1f)
                        val cellW = (innerW / tabs.size.toFloat()).coerceAtLeast(1f)
                        val velSlots = (if (rtlMirror) -tracker.xVelocity else tracker.xVelocity) / cellW
                        computeScrubSettledSlot(animatedTabIndex, velSlots, tabs.size)
                    } else if (inBar) {
                        tabIndexAt(event.x, capsule)
                    } else {
                        -1
                    }
                    velocityTracker?.recycle()
                    velocityTracker = null
                    if (idx in tabs.indices) {
                        if (wasScrubbing) {
                            findLinkedPager()?.settleToPage(idx, animate = true)
                            animateIndicator(animatedTabIndex.roundToInt(), idx)
                        }
                        onSelectCallback?.invoke(tabs[idx])
                    } else {
                        val current = tabs.indexOf(props.selected)
                        if (current in tabs.indices) {
                            findLinkedPager()?.settleToPage(current, animate = true)
                        }
                        animateIndicator(animatedTabIndex.roundToInt(), current)
                    }
                    invalidate()
                    return true
                }
                MotionEvent.ACTION_CANCEL -> {
                    cancelPendingLongPress()
                    longPressTriggered = false
                    scrubbing = false
                    scrubLiftProgress = 0f
                    pressedTabIndex = -1
                    transitionStretch = 0f
                    velocityTracker?.recycle()
                    velocityTracker = null
                    val current = tabs.indexOf(props.selected)
                    if (current in tabs.indices) {
                        findLinkedPager()?.settleToPage(current, animate = true)
                    }
                    animateIndicator(animatedTabIndex.roundToInt(), current)
                    invalidate()
                    return true
                }
            }
        }
        return super.onTouchEvent(event)
    }

    override fun dispatchDraw(canvas: Canvas) {
        val safeBottom = bottomSafeAreaPx()
        val edgeToEdge = hasEdgeToEdgeDescendant(this)
        // Edge-to-edge child screens draw behind the bottom gesture navigation area while
        // non-edge-to-edge content stays clipped above the bottom system navigation inset.
        val childClipBottom = material3TabsContentClipBottomPx(height, safeBottom, edgeToEdge)
        val childSave = canvas.save()
        canvas.clipRect(0f, 0f, width.toFloat(), childClipBottom)
        super.dispatchDraw(canvas)
        canvas.restoreToCount(childSave)

        val theme = themeScope
        if (theme == null || tabs.isEmpty() || barVisibilityProgress <= 0.001f || width <= 0 || height <= 0) return
        if (docked) {
            drawDockedBar(canvas, theme)
            return
        }

        val capsule = computeFloatingPillBounds(
            width.toFloat(),
            height.toFloat(),
            tabs.size,
            hostDensity,
            safeBottom,
            props.barBottomMargin.toFloat(),
        )
        val barSave = canvas.save()
        val visibilitySlidePx = if (barVisibilityProgress < 0.999f) {
            (1f - barVisibilityProgress) * (capsule.height + safeBottom + 24f * hostDensity)
        } else {
            0f
        }
        val totalSlidePx = visibilitySlidePx + barScrollOffsetPx
        if (totalSlidePx > 0.01f) {
            canvas.translate(0f, totalSlidePx)
        }
        if (scrubLiftProgress > 0.01f) {
            val liftScale = 1f + 0.025f * scrubLiftProgress
            canvas.translate(0f, -2f * hostDensity * scrubLiftProgress)
            canvas.scale(liftScale, liftScale, capsule.left + capsule.width * 0.5f, capsule.top + capsule.height * 0.5f)
        }
        val tokens = Material3ColorTokens.resolve(theme)
        pillRect.set(capsule.left, capsule.top, capsule.right, capsule.bottom)
        val pillR = capsule.height / 2f

        val effectiveDark = theme.isEffectiveDark()
        barPaint.color = argbWithAlpha(tokens.surfaceContainerHigh, if (effectiveDark) 0.96f else 0.97f)
        val elevated = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && canvas.isHardwareAccelerated
        if (elevated) {
            val capsuleNode = barNode ?: ElevatedCapsule().also { barNode = it }
            capsuleNode.draw(canvas, pillRect, M3_TABS_BAR_ELEVATION_DP * hostDensity, barPaint)
        } else {
            barPaint.setShadowLayer(
                M3_TABS_BAR_ELEVATION_DP * hostDensity,
                0f,
                4f * hostDensity,
                argbWithAlpha(0xFF000000.toInt(), 0.2f),
            )
            canvas.drawRoundRect(pillRect, pillR, pillR, barPaint)
            barPaint.clearShadowLayer()
        }

        computeBorderGeometry(pillRect.width(), pillRect.height(), 1f * hostDensity, pillR)?.let { g ->
            rimPaint.color = argbWithAlpha(tokens.outlineVariant, if (effectiveDark) 0.55f else 0.65f)
            rimPaint.strokeWidth = g.strokeWidth
            rimRect.set(pillRect.left + g.left, pillRect.top + g.top, pillRect.left + g.right, pillRect.top + g.bottom)
            canvas.drawRoundRect(rimRect, g.cornerRadius, g.cornerRadius, rimPaint)
        }

        val inset = 5f * hostDensity
        val innerLeft = pillRect.left + inset
        val innerW = (pillRect.width() - inset * 2f).coerceAtLeast(1f)
        val cellW = innerW / tabs.size.toFloat()
        val indicatorH = (pillRect.height() - inset * 2f).coerceAtLeast(1f)
        val indicatorR = indicatorH / 2f
        val contentCenterY = pillRect.centerY()
        val selectedIndex = tabs.indexOf(props.selected)

        // Theme-derived translucent active indicator pill with a subtle 1dp rim.
        val useAccentPill = theme.overrides(dev.perigee.api.ColorRole.Accent)
        val activeStyle = resolveMaterial3TabActivePillStyle(tokens, useAccentPill, effectiveDark)
        val activePillInk = activeStyle.ink

        // Spring-animated full-pill active indicator with subtle horizontal stretch during motion.
        if (selectedIndex in tabs.indices || scrubbing) {
            val logicalPos = if (animatedTabIndex >= 0f) {
                animatedTabIndex.coerceIn(0f, (tabs.size - 1).toFloat())
            } else {
                selectedIndex.toFloat()
            }
            val visualPos = if (rtlMirror) (tabs.size - 1).toFloat() - logicalPos else logicalPos
            val extraStretch = cellW * 0.12f * transitionStretch
            val cx = innerLeft + cellW * (visualPos + 0.5f)
            val indHalfW = (cellW * 0.5f + extraStretch * 0.5f)
            val left = (cx - indHalfW).coerceAtLeast(innerLeft)
            val right = (cx + indHalfW).coerceAtMost(innerLeft + innerW)
            indicatorRect.set(left, contentCenterY - indicatorH / 2f, right, contentCenterY + indicatorH / 2f)
            indicatorPaint.color = activeStyle.fill
            canvas.drawRoundRect(indicatorRect, indicatorR, indicatorR, indicatorPaint)
            computeBorderGeometry(indicatorRect.width(), indicatorRect.height(), 1f * hostDensity, indicatorR)?.let { g ->
                rimPaint.color = activeStyle.rim
                rimPaint.strokeWidth = g.strokeWidth
                rimRect.set(
                    indicatorRect.left + g.left,
                    indicatorRect.top + g.top,
                    indicatorRect.left + g.right,
                    indicatorRect.top + g.bottom,
                )
                canvas.drawRoundRect(rimRect, g.cornerRadius, g.cornerRadius, rimPaint)
            }
        }

        // Subtle press highlight on tapped tab.
        if (pressedTabIndex in tabs.indices && !scrubbing) {
            val visualPressed = if (rtlMirror) tabs.lastIndex - pressedTabIndex else pressedTabIndex
            val cx = innerLeft + cellW * (visualPressed + 0.5f)
            indicatorRect.set(
                (cx - cellW * 0.48f).coerceAtLeast(innerLeft),
                contentCenterY - indicatorH / 2f,
                (cx + cellW * 0.48f).coerceAtMost(innerLeft + innerW),
                contentCenterY + indicatorH / 2f,
            )
            pressPaint.color = argbWithAlpha(tokens.onSurface, 0.08f)
            canvas.drawRoundRect(indicatorRect, indicatorR, indicatorR, pressPaint)
        }

        val hasAnyIcon = tabIcons.any { it.isNotEmpty() } || tabIconPaths.any { it.isNotEmpty() }
        val fontScale = textEnv?.fontScale ?: 1f
        val labelSp = if (hasAnyIcon) 10.5f else 13f
        val labelLineH = spToPx(if (hasAnyIcon) 12f else 16f, hostDensity, fontScale, textEnv?.displayMetrics)
        labelPaint.textSize = spToPx(labelSp, hostDensity, fontScale, textEnv?.displayMetrics)
        val fm = labelPaint.fontMetrics
        val maxTextW = (cellW - 8f * hostDensity).coerceAtLeast(0f)

        for (i in tabs.indices) {
            val tab = tabs[i]
            val selected = i == selectedIndex
            val visualIndex = if (rtlMirror) tabs.lastIndex - i else i
            val cx = innerLeft + cellW * (visualIndex + 0.5f)
            val ink = if (selected) activePillInk else tokens.onSurfaceVariant
            val iconName = tabIcons.getOrNull(i).orEmpty()
            val iconPathData = tabIconPaths.getOrNull(i).orEmpty()
            val badgeText = tabBadges.getOrNull(i).orEmpty()

            if (hasAnyIcon && (iconName.isNotEmpty() || iconPathData.isNotEmpty())) {
                val baseIconBox = 21f * hostDensity
                val iconGap = 2f * hostDensity
                val stackH = baseIconBox + iconGap + labelLineH
                val stackTop = contentCenterY - stackH * 0.5f
                val iconCy = stackTop + baseIconBox * 0.5f
                val drawIconSize = if (selected) baseIconBox * 1.07f else baseIconBox
                if (iconPathData.isNotEmpty()) {
                    val hasCustomFilled = ViewVectorIcons.hasInlineFilledVariant(iconPathData)
                    ViewVectorIcons.drawSvgPath(
                        canvas = canvas,
                        svgPathData = iconPathData,
                        cx = cx,
                        cy = iconCy,
                        sizePx = drawIconSize,
                        color = ink,
                        filled = selected && hasCustomFilled,
                        paint = iconPaint,
                        path = iconPath,
                    )
                } else {
                    ViewVectorIcons.draw(
                        canvas = canvas,
                        name = iconName,
                        cx = cx,
                        cy = iconCy,
                        sizePx = drawIconSize,
                        color = ink,
                        filled = selected && ViewVectorIcons.hasFilledVariant(iconName),
                        paint = iconPaint,
                        textPaint = labelPaint,
                        path = iconPath,
                    )
                }
                labelPaint.textSize = spToPx(labelSp, hostDensity, fontScale, textEnv?.displayMetrics)
                labelPaint.color = ink
                labelPaint.typeface = resolvedLabelTypeface(textEnv, if (selected) 600 else 500)
                val drawn = TextUtils.ellipsize(tab, labelPaint, maxTextW, TextUtils.TruncateAt.END).toString()
                val labelCy = stackTop + baseIconBox + iconGap + labelLineH * 0.5f
                canvas.drawText(drawn, cx, labelCy - (fm.ascent + fm.descent) / 2f, labelPaint)
            } else {
                labelPaint.color = ink
                labelPaint.typeface = resolvedLabelTypeface(textEnv, if (selected) 600 else 500)
                val drawn = TextUtils.ellipsize(tab, labelPaint, maxTextW, TextUtils.TruncateAt.END).toString()
                canvas.drawText(drawn, cx, contentCenterY - (fm.ascent + fm.descent) / 2f, labelPaint)
            }

            // Optional notification badge dot or count pill.
            if (badgeText.isNotEmpty()) {
                val bx = cx + 12f * hostDensity
                val by = pillRect.top + inset + 9f * hostDensity
                badgePaint.color = theme.resolve(dev.perigee.api.ColorRole.Critical, dev.perigee.api.ColorPart.Fill)
                if (badgeText == "•" || badgeText == ".") {
                    canvas.drawCircle(bx, by, 3.5f * hostDensity, badgePaint)
                } else {
                    badgeTextPaint.textSize = 9f * hostDensity
                    badgeTextPaint.color = theme.resolve(dev.perigee.api.ColorRole.Critical, dev.perigee.api.ColorPart.Ink)
                    badgeTextPaint.typeface = resolvedLabelTypeface(textEnv, 700)
                    val bw = (badgeTextPaint.measureText(badgeText) + 8f * hostDensity).coerceAtLeast(14f * hostDensity)
                    val bh = 14f * hostDensity
                    badgeRect.set(bx - bw * 0.5f, by - bh * 0.5f, bx + bw * 0.5f, by + bh * 0.5f)
                    canvas.drawRoundRect(badgeRect, bh * 0.5f, bh * 0.5f, badgePaint)
                    val bfm = badgeTextPaint.fontMetrics
                    canvas.drawText(badgeText, bx, by - (bfm.ascent + bfm.descent) * 0.5f, badgeTextPaint)
                }
            }
        }
        canvas.restoreToCount(barSave)
    }

    /**
     * Material 3 Expressive docked short navigation bar (`ShortNavigationBar`,
     * `NavigationBarTokens`, `NavigationBarVerticalItemTokens`): a flat 64dp `surfaceContainer`
     * bar; each item stacks a 56×32dp `secondaryContainer` indicator around a 24dp icon, 4dp of
     * space and a Label Medium label, with 6dp above and below. The indicator grows in from its
     * centre as the selection arrives.
     */
    private fun drawDockedBar(canvas: Canvas, theme: ViewTheme) {
        val bar = computeDockedBarBounds(width.toFloat(), height.toFloat(), hostDensity, navOverlapPx())
        val barSave = canvas.save()
        if (barVisibilityProgress < 0.999f) {
            canvas.translate(0f, (1f - barVisibilityProgress) * (height - bar.top))
        }
        val tokens = Material3ColorTokens.resolve(theme)
        barPaint.color = tokens.surfaceContainer
        canvas.drawRect(0f, bar.top, width.toFloat(), height.toFloat(), barPaint)

        val cellW = bar.width / tabs.size.toFloat()
        val selectedIndex = tabs.indexOf(props.selected)
        val hasAnyIcon = tabIcons.any { it.isNotEmpty() }
        val fontScale = textEnv?.fontScale ?: 1f
        labelPaint.textSize = spToPx(12f, hostDensity, fontScale, textEnv?.displayMetrics)
        labelPaint.letterSpacing = 0.5f / 12f
        val fm = labelPaint.fontMetrics
        val indicatorW = 56f * hostDensity
        val indicatorH = 32f * hostDensity
        val iconSize = 24f * hostDensity
        val indicatorTop = bar.top + 6f * hostDensity
        val labelCenterY = indicatorTop + indicatorH + 4f * hostDensity + 8f * hostDensity
        val maxTextW = (cellW - 8f * hostDensity).coerceAtLeast(0f)
        val arrival = if (animatedTabIndex >= 0f && selectedIndex >= 0) {
            (1f - abs(animatedTabIndex - selectedIndex)).coerceIn(0f, 1f)
        } else {
            1f
        }

        for (i in tabs.indices) {
            val selected = i == selectedIndex
            val visualIndex = if (rtlMirror) tabs.lastIndex - i else i
            val cx = cellW * (visualIndex + 0.5f)
            val iconName = tabIcons.getOrNull(i).orEmpty()
            val showIcon = hasAnyIcon && iconName.isNotEmpty()
            val label = tabs[i]
            labelPaint.typeface = resolvedLabelTypeface(textEnv, if (selected) 700 else 500)
            val drawn = TextUtils.ellipsize(label, labelPaint, maxTextW, TextUtils.TruncateAt.END).toString()
            // Labels without icons sit inside the indicator, centred in the bar.
            val pillCy = if (showIcon) indicatorTop + indicatorH / 2f else bar.centerY
            val pillW = if (showIcon) indicatorW else (labelPaint.measureText(drawn) + 32f * hostDensity).coerceAtMost(cellW)

            if (selected || (pressedTabIndex == i && !scrubbing)) {
                val grow = if (selected) arrival else 1f
                val halfW = pillW / 2f * grow
                indicatorRect.set(cx - halfW, pillCy - indicatorH / 2f, cx + halfW, pillCy + indicatorH / 2f)
                indicatorPaint.color = if (selected) tokens.secondaryContainer else argbWithAlpha(tokens.onSurface, 0.08f)
                canvas.drawRoundRect(indicatorRect, indicatorH / 2f, indicatorH / 2f, indicatorPaint)
            }

            val iconInk = if (selected) tokens.onSecondaryContainer else tokens.onSurfaceVariant
            val labelInk = if (selected) tokens.secondary else tokens.onSurfaceVariant
            if (showIcon) {
                ViewVectorIcons.draw(
                    canvas = canvas,
                    name = iconName,
                    cx = cx,
                    cy = pillCy,
                    sizePx = iconSize,
                    color = iconInk,
                    filled = selected,
                    paint = iconPaint,
                    textPaint = labelPaint,
                    path = iconPath,
                )
                labelPaint.textSize = spToPx(12f, hostDensity, fontScale, textEnv?.displayMetrics)
                labelPaint.typeface = resolvedLabelTypeface(textEnv, if (selected) 700 else 500)
                labelPaint.color = labelInk
                canvas.drawText(drawn, cx, labelCenterY - (fm.ascent + fm.descent) / 2f, labelPaint)
            } else {
                labelPaint.color = if (selected) tokens.onSecondaryContainer else tokens.onSurfaceVariant
                canvas.drawText(drawn, cx, pillCy - (fm.ascent + fm.descent) / 2f, labelPaint)
            }

            val badgeText = tabBadges.getOrNull(i).orEmpty()
            if (badgeText.isNotEmpty()) {
                val bx = cx + (if (showIcon) iconSize / 2f else pillW / 2f - 8f * hostDensity)
                val by = pillCy - (if (showIcon) iconSize / 2f else indicatorH / 2f) + 2f * hostDensity
                badgePaint.color = theme.resolve(dev.perigee.api.ColorRole.Critical, dev.perigee.api.ColorPart.Fill)
                if (badgeText == "•" || badgeText == ".") {
                    canvas.drawCircle(bx, by, 3f * hostDensity, badgePaint)
                } else {
                    badgeTextPaint.textSize = spToPx(11f, hostDensity, fontScale, textEnv?.displayMetrics)
                    badgeTextPaint.color = theme.resolve(dev.perigee.api.ColorRole.Critical, dev.perigee.api.ColorPart.Ink)
                    badgeTextPaint.typeface = resolvedLabelTypeface(textEnv, 500)
                    val bh = 16f * hostDensity
                    val bw = (badgeTextPaint.measureText(badgeText) + 8f * hostDensity).coerceAtLeast(bh)
                    badgeRect.set(bx - bw * 0.25f, by - bh * 0.5f, bx + bw * 0.75f, by + bh * 0.5f)
                    canvas.drawRoundRect(badgeRect, bh * 0.5f, bh * 0.5f, badgePaint)
                    val bfm = badgeTextPaint.fontMetrics
                    canvas.drawText(badgeText, badgeRect.centerX(), by - (bfm.ascent + bfm.descent) * 0.5f, badgeTextPaint)
                }
            }
        }
        labelPaint.letterSpacing = 0f
        canvas.restoreToCount(barSave)
    }
}

internal object Material3TabsBinding : ViewComponentBinding<TabsProps> {
    override val codec = TabsCodec
    override val id = Material3ViewPlugin.TABS
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("navigation", "tabs")
    override val metrics = mapOf(
        "tabs.bar" to M3_TABS_BAR_METRICS,
        "tabs.bar.docked" to M3_DOCKED_TABS_BAR_METRICS,
    )

    override fun createView(context: Context): View = Material3TabsView(context)

    override fun updateView(view: View, node: ViewNodeScope<TabsProps>) {
        (view as Material3TabsView).bindMaterial3Tabs(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<TabsProps>) {
        (view as Material3TabsView).refreshSharedPalette()
    }
}

// --- Material 3 Expressive Screen (`@perigee/screen`) ---

/** Material 3 Expressive top app bar with small & large emphasized typography and tonal header surface. */
class Material3ScreenView(context: Context) : PerigeeCanvasGroup(context), EdgeToEdgeHost {
    private var props: ScreenProps = ScreenCodec.initial
    override val isEdgeToEdge: Boolean get() = props.edgeToEdge
    private var textEnv: ViewTextEnvironment? = null
    private val barBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val subtitlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)

    fun bindMaterial3Screen(node: ViewNodeScope<ScreenProps>) {
        val edgeChanged = props.edgeToEdge != node.props.edgeToEdge
        props = node.props
        textEnv = node.textEnvironment
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                node.shared,
                defaultLabel = props.title.takeIf { it.isNotBlank() },
                density = node.density,
            ),
        )
        if (edgeChanged) {
            (parent as? View)?.invalidate()
        }
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        val barDp = viewScreenBarHeightDp(props)
        val theme = themeScope
        if (barDp <= 0f || theme == null || width <= 0) return

        val tokens = Material3ColorTokens.resolve(theme)
        val barPx = barDp * hostDensity
        barBgPaint.color = if (props.largeTitle) tokens.surface else tokens.surfaceContainer
        canvas.drawRect(0f, 0f, width.toFloat(), barPx, barBgPaint)

        dividerPaint.color = argbWithAlpha(tokens.outlineVariant, 0.55f)
        canvas.drawRect(0f, barPx - hostDensity, width.toFloat(), barPx, dividerPaint)

        titlePaint.color = tokens.onSurface
        titlePaint.textSize = (if (props.largeTitle) 32f else 22f) * hostDensity
        titlePaint.typeface = resolvedTitleTypeface(textEnv, if (props.largeTitle) 600 else 500)
        val padStart = 20f * hostDensity
        val maxW = (width - padStart * 2f).coerceAtLeast(0f)
        val drawn = TextUtils.ellipsize(props.title, titlePaint, maxW, TextUtils.TruncateAt.END).toString()
        val fm = titlePaint.fontMetrics
        val hasSubtitle = props.subtitle.isNotBlank()
        val baseline = if (props.largeTitle) {
            barPx - (if (hasSubtitle) 38f else 24f) * hostDensity
        } else {
            barPx / 2f - (fm.ascent + fm.descent) / 2f - (if (hasSubtitle) 8f * hostDensity else 0f)
        }
        val x = if (rtlMirror) width - padStart - titlePaint.measureText(drawn) else padStart
        canvas.drawText(drawn, x, baseline, titlePaint)
        if (hasSubtitle) {
            subtitlePaint.color = tokens.onSurfaceVariant
            subtitlePaint.textSize = 13f * hostDensity
            subtitlePaint.typeface = resolvedLabelTypeface(textEnv, 400)
            val drawnSub = TextUtils.ellipsize(props.subtitle, subtitlePaint, maxW, TextUtils.TruncateAt.END).toString()
            val subY = baseline + 18f * hostDensity
            val subX = if (rtlMirror) width - padStart - subtitlePaint.measureText(drawnSub) else padStart
            canvas.drawText(drawnSub, subX, subY, subtitlePaint)
        }
    }
}

internal object Material3ScreenBinding : ViewComponentBinding<ScreenProps> {
    override val codec = ScreenCodec
    override val id = Material3ViewPlugin.SCREEN
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("navigation", "top_bar")
    override val metrics = mapOf(
        "screen.bar" to VIEW_SCREEN_TOP_BAR_METRICS,
        "screen.bar.large_title" to VIEW_SCREEN_LARGE_TOP_BAR_METRICS,
    )

    override fun createView(context: Context): View = Material3ScreenView(context)

    override fun updateView(view: View, node: ViewNodeScope<ScreenProps>) {
        (view as Material3ScreenView).bindMaterial3Screen(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ScreenProps>) {
        (view as Material3ScreenView).refreshSharedPalette()
    }
}

// --- Material 3 Expressive TextInput (`@perigee/text-input`) ---

/**
 * Material 3 Expressive outlined text field inheriting [PerigeeTextInputView]'s full IME
 * composing-span guard, `editSeq` monotonicity, UTF-16 clamping, and island size reporting.
 */
class Material3TextInputView(context: Context) : PerigeeTextInputView(context) {
    private val containerDrawable = GradientDrawable().apply {
        shape = GradientDrawable.RECTANGLE
    }
    private val metaPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private var fieldFocused: Boolean = false
    private var textEnv: ViewTextEnvironment? = null

    init {
        background = containerDrawable
    }

    override fun bindTextInput(node: ViewNodeScope<TextInputProps>) {
        super.bindTextInput(node)
        textEnv = node.textEnvironment
        val leadIcon = props.leadingIcon.isNotEmpty()
        val trailIcon = props.trailingIcon.isNotEmpty()
        val borderless = props.variant == dev.perigee.builtins.generated.TextInputVariant.Borderless
        val padStart = ((if (leadIcon) 44f else if (borderless) 0f else 16f) * hostDensity).roundToInt()
        val padEnd = ((if (trailIcon) 44f else if (borderless) 0f else 16f) * hostDensity).roundToInt()
        val hasFooter = props.error.isNotEmpty() || props.supportingText.isNotEmpty()
        val padTop = ((if (props.label.isNotEmpty()) 18f else if (borderless) 6f else 12f) * hostDensity).roundToInt()
        val padBottom = ((if (hasFooter) 18f else if (borderless) 6f else 12f) * hostDensity).roundToInt()
        if (paddingLeft != padStart || paddingTop != padTop || paddingRight != padEnd || paddingBottom != padBottom) {
            setPadding(padStart, padTop, padEnd, padBottom)
        }
        applyPaletteColors()
    }

    override fun onFocusChanged(focused: Boolean, direction: Int, previouslyFocusedRect: android.graphics.Rect?) {
        super.onFocusChanged(focused, direction, previouslyFocusedRect)
        if (fieldFocused != focused) {
            fieldFocused = focused
            applyPaletteColors()
            invalidate()
        }
    }

    override fun applyPaletteColors() {
        val tokens = Material3ColorTokens.resolve(themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        val hasError = props.error.isNotEmpty()
        setTextColor(argbWithAlpha(tokens.onSurface, fade))
        setHintTextColor(argbWithAlpha(tokens.onSurfaceVariant, if (props.disabled) 0.45f else 0.85f))

        when (props.variant) {
            dev.perigee.builtins.generated.TextInputVariant.Borderless -> {
                containerDrawable.cornerRadius = 0f
                containerDrawable.setColor(0x00000000)
                containerDrawable.setStroke(0, 0x00000000)
            }
            dev.perigee.builtins.generated.TextInputVariant.Filled -> {
                containerDrawable.cornerRadius = Material3ShapeScale.EXTRA_SMALL_DP * hostDensity
                val fillColor = tokens.surfaceContainerHighest
                containerDrawable.setColor(argbWithAlpha(fillColor, if (props.disabled) 0.5f else 1f))
                containerDrawable.setStroke(0, 0x00000000)
            }
            dev.perigee.builtins.generated.TextInputVariant.Outlined -> {
                containerDrawable.cornerRadius = Material3ShapeScale.MEDIUM_DP * hostDensity
                val fillColor = if (fieldFocused) tokens.surfaceContainerLow else tokens.surfaceContainerLowest
                containerDrawable.setColor(argbWithAlpha(fillColor, if (props.disabled) 0.5f else 1f))
                val strokePx = ((if ((fieldFocused || hasError) && !props.disabled) 2f else 1f) * hostDensity).roundToInt().coerceAtLeast(1)
                val strokeColor = when {
                    hasError && !props.disabled -> themeScope.resolve(ColorRole.Critical, ColorPart.Fill)
                    fieldFocused && !props.disabled -> tokens.primary
                    else -> argbWithAlpha(tokens.outline, fade * 0.85f)
                }
                containerDrawable.setStroke(strokePx, strokeColor)
            }
        }
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val tokens = Material3ColorTokens.resolve(themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        val hasError = props.error.isNotEmpty()
        val errorColor = themeScope.resolve(ColorRole.Critical, ColorPart.Fill)
        if (props.leadingIcon.isNotEmpty()) {
            val iconColor = argbWithAlpha(if (hasError) errorColor else tokens.onSurfaceVariant, fade)
            ViewVectorIcons.draw(
                canvas, props.leadingIcon, scrollX + 22f * hostDensity, h * 0.5f, 18f * hostDensity,
                iconColor, false, iconPaint, metaPaint, iconPath,
            )
        }
        if (props.trailingIcon.isNotEmpty()) {
            val iconColor = argbWithAlpha(if (hasError) errorColor else tokens.onSurfaceVariant, fade)
            ViewVectorIcons.draw(
                canvas, props.trailingIcon, scrollX + w - 22f * hostDensity, h * 0.5f, 18f * hostDensity,
                iconColor, false, iconPaint, metaPaint, iconPath,
            )
        }
        if (props.label.isNotEmpty()) {
            val hasValueOrFocus = fieldFocused || (text?.isNotEmpty() == true)
            metaPaint.textSize = (if (hasValueOrFocus) 11f else 12f) * hostDensity
            metaPaint.typeface = resolvedLabelTypeface(textEnv, 500)
            metaPaint.color = argbWithAlpha(
                when {
                    hasError -> errorColor
                    fieldFocused -> tokens.primary
                    else -> tokens.onSurfaceVariant
                },
                fade,
            )
            val borderless = props.variant == dev.perigee.builtins.generated.TextInputVariant.Borderless
            val lx = scrollX + (if (props.leadingIcon.isNotEmpty()) 44f else if (borderless) 0f else 16f) * hostDensity
            canvas.drawText(props.label, lx, 13f * hostDensity, metaPaint)
        }
        val footerText = if (hasError) props.error else props.supportingText
        if (footerText.isNotEmpty()) {
            metaPaint.textSize = 11f * hostDensity
            metaPaint.typeface = resolvedLabelTypeface(textEnv, 500)
            metaPaint.color = argbWithAlpha(if (hasError) errorColor else tokens.onSurfaceVariant, fade)
            val borderless = props.variant == dev.perigee.builtins.generated.TextInputVariant.Borderless
            val ex = scrollX + (if (borderless) 0f else 16f) * hostDensity
            canvas.drawText(footerText, ex, h - 4f * hostDensity, metaPaint)
        }
    }
}

internal object Material3TextInputBinding : ViewComponentBinding<TextInputProps> {
    override val codec = TextInputCodec
    override val id = Material3ViewPlugin.TEXT_INPUT
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "editable", "focus", "ime", "keyboard")

    override fun createView(context: Context): View = Material3TextInputView(context)

    override fun updateView(view: View, node: ViewNodeScope<TextInputProps>) {
        (view as Material3TextInputView).bindTextInput(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<TextInputProps>) {
        (view as Material3TextInputView).refreshPalette(node.theme)
    }
}

// --- Material 3 Expressive Sheet (`@perigee/sheet`) ---

/**
 * Material 3 Expressive modal bottom sheet with `28dp` top corners, `32×4dp` drag handle,
 * `surfaceContainerLow` tonal container, and full predictive-back support from [PerigeeSheetView].
 */
class Material3SheetView(context: Context) : PerigeeSheetView(context) {
    init {
        scrimPaint.color = 0x8A000000.toInt()
    }

    override fun contentHandleReserveDp(): Float = if (props.showDragHandle) 36f else 12f

    override fun onDraw(canvas: Canvas) {
        if (!props.open) return
        val w = width.toFloat()
        val h = height.toFloat()
        val theme = themeScope ?: return
        val tokens = Material3ColorTokens.resolve(theme)
        val top = sheetTopPx()

        scrimPaint.color = props.scrimColor?.let { theme.resolve(it) } ?: 0x8A000000.toInt()
        canvas.drawRect(0f, 0f, w, h, scrimPaint)

        val corner = Material3ShapeScale.EXTRA_LARGE_DP * hostDensity
        sheetPaint.color = props.containerColor?.let { theme.resolve(it) } ?: tokens.surfaceContainerLow
        sheetRect.set(0f, top, w, h + corner)
        canvas.drawRoundRect(sheetRect, corner, corner, sheetPaint)

        if (props.showDragHandle) {
            val handleW = 32f * hostDensity
            val handleH = 4f * hostDensity
            val handleTop = top + 16f * hostDensity
            handlePaint.color = argbWithAlpha(tokens.onSurfaceVariant, 0.4f)
            handleRect.set((w - handleW) / 2f, handleTop, (w + handleW) / 2f, handleTop + handleH)
            canvas.drawRoundRect(handleRect, handleH / 2f, handleH / 2f, handlePaint)
        }
    }
}

internal object Material3SheetBinding : ViewComponentBinding<SheetProps> {
    override val codec = SheetCodec
    override val id = Material3ViewPlugin.SHEET
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("modal", "sheet")

    override fun createView(context: Context): View = Material3SheetView(context)

    override fun updateView(view: View, node: ViewNodeScope<SheetProps>) {
        (view as Material3SheetView).bindSheet(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SheetProps>) {
        (view as Material3SheetView).refreshSharedPalette()
    }

    override fun destroyView(view: View, node: ViewNodeScope<SheetProps>) {
        (view as Material3SheetView).unbindBack()
    }
}

// --- Material 3 Expressive Connected ButtonGroup (`@perigee/segmented`) ---

private val M3_SEGMENTED_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 148f, 48f)

/**
 * Material 3 Expressive Connected Button Group (`ConnectedButtonGroupSmallTokens` + `ButtonGroup.kt`):
 * - `40dp` visual height, `2dp` gap, outer `CornerFull`, inner rest `8dp` (`Small`), inner pressed
 *   `4dp` (`ExtraSmall`), selected `CornerFull`!
 * - Exact 15% (`ExpandedRatio = 0.15f`) sibling press-expansion physics driven by
 *   `Material3MotionScheme.ExpressiveFastSpatial` spring!
 */
class Material3SegmentedView(context: Context) : PerigeeSegmentedView(context) {
    private var pressedSegment: Int = -1
    private var pressExpandProgress: Float = 0f
    private var pressAnimator: ValueAnimator? = null

    private val segmentPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val checkPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val segmentPath = Path()
    private val checkPath = Path()
    private val rectF = RectF()

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (props.disabled || options.isEmpty() || width <= 0) return super.onTouchEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pressedSegment = segmentIndexAt(event.x)
                animatePressExpand(1f)
                invalidate()
                return true
            }
            MotionEvent.ACTION_UP -> {
                val target = segmentIndexAt(event.x)
                pressedSegment = -1
                animatePressExpand(0f)
                if (target in options.indices) {
                    selectIndex(target)
                }
                invalidate()
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                pressedSegment = -1
                animatePressExpand(0f)
                invalidate()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    private fun animatePressExpand(target: Float) {
        pressAnimator?.cancel()
        pressAnimator = null
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            pressExpandProgress = target
            return
        }
        val spring = Material3MotionScheme.ExpressiveFastSpatial
        pressAnimator = ValueAnimator.ofFloat(pressExpandProgress, target).apply {
            duration = spring.settledDurationMs()
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                pressExpandProgress = (anim.animatedValue as Float).coerceIn(0f, 1.3f)
                invalidate()
            }
            start()
        }
    }

    override fun onDetachedFromWindow() {
        pressAnimator?.cancel()
        pressAnimator = null
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f || options.isEmpty()) return

        val tokens = Material3ColorTokens.resolve(themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        val visualH = (40f * hostDensity).coerceAtMost(h)
        val top = (h - visualH) / 2f
        val bottom = top + visualH
        val outerR = visualH / 2f
        val restInnerR = Material3ShapeScale.SMALL_DP * hostDensity
        val pressedInnerR = Material3ShapeScale.EXTRA_SMALL_DP * hostDensity
        val gap = 2f * hostDensity

        val count = options.size
        val selectedIndex = resolvedSegmentedIndex(options, props.selected)
        val visualPressed = if (pressedSegment in 0 until count) {
            if (rtlMirror) count - 1 - pressedSegment else pressedSegment
        } else {
            -1
        }
        val widths = Material3ButtonGroupLayout.computeWidths(
            count = count,
            totalWidth = w,
            gap = gap,
            pressedIndex = visualPressed,
            pressProgress = pressExpandProgress,
        )
        val lefts = FloatArray(count)
        var cursor = 0f
        for (v in 0 until count) {
            lefts[v] = cursor
            cursor += widths[v] + gap
        }

        // Draw connected segment surfaces.
        for (i in 0 until count) {
            val visualIdx = if (rtlMirror) count - 1 - i else i
            val left = lefts[visualIdx]
            val segW = widths[visualIdx]
            val innerR = if (i == pressedSegment) {
                restInnerR + (pressedInnerR - restInnerR) * pressExpandProgress.coerceIn(0f, 1f)
            } else {
                restInnerR
            }
            val radii = computeConnectedSegmentRadii(
                index = i,
                count = count,
                isSelected = i == selectedIndex,
                outerRadiusPx = outerR,
                innerRadiusPx = innerR,
                rtl = rtlMirror,
            )
            rectF.set(left, top, left + segW, bottom)
            segmentPath.reset()
            segmentPath.addRoundRect(rectF, radii, Path.Direction.CW)
            segmentPaint.color = argbWithAlpha(tokens.surfaceContainer, fade)
            canvas.drawPath(segmentPath, segmentPaint)
        }

        // Sliding full-pill active selection capsule.
        if (selectedIndex in 0 until count) {
            val logicalPos = if (animatedIndex >= 0f) {
                animatedIndex.coerceIn(0f, (count - 1).toFloat())
            } else {
                selectedIndex.toFloat()
            }
            val visualPos = if (rtlMirror) (count - 1).toFloat() - logicalPos else logicalPos
            val lo = visualPos.toInt().coerceIn(0, count - 1)
            val hi = (lo + 1).coerceIn(0, count - 1)
            val frac = visualPos - lo
            val left = lefts[lo] + (lefts[hi] - lefts[lo]) * frac
            val segW = widths[lo] + (widths[hi] - widths[lo]) * frac
            rectF.set(left, top, left + segW, bottom)
            pillPaint.color = argbWithAlpha(tokens.primary, fade)
            canvas.drawRoundRect(rectF, outerR, outerR, pillPaint)
        }

        // Labels + optional leading icon or active checkmark (M3E connected ToggleButton tokens:
        // 18dp outlined icon in both states, 8dp spacing, labelLarge 14sp weight 500 in both states).
        val segIcons = parseDelimitedListPreserveEmpty(props.icons)
        val segIconPaths = parseDelimitedListPreserveEmpty(props.iconPaths)
        val env = textEnv
        val fontSizePx = spToPx(14f, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        val segTypeface = resolvedLabelTypeface(env, 500)
        labelPaint.textSize = fontSizePx
        labelPaint.typeface = segTypeface
        val fm = labelPaint.fontMetrics
        val baseline = top + visualH / 2f - (fm.ascent + fm.descent) / 2f

        for (i in 0 until count) {
            val isSelected = i == selectedIndex
            val visualIdx = if (rtlMirror) count - 1 - i else i
            val left = lefts[visualIdx]
            val segW = widths[visualIdx]
            val cx = left + segW / 2f
            val ink = argbWithAlpha(if (isSelected) tokens.onPrimary else tokens.onSurfaceVariant, fade)
            val customIcon = segIcons.getOrNull(i).orEmpty()
            val customIconPath = segIconPaths.getOrNull(i).orEmpty()
            val showCustomIcon = (customIcon.isNotEmpty() || customIconPath.isNotEmpty()) && segW >= 56f * hostDensity
            val showCheck = !showCustomIcon && props.showCheck && isSelected && segW >= 68f * hostDensity

            labelPaint.textSize = fontSizePx
            labelPaint.color = ink
            labelPaint.typeface = segTypeface

            val iconSize = (if (showCustomIcon) 18f else 12f) * hostDensity
            val iconGap = (if (showCustomIcon) 8f else 5f) * hostDensity
            val hasLead = showCustomIcon || showCheck
            val maxTextW = (segW - (if (hasLead) iconSize + iconGap + 14f * hostDensity else 12f * hostDensity))
                .coerceAtLeast(0f)
            val drawn = TextUtils.ellipsize(options[i], labelPaint, maxTextW, TextUtils.TruncateAt.END).toString()

            if (hasLead) {
                val textW = labelPaint.measureText(drawn)
                val groupW = iconSize + iconGap + textW
                val groupLeft = cx - groupW / 2f
                val iconCx = groupLeft + iconSize / 2f
                val iconCy = top + visualH / 2f
                if (showCustomIcon) {
                    if (customIconPath.isNotEmpty()) {
                        ViewVectorIcons.drawSvgPath(
                            canvas = canvas,
                            svgPathData = customIconPath,
                            cx = iconCx,
                            cy = iconCy,
                            sizePx = iconSize,
                            color = ink,
                            filled = false,
                            paint = checkPaint,
                            path = checkPath,
                        )
                    } else {
                        ViewVectorIcons.draw(
                            canvas = canvas,
                            name = customIcon,
                            cx = iconCx,
                            cy = iconCy,
                            sizePx = iconSize,
                            color = ink,
                            filled = false,
                            paint = checkPaint,
                            textPaint = labelPaint,
                            path = checkPath,
                        )
                    }
                    labelPaint.textSize = fontSizePx
                    labelPaint.color = ink
                    labelPaint.typeface = segTypeface
                } else {
                    val s = iconSize * 0.42f
                    checkPath.reset()
                    checkPath.moveTo(iconCx - s * 0.85f, iconCy + s * 0.05f)
                    checkPath.lineTo(iconCx - s * 0.15f, iconCy + s * 0.75f)
                    checkPath.lineTo(iconCx + s * 0.9f, iconCy - s * 0.65f)
                    checkPaint.style = Paint.Style.STROKE
                    checkPaint.color = ink
                    checkPaint.strokeWidth = (1.8f * hostDensity).coerceAtLeast(1.4f)
                    canvas.drawPath(checkPath, checkPaint)
                }
                canvas.drawText(drawn, groupLeft + iconSize + iconGap + textW / 2f, baseline, labelPaint)
            } else {
                canvas.drawText(drawn, cx, baseline, labelPaint)
            }
        }
    }
}

internal object Material3SegmentedBinding : ViewComponentBinding<SegmentedProps> {
    override val codec = SegmentedCodec
    override val id = Material3ViewPlugin.SEGMENTED
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "selection")
    override val metrics = mapOf("segmented" to M3_SEGMENTED_METRICS)

    override fun createView(context: Context): View = Material3SegmentedView(context)

    override fun updateView(view: View, node: ViewNodeScope<SegmentedProps>) {
        (view as Material3SegmentedView).bindSegmented(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SegmentedProps>) {
        (view as Material3SegmentedView).refreshPalette(node.theme)
    }
}

// --- Material 3 Expressive Wavy + Standard Progress Indicator (`@perigee/progress`) ---

/**
 * Material 3 Expressive linear & circular progress indicator supporting both official
 * `WavyProgressIndicator` animated sine-wave paths (`wavy = true`) and gapped rounded tracks
 * (`wavy = false`), matching `LinearProgressIndicatorTokens` & `CircularProgressIndicatorTokens`.
 */
class Material3ProgressView(context: Context) : PerigeeProgressView(context) {
    private var wavePhase: Float = 0f
    private var waveAnimator: ValueAnimator? = null
    private var amplitude: Float = -1f
    private var amplitudeTarget: Float = 0f
    private var amplitudeAnimator: ValueAnimator? = null

    private val m3FillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val m3StrokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val wavePath = Path()
    private val m3Rect = RectF()

    override fun bindProgress(node: ViewNodeScope<ProgressProps>) {
        super.bindProgress(node)
        syncWaveAnimation()
        syncAmplitude()
    }

    /** Eases the wave in with the standard curve and out with the emphasized accelerate one. */
    private fun syncAmplitude() {
        val value = props.value
        val target = if (value == null) 1f else Material3WavyPath.determinateAmplitudeFactor(clampProgressFraction(value))
        if (amplitude < 0f || !isAttachedToWindow || !canRunViewAnimators()) {
            amplitudeAnimator?.cancel()
            amplitudeAnimator = null
            amplitude = target
            amplitudeTarget = target
            return
        }
        if (target == amplitudeTarget) return
        amplitudeTarget = target
        amplitudeAnimator?.cancel()
        amplitudeAnimator = ValueAnimator.ofFloat(amplitude, target).apply {
            duration = Material3WavyPath.AMPLITUDE_DURATION_MS
            interpolator = if (target > amplitude) {
                android.view.animation.PathInterpolator(0.2f, 0f, 0f, 1f)
            } else {
                android.view.animation.PathInterpolator(0.3f, 0f, 0.8f, 0.15f)
            }
            addUpdateListener { anim ->
                amplitude = anim.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        syncWaveAnimation()
    }

    override fun onDetachedFromWindow() {
        waveAnimator?.cancel()
        waveAnimator = null
        amplitudeAnimator?.cancel()
        amplitudeAnimator = null
        amplitude = amplitudeTarget
        super.onDetachedFromWindow()
    }

    private fun syncWaveAnimation() {
        val needsWave = props.wavy && isAttachedToWindow && canRunViewAnimators()
        if (!needsWave) {
            waveAnimator?.cancel()
            waveAnimator = null
            return
        }
        if (waveAnimator?.isRunning == true) return
        waveAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = 1000L // Official M3 wave speed: 1 wavelength per second.
            repeatCount = ValueAnimator.INFINITE
            repeatMode = ValueAnimator.RESTART
            interpolator = LinearInterpolator()
            addUpdateListener { anim ->
                wavePhase = anim.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    override fun resolveIndicatorColors(): Pair<Int, Int> {
        val tokens = Material3ColorTokens.resolve(themeScope)
        val custom = props.color?.let(themeScope::resolve)
        val active = custom ?: tokens.primary
        val customTrack = props.trackColor?.let(themeScope::resolve)
        val track = customTrack ?: if (custom != null) argbWithAlpha(custom, 0.22f) else tokens.secondaryContainer
        return active to track
    }

    override fun drawLinear(canvas: Canvas, w: Float, h: Float, activeColor: Int, trackColor: Int) {
        val strokeW = resolvedLinearStrokePx(Material3WavyPath.STROKE_WIDTH_DP, h).coerceAtLeast(2f)
        val centerY = h / 2f
        val r = strokeW / 2f
        val gap = Material3WavyPath.GAP_DP * hostDensity
        val value = props.value

        if (props.wavy) {
            m3StrokePaint.strokeWidth = strokeW
            if (value != null) {
                val fraction = clampProgressFraction(value)
                val activeW = w * fraction
                val amp = (Material3WavyPath.LINEAR_AMPLITUDE_DP * hostDensity)
                    .coerceAtMost(((h - strokeW) / 2f).coerceAtLeast(0f)) *
                    amplitude.coerceIn(0f, 1f)
                if (activeW > 0.5f) {
                    val startX = if (rtlMirror) w - activeW else 0f
                    val endX = if (rtlMirror) w else activeW
                    Material3WavyPath.buildLinearWave(
                        startX = startX + r,
                        endX = (endX - r).coerceAtLeast(startX + r),
                        centerY = centerY,
                        wavelengthPx = Material3WavyPath.LINEAR_DETERMINATE_WAVELENGTH_DP * hostDensity,
                        amplitudePx = amp,
                        phaseFraction = wavePhase,
                        outPath = wavePath,
                    )
                    m3StrokePaint.color = activeColor
                    canvas.drawPath(wavePath, m3StrokePaint)
                }
                val trackStart = if (activeW > 0f) (activeW + gap).coerceAtMost(w) else 0f
                if (w - trackStart > 0.5f) {
                    m3FillPaint.color = trackColor
                    if (rtlMirror) {
                        m3Rect.set(0f, centerY - r, w - trackStart, centerY + r)
                    } else {
                        m3Rect.set(trackStart, centerY - r, w, centerY + r)
                    }
                    canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
                }
                if (props.showStop && fraction < 0.98f && w > strokeW * 2f) {
                    val dotR = (Material3WavyPath.STOP_INDICATOR_DP * 0.5f * hostDensity).coerceAtMost(r)
                    val dotCx = if (rtlMirror) r else w - r
                    m3FillPaint.color = activeColor
                    canvas.drawCircle(dotCx, centerY, dotR, m3FillPaint)
                }
                drawLinearThresholdMarker(canvas, w, h, centerY - r, centerY + r)
            } else {
                m3FillPaint.color = trackColor
                m3Rect.set(0f, centerY - r, w, centerY + r)
                canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)

                val pillW = w * (0.30f + 0.14f * sin(indeterminatePhase * PI).toFloat())
                val travel = w + pillW
                val head = indeterminatePhase * travel - pillW
                val left = head.coerceIn(0f, w)
                val right = (head + pillW).coerceIn(0f, w)
                if (right - left > 1f) {
                    val drawLeft = if (rtlMirror) w - right else left
                    val drawRight = if (rtlMirror) w - left else right
                    val amp = (Material3WavyPath.LINEAR_AMPLITUDE_DP * hostDensity)
                        .coerceAtMost(((h - strokeW) / 2f).coerceAtLeast(0f))
                    Material3WavyPath.buildLinearWave(
                        startX = drawLeft + r,
                        endX = (drawRight - r).coerceAtLeast(drawLeft + r),
                        centerY = centerY,
                        wavelengthPx = Material3WavyPath.LINEAR_INDETERMINATE_WAVELENGTH_DP * hostDensity,
                        amplitudePx = amp,
                        phaseFraction = wavePhase,
                        outPath = wavePath,
                    )
                    m3StrokePaint.color = activeColor
                    canvas.drawPath(wavePath, m3StrokePaint)
                }
            }
            return
        }

        // Standard M3 Expressive linear indicator (clean continuous bar when showStop == false).
        val top = centerY - r
        val bottom = centerY + r
        if (value != null) {
            val fraction = clampProgressFraction(value)
            val activeW = w * fraction
            if (!props.showStop) {
                // Continuous rounded track + active fill with zero gap or stop dot.
                m3FillPaint.color = trackColor
                m3Rect.set(0f, top, w, bottom)
                canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
                if (activeW > 0f) {
                    m3FillPaint.color = activeColor
                    if (rtlMirror) m3Rect.set(w - activeW, top, w, bottom) else m3Rect.set(0f, top, activeW, bottom)
                    canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
                }
            } else {
                if (activeW > 0f) {
                    m3FillPaint.color = activeColor
                    if (rtlMirror) m3Rect.set(w - activeW, top, w, bottom) else m3Rect.set(0f, top, activeW, bottom)
                    canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
                }
                val trackStart = if (activeW > 0f) (activeW + gap).coerceAtMost(w) else 0f
                if (w - trackStart > 0.5f) {
                    m3FillPaint.color = trackColor
                    if (rtlMirror) m3Rect.set(0f, top, w - trackStart, bottom) else m3Rect.set(trackStart, top, w, bottom)
                    canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
                }
                if (fraction < 0.98f && w > strokeW * 2f) {
                    val dotR = (Material3WavyPath.STOP_INDICATOR_DP * 0.5f * hostDensity).coerceAtMost(r)
                    val dotCx = if (rtlMirror) r else w - r
                    m3FillPaint.color = activeColor
                    canvas.drawCircle(dotCx, centerY, dotR, m3FillPaint)
                }
            }
            drawLinearThresholdMarker(canvas, w, h, top, bottom)
        } else {
            m3FillPaint.color = trackColor
            m3Rect.set(0f, top, w, bottom)
            canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)

            m3FillPaint.color = activeColor
            val pillW = w * (0.28f + 0.14f * sin(indeterminatePhase * PI).toFloat())
            val travel = w + pillW
            val head = indeterminatePhase * travel - pillW
            val left = head.coerceIn(0f, w)
            val right = (head + pillW).coerceIn(0f, w)
            if (right > left) {
                if (rtlMirror) m3Rect.set(w - right, top, w - left, bottom) else m3Rect.set(left, top, right, bottom)
                canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
            }
        }
    }

    override fun drawCircular(canvas: Canvas, w: Float, h: Float, activeColor: Int, trackColor: Int) {
        val minDim = min(w, h)
        val strokeW = resolvedCircularStrokePx(Material3WavyPath.STROKE_WIDTH_DP, minDim).coerceAtLeast(2f)
        val waveAmp = if (props.wavy) (Material3WavyPath.CIRCULAR_AMPLITUDE_DP * hostDensity).coerceAtMost(minDim * 0.08f) else 0f
        val radius = ((minDim - strokeW) / 2f - waveAmp).coerceAtLeast(1f)
        val cx = w / 2f
        val cy = h / 2f
        m3Rect.set(cx - radius, cy - radius, cx + radius, cy + radius)
        m3StrokePaint.strokeWidth = strokeW

        val value = props.value
        val startAngle: Float
        val activeSweep: Float
        val ampScale: Float
        if (value != null) {
            val fraction = clampProgressFraction(value)
            startAngle = -90f
            activeSweep = 360f * fraction
            ampScale = amplitude.coerceIn(0f, 1f)
        } else {
            startAngle = indeterminatePhase * 360f - 90f
            activeSweep = 60f + 190f * sin(indeterminatePhase * PI).toFloat()
            ampScale = 1f
        }

        val gapDeg = if (activeSweep > 4f && activeSweep < 352f) 14f else 0f
        val trackSweep = (360f - activeSweep - gapDeg * 2f).coerceAtLeast(0f)
        if (trackSweep > 0f) {
            m3StrokePaint.color = trackColor
            canvas.drawArc(m3Rect, startAngle + activeSweep + gapDeg, trackSweep, false, m3StrokePaint)
        }

        if (activeSweep > 0f) {
            m3StrokePaint.color = activeColor
            if (props.wavy && waveAmp * ampScale > 0.1f) {
                Material3WavyPath.buildCircularWave(
                    centerX = cx,
                    centerY = cy,
                    baseRadius = radius,
                    startAngleDeg = startAngle,
                    sweepAngleDeg = activeSweep,
                    wavelengthPx = Material3WavyPath.CIRCULAR_WAVELENGTH_DP * hostDensity,
                    amplitudePx = waveAmp * ampScale,
                    phaseFraction = wavePhase,
                    outPath = wavePath,
                )
                canvas.drawPath(wavePath, m3StrokePaint)
            } else {
                canvas.drawArc(m3Rect, startAngle, activeSweep, false, m3StrokePaint)
            }
        }
    }
}

internal object Material3ProgressBinding : ViewComponentBinding<ProgressProps> {
    override val codec = ProgressCodec
    override val id = Material3ViewPlugin.PROGRESS
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "progress")
    override val variants = ProgressVariant.entries.map { it.name.lowercase() }
    override val metrics = mapOf("progress" to VIEW_PROGRESS_METRICS)

    override fun createView(context: Context): View = Material3ProgressView(context)

    override fun updateView(view: View, node: ViewNodeScope<ProgressProps>) {
        (view as Material3ProgressView).bindProgress(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ProgressProps>) {
        (view as Material3ProgressView).refreshPalette(node.theme)
    }
}

// --- Material 3 Expressive LoadingIndicator (`@perigee/loading-indicator`) ---

/** Material 3 Expressive morphing polygon loading indicator using exact `Material3ColorTokens`. */
class Material3LoadingIndicatorView(context: Context) : PerigeeLoadingIndicatorView(context) {
    override fun resolveContainerAndIndicatorColors(): Pair<Int, Int> {
        val tokens = Material3ColorTokens.resolve(themeScope)
        val custom = props.color?.let(themeScope::resolve)
        val indicator = custom ?: if (props.contained) tokens.onPrimaryContainer else tokens.primary
        return tokens.primaryContainer to indicator
    }
}

internal object Material3LoadingIndicatorBinding : ViewComponentBinding<LoadingIndicatorProps> {
    override val codec = LoadingIndicatorCodec
    override val id = Material3ViewPlugin.LOADING_INDICATOR
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "progress")
    override val metrics = mapOf("loading_indicator" to VIEW_LOADING_INDICATOR_METRICS)

    override fun createView(context: Context): View = Material3LoadingIndicatorView(context)

    override fun updateView(view: View, node: ViewNodeScope<LoadingIndicatorProps>) {
        (view as Material3LoadingIndicatorView).bindLoadingIndicator(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<LoadingIndicatorProps>) {
        (view as Material3LoadingIndicatorView).refreshPalette(node.theme)
    }
}

// --- Material 3 Expressive FloatingToolbar (`@perigee/floating-toolbar`) ---

/**
 * Material 3 Expressive floating toolbar (`FloatingToolbarTokens`): a full-pill `surfaceContainer`
 * (or vibrant `primaryContainer`) container with no outline, lifted by a level 3 (6dp) shadow.
 * Docked (`DockedToolbarTokens`), it is a flat `surfaceContainer` bar with square corners.
 */
class Material3FloatingToolbarView(context: Context) : PerigeeFloatingToolbarView(context) {
    init {
        outlineProvider = object : android.view.ViewOutlineProvider() {
            override fun getOutline(view: View, outline: android.graphics.Outline) {
                val radius = if (props.docked) 0f else min(view.width, view.height) / 2f
                outline.setRoundRect(0, 0, view.width, view.height, radius)
            }
        }
    }

    override fun bindToolbar(node: ViewNodeScope<FloatingToolbarProps>) {
        super.bindToolbar(node)
        elevation = if (props.docked) 0f else 6f * node.density
        invalidateOutline()
    }

    override fun resolveToolbarColors(theme: ViewTheme): Pair<Int, Int> {
        val tokens = Material3ColorTokens.resolve(theme)
        return if (props.vibrant) tokens.primaryContainer to 0 else tokens.surfaceContainer to 0
    }
}

internal object Material3FloatingToolbarBinding : ViewComponentBinding<FloatingToolbarProps> {
    override val codec = FloatingToolbarCodec
    override val id = Material3ViewPlugin.FLOATING_TOOLBAR
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "toolbar")

    override fun createView(context: Context): View = Material3FloatingToolbarView(context)

    override fun updateView(view: View, node: ViewNodeScope<FloatingToolbarProps>) {
        (view as Material3FloatingToolbarView).bindToolbar(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<FloatingToolbarProps>) {
        (view as Material3FloatingToolbarView).refreshSharedPalette()
    }
}

// --- Material 3 Expressive SplitButton (`@perigee/split-button`) ---

/**
 * Material 3 Expressive SplitButton (`SplitButtonSmallTokens`):
 * - `40dp` height, `2dp` gap, `CornerFull` outer corners, `4dp` inner rest corners morphing to
 *   `12dp` on press, and trailing chevron rotating `0° <-> 180°` + full-circle morph when `expanded`
 *   using `Material3MotionScheme.ExpressiveFastSpatial`.
 */
class Material3SplitButtonView(context: Context) : PerigeeSplitButtonView(context) {
    private var expandProgress: Float = 0f
    private var pressProgress: Float = 0f
    private var expandAnimator: ValueAnimator? = null
    private var pressAnimator: ValueAnimator? = null
    private var hasBound: Boolean = false

    override fun bindSplitButton(node: ViewNodeScope<SplitButtonProps>) {
        val prevExpanded = props.expanded
        super.bindSplitButton(node)
        val target = if (props.expanded) 1f else 0f
        if (!hasBound || prevExpanded == props.expanded || !isAttachedToWindow || !canRunViewAnimators()) {
            expandAnimator?.cancel()
            expandAnimator = null
            expandProgress = target
        } else {
            expandAnimator?.cancel()
            val spring = Material3MotionScheme.ExpressiveFastSpatial
            expandAnimator = ValueAnimator.ofFloat(expandProgress, target).apply {
                duration = spring.settledDurationMs()
                interpolator = spring.toInterpolator()
                addUpdateListener { anim ->
                    expandProgress = (anim.animatedValue as Float).coerceIn(0f, 1.2f)
                    invalidate()
                }
                start()
            }
        }
        hasBound = true
    }

    override fun onHalfPressStateChanged(half: Int) {
        val target = if (half != 0) 1f else 0f
        pressAnimator?.cancel()
        pressAnimator = null
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            pressProgress = target
            return
        }
        val spring = Material3MotionScheme.ExpressiveDefaultEffects
        pressAnimator = ValueAnimator.ofFloat(pressProgress, target).apply {
            duration = spring.settledDurationMs()
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                pressProgress = (anim.animatedValue as Float).coerceIn(0f, 1f)
                invalidate()
            }
            start()
        }
    }

    override fun onDetachedFromWindow() {
        expandAnimator?.cancel()
        expandAnimator = null
        pressAnimator?.cancel()
        pressAnimator = null
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val tokens = Material3ColorTokens.resolve(themeScope)
        val colors = when (props.variant) {
            SplitButtonVariant.Filled -> ViewButtonColors(tokens.primary, tokens.onPrimary, null)
            SplitButtonVariant.Tonal -> if (themeScope.overrides(ColorRole.Accent)) {
                ViewButtonColors(tokens.primary, tokens.onPrimary, null)
            } else {
                ViewButtonColors(tokens.secondaryContainer, tokens.onSecondaryContainer, null)
            }
            SplitButtonVariant.Outlined -> ViewButtonColors(0x00000000, tokens.primary, tokens.outline)
        }
        val fade = if (props.disabled) 0.38f else 1f
        val spec = Material3SplitButtonSizeSpec.of(props.size)
        val visualH = (spec.heightDp * hostDensity).coerceAtMost(h)
        val top = (h - visualH) / 2f
        val bottom = top + visualH
        val gap = 2f * hostDensity
        val trailingW = trailingWidthPx()
        val leadingW = (w - trailingW - gap).coerceAtLeast(1f)
        val outerR = visualH / 2f
        val restInnerR = spec.innerCornerDp * hostDensity
        val pressedInnerR = (spec.pressedInnerCornerDp * hostDensity).coerceAtMost(outerR)

        val leadInner = if (pressedHalf == 1) {
            restInnerR + (pressedInnerR - restInnerR) * pressProgress
        } else {
            restInnerR
        }
        val baseTrailInner = restInnerR + (outerR - restInnerR) * expandProgress.coerceIn(0f, 1f)
        val trailInner = if (pressedHalf == 2 && !props.expanded) {
            baseTrailInner + (pressedInnerR - baseTrailInner) * pressProgress
        } else {
            baseTrailInner
        }

        val leadLeft = if (rtlMirror) trailingW + gap else 0f
        val leadRight = leadLeft + leadingW
        val trailLeft = if (rtlMirror) 0f else leadingW + gap
        val trailRight = trailLeft + trailingW

        val leadRadii = if (rtlMirror) {
            floatArrayOf(leadInner, leadInner, outerR, outerR, outerR, outerR, leadInner, leadInner)
        } else {
            floatArrayOf(outerR, outerR, leadInner, leadInner, leadInner, leadInner, outerR, outerR)
        }
        val trailRadii = if (rtlMirror) {
            floatArrayOf(outerR, outerR, trailInner, trailInner, trailInner, trailInner, outerR, outerR)
        } else {
            floatArrayOf(trailInner, trailInner, outerR, outerR, outerR, outerR, trailInner, trailInner)
        }

        drawSplitHalf(canvas, leadLeft, top, leadRight, bottom, leadRadii, colors, fade, pressedHalf == 1)
        drawSplitHalf(canvas, trailLeft, top, trailRight, bottom, trailRadii, colors, fade, pressedHalf == 2 || props.expanded)

        val env = textEnv
        val style = resolveTextStyle(
            TextRecipe(TypeRole.Label, control = material3SplitButtonMetricKey(props.variant, props.size)),
            env?.styles ?: Material3ViewPlugin.TEXT_STYLES,
            env?.metrics?.controls ?: Material3SplitButtonBinding.metrics,
        )
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        labelPaint.typeface = resolvedLabelTypeface(env, style.fontWeight)
        labelPaint.letterSpacing = if (style.fontSizeSp > 0f) style.letterSpacingSp / style.fontSizeSp else 0f
        labelPaint.color = argbWithAlpha(colors.ink, fade)
        val fm = labelPaint.fontMetrics
        val baseline = top + visualH / 2f - (fm.ascent + fm.descent) / 2f
        val sidePad = (spec.leadingStartDp + spec.leadingEndDp) * hostDensity
        val drawn = TextUtils.ellipsize(props.label, labelPaint, (leadingW - sidePad).coerceAtLeast(0f), TextUtils.TruncateAt.END).toString()
        canvas.drawText(drawn, (leadLeft + leadRight) / 2f, baseline, labelPaint)

        drawChevron(
            canvas = canvas,
            cx = (trailLeft + trailRight) / 2f,
            cy = top + visualH / 2f,
            color = argbWithAlpha(colors.ink, fade),
            rotationDeg = 180f * expandProgress,
            scale = spec.trailingIconDp / 22f,
        )
    }

    override fun trailingWidthPx(): Float =
        (Material3SplitButtonSizeSpec.of(props.size).trailingWidthDp * hostDensity).coerceAtMost(width * 0.5f)
}

/**
 * One Material 3 Expressive split button size (`SplitButtonXSmallTokens` … `SplitButtonXLargeTokens`):
 * container height, leading button spaces, the trailing button's spaces around its icon and the
 * inner corners at rest and pressed. Labels follow the button size scale.
 */
internal data class Material3SplitButtonSizeSpec(
    val heightDp: Float,
    val leadingStartDp: Float,
    val leadingEndDp: Float,
    val trailingSpaceDp: Float,
    val trailingIconDp: Float,
    val innerCornerDp: Float,
    val pressedInnerCornerDp: Float,
    val label: ControlLabel?,
) {
    val trailingWidthDp: Float get() = trailingSpaceDp * 2f + trailingIconDp

    fun metrics(): ControlMetrics {
        val line = label?.lineHeightSp ?: 20f
        val vertical = ((heightDp - line) / 2f).coerceAtLeast(6f)
        val end = leadingEndDp + BETWEEN_DP + trailingWidthDp
        return ControlMetrics(
            inset = Edges(leadingStartDp, vertical, end, vertical),
            minWidth = leadingStartDp + end,
            minHeight = heightDp.coerceAtLeast(48f),
            label = label,
        )
    }

    companion object {
        const val BETWEEN_DP: Float = 2f
        private val XSmall = Material3SplitButtonSizeSpec(32f, 12f, 10f, 13f, 22f, Material3ShapeScale.EXTRA_SMALL_DP, Material3ShapeScale.SMALL_DP, null)
        private val Small = Material3SplitButtonSizeSpec(40f, 16f, 12f, 13f, 22f, Material3ShapeScale.EXTRA_SMALL_DP, Material3ShapeScale.MEDIUM_DP, null)
        private val Medium = Material3SplitButtonSizeSpec(
            56f, 24f, 24f, 15f, 26f, Material3ShapeScale.EXTRA_SMALL_DP, Material3ShapeScale.MEDIUM_DP,
            ControlLabel(sizeSp = 16f, lineHeightSp = 24f, trackingSp = 0.15f, weight = 500),
        )
        private val Large = Material3SplitButtonSizeSpec(
            96f, 48f, 48f, 29f, 38f, Material3ShapeScale.SMALL_DP, Material3ShapeScale.LARGE_INCREASED_DP,
            ControlLabel(sizeSp = 24f, lineHeightSp = 32f, trackingSp = 0f, weight = 400),
        )
        private val XLarge = Material3SplitButtonSizeSpec(
            136f, 64f, 64f, 43f, 50f, Material3ShapeScale.MEDIUM_DP, Material3ShapeScale.LARGE_INCREASED_DP,
            ControlLabel(sizeSp = 32f, lineHeightSp = 40f, trackingSp = 0f, weight = 400),
        )

        fun of(size: SplitButtonSize): Material3SplitButtonSizeSpec = when (size) {
            SplitButtonSize.Xsmall -> XSmall
            SplitButtonSize.Small -> Small
            SplitButtonSize.Medium -> Medium
            SplitButtonSize.Large -> Large
            SplitButtonSize.Xlarge -> XLarge
        }
    }
}

/** `split_button.<variant>` for the default size, `split_button.<variant>.<size>` for the others. */
internal fun material3SplitButtonMetricKey(variant: SplitButtonVariant, size: SplitButtonSize): String =
    if (size == SplitButtonSize.Small) variant.metricKey() else "${variant.metricKey()}.${size.name.lowercase()}"

internal object Material3SplitButtonBinding : ViewComponentBinding<SplitButtonProps> {
    override val codec = SplitButtonCodec
    override val id = Material3ViewPlugin.SPLIT_BUTTON
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press", "toggle")
    override val variants = SplitButtonVariant.entries.map { it.name.lowercase() }

    /** The shared small frames, plus `split_button.<variant>.<size>` frames and label type. */
    override val metrics: Map<String, ControlMetrics> = buildMap {
        putAll(VIEW_SPLIT_BUTTON_METRICS)
        for (variant in SplitButtonVariant.entries) {
            for (size in SplitButtonSize.entries) {
                val key = material3SplitButtonMetricKey(variant, size)
                if (key != variant.metricKey()) put(key, Material3SplitButtonSizeSpec.of(size).metrics())
            }
        }
    }

    override fun createView(context: Context): View = Material3SplitButtonView(context)

    override fun updateView(view: View, node: ViewNodeScope<SplitButtonProps>) {
        (view as Material3SplitButtonView).bindSplitButton(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SplitButtonProps>) {
        (view as Material3SplitButtonView).refreshPalette(node.theme)
    }
}

// --- Material 3 Expressive FloatingActionButton (`@perigee/fab`) ---

/**
 * Material 3 Expressive FAB with exact `FabSmall/Baseline/LargeTokens`, press corner-radius spring
 * morph (`ExpressiveFastSpatial`), native `RippleDrawable` state layer, and M3 container roles.
 */
class Material3FabView(context: Context) : PerigeeFabView(context) {
    private var pressMorph: Float = 0f
    private var morphAnimator: ValueAnimator? = null
    private var lastRippleColor: Int = 0
    private var lastRippleRadius: Float = -1f

    override fun bindFab(node: ViewNodeScope<FabProps>) {
        super.bindFab(node)
        syncRipple()
    }

    override fun refreshPalette(theme: ViewTheme) {
        super.refreshPalette(theme)
        syncRipple()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        syncRipple()
    }

    private fun syncRipple() {
        if (props.disabled) {
            foreground = null
            lastRippleColor = 0
            return
        }
        val (_, fg) = resolveFabColors()
        val rippleColor = argbWithAlpha(fg, 0.14f)
        val radius = (fabCornerRadiusDp(props.size) * hostDensity).coerceAtMost(min(width, height) / 2f).coerceAtLeast(12f * hostDensity)
        val ripple = foreground as? RippleDrawable
        if (ripple != null && radius == lastRippleRadius) {
            if (rippleColor != lastRippleColor) ripple.setColor(ColorStateList.valueOf(rippleColor))
            lastRippleColor = rippleColor
        } else {
            val mask = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                cornerRadius = radius
                setColor(0xFFFFFFFF.toInt())
            }
            foreground = RippleDrawable(ColorStateList.valueOf(rippleColor), null, mask)
            lastRippleColor = rippleColor
            lastRippleRadius = radius
        }
    }

    override fun onFabPressChanged(pressed: Boolean) {
        val target = if (pressed) 1f else 0f
        morphAnimator?.cancel()
        morphAnimator = null
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            pressMorph = target
            return
        }
        val spring = Material3MotionScheme.ExpressiveFastSpatial
        morphAnimator = ValueAnimator.ofFloat(pressMorph, target).apply {
            duration = spring.settledDurationMs()
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                pressMorph = (anim.animatedValue as Float).coerceIn(0f, 1.2f)
                invalidate()
            }
            start()
        }
    }

    override fun onDetachedFromWindow() {
        morphAnimator?.cancel()
        morphAnimator = null
        super.onDetachedFromWindow()
    }

    override fun currentCornerRadiusPx(w: Float, h: Float): Float {
        val half = min(w, h) / 2f
        val rest = (fabCornerRadiusDp(props.size) * hostDensity).coerceAtMost(half)
        val pressed = (rest * 0.65f).coerceAtLeast(Material3ShapeScale.SMALL_DP * hostDensity).coerceAtMost(rest)
        return rest + (pressed - rest) * pressMorph.coerceIn(0f, 1f)
    }
}

internal object Material3FabBinding : ViewComponentBinding<FabProps> {
    override val codec = FabCodec
    override val id = Material3ViewPlugin.FAB
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = FabSize.entries.map { it.name.lowercase() }
    override val metrics = VIEW_FAB_METRICS

    override fun createView(context: Context): View = Material3FabView(context)

    override fun updateView(view: View, node: ViewNodeScope<FabProps>) {
        (view as Material3FabView).bindFab(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<FabProps>) {
        (view as Material3FabView).refreshPalette(node.theme)
    }
}
