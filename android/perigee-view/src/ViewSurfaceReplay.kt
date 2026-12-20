package dev.perigee.view

import dev.perigee.api.Binding
import dev.perigee.api.Environment
import dev.perigee.api.EventPayload
import dev.perigee.api.MountId
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PxRect
import dev.perigee.api.PxSize
import dev.perigee.api.SharedProps
import dev.perigee.api.ToRenderer

/** Read-only snapshot of one rendered View node for headless renderer contract tests. */
data class ViewRenderedNode(
    val id: Long,
    val controlId: String,
    val component: String,
    val parent: Long?,
    val props: Any,
    val shared: SharedProps,
    val binding: Binding,
    val rect: PxRect,
    val content: PxSize?,
    val measureRev: Long? = null,
    val attachment: Long = 0L,
)

/**
 * Headless recording adapter mirroring [AndroidViewMountAdapter]'s incremental View operations and
 * direct [resolveChildBounds] placement so JVM tests verify layout rects, palette-only invalidations,
 * and zero-relayout guarantees deterministically.
 */
internal class RecordingViewMountAdapter : ViewMountAdapter {
    val createdNodes = ArrayList<Long>()
    val updatedNodes = ArrayList<Long>()
    val removedNodes = ArrayList<Long>()
    val paletteUpdates = ArrayList<Long>()
    val placedBounds = LinkedHashMap<Long, PixelBounds>()

    var layoutPassCount: Long = 0L
        private set

    var paletteInvalidateCount: Long = 0L
        private set

    override fun onNodeCreated(node: ViewNode) {
        createdNodes += node.id
    }

    override fun onNodeUpdated(node: ViewNode) {
        updatedNodes += node.id
    }

    override fun onLayoutUpdated(
        touchedParents: Set<Long>,
        roots: List<ViewNode>,
        nodesById: Map<Long, ViewNode>,
        rootWidth: Int,
        rtl: Boolean,
        revision: Long,
    ) {
        layoutPassCount += 1L
        if (VIEW_SURFACE_ROOT in touchedParents) {
            for (root in roots) {
                placedBounds[root.id] = resolveChildBounds(root.place.rect, rootWidth, rtl)
            }
        }
        for (parentId in touchedParents) {
            if (parentId == VIEW_SURFACE_ROOT) continue
            val parent = nodesById[parentId] ?: continue
            val parentWidth = parent.place.rect.width
            for (child in parent.children) {
                placedBounds[child.id] = resolveChildBounds(child.place.rect, parentWidth, rtl)
            }
        }
    }

    override fun onPaletteOnlyUpdate(nodes: Collection<ViewNode>) {
        for (node in nodes) {
            paletteUpdates += node.id
            paletteInvalidateCount += 1L
        }
    }

    override fun onNodeRemoved(node: ViewNode) {
        removedNodes += node.id
        placedBounds.remove(node.id)
    }

    override fun onCleared(nodes: List<ViewNode>) {
        for (node in nodes) {
            removedNodes += node.id
            placedBounds.remove(node.id)
        }
    }
}

/**
 * Public headless test seam driving the real [ViewSurfaceRenderer] + [ViewNodeStore] +
 * [ViewPlatformRegistry] against any [PerigeeEngine] (zero BoltFFI, zero Compose).
 */
class ViewSurfaceReplay(
    engine: PerigeeEngine,
    registry: ViewPlatformRegistry,
    mount: MountId = MountId(1, 1),
    val textPort: ViewTextPort = ViewTextPort.headless(),
) {
    private val waiting = ArrayDeque<() -> Unit>()
    private val components = registry.select(engine.components)
    private val allowance = ViewRepairAllowance()
    private val adapter = RecordingViewMountAdapter()
    private val _problems = ArrayList<ViewSurfaceProblem>()
    private val renderer = ViewSurfaceRenderer(
        engine = engine,
        mount = mount,
        components = components,
        post = { waiting += it },
        onProblem = { _problems += it },
        allowance = allowance,
        mountAdapter = adapter,
    )

    val revision: Long get() = renderer.store.revision
    val presented: Long get() = renderer.presented
    val palette: ViewPalette? get() = renderer.store.palette
    val problems: List<ViewSurfaceProblem> get() = _problems.toList()

    /** Number of layout passes requested on the retained View tree. */
    val relayoutCount: Long get() = renderer.store.relayoutCount

    /** Number of view paint invalidations triggered on the retained View tree. */
    val invalidateCount: Long get() = renderer.store.invalidateCount

    /** Number of palette-only view invalidations performed without relayout. */
    val paletteInvalidateCount: Long get() = adapter.paletteInvalidateCount

    /** Starts a fresh attachment with [surroundings]. */
    fun attach(surroundings: ViewSurroundings) {
        renderer.offer(surroundings)
        renderer.start()
    }

    /** Starts a fresh attachment from a plain [Environment] and optional [palette]. */
    fun attach(environment: Environment, palette: ViewPalette = DEFAULT_PALETTE) {
        attach(headlessSurroundings(environment, palette, textPort))
    }

    /** Updates host surroundings offered to the engine. */
    fun offer(surroundings: ViewSurroundings) {
        renderer.offer(surroundings)
    }

    /** Updates host surroundings offered to the engine from a plain [Environment]. */
    fun offer(environment: Environment, palette: ViewPalette = DEFAULT_PALETTE) {
        offer(headlessSurroundings(environment, palette, textPort))
    }

    /** Applies a host palette-only change directly without requesting engine layout. */
    fun applyPaletteOnly(palette: ViewPalette) {
        renderer.applyPaletteOnly(palette)
    }

    /** Delivers a decoded [ToRenderer] message directly to the current attachment. */
    fun deliver(message: ToRenderer) {
        renderer.receiveForTest(message)
    }

    /** Runs all main-thread callbacks queued by engine wire deliveries in FIFO order. */
    fun drain() {
        while (waiting.isNotEmpty()) waiting.removeFirst()()
    }

    /** Emits [payload] from [nodeId]'s current [ViewEmitter]. */
    fun emit(nodeId: Long, payload: EventPayload) {
        val node = checkNotNull(renderer.store[nodeId]) { "no node $nodeId" }
        node.emitter.emit(payload)
    }

    /** Reports an island node's measured pixel dimensions through its [ViewNodeScope]. */
    fun reportSize(nodeId: Long, widthPx: Int, heightPx: Int) {
        val node = checkNotNull(renderer.store[nodeId]) { "no node $nodeId" }
        node.scope.reportSize(widthPx, heightPx)
    }

    /** Marks the current revision as drawn and confirms health to the engine. */
    fun confirmHealthy() {
        renderer.drawn(renderer.store.revision)
        renderer.confirmHealthy()
    }

    /** Stops the current attachment. */
    fun detach() {
        renderer.stop()
    }

    /** Returns the resolved physical `View.layout(l, t, r, b)` bounds recorded for [nodeId]. */
    fun placedBounds(nodeId: Long): PixelBounds? = adapter.placedBounds[nodeId]

    /** Pre-order read-only snapshot of every node currently in the retained tree. */
    fun nodes(): List<ViewRenderedNode> {
        val all = ArrayList<ViewRenderedNode>()
        fun visit(node: ViewNode, parent: Long?) {
            all += snapshot(node, parent)
            node.children.forEach { visit(it, node.id) }
        }
        renderer.store.roots.forEach { visit(it, null) }
        return all
    }

    /** Read-only snapshot of one node by ID, or null if absent. */
    fun node(id: Long): ViewRenderedNode? {
        val node = renderer.store[id] ?: return null
        return snapshot(node, node.parent.takeUnless { it == VIEW_SURFACE_ROOT })
    }

    private fun snapshot(node: ViewNode, parent: Long?) = ViewRenderedNode(
        id = node.id,
        controlId = node.binding.id,
        component = node.binding.codec.name,
        parent = parent,
        props = node.props,
        shared = node.shared,
        binding = node.handlers,
        rect = node.place.rect,
        content = node.place.content,
        measureRev = node.place.measureRev,
        attachment = node.scope.attachment,
    )

    companion object {
        val DEFAULT_PALETTE: ViewPalette = ViewPalette.Light

        fun headlessSurroundings(
            environment: Environment,
            palette: ViewPalette = DEFAULT_PALETTE,
            port: ViewTextPort = ViewTextPort.headless(),
        ): ViewSurroundings {
            val text = ViewTextEnvironment(
                styles = ViewTextStyles.Default,
                density = environment.density,
                fontScale = environment.fontScale,
                typefaces = emptyList(),
                metrics = environment.metrics,
                fontRevision = environment.fontRevision,
                port = port,
            )
            return ViewSurroundings(environment, palette, text)
        }
    }
}
