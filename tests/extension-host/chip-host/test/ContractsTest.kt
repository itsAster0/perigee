package dev.example.chiphost

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import dev.example.chips.generated.ChipCodec
import dev.example.chips.generated.ChipIcon
import dev.example.chips.generated.ChipProps
import dev.perigee.api.*
import dev.perigee.app.plugins
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.TextProps
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.NodeScope
import dev.perigee.compose.PerigeePlugin
import dev.perigee.compose.PlatformRegistrar
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceReplay
import java.io.File
import kotlin.test.*

/** Check the host's actual generated registry against the independently generated contracts. */
@Suppress("UNCHECKED_CAST")
class ContractsTest {
    private val registry = PlatformRegistry(plugins())
    private val root = generateSequence(File("").absoluteFile) { it.parentFile }
        .first { File(it, "tests/vectors").isDirectory }

    @Test fun compatibility() {
        val contracts = listOf("crates/perigee-builtins", "tests/external-plugin").flatMap { module ->
            val file = File(root, "$module/generated/fixtures/providers.json")
            (Json(file.readText()).value() as Map<String, List<Map<String, Any>>>).getValue("cases")
        }.associateBy { it["component"] }
        assertEquals(contracts.keys, registry.controls.map { it.component }.toSet())
        for (control in registry.controls) {
            val contract = contracts.getValue(control.component)
            fun matches(provider: Map<String, Any>) =
                provider["fingerprint"] == "%016x".format(control.fingerprint) &&
                    provider["behaviors"] == control.behaviors.sorted() &&
                    provider["variants"] == control.variants
            val accepted = contract["accepted"] as List<Map<String, Any>>
            assertTrue(accepted.any(::matches), control.id)
            for (bad in contract["refused"] as List<Map<String, Any>>) {
                assertFalse(matches(bad.getValue("provider") as Map<String, Any>), bad["why"].toString())
            }
        }
    }

    @Test fun rendererSessions() {
        val sessionChoices = listOf(
            ComponentChoice("@perigee/button", "@perigee/material-button"),
            ComponentChoice("@perigee/scroll", "@perigee/compose-scroll"),
            ComponentChoice("@perigee/text", "@perigee/compose-text"),
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@test/pad", TestPadBinding.id),
        )
        val sessionRegistry = PlatformRegistry(plugins() + TestPadPlugin)
        val kindByControl = sessionChoices.withIndex().associate { (i, c) -> c.control!! to (i + 1.0) }
        for (session in Json.vectors("sessions.json")) {
            val engine = RecordingEngine(sessionChoices)
            val replay = SurfaceReplay(engine, sessionRegistry)
            for ((index, step) in (session["steps"] as List<Map<String, Any?>>).withIndex()) {
                val (kind, value) = step.entries.single()
                val where = "${session["name"]}, step $index: $kind"
                when (kind) {
                    "attach" -> {
                        if (replay.revision > 0) {
                            // The engine also copes without this goodbye, so the recording has none.
                            replay.detach()
                            engine.sent.clear()
                            replay.attach(sessionEnvironment(width = 800, height = 400))
                        } else {
                            replay.attach(sessionEnvironment())
                        }
                    }
                    "engine" -> {
                        engine.deliver(bytes(value as String))
                        replay.drain()
                    }
                    "environment" -> {
                        val night = SurfaceReplay.DEFAULT_PALETTE.copy(dark = true)
                        replay.offer(sessionEnvironment(theme = 1), night)
                    }
                    "press" -> replay.emit(3L, ButtonCodec.onPress())
                    "tap" -> replay.emit(4L, EventPayload.of(1, 1 to 5.0, 2 to 5.0))
                    "healthy" -> replay.confirmHealthy()
                    "nodes" -> {
                        val actual = replay.nodes().map { node ->
                            val text = when (val props = node.props) {
                                is TextProps -> props.text.plain
                                is ButtonProps -> props.label
                                else -> null
                            }
                            mapOf<String, Any?>(
                                "id" to node.id.toDouble(),
                                "kind" to kindByControl.getValue(node.controlId),
                                "parent" to node.parent?.toDouble(),
                                "props" to text?.let { mapOf("1" to mapOf("str" to it)) }.orEmpty(),
                                "binding_gen" to node.binding.generation.toDouble(),
                                "events" to node.binding.events.toDouble(),
                                "rect" to with(node.rect) { listOf(x, y, width, height).map(Int::toDouble) },
                                "content" to node.content?.let { listOf(it.width.toDouble(), it.height.toDouble()) },
                                "measure_rev" to node.measureRev?.toDouble(),
                            )
                        }
                        assertEquals(value, actual, where)
                    }
                    "ack", "resync" -> {}
                    "lost", "tell" -> continue
                    else -> error(where)
                }
                if (kind == "engine" || kind == "nodes") continue
                val expected = value as? List<String> ?: listOf(value as String)
                assertEquals(expected, engine.sent.map { hex(Protocol.encode(it)) }, where)
                engine.sent.clear()
            }
            assertEquals(emptyList<ToEngine>(), engine.sent)
            assertEquals(emptyList(), replay.problems)
        }
    }

    @Test fun chipLifecycleThroughRealRenderer() {
        val journal = ArrayList<String>()
        val wrappedPlugins = plugins().map { plugin ->
            if (plugin.id != "@example/chips") plugin
            else object : PerigeePlugin {
                override val id = plugin.id
                override fun register(registrar: PlatformRegistrar) {
                    plugin.register(object : PlatformRegistrar {
                        override fun component(binding: ComponentBinding<*>) {
                            registrar.component(SpyBinding(binding as ComponentBinding<Any>, journal))
                        }
                    })
                }
            }
        }
        val choices = listOf(
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@example/chip", "@example/material-chip"),
        )
        val engine = RecordingEngine(choices)
        val replay = SurfaceReplay(engine, PlatformRegistry(wrappedPlugins))
        val target = Target(1, 1, 1)

        // Attach and create a root view + @example/chip node.
        replay.attach(sessionEnvironment())
        engine.sent.clear()
        val rect = PxRect(0, 0, 120, 48)
        replay.deliver(
            ToRenderer.Snapshot(
                target, revision = 1, environment = 1,
                nodes = listOf(
                    NodeRecord(1, kind = 1, parent = null, props = emptyMap(), binding = Binding.None, rect = rect, content = null),
                    NodeRecord(2, kind = 2, parent = 1, props = emptyMap(), binding = Binding.None, rect = rect, content = null),
                ),
            ),
        )
        assertEquals(listOf("connect 2"), journal)
        assertEquals(ChipCodec.initial, replay.node(2)?.props)
        assertEquals(listOf<ToEngine>(ToEngine.Ack(target, 1)), engine.sent)
        engine.sent.clear()

        // Set props (label + icon) and bind ON_PRESS.
        replay.deliver(
            ToRenderer.Batch(
                target, base = 1, revision = 2, environment = 1,
                ops = listOf(
                    Op.Set(2, mapOf(1 to PropValue.Str("Add card"), 2 to PropValue.Choice(1))),
                    Op.Bind(2, Binding(generation = 1, events = 1 shl (ChipCodec.ON_PRESS - 1))),
                ),
            ),
        )
        assertEquals(ChipProps(label = "Add card", icon = ChipIcon.Check), replay.node(2)?.props)
        assertEquals(listOf("connect 2", "reset 2"), journal)
        engine.sent.clear()

        // Emit press through the real node's Emitter.
        replay.emit(2L, ChipCodec.onPress())
        assertEquals(
            listOf<ToEngine>(ToEngine.Event(target, 2, 1, 2, ChipCodec.ON_PRESS, 1, emptyMap())),
            engine.sent,
        )
        engine.sent.clear()

        // Reset props back to defaults and rebind to generation 2.
        replay.deliver(
            ToRenderer.Batch(
                target, base = 2, revision = 3, environment = 1,
                ops = listOf(
                    Op.Reset(2, 1),
                    Op.Reset(2, 2),
                    Op.Bind(2, Binding(generation = 2, events = 1 shl (ChipCodec.ON_PRESS - 1))),
                ),
            ),
        )
        assertEquals(ChipCodec.initial, replay.node(2)?.props)
        assertEquals(listOf("connect 2", "reset 2", "reset 2"), journal)
        engine.sent.clear()

        replay.emit(2L, ChipCodec.onPress())
        assertEquals(
            listOf<ToEngine>(ToEngine.Event(target, 2, 2, 3, ChipCodec.ON_PRESS, 2, emptyMap())),
            engine.sent,
        )
        engine.sent.clear()

        // Remove the chip node and confirm disconnect lifecycle ran cleanly.
        replay.deliver(
            ToRenderer.Batch(
                target, base = 3, revision = 4, environment = 1,
                ops = listOf(Op.Remove(2)),
            ),
        )
        assertNull(replay.node(2))
        assertEquals(listOf("connect 2", "reset 2", "reset 2", "disconnect 2"), journal)
        assertEquals(listOf<ToEngine>(ToEngine.Ack(target, 4)), engine.sent)
        assertEquals(emptyList(), replay.problems)
        replay.detach()
    }
}

private fun sessionEnvironment(width: Int = 400, height: Int = 800, theme: Int = 0): Environment {
    val controls = listOf("filled", "outlined", "plain", "tonal").associate {
        "button.$it" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 58f, 40f)
    }
    return Environment(
        width = width, height = height, insets = Edges(0, 0, 0, 0),
        density = 1f, fontScale = 1f, locale = "en", rtl = false,
        contrast = Contrast.Standard, reducedMotion = false, reducedTransparency = false,
        differentiateWithoutColor = false, fontRevision = 0, themeRevision = theme,
        metrics = Metrics(1, controls),
    )
}

private class RecordingEngine(override val components: List<ComponentChoice>) : PerigeeEngine {
    val sent = ArrayList<ToEngine>()
    private val listeners = ArrayList<MessageListener>()
    private var nextAttachment = 1L

    fun deliver(bytes: ByteArray) = listeners.last().onMessage(bytes)

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val target = Target(mount.surface, mount.generation, nextAttachment++)
        listeners += listener
        var live = true
        fun send(message: ToEngine) {
            if (!live) throw PerigeeException(ErrorCode.Retired, "detached")
            sent += message
        }
        send(ToEngine.Control(target, ControlKind.Attach, 0))
        return object : Attachment {
            override val target = target
            override fun environment(revision: Long, environment: Environment) =
                send(ToEngine.Surroundings(target, revision, environment))
            override fun event(
                node: Long, bindingGeneration: Int, observed: Long, sequence: Long, payload: EventPayload,
            ) = send(ToEngine.Event(target, node, bindingGeneration, observed, payload.event, sequence, payload.fields))
            override fun islandReport(
                node: Long, environment: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
            ) = send(ToEngine.IslandReport(target, node, environment, measureRev, sequence, widthPx, heightPx))
            override fun ack(revision: Long) = send(ToEngine.Ack(target, revision))
            override fun resync(seen: Long) = send(ToEngine.Control(target, ControlKind.Resync, seen))
            override fun confirmHealthy(seen: Long) = send(ToEngine.Control(target, ControlKind.ConfirmHealthy, seen))
            override fun detach() {
                send(ToEngine.Control(target, ControlKind.Detach, 0))
                live = false
            }
        }
    }

    override fun loadBundle(targeting: Map<String, String>) = ""
    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean) = MountId(surface, 1)
    override fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>) = Unit
    override fun updateInput(mount: MountId, value: Any?) = Unit
    override fun dispose(mount: MountId) = Unit
    override fun addListener(listener: MountListener) = Unit
    override fun removeListener(listener: MountListener) = Unit
    override fun close() = Unit
}

private data class TestPadProps(val fields: Map<Int, PropValue> = emptyMap())

private object TestPadCodec : ComponentCodec<TestPadProps> {
    override val name = "@test/pad"
    override val version = "1.0"
    override val fingerprint = 1L
    override val initial = TestPadProps()
    override fun set(props: TestPadProps, id: Int, value: PropValue) = TestPadProps(props.fields + (id to value))
    override fun reset(props: TestPadProps, id: Int) = TestPadProps(props.fields - id)
}

private object TestPadBinding : ComponentBinding<TestPadProps> {
    override val codec = TestPadCodec
    override val id = "@test/pad-control"
    override val design = "@test/design"
    override val behaviors = emptyList<String>()

    @Composable
    override fun Render(node: NodeScope<TestPadProps>, modifier: Modifier) = Unit
}

private object TestPadPlugin : PerigeePlugin {
    override val id = "@test/pad-plugin"
    override fun register(registrar: PlatformRegistrar) = registrar.component(TestPadBinding)
}

private class SpyBinding<P : Any>(
    private val inner: ComponentBinding<P>,
    private val journal: MutableList<String>,
) : ComponentBinding<P> by inner {
    override fun connect(node: NodeScope<P>) {
        journal += "connect ${node.id}"
        inner.connect(node)
    }

    override fun reset(node: NodeScope<P>) {
        journal += "reset ${node.id}"
        inner.reset(node)
    }

    override fun disconnect(node: NodeScope<P>) {
        journal += "disconnect ${node.id}"
        inner.disconnect(node)
    }
}
