package dev.perigee.view

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.res.Configuration
import android.database.ContentObserver
import android.graphics.Canvas
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.text.format.DateFormat
import android.util.AttributeSet
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.widget.FrameLayout
import dev.perigee.api.AppState
import dev.perigee.api.Checked
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.Environment
import dev.perigee.api.ErrorCode
import dev.perigee.api.Live
import dev.perigee.api.MountEvent
import dev.perigee.api.MountEventKind
import dev.perigee.api.MountId
import dev.perigee.api.MountListener
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.api.PresenceEffect
import dev.perigee.api.RoleOverride
import dev.perigee.api.SharedProps

/**
 * Retained controller for one mounted Perigee screen rendered with Android Views.
 * Outlives Activity recreation and manages live `selectDesign` swaps with atomic rollback.
 */
class PerigeeViewHost internal constructor(
    private val engine: PerigeeEngine,
    internal val textPort: ViewTextPort,
    private val registry: ViewPlatformRegistry,
    private val surface: Int,
    input: Any?,
    private val onEvent: (MountEvent) -> Unit,
    private val post: (() -> Unit) -> Unit,
) {
    constructor(
        engine: PerigeeEngine,
        textPort: ViewTextPort,
        registry: ViewPlatformRegistry,
        surface: Int = 1,
        input: Any? = null,
        onEvent: (MountEvent) -> Unit = {},
    ) : this(engine, textPort, registry, surface, input, onEvent, ::postToMainThread)

    private var activeDesign: String? = registry.design
    private var components: List<ViewComponentBinding<*>> = registry.select(engine.components)
    internal var controls: Map<String, ControlMetrics> = controlMetrics(components)
        private set
    internal var mergedControls: Map<String, ControlMetrics> = DEFAULT_VIEW_CONTROL_METRICS + controls
        private set
    internal var selectionKey: String = selectionKeyOf(components)
        private set

    private var lastSurroundings: ViewSurroundings? = null
    private var activeLease: ViewSurfaceLease? = null
    private var activeMountAdapter: ViewMountAdapter? = null
    private var activeFramePending: (() -> Unit)? = null
    private val repairAllowance = ViewRepairAllowance()
    internal val themeClock = ViewThemeClock()
    private var input: Any? = input
    private var disposed = false
    private var terminalFailure = false

    private val stateListeners = LinkedHashSet<() -> Unit>()

    var mount: MountId? = null
        private set

    var problem: ViewSurfaceProblem? = null
        private set

    internal var renderer: ViewSurfaceRenderer? = null
        private set

    /** The newest revision drawn on screen since the current surface attached, or 0. */
    val presented: Long get() = renderer?.presented ?: 0L

    /** The newest palette-only revision drawn on screen since the current surface attached, or 0. */
    val palettePresented: Long get() = renderer?.palettePresented ?: 0L

    /** The active bindings currently serving this surface. */
    val activeBindings: List<ViewComponentBinding<*>> get() = components

    fun addStateListener(listener: () -> Unit) {
        stateListeners += listener
    }

    fun removeStateListener(listener: () -> Unit) {
        stateListeners -= listener
    }

    private fun notifyStateChanged() {
        for (listener in stateListeners.toList()) listener()
    }

    /** Whether any node in the retained tree matches [check]. */
    fun shows(check: (props: Any) -> Boolean): Boolean {
        fun within(nodes: List<ViewNode>): Boolean = nodes.any { check(it.props) || within(it.children) }
        return renderer?.store?.let { within(it.roots) } ?: false
    }

    private val listener = MountListener { event ->
        post {
            if (event.mount == mount) heard(event)
            onEvent(event)
        }
    }

    init {
        engine.addListener(listener)
    }

    private fun failTerminally(surfaceProblem: ViewSurfaceProblem) {
        terminalFailure = true
        problem = surfaceProblem
        renderer?.stop()
        renderer = null
        mount?.let(::end)
        mount = null
        notifyStateChanged()
    }

    private fun heard(event: MountEvent) {
        when (event.kind) {
            MountEventKind.Failed, MountEventKind.BlockedFallback -> {
                problem = ViewSurfaceProblem(event.code, event.message)
                if (event.kind == MountEventKind.Failed) {
                    terminalFailure = true
                    mount = null
                    renderer?.stop()
                    renderer = null
                }
                notifyStateChanged()
            }
            MountEventKind.Resumed -> if (!terminalFailure) {
                problem = null
                notifyStateChanged()
            }
            MountEventKind.Disposed -> {
                mount = null
                notifyStateChanged()
            }
            MountEventKind.RendererLost -> renderer?.recover(event.message)
            else -> Unit
        }
    }

    internal fun attach(
        mountAdapter: ViewMountAdapter? = null,
        onFramePending: (() -> Unit)? = null,
    ): ViewSurfaceLease =
        ViewSurfaceLease(this, mountAdapter, onFramePending).also {
            activeLease = it
            activeMountAdapter = mountAdapter
            activeFramePending = onFramePending
        }

    internal class ViewSurfaceLease(
        private val host: PerigeeViewHost,
        private val mountAdapter: ViewMountAdapter?,
        private val onFramePending: (() -> Unit)?,
    ) {
        private var ended = false

        fun offer(surroundings: ViewSurroundings) {
            if (ended || host.activeLease !== this) return
            if (surroundings.environment.width <= 0 || surroundings.environment.height <= 0) return
            if (host.disposed || host.terminalFailure || (host.problem != null && host.mount == null)) return
            host.lastSurroundings = surroundings
            val current = host.renderer ?: run {
                val mount = host.mount ?: host.start(surroundings) ?: return
                val made = ViewSurfaceRenderer(
                    engine = host.engine,
                    mount = mount,
                    components = host.components,
                    post = host.post,
                    onProblem = host::failTerminally,
                    allowance = host.repairAllowance,
                    mountAdapter = mountAdapter,
                    onFramePending = onFramePending,
                )
                host.renderer = made
                made.offer(surroundings)
                made.start()
                host.notifyStateChanged()
                return
            }
            current.offer(surroundings)
        }

        fun end() {
            if (ended) return
            ended = true
            if (host.activeLease === this) {
                host.renderer?.stop()
                host.renderer = null
                host.activeLease = null
                host.activeMountAdapter = null
                host.activeFramePending = null
                host.notifyStateChanged()
            }
        }
    }

    /**
     * Switches control providers on the active mount from the retained [ViewPlatformRegistry].
     * Validates completeness and compatibility BEFORE touching the live surface, pauses new input,
     * drains accepted edits, swaps bindings on the same mount, and rolls back cleanly if takeover fails.
     */
    fun selectDesign(design: String? = null, overrides: Map<String, String> = emptyMap()) {
        check(!disposed) { "view host is disposed" }
        val nextComponents = registry.resolve(engine.components, design, overrides)
        if (nextComponents == components) return
        val nextControls = controlMetrics(nextComponents)
        val nextKey = selectionKeyOf(nextComponents)
        val currentMount = mount
        val prevRenderer = renderer
        val prevDesign = activeDesign
        val prevSurroundings = lastSurroundings
        val nextSurroundings = prevSurroundings?.let { preparedSurroundings(it, nextControls, nextKey) }

        prevRenderer?.pauseInput()
        try {
            prevRenderer?.drainAccepted()
            currentMount?.let { prepare(it, design, nextComponents) }
        } catch (error: Exception) {
            prevRenderer?.resumeInput()
            throw error
        }

        activeDesign = design
        if (currentMount == null || prevRenderer == null) {
            components = nextComponents
            controls = nextControls
            mergedControls = DEFAULT_VIEW_CONTROL_METRICS + nextControls
            selectionKey = nextKey
            notifyStateChanged()
            return
        }

        val prevComponents = components
        val prevControls = controls
        val prevKey = selectionKey
        val adapter = activeMountAdapter
        val framePending = activeFramePending
        prevRenderer.stop()

        components = nextComponents
        controls = nextControls
        mergedControls = DEFAULT_VIEW_CONTROL_METRICS + nextControls
        selectionKey = nextKey
        if (nextSurroundings != null) lastSurroundings = nextSurroundings

        val rollback: (String) -> Unit = rollback@{ reason ->
            if (disposed || mount != currentMount) return@rollback
            activeDesign = prevDesign
            components = prevComponents
            controls = prevControls
            mergedControls = DEFAULT_VIEW_CONTROL_METRICS + prevControls
            selectionKey = prevKey
            val rollbackSurroundings = (lastSurroundings ?: prevSurroundings)?.let {
                preparedSurroundings(it, prevControls, prevKey)
            }
            if (rollbackSurroundings != null) lastSurroundings = rollbackSurroundings
            try {
                prepare(currentMount, prevDesign, prevComponents)
            } catch (error: PerigeeException) {
                failTerminally(ViewSurfaceProblem(error.code.name.lowercase(), error.message.orEmpty()))
                return@rollback
            }
            val restored = ViewSurfaceRenderer(
                engine = engine,
                mount = currentMount,
                components = prevComponents,
                post = post,
                onProblem = ::failTerminally,
                allowance = repairAllowance,
                mountAdapter = adapter,
                onFramePending = framePending,
            )
            renderer = restored
            rollbackSurroundings?.let(restored::offer)
            if (!restored.start()) {
                failTerminally(ViewSurfaceProblem("renderer", reason))
                return@rollback
            }
            notifyStateChanged()
        }

        val takeover = ViewSurfaceRenderer(
            engine = engine,
            mount = currentMount,
            components = nextComponents,
            post = post,
            onProblem = ::failTerminally,
            allowance = repairAllowance,
            mountAdapter = adapter,
            onTakeoverFailed = rollback,
            onFramePending = framePending,
        )
        renderer = takeover
        nextSurroundings?.let(takeover::offer)
        takeover.start()
        notifyStateChanged()
    }

    /** Re-tints all live views immediately for a palette-only change with zero engine relayout. */
    fun applyPaletteOnly(palette: ViewPalette) {
        renderer?.applyPaletteOnly(palette)
    }

    private fun prepare(mount: MountId, design: String?, bindings: List<ViewComponentBinding<*>>) {
        engine.prepareDesign(mount, design, bindings.associate { it.codec.name to it.id })
    }

    private fun preparedSurroundings(
        base: ViewSurroundings,
        nextControls: Map<String, ControlMetrics>,
        nextKey: String,
    ): ViewSurroundings {
        val text = textPort.environment(
            styles = base.text.styles,
            density = base.text.density,
            fontScale = base.text.fontScale,
            typefaces = base.text.typefaces,
            controls = DEFAULT_VIEW_CONTROL_METRICS + nextControls,
            selectionKey = nextKey,
            displayMetrics = base.text.displayMetrics,
        )
        return base.copy(
            environment = base.environment.copy(fontRevision = text.fontRevision, metrics = text.metrics),
            text = text,
        )
    }

    private fun start(surroundings: ViewSurroundings): MountId? = try {
        repairAllowance.reset()
        engine.mount(surface, surroundings.environment, input).also { created ->
            try {
                if (components != registry.select(engine.components)) {
                    prepare(created, activeDesign, components)
                }
                mount = created
            } catch (error: PerigeeException) {
                end(created)
                throw error
            }
        }
    } catch (error: PerigeeException) {
        terminalFailure = true
        problem = ViewSurfaceProblem(error.code.name.lowercase(), error.message.orEmpty())
        notifyStateChanged()
        null
    }

    fun updateInput(value: Any?) {
        try {
            mount?.let { engine.updateInput(it, value) }
        } catch (error: PerigeeException) {
            if (error.code != ErrorCode.NoMount && error.code != ErrorCode.Stopped) throw error
        }
        input = value
    }

    fun confirmHealthy() {
        renderer?.confirmHealthy()
    }

    fun retry() {
        renderer?.stop()
        renderer = null
        mount?.let(::end)
        mount = null
        repairAllowance.reset()
        terminalFailure = false
        problem = null
        notifyStateChanged()
    }

    fun dispose() {
        if (disposed) return
        disposed = true
        renderer?.stop()
        renderer = null
        mount?.let(::end)
        mount = null
        engine.removeListener(listener)
        notifyStateChanged()
    }

    private fun end(mount: MountId) = try {
        engine.dispose(mount)
    } catch (_: PerigeeException) {
        // Already ended on engine side.
    }

    private companion object {
        fun controlMetrics(components: List<ViewComponentBinding<*>>): Map<String, ControlMetrics> =
            components.flatMap { it.metrics.entries }.associate { it.key to it.value }

        fun selectionKeyOf(components: List<ViewComponentBinding<*>>): String =
            components.joinToString(",") { it.id }
    }
}

private val mainThreadHandler by lazy { Handler.createAsync(Looper.getMainLooper()) }

private fun postToMainThread(work: () -> Unit) {
    mainThreadHandler.post(work)
}

/**
 * Detached views kept per control for reuse. Each pool is bounded by its control's
 * [ViewComponentBinding.recycleLimit], and the control clears a view before it is kept.
 */
internal class ViewRecyclePools<V : Any> {
    private val pools = HashMap<ViewComponentBinding<*>, ArrayList<V>>()

    fun take(binding: ViewComponentBinding<*>): V? = pools[binding]?.removeLastOrNull()

    /** Keeps [view] when its pool has room and [recycle] clears it. Returns whether it was kept. */
    fun offer(binding: ViewComponentBinding<*>, view: V, recycle: (V) -> Boolean): Boolean {
        val limit = binding.recycleLimit
        if (limit <= 0) return false
        val pool = pools.getOrPut(binding) { ArrayList(minOf(limit, 16)) }
        if (pool.size >= limit || !recycle(view)) return false
        pool.add(view)
        return true
    }

    fun size(binding: ViewComponentBinding<*>): Int = pools[binding]?.size ?: 0

    fun clear() = pools.clear()
}

/** Shared props that only a View of the node's own can show: decoration, semantics, clip and effects. */
internal fun needsOwnView(s: SharedProps): Boolean =
    s.role != RoleOverride.Auto ||
        s.live != Live.Off ||
        s.hidden ||
        s.group ||
        s.label != null ||
        s.value != null ||
        s.checked != Checked.None ||
        s.selected ||
        s.background != null ||
        s.borderWidth != 0.0 ||
        s.clip ||
        s.opacity < 1.0 ||
        s.elevation > 0.0 ||
        s.shape != dev.perigee.api.ShapeKind.Rect ||
        s.radius != 0.0 ||
        hasPerCornerRadius(s) ||
        s.translateX != 0.0 ||
        s.translateY != 0.0 ||
        s.scaleX != 1.0 ||
        s.scaleY != 1.0 ||
        s.rotation != 0.0 ||
        s.ripple ||
        s.backdropBlur > 0.0 ||
        s.pressedScale != null ||
        s.pressedRadius != null ||
        s.pressedOpacity != null ||
        movesByMotionProps(s)

/**
 * The drawing a container may use for [node] instead of a View, or null when the node needs a
 * View. Asks the node's control, passing the drawing it already has.
 */
internal fun inlineDrawingFor(node: ViewNode): ViewInlineDrawing? {
    val binding = node.binding
    if (!binding.drawsInline || node.children.isNotEmpty() || needsOwnView(node.shared)) return null
    @Suppress("UNCHECKED_CAST")
    return (binding as ViewComponentBinding<Any>).inlineDrawing(node.scope, node.inline)
}

/**
 * Retained Android [View] mount adapter directly driving a [PerigeeCanvasGroup] root.
 * Mutates only touched views and invokes `updatePalette` (`invalidate()`) on palette-only switches.
 * Uses only the public [ViewComponentBinding] hooks, so outside controls get the same recycling and
 * inline drawing as the built-ins.
 */
internal fun isWindowModalNode(node: ViewNode, views: Map<Long, View>): Boolean {
    val view = views[node.id] ?: return false
    return view is PerigeeSheetView || view is PerigeeDialogView
}

/**
 * Collects all window-modal nodes (`@perigee/sheet`, `@perigee/dialog`) in pre-order DFS order so
 * nested modals always appear AFTER their ancestor modal in the surface modal overlay layer.
 */
internal fun collectWindowModalsDfs(
    roots: List<ViewNode>,
    isModal: (ViewNode) -> Boolean,
    out: MutableList<ViewNode> = ArrayList(),
): List<ViewNode> {
    fun walk(nodes: List<ViewNode>) {
        for (i in nodes.indices) {
            val node = nodes[i]
            if (isModal(node)) {
                out.add(node)
            }
            if (node.children.isNotEmpty()) {
                walk(node.children)
            }
        }
    }
    walk(roots)
    return out
}

/** Filters out window-modal children that are portaled into the root modal overlay layer. */
internal fun filterNonModalChildren(
    children: List<ViewNode>,
    isModal: (ViewNode) -> Boolean,
): List<ViewNode> {
    var hasModal = false
    for (i in children.indices) {
        if (isModal(children[i])) {
            hasModal = true
            break
        }
    }
    if (!hasModal) return children
    return children.filterNot(isModal)
}

internal class AndroidViewMountAdapter(
    private val context: Context,
    private val rootGroup: PerigeeCanvasGroup,
    private val modalOverlayGroup: PerigeeCanvasGroup,
) : ViewMountAdapter {
    private val views = HashMap<Long, View>()
    private val pools = ViewRecyclePools<View>()
    private val inlineContainers = HashMap<Long, PerigeeCanvasGroup>()
    private val inlineScratch = ArrayList<ViewInlineDrawing>()

    /** New nodes that animate in as soon as they have a View. */
    private val entering = HashSet<Long>()

    /** Containers with a branch that expands in, whose other children glide out of its way. */
    private val expanding = HashMap<Long, Material3SpringSpec>()

    operator fun get(nodeId: Long): View? = views[nodeId]

    @Suppress("UNCHECKED_CAST")
    private fun bindingOf(node: ViewNode): ViewComponentBinding<Any> = node.binding as ViewComponentBinding<Any>

    private fun acquireView(node: ViewNode): View = pools.take(node.binding) ?: node.binding.createView(context)

    private fun recycleOrDestroy(node: ViewNode, view: View) {
        (view.parent as? ViewGroup)?.removeView(view)
        ViewMotion.clear(view)
        val binding = bindingOf(node)
        binding.destroyView(view, node.scope)
        pools.offer(binding, view, binding::recycleView)
    }

    /** Gives [node] a View of its own, if it has none yet. */
    private fun ensureView(node: ViewNode): View {
        views[node.id]?.let { return it }
        node.inline = null
        val view = acquireView(node)
        views[node.id] = view
        updateView(node, view)
        return view
    }

    override fun onNodeCreated(node: ViewNode) {
        // Its container may draw it inline: wait for layout before creating a View.
        if (node.binding.drawsInline) return
        views[node.id] = acquireView(node)
    }

    override fun onNodeUpdated(node: ViewNode) {
        if (node.inline != null) {
            val container = inlineContainers[node.parent] ?: (views[node.parent] as? PerigeeCanvasGroup)
            val next = if (container?.acceptsInlineChildren == true) inlineDrawingFor(node) else null
            if (container != null && next != null) {
                node.inline = next
                container.invalidateInlineOrDefer()
                return
            }
            // It now needs a View, for example after gaining a role or a background: give its
            // siblings back their Views too, since a container draws all children or none.
            node.inline = null
            if (container != null) {
                val siblings = container.inlineChildren
                inlineContainers.remove(node.parent)
                container.clearInlineChildren()
                if (siblings != null) {
                    for (i in siblings.indices) {
                        ensureView(siblings[i])
                    }
                    container.syncChildNodes(siblings, views, node.rtl, container.layoutRevision)
                } else {
                    ensureView(node)
                }
                return
            }
        }
        val view = views[node.id] ?: return
        updateView(node, view)
    }

    private fun updateView(node: ViewNode, view: View) {
        bindingOf(node).updateView(view, node.scope)
        // Canvas groups style themselves. A control only knows opacity.
        if (view !is PerigeeCanvasGroup) ViewMotion.applyLeafStyle(view, node.shared, node.theme, node.density)
        if (entering.isNotEmpty() && entering.remove(node.id)) {
            ViewMotion.enter(view, node.shared, node.theme, node.density, node.rtl)
        }
    }

    override fun onPresence(changes: ViewPresenceChanges) {
        for (node in changes.entering) {
            entering += node.id
            if (node.shared.motion.enter == PresenceEffect.Expand) {
                expanding[node.parent] = node.presenceSpec(node.shared.motion.enter)
            }
        }
        for (leaving in changes.leaving) {
            val node = leaving.node
            val view = views[node.id] ?: continue
            val container = view.parent as? PerigeeCanvasGroup
            ViewExitSnapshot.start(view, node.shared, node.theme, node.density, node.rtl, leaving.direction)
            if (node.shared.motion.exit == PresenceEffect.Expand) {
                container?.glideNextLayout(node.presenceSpec(node.shared.motion.exit))
            }
        }
    }

    private fun ViewNode.presenceSpec(effect: PresenceEffect): Material3SpringSpec =
        theme.motion.presenceSpec(effect, shared.motion.presenceSpec)

    override fun onNodeEmitterUpdated(node: ViewNode) {
        val view = views[node.id] ?: return
        if (bindingOf(node).updateEmitter(view, node.scope)) return
        onNodeUpdated(node)
    }

    override fun onChildrenShifted(
        parentId: Long,
        parentNode: ViewNode?,
        start: Int,
        count: Int,
        dx: Int,
        dy: Int,
        rtl: Boolean,
        revision: Long,
    ): Boolean {
        val container = if (parentId == VIEW_SURFACE_ROOT) {
            rootGroup
        } else {
            val pNode = parentNode ?: return false
            val pView = views[parentId] ?: return false
            pNode.binding.childContainer(pView) ?: return false
        }
        if (container.hasInlineChildren) {
            container.invalidateInlineOrDefer()
            return true
        }
        return container.shiftChildRangeInPlace(start, count, dx, dy, rtl, revision)
    }

    /** Asks every child for an inline drawing; succeeds only if all of them have one. */
    private fun inlineAll(children: List<ViewNode>): Boolean {
        if (children.isEmpty()) return false
        inlineScratch.clear()
        for (i in children.indices) {
            val drawing = inlineDrawingFor(children[i])
            if (drawing == null) {
                inlineScratch.clear()
                return false
            }
            inlineScratch.add(drawing)
        }
        for (i in children.indices) {
            val child = children[i]
            child.inline = inlineScratch[i]
            views.remove(child.id)?.let { recycleOrDestroy(child, it) }
        }
        inlineScratch.clear()
        return true
    }

    override fun onLayoutUpdated(
        touchedParents: Set<Long>,
        roots: List<ViewNode>,
        nodesById: Map<Long, ViewNode>,
        rootWidth: Int,
        rtl: Boolean,
        revision: Long,
    ) {
        val isModal: (ViewNode) -> Boolean = { node -> isWindowModalNode(node, views) }
        if (VIEW_SURFACE_ROOT in touchedParents) {
            val nonModalRoots = filterNonModalChildren(roots, isModal)
            for (i in nonModalRoots.indices) {
                if (nonModalRoots[i].binding.drawsInline) ensureView(nonModalRoots[i])
            }
            rootGroup.syncChildNodes(nonModalRoots, views, rtl, revision)
        }
        for (parentId in touchedParents) {
            if (parentId == VIEW_SURFACE_ROOT) continue
            val parentNode = nodesById[parentId] ?: continue
            val parentView = views[parentId] ?: continue
            val container = parentNode.binding.childContainer(parentView) ?: continue
            val children = filterNonModalChildren(parentNode.children, isModal)
            if (container.acceptsInlineChildren && inlineAll(children)) {
                inlineContainers[parentId] = container
                container.setInlineChildren(children, rtl, revision)
                continue
            }
            if (container.hasInlineChildren) {
                inlineContainers.remove(parentId)
                container.clearInlineChildren()
            }
            for (i in children.indices) {
                val child = children[i]
                if (child.binding.drawsInline) ensureView(child)
            }
            expanding[parentId]?.let(container::glideNextLayout)
            container.syncChildNodes(children, views, rtl, revision)
        }
        // Portal all window modals (`@perigee/sheet`, `@perigee/dialog`) to the root overlay group
        // in pre-order DFS order so nested modals always span the full window on top of outer modals.
        val modals = collectWindowModalsDfs(roots, isModal)
        if (modals.isNotEmpty() || modalOverlayGroup.childCount > 0) {
            modalOverlayGroup.syncChildNodes(modals, views, rtl, revision)
        }
        entering.clear()
        expanding.clear()
    }

    override fun onPaletteOnlyUpdate(nodes: Collection<ViewNode>) {
        for (node in nodes) {
            val drawing = node.inline
            if (drawing != null) {
                drawing.refreshPalette()
                continue
            }
            val view = views[node.id] ?: continue
            bindingOf(node).updatePalette(view, node.scope)
        }
        rootGroup.invalidate()
        modalOverlayGroup.invalidate()
    }

    override fun onNodeRemoved(node: ViewNode) {
        node.inline = null
        inlineContainers.remove(node.id)
        val view = views.remove(node.id) ?: return
        recycleOrDestroy(node, view)
    }

    override fun onCleared(nodes: List<ViewNode>) {
        for (node in nodes) {
            node.inline = null
            val view = views.remove(node.id) ?: continue
            (view.parent as? ViewGroup)?.removeView(view)
            bindingOf(node).destroyView(view, node.scope)
        }
        rootGroup.removeAllViews()
        modalOverlayGroup.removeAllViews()
        views.clear()
        inlineContainers.clear()
        pools.clear()
    }
}

/**
 * Pure Android [FrameLayout] surface hosting a retained [PerigeeCanvasGroup] tree.
 * Requires zero Compose and zero Material dependencies.
 */
class PerigeeViewSurface @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0,
) : FrameLayout(context, attrs, defStyleAttr) {
    val canvasGroup: PerigeeCanvasGroup = PerigeeCanvasGroup(context)
    val modalOverlayGroup: PerigeeCanvasGroup = PerigeeCanvasGroup(context)

    /**
     * Local priority-ordered back dispatcher bridged automatically by [PerigeeStackView] and
     * [PerigeeSheetView] alongside Android's native `OnBackInvokedDispatcher` (API 33+/34+).
     */
    val backDispatcher: LocalViewBackDispatcher = LocalViewBackDispatcher()

    /**
     * 1×1 transparent sentinel view invalidated strictly when a new engine revision or local
     * palette revision is committed, avoiding permanent `ViewTreeObserver.OnDrawListener` churn
     * and redundant per-frame callbacks during idle, scroll, or unrelated window draws.
     */
    private val frameSentinel: View = object : View(context) {
        init {
            setWillNotDraw(false)
            isClickable = false
            isFocusable = false
            importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
        }

        override fun onDraw(canvas: Canvas) {
            notifyFrameDrawn()
        }
    }

    private val mountAdapter = AndroidViewMountAdapter(context, canvasGroup, modalOverlayGroup)
    private var host: PerigeeViewHost? = null
    private var lease: PerigeeViewHost.ViewSurfaceLease? = null
    private var fallbackFactory: ((ViewSurfaceProblem) -> View)? = null
    private var fallbackView: View? = null
    private var lastInsets: Edges<Int> = Edges(0, 0, 0, 0)
    private var reducedMotion: Boolean = readReducedMotion(context)
    private val appVersion: Pair<String, String> by lazy { readAppVersion(context) }
    private var textStyles: ViewTextStyles = ViewTextStyles.Default
    private var fontScaleOverride: Float? = null
    private var paletteOverride: ViewPalette? = null
    private var lastSystemBarsDark: Boolean? = null
    private var motionObserver: ContentObserver? = null
    private var platformBackBridge: ViewBackRegistration? = null

    private var appPresence: ViewAppPresence? = null
    private var offeredAppState: AppState? = null
    private var offered24Hour: Boolean? = null

    private val hostStateListener: () -> Unit = { syncFallback() }
    private val appPresenceListener: () -> Unit = {
        if (offeredAppState != appState() || offered24Hour != DateFormat.is24HourFormat(context)) {
            offerCurrentSurroundings(width, height)
        }
    }

    init {
        addView(
            canvasGroup,
            LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT),
        )
        addView(
            modalOverlayGroup,
            LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT),
        )
        addView(frameSentinel, LayoutParams(1, 1))
        backDispatcher.onActiveStateChanged = { syncPlatformBackBridge() }
    }

    /** Dispatches a host back press (API 28-32 fallback or programmatic dispatch). */
    fun handleBackPressed(): Boolean = backDispatcher.dispatchBackPress()

    /** Binds this surface to [viewHost] with an optional native [fallback] view builder. */
    fun bind(
        viewHost: PerigeeViewHost,
        styles: ViewTextStyles = ViewTextStyles.Default,
        fallback: ((ViewSurfaceProblem) -> View)? = null,
    ) {
        if (host === viewHost && fallbackFactory === fallback && textStyles == styles) return
        unbind()
        host = viewHost
        textStyles = styles
        fallbackFactory = fallback
        viewHost.addStateListener(hostStateListener)
        if (isAttachedToWindow) {
            startLease()
        }
        syncFallback()
    }

    /** Detaches from the bound [PerigeeViewHost] without disposing the host's mount. */
    fun unbind() {
        lease?.end()
        lease = null
        host?.removeStateListener(hostStateListener)
        host = null
        fallbackFactory = null
        clearFallback()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        registerMotionObserver()
        followAppPresence()
        syncPlatformBackBridge()
        if (host != null && lease == null) {
            startLease()
        }
        syncSystemBarsAppearance()
        requestApplyInsets()
    }

    override fun onDetachedFromWindow() {
        platformBackBridge?.unregister()
        platformBackBridge = null
        unregisterMotionObserver()
        appPresence?.removeListener(appPresenceListener)
        appPresence = null
        lease?.end()
        lease = null
        super.onDetachedFromWindow()
    }

    private fun followAppPresence() {
        val activity = findActivity(context) ?: return
        val presence = ViewAppPresence.of(activity.application)
        // This activity may have started before anyone listened. A stopped one has no visible window.
        if (windowVisibility == View.VISIBLE) presence.onStarted(activity)
        presence.addListener(appPresenceListener)
        appPresence = presence
    }

    /** Without an activity to follow, such as in an overlay window, the app counts as on screen. */
    private fun appState(): AppState = appPresence?.state ?: AppState.Active

    private fun syncPlatformBackBridge() {
        val wantBridge = isAttachedToWindow && backDispatcher.hasActiveCallback
        if (!wantBridge) {
            platformBackBridge?.unregister()
            platformBackBridge = null
            return
        }
        if (platformBackBridge == null) {
            platformBackBridge = registerSurfacePlatformBackBridge(this, backDispatcher)
        }
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        offerCurrentSurroundings(w, h)
    }

    override fun onApplyWindowInsets(insets: WindowInsets): WindowInsets {
        lastInsets = extractInsets(insets, isRtlLayout())
        offerCurrentSurroundings(width, height)
        return super.onApplyWindowInsets(insets)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        offerCurrentSurroundings(width, height)
    }

    /** Overrides the system font scale for testing/benchmarking and re-offers surroundings. */
    fun setFontScaleOverride(scale: Float?) {
        if (fontScaleOverride == scale) return
        fontScaleOverride = scale
        offerCurrentSurroundings(width, height)
    }

    /**
     * Overrides the resolved system [ViewPalette] (or pass `null` to follow system theme again)
     * and re-offers surroundings through the real local palette fast path without engine layout.
     */
    fun setPaletteOverride(palette: ViewPalette?) {
        if (paletteOverride == palette) return
        paletteOverride = palette
        offerCurrentSurroundings(width, height)
    }

    private fun notifyFrameDrawn() {
        val activeRenderer = host?.renderer ?: return
        val rev = activeRenderer.store.revision
        val pRev = activeRenderer.paletteRevision
        if (rev > 0L || pRev > 0L) {
            activeRenderer.onDrawn(rev, pRev)
        }
    }

    private fun startLease() {
        val activeHost = host ?: return
        lease = activeHost.attach(mountAdapter) {
            syncSystemBarsAppearance()
            frameSentinel.invalidate()
        }
        if (width > 0 && height > 0) {
            offerCurrentSurroundings(width, height)
        }
        syncSystemBarsAppearance()
    }

    /**
     * Synchronizes Android status & navigation bar icon contrast (`APPEARANCE_LIGHT_STATUS_BARS` /
     * `APPEARANCE_LIGHT_NAVIGATION_BARS`) with the root surface's effective polarity (honoring
     * in-app `ui.Theme` dark/light overrides even when opposite to the OS night mode).
     */
    private fun syncSystemBarsAppearance() {
        val store = host?.renderer?.store ?: return
        val fallbackDark = store.palette?.dark ?: (paletteOverride ?: ViewPalette.fromContext(context)).dark
        val dark = resolveEffectiveRootDark(store.roots, fallbackDark)
        if (lastSystemBarsDark == dark) return
        val window = findActivity(context)?.window ?: return
        lastSystemBarsDark = dark
        applySystemBarsAppearance(window, darkContent = dark)
    }

    private fun offerCurrentSurroundings(w: Int, h: Int) {
        val activeHost = host ?: return
        val activeLease = lease ?: return
        if (w <= 0 || h <= 0) return
        val dm = resources.displayMetrics
        val config = resources.configuration
        val rtl = isRtlLayout()
        val contrast = hostContrast(context)
        val palette = paletteOverride ?: ViewPalette.fromContext(context)
        val mergedControls = activeHost.mergedControls
        val effectiveFontScale = fontScaleOverride ?: config.fontScale
        val textEnv = activeHost.textPort.environment(
            styles = textStyles,
            density = dm.density,
            fontScale = effectiveFontScale,
            typefaces = emptyList(),
            controls = mergedControls,
            selectionKey = activeHost.selectionKey,
            displayMetrics = if (fontScaleOverride != null) null else dm,
        )
        val themeRevision = activeHost.themeClock.nextFor(palette)
        activeHost.themeClock.commit(palette, themeRevision)
        val locale = if (config.locales.isEmpty) "en" else config.locales[0].toLanguageTag()
        val appState = appState()
        val is24Hour = DateFormat.is24HourFormat(context)
        offeredAppState = appState
        offered24Hour = is24Hour
        val environment = Environment(
            width = w,
            height = h,
            insets = lastInsets,
            density = dm.density,
            fontScale = effectiveFontScale,
            locale = locale,
            rtl = rtl,
            contrast = contrast,
            reducedMotion = reducedMotion,
            reducedTransparency = false,
            differentiateWithoutColor = false,
            fontRevision = textEnv.fontRevision,
            themeRevision = themeRevision,
            metrics = textEnv.metrics,
            dark = palette.dark,
            appVersionName = appVersion.first,
            appVersionBuild = appVersion.second,
            appState = appState,
            is24Hour = is24Hour,
        )
        activeLease.offer(ViewSurroundings(environment, palette, textEnv))
    }

    private fun syncFallback() {
        val currentProblem = host?.problem
        if (currentProblem == null) {
            clearFallback()
            canvasGroup.visibility = View.VISIBLE
            modalOverlayGroup.visibility = View.VISIBLE
            return
        }
        canvasGroup.visibility = View.GONE
        modalOverlayGroup.visibility = View.GONE
        clearFallback()
        fallbackFactory?.invoke(currentProblem)?.let { view ->
            fallbackView = view
            addView(view, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        }
    }

    private fun clearFallback() {
        fallbackView?.let(::removeView)
        fallbackView = null
    }

    private fun isRtlLayout(): Boolean =
        resources.configuration.layoutDirection == View.LAYOUT_DIRECTION_RTL

    private fun registerMotionObserver() {
        if (motionObserver != null) return
        val observer = object : ContentObserver(mainThreadHandler) {
            override fun onChange(selfChange: Boolean) {
                val next = readReducedMotion(context)
                if (next != reducedMotion) {
                    reducedMotion = next
                    offerCurrentSurroundings(width, height)
                }
            }
        }
        motionObserver = observer
        runCatching {
            val uri = Settings.Global.getUriFor(Settings.Global.ANIMATOR_DURATION_SCALE)
            context.contentResolver.registerContentObserver(uri, false, observer)
        }
    }

    private fun unregisterMotionObserver() {
        motionObserver?.let { observer ->
            runCatching { context.contentResolver.unregisterContentObserver(observer) }
        }
        motionObserver = null
    }

    companion object {
        private fun readReducedMotion(context: Context): Boolean = runCatching {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
        }.getOrDefault(false)

        private fun extractInsets(insets: WindowInsets, rtl: Boolean): Edges<Int> {
            return if (Build.VERSION.SDK_INT >= 30) {
                val bars = insets.getInsets(
                    WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout(),
                )
                Edges(
                    start = if (rtl) bars.right else bars.left,
                    top = bars.top,
                    end = if (rtl) bars.left else bars.right,
                    bottom = bars.bottom,
                )
            } else {
                @Suppress("DEPRECATION")
                val left = insets.systemWindowInsetLeft
                @Suppress("DEPRECATION")
                val top = insets.systemWindowInsetTop
                @Suppress("DEPRECATION")
                val right = insets.systemWindowInsetRight
                @Suppress("DEPRECATION")
                val bottom = insets.systemWindowInsetBottom
                Edges(
                    start = if (rtl) right else left,
                    top = top,
                    end = if (rtl) left else right,
                    bottom = bottom,
                )
            }
        }
    }
}

/**
 * Resolves the effective dark/light polarity of the mounted root surface tree, inspecting the
 * root node (and single-child root wrappers up to 3 levels) for an explicit `ColorRole.Surface`
 * override before falling back to [fallbackDark].
 */
internal fun resolveEffectiveRootDark(roots: List<ViewNode>, fallbackDark: Boolean): Boolean {
    var current = roots.firstOrNull()
    var depth = 0
    while (current != null && depth < 4) {
        if (current.theme.overrides(dev.perigee.api.ColorRole.Surface)) {
            return current.theme.isEffectiveDark()
        }
        current = if (current.children.size == 1) current.children[0] else null
        depth += 1
    }
    return roots.firstOrNull()?.theme?.isEffectiveDark() ?: fallbackDark
}

internal fun readAppVersion(context: Context): Pair<String, String> = runCatching {
    val pm = context.packageManager
    val info = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        pm.getPackageInfo(context.packageName, android.content.pm.PackageManager.PackageInfoFlags.of(0))
    } else {
        @Suppress("DEPRECATION")
        pm.getPackageInfo(context.packageName, 0)
    }
    val name = info.versionName?.trim().orEmpty()
    val build = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        info.longVersionCode.toString()
    } else {
        @Suppress("DEPRECATION")
        info.versionCode.toString()
    }
    name to build
}.getOrDefault("" to "")

internal fun findActivity(context: Context?): Activity? {
    var cur = context
    while (cur is ContextWrapper) {
        if (cur is Activity) return cur
        cur = cur.baseContext
    }
    return cur as? Activity
}

/**
 * Updates status & navigation bar icon appearance on [window]: dark surfaces request light icons
 * (clearing `APPEARANCE_LIGHT_*`), light surfaces request dark icons (setting `APPEARANCE_LIGHT_*`).
 */
internal fun applySystemBarsAppearance(window: Window, darkContent: Boolean) {
    val lightBars = !darkContent
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        val mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
            WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        val appearance = if (lightBars) mask else 0
        window.insetsController?.setSystemBarsAppearance(appearance, mask)
    } else {
        @Suppress("DEPRECATION")
        val decor = window.decorView
        @Suppress("DEPRECATION")
        var flags = decor.systemUiVisibility
        @Suppress("DEPRECATION")
        val mask = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
        flags = if (lightBars) flags or mask else flags and mask.inv()
        @Suppress("DEPRECATION")
        decor.systemUiVisibility = flags
    }
}
