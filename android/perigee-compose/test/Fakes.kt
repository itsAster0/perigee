package dev.perigee.compose

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.sp
import dev.perigee.api.Attachment
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ComponentCodec
import dev.perigee.api.Contrast
import dev.perigee.api.ControlKind
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.Environment
import dev.perigee.api.ErrorCode
import dev.perigee.api.EventPayload
import dev.perigee.api.MemoryPressure
import dev.perigee.api.MessageListener
import dev.perigee.api.MountId
import dev.perigee.api.MountListener
import dev.perigee.api.NodeRecord
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.api.PropValue
import dev.perigee.api.SchemaException
import dev.perigee.api.Target
import dev.perigee.api.ToEngine
import dev.perigee.api.ToRenderer
import dev.perigee.builtins.BuiltinsPlatformPlugin
import java.lang.reflect.Proxy

/** Two numbers, and an event that carries two. The same as in the engine's own tests. */
data class PadProps(val fields: Map<Int, PropValue> = emptyMap())

object PadCodec : ComponentCodec<PadProps> {
    override val name = "@test/pad"
    override val version = "1.0"
    override val fingerprint = 1L
    override val initial = PadProps()
    override fun set(props: PadProps, id: Int, value: PropValue) =
        if (id == 99) throw SchemaException("no") else PadProps(props.fields + (id to value))
    override fun reset(props: PadProps, id: Int) = PadProps(props.fields - id)
}

class PadBinding(val journal: MutableList<String> = ArrayList()) : ComponentBinding<PadProps> {
    override val codec = PadCodec
    override val id = "@test/pad-control"
    override val design = "@test/design"
    override val behaviors = emptyList<String>()
    var onConnect: (NodeScope<PadProps>) -> Unit = {}
    var onDisconnect: (NodeScope<PadProps>) -> Unit = {}

    @Composable
    override fun Render(node: NodeScope<PadProps>, modifier: Modifier) = Unit
    override fun connect(node: NodeScope<PadProps>) {
        onConnect(node)
        journal += "connect ${node.id}"
    }
    override fun reset(node: NodeScope<PadProps>) { journal += "reset ${node.id}" }
    override fun disconnect(node: NodeScope<PadProps>) {
        onDisconnect(node)
        journal += "disconnect ${node.id}"
    }
}

class TestPlugin(private vararg val bindings: ComponentBinding<*>) : PerigeePlugin {
    override val id = "@test/plugin"
    override fun register(registrar: PlatformRegistrar) = bindings.forEach(registrar::component)
}

/** The numbers that the engine's tests use. Nothing may draw #2. */
fun components(pad: PadBinding = PadBinding()): List<ComponentBinding<*>> =
    PlatformRegistry(listOf(BuiltinsPlatformPlugin(), TestPlugin(pad))).select(
        listOf(
            ComponentChoice("@perigee/button", "@perigee/material-button"),
            ComponentChoice("@perigee/scroll", "@perigee/compose-scroll"),
            ComponentChoice("@perigee/text", "@perigee/compose-text"),
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@test/pad", pad.id),
        ),
    )

/** Remembers what a renderer sends and lets a test send what it likes. */
class FakeEngine(override val components: List<ComponentChoice> = emptyList()) : PerigeeEngine {
    val sent = ArrayList<ToEngine>()
    val listeners = ArrayList<Pair<Target, MessageListener>>()
    var nextAttachment = 1L
    var onSend: (ToEngine) -> Unit = {}

    /** Without the attach and the environments. */
    val replies get() = sent.filter {
        it !is ToEngine.Surroundings && (it as? ToEngine.Control)?.kind != ControlKind.Attach
    }

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val target = Target(mount.surface, mount.generation, nextAttachment++)
        listeners += target to listener
        var live = true
        fun send(message: ToEngine) {
            if (!live) throw PerigeeException(ErrorCode.Retired, "detached")
            sent += message
            onSend(message)
        }
        send(ToEngine.Control(target, ControlKind.Attach, 0))
        return object : Attachment {
            override val target = target
            override fun environment(revision: Long, environment: Environment) =
                send(ToEngine.Surroundings(target, revision, environment))
            override fun event(
                node: Long, bindingGeneration: Int, observed: Long, sequence: Long, payload: EventPayload,
            ) = send(
                ToEngine.Event(target, node, bindingGeneration, observed, payload.event, sequence, payload.fields),
            )
            override fun islandReport(
                node: Long, environment: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
            ) = send(ToEngine.IslandReport(target, node, environment, measureRev, sequence, widthPx, heightPx))
            override fun ack(revision: Long) = send(ToEngine.Ack(target, revision))
            override fun resync(seen: Long) = send(ToEngine.Control(target, ControlKind.Resync, seen))
            override fun confirmHealthy(seen: Long) =
                send(ToEngine.Control(target, ControlKind.ConfirmHealthy, seen))
            override fun detach() {
                send(ToEngine.Control(target, ControlKind.Detach, 0))
                live = false
            }
        }
    }

    override fun loadBundle(targeting: Map<String, String>) = ""
    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean) = MountId(surface, 1)
    val prepared = mutableListOf<Map<String, String>>()
    val surfaceGrants = mutableListOf<Pair<Int, List<String>>>()
    val revokedGrants = mutableListOf<String>()
    val retiredSessions = mutableListOf<Long>()
    val memoryPressures = mutableListOf<MemoryPressure>()
    var prepareError: PerigeeException? = null
    var inputError: PerigeeException? = null
    val mountListeners = ArrayList<MountListener>()
    override fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>) {
        prepareError?.let { throw it }
        prepared += overrides
    }
    override fun updateInput(mount: MountId, value: Any?) {
        inputError?.let { throw it }
    }
    override fun dispose(mount: MountId) = Unit
    override fun setSurfaceGrants(surface: Int, grants: List<String>) {
        surfaceGrants += surface to grants
    }
    override fun revokeGrant(grant: String) {
        revokedGrants += grant
    }
    override fun retireSession(session: Long) {
        retiredSessions += session
    }
    override fun memoryPressure(level: MemoryPressure) {
        memoryPressures += level
    }
    override fun addListener(listener: MountListener) {
        mountListeners += listener
    }
    override fun removeListener(listener: MountListener) {
        mountListeners -= listener
    }
    fun emitMountEvent(event: dev.perigee.api.MountEvent) {
        mountListeners.toList().forEach { it.onMountEvent(event) }
    }
    override fun close() = Unit
}

/** Nothing here asks it for a font. */
val noFonts: FontFamily.Resolver = FontFamily.Resolver::class.java.let { type ->
    Proxy.newProxyInstance(type.classLoader, arrayOf(type)) { _, method, _ -> error("${method.name} needs a device") }
        as FontFamily.Resolver
}

val styles = TextStyles(
    body = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, letterSpacing = 0.25.sp),
    title = TextStyle(fontSize = 22.sp, lineHeight = 28.sp),
    label = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium),
)

private val BUTTONS = listOf("filled", "outlined", "plain", "tonal").associate {
    "button.$it" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 58f, 40f)
}

val palette = HostPalette(
    surface = Color.White, surfaceInk = Color.Black, accent = Color.Blue, accentInk = Color.White,
    critical = Color.Red, criticalInk = Color.White, tonal = Color.Cyan, tonalInk = Color.Black,
    criticalTonal = Color.Magenta, criticalTonalInk = Color.Black, outline = Color.Gray,
    dark = false, highContrast = false,
)

/** The same as in the engine's own tests. */
fun surroundings(
    width: Int = 400,
    height: Int = 800,
    theme: Int = 0,
    palette: HostPalette = dev.perigee.compose.palette,
    port: ComposeTextPort = ComposeTextPort(noFonts),
): Surroundings {
    val text = port.environment(styles, Density(1f), emptyList(), BUTTONS)
    val environment = Environment(
        width, height, Edges(0, 0, 0, 0), density = 1f, fontScale = 1f, locale = "en", rtl = false,
        contrast = Contrast.Standard, reducedMotion = false, reducedTransparency = false,
        differentiateWithoutColor = false, fontRevision = 0, themeRevision = theme, metrics = text.metrics,
    )
    return Surroundings(environment, palette, text)
}

/** A renderer whose main thread runs only when a test says so. */
class Rig(val engine: FakeEngine = FakeEngine(), val pad: PadBinding = PadBinding()) {
    private val waiting = ArrayDeque<() -> Unit>()
    val problems = ArrayList<SurfaceProblem>()
    internal val renderer = SurfaceRenderer(
        engine, MountId(1, 1), components(pad), { waiting += it }, { problems += it },
    )
    internal val store get() = renderer.store
    val replies get() = engine.replies

    fun start(surroundings: Surroundings = surroundings()) = apply {
        renderer.offer(surroundings)
        renderer.start()
    }

    fun deliver(bytes: ByteArray, attachment: Int = engine.listeners.lastIndex) {
        engine.listeners[attachment].second.onMessage(bytes)
    }

    fun main() { while (waiting.isNotEmpty()) waiting.removeFirst()() }

    internal fun node(id: Long) = checkNotNull(store[id]) { "no node $id" }
}
