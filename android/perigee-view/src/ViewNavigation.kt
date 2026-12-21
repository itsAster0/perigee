package dev.perigee.view

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.os.Build
import android.text.TextPaint
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.window.BackEvent
import android.window.OnBackAnimationCallback
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.PxRect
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
import kotlin.math.roundToInt

// --- Predictive Back Dispatch ---

/**
 * Platform-neutral predictive-back callback bridged to Android's [OnBackInvokedDispatcher]
 * (API 33+/34+) and [LocalViewBackDispatcher] (API 28-32 fallback and deterministic tests).
 */
interface ViewBackCallback {
    fun onBackStarted() {}
    fun onBackProgressed(progress: Float) {}
    fun onBackInvoked()
    fun onBackCancelled() {}
}

/** Active back callback registration handle. */
fun interface ViewBackRegistration {
    fun unregister()
}

/** Priority-ordered back dispatcher (higher priority wins; LIFO within equal priority). */
interface ViewBackDispatcher {
    fun register(priority: Int, callback: ViewBackCallback): ViewBackRegistration

    companion object {
        const val PRIORITY_DEFAULT: Int = 0
        const val PRIORITY_OVERLAY: Int = 1_000_000
    }
}

/**
 * Pure Kotlin priority-ordered LIFO predictive-back dispatcher used as the API 28-32 host fallback
 * on [PerigeeViewSurface] and as a deterministic test harness on JVM.
 */
class LocalViewBackDispatcher : ViewBackDispatcher {
    private class Entry(val priority: Int, val order: Long, val callback: ViewBackCallback)

    private val entries = ArrayList<Entry>()
    private var nextOrder: Long = 0L
    private var inFlight: Entry? = null

    val activeCallbackCount: Int get() = entries.size
    val hasActiveCallback: Boolean get() = entries.isNotEmpty()

    override fun register(priority: Int, callback: ViewBackCallback): ViewBackRegistration {
        val entry = Entry(priority, nextOrder++, callback)
        entries += entry
        return ViewBackRegistration {
            if (inFlight === entry) {
                inFlight = null
            }
            entries.remove(entry)
        }
    }

    private fun topEntry(): Entry? =
        entries.maxWithOrNull(compareBy<Entry> { it.priority }.thenBy { it.order })

    fun beginPredictiveBack(): Boolean {
        val target = topEntry() ?: return false
        inFlight = target
        target.callback.onBackStarted()
        return true
    }

    fun progressPredictiveBack(progress: Float): Boolean {
        val target = inFlight ?: return false
        target.callback.onBackProgressed(progress.coerceIn(0f, 1f))
        return true
    }

    fun commitPredictiveBack(): Boolean {
        val target = inFlight ?: topEntry() ?: return false
        inFlight = null
        target.callback.onBackInvoked()
        return true
    }

    fun cancelPredictiveBack(): Boolean {
        val target = inFlight ?: return false
        inFlight = null
        target.callback.onBackCancelled()
        return true
    }

    fun dispatchBackPress(): Boolean = commitPredictiveBack()
}

private fun findHostActivity(context: Context): Activity? {
    var current: Context? = context
    while (current != null) {
        if (current is Activity) return current
        current = (current as? ContextWrapper)?.baseContext
    }
    return null
}

private fun findEnclosingSurface(view: View): PerigeeViewSurface? {
    var parent = view.parent
    while (parent != null) {
        if (parent is PerigeeViewSurface) return parent
        parent = parent.parent
    }
    return null
}

/**
 * Bridges a live Android [View] to BOTH Android's native [OnBackInvokedDispatcher] (API 33+, with
 * full [OnBackAnimationCallback] on API 34+) AND the enclosing [PerigeeViewSurface.backDispatcher]
 * (API 28-32 fallback and programmatic host dispatch).
 */
internal class AndroidViewBackDispatcher(private val view: View) : ViewBackDispatcher {
    override fun register(priority: Int, callback: ViewBackCallback): ViewBackRegistration {
        val localReg = findEnclosingSurface(view)?.backDispatcher?.register(priority, callback)
        val platformReg = registerPlatform(priority, callback)
        return ViewBackRegistration {
            platformReg?.unregister()
            localReg?.unregister()
        }
    }

    private fun registerPlatform(priority: Int, callback: ViewBackCallback): ViewBackRegistration? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return null
        val dispatcher = runCatching {
            view.findOnBackInvokedDispatcher() ?: findHostActivity(view.context)?.onBackInvokedDispatcher
        }.getOrNull() ?: return null
        val androidPriority = if (priority >= ViewBackDispatcher.PRIORITY_OVERLAY) {
            OnBackInvokedDispatcher.PRIORITY_OVERLAY
        } else {
            OnBackInvokedDispatcher.PRIORITY_DEFAULT
        }
        val nativeCallback: OnBackInvokedCallback = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            object : OnBackAnimationCallback {
                override fun onBackStarted(backEvent: BackEvent) {
                    callback.onBackStarted()
                }

                override fun onBackProgressed(backEvent: BackEvent) {
                    callback.onBackProgressed(backEvent.progress)
                }

                override fun onBackInvoked() {
                    callback.onBackInvoked()
                }

                override fun onBackCancelled() {
                    callback.onBackCancelled()
                }
            }
        } else {
            OnBackInvokedCallback {
                callback.onBackInvoked()
            }
        }
        return runCatching {
            dispatcher.registerOnBackInvokedCallback(androidPriority, nativeCallback)
            ViewBackRegistration {
                runCatching { dispatcher.unregisterOnBackInvokedCallback(nativeCallback) }
            }
        }.getOrNull()
    }
}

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

/**
 * Coordinates native predictive-back registration and gesture lifecycle (`start` / `progress` /
 * `commit` / `cancel` / `blocked`) for one `@perigee/stack` node against any [ViewBackDispatcher].
 */
internal class ViewStackBackHandler(
    private val controller: ViewStackBackController,
    private val onProgress: (Float) -> Unit = {},
) {
    private var currentNode: ViewNodeScope<StackProps>? = null
    private var registration: ViewBackRegistration? = null
    private var registeredDispatcher: ViewBackDispatcher? = null

    private val callback = object : ViewBackCallback {
        override fun onBackStarted() {
            val node = currentNode ?: return
            val children = node.children
            val active = activeViewStackChild(children, node.props.activeId)
            val canDismiss = effectiveViewStackCanDismiss(node.props, active)
            if (canDismiss && children.size > 1) {
                controller.beginPredictiveBack(true, node.emitter)
                onProgress(0f)
            }
        }

        override fun onBackProgressed(progress: Float) {
            if (controller.activeToken != null) {
                onProgress(progress.coerceIn(0f, 1f))
            }
        }

        override fun onBackInvoked() {
            onProgress(0f)
            val node = currentNode ?: return
            val children = node.children
            val active = activeViewStackChild(children, node.props.activeId)
            val canDismiss = effectiveViewStackCanDismiss(node.props, active)
            if (!canDismiss) {
                if (active != null && (active.props as? ScreenProps)?.canDismiss == false) {
                    active.emitter.emit(ScreenCodec.onBackBlocked())
                }
                controller.handleBack(false, node.emitter)
            } else {
                controller.handleBack(true, node.emitter)
            }
        }

        override fun onBackCancelled() {
            onProgress(0f)
            controller.cancelPredictiveBack(currentNode?.emitter)
        }
    }

    fun sync(node: ViewNodeScope<StackProps>, dispatcher: ViewBackDispatcher?, attached: Boolean) {
        currentNode = node
        val props = node.props
        val children = node.children
        val active = activeViewStackChild(children, props.activeId)
        val canDismiss = effectiveViewStackCanDismiss(props, active)
        val handlesBack = node.emitter.handles(StackCodec.ON_BACK_BLOCKED) ||
            node.emitter.handles(StackCodec.ON_TRANSITION) ||
            (active?.emitter?.handles(ScreenCodec.ON_BACK_BLOCKED) == true)
        val canPredictBack = handlesBack && children.size > 1 && canDismiss
        if (controller.syncRoute(active?.nodeId, props.activeId, canPredictBack, node.emitter) != null) {
            onProgress(0f)
        }
        val shouldIntercept = attached && dispatcher != null && handlesBack && (children.size > 1 || !canDismiss)
        if (!shouldIntercept) {
            unregister()
            if (controller.cancelPredictiveBack(node.emitter) != null) {
                onProgress(0f)
            }
            return
        }
        if (registration == null || registeredDispatcher !== dispatcher) {
            unregister()
            registeredDispatcher = dispatcher
            registration = dispatcher.register(ViewBackDispatcher.PRIORITY_DEFAULT, callback)
        }
    }

    fun performBackPress(): Boolean {
        val node = currentNode ?: return false
        val children = node.children
        val active = activeViewStackChild(children, node.props.activeId)
        val canDismiss = effectiveViewStackCanDismiss(node.props, active)
        val handlesBack = node.emitter.handles(StackCodec.ON_BACK_BLOCKED) ||
            node.emitter.handles(StackCodec.ON_TRANSITION) ||
            (active?.emitter?.handles(ScreenCodec.ON_BACK_BLOCKED) == true)
        if (!handlesBack || (children.size <= 1 && canDismiss)) return false
        callback.onBackInvoked()
        return true
    }

    fun detach(emitter: ViewEmitter? = null) {
        unregister()
        onProgress(0f)
        controller.cancelPredictiveBack(emitter ?: currentNode?.emitter)
    }

    private fun unregister() {
        registration?.unregister()
        registration = null
        registeredDispatcher = null
    }
}

/** Retained View for `@perigee/stack`, displaying the active child screen and coordinating predictive back. */
class PerigeeStackView(context: Context) : PerigeeCanvasGroup(context) {
    private var boundNode: ViewNodeScope<StackProps>? = null
    private var activeChildIndex: Int = -1
    private var previousChildIndex: Int = -1
    private var previousChildCount: Int = 0
    private var lastActiveView: View? = null
    private var lastActiveNodeId: Long = -1L
    private var pendingPopOverlayBitmap: android.graphics.Bitmap? = null
    private var pendingPopOverlayDrawable: android.graphics.drawable.BitmapDrawable? = null
    private var backHandler: ViewStackBackHandler? = null
    private val backDispatcher = AndroidViewBackDispatcher(this)
    private var predictiveProgress: Float = 0f
    private var transitionAnimator: android.animation.ValueAnimator? = null
    private var animatingView: View? = null
    private var outgoingView: View? = null
    private var pendingTransitionForward: Boolean? = null

    fun bindStack(node: ViewNodeScope<StackProps>, controller: ViewStackBackController) {
        boundNode = node
        val handler = backHandler ?: ViewStackBackHandler(controller, ::applyPredictiveProgress).also {
            backHandler = it
        }
        val props = node.props
        val children = node.children
        val active = activeViewStackChild(children, props.activeId)
        val prevIndex = activeChildIndex
        val prevCount = previousChildCount
        val prevActiveId = lastActiveNodeId
        activeChildIndex = if (active == null) -1 else children.indexOf(active)
        previousChildCount = children.size
        val nextActiveId = active?.nodeId ?: -1L
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))
        val activeChanged = prevActiveId >= 0L && nextActiveId >= 0L && prevActiveId != nextActiveId
        if (activeChanged) {
            previousChildIndex = prevIndex
            val forward = children.size > prevCount || (children.size == prevCount && activeChildIndex > prevIndex)
            pendingTransitionForward = forward
            // When a popped screen is about to be unmounted from children, capture a bitmap snapshot
            // right now (before syncChildNodes removes it) so the exit transition still slides out.
            val prevStillPresent = children.any { it.nodeId == prevActiveId }
            val prevView = lastActiveView
            if (!forward && !prevStillPresent && prevView != null && isAttachedToWindow && canRunViewAnimators() && prevView.width > 0 && prevView.height > 0) {
                clearPopOverlay()
                runCatching {
                    val bmp = android.graphics.Bitmap.createBitmap(
                        prevView.width,
                        prevView.height,
                        android.graphics.Bitmap.Config.ARGB_8888,
                    )
                    val c = Canvas(bmp)
                    prevView.draw(c)
                    val drawable = android.graphics.drawable.BitmapDrawable(resources, bmp)
                    drawable.setBounds(prevView.left, prevView.top, prevView.right, prevView.bottom)
                    pendingPopOverlayBitmap = bmp
                    pendingPopOverlayDrawable = drawable
                }
            }
        }
        lastActiveNodeId = nextActiveId
        syncActiveVisibility()
        if (activeChildIndex in 0 until childCount) {
            lastActiveView = getChildAt(activeChildIndex)
        }
        if (pendingTransitionForward != null && activeChildIndex in 0 until childCount) {
            consumePendingTransition()
        }
        handler.sync(node, backDispatcher, attached = isAttachedToWindow)
    }

    private fun clearPopOverlay() {
        pendingPopOverlayDrawable?.let { d ->
            runCatching { overlay.remove(d) }
        }
        pendingPopOverlayDrawable = null
        pendingPopOverlayBitmap?.let { bmp ->
            if (!bmp.isRecycled) bmp.recycle()
        }
        pendingPopOverlayBitmap = null
    }

    private fun resetTransitionView(view: View?) {
        if (view == null) return
        if (view.alpha != 1f) view.alpha = 1f
        if (view.translationX != 0f) view.translationX = 0f
        if (view.scaleX != 1f) view.scaleX = 1f
        if (view.scaleY != 1f) view.scaleY = 1f
    }

    private fun cancelActiveTransition() {
        transitionAnimator?.cancel()
        transitionAnimator = null
        resetTransitionView(animatingView)
        resetTransitionView(outgoingView)
        animatingView = null
        outgoingView = null
        previousChildIndex = -1
        clearPopOverlay()
    }

    private fun consumePendingTransition() {
        val forward = pendingTransitionForward ?: return
        if (activeChildIndex !in 0 until childCount) return
        pendingTransitionForward = null
        lastActiveView = getChildAt(activeChildIndex)
        animateActiveTransition(forward)
    }

    private fun animateActiveTransition(forward: Boolean) {
        val prevIdx = previousChildIndex
        val popDrawable = pendingPopOverlayDrawable
        val popBmp = pendingPopOverlayBitmap
        pendingPopOverlayDrawable = null
        pendingPopOverlayBitmap = null
        cancelActiveTransition()
        pendingPopOverlayDrawable = popDrawable
        pendingPopOverlayBitmap = popBmp
        if (!isAttachedToWindow || !canRunViewAnimators() || activeChildIndex !in 0 until childCount) {
            clearPopOverlay()
            return
        }
        val incoming = getChildAt(activeChildIndex)
        val outgoing = if (prevIdx in 0 until childCount && prevIdx != activeChildIndex) getChildAt(prevIdx) else null
        animatingView = incoming
        outgoingView = outgoing
        incoming.visibility = View.VISIBLE
        outgoing?.visibility = View.VISIBLE
        val basePopBounds = popDrawable?.copyBounds()
        if (popDrawable != null) {
            runCatching { overlay.add(popDrawable) }
        }
        val dir = if (rtlMirror) -1f else 1f
        val fullW = (if (width > 0) width.toFloat() else 360f * hostDensity)
        val backShift = fullW * 0.25f
        val spring = Material3MotionScheme.ExpressiveDefaultSpatial
        transitionAnimator = android.animation.ValueAnimator.ofFloat(0f, 1f).apply {
            duration = spring.settledDurationMs().coerceIn(220L, 420L)
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                val raw = anim.animatedValue as Float
                val t = raw.coerceIn(0f, 1f)
                if (forward) {
                    incoming.translationX = fullW * (1f - raw) * dir
                    incoming.alpha = (0.35f + 0.65f * t).coerceIn(0f, 1f)
                    outgoing?.let { out ->
                        out.translationX = -backShift * t * dir
                        val s = 1f - 0.05f * t
                        out.scaleX = s
                        out.scaleY = s
                        out.alpha = (1f - 0.15f * t).coerceIn(0f, 1f)
                    }
                } else {
                    incoming.translationX = -backShift * (1f - t) * dir
                    val s = 0.95f + 0.05f * t
                    incoming.scaleX = s
                    incoming.scaleY = s
                    incoming.alpha = (0.85f + 0.15f * t).coerceIn(0f, 1f)
                    outgoing?.let { out ->
                        out.translationX = fullW * raw * dir
                        out.alpha = (1f - 0.65f * t).coerceIn(0f, 1f)
                    }
                    if (popDrawable != null && basePopBounds != null) {
                        val dx = (fullW * raw * dir).roundToInt()
                        popDrawable.setBounds(
                            basePopBounds.left + dx,
                            basePopBounds.top,
                            basePopBounds.right + dx,
                            basePopBounds.bottom,
                        )
                        popDrawable.alpha = ((1f - 0.65f * t).coerceIn(0f, 1f) * 255f).roundToInt()
                    }
                }
            }
            addListener(
                object : android.animation.AnimatorListenerAdapter() {
                    private fun finish(animation: android.animation.Animator) {
                        resetTransitionView(incoming)
                        resetTransitionView(outgoing)
                        if (animatingView === incoming) animatingView = null
                        if (outgoingView === outgoing) outgoingView = null
                        if (transitionAnimator === animation) transitionAnimator = null
                        clearPopOverlay()
                        syncActiveVisibility()
                    }

                    override fun onAnimationEnd(animation: android.animation.Animator) = finish(animation)
                    override fun onAnimationCancel(animation: android.animation.Animator) = finish(animation)
                },
            )
            start()
        }
    }

    internal fun unbindBack() {
        pendingTransitionForward = null
        cancelActiveTransition()
        backHandler?.detach(boundNode?.emitter)
        backHandler = null
        boundNode = null
    }

    /** Dispatches a host back press through this stack's `canDismiss` / transition token contract. */
    fun performBackPress(): Boolean = backHandler?.performBackPress() ?: false

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        val node = boundNode ?: return
        backHandler?.sync(node, backDispatcher, attached = true)
    }

    override fun onDetachedFromWindow() {
        pendingTransitionForward = null
        cancelActiveTransition()
        backHandler?.detach(boundNode?.emitter)
        super.onDetachedFromWindow()
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent?): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK && performBackPress()) return true
        return super.onKeyUp(keyCode, event)
    }

    override fun layoutManagedChildren(parentWidth: Int) {
        syncActiveVisibility()
        super.layoutManagedChildren(parentWidth)
        consumePendingTransition()
    }

    private fun applyPredictiveProgress(progress: Float) {
        predictiveProgress = progress
        val activeIdx = activeChildIndex.coerceIn(0, (childCount - 1).coerceAtLeast(0))
        val activeView = if (activeIdx in 0 until childCount) getChildAt(activeIdx) else null
        val underIdx = if (activeIdx > 0) activeIdx - 1 else -1
        val underView = if (underIdx in 0 until childCount) getChildAt(underIdx) else null
        val dir = if (rtlMirror) -1f else 1f
        val w = width.toFloat()
        if (progress > 0f && underView != null) {
            underView.visibility = View.VISIBLE
            underView.translationX = -w * 0.12f * (1f - progress) * dir
            val s = 0.95f + 0.05f * progress
            underView.scaleX = s
            underView.scaleY = s
            underView.alpha = (0.85f + 0.15f * progress).coerceIn(0f, 1f)
        } else if (underView != null && underView !== outgoingView) {
            resetTransitionView(underView)
            if (activeIdx != underIdx) underView.visibility = View.GONE
        }
        if (activeView != null) {
            activeView.translationX = progress * w * 0.18f * dir
            val activeScale = 1f - 0.04f * progress
            activeView.scaleX = activeScale
            activeView.scaleY = activeScale
        }
    }

    private fun syncActiveVisibility() {
        if (childCount <= 1) {
            for (i in 0 until childCount) {
                val child = getChildAt(i)
                child.visibility = View.VISIBLE
                if (child !== animatingView && child !== outgoingView) {
                    if (predictiveProgress == 0f) resetTransitionView(child)
                }
            }
            return
        }
        val activeIdx = activeChildIndex.coerceIn(0, childCount - 1)
        val underIdx = if (predictiveProgress > 0f && activeIdx > 0) activeIdx - 1 else -1
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val keepVisible = i == activeIdx || i == underIdx || child === outgoingView || child === animatingView
            child.visibility = if (keepVisible) View.VISIBLE else View.GONE
            if (!keepVisible) {
                resetTransitionView(child)
            } else if (child !== animatingView && child !== outgoingView && predictiveProgress == 0f) {
                resetTransitionView(child)
            }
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

    override fun destroyView(view: View, node: ViewNodeScope<StackProps>) {
        (view as PerigeeStackView).unbindBack()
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

/** Marker for retained Screen views that opt into edge-to-edge drawing behind system bars. */
internal interface EdgeToEdgeHost {
    val isEdgeToEdge: Boolean
}

/** Retained View for `@perigee/screen` drawing a native top bar chrome above Rust-laid-out children. */
class PerigeeScreenView(context: Context) : PerigeeCanvasGroup(context), EdgeToEdgeHost {
    private var props: ScreenProps = ScreenCodec.initial
    override val isEdgeToEdge: Boolean get() = props.edgeToEdge
    private val barBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.create(Typeface.DEFAULT, 500, false)
    }
    private val subtitlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)

    fun bindScreen(node: ViewNodeScope<ScreenProps>) {
        val edgeChanged = props.edgeToEdge != node.props.edgeToEdge
        props = node.props
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(node.shared, defaultLabel = props.title.takeIf { it.isNotBlank() }, density = node.density),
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

        val barPx = barDp * hostDensity
        barBgPaint.color = theme.resolve(ColorRole.Surface, ColorPart.Fill)
        canvas.drawRect(0f, 0f, width.toFloat(), barPx, barBgPaint)

        dividerPaint.color = argbWithAlpha(theme.palette.outline, 0.3f)
        canvas.drawRect(0f, barPx - hostDensity, width.toFloat(), barPx, dividerPaint)

        val ink = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        titlePaint.color = ink
        titlePaint.textSize = (if (props.largeTitle) 28f else 20f) * hostDensity
        val padStart = 16f * hostDensity
        val fm = titlePaint.fontMetrics
        val hasSubtitle = props.subtitle.isNotBlank()
        val baseline = if (props.largeTitle) {
            barPx - (if (hasSubtitle) 36f else 20f) * hostDensity
        } else {
            barPx / 2f - (fm.ascent + fm.descent) / 2f - (if (hasSubtitle) 8f * hostDensity else 0f)
        }
        val x = if (rtlMirror) width - padStart - titlePaint.measureText(props.title) else padStart
        canvas.drawText(props.title, x, baseline, titlePaint)
        if (hasSubtitle) {
            subtitlePaint.color = argbWithAlpha(ink, 0.7f)
            subtitlePaint.textSize = 13f * hostDensity
            val subY = baseline + 18f * hostDensity
            val subX = if (rtlMirror) width - padStart - subtitlePaint.measureText(props.subtitle) else padStart
            canvas.drawText(props.subtitle, subX, subY, subtitlePaint)
        }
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

internal fun tabsContentClipBottomPx(viewHeightPx: Int, barReservePx: Float, hasTabs: Boolean): Float =
    if (hasTabs) (viewHeightPx.toFloat() - barReservePx).coerceAtLeast(0f) else viewHeightPx.toFloat()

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

    init {
        clipChildren = true
    }

    private fun isBarShown(): Boolean = tabsBarInteractive(props.barVisible, tabs.size)

    fun bindTabs(node: ViewNodeScope<TabsProps>) {
        props = node.props
        tabs = parseViewTabLabels(props.labels)
        onSelectCallback = { tab -> node.emit(TabsCodec.onSelect(tab)) }
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))
        invalidate()
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!isBarShown() || width <= 0 || height <= 0) return super.onTouchEvent(event)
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
        val barShown = isBarShown()
        val barPx = VIEW_TAB_BAR_HEIGHT_DP * hostDensity
        val barTop = tabsContentClipBottomPx(height, barPx, barShown)
        val save = if (barShown && width > 0 && height > 0) {
            canvas.save().also { canvas.clipRect(0f, 0f, width.toFloat(), barTop) }
        } else {
            -1
        }
        super.dispatchDraw(canvas)
        if (save >= 0) {
            canvas.restoreToCount(save)
        }
        val theme = themeScope
        if (!barShown || theme == null || width <= 0 || height <= 0) return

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

/**
 * Coordinates native predictive-back overlay registration (`PRIORITY_OVERLAY`) for one
 * `@perigee/sheet` node so an open modal sheet intercepts back before any underlying stack.
 */
internal class ViewSheetBackHandler(
    private val onProgress: (Float) -> Unit = {},
) {
    private var currentNode: ViewNodeScope<SheetProps>? = null
    private var registration: ViewBackRegistration? = null
    private var registeredDispatcher: ViewBackDispatcher? = null
    private var inPredictiveBack: Boolean = false

    private val callback = object : ViewBackCallback {
        override fun onBackStarted() {
            val node = currentNode ?: return
            if (!node.props.open) return
            inPredictiveBack = true
            onProgress(0f)
        }

        override fun onBackProgressed(progress: Float) {
            val node = currentNode ?: return
            if (!inPredictiveBack || !node.props.open) return
            if (node.props.canDismiss) {
                onProgress(progress.coerceIn(0f, 1f))
            } else {
                onProgress(0f)
            }
        }

        override fun onBackInvoked() {
            inPredictiveBack = false
            onProgress(0f)
            val node = currentNode ?: return
            if (!node.props.open) return
            handleViewSheetDismiss(node.props.canDismiss, node.emitter)
        }

        override fun onBackCancelled() {
            inPredictiveBack = false
            onProgress(0f)
        }
    }

    fun sync(node: ViewNodeScope<SheetProps>, dispatcher: ViewBackDispatcher?, attached: Boolean) {
        currentNode = node
        val shouldIntercept = attached && dispatcher != null && node.props.open
        if (!shouldIntercept) {
            unregister()
            if (inPredictiveBack) {
                inPredictiveBack = false
                onProgress(0f)
            }
            return
        }
        if (!node.props.canDismiss && inPredictiveBack) {
            onProgress(0f)
        }
        if (registration == null || registeredDispatcher !== dispatcher) {
            unregister()
            registeredDispatcher = dispatcher
            registration = dispatcher.register(ViewBackDispatcher.PRIORITY_OVERLAY, callback)
        }
    }

    fun performBackPress(): Boolean {
        val node = currentNode ?: return false
        if (!node.props.open) return false
        callback.onBackInvoked()
        return true
    }

    fun detach() {
        unregister()
        inPredictiveBack = false
        onProgress(0f)
    }

    private fun unregister() {
        registration?.unregister()
        registration = null
        registeredDispatcher = null
    }
}

/** Retained View for `@perigee/sheet` rendering a modal scrim and detented bottom sheet surface. */
open class PerigeeSheetView(context: Context) : PerigeeCanvasGroup(context) {
    protected var props: SheetProps = SheetCodec.initial
    private var boundNode: ViewNodeScope<SheetProps>? = null
    private val backDispatcher = AndroidViewBackDispatcher(this)
    private val backHandler = ViewSheetBackHandler(::applyPredictiveProgress)
    private var predictiveProgress: Float = 0f
    private var openProgress: Float = 0f
    private var dragOffsetPx: Float = 0f
    private var dragStartY: Float = -1f
    private var isDraggingSheet: Boolean = false
    private var openAnimator: android.animation.ValueAnimator? = null

    protected val scrimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = 0x7A000000
    }
    protected val sheetPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val handlePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val sheetRect = RectF()
    protected val handleRect = RectF()

    override val alwaysDrawsSelf: Boolean get() = true

    init {
        setWillNotDraw(false)
    }

    open fun bindSheet(node: ViewNodeScope<SheetProps>) {
        val wasOpen = props.open
        val detentChanged = props.detent != node.props.detent || wasOpen != node.props.open
        boundNode = node
        props = node.props
        if (props.open && !wasOpen) {
            visibility = View.VISIBLE
            dragOffsetPx = 0f
            animateOpenProgress(1f)
        } else if (!props.open) {
            openAnimator?.cancel()
            openAnimator = null
            openProgress = 0f
            dragOffsetPx = 0f
            visibility = View.GONE
        } else {
            visibility = View.VISIBLE
            if (openAnimator == null) openProgress = 1f
        }
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))
        backHandler.sync(node, backDispatcher, attached = isAttachedToWindow)
        if (detentChanged) {
            requestLayout()
        }
    }

    private fun animateOpenProgress(target: Float) {
        openAnimator?.cancel()
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            openProgress = target
            applyChildVerticalShift()
            invalidate()
            return
        }
        val start = openProgress
        val spring = Material3MotionScheme.ExpressiveDefaultSpatial
        openAnimator = android.animation.ValueAnimator.ofFloat(start, target).apply {
            duration = spring.settledDurationMs().coerceIn(220L, 420L)
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                openProgress = (anim.animatedValue as Float).coerceIn(0f, 1.08f)
                applyChildVerticalShift()
                invalidate()
            }
            addListener(
                object : android.animation.AnimatorListenerAdapter() {
                    override fun onAnimationEnd(animation: android.animation.Animator) {
                        openProgress = target
                        if (openAnimator === animation) openAnimator = null
                        applyChildVerticalShift()
                        invalidate()
                    }
                },
            )
            start()
        }
    }

    private fun applyChildVerticalShift() {
        val shift = sheetVerticalOffsetPx()
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            if (child.translationY != shift) {
                child.translationY = shift
            }
        }
    }

    protected open fun contentHandleReserveDp(): Float = 20f

    override fun layoutManagedChildren(parentWidth: Int) {
        val contentOffsetY = if (height > 0) (baseSheetTopPx() + contentHandleReserveDp() * hostDensity).roundToInt() else 0
        val verticalShift = sheetVerticalOffsetPx()
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val shifted = PxRect(lp.rect.x, lp.rect.y + contentOffsetY, lp.rect.width, lp.rect.height)
            val bounds = resolveChildBounds(shifted, parentWidth, rtlMirror)
            child.layout(bounds.left, bounds.top, bounds.right, bounds.bottom)
            if (child.translationY != verticalShift) {
                child.translationY = verticalShift
            }
        }
    }

    internal fun unbindBack() {
        openAnimator?.cancel()
        openAnimator = null
        backHandler.detach()
        boundNode = null
    }

    fun performBackPress(): Boolean = backHandler.performBackPress()

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        val node = boundNode ?: return
        backHandler.sync(node, backDispatcher, attached = true)
    }

    override fun onDetachedFromWindow() {
        openAnimator?.cancel()
        openAnimator = null
        backHandler.detach()
        super.onDetachedFromWindow()
    }

    private fun applyPredictiveProgress(progress: Float) {
        if (predictiveProgress != progress) {
            predictiveProgress = progress
            applyChildVerticalShift()
            invalidate()
        }
    }

    protected fun baseSheetTopPx(): Float {
        val h = height.toFloat()
        return when (props.detent) {
            SheetDetent.Large -> h * 0.12f
            SheetDetent.Medium -> h * 0.45f
            SheetDetent.Fit -> h * 0.55f
        }
    }

    protected fun predictiveShiftPx(): Float {
        val h = height.toFloat()
        val baseTop = baseSheetTopPx()
        return (predictiveProgress * (h - baseTop) * 0.18f).coerceIn(0f, (h - baseTop).coerceAtLeast(0f))
    }

    protected fun sheetVerticalOffsetPx(): Float {
        val h = height.toFloat()
        val sheetHeight = (h - baseSheetTopPx()).coerceAtLeast(0f)
        val openOffset = sheetHeight * (1f - openProgress)
        return (openOffset + predictiveShiftPx() + dragOffsetPx).coerceAtLeast(0f)
    }

    protected fun sheetTopPx(): Float =
        (baseSheetTopPx() + sheetVerticalOffsetPx()).coerceIn(0f, height.toFloat())

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.open) return false
        val top = sheetTopPx()
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (event.y >= top && event.y <= top + 48f * hostDensity) {
                    dragStartY = event.y
                    isDraggingSheet = true
                } else {
                    dragStartY = -1f
                    isDraggingSheet = false
                }
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                if (isDraggingSheet && dragStartY >= 0f) {
                    dragOffsetPx = (event.y - dragStartY).coerceAtLeast(0f)
                    applyChildVerticalShift()
                    invalidate()
                }
                return true
            }
            MotionEvent.ACTION_UP -> {
                if (isDraggingSheet) {
                    val threshold = ((height - baseSheetTopPx()) * 0.25f).coerceAtLeast(48f * hostDensity)
                    val shouldDismiss = dragOffsetPx >= threshold
                    isDraggingSheet = false
                    dragStartY = -1f
                    dragOffsetPx = 0f
                    applyChildVerticalShift()
                    invalidate()
                    if (shouldDismiss) {
                        boundNode?.let { handleViewSheetDismiss(props.canDismiss, it.emitter) }
                    }
                    return true
                }
                if (event.y < top) {
                    boundNode?.let { handleViewSheetDismiss(props.canDismiss, it.emitter) }
                }
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                if (isDraggingSheet) {
                    isDraggingSheet = false
                    dragStartY = -1f
                    dragOffsetPx = 0f
                    applyChildVerticalShift()
                    invalidate()
                }
                return true
            }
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
        val scrimAlpha = (0.48f * openProgress.coerceIn(0f, 1f)).coerceIn(0f, 0.48f)
        scrimPaint.color = argbWithAlpha(0xFF000000.toInt(), scrimAlpha)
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

    override fun destroyView(view: View, node: ViewNodeScope<SheetProps>) {
        (view as PerigeeSheetView).unbindBack()
    }
}
