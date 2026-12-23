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
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.view.animation.LinearInterpolator
import android.widget.OverScroller
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.ShapeKind
import dev.perigee.api.SharedProps
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ButtonShape
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.builtins.generated.FoldingHeaderCodec
import dev.perigee.builtins.generated.FoldingHeaderProps
import dev.perigee.builtins.generated.FoldingHeaderReturns
import dev.perigee.builtins.generated.PagerAxis
import dev.perigee.builtins.generated.PagerCodec
import dev.perigee.builtins.generated.PagerProps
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
 * Pure Android View built-in controls for all 34 standard Perigee components (zero Compose, zero Material).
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
        registrar.component(ViewPagerBinding)
        registrar.component(ViewAppBarBinding())
        registrar.component(ViewButtonGroupBinding())
        registrar.component(ViewFabMenuBinding())
        registrar.component(ViewPdfBinding)
        registrar.component(ViewWebBinding)
        registrar.component(ViewCanvasBinding)
        registrar.component(ViewOverlayBinding)
        registrar.component(ViewCardBinding())
        registrar.component(ViewBadgeBinding())
        registrar.component(ViewDividerBinding())
        registrar.component(ViewListItemBinding())
        registrar.component(ViewTooltipBinding())
        registrar.component(ViewNavigationDrawerBinding())
        registrar.component(ViewBottomAppBarBinding())
        registrar.component(ViewCarouselBinding())
        registrar.component(ViewFoldingHeaderBinding)
    }

    companion object {
        const val DESIGN: String = "android-view"
        const val VIEW: String = "@perigee/view-box"
        const val TEXT: String = "@perigee/view-text"
        const val BUTTON: String = "@perigee/view-button"
        const val SCROLL: String = "@perigee/view-scroll"
        const val FOLDING_HEADER: String = "@perigee/view-folding-header"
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
        const val PAGER: String = "@perigee/view-pager"
        const val APP_BAR: String = "@perigee/view-app-bar"
        const val BUTTON_GROUP: String = "@perigee/view-button-group"
        const val FAB_MENU: String = "@perigee/view-fab-menu"
        const val PDF: String = "@perigee/view-pdf"
        const val WEB: String = "@perigee/view-web"
        const val CANVAS: String = "@perigee/view-canvas"
        const val OVERLAY: String = "@perigee/view-overlay"
        const val CARD: String = "@perigee/view-card"
        const val BADGE: String = "@perigee/view-badge"
        const val DIVIDER: String = "@perigee/view-divider"
        const val LIST_ITEM: String = "@perigee/view-list-item"
        const val TOOLTIP: String = "@perigee/view-tooltip"
        const val NAVIGATION_DRAWER: String = "@perigee/view-navigation-drawer"
        const val BOTTOM_APP_BAR: String = "@perigee/view-bottom-app-bar"
        const val CAROUSEL: String = "@perigee/view-carousel"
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

/** Retained View for `@perigee/view`: box decoration, clip, transforms, pointer/focus/layout events, native pressed springs, and TalkBack accessibility. */
open class PerigeeBoxView(context: Context) : PerigeeCanvasGroup(context), View.OnClickListener, View.OnLongClickListener {
    override val acceptsInlineChildren: Boolean get() = true

    private var boundEmitter: ViewEmitter? = null
    private var clickBound: Boolean = false
    private var longClickBound: Boolean = false
    private var focusBound: Boolean = false
    private var touchListenerBound: Boolean = false
    private var handlesPressIn: Boolean = false
    private var handlesPressOut: Boolean = false
    private var handlesPointer: Boolean = false
    private var handlesLayout: Boolean = false
    private var lastReportedLayout: IntArray? = null
    private var lastReportedAttachment: Long = -1L
    private var isTouchPressed: Boolean = false
    private var pressSpring: ViewSpringAnimation? = null
    private var lastA11y: ViewAccessibilityMetadata? = null

    override fun onClick(v: View) {
        boundEmitter?.emit(ViewCodec.onPress())
    }

    override fun onLongClick(v: View): Boolean {
        val emitter = boundEmitter ?: return false
        if (!emitter.handles(ViewCodec.ON_LONG_PRESS)) return false
        emitter.emit(ViewCodec.onLongPress())
        return true
    }

    /** Fast path for `Op.Bind`-only updates (e.g. keyed `For` rebind on bulk item edits). */
    internal fun tryUpdateEmitterOnly(emitter: ViewEmitter): Boolean {
        if (!clickBound || !isEnabled || !emitter.handles(ViewCodec.ON_PRESS)) return false
        if (emitter.handles(ViewCodec.ON_LONG_PRESS) != longClickBound) return false
        if (emitter.handles(ViewCodec.ON_PRESS_IN) != handlesPressIn) return false
        if (emitter.handles(ViewCodec.ON_PRESS_OUT) != handlesPressOut) return false
        if (emitter.handles(ViewCodec.ON_POINTER) != handlesPointer) return false
        if (emitter.handles(ViewCodec.ON_LAYOUT) != handlesLayout) return false
        boundEmitter = emitter
        return true
    }

    private fun animatePressedState(pressed: Boolean) {
        if (isTouchPressed == pressed) return
        isTouchPressed = pressed
        val hasAnimProps = sharedProps.pressedScale != null || sharedProps.pressedRadius != null || sharedProps.pressedOpacity != null
        if (!hasAnimProps) return
        val spring = pressSpring ?: ViewSpringAnimation(0f, 0.004f, ::applyPress).also { pressSpring = it }
        val motion = themeScope?.motion ?: ViewMotionScheme.Default
        val target = if (pressed) 1f else 0f
        if (isAttachedToWindow) {
            spring.animateTo(target, motion.spec(sharedProps.transition) ?: motion.fastSpatial)
        } else {
            spring.snapTo(target)
        }
    }

    /** Shows [amount] of the pressed look. A spring may go a little below 0 or above 1. */
    private fun applyPress(amount: Float) {
        fun part(pressed: Double?): Float = if (pressed == null) 1f else 1f + (pressed.toFloat() - 1f) * amount
        pressedScaleMultiplier = part(sharedProps.pressedScale)
        pressedOpacityMultiplier = part(sharedProps.pressedOpacity)
        ViewMotion.press(this, sharedProps, pressedScaleMultiplier, pressedOpacityMultiplier)
        val pressedRadius = sharedProps.pressedRadius
        if (pressedRadius != null || pressedRadiusOverridePx != null) {
            val base = (sharedProps.radius.toFloat() * hostDensity).coerceAtLeast(0f)
            pressedRadiusOverridePx = if (pressedRadius == null || amount == 0f) {
                null
            } else {
                (base + (pressedRadius.toFloat() * hostDensity - base) * amount).coerceAtLeast(0f)
            }
            invalidate()
        }
    }

    override fun onDetachedFromWindow() {
        pressSpring?.finish()
        super.onDetachedFromWindow()
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!isEnabled) return super.onTouchEvent(event)
        val hasPressVisuals = sharedProps.pressedScale != null || sharedProps.pressedRadius != null || sharedProps.pressedOpacity != null
        if (handlesPointer || handlesPressIn || handlesPressOut || hasPressVisuals) {
            val d = hostDensity.coerceAtLeast(0.5f).toDouble()
            val lx = event.x.toDouble() / d
            val ly = event.y.toDouble() / d
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    if (hasPressVisuals) animatePressedState(true)
                    if (handlesPressIn) boundEmitter?.emit(ViewCodec.onPressIn())
                    if (handlesPointer) boundEmitter?.emit(ViewCodec.onPointer(dev.perigee.builtins.generated.ViewOnPointerPhase.Down, lx, ly))
                    if (!clickBound && !longClickBound) return true
                }
                MotionEvent.ACTION_MOVE -> {
                    if (handlesPointer) boundEmitter?.emit(ViewCodec.onPointer(dev.perigee.builtins.generated.ViewOnPointerPhase.Move, lx, ly))
                }
                MotionEvent.ACTION_UP -> {
                    if (hasPressVisuals) animatePressedState(false)
                    if (handlesPressOut) boundEmitter?.emit(ViewCodec.onPressOut())
                    if (handlesPointer) boundEmitter?.emit(ViewCodec.onPointer(dev.perigee.builtins.generated.ViewOnPointerPhase.Up, lx, ly))
                }
                MotionEvent.ACTION_CANCEL -> {
                    if (hasPressVisuals) animatePressedState(false)
                    if (handlesPressOut) boundEmitter?.emit(ViewCodec.onPressOut())
                    if (handlesPointer) boundEmitter?.emit(ViewCodec.onPointer(dev.perigee.builtins.generated.ViewOnPointerPhase.Cancel, lx, ly))
                }
            }
        }
        return super.onTouchEvent(event)
    }

    private fun emitLayoutIfChanged(
        xPx: Int,
        yPx: Int,
        wPx: Int,
        hPx: Int,
        density: Float,
        emitter: ViewEmitter?,
        attachment: Long,
    ) {
        if (!handlesLayout || emitter == null) return
        val w = wPx.coerceAtLeast(0)
        val h = hPx.coerceAtLeast(0)
        val prev = lastReportedLayout
        if (prev == null ||
            lastReportedAttachment != attachment ||
            prev[0] != xPx ||
            prev[1] != yPx ||
            prev[2] != w ||
            prev[3] != h
        ) {
            lastReportedLayout = intArrayOf(xPx, yPx, w, h)
            lastReportedAttachment = attachment
            val d = density.coerceAtLeast(0.5f).toDouble()
            emitter.emit(ViewCodec.onLayout(xPx / d, yPx / d, w / d, h / d))
        }
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        super.onLayout(changed, l, t, r, b)
        val w = (r - l).coerceAtLeast(0)
        val h = (b - t).coerceAtLeast(0)
        if (w > 0 || h > 0 || lastReportedLayout != null) {
            emitLayoutIfChanged(l, t, w, h, hostDensity, boundEmitter, lastReportedAttachment)
        }
    }

    override fun resetForRecycle() {
        super.resetForRecycle()
        pressSpring?.snapTo(0f)
        isTouchPressed = false
        boundEmitter = null
        handlesPressIn = false
        handlesPressOut = false
        handlesPointer = false
        handlesLayout = false
        lastReportedLayout = null
        lastReportedAttachment = -1L
        if (clickBound) {
            clickBound = false
            setOnClickListener(null)
            isClickable = false
        }
        if (longClickBound) {
            longClickBound = false
            setOnLongClickListener(null)
            isLongClickable = false
        }
        if (focusBound) {
            focusBound = false
            onFocusChangeListener = null
            isFocusable = false
        }
        touchListenerBound = false
        if (!isEnabled) isEnabled = true
        lastA11y = null
        contentDescription = null
    }

    fun bindBox(node: ViewNodeScope<ViewProps>) {
        val props = node.props
        val shared = node.shared
        val emitter = node.emitter
        val clickable = emitter.handles(ViewCodec.ON_PRESS)
        val longClickable = emitter.handles(ViewCodec.ON_LONG_PRESS)
        val focusHandled = emitter.handles(ViewCodec.ON_FOCUS)
        handlesPressIn = emitter.handles(ViewCodec.ON_PRESS_IN)
        handlesPressOut = emitter.handles(ViewCodec.ON_PRESS_OUT)
        handlesPointer = emitter.handles(ViewCodec.ON_POINTER)
        val wasHandlingLayout = handlesLayout
        handlesLayout = emitter.handles(ViewCodec.ON_LAYOUT)
        if (!handlesLayout) {
            lastReportedLayout = null
            lastReportedAttachment = -1L
        } else if (!wasHandlingLayout) {
            lastReportedLayout = null
        }
        val enabled = !props.disabled
        if (isEnabled != enabled) isEnabled = enabled
        applySharedStyle(shared, node.theme, node.density)
        val wantAnyEmitter = handlesLayout || ((clickable || longClickable || focusHandled || handlesPressIn || handlesPressOut || handlesPointer) && enabled)
        boundEmitter = if (wantAnyEmitter) emitter else null
        if (handlesLayout && (node.rect.width > 0 || node.rect.height > 0)) {
            emitLayoutIfChanged(
                xPx = node.rect.x,
                yPx = node.rect.y,
                wPx = node.rect.width,
                hPx = node.rect.height,
                density = node.density,
                emitter = emitter,
                attachment = node.attachment,
            )
        }

        val wantClick = clickable && enabled
        if (wantClick) {
            if (!clickBound) {
                clickBound = true
                setOnClickListener(this)
                isClickable = true
            }
        } else if (clickBound) {
            clickBound = false
            setOnClickListener(null)
            isClickable = false
        }

        val wantLongClick = longClickable && enabled
        if (wantLongClick) {
            if (!longClickBound) {
                longClickBound = true
                setOnLongClickListener(this)
                isLongClickable = true
            }
        } else if (longClickBound) {
            longClickBound = false
            setOnLongClickListener(null)
            isLongClickable = false
        }

        val wantFocusable = (props.focusable || focusHandled) && enabled
        if (isFocusable != wantFocusable) isFocusable = wantFocusable
        if (focusHandled && enabled) {
            if (!focusBound) {
                focusBound = true
                setOnFocusChangeListener { _, hasFocus ->
                    boundEmitter?.emit(ViewCodec.onFocus(hasFocus))
                }
            }
        } else if (focusBound) {
            focusBound = false
            onFocusChangeListener = null
        }

        val a11y = resolveAccessibilityMetadata(
            shared = shared,
            defaultRoleClassName = if (clickable) "android.widget.Button" else null,
            interactive = clickable || longClickable,
            enabled = enabled,
            density = node.density,
        )
        if (a11y != lastA11y) {
            lastA11y = a11y
            applyViewAccessibility(this, a11y)
        }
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

    override val recycleLimit: Int get() = 32

    override fun recycleView(view: View): Boolean {
        val box = view as? PerigeeBoxView ?: return false
        box.resetForRecycle()
        return true
    }

    override fun updateEmitter(view: View, node: ViewNodeScope<ViewProps>): Boolean =
        (view as? PerigeeBoxView)?.tryUpdateEmitterOnly(node.emitter) == true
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
    private var lastA11y: ViewAccessibilityMetadata? = null

    // Cached layout reference for the current width so repeated draws need zero map lookups too.
    private var cachedLayout: Layout? = null
    private var cachedLayoutWidth: Int = -1
    private var cachedSpansColored: Boolean = false
    internal var needsDeferredInvalidate: Boolean = false
        private set

    var relayoutCount: Long = 0L
        private set

    var invalidateCount: Long = 0L
        private set

    override fun requestLayout() {
        relayoutCount += 1L
        super.requestLayout()
    }

    override fun invalidate() {
        needsDeferredInvalidate = false
        invalidateCount += 1L
        super.invalidate()
    }

    private fun enclosingScrollView(): PerigeeScrollView? {
        var cur = parent
        while (cur is View) {
            if (cur is PerigeeScrollView) return cur
            cur = cur.parent
        }
        return null
    }

    private fun isWithinScrollPrefetchViewport(sv: PerigeeScrollView): Boolean {
        val vw = sv.width
        val vh = sv.height
        if (vw <= 0 || vh <= 0) return true
        var x = left
        var y = top
        var cur = parent
        while (cur is View && cur !== sv) {
            x += cur.left - cur.scrollX
            y += cur.top - cur.scrollY
            cur = cur.parent
        }
        val minX = sv.scrollX - vw / 2
        val maxX = sv.scrollX + vw + vw / 2
        val minY = sv.scrollY - (vh * 3) / 4
        val maxY = sv.scrollY + vh + (vh * 3) / 4
        return (x + width) > minX && x < maxX && (y + height) > minY && y < maxY
    }

    private fun invalidateOrDefer() {
        if (isAttachedToWindow) {
            val sv = enclosingScrollView()
            if (sv != null && !isWithinScrollPrefetchViewport(sv)) {
                needsDeferredInvalidate = true
                invalidateCount += 1L
                sv.noteDeferredTextView()
                return
            }
        }
        invalidate()
    }

    internal fun flushDeferredInvalidateIfNeeded() {
        if (!needsDeferredInvalidate) return
        needsDeferredInvalidate = false
        super.invalidate()
    }

    internal fun resetForRecycle() {
        rolling = null
        roll.cancel()
        props = TextCodec.initial
        sharedProps = SharedProps()
        textEnv = null
        hostDensity = 1f
        hostRtl = false
        lastA11y = null
        cachedLayout = null
        cachedLayoutWidth = -1
        cachedSpansColored = false
        needsDeferredInvalidate = false
        if (alpha != 1f) alpha = 1f
        contentDescription = null
        resetRecycledLayoutParams(layoutParams)
    }

    // The old and the new characters while a number rolls.
    private var rolling: RollPlan? = null
    private val roll = ViewSpringAnimation(1f, 0.002f) { invalidate() }

    private fun startRoll(from: TextProps, to: TextProps, theme: ViewTheme) {
        rolling = if (to.roll && isAttachedToWindow && to.text.spans.size == 1 && canRunViewAnimators()) {
            rollPlan(from.text.plain, to.text.plain)
        } else {
            null
        }
        if (rolling == null) {
            roll.snapQuietly(1f)
            return
        }
        roll.snapQuietly(0f)
        roll.animateTo(1f, theme.motion.defaultSpatial)
    }

    /** Draws [layout] with its changed characters on their way. Returns false when it can't. */
    private fun drawRoll(canvas: Canvas, layout: Layout): Boolean {
        val plan = rolling ?: return false
        if (!roll.isRunning || layout.lineCount != 1 || layout.getEllipsisCount(0) > 0) return false
        val text = layout.text
        val top = layout.getLineTop(0).toFloat()
        val bottom = layout.getLineBottom(0).toFloat()
        val baseline = layout.getLineBaseline(0).toFloat()
        val reach = (bottom - top) * plan.direction
        val progress = roll.value
        val shown = progress.coerceIn(0f, 1f)
        val paint = layout.paint
        val ink = paint.color
        val inkAlpha = paint.alpha

        fun edge(index: Int): Float =
            if (index < text.length) layout.getPrimaryHorizontal(index) else layout.getLineRight(0)

        val save = canvas.save()
        for (glyph in plan.changed) {
            if (glyph.index >= text.length) continue
            canvas.clipOutRect(edge(glyph.index), top, edge(glyph.index + 1), bottom)
        }
        layout.draw(canvas)
        canvas.restoreToCount(save)

        canvas.save()
        canvas.clipRect(0f, top, width.toFloat(), bottom)
        for (glyph in plan.changed) {
            if (glyph.index >= text.length) continue
            val left = edge(glyph.index)
            paint.alpha = (inkAlpha * shown).toInt()
            canvas.drawText(text, glyph.index, glyph.index + 1, left, baseline + reach * (1f - progress), paint)
            val old = glyph.from?.toString() ?: continue
            val inset = (edge(glyph.index + 1) - left - paint.measureText(old)) / 2f
            paint.alpha = (inkAlpha * (1f - shown)).toInt()
            canvas.drawText(old, left + inset, baseline - reach * progress, paint)
        }
        canvas.restoreToCount(save)
        paint.color = ink
        return true
    }

    override fun onDetachedFromWindow() {
        roll.finish()
        super.onDetachedFromWindow()
    }

    fun bindText(node: ViewNodeScope<TextProps>) {
        val nextProps = node.props
        if (nextProps.text != props.text || !nextProps.roll) startRoll(props, nextProps, node.theme)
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

        val visualChanged = geometryChanged ||
            props.color != nextProps.color ||
            sharedProps != node.shared ||
            themeScope !== node.theme ||
            hostDensity != node.density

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

        val a11y = textAccessibility(props, sharedProps, node.density)
        if (a11y != lastA11y) {
            lastA11y = a11y
            applyViewAccessibility(this, a11y)
        }
        if (visualChanged) {
            invalidateOrDefer()
        }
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

        val painter = BoxDecorationPainter.shared
        if (sharedProps.background != null) {
            painter.drawBackground(canvas, w.toFloat(), h.toFloat(), sharedProps, themeScope, hostDensity)
        }

        val save = if (sharedProps.clip) {
            canvas.save().also { painter.applyClip(canvas, w.toFloat(), h.toFloat(), sharedProps, hostDensity) }
        } else {
            -1
        }

        val layout = resolveDrawLayout(w)
        if (layout != null) {
            val ink = themeScope.resolve(props.color ?: DEFAULT_INK)
            layout.paint.color = ink
            if (!drawRoll(canvas, layout)) layout.draw(canvas)
        }

        if (save >= 0) {
            canvas.restoreToCount(save)
        }
        if (sharedProps.borderWidth > 0.0) {
            painter.drawBorder(canvas, w.toFloat(), h.toFloat(), sharedProps, themeScope, hostDensity)
        }
    }

    private fun resolveDrawLayout(widthPx: Int): Layout? {
        if (cachedLayout != null && cachedLayoutWidth == widthPx) {
            return cachedLayout
        }
        val env = textEnv ?: return null
        val layout = resolveTextDrawLayout(
            props = props,
            env = env,
            theme = themeScope,
            rtl = hostRtl,
            widthPx = widthPx,
            hasColoredSpans = cachedSpansColored,
        )
        if (layout != null) {
            cachedLayout = layout
            cachedLayoutWidth = widthPx
        }
        return layout
    }
}

/**
 * Resolves a cached or freshly shaped Android [Layout] for drawing a [TextProps] node.
 * Shared between [PerigeeTextView] and [TextInlineDrawing].
 */
internal fun resolveTextDrawLayout(
    props: TextProps,
    env: ViewTextEnvironment,
    theme: ViewTheme,
    rtl: Boolean,
    widthPx: Int,
    hasColoredSpans: Boolean,
): Layout? {
    val recipe = props.toTextRecipe()
    val spans = props.text.spans

    if (!hasColoredSpans) {
        val shaped = env.port?.resolveForDraw(
            environment = env,
            spans = spans,
            recipe = recipe,
            ellipsis = props.ellipsis,
            maxLines = props.maxLines,
            rtl = rtl,
            widthPx = widthPx,
            align = props.align,
        )
        val layout = shaped?.layout
        if (layout != null) {
            return layout
        }
    }

    // Colored spans (or fallback when no TextPort is attached) build a dedicated StaticLayout
    // using the exact same resolveTextStyle(recipe, ...) weights and features as measurement.
    val resolved = resolveTextStyle(recipe, env.styles)
    val paint = buildTextPaint(
        resolved = resolved,
        density = env.density,
        fontScale = env.fontScale,
        displayMetrics = env.displayMetrics,
        color = theme.resolve(props.color ?: DEFAULT_INK),
    )
    val leadingPx = resolved.lineHeightSp?.let {
        spToPx(it, env.density, env.fontScale, env.displayMetrics)
    }
    val text = buildTextCharSequence(
        spans = spans,
        style = resolved,
        density = env.density,
        fontScale = env.fontScale,
        displayMetrics = env.displayMetrics,
        paintColor = theme::resolve,
        leadingPx = leadingPx,
    )
    return StaticLayout.Builder.obtain(text, 0, text.length, paint, widthPx)
        .setAlignment(layoutAlignment(props.align, rtl))
        .setTextDirection(textDirectionHeuristic(resolved.direction, rtl))
        .setIncludePad(false)
        .setMaxLines(props.maxLines?.coerceAtLeast(1) ?: Int.MAX_VALUE)
        .apply {
            if (props.ellipsis) {
                setEllipsize(TextUtils.TruncateAt.END)
                setEllipsizedWidth(widthPx)
            }
            if (props.align == dev.perigee.builtins.generated.TextAlign.Justify) {
                setJustificationMode(Layout.JUSTIFICATION_MODE_INTER_WORD)
            }
        }
        .build()
}

/** What TalkBack hears for a Text node, whether it has its own View or is drawn inline. */
internal fun textAccessibility(props: TextProps, shared: SharedProps, density: Float): ViewAccessibilityMetadata =
    resolveAccessibilityMetadata(
        shared = shared,
        defaultLabel = props.text.plain.takeIf { it.isNotEmpty() },
        density = density,
    )

/** A Text node drawn on its container's canvas, with the layout cached per width. */
internal class TextInlineDrawing(private val node: ViewNodeScope<TextProps>) : ViewInlineDrawing {
    private var layout: Layout? = null
    private var layoutWidth: Int = -1
    private var coloredSpans: Boolean = false

    /** The node's props or environment changed: shape again on the next draw. */
    fun invalidate() {
        layout = null
        layoutWidth = -1
        coloredSpans = node.props.text.spans.any { it.color != null }
    }

    init {
        invalidate()
    }

    override fun draw(canvas: Canvas, widthPx: Int, heightPx: Int) {
        val props = node.props
        var current = layout
        if (current == null || layoutWidth != widthPx) {
            val env = node.textEnvironment ?: return
            current = resolveTextDrawLayout(
                props = props,
                env = env,
                theme = node.theme,
                rtl = node.rtl,
                widthPx = widthPx,
                hasColoredSpans = coloredSpans,
            ) ?: return
            layout = current
            layoutWidth = widthPx
        }
        current.paint.color = node.theme.resolve(props.color ?: DEFAULT_INK)
        current.draw(canvas)
    }

    override fun describe(info: AccessibilityNodeInfo) {
        applyAccessibilityMetadata(info, textAccessibility(node.props, node.shared, node.density))
    }

    override fun refreshPalette() {
        if (coloredSpans) {
            layout = null
            layoutWidth = -1
        }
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

    override val drawsInline: Boolean get() = true

    override fun inlineDrawing(node: ViewNodeScope<TextProps>, previous: ViewInlineDrawing?): ViewInlineDrawing? {
        // Rolling digits redraw themselves, so they need a View.
        if (node.props.roll) return null
        return (previous as? TextInlineDrawing)?.also { it.invalidate() } ?: TextInlineDrawing(node)
    }

    override val recycleLimit: Int get() = 64

    override fun recycleView(view: View): Boolean {
        val text = view as? PerigeeTextView ?: return false
        text.resetForRecycle()
        return true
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

        val interactive = !props.disabled && !props.loading
        isEnabled = interactive
        bindClickAction(interactive) {
            if (!props.disabled && !props.loading) onPressCallback?.invoke()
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
                argbWithAlpha(resolvedInk, fade), props.checked, iconPaint, labelPaint, iconPath,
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

    override val metrics: Map<String, ControlMetrics> = buildMap {
        for (variant in ButtonVariant.entries) {
            val horizontal = if (variant == ButtonVariant.Plain) 12f else 24f
            val plain = ControlMetrics(
                inset = Edges(horizontal, 8f, horizontal, 8f),
                minWidth = 58f,
                minHeight = 48f,
            )
            put(variant.metricKey(), plain)
            // An 18dp leading icon and its 6dp gap.
            put("${variant.metricKey()}.icon", plain.withLeadingIcon(18f + 6f))
        }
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
 * Window-coordinate touch drag tracker with sub-pixel remainder accumulation and multi-touch
 * pointer handoff. Shared by [PerigeeScrollView] and [PerigeePagerView] so view-position shifts
 * during layout (e.g. collapsing sibling headers) never invert drag deltas, and sub-pixel moves
 * on high-refresh displays accumulate instead of truncating to zero.
 */
internal class ViewScrollDragTracker {
    var activePointerId: Int = MotionEvent.INVALID_POINTER_ID
        private set
    var lastScreenX: Float = 0f
        private set
    var lastScreenY: Float = 0f
        private set
    var remainderX: Float = 0f
        private set
    var remainderY: Float = 0f
        private set

    fun beginPointer(pointerId: Int, screenX: Float, screenY: Float) {
        activePointerId = pointerId
        lastScreenX = screenX
        lastScreenY = screenY
        remainderX = 0f
        remainderY = 0f
    }

    fun resetAnchor(screenX: Float, screenY: Float) {
        lastScreenX = screenX
        lastScreenY = screenY
        remainderX = 0f
        remainderY = 0f
    }

    fun reset() {
        activePointerId = MotionEvent.INVALID_POINTER_ID
        remainderX = 0f
        remainderY = 0f
    }

    /** Raw finger displacement (`last - current`) in screen pixels since the last sample. */
    fun rawDelta(screenX: Float, screenY: Float): Pair<Float, Float> {
        val rawDx = lastScreenX - screenX
        val rawDy = lastScreenY - screenY
        lastScreenX = screenX
        lastScreenY = screenY
        return rawDx to rawDy
    }

    /**
     * Accumulates fractional pixel deltas and returns integer pixels to scroll, preserving the
     * fractional remainder for subsequent `ACTION_MOVE` events.
     */
    fun consumeIntDelta(rawDx: Float, rawDy: Float): Pair<Int, Int> {
        val totalX = rawDx + remainderX
        val totalY = rawDy + remainderY
        val intX = totalX.roundToInt()
        val intY = totalY.roundToInt()
        remainderX = totalX - intX
        remainderY = totalY - intY
        return intX to intY
    }
}

internal data class ScrollChangeDispatch(
    val emitOnScroll: Boolean,
    val dxDp: Double,
    val dyDp: Double,
)

internal fun resolveScrollChangeDispatch(
    l: Int,
    t: Int,
    oldl: Int,
    oldt: Int,
    density: Float,
    clamping: Boolean,
): ScrollChangeDispatch {
    val moved = l != oldl || t != oldt
    if (clamping) {
        return ScrollChangeDispatch(
            emitOnScroll = moved,
            dxDp = 0.0,
            dyDp = 0.0,
        )
    }
    val scale = density.coerceAtLeast(0.01f).toDouble()
    return ScrollChangeDispatch(
        emitOnScroll = moved,
        dxDp = (l - oldl) / scale,
        dyDp = (t - oldt) / scale,
    )
}

private fun motionEventScreenX(event: MotionEvent, pointerIndex: Int): Float =
    if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.Q) {
        event.getRawX(pointerIndex)
    } else {
        event.getX(pointerIndex) + (event.rawX - event.x)
    }

private fun motionEventScreenY(event: MotionEvent, pointerIndex: Int): Float =
    if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.Q) {
        event.getRawY(pointerIndex)
    } else {
        event.getY(pointerIndex) + (event.rawY - event.y)
    }

private fun addMotionEventInScreenCoords(tracker: VelocityTracker, event: MotionEvent) {
    val copy = MotionEvent.obtain(event)
    try {
        copy.offsetLocation(event.rawX - event.x, event.rawY - event.y)
        tracker.addMovement(copy)
    } finally {
        copy.recycle()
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
    private val dragTracker = ViewScrollDragTracker()
    private var dragging: Boolean = false
    private var clampingScrollOffset: Boolean = false

    /** The header above this content, if one folds. It takes part in every drag and fling. */
    private var header: PerigeeFoldingHeaderView? = null

    /** Where the last frame of a fling was that also moves [header] or a bar; null for a plain fling. */
    private var sharedFlingAt: Int? = null

    private var sharedProps: SharedProps = SharedProps()
    private var themeScope: ViewTheme? = null
    private var hostDensity: Float = 1f
    private var lastA11y: ViewAccessibilityMetadata? = null
    private var hasDeferredTextViews: Boolean = false

    internal fun noteDeferredTextView() {
        hasDeferredTextViews = true
    }

    internal fun flushDeferredTextViewsIfNeeded() {
        if (!hasDeferredTextViews) return
        val vw = width
        val vh = height
        if (vw <= 0 || vh <= 0) return
        val minX = scrollX - vw / 2
        val maxX = scrollX + vw + vw / 2
        val minY = scrollY - (vh * 3) / 4
        val maxY = scrollY + vh + (vh * 3) / 4
        val stillDeferred = flushDeferredSubtree(contentGroup, 0, 0, minX, minY, maxX, maxY)
        hasDeferredTextViews = stillDeferred
    }

    private fun flushDeferredSubtree(
        group: ViewGroup,
        offsetX: Int,
        offsetY: Int,
        minX: Int,
        minY: Int,
        maxX: Int,
        maxY: Int,
    ): Boolean {
        var anyStillDeferred = false
        val count = group.childCount
        for (i in 0 until count) {
            val child = group.getChildAt(i)
            val l = offsetX + child.left
            val t = offsetY + child.top
            val r = l + child.width
            val b = t + child.height
            val intersects = r > minX && l < maxX && b > minY && t < maxY
            when (child) {
                is PerigeeTextView -> {
                    if (child.needsDeferredInvalidate) {
                        if (intersects) child.flushDeferredInvalidateIfNeeded()
                        else anyStillDeferred = true
                    }
                }
                is PerigeeCanvasGroup -> {
                    if (child.needsDeferredInvalidate) {
                        if (intersects) child.flushDeferredInvalidateIfNeeded()
                        else anyStillDeferred = true
                    }
                    if (child.childCount > 0) {
                        if (intersects) {
                            if (flushDeferredSubtree(child, l, t, minX, minY, maxX, maxY)) {
                                anyStillDeferred = true
                            }
                        } else {
                            anyStillDeferred = true
                        }
                    }
                }
                is ViewGroup -> {
                    if (intersects) {
                        if (flushDeferredSubtree(child, l, t, minX, minY, maxX, maxY)) {
                            anyStillDeferred = true
                        }
                    } else {
                        anyStillDeferred = true
                    }
                }
            }
        }
        return anyStillDeferred
    }

    // Scroll offset reporting + sticky child indices.
    protected var stickyIndices: Set<Int> = emptySet()
    private val activeStickyViews: MutableSet<View> = LinkedHashSet()
    private var onScrollCallback: ((Double, Double, Double, Double) -> Unit)? = null

    // Programmatic scrolling: a request waits for the layout of the message it came with.
    private var scrollSeq: Int? = null
    private var scrollRequest: ParsedScrollCommand? = null
    private val glide = ViewSpringAnimation(0f, 0.5f, ::glideTo)

    private fun glideTo(at: Float) {
        val offset = at.roundToInt()
        if (scrollAxis == ScrollAxis.Horizontal) {
            scrollTo(offset.coerceIn(0, maxScrollX()), 0)
        } else {
            scrollTo(0, offset.coerceIn(0, maxScrollY()))
        }
        onScrollPositionChanged(moving = glide.isRunning)
    }

    protected fun requestScroll(seq: Int, raw: String) {
        if (seq == scrollSeq) return
        val mounted = scrollSeq != null
        scrollSeq = seq
        scrollRequest = null
        if (seq <= 0) return
        val command = parseScrollCommand(raw) ?: return
        scrollRequest = if (mounted) command else command.copy(animated = false)
        requestLayout()
    }

    private fun runScrollRequest() {
        val request = scrollRequest ?: return
        if (width <= 0 || height <= 0) return
        scrollRequest = null
        val horizontal = scrollAxis == ScrollAxis.Horizontal
        val wanted = when (request.kind) {
            ScrollCommandKind.Index -> childOffset(request.value.toInt()) ?: return
            ScrollCommandKind.X -> if (horizontal) (request.value * hostDensity).roundToInt() else return
            ScrollCommandKind.Y -> if (!horizontal) (request.value * hostDensity).roundToInt() else return
        }
        val target = wanted.coerceIn(0, if (horizontal) maxScrollX() else maxScrollY())
        if (!scroller.isFinished) scroller.abortAnimation()
        glide.cancel()
        val from = if (horizontal) scrollX else scrollY
        if (request.animated && isAttachedToWindow && canRunViewAnimators()) {
            glide.snapQuietly(from.toFloat())
            // Content must not swing past its target.
            val stiffness = (themeScope?.motion ?: ViewMotionScheme.Default).defaultSpatial.stiffness
            glide.animateTo(target.toFloat(), Material3SpringSpec(1f, stiffness))
        } else {
            scrollTo(if (horizontal) target else 0, if (horizontal) 0 else target)
            onScrollPositionChanged(moving = false)
        }
    }

    /** Where the child at [index] starts, looking through one wrapper as sticky children do. */
    private fun childOffset(index: Int): Int? {
        val horizontal = scrollAxis == ScrollAxis.Horizontal
        val wrapper = (contentGroup.getChildAt(0) as? PerigeeCanvasGroup)?.takeIf {
            contentGroup !is PerigeeListContentGroup && contentGroup.childCount == 1
        }
        val container = wrapper ?: contentGroup
        val origin = if (wrapper == null) 0 else if (horizontal) wrapper.left else wrapper.top
        container.inlineChildren?.let { nodes ->
            val rect = nodes.getOrNull(index)?.place?.rect ?: return null
            return origin + if (horizontal) rect.x else rect.y
        }
        val child = container.getChildAt(index) ?: return null
        return origin + if (horizontal) child.left else child.top
    }

    // Pull-to-refresh state (M3 Expressive PullToRefreshDefaults.LoadingIndicator: 48dp contained
    // morphing LoadingIndicator, 80dp threshold, 0.5 drag multiplier, overshoot tension, threshold
    // haptic, programmatic refreshing support, and spring scale-out).
    private var isRefreshing: Boolean = false
    private var onRefreshCallback: (() -> Unit)? = null
    private var rawPullPx: Float = 0f
    private var pullingToRefresh: Boolean = false
    private var crossedRefreshThreshold: Boolean = false
    private var refreshDisplayFraction: Float = 0f
    private var refreshScale: Float = 0f
    private var refreshMorphStep: Int = 0
    private var refreshMorphProgress: Float = 0f
    private var refreshMorphRotationDeg: Float = 0f
    private var refreshGlobalRotationDeg: Float = 0f
    private var refreshMorphAnimator: ValueAnimator? = null
    private var refreshRotationAnimator: ValueAnimator? = null
    private var refreshTransitionAnimator: ValueAnimator? = null
    private val refreshContainerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val refreshShapePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val refreshShapePath = Path()

    init {
        setWillNotDraw(true)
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
        val parsedSticky = parseStickyIndices(node.props.stickyIndices)
        val stickyChanged = parsedSticky != stickyIndices
        stickyIndices = parsedSticky
        onScrollCallback = if (node.emitter.handles(ScrollCodec.ON_SCROLL)) {
            { x, y, dx, dy ->
                val scale = hostDensity.coerceAtLeast(0.01f).toDouble()
                node.emit(
                    ScrollCodec.onScroll(
                        x = x,
                        y = y,
                        dx = dx,
                        dy = dy,
                        viewportHeight = height / scale,
                        contentHeight = contentHeightPx / scale,
                    ),
                )
            }
        } else {
            null
        }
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
        if (stickyChanged || stickyIndices.isNotEmpty()) {
            applyStickyOffsets()
        }
        requestScroll(node.props.scrollSeq, node.props.scrollCommand)
    }

    protected fun configureRefresh(refreshing: Boolean, onRefresh: (() -> Unit)?) {
        val wasRefreshing = isRefreshing
        isRefreshing = refreshing
        onRefreshCallback = onRefresh
        if (refreshing && !wasRefreshing) {
            startRefreshMorph()
            animateRefreshTransition(
                fromFraction = refreshDisplayFraction.coerceAtLeast(0f),
                toFraction = 1f,
                fromScale = refreshScale.coerceAtLeast(0f),
                toScale = 1f,
                spring = Material3MotionScheme.ExpressiveDefaultSpatial,
                onEnd = null,
            )
        } else if (!refreshing && wasRefreshing) {
            rawPullPx = 0f
            pullingToRefresh = false
            crossedRefreshThreshold = false
            animateRefreshTransition(
                fromFraction = refreshDisplayFraction.coerceAtLeast(1f),
                toFraction = 1f,
                fromScale = refreshScale.coerceAtLeast(0.01f),
                toScale = 0f,
                spring = Material3MotionScheme.ExpressiveDefaultSpatial,
                onEnd = {
                    stopRefreshMorph()
                    refreshDisplayFraction = 0f
                    refreshScale = 0f
                    invalidate()
                },
            )
        }
    }

    private fun animateRefreshTransition(
        fromFraction: Float,
        toFraction: Float,
        fromScale: Float,
        toScale: Float,
        spring: Material3SpringSpec,
        onEnd: (() -> Unit)?,
    ) {
        refreshTransitionAnimator?.cancel()
        refreshTransitionAnimator = null
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            refreshDisplayFraction = toFraction
            refreshScale = toScale
            onEnd?.invoke()
            invalidate()
            return
        }
        refreshTransitionAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = spring.settledDurationMs().coerceIn(180L, 420L)
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                val t = anim.animatedValue as Float
                refreshDisplayFraction = (fromFraction + (toFraction - fromFraction) * t).coerceAtLeast(0f)
                refreshScale = (fromScale + (toScale - fromScale) * t).coerceIn(0f, 1.15f)
                invalidate()
            }
            addListener(
                object : android.animation.AnimatorListenerAdapter() {
                    private var cancelled = false
                    override fun onAnimationCancel(animation: android.animation.Animator) {
                        cancelled = true
                    }
                    override fun onAnimationEnd(animation: android.animation.Animator) {
                        if (refreshTransitionAnimator === animation) refreshTransitionAnimator = null
                        if (!cancelled) {
                            refreshDisplayFraction = toFraction
                            refreshScale = toScale
                            onEnd?.invoke()
                            invalidate()
                        }
                    }
                },
            )
            start()
        }
    }

    private fun startRefreshMorph() {
        if (!isAttachedToWindow || !canRunViewAnimators()) return
        if (refreshMorphAnimator == null) {
            refreshMorphAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
                duration = Material3ExpressiveShapes.MORPH_INTERVAL_MS
                repeatCount = ValueAnimator.INFINITE
                repeatMode = ValueAnimator.RESTART
                interpolator = Material3ExpressiveShapes.MorphInterpolator
                addListener(object : android.animation.AnimatorListenerAdapter() {
                    override fun onAnimationRepeat(animation: android.animation.Animator) {
                        refreshMorphStep = (refreshMorphStep + 1) % Material3ExpressiveShapes.IndeterminateSequence.size
                        refreshMorphRotationDeg = (refreshMorphRotationDeg + 90f) % 360f
                    }
                })
                addUpdateListener { anim ->
                    refreshMorphProgress = anim.animatedValue as Float
                    invalidate()
                }
                start()
            }
        }
        if (refreshRotationAnimator == null) {
            refreshRotationAnimator = ValueAnimator.ofFloat(0f, 360f).apply {
                duration = Material3ExpressiveShapes.GLOBAL_ROTATION_DURATION_MS
                repeatCount = ValueAnimator.INFINITE
                repeatMode = ValueAnimator.RESTART
                interpolator = LinearInterpolator()
                addUpdateListener { anim ->
                    refreshGlobalRotationDeg = anim.animatedValue as Float
                }
                start()
            }
        }
    }

    private fun stopRefreshMorph() {
        refreshMorphAnimator?.cancel()
        refreshMorphAnimator = null
        refreshRotationAnimator?.cancel()
        refreshRotationAnimator = null
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        header = generateSequence(parent) { it.parent }.firstNotNullOfOrNull { it as? PerigeeFoldingHeaderView }
        if (isRefreshing) {
            refreshDisplayFraction = 1f
            refreshScale = 1f
            startRefreshMorph()
            invalidate()
        }
    }

    override fun onDetachedFromWindow() {
        refreshTransitionAnimator?.cancel()
        refreshTransitionAnimator = null
        stopRefreshMorph()
        glide.cancel()
        recycleVelocityTracker()
        dragTracker.reset()
        dragging = false
        header = null
        super.onDetachedFromWindow()
    }

    protected fun applyContainerShared(shared: SharedProps, theme: ViewTheme, density: Float) {
        val changed = sharedProps != shared || themeScope !== theme || hostDensity != density
        sharedProps = shared
        themeScope = theme
        hostDensity = density
        val wantDraw = shared.background != null
        if (willNotDraw() == wantDraw) setWillNotDraw(!wantDraw)
        val targetAlpha = shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha
        val a11y = resolveAccessibilityMetadata(shared, density = density)
        if (a11y != lastA11y) {
            lastA11y = a11y
            applyViewAccessibility(this, a11y)
        }
        if (changed) invalidate()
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

    internal fun intrinsicContentHeightPx(): Int = contentHeightPx.coerceAtLeast(0)

    override fun canScrollVertically(direction: Int): Boolean {
        if (scrollAxis != ScrollAxis.Vertical) return false
        val max = maxScrollY()
        if (max <= 0) return false
        return if (direction < 0) scrollY > 0 else scrollY < max
    }

    protected fun clampScrollOffset() {
        val targetX = if (scrollAxis == ScrollAxis.Horizontal) scrollX.coerceIn(0, maxScrollX()) else 0
        val targetY = if (scrollAxis == ScrollAxis.Vertical) scrollY.coerceIn(0, maxScrollY()) else 0
        if (targetX != scrollX || targetY != scrollY) {
            clampingScrollOffset = true
            try {
                scrollTo(targetX, targetY)
            } finally {
                clampingScrollOffset = false
            }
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
        runScrollRequest()
        applyStickyOffsets()
        flushDeferredTextViewsIfNeeded()
    }

    override fun onScrollChanged(l: Int, t: Int, oldl: Int, oldt: Int) {
        super.onScrollChanged(l, t, oldl, oldt)
        applyStickyOffsets()
        val dispatch = resolveScrollChangeDispatch(
            l = l,
            t = t,
            oldl = oldl,
            oldt = oldt,
            density = hostDensity,
            clamping = clampingScrollOffset,
        )
        val cb = onScrollCallback
        if (cb != null && dispatch.emitOnScroll) {
            val scale = hostDensity.coerceAtLeast(0.01f).toDouble()
            cb(l / scale, t / scale, dispatch.dxDp, dispatch.dyDp)
        }
    }

    internal fun applyStickyOffsets() {
        if (stickyIndices.isEmpty()) {
            if (activeStickyViews.isNotEmpty()) {
                for (v in activeStickyViews) {
                    v.translationX = 0f
                    v.translationY = 0f
                    v.translationZ = 0f
                }
                activeStickyViews.clear()
            }
            return
        }
        val useWrapper = contentGroup.childCount == 1 &&
            contentGroup.getChildAt(0) is ViewGroup &&
            stickyIndices.any { it >= 1 }
        val container: ViewGroup = if (useWrapper) contentGroup.getChildAt(0) as ViewGroup else contentGroup
        val containerOffsetX = if (useWrapper) container.left else 0
        val containerOffsetY = if (useWrapper) container.top else 0
        val sortedSticky = stickyIndices.filter { it in 0 until container.childCount }.sorted()
        val currentStickyViews = LinkedHashSet<View>(sortedSticky.size)
        for (pos in sortedSticky.indices) {
            val idx = sortedSticky[pos]
            val child = container.getChildAt(idx) ?: continue
            currentStickyViews.add(child)
            val nextChild = sortedSticky.getOrNull(pos + 1)?.let { container.getChildAt(it) }
            if (scrollAxis == ScrollAxis.Vertical) {
                val origin = containerOffsetY + child.top
                val rawPin = (scrollY - origin).toFloat().coerceAtLeast(0f)
                val pinned = if (nextChild != null) {
                    val nextOrigin = containerOffsetY + nextChild.top
                    rawPin.coerceAtMost((nextOrigin - origin - child.height).toFloat().coerceAtLeast(0f))
                } else {
                    rawPin
                }
                child.translationX = 0f
                child.translationY = pinned
                child.translationZ = if (pinned > 0f) 4f * hostDensity else 0f
            } else {
                val origin = containerOffsetX + child.left
                val rawPin = (scrollX - origin).toFloat().coerceAtLeast(0f)
                val pinned = if (nextChild != null) {
                    val nextOrigin = containerOffsetX + nextChild.left
                    rawPin.coerceAtMost((nextOrigin - origin - child.width).toFloat().coerceAtLeast(0f))
                } else {
                    rawPin
                }
                child.translationY = 0f
                child.translationX = pinned
                child.translationZ = if (pinned > 0f) 4f * hostDensity else 0f
            }
        }
        for (stale in activeStickyViews) {
            if (stale !in currentStickyViews) {
                stale.translationX = 0f
                stale.translationY = 0f
                stale.translationZ = 0f
            }
        }
        activeStickyViews.clear()
        activeStickyViews.addAll(currentStickyViews)
    }

    private fun obtainVelocityTracker(): VelocityTracker =
        velocityTracker ?: VelocityTracker.obtain().also { velocityTracker = it }

    private fun handleSecondaryPointerUp(event: MotionEvent) {
        val pointerIndex = event.actionIndex
        val pointerId = event.getPointerId(pointerIndex)
        if (pointerId == dragTracker.activePointerId) {
            val newIndex = if (pointerIndex == 0) 1 else 0
            if (newIndex < event.pointerCount) {
                dragTracker.beginPointer(
                    pointerId = event.getPointerId(newIndex),
                    screenX = motionEventScreenX(event, newIndex),
                    screenY = motionEventScreenY(event, newIndex),
                )
            } else {
                dragTracker.reset()
            }
        }
    }

    override fun onInterceptTouchEvent(ev: MotionEvent): Boolean {
        val action = ev.actionMasked
        if (action == MotionEvent.ACTION_MOVE && dragging) {
            return true
        }
        when (action) {
            MotionEvent.ACTION_DOWN -> {
                if (!scroller.isFinished) scroller.abortAnimation()
                glide.cancel()
                val tracker = obtainVelocityTracker()
                tracker.clear()
                addMotionEventInScreenCoords(tracker, ev)
                dragTracker.beginPointer(
                    pointerId = ev.getPointerId(0),
                    screenX = motionEventScreenX(ev, 0),
                    screenY = motionEventScreenY(ev, 0),
                )
                dragging = false
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                velocityTracker?.let { addMotionEventInScreenCoords(it, ev) }
                val idx = ev.actionIndex
                dragTracker.beginPointer(
                    pointerId = ev.getPointerId(idx),
                    screenX = motionEventScreenX(ev, idx),
                    screenY = motionEventScreenY(ev, idx),
                )
            }
            MotionEvent.ACTION_MOVE -> {
                velocityTracker?.let { addMotionEventInScreenCoords(it, ev) }
                val pointerIndex = ev.findPointerIndex(dragTracker.activePointerId)
                if (pointerIndex < 0) return false
                val sx = motionEventScreenX(ev, pointerIndex)
                val sy = motionEventScreenY(ev, pointerIndex)
                val dx = abs(sx - dragTracker.lastScreenX)
                val dy = abs(sy - dragTracker.lastScreenY)
                val shouldScroll = if (scrollAxis == ScrollAxis.Horizontal) {
                    dx > touchSlop && dx > dy && maxScrollX() > 0
                } else {
                    val pulled = sy - dragTracker.lastScreenY
                    dy > touchSlop && dy > dx && (
                        (canDragContent(pulled) || canDragBars(pulled)) &&
                            !hasScrollableChildAt(this, ev.getX(pointerIndex), ev.getY(pointerIndex), if (pulled > 0f) -1 else 1)
                        )
                }
                if (shouldScroll) {
                    dragging = true
                    dragTracker.resetAnchor(sx, sy)
                    parent?.requestDisallowInterceptTouchEvent(true)
                    return true
                }
            }
            MotionEvent.ACTION_POINTER_UP -> {
                velocityTracker?.let { addMotionEventInScreenCoords(it, ev) }
                handleSecondaryPointerUp(ev)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                dragging = false
                dragTracker.reset()
                recycleVelocityTracker()
            }
        }
        return dragging
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val action = event.actionMasked
        val tracker = obtainVelocityTracker()
        when (action) {
            MotionEvent.ACTION_DOWN -> {
                if (!scroller.isFinished) scroller.abortAnimation()
                glide.cancel()
                tracker.clear()
                addMotionEventInScreenCoords(tracker, event)
                dragTracker.beginPointer(
                    pointerId = event.getPointerId(0),
                    screenX = motionEventScreenX(event, 0),
                    screenY = motionEventScreenY(event, 0),
                )
                dragging = false
                return true
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                addMotionEventInScreenCoords(tracker, event)
                val idx = event.actionIndex
                dragTracker.beginPointer(
                    pointerId = event.getPointerId(idx),
                    screenX = motionEventScreenX(event, idx),
                    screenY = motionEventScreenY(event, idx),
                )
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                addMotionEventInScreenCoords(tracker, event)
                var pointerIndex = event.findPointerIndex(dragTracker.activePointerId)
                if (pointerIndex < 0) {
                    if (event.pointerCount <= 0) return true
                    pointerIndex = 0
                    dragTracker.beginPointer(
                        pointerId = event.getPointerId(0),
                        screenX = motionEventScreenX(event, 0),
                        screenY = motionEventScreenY(event, 0),
                    )
                    return true
                }
                val sx = motionEventScreenX(event, pointerIndex)
                val sy = motionEventScreenY(event, pointerIndex)
                if (!dragging) {
                    val dx = abs(sx - dragTracker.lastScreenX)
                    val dy = abs(sy - dragTracker.lastScreenY)
                    val shouldStart = if (scrollAxis == ScrollAxis.Horizontal) {
                        dx > touchSlop && dx > dy && maxScrollX() > 0
                    } else {
                        val pulled = sy - dragTracker.lastScreenY
                        dy > touchSlop && dy > dx && (canDragContent(pulled) || canDragBars(pulled))
                    }
                    if (!shouldStart) return true
                    dragging = true
                    dragTracker.resetAnchor(sx, sy)
                    parent?.requestDisallowInterceptTouchEvent(true)
                    return true
                }
                val (rawDx, rawDy) = dragTracker.rawDelta(sx, sy)
                val (dx, dy) = dragTracker.consumeIntDelta(rawDx, rawDy)
                if (scrollAxis == ScrollAxis.Vertical) moveBars(dy)
                if (scrollAxis == ScrollAxis.Vertical && onRefreshCallback != null && scrollY == 0 && foldedPx() == 0 && (rawDy < 0f || pullingToRefresh)) {
                    val thresholdPx = PULL_TO_REFRESH_THRESHOLD_DP * hostDensity
                    rawPullPx = (rawPullPx - rawDy * PULL_TO_REFRESH_DRAG_MULTIPLIER).coerceIn(0f, thresholdPx * 3f)
                    pullingToRefresh = rawPullPx > 0f
                    refreshTransitionAnimator?.cancel()
                    refreshTransitionAnimator = null
                    val fraction = computePullToRefreshFraction(rawPullPx, thresholdPx)
                    refreshDisplayFraction = fraction
                    refreshScale = (fraction / 0.35f).coerceIn(0f, 1f)
                    if (fraction >= 1f && !crossedRefreshThreshold) {
                        crossedRefreshThreshold = true
                        val haptic = if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.R) {
                            HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE
                        } else {
                            HapticFeedbackConstants.CLOCK_TICK
                        }
                        runCatching { performHapticFeedback(haptic) }
                    } else if (fraction < 0.92f) {
                        crossedRefreshThreshold = false
                    }
                    invalidate()
                    if (pullingToRefresh) return true
                }
                if (scrollAxis == ScrollAxis.Horizontal) {
                    scrollTo((scrollX + dx).coerceIn(0, maxScrollX()), 0)
                } else {
                    userScrollBy(dy)
                }
                onScrollPositionChanged(moving = true)
                return true
            }
            MotionEvent.ACTION_POINTER_UP -> {
                addMotionEventInScreenCoords(tracker, event)
                handleSecondaryPointerUp(event)
                return true
            }
            MotionEvent.ACTION_UP -> {
                addMotionEventInScreenCoords(tracker, event)
                if (pullingToRefresh) {
                    val thresholdPx = PULL_TO_REFRESH_THRESHOLD_DP * hostDensity
                    val fraction = computePullToRefreshFraction(rawPullPx, thresholdPx)
                    val trigger = fraction >= 1f && !isRefreshing
                    pullingToRefresh = false
                    rawPullPx = 0f
                    crossedRefreshThreshold = false
                    if (trigger) {
                        animateRefreshTransition(
                            fromFraction = fraction,
                            toFraction = 1f,
                            fromScale = refreshScale.coerceAtLeast(0.8f),
                            toScale = 1f,
                            spring = Material3MotionScheme.ExpressiveDefaultSpatial,
                            onEnd = null,
                        )
                        onRefreshCallback?.invoke()
                    } else if (!isRefreshing) {
                        animateRefreshTransition(
                            fromFraction = fraction,
                            toFraction = 0f,
                            fromScale = refreshScale,
                            toScale = 0f,
                            spring = Material3MotionScheme.ExpressiveDefaultSpatial,
                            onEnd = null,
                        )
                    }
                    recycleVelocityTracker()
                    dragTracker.reset()
                    dragging = false
                    endUserScroll()
                    invalidate()
                    return true
                }
                if (dragging) {
                    tracker.computeCurrentVelocity(1000, maxFlingVelocity.toFloat())
                    val pid = dragTracker.activePointerId
                    val xVel = if (pid != MotionEvent.INVALID_POINTER_ID) tracker.getXVelocity(pid) else tracker.xVelocity
                    val yVel = if (pid != MotionEvent.INVALID_POINTER_ID) tracker.getYVelocity(pid) else tracker.yVelocity
                    val vx = if (scrollAxis == ScrollAxis.Horizontal) (-xVel).roundToInt() else 0
                    val vy = if (scrollAxis == ScrollAxis.Vertical) (-yVel).roundToInt() else 0
                    if (abs(vx) >= minFlingVelocity || abs(vy) >= minFlingVelocity) {
                        if (vy != 0 && (header != null || barFollowsDrags())) {
                            sharedFlingAt = 0
                            scroller.fling(0, 0, 0, vy, 0, 0, -MAX_FLING_PX, MAX_FLING_PX)
                        } else {
                            sharedFlingAt = null
                            scroller.fling(scrollX, scrollY, vx, vy, 0, maxScrollX(), 0, maxScrollY())
                        }
                        postInvalidateOnAnimation()
                    } else {
                        endUserScroll()
                    }
                } else {
                    endUserScroll()
                }
                recycleVelocityTracker()
                dragTracker.reset()
                dragging = false
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                pullingToRefresh = false
                rawPullPx = 0f
                crossedRefreshThreshold = false
                if (!isRefreshing) {
                    refreshDisplayFraction = 0f
                    refreshScale = 0f
                }
                recycleVelocityTracker()
                dragTracker.reset()
                dragging = false
                endUserScroll()
                invalidate()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    override fun computeScroll() {
        if (scroller.computeScrollOffset()) {
            val from = sharedFlingAt
            if (from == null) {
                scrollTo(scroller.currX, scroller.currY)
            } else {
                val dy = scroller.currY - from
                sharedFlingAt = scroller.currY
                val barMoved = moveBars(dy)
                // Neither the header, the content nor a bar can go on.
                if (dy != 0 && userScrollBy(dy) == 0 && !barMoved) scroller.abortAnimation()
            }
            if (scroller.isFinished) endUserScroll() else onScrollPositionChanged(moving = true)
            postInvalidateOnAnimation()
        }
    }

    private fun foldedPx(): Int = header?.foldedPx ?: 0

    /** [pulled] is how far the finger moved down. */
    private fun canDragContent(pulled: Float): Boolean =
        maxScrollY() > 0 || (onRefreshCallback != null && scrollY == 0 && pulled > touchSlop)

    /** Whether a drag matters although the content fits. */
    private fun canDragBars(pulled: Float): Boolean = header?.canFoldBy(-pulled) == true || barFollowsDrags()

    private fun barFollowsDrags(): Boolean {
        forEachScrollObserver(this) { if (it.followsDrags) return true }
        return false
    }

    /**
     * Before the content takes its part, so a bar can come back where the content can't move.
     * Returns whether one moved.
     */
    private fun moveBars(dy: Int): Boolean {
        var moved = false
        if (dy != 0) forEachScrollObserver(this) { if (it.onUserScrolled(dy)) moved = true }
        return moved
    }

    private fun endUserScroll() {
        onScrollPositionChanged(moving = false)
        if (scrollAxis == ScrollAxis.Vertical) forEachScrollObserver(this) { it.onUserScrollEnded() }
    }

    /** Shares a drag or fling between the header and the content. Returns how far both moved. */
    private fun userScrollBy(dy: Int): Int {
        val first = header?.foldBy(dy, contentAtTop = false) ?: 0
        val from = scrollY
        scrollTo(0, (from + dy - first).coerceIn(0, maxScrollY()))
        val moved = first + scrollY - from
        return moved + (header?.foldBy(dy - moved, contentAtTop = scrollY == 0) ?: 0)
    }

    protected open fun onScrollPositionChanged(moving: Boolean) {
        flushDeferredTextViewsIfNeeded()
    }

    private fun recycleVelocityTracker() {
        velocityTracker?.recycle()
        velocityTracker = null
    }

    override fun onDraw(canvas: Canvas) {
        val theme = themeScope
        if (theme != null && sharedProps.background != null && width > 0 && height > 0) {
            val save = canvas.save()
            canvas.translate(scrollX.toFloat(), scrollY.toFloat())
            BoxDecorationPainter.shared.drawBackground(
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
        val save = canvas.save()
        val sx = scrollX.toFloat()
        val sy = scrollY.toFloat()
        val wf = w.toFloat()
        val hf = h.toFloat()
        if (sharedProps.radius > 0.0 || hasPerCornerRadius(sharedProps) || sharedProps.shape != ShapeKind.Rect) {
            canvas.translate(sx, sy)
            BoxDecorationPainter.shared.applyClip(canvas, wf, hf, sharedProps, hostDensity)
            canvas.translate(-sx, -sy)
        } else {
            canvas.clipRect(sx, sy, sx + wf, sy + hf)
        }
        super.dispatchDraw(canvas)
        if ((isRefreshing || refreshDisplayFraction > 0.01f || refreshScale > 0.01f) && scrollAxis == ScrollAxis.Vertical) {
            drawRefreshIndicator(canvas, sx, sy, wf)
        }
        canvas.restoreToCount(save)
        val theme = themeScope
        if (theme != null && sharedProps.borderWidth > 0.0) {
            val borderSave = canvas.save()
            canvas.translate(sx, sy)
            BoxDecorationPainter.shared.drawBorder(canvas, wf, hf, sharedProps, theme, hostDensity)
            canvas.restoreToCount(borderSave)
        }
    }

    private fun drawRefreshIndicator(canvas: Canvas, sx: Float, sy: Float, viewportW: Float) {
        val theme = themeScope ?: return
        val tokens = Material3ColorTokens.resolve(theme)
        val scale = refreshScale.coerceIn(0f, 1.15f)
        if (scale <= 0.01f) return

        val thresholdPx = PULL_TO_REFRESH_THRESHOLD_DP * hostDensity
        val containerDiameter = PULL_TO_REFRESH_CONTAINER_DP * hostDensity * scale
        val radius = containerDiameter * 0.5f
        val fraction = if (isRefreshing && !pullingToRefresh && refreshTransitionAnimator == null) {
            1f
        } else {
            refreshDisplayFraction
        }
        val cx = sx + viewportW * 0.5f
        val cy = computePullToRefreshIndicatorCenterY(
            scrollTopPx = sy,
            distanceFraction = fraction,
            thresholdPx = thresholdPx,
            containerRadiusPx = PULL_TO_REFRESH_CONTAINER_DP * hostDensity * 0.5f,
        )

        // Elevated 48dp circular `primaryContainer` badge (M3E PullToRefreshDefaults.LoadingIndicator).
        val effectiveDark = theme.isEffectiveDark()
        refreshContainerPaint.color = tokens.primaryContainer
        refreshContainerPaint.setShadowLayer(
            6f * hostDensity * scale,
            0f,
            2.5f * hostDensity * scale,
            argbWithAlpha(0xFF000000.toInt(), if (effectiveDark) 0.44f else 0.22f),
        )
        canvas.drawCircle(cx, cy, radius, refreshContainerPaint)
        refreshContainerPaint.clearShadowLayer()

        val activeDiameter = containerDiameter * Material3ExpressiveShapes.ACTIVE_INDICATOR_SCALE
        val seqSize = Material3ExpressiveShapes.IndeterminateSequence.size
        val fromIndex: Int
        val morphProgress: Float
        val rotationDeg: Float
        if (isRefreshing || refreshMorphAnimator != null) {
            fromIndex = refreshMorphStep
            morphProgress = refreshMorphProgress
            rotationDeg = refreshMorphProgress * 90f + refreshMorphRotationDeg + refreshGlobalRotationDeg
        } else {
            // Pull distance drives both polygon morph and smooth rotation before release.
            val pullMorph = fraction.coerceIn(0f, 1.5f)
            val stepIdx = pullMorph.toInt().coerceIn(0, seqSize - 1)
            fromIndex = stepIdx
            morphProgress = (pullMorph - stepIdx).coerceIn(0f, 1f)
            rotationDeg = fraction * 180f
        }
        Material3ExpressiveShapes.buildMorphedPath(
            fromIndex = fromIndex,
            progress = morphProgress,
            centerX = cx,
            centerY = cy,
            diameter = activeDiameter,
            rotationDeg = rotationDeg,
            outPath = refreshShapePath,
        )
        refreshShapePaint.color = tokens.onPrimaryContainer
        canvas.drawPath(refreshShapePath, refreshShapePaint)
    }
}

internal const val PULL_TO_REFRESH_THRESHOLD_DP: Float = 80f
internal const val PULL_TO_REFRESH_CONTAINER_DP: Float = 48f
internal const val PULL_TO_REFRESH_DRAG_MULTIPLIER: Float = 0.5f

/**
 * Maps raw post-multiplier pull pixels to Compose M3E `PullToRefreshState.distanceFraction`:
 * linear `0..1` up to [thresholdPx], then smooth quadratic overshoot tension beyond `1`.
 */
internal fun computePullToRefreshFraction(rawPullPx: Float, thresholdPx: Float): Float {
    if (thresholdPx <= 0f || rawPullPx <= 0f) return 0f
    val rawFraction = rawPullPx / thresholdPx
    if (rawFraction <= 1f) return rawFraction
    val tensionPercent = (rawFraction - 1f).coerceIn(0f, 2f)
    val extra = tensionPercent - (tensionPercent * tensionPercent) / 4f
    return 1f + extra * 0.5f
}

/** Computes the vertical center of the 48dp pull-to-refresh container relative to [scrollTopPx]. */
internal fun computePullToRefreshIndicatorCenterY(
    scrollTopPx: Float,
    distanceFraction: Float,
    thresholdPx: Float,
    containerRadiusPx: Float,
): Float = scrollTopPx + distanceFraction.coerceAtLeast(0f) * thresholdPx - containerRadiusPx

internal enum class ScrollCommandKind { X, Y, Index }

internal data class ParsedScrollCommand(
    val kind: ScrollCommandKind,
    val value: Double,
    val animated: Boolean,
)

/** Parses a programmatic scroll command emitted by `ui.scroller()` (e.g. `"y:0:1"`, `"index:5:0"`). */
internal fun parseScrollCommand(raw: String): ParsedScrollCommand? {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return null
    val parts = trimmed.split(':')
    if (parts.size < 2) return null
    val kind = when (parts[0].lowercase()) {
        "x" -> ScrollCommandKind.X
        "y" -> ScrollCommandKind.Y
        "index" -> ScrollCommandKind.Index
        else -> return null
    }
    val value = parts[1].toDoubleOrNull()?.takeIf { it.isFinite() && it >= 0.0 } ?: return null
    val animated = parts.getOrNull(2)?.let { it != "0" && !it.equals("false", ignoreCase = true) } ?: true
    return ParsedScrollCommand(kind, value, animated)
}

internal fun parseStickyIndices(raw: String): Set<Int> {
    if (raw.isBlank()) return emptySet()
    val out = LinkedHashSet<Int>()
    for (token in raw.split('|', ',')) {
        val idx = token.trim().toIntOrNull()
        if (idx != null && idx >= 0) out.add(idx)
    }
    return out
}

internal fun computeSnappedPage(
    scrollPosPx: Int,
    pageStridePx: Int,
    velocityPxPerSec: Float,
    minFlingVelocity: Int,
    currentPage: Int,
    pageCount: Int,
): Int {
    if (pageCount <= 1 || pageStridePx <= 0) return 0
    val raw = when {
        velocityPxPerSec >= minFlingVelocity -> currentPage + 1
        velocityPxPerSec <= -minFlingVelocity -> currentPage - 1
        else -> (scrollPosPx.toFloat() / pageStridePx.toFloat()).roundToInt()
    }
    return raw.coerceIn(0, pageCount - 1)
}

internal fun scrollViewportClipRect(scrollX: Int, scrollY: Int, width: Int, height: Int): dev.perigee.api.PxRect =
    dev.perigee.api.PxRect(scrollX, scrollY, width.coerceAtLeast(0), height.coerceAtLeast(0))

/** More than any fling covers. */
private const val MAX_FLING_PX = 1_000_000

/** How far a header with [range] pixels to fold goes for a drag of [dy], where positive folds it. */
internal fun foldStep(folded: Int, range: Int, dy: Int, returns: FoldingHeaderReturns, contentAtTop: Boolean): Int {
    if (dy < 0 && returns == FoldingHeaderReturns.Top && !contentAtTop) return 0
    return (folded + dy).coerceIn(0, range.coerceAtLeast(0)) - folded
}

/**
 * Holds a header and the content below it, which is as high as this view. Folding only moves both
 * up, so the content never changes its size or its scroll range.
 */
class PerigeeFoldingHeaderView(context: Context) : PerigeeCanvasGroup(context), ViewScrollObserver {
    private var props: FoldingHeaderProps = FoldingHeaderCodec.initial
    private val fold = ViewSpringAnimation(0f, 0.5f) { scrollTo(0, it.roundToInt().coerceIn(0, rangePx())) }

    internal val foldedPx: Int get() = scrollY

    /** The content starts where the header ends. */
    private fun rangePx(): Int = getChildAt(1)?.top?.coerceAtLeast(0) ?: 0

    fun bindHeader(node: ViewNodeScope<FoldingHeaderProps>) {
        props = node.props
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))
    }

    internal fun canFoldBy(dy: Float): Boolean = if (dy > 0f) foldedPx < rangePx() else dy < 0f && foldedPx > 0

    internal fun foldBy(dy: Int, contentAtTop: Boolean): Int {
        if (dy == 0) return 0
        fold.cancel()
        val step = foldStep(foldedPx, rangePx(), dy, props.returns, contentAtTop)
        if (step != 0) scrollTo(0, foldedPx + step)
        return step
    }

    /** The scroll asks [canFoldBy] and [foldBy] instead. */
    override val followsDrags: Boolean get() = false

    override fun onUserScrolled(dy: Int): Boolean = false

    override fun onUserScrollEnded() {
        val range = rangePx()
        if (!props.snap || foldedPx == 0 || foldedPx == range) return
        fold.snapQuietly(foldedPx.toFloat())
        val spec = (themeScope?.motion ?: ViewMotionScheme.Default).fastSpatial
        fold.animateTo(if (foldedPx * 2 < range) 0f else range.toFloat(), spec)
    }

    override fun canScrollVertically(direction: Int): Boolean = canFoldBy(direction.toFloat())

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        super.onLayout(changed, l, t, r, b)
        // The header may have become smaller.
        if (foldedPx > rangePx()) scrollTo(0, rangePx())
    }

    override fun onDetachedFromWindow() {
        fold.finish()
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val save = canvas.save()
        canvas.translate(0f, scrollY.toFloat())
        super.onDraw(canvas)
        canvas.restoreToCount(save)
    }

    override fun dispatchDraw(canvas: Canvas) {
        val save = canvas.save()
        canvas.clipRect(0, scrollY, width, scrollY + height)
        super.dispatchDraw(canvas)
        canvas.restoreToCount(save)
    }
}

internal object ViewFoldingHeaderBinding : ViewComponentBinding<FoldingHeaderProps> {
    override val codec = FoldingHeaderCodec
    override val id = ViewBuiltinsPlugin.FOLDING_HEADER
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("scroll")

    override fun createView(context: Context): View = PerigeeFoldingHeaderView(context)

    override fun updateView(view: View, node: ViewNodeScope<FoldingHeaderProps>) {
        (view as PerigeeFoldingHeaderView).bindHeader(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<FoldingHeaderProps>) {
        (view as PerigeeFoldingHeaderView).refreshSharedPalette()
    }
}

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

/** Content container for [PerigeePagerView] placing each direct child at its snapped page slot. */
class PerigeePagerContentGroup(context: Context) : PerigeeCanvasGroup(context) {
    internal var pagerAxis: PagerAxis = PagerAxis.Horizontal
    internal var pageWidthPx: Int = 0
    internal var pageHeightPx: Int = 0
    internal var pageSpacingPx: Int = 0

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val h = MeasureSpec.getSize(heightMeasureSpec)
        setMeasuredDimension(w, h)
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val cw = if (lp.rect.width > 0) lp.rect.width else pageWidthPx.coerceAtLeast(0)
            val ch = if (lp.rect.height > 0) lp.rect.height else pageHeightPx.coerceAtLeast(0)
            if (shouldMeasureChild(
                    needsNativeMeasure = lp.needsNativeMeasure,
                    layoutRequested = child.isLayoutRequested,
                    measuredWidth = child.measuredWidth,
                    measuredHeight = child.measuredHeight,
                    targetWidth = cw,
                    targetHeight = ch,
                )
            ) {
                child.measure(
                    MeasureSpec.makeMeasureSpec(cw, MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(ch, MeasureSpec.EXACTLY),
                )
            }
        }
    }

    override fun layoutManagedChildren(parentWidth: Int) {
        val strideX = (pageWidthPx + pageSpacingPx).coerceAtLeast(1)
        val strideY = (pageHeightPx + pageSpacingPx).coerceAtLeast(1)
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val cw = if (lp.rect.width > 0) lp.rect.width else pageWidthPx.coerceAtLeast(0)
            val ch = if (lp.rect.height > 0) lp.rect.height else pageHeightPx.coerceAtLeast(0)
            val left = if (pagerAxis == PagerAxis.Horizontal) i * strideX else lp.rect.x
            val top = if (pagerAxis == PagerAxis.Vertical) i * strideY else lp.rect.y
            child.layout(left, top, left + cw, top + ch)
        }
    }
}

/** Pure Android View paged swipe container snapping between sibling pages. */
class PerigeePagerView(
    context: Context,
    val contentGroup: PerigeePagerContentGroup = PerigeePagerContentGroup(context),
) : ViewGroup(context) {
    private var props: PagerProps = PagerCodec.initial
    private var sharedProps: SharedProps = SharedProps()
    private var themeScope: ViewTheme? = null
    private var hostDensity: Float = 1f
    private val decoration = BoxDecorationPainter()

    private val scroller = OverScroller(context)
    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop
    private val minFlingVelocity = ViewConfiguration.get(context).scaledMinimumFlingVelocity
    private val maxFlingVelocity = ViewConfiguration.get(context).scaledMaximumFlingVelocity
    private var velocityTracker: VelocityTracker? = null
    private val dragTracker = ViewScrollDragTracker()
    private var dragging: Boolean = false
    private var scrubbing = false
    private var activePage: Int = 0
    private var requestedPage: Int = 0
    private var pendingPageSync: Boolean = false
    private var hasLaidOut: Boolean = false
    private var onPageCallback: ((Int) -> Unit)? = null
    private var onProgressCallback: ((Double) -> Unit)? = null

    private fun pagePosition(): Float {
        val offset = if (props.axis == PagerAxis.Horizontal) scrollX else scrollY
        return if (hasLaidOut) offset.toFloat() / pageStridePx() else activePage.toFloat()
    }

    private fun publishPosition() = ViewPagerLinks.publish(this, props.pagerId, pagePosition())

    override fun onScrollChanged(l: Int, t: Int, oldl: Int, oldt: Int) {
        super.onScrollChanged(l, t, oldl, oldt)
        publishPosition()
        onProgressCallback?.invoke(pagePosition().toDouble())
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        publishPosition()
    }

    override fun onDetachedFromWindow() {
        scrubbing = false
        velocityTracker?.recycle()
        velocityTracker = null
        dragTracker.reset()
        dragging = false
        ViewPagerLinks.forget(this)
        super.onDetachedFromWindow()
    }

    init {
        setWillNotDraw(false)
        clipChildren = true
        addView(contentGroup, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
    }

    fun bindPager(node: ViewNodeScope<PagerProps>) {
        val next = node.props
        val layoutChanged = next.axis != props.axis || next.pageSpacing != props.pageSpacing
        val pageChanged = next.page != props.page
        props = next
        sharedProps = node.shared
        themeScope = node.theme
        hostDensity = node.density
        onPageCallback = if (node.emitter.handles(PagerCodec.ON_PAGE)) {
            { page -> node.emit(PagerCodec.onPage(page)) }
        } else {
            null
        }
        onProgressCallback = if (node.emitter.handles(PagerCodec.ON_SCROLL_PROGRESS)) {
            { position -> node.emit(PagerCodec.onScrollProgress(position)) }
        } else {
            null
        }
        val targetAlpha = sharedProps.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha
        applyViewAccessibility(this, resolveAccessibilityMetadata(sharedProps, density = node.density))
        val nextRequested = next.page.coerceAtLeast(0)
        requestedPage = nextRequested
        if (layoutChanged) {
            requestLayout()
        }
        val count = contentGroup.childCount
        if ((pageChanged || !hasLaidOut || nextRequested != activePage) && !dragging && !scrubbing) {
            if (count > nextRequested && hasLaidOut) {
                pendingPageSync = false
                activePage = nextRequested
                snapToPage(nextRequested, animate = pageChanged, notify = false)
            } else {
                // Children for this turn may be added in `syncChildNodes` right after `bindPager`;
                // defer clamping until `onLayout` sees the final `contentGroup.childCount`.
                pendingPageSync = true
                activePage = if (count > 0) nextRequested.coerceIn(0, count - 1) else nextRequested
                requestLayout()
            }
        }
        publishPosition()
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    private fun pageSpacingPx(): Int = (props.pageSpacing.coerceAtLeast(0.0) * hostDensity).roundToInt()

    private fun pageStridePx(): Int = when (props.axis) {
        PagerAxis.Horizontal -> (width + pageSpacingPx()).coerceAtLeast(1)
        PagerAxis.Vertical -> (height + pageSpacingPx()).coerceAtLeast(1)
    }

    override fun canScrollVertically(direction: Int): Boolean {
        if (props.axis != PagerAxis.Vertical || !props.userScrollEnabled) return false
        return if (direction < 0) scrollY > 0 else scrollY < maxScrollOffsetPx()
    }

    private fun maxScrollOffsetPx(): Int {
        val count = contentGroup.childCount
        if (count <= 1) return 0
        return (count - 1) * pageStridePx()
    }

    internal fun scrubToFractionalPage(slot: Float) {
        val count = contentGroup.childCount
        if (count <= 1) return
        if (!scroller.isFinished) scroller.abortAnimation()
        scrubbing = true
        val clamped = slot.coerceIn(0f, (count - 1).toFloat())
        val offset = (clamped * pageStridePx()).roundToInt().coerceIn(0, maxScrollOffsetPx())
        if (props.axis == PagerAxis.Horizontal) scrollTo(offset, 0) else scrollTo(0, offset)
    }

    internal fun finishScrub(target: Int?) {
        scrubbing = false
        snapToPage(target ?: activePage, animate = true, notify = target != null)
    }

    private fun snapToPage(target: Int, animate: Boolean, notify: Boolean) {
        val count = contentGroup.childCount
        val clamped = if (count > 0) target.coerceIn(0, count - 1) else 0
        val changed = clamped != activePage
        pendingPageSync = false
        requestedPage = clamped
        activePage = clamped
        val offset = clamped * pageStridePx()
        val tx = if (props.axis == PagerAxis.Horizontal) offset else 0
        val ty = if (props.axis == PagerAxis.Vertical) offset else 0
        if (!scroller.isFinished) scroller.abortAnimation()
        if (animate && isAttachedToWindow && canRunViewAnimators()) {
            scroller.startScroll(scrollX, scrollY, tx - scrollX, ty - scrollY, 260)
            postInvalidateOnAnimation()
        } else {
            scrollTo(tx, ty)
        }
        if (notify && changed) {
            onPageCallback?.invoke(clamped)
        }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val h = MeasureSpec.getSize(heightMeasureSpec)
        setMeasuredDimension(w, h)
        val spacing = pageSpacingPx()
        val count = contentGroup.childCount.coerceAtLeast(1)
        contentGroup.pagerAxis = props.axis
        contentGroup.pageWidthPx = w
        contentGroup.pageHeightPx = h
        contentGroup.pageSpacingPx = spacing
        val cw = if (props.axis == PagerAxis.Horizontal) (count * w + (count - 1) * spacing).coerceAtLeast(w) else w
        val ch = if (props.axis == PagerAxis.Vertical) (count * h + (count - 1) * spacing).coerceAtLeast(h) else h
        contentGroup.measure(
            MeasureSpec.makeMeasureSpec(cw, MeasureSpec.EXACTLY),
            MeasureSpec.makeMeasureSpec(ch, MeasureSpec.EXACTLY),
        )
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val w = (r - l).coerceAtLeast(0)
        val h = (b - t).coerceAtLeast(0)
        val spacing = pageSpacingPx()
        val count = contentGroup.childCount.coerceAtLeast(1)
        contentGroup.pagerAxis = props.axis
        contentGroup.pageWidthPx = w
        contentGroup.pageHeightPx = h
        contentGroup.pageSpacingPx = spacing
        val cw = if (props.axis == PagerAxis.Horizontal) (count * w + (count - 1) * spacing).coerceAtLeast(w) else w
        val ch = if (props.axis == PagerAxis.Vertical) (count * h + (count - 1) * spacing).coerceAtLeast(h) else h
        contentGroup.layout(0, 0, cw, ch)
        hasLaidOut = w > 0 && h > 0
        if (!dragging && !scrubbing) {
            val childCount = contentGroup.childCount
            if (pendingPageSync) {
                pendingPageSync = false
                if (!scroller.isFinished) scroller.abortAnimation()
                val clamped = if (childCount > 0) requestedPage.coerceIn(0, childCount - 1) else 0
                activePage = clamped
                val offset = clamped * pageStridePx()
                val tx = if (props.axis == PagerAxis.Horizontal) offset else 0
                val ty = if (props.axis == PagerAxis.Vertical) offset else 0
                if (scrollX != tx || scrollY != ty) {
                    scrollTo(tx, ty)
                }
            } else if (scroller.isFinished) {
                val clamped = if (childCount > 0) activePage.coerceIn(0, childCount - 1) else 0
                activePage = clamped
                val offset = clamped * pageStridePx()
                val tx = if (props.axis == PagerAxis.Horizontal) offset else 0
                val ty = if (props.axis == PagerAxis.Vertical) offset else 0
                if (scrollX != tx || scrollY != ty) {
                    scrollTo(tx, ty)
                }
            }
        }
        publishPosition()
    }

    private fun obtainVelocityTracker(): VelocityTracker =
        velocityTracker ?: VelocityTracker.obtain().also { velocityTracker = it }

    private fun handleSecondaryPointerUp(event: MotionEvent) {
        val pointerIndex = event.actionIndex
        val pointerId = event.getPointerId(pointerIndex)
        if (pointerId == dragTracker.activePointerId) {
            val newIndex = if (pointerIndex == 0) 1 else 0
            if (newIndex < event.pointerCount) {
                dragTracker.beginPointer(
                    pointerId = event.getPointerId(newIndex),
                    screenX = motionEventScreenX(event, newIndex),
                    screenY = motionEventScreenY(event, newIndex),
                )
            } else {
                dragTracker.reset()
            }
        }
    }

    override fun onInterceptTouchEvent(ev: MotionEvent): Boolean {
        if (!props.userScrollEnabled || contentGroup.childCount <= 1) return false
        val action = ev.actionMasked
        if (action == MotionEvent.ACTION_MOVE && dragging) {
            return true
        }
        when (action) {
            MotionEvent.ACTION_DOWN -> {
                if (!scroller.isFinished) scroller.abortAnimation()
                val tracker = obtainVelocityTracker()
                tracker.clear()
                addMotionEventInScreenCoords(tracker, ev)
                dragTracker.beginPointer(
                    pointerId = ev.getPointerId(0),
                    screenX = motionEventScreenX(ev, 0),
                    screenY = motionEventScreenY(ev, 0),
                )
                dragging = false
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                velocityTracker?.let { addMotionEventInScreenCoords(it, ev) }
                val idx = ev.actionIndex
                dragTracker.beginPointer(
                    pointerId = ev.getPointerId(idx),
                    screenX = motionEventScreenX(ev, idx),
                    screenY = motionEventScreenY(ev, idx),
                )
            }
            MotionEvent.ACTION_MOVE -> {
                velocityTracker?.let { addMotionEventInScreenCoords(it, ev) }
                val pointerIndex = ev.findPointerIndex(dragTracker.activePointerId)
                if (pointerIndex < 0) return false
                val sx = motionEventScreenX(ev, pointerIndex)
                val sy = motionEventScreenY(ev, pointerIndex)
                val dx = abs(sx - dragTracker.lastScreenX)
                val dy = abs(sy - dragTracker.lastScreenY)
                val shouldIntercept = if (props.axis == PagerAxis.Horizontal) {
                    dx > touchSlop && dx > dy
                } else {
                    dy > touchSlop && dy > dx
                }
                if (shouldIntercept) {
                    dragging = true
                    dragTracker.resetAnchor(sx, sy)
                    parent?.requestDisallowInterceptTouchEvent(true)
                    return true
                }
            }
            MotionEvent.ACTION_POINTER_UP -> {
                velocityTracker?.let { addMotionEventInScreenCoords(it, ev) }
                handleSecondaryPointerUp(ev)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                dragging = false
                dragTracker.reset()
                velocityTracker?.recycle()
                velocityTracker = null
            }
        }
        return dragging
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.userScrollEnabled || contentGroup.childCount <= 1) return false
        val action = event.actionMasked
        val tracker = obtainVelocityTracker()
        when (action) {
            MotionEvent.ACTION_DOWN -> {
                if (!scroller.isFinished) scroller.abortAnimation()
                tracker.clear()
                addMotionEventInScreenCoords(tracker, event)
                dragTracker.beginPointer(
                    pointerId = event.getPointerId(0),
                    screenX = motionEventScreenX(event, 0),
                    screenY = motionEventScreenY(event, 0),
                )
                dragging = false
                return true
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                addMotionEventInScreenCoords(tracker, event)
                val idx = event.actionIndex
                dragTracker.beginPointer(
                    pointerId = event.getPointerId(idx),
                    screenX = motionEventScreenX(event, idx),
                    screenY = motionEventScreenY(event, idx),
                )
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                addMotionEventInScreenCoords(tracker, event)
                var pointerIndex = event.findPointerIndex(dragTracker.activePointerId)
                if (pointerIndex < 0) {
                    if (event.pointerCount <= 0) return true
                    pointerIndex = 0
                    dragTracker.beginPointer(
                        pointerId = event.getPointerId(0),
                        screenX = motionEventScreenX(event, 0),
                        screenY = motionEventScreenY(event, 0),
                    )
                    return true
                }
                val sx = motionEventScreenX(event, pointerIndex)
                val sy = motionEventScreenY(event, pointerIndex)
                if (!dragging) {
                    val dx = abs(sx - dragTracker.lastScreenX)
                    val dy = abs(sy - dragTracker.lastScreenY)
                    val shouldStart = if (props.axis == PagerAxis.Horizontal) {
                        dx > touchSlop && dx > dy
                    } else {
                        dy > touchSlop && dy > dx
                    }
                    if (!shouldStart) return true
                    dragging = true
                    dragTracker.resetAnchor(sx, sy)
                    parent?.requestDisallowInterceptTouchEvent(true)
                    return true
                }
                val (rawDx, rawDy) = dragTracker.rawDelta(sx, sy)
                val (dx, dy) = dragTracker.consumeIntDelta(rawDx, rawDy)
                val maxOff = maxScrollOffsetPx()
                val nx = if (props.axis == PagerAxis.Horizontal) (scrollX + dx).coerceIn(0, maxOff) else 0
                val ny = if (props.axis == PagerAxis.Vertical) (scrollY + dy).coerceIn(0, maxOff) else 0
                scrollTo(nx, ny)
                return true
            }
            MotionEvent.ACTION_POINTER_UP -> {
                addMotionEventInScreenCoords(tracker, event)
                handleSecondaryPointerUp(event)
                return true
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                addMotionEventInScreenCoords(tracker, event)
                val wasDragging = dragging
                val pid = dragTracker.activePointerId
                tracker.computeCurrentVelocity(1000, maxFlingVelocity.toFloat())
                val pos = if (props.axis == PagerAxis.Horizontal) scrollX else scrollY
                val vel = if (props.axis == PagerAxis.Horizontal) {
                    -(if (pid != MotionEvent.INVALID_POINTER_ID) tracker.getXVelocity(pid) else tracker.xVelocity)
                } else {
                    -(if (pid != MotionEvent.INVALID_POINTER_ID) tracker.getYVelocity(pid) else tracker.yVelocity)
                }
                velocityTracker?.recycle()
                velocityTracker = null
                dragTracker.reset()
                dragging = false
                if (wasDragging) {
                    val target = computeSnappedPage(
                        scrollPosPx = pos,
                        pageStridePx = pageStridePx(),
                        velocityPxPerSec = vel,
                        minFlingVelocity = minFlingVelocity,
                        currentPage = activePage,
                        pageCount = contentGroup.childCount,
                    )
                    snapToPage(target, animate = true, notify = true)
                }
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    override fun computeScroll() {
        if (scroller.computeScrollOffset()) {
            scrollTo(scroller.currX, scroller.currY)
            postInvalidateOnAnimation()
        }
    }

    override fun onDraw(canvas: Canvas) {
        val theme = themeScope
        if (theme != null && sharedProps.background != null && width > 0 && height > 0) {
            val save = canvas.save()
            canvas.translate(scrollX.toFloat(), scrollY.toFloat())
            decoration.drawBackground(canvas, width.toFloat(), height.toFloat(), sharedProps, theme, hostDensity)
            canvas.restoreToCount(save)
        }
        super.onDraw(canvas)
    }

    override fun dispatchDraw(canvas: Canvas) {
        val w = width
        val h = height
        if (w <= 0 || h <= 0) return
        val sx = scrollX.toFloat()
        val sy = scrollY.toFloat()
        val save = canvas.save()
        if (sharedProps.radius > 0.0 || hasPerCornerRadius(sharedProps) || sharedProps.shape != ShapeKind.Rect) {
            canvas.translate(sx, sy)
            decoration.applyClip(canvas, w.toFloat(), h.toFloat(), sharedProps, hostDensity)
            canvas.translate(-sx, -sy)
        } else {
            canvas.clipRect(sx, sy, sx + w.toFloat(), sy + h.toFloat())
        }
        super.dispatchDraw(canvas)
        canvas.restoreToCount(save)
        val theme = themeScope
        if (theme != null && sharedProps.borderWidth > 0.0) {
            val borderSave = canvas.save()
            canvas.translate(sx, sy)
            decoration.drawBorder(canvas, w.toFloat(), h.toFloat(), sharedProps, theme, hostDensity)
            canvas.restoreToCount(borderSave)
        }
    }
}

internal object ViewPagerBinding : ViewComponentBinding<PagerProps> {
    override val codec = PagerCodec
    override val id = ViewBuiltinsPlugin.PAGER
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("pager")

    override fun createView(context: Context): View = PerigeePagerView(context)

    override fun updateView(view: View, node: ViewNodeScope<PagerProps>) {
        (view as PerigeePagerView).bindPager(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<PagerProps>) {
        (view as PerigeePagerView).refreshPalette(node.theme)
    }

    override fun childContainer(view: View): PerigeeCanvasGroup = (view as PerigeePagerView).contentGroup
}

/** The same frame with room for a leading icon and its gap, in dp, before the label. */
internal fun ControlMetrics.withLeadingIcon(extraDp: Float): ControlMetrics =
    copy(inset = inset.copy(start = inset.start + extraDp))
