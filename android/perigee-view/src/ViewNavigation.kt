package dev.perigee.view

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.text.TextPaint
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.builtins.generated.ScreenCodec
import dev.perigee.builtins.generated.ScreenProps
import dev.perigee.builtins.generated.SheetCodec
import dev.perigee.builtins.generated.SheetDetent
import dev.perigee.builtins.generated.SheetProps
import dev.perigee.builtins.generated.StackCodec
import dev.perigee.builtins.generated.StackOnTransitionPhase
import dev.perigee.builtins.generated.StackProps
import dev.perigee.builtins.generated.TabsCodec
import dev.perigee.builtins.generated.TabsProps
import java.util.Collections
import java.util.WeakHashMap

// --- Stack ---

/** Outcome of handling a back gesture on a [ViewStackBinding] node. */
sealed interface ViewBackOutcome {
    data object Blocked : ViewBackOutcome
    data class Committed(val token: Int) : ViewBackOutcome
}

/**
 * Deterministic back and predictive-back transition coordinator for `@perigee/stack`.
 * Emits `onBackBlocked` when dismissal is disallowed, or balanced `begin` -> `commit`/`cancel`
 * transition tokens when allowed.
 */
class ViewStackBackController {
    private var nextToken: Int = 1
    var activeToken: Int? = null
        private set
    private var activeEmitter: ViewEmitter? = null
    private var activeRouteKey: Pair<Long?, String?>? = null

    fun advancePast(token: Int) {
        if (token >= nextToken && token < Int.MAX_VALUE) {
            nextToken = token + 1
        }
    }

    fun syncRoute(
        activeNodeId: Long?,
        activeId: String?,
        canPredictBack: Boolean,
        emitter: ViewEmitter,
    ): Int? {
        val nextKey = activeNodeId to activeId
        val changed = activeRouteKey != null && activeRouteKey != nextKey
        activeRouteKey = nextKey
        return if (!canPredictBack || changed) cancelPredictiveBack(emitter) else null
    }

    fun handleBack(canDismiss: Boolean, emitter: ViewEmitter): ViewBackOutcome {
        if (!canDismiss) {
            cancelPredictiveBack(emitter)
            emitter.emit(StackCodec.onBackBlocked())
            return ViewBackOutcome.Blocked
        }
        val token = activeToken ?: allocateToken().also {
            emitter.emit(StackCodec.onTransition(it, StackOnTransitionPhase.Begin))
        }
        activeToken = null
        activeEmitter = null
        emitter.emit(StackCodec.onTransition(token, StackOnTransitionPhase.Commit))
        return ViewBackOutcome.Committed(token)
    }

    fun beginPredictiveBack(canDismiss: Boolean, emitter: ViewEmitter): Int? {
        if (!canDismiss) {
            cancelPredictiveBack(emitter)
            emitter.emit(StackCodec.onBackBlocked())
            return null
        }
        if (activeToken != null) {
            cancelPredictiveBack(emitter)
        }
        val token = allocateToken()
        activeToken = token
        activeEmitter = emitter
        emitter.emit(StackCodec.onTransition(token, StackOnTransitionPhase.Begin))
        return token
    }

    fun commitPredictiveBack(emitter: ViewEmitter): Int? {
        val token = activeToken ?: return null
        activeToken = null
        activeEmitter = null
        emitter.emit(StackCodec.onTransition(token, StackOnTransitionPhase.Commit))
        return token
    }

    fun cancelPredictiveBack(emitter: ViewEmitter? = null): Int? {
        val token = activeToken ?: return null
        val target = emitter ?: activeEmitter
        activeToken = null
        activeEmitter = null
        target?.emit(StackCodec.onTransition(token, StackOnTransitionPhase.Cancel))
        return token
    }

    fun reset(emitter: ViewEmitter? = null) {
        cancelPredictiveBack(emitter)
        activeToken = null
        activeEmitter = null
        activeRouteKey = null
    }

    private fun allocateToken(): Int = nextToken++
}

internal fun activeViewStackChild(children: List<ViewNodeScope<*>>, activeId: String?): ViewNodeScope<*>? {
    if (children.isEmpty()) return null
    if (!activeId.isNullOrEmpty()) {
        children.firstOrNull { (it.props as? ScreenProps)?.routeId == activeId }?.let { return it }
    }
    return children.last()
}

internal fun effectiveViewStackCanDismiss(stackProps: StackProps, activeChild: ViewNodeScope<*>?): Boolean {
    val childDismissible = (activeChild?.props as? ScreenProps)?.canDismiss ?: true
    return stackProps.canDismiss && childDismissible
}

/** Retained View for `@perigee/stack`, displaying the active child screen and coordinating back events. */
class PerigeeStackView(context: Context) : PerigeeCanvasGroup(context) {
    private var boundNode: ViewNodeScope<StackProps>? = null
    private var activeChildIndex: Int = -1

    fun bindStack(node: ViewNodeScope<StackProps>, controller: ViewStackBackController) {
        boundNode = node
        val props = node.props
        val children = node.children
        val active = activeViewStackChild(children, props.activeId)
        val canDismiss = effectiveViewStackCanDismiss(props, active)
        val handlesBack = node.emitter.handles(StackCodec.ON_BACK_BLOCKED) ||
            node.emitter.handles(StackCodec.ON_TRANSITION) ||
            (active?.emitter?.handles(ScreenCodec.ON_BACK_BLOCKED) == true)
        controller.syncRoute(active?.nodeId, props.activeId, handlesBack && children.size > 1 && canDismiss, node.emitter)
        activeChildIndex = if (active == null) -1 else children.indexOf(active)
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))
        syncActiveVisibility()
    }

    /** Dispatches a host back press through this stack's `canDismiss` / transition token contract. */
    fun performBackPress(): Boolean {
        val node = boundNode ?: return false
        val children = node.children
        val active = activeViewStackChild(children, node.props.activeId)
        val canDismiss = effectiveViewStackCanDismiss(node.props, active)
        val handlesBack = node.emitter.handles(StackCodec.ON_BACK_BLOCKED) ||
            node.emitter.handles(StackCodec.ON_TRANSITION) ||
            (active?.emitter?.handles(ScreenCodec.ON_BACK_BLOCKED) == true)
        if (!handlesBack || (children.size <= 1 && canDismiss)) return false

        val controller = ViewStackBinding.controllerFor(node)
        if (!canDismiss) {
            if (active != null && (active.props as? ScreenProps)?.canDismiss == false) {
                active.emitter.emit(ScreenCodec.onBackBlocked())
            }
            controller.handleBack(false, node.emitter)
        } else {
            controller.handleBack(true, node.emitter)
        }
        return true
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent?): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK && performBackPress()) return true
        return super.onKeyUp(keyCode, event)
    }

    override fun layoutManagedChildren(parentWidth: Int) {
        syncActiveVisibility()
        super.layoutManagedChildren(parentWidth)
    }

    private fun syncActiveVisibility() {
        if (childCount <= 1) {
            for (i in 0 until childCount) getChildAt(i).visibility = View.VISIBLE
            return
        }
        val activeIdx = activeChildIndex.coerceIn(0, childCount - 1)
        for (i in 0 until childCount) {
            getChildAt(i).visibility = if (i == activeIdx) View.VISIBLE else View.GONE
        }
    }
}

internal object ViewStackBinding : ViewComponentBinding<StackProps> {
    override val codec = StackCodec
    override val id = ViewBuiltinsPlugin.STACK
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("navigation", "predictive_back")

    private val controllers = Collections.synchronizedMap(
        WeakHashMap<ViewNodeScope<StackProps>, ViewStackBackController>(),
    )

    internal fun controllerFor(node: ViewNodeScope<StackProps>): ViewStackBackController =
        synchronized(controllers) { controllers.getOrPut(node) { ViewStackBackController() } }

    override fun createView(context: Context): View = PerigeeStackView(context)

    override fun updateView(view: View, node: ViewNodeScope<StackProps>) {
        (view as PerigeeStackView).bindStack(node, controllerFor(node))
    }

    override fun updatePalette(view: View, node: ViewNodeScope<StackProps>) {
        (view as PerigeeStackView).refreshSharedPalette()
    }

    override fun connect(node: ViewNodeScope<StackProps>) {
        val controller = controllerFor(node)
        val pending = node.props.pendingToken
        if (pending > 0) {
            controller.advancePast(pending)
            if (controller.activeToken == null) {
                node.emit(StackCodec.onTransition(pending, StackOnTransitionPhase.Cancel))
            }
        }
    }

    override fun reset(node: ViewNodeScope<StackProps>) {
        synchronized(controllers) { controllers[node] }?.reset(node.emitter)
    }

    override fun disconnect(node: ViewNodeScope<StackProps>) {
        synchronized(controllers) { controllers.remove(node) }?.cancelPredictiveBack(node.emitter)
    }
}

// --- Screen ---

internal const val VIEW_TOP_BAR_HEIGHT_DP: Float = 64f
internal const val VIEW_LARGE_TOP_BAR_HEIGHT_DP: Float = 152f
internal const val VIEW_TAB_BAR_HEIGHT_DP: Float = 80f

internal val VIEW_SCREEN_TOP_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, VIEW_TOP_BAR_HEIGHT_DP, 0f, 0f),
    minWidth = 0f,
    minHeight = VIEW_TOP_BAR_HEIGHT_DP,
)

internal val VIEW_SCREEN_LARGE_TOP_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, VIEW_LARGE_TOP_BAR_HEIGHT_DP, 0f, 0f),
    minWidth = 0f,
    minHeight = VIEW_LARGE_TOP_BAR_HEIGHT_DP,
)

internal val VIEW_TABS_BAR_METRICS = ControlMetrics(
    inset = Edges(0f, 0f, 0f, VIEW_TAB_BAR_HEIGHT_DP),
    minWidth = 0f,
    minHeight = VIEW_TAB_BAR_HEIGHT_DP,
)

internal fun viewScreenBarHeightDp(props: ScreenProps): Float = when {
    props.title.isBlank() -> 0f
    props.largeTitle -> VIEW_LARGE_TOP_BAR_HEIGHT_DP
    else -> VIEW_TOP_BAR_HEIGHT_DP
}

/** Retained View for `@perigee/screen` drawing a native top bar chrome above Rust-laid-out children. */
class PerigeeScreenView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: ScreenProps = ScreenCodec.initial
    private val barBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.create(Typeface.DEFAULT, 500, false)
    }

    fun bindScreen(node: ViewNodeScope<ScreenProps>) {
        props = node.props
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(node.shared, defaultLabel = props.title.takeIf { it.isNotBlank() }, density = node.density),
        )
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        val barDp = viewScreenBarHeightDp(props)
        val theme = themeScope
        if (barDp <= 0f || theme == null || width <= 0) return

        val barPx = barDp * hostDensity
        barBgPaint.color = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        canvas.drawRect(0f, 0f, width.toFloat(), barPx, barBgPaint)

        dividerPaint.color = argbWithAlpha(theme.palette.outline, 0.3f)
        canvas.drawRect(0f, barPx - hostDensity, width.toFloat(), barPx, dividerPaint)

        titlePaint.color = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        titlePaint.textSize = (if (props.largeTitle) 28f else 20f) * hostDensity
        val padStart = 16f * hostDensity
        val fm = titlePaint.fontMetrics
        val baseline = if (props.largeTitle) {
            barPx - 20f * hostDensity
        } else {
            barPx / 2f - (fm.ascent + fm.descent) / 2f
        }
        val x = if (rtlMirror) width - padStart - titlePaint.measureText(props.title) else padStart
        canvas.drawText(props.title, x, baseline, titlePaint)
    }
}

internal object ViewScreenBinding : ViewComponentBinding<ScreenProps> {
    override val codec = ScreenCodec
    override val id = ViewBuiltinsPlugin.SCREEN
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("navigation", "top_bar")
    override val metrics = mapOf(
        "screen.bar" to VIEW_SCREEN_TOP_BAR_METRICS,
        "screen.bar.large_title" to VIEW_SCREEN_LARGE_TOP_BAR_METRICS,
    )

    override fun createView(context: Context): View = PerigeeScreenView(context)

    override fun updateView(view: View, node: ViewNodeScope<ScreenProps>) {
        (view as PerigeeScreenView).bindScreen(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ScreenProps>) {
        (view as PerigeeScreenView).refreshSharedPalette()
    }
}

// --- Tabs ---

internal fun parseViewTabLabels(labels: String): List<String> {
    if (labels.isBlank()) return emptyList()
    val delimiter = if ('|' in labels) '|' else ','
    return labels.split(delimiter).map(String::trim).filter(String::isNotEmpty)
}

/** Retained View for `@perigee/tabs` drawing a native bottom tab bar and emitting `onSelect`. */
class PerigeeTabsView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: TabsProps = TabsCodec.initial
    private var tabs: List<String> = emptyList()
    private var onSelectCallback: ((String) -> Unit)? = null

    private val barPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val indicatorPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val indicatorRect = RectF()

    fun bindTabs(node: ViewNodeScope<TabsProps>) {
        props = node.props
        tabs = parseViewTabLabels(props.labels)
        onSelectCallback = { tab -> node.emit(TabsCodec.onSelect(tab)) }
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (tabs.isEmpty() || width <= 0 || height <= 0) return super.onTouchEvent(event)
        val barPx = VIEW_TAB_BAR_HEIGHT_DP * hostDensity
        val barTop = height - barPx
        if (event.y >= barTop) {
            if (event.actionMasked == MotionEvent.ACTION_UP) {
                val cellWidth = width.toFloat() / tabs.size.toFloat()
                val rawIndex = (event.x / cellWidth).toInt().coerceIn(0, tabs.lastIndex)
                val index = if (rtlMirror) tabs.lastIndex - rawIndex else rawIndex
                onSelectCallback?.invoke(tabs[index])
            }
            return true
        }
        return super.onTouchEvent(event)
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        val theme = themeScope
        if (tabs.isEmpty() || theme == null || width <= 0 || height <= 0) return

        val barPx = VIEW_TAB_BAR_HEIGHT_DP * hostDensity
        val barTop = height - barPx
        barPaint.color = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        canvas.drawRect(0f, barTop, width.toFloat(), height.toFloat(), barPaint)

        dividerPaint.color = argbWithAlpha(theme.palette.outline, 0.3f)
        canvas.drawRect(0f, barTop, width.toFloat(), barTop + hostDensity, dividerPaint)

        val accent = theme.resolve(ColorRole.Accent, ColorPart.Fill)
        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val cellW = width.toFloat() / tabs.size.toFloat()
        labelPaint.textSize = 13f * hostDensity
        val fm = labelPaint.fontMetrics

        for (i in tabs.indices) {
            val tab = tabs[i]
            val selected = tab == props.selected
            val visualIndex = if (rtlMirror) tabs.lastIndex - i else i
            val cx = cellW * (visualIndex + 0.5f)
            val cy = barTop + barPx / 2f
            if (selected) {
                val pillW = (cellW * 0.7f).coerceAtMost(72f * hostDensity)
                val pillH = 32f * hostDensity
                indicatorRect.set(cx - pillW / 2f, cy - pillH / 2f, cx + pillW / 2f, cy + pillH / 2f)
                indicatorPaint.color = argbWithAlpha(accent, 0.16f)
                canvas.drawRoundRect(indicatorRect, pillH / 2f, pillH / 2f, indicatorPaint)
            }
            labelPaint.color = if (selected) accent else ink
            labelPaint.typeface = Typeface.create(Typeface.DEFAULT, if (selected) 600 else 400, false)
            val baseline = cy - (fm.ascent + fm.descent) / 2f
            canvas.drawText(tab, cx, baseline, labelPaint)
        }
    }
}

internal object ViewTabsBinding : ViewComponentBinding<TabsProps> {
    override val codec = TabsCodec
    override val id = ViewBuiltinsPlugin.TABS
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("navigation", "tabs")
    override val metrics = mapOf("tabs.bar" to VIEW_TABS_BAR_METRICS)

    override fun createView(context: Context): View = PerigeeTabsView(context)

    override fun updateView(view: View, node: ViewNodeScope<TabsProps>) {
        (view as PerigeeTabsView).bindTabs(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<TabsProps>) {
        (view as PerigeeTabsView).refreshSharedPalette()
    }
}

// --- Sheet ---

/** Evaluates a sheet dismissal request against [canDismiss], emitting `onDismiss` or `onBackBlocked`. */
internal fun handleViewSheetDismiss(canDismiss: Boolean, emitter: ViewEmitter): Boolean =
    if (canDismiss) {
        emitter.emit(SheetCodec.onDismiss())
        true
    } else {
        emitter.emit(SheetCodec.onBackBlocked())
        false
    }

/** Retained View for `@perigee/sheet` rendering a modal scrim and detented bottom sheet surface. */
class PerigeeSheetView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: SheetProps = SheetCodec.initial
    private var boundNode: ViewNodeScope<SheetProps>? = null

    private val scrimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = 0x7A000000
    }
    private val sheetPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val handlePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val sheetRect = RectF()
    private val handleRect = RectF()

    fun bindSheet(node: ViewNodeScope<SheetProps>) {
        boundNode = node
        props = node.props
        visibility = if (props.open) View.VISIBLE else View.GONE
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))
    }

    fun performBackPress(): Boolean {
        val node = boundNode ?: return false
        if (!props.open) return false
        handleViewSheetDismiss(props.canDismiss, node.emitter)
        return true
    }

    private fun sheetTopPx(): Float {
        val h = height.toFloat()
        return when (props.detent) {
            SheetDetent.Large -> h * 0.12f
            SheetDetent.Medium -> h * 0.45f
            SheetDetent.Fit -> h * 0.55f
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.open) return false
        if (event.actionMasked == MotionEvent.ACTION_UP && event.y < sheetTopPx()) {
            boundNode?.let { handleViewSheetDismiss(props.canDismiss, it.emitter) }
            return true
        }
        return true
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent?): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK && performBackPress()) return true
        return super.onKeyUp(keyCode, event)
    }

    override fun onDraw(canvas: Canvas) {
        if (!props.open) return
        val w = width.toFloat()
        val h = height.toFloat()
        val theme = themeScope ?: return
        val top = sheetTopPx()
        canvas.drawRect(0f, 0f, w, h, scrimPaint)

        val corner = 24f * hostDensity
        sheetPaint.color = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        sheetRect.set(0f, top, w, h + corner)
        canvas.drawRoundRect(sheetRect, corner, corner, sheetPaint)

        val handleW = 36f * hostDensity
        val handleH = 4f * hostDensity
        handlePaint.color = argbWithAlpha(theme.palette.outline, 0.5f)
        handleRect.set((w - handleW) / 2f, top + 10f * hostDensity, (w + handleW) / 2f, top + 10f * hostDensity + handleH)
        canvas.drawRoundRect(handleRect, handleH / 2f, handleH / 2f, handlePaint)
        super.onDraw(canvas)
    }
}

internal object ViewSheetBinding : ViewComponentBinding<SheetProps> {
    override val codec = SheetCodec
    override val id = ViewBuiltinsPlugin.SHEET
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("modal", "sheet")

    override fun createView(context: Context): View = PerigeeSheetView(context)

    override fun updateView(view: View, node: ViewNodeScope<SheetProps>) {
        (view as PerigeeSheetView).bindSheet(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SheetProps>) {
        (view as PerigeeSheetView).refreshSharedPalette()
    }
}
