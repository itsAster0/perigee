package dev.perigee.compose

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Density
import dev.perigee.api.Binding
import dev.perigee.api.Environment
import dev.perigee.api.EventPayload
import dev.perigee.api.MountId
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PxRect
import dev.perigee.api.PxSize
import dev.perigee.api.SharedProps
import dev.perigee.api.ToRenderer
import java.lang.reflect.Proxy

/** Read-only snapshot of one rendered node, for headless renderer contract tests. */
data class RenderedNode(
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
)

/**
 * Public headless test seam that drives the real Compose renderer ([SurfaceRenderer] + [NodeStore])
 * against a [PerigeeEngine] and [PlatformRegistry] without exposing mutable renderer internals.
 */
class SurfaceReplay(
    engine: PerigeeEngine,
    registry: PlatformRegistry,
    mount: MountId = MountId(1, 1),
) {
    private val waiting = ArrayDeque<() -> Unit>()
    private val components = registry.select(engine.components)
    private val allowance = RepairAllowance()
    private val _problems = ArrayList<SurfaceProblem>()
    private val renderer = SurfaceRenderer(
        engine, mount, components, { waiting += it }, { _problems += it }, allowance,
    )

    val revision: Long get() = renderer.store.revision
    val presented: Long get() = renderer.presented
    val palette: HostPalette? get() = renderer.store.palette
    val problems: List<SurfaceProblem> get() = _problems.toList()

    /** Starts a fresh attachment with [surroundings]. */
    fun attach(surroundings: Surroundings) {
        renderer.offer(surroundings)
        renderer.start()
    }

    /** Starts a fresh attachment from a plain [Environment] and optional [palette]. */
    fun attach(environment: Environment, palette: HostPalette = DEFAULT_PALETTE) {
        attach(headlessSurroundings(environment, palette))
    }

    /** Updates the host surroundings offered to the engine. */
    fun offer(surroundings: Surroundings) {
        renderer.offer(surroundings)
    }

    /** Updates the host surroundings offered to the engine from a plain [Environment]. */
    fun offer(environment: Environment, palette: HostPalette = DEFAULT_PALETTE) {
        offer(headlessSurroundings(environment, palette))
    }

    /** Delivers a decoded [ToRenderer] message directly to the current attachment. */
    fun deliver(message: ToRenderer) {
        renderer.receiveForTest(message)
    }

    /** Runs all messages queued from engine wire deliveries onto the main thread in order. */
    fun drain() {
        while (waiting.isNotEmpty()) waiting.removeFirst()()
    }

    /** Emits [payload] from [nodeId]'s current event emitter. */
    fun emit(nodeId: Long, payload: EventPayload) {
        val node = checkNotNull(renderer.store[nodeId]) { "no node $nodeId" }
        node.look.emitter.emit(payload)
    }

    /** Reports an island node's measured pixel dimensions through its [NodeScope]. */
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

    /** Pre-order read-only snapshot of every node currently in the rendered tree. */
    fun nodes(): List<RenderedNode> {
        val all = ArrayList<RenderedNode>()
        fun visit(node: Node, parent: Long?) {
            all += snapshot(node, parent)
            node.look.children.forEach { visit(it, node.id) }
        }
        renderer.store.roots.forEach { visit(it, null) }
        return all
    }

    /** Read-only snapshot of one node by ID, or null if absent. */
    fun node(id: Long): RenderedNode? {
        val node = renderer.store[id] ?: return null
        return snapshot(node, node.parent.takeUnless { it == SURFACE })
    }

    private fun snapshot(node: Node, parent: Long?) = RenderedNode(
        id = node.id,
        controlId = node.binding.id,
        component = node.binding.codec.name,
        parent = parent,
        props = node.look.props,
        shared = node.look.shared,
        binding = node.handlers,
        rect = node.place.rect,
        content = node.place.content,
        measureRev = node.place.measureRev,
    )

    companion object {
        val DEFAULT_PALETTE: HostPalette = HostPalette(
            surface = Color.White, surfaceInk = Color.Black, accent = Color.Blue, accentInk = Color.White,
            critical = Color.Red, criticalInk = Color.White, tonal = Color.Cyan, tonalInk = Color.Black,
            criticalTonal = Color.Magenta, criticalTonalInk = Color.Black, outline = Color.Gray,
            dark = false, highContrast = false,
        )

        private val HEADLESS_STYLES = TextStyles(TextStyle.Default, TextStyle.Default, TextStyle.Default)
        private val HEADLESS_FONTS: FontFamily.Resolver by lazy {
            val type = FontFamily.Resolver::class.java
            Proxy.newProxyInstance(type.classLoader, arrayOf(type)) { _, method, _ ->
                error("headless replay does not resolve fonts (${method.name})")
            } as FontFamily.Resolver
        }

        private fun headlessSurroundings(environment: Environment, palette: HostPalette): Surroundings {
            val text = TextEnvironment(
                styles = HEADLESS_STYLES,
                density = Density(environment.density, environment.fontScale),
                fonts = HEADLESS_FONTS,
                typefaces = emptyList(),
                metrics = environment.metrics,
                fontRevision = environment.fontRevision,
            )
            return Surroundings(environment, palette, text)
        }
    }
}
