package dev.perigee.view

import android.content.Context
import android.view.View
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
import dev.perigee.api.MountEvent
import dev.perigee.api.MountId
import dev.perigee.api.MountListener
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.api.PropValue
import dev.perigee.api.SchemaException
import dev.perigee.api.Target
import dev.perigee.api.ToEngine

/** Test component matching the engine's vector suite (`@test/pad`). */
internal data class PadProps(val fields: Map<Int, PropValue> = emptyMap())

internal object PadCodec : ComponentCodec<PadProps> {
    override val name = "@test/pad"
    override val version = "1.0"
    override val fingerprint = 1L
    override val initial = PadProps()
    override fun set(props: PadProps, id: Int, value: PropValue) =
        if (id == 99) throw SchemaException("no") else PadProps(props.fields + (id to value))
    override fun reset(props: PadProps, id: Int) = PadProps(props.fields - id)
}

internal class PadViewBinding(val journal: MutableList<String> = ArrayList()) : ViewComponentBinding<PadProps> {
    override val codec = PadCodec
    override val id = "@test/pad-control"
    override val design = "@test/design"
    override val behaviors = emptyList<String>()
    var onConnect: (ViewNodeScope<PadProps>) -> Unit = {}
    var onDisconnect: (ViewNodeScope<PadProps>) -> Unit = {}

    override fun createView(context: Context): View = View(context)
    override fun updateView(view: View, node: ViewNodeScope<PadProps>) = Unit
    override fun connect(node: ViewNodeScope<PadProps>) {
        onConnect(node)
        journal += "connect ${node.nodeId}"
    }
    override fun reset(node: ViewNodeScope<PadProps>) {
        journal += "reset ${node.nodeId}"
    }
    override fun disconnect(node: ViewNodeScope<PadProps>) {
        onDisconnect(node)
        journal += "disconnect ${node.nodeId}"
    }
}

internal class TestViewPlugin(private vararg val bindings: ViewComponentBinding<*>) : PerigeeViewPlugin {
    override val id: String = "@test/view-plugin"
    override fun register(registrar: ViewPlatformRegistrar) = bindings.forEach(registrar::component)
}

internal val VECTOR_COMPONENT_CHOICES: List<ComponentChoice> = listOf(
    ComponentChoice("@perigee/button", ViewBuiltinsPlugin.BUTTON),
    ComponentChoice("@perigee/scroll", ViewBuiltinsPlugin.SCROLL),
    ComponentChoice("@perigee/text", ViewBuiltinsPlugin.TEXT),
    ComponentChoice("@perigee/view", ViewBuiltinsPlugin.VIEW),
    ComponentChoice("@test/pad", "@test/pad-control"),
)

internal fun vectorRegistry(pad: PadViewBinding = PadViewBinding()): ViewPlatformRegistry =
    ViewPlatformRegistry(listOf(ViewBuiltinsPlugin(), TestViewPlugin(pad)), design = ViewBuiltinsPlugin.DESIGN)

/** In-memory fake [PerigeeEngine] with zero BoltFFI dependencies. */
internal class FakeViewEngine(
    override val components: List<ComponentChoice> = VECTOR_COMPONENT_CHOICES,
) : PerigeeEngine {
    val sent = ArrayList<ToEngine>()
    val listeners = ArrayList<Pair<Target, MessageListener>>()
    var nextAttachment = 1L
    var onSend: (ToEngine) -> Unit = {}
    var attachError: PerigeeException? = null
    var failAttachOnAttempt: Int? = null
    private var attachAttempts = 0

    val prepared = ArrayList<Pair<String?, Map<String, String>>>()
    var prepareError: PerigeeException? = null
    var inputError: PerigeeException? = null
    val mountListeners = ArrayList<MountListener>()
    val disposedMounts = ArrayList<MountId>()
    val memoryPressures = ArrayList<MemoryPressure>()
    val revokedGrants = ArrayList<String>()
    override fun revokeGrant(grant: String) { revokedGrants += grant }

    val replies: List<ToEngine>
        get() = sent.filter {
            it !is ToEngine.Surroundings && (it as? ToEngine.Control)?.kind != ControlKind.Attach
        }

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        attachAttempts += 1
        attachError?.let { throw it }
        if (failAttachOnAttempt == attachAttempts) {
            throw PerigeeException(ErrorCode.Unavailable, "simulated takeover failure")
        }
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

    override fun loadBundle(targeting: Map<String, String>): String = ""
    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean): MountId =
        MountId(surface, 1)

    override fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>) {
        prepareError?.let { throw it }
        prepared += design to overrides
    }

    override fun updateInput(mount: MountId, value: Any?) {
        inputError?.let { throw it }
    }

    override fun dispose(mount: MountId) {
        disposedMounts += mount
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

    fun emitMountEvent(event: MountEvent) {
        mountListeners.toList().forEach { it.onMountEvent(event) }
    }

    override fun close() = Unit
}

private val VECTOR_BUTTON_METRICS = listOf("filled", "outlined", "plain", "tonal").associate {
    "button.$it" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 58f, 40f)
}

internal fun testSurroundings(
    width: Int = 400,
    height: Int = 800,
    theme: Int = 0,
    rtl: Boolean = false,
    density: Float = 1f,
    palette: ViewPalette = ViewPalette.Light,
    port: ViewTextPort = ViewTextPort.headless(),
    controls: Map<String, ControlMetrics> = VECTOR_BUTTON_METRICS,
): ViewSurroundings {
    val text = port.environment(
        styles = ViewTextStyles.Default,
        density = density,
        fontScale = 1f,
        typefaces = emptyList(),
        controls = controls,
    )
    val environment = Environment(
        width = width,
        height = height,
        insets = Edges(0, 0, 0, 0),
        density = density,
        fontScale = 1f,
        locale = "en",
        rtl = rtl,
        contrast = Contrast.Standard,
        reducedMotion = false,
        reducedTransparency = false,
        differentiateWithoutColor = false,
        fontRevision = 0,
        themeRevision = theme,
        metrics = text.metrics,
    )
    return ViewSurroundings(environment, palette, text)
}
