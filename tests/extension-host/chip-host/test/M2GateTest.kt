package dev.example.chiphost

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import dev.example.chips.IslandBoxBinding
import dev.example.chips.generated.ChipCodec
import dev.example.chips.generated.ChipProps
import dev.example.chips.generated.IslandBoxCodec
import dev.example.chips.generated.IslandBoxProps
import dev.perigee.api.*
import dev.perigee.app.plugins
import dev.perigee.builtins.generated.*
import dev.perigee.compose.ComponentBinding
import dev.perigee.compose.NodeScope
import dev.perigee.compose.PerigeePlugin
import dev.perigee.compose.PlatformRegistrar
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceReplay
import kotlin.test.*

/**
 * End-to-end M2 Android gate suite using only public `perigee-api` and `perigee-compose` APIs
 * (`SurfaceReplay`, `PlatformRegistry.resolve`, `NodeScope.reportSize`, `ComponentBinding`).
 */
class M2GateTest {
    @Test
    fun externalIslandBoxAsyncSizingPaintStabilityAndBounds() {
        val journal = ArrayList<String>()
        var capturedScope: NodeScope<IslandBoxProps>? = null
        val wrappedPlugins = plugins().map { plugin ->
            if (plugin.id != "@example/chips") plugin
            else object : PerigeePlugin {
                override val id = plugin.id
                override fun register(registrar: PlatformRegistrar) {
                    plugin.register(object : PlatformRegistrar {
                        @Suppress("UNCHECKED_CAST")
                        override fun component(binding: ComponentBinding<*>) {
                            if (binding.codec === IslandBoxCodec) {
                                val island = binding as ComponentBinding<IslandBoxProps>
                                registrar.component(object : ComponentBinding<IslandBoxProps> by island {
                                    override fun connect(node: NodeScope<IslandBoxProps>) {
                                        capturedScope = node
                                        journal += "connect ${node.id} rev=${node.measureRev}"
                                        island.connect(node)
                                    }

                                    override fun reset(node: NodeScope<IslandBoxProps>) {
                                        journal += "reset ${node.id}"
                                        island.reset(node)
                                    }

                                    override fun disconnect(node: NodeScope<IslandBoxProps>) {
                                        journal += "disconnect ${node.id}"
                                        island.disconnect(node)
                                    }
                                })
                            } else {
                                registrar.component(binding)
                            }
                        }
                    })
                }
            }
        }

        val choices = listOf(
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@example/island-box", IslandBoxBinding.id),
        )
        val engine = GateEngine(choices)
        val replay = SurfaceReplay(engine, PlatformRegistry(wrappedPlugins))
        val target = Target(1, 1, 1)
        val rect = PxRect(0, 0, 120, 48)

        replay.attach(gateEnvironment())
        engine.sent.clear()

        // Deliver initial snapshot with an island node carrying measureRev = 5.
        replay.deliver(
            ToRenderer.Snapshot(
                target,
                revision = 1,
                environment = 1,
                nodes = listOf(
                    NodeRecord(1, kind = 1, parent = null, props = emptyMap(), binding = Binding.None, rect = rect, content = null, measureRev = null),
                    NodeRecord(
                        id = 2,
                        kind = 2,
                        parent = 1,
                        props = mapOf(1 to PropValue.Str("External Island"), 3 to PropValue.Whole(1)),
                        binding = Binding(generation = 1, events = 1 shl (IslandBoxCodec.ON_PRESS - 1)),
                        rect = rect,
                        content = null,
                        measureRev = 5L,
                    ),
                ),
            ),
        )
        assertEquals(listOf("connect 2 rev=5"), journal)
        assertEquals(5L, replay.node(2)?.measureRev)
        assertEquals(5L, capturedScope?.measureRev)
        assertEquals(listOf<ToEngine>(ToEngine.Ack(target, 1)), engine.sent)
        engine.sent.clear()

        // Non-island node ignores reportSize completely.
        replay.reportSize(1L, 80, 40)
        assertEquals(emptyList(), engine.sent)

        // Out-of-range sizes are ignored without advancing sequence.
        replay.reportSize(2L, -1, 48)
        replay.reportSize(2L, 120, -5)
        replay.reportSize(2L, 1_000_001, 48)
        replay.reportSize(2L, 120, 1_000_001)
        assertEquals(emptyList(), engine.sent)

        // Valid async size report via SurfaceReplay.reportSize emits exact ToEngine.IslandReport with seq = 1.
        val intrinsic = IslandBoxBinding.measureIntrinsic(replay.node(2)!!.props as IslandBoxProps)
        replay.reportSize(2L, intrinsic.width, intrinsic.height)
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(
                    target = target,
                    node = 2L,
                    environment = 1L,
                    measureRev = 5L,
                    sequence = 1L,
                    widthPx = intrinsic.width,
                    heightPx = intrinsic.height,
                ),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // Second valid measurement increments monotonic sequence to 2 under same envRev & measureRev.
        replay.reportSize(2L, 210, 72)
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, 2L, 1L, 5L, 2L, 210, 72),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // Paint-only accent prop update + palette update preserves measureRev (5), envRev (1), and seq (2 -> 3).
        val darkPalette = SurfaceReplay.DEFAULT_PALETTE.copy(dark = true)
        replay.offer(gateEnvironment(theme = 1), darkPalette)
        engine.sent.clear()
        replay.deliver(
            ToRenderer.Batch(
                target,
                base = 1,
                revision = 2,
                environment = 2,
                ops = listOf(
                    Op.Set(2, mapOf(2 to PropValue.Color(ColorValue.Role(ColorRole.Critical, ColorPart.Fill)))),
                ),
            ),
        )
        assertEquals(5L, replay.node(2)?.measureRev)
        engine.sent.clear()

        replay.reportSize(2L, 215, 76)
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, 2L, 1L, 5L, 3L, 215, 76),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // Advancing measureRev via Op.Place resets sequence to 1 and captures updated envRev = 2.
        replay.deliver(
            ToRenderer.Batch(
                target,
                base = 2,
                revision = 3,
                environment = 2,
                ops = listOf(Op.Place(2, PxRect(0, 0, 215, 76), null, measureRev = 6L)),
            ),
        )
        assertEquals(6L, replay.node(2)?.measureRev)
        engine.sent.clear()

        replay.reportSize(2L, 240, 88)
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, 2L, 2L, 6L, 1L, 240, 88),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // Detach retires the scope so stale/late reportSize calls emit nothing.
        val scope = capturedScope!!
        replay.detach()
        engine.sent.clear()
        scope.reportSize(260, 92)
        assertEquals(emptyList(), engine.sent)
        assertEquals(listOf("connect 2 rev=5", "disconnect 2"), journal)
        assertEquals(emptyList(), replay.problems)
    }

    @Test
    fun designSystemProviderSwapValidationDrainReconnectionAndRollback() {
        val journal = ArrayList<String>()

        // Complete compatible `@example/alt-design` provider set matching every active component.
        val altView = AltBinding(
            codec = ViewCodec,
            id = "@example/alt-view",
            design = "@example/alt-design",
            behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press"),
            journal = journal,
        )
        val altButton = AltBinding(
            codec = ButtonCodec,
            id = "@example/alt-button",
            design = "@example/alt-design",
            behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press"),
            variants = listOf("filled", "tonal", "outlined", "plain"),
            metrics = listOf("filled", "tonal", "outlined", "plain").associate {
                "button.$it" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 58f, 40f)
            },
            journal = journal,
        )
        val altTextInput = AltBinding(
            codec = TextInputCodec,
            id = "@example/alt-text-input",
            design = "@example/alt-design",
            behaviors = listOf("accessible_name", "disabled", "editable", "focus", "ime", "keyboard"),
            journal = journal,
        )
        val altChip = AltBinding(
            codec = ChipCodec,
            id = "@example/alt-chip",
            design = "@example/alt-design",
            behaviors = listOf("accessible_name", "focus", "keyboard", "press"),
            metrics = mapOf("chip" to ControlMetrics(Edges(36f, 8f, 12f, 8f), 48f, 48f)),
            journal = journal,
        )
        val altIsland = AltBinding(
            codec = IslandBoxCodec,
            id = "@example/alt-island-box",
            design = "@example/alt-design",
            behaviors = listOf("accessible_name", "press"),
            journal = journal,
        )

        // Invalid providers that MUST be rejected before disturbing the live surface.
        val labelAsEditor = AltBinding(
            codec = TextInputCodec,
            id = "@example/display-label-as-editor",
            design = "@example/broken",
            behaviors = listOf("accessible_name", "focus"), // missing "editable", "ime", "keyboard", "disabled"
            journal = journal,
        )
        val buttonWithoutPress = AltBinding(
            codec = ButtonCodec,
            id = "@example/button-no-press",
            design = "@example/broken",
            behaviors = listOf("accessible_name", "disabled", "focus", "keyboard"), // missing "press"
            variants = listOf("filled", "tonal", "outlined", "plain"),
            metrics = altButton.metrics,
            journal = journal,
        )
        val chipMissingMetric = AltBinding(
            codec = ChipCodec,
            id = "@example/chip-no-metric",
            design = "@example/broken",
            behaviors = listOf("accessible_name", "focus", "keyboard", "press"),
            metrics = emptyMap(),
            journal = journal,
        )
        val staleFingerprintIsland = AltBinding(
            codec = StaleIslandBoxCodec,
            id = "@example/island-stale-fp",
            design = "@example/broken",
            behaviors = listOf("accessible_name", "press"),
            journal = journal,
        )
        val crashingAltIsland = AltBinding(
            codec = IslandBoxCodec,
            id = "@example/crashing-alt-island",
            design = "@example/crashing-design",
            behaviors = listOf("accessible_name", "press"),
            journal = journal,
            onConnect = { error("takeover provider crashed during connect") },
        )

        val altPlugin = object : PerigeePlugin {
            override val id = "@example/alt-design-plugin"
            override fun register(registrar: PlatformRegistrar) {
                registrar.component(altView)
                registrar.component(altButton)
                registrar.component(altTextInput)
                registrar.component(altChip)
                registrar.component(altIsland)
                registrar.component(labelAsEditor)
                registrar.component(buttonWithoutPress)
                registrar.component(chipMissingMetric)
                registrar.component(staleFingerprintIsland)
                registrar.component(crashingAltIsland)
            }
        }

        val allPlugins = plugins() + altPlugin
        val catalog = PlatformRegistry(allPlugins, design = "@perigee/material")

        val materialChoices = listOf(
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@perigee/button", "@perigee/material-button"),
            ComponentChoice("@perigee/text-input", "@perigee/material-text-input"),
            ComponentChoice("@example/chip", "@example/material-chip"),
            ComponentChoice("@example/island-box", IslandBoxBinding.id),
        )

        // 1. Validate complete provider set resolution (`@perigee/material` -> `@example/alt-design`).
        val resolvedAlt = catalog.resolve(materialChoices, design = "@example/alt-design")
        assertEquals(
            listOf(
                "@example/alt-view",
                "@example/alt-button",
                "@example/alt-text-input",
                "@example/alt-chip",
                "@example/alt-island-box",
            ),
            resolvedAlt.map { it.id },
        )

        // 2. Reject invalid providers BEFORE disturbing the live surface.
        val missingEditable = assertFailsWith<IllegalArgumentException> {
            catalog.resolve(
                materialChoices,
                design = "@perigee/material",
                overrides = mapOf("@perigee/text-input" to "@example/display-label-as-editor"),
            )
        }
        assertTrue("editable" in missingEditable.message.orEmpty(), missingEditable.message)

        val missingPress = assertFailsWith<IllegalArgumentException> {
            catalog.resolve(
                materialChoices,
                design = "@perigee/material",
                overrides = mapOf("@perigee/button" to "@example/button-no-press"),
            )
        }
        assertTrue("press" in missingPress.message.orEmpty(), missingPress.message)

        val missingMetric = assertFailsWith<IllegalArgumentException> {
            catalog.resolve(
                materialChoices,
                design = "@perigee/material",
                overrides = mapOf("@example/chip" to "@example/chip-no-metric"),
            )
        }
        assertTrue("chip" in missingMetric.message.orEmpty(), missingMetric.message)

        val staleFp = assertFailsWith<IllegalArgumentException> {
            catalog.resolve(
                materialChoices,
                design = "@perigee/material",
                overrides = mapOf("@example/island-box" to "@example/island-stale-fp"),
            )
        }
        assertTrue("descriptor" in staleFp.message.orEmpty(), staleFp.message)

        // 3. Live surface on `@perigee/material` (MountId(1, 1), attachment #1):
        //    accept edits, drain before replacement, switch to `@example/alt-design` on attachment #2,
        //    publish new bindings, and reconnect emitters.
        val mount = MountId(1, 1)
        val engine = GateEngine(materialChoices)
        val rect = PxRect(0, 0, 200, 48)
        val liveMaterial = SurfaceReplay(engine, catalog, mount)
        liveMaterial.attach(gateEnvironment())
        val target1 = Target(1, 1, 1)
        liveMaterial.deliver(
            ToRenderer.Snapshot(
                target1,
                revision = 1,
                environment = 1,
                nodes = listOf(
                    NodeRecord(1, 1, null, emptyMap(), Binding.None, rect, null),
                    NodeRecord(2, 2, 1, mapOf(1 to PropValue.Str("Save")), Binding(1, 1), rect, null),
                    NodeRecord(3, 3, 1, mapOf(1 to PropValue.Str("Draft")), Binding(1, 1), rect, null),
                    NodeRecord(4, 4, 1, mapOf(1 to PropValue.Str("Tag")), Binding(1, 1), rect, null),
                    NodeRecord(5, 5, 1, mapOf(1 to PropValue.Str("Island")), Binding(1, 1), rect, null, measureRev = 1L),
                ),
            ),
        )
        engine.sent.clear()

        // Emit accepted text edit + press before replacement; verify they drain in order on target1.
        liveMaterial.emit(3L, TextInputCodec.onEdit("Draft-42", 42, 8, 8))
        liveMaterial.emit(2L, ButtonCodec.onPress())
        assertEquals(2, engine.sent.size)
        assertEquals(target1, (engine.sent[0] as ToEngine.Event).target)
        assertEquals(3L, (engine.sent[0] as ToEngine.Event).node)
        assertEquals(target1, (engine.sent[1] as ToEngine.Event).target)
        assertEquals(2L, (engine.sent[1] as ToEngine.Event).node)
        engine.sent.clear()

        // Detach attachment #1 before takeover.
        liveMaterial.detach()
        assertEquals(listOf<ToEngine>(ToEngine.Control(target1, ControlKind.Detach, 0)), engine.sent)
        engine.sent.clear()

        // Switch engine's selected component choices to `@example/alt-design` on the SAME mount (attachment #2).
        val altChoices = materialChoices.zip(resolvedAlt).map { (choice, binding) ->
            ComponentChoice(choice.name, binding.id)
        }
        engine.choices = altChoices
        val liveAlt = SurfaceReplay(engine, catalog, mount)
        liveAlt.attach(gateEnvironment())
        val target2 = Target(1, 1, 2)
        liveAlt.deliver(
            ToRenderer.Snapshot(
                target2,
                revision = 2,
                environment = 1,
                nodes = listOf(
                    NodeRecord(1, 1, null, emptyMap(), Binding.None, rect, null),
                    NodeRecord(2, 2, 1, mapOf(1 to PropValue.Str("Save")), Binding(1, 1), rect, null),
                    NodeRecord(3, 3, 1, mapOf(1 to PropValue.Str("Draft-42")), Binding(1, 1), rect, null),
                    NodeRecord(4, 4, 1, mapOf(1 to PropValue.Str("Tag")), Binding(1, 1), rect, null),
                    NodeRecord(5, 5, 1, mapOf(1 to PropValue.Str("Island")), Binding(1, 1), rect, null, measureRev = 2L),
                ),
            ),
        )
        assertEquals("@example/alt-button", liveAlt.node(2)?.controlId)
        assertEquals("@example/alt-text-input", liveAlt.node(3)?.controlId)
        assertEquals("@example/alt-chip", liveAlt.node(4)?.controlId)
        assertEquals("@example/alt-island-box", liveAlt.node(5)?.controlId)
        assertEquals(TextInputProps(value = "Draft-42"), liveAlt.node(3)?.props)
        assertTrue(journal.contains("connect @example/alt-island-box 5"))
        engine.sent.clear()

        // Reconnected emitters and island reporting work cleanly on attachment #2.
        liveAlt.emit(2L, ButtonCodec.onPress())
        liveAlt.reportSize(5L, 180, 64)
        assertEquals(
            listOf<ToEngine>(
                ToEngine.Event(target2, 2L, 1, 2L, ButtonCodec.ON_PRESS, 1L, emptyMap()),
                ToEngine.IslandReport(target2, 5L, 1L, 2L, 1L, 180, 64),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // 4. Takeover failure rollback: attempting to switch to crashing provider fails during
        //    snapshot connect(), cleans up, and rolling back to `@perigee/material` restores a clean surface!
        liveAlt.detach()
        engine.sent.clear()
        val crashingResolved = catalog.resolve(
            materialChoices,
            design = "@example/alt-design",
            overrides = mapOf("@example/island-box" to "@example/crashing-alt-island"),
        )
        engine.choices = materialChoices.zip(crashingResolved).map { (c, b) -> ComponentChoice(c.name, b.id) }
        val failingTakeover = SurfaceReplay(engine, catalog, mount)
        failingTakeover.attach(gateEnvironment())
        val target3 = Target(1, 1, 3)
        failingTakeover.deliver(
            ToRenderer.Snapshot(
                target3,
                revision = 3,
                environment = 1,
                nodes = listOf(
                    NodeRecord(1, 1, null, emptyMap(), Binding.None, rect, null),
                    NodeRecord(5, 5, 1, mapOf(1 to PropValue.Str("Island")), Binding(1, 1), rect, null, measureRev = 3L),
                ),
            ),
        )
        // Takeover crashed during connect -> SurfaceRenderer detached & triggered recovery attempt.
        assertTrue(
            engine.sent.any { it == ToEngine.Control(target3, ControlKind.Detach, 0) },
            "failed takeover must detach cleanly",
        )
        failingTakeover.detach()

        // Roll back to `@perigee/material` on the same mount -> clean healthy snapshot & working emitter!
        engine.choices = materialChoices
        engine.sent.clear()
        val rolledBack = SurfaceReplay(engine, catalog, mount)
        rolledBack.attach(gateEnvironment())
        val rollbackTarget = (engine.sent.first() as ToEngine.Control).target
        rolledBack.deliver(
            ToRenderer.Snapshot(
                rollbackTarget,
                revision = 4,
                environment = 1,
                nodes = listOf(
                    NodeRecord(1, 1, null, emptyMap(), Binding.None, rect, null),
                    NodeRecord(2, 2, 1, mapOf(1 to PropValue.Str("Save")), Binding(1, 1), rect, null),
                    NodeRecord(5, 5, 1, mapOf(1 to PropValue.Str("Island")), Binding(1, 1), rect, null, measureRev = 4L),
                ),
            ),
        )
        assertEquals(emptyList(), rolledBack.problems)
        assertEquals("@perigee/material-button", rolledBack.node(2)?.controlId)
        assertEquals(IslandBoxBinding.id, rolledBack.node(5)?.controlId)
        engine.sent.clear()
        rolledBack.emit(2L, ButtonCodec.onPress())
        assertEquals(
            listOf<ToEngine>(ToEngine.Event(rollbackTarget, 2L, 1, 4L, ButtonCodec.ON_PRESS, 1L, emptyMap())),
            engine.sent,
        )
        rolledBack.detach()
    }
}

private fun gateEnvironment(width: Int = 400, height: Int = 800, theme: Int = 0): Environment {
    val controls = listOf("filled", "outlined", "plain", "tonal").associate {
        "button.$it" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 58f, 40f)
    } + ("chip" to ControlMetrics(Edges(36f, 8f, 12f, 8f), 48f, 48f))
    return Environment(
        width = width,
        height = height,
        insets = Edges(0, 0, 0, 0),
        density = 1f,
        fontScale = 1f,
        locale = "en",
        rtl = false,
        contrast = Contrast.Standard,
        reducedMotion = false,
        reducedTransparency = false,
        differentiateWithoutColor = false,
        fontRevision = 0,
        themeRevision = theme,
        metrics = Metrics(1, controls),
    )
}

private class GateEngine(var choices: List<ComponentChoice>) : PerigeeEngine {
    override val components: List<ComponentChoice> get() = choices
    val sent = ArrayList<ToEngine>()
    private var nextAttachment = 1L

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val target = Target(mount.surface, mount.generation, nextAttachment++)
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
                node: Long,
                bindingGeneration: Int,
                observed: Long,
                sequence: Long,
                payload: EventPayload,
            ) = send(ToEngine.Event(target, node, bindingGeneration, observed, payload.event, sequence, payload.fields))
            override fun islandReport(
                node: Long,
                environment: Long,
                measureRev: Long,
                sequence: Long,
                widthPx: Int,
                heightPx: Int,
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

private class AltBinding<P : Any>(
    override val codec: ComponentCodec<P>,
    override val id: String,
    override val design: String,
    override val behaviors: List<String>,
    override val variants: List<String> = emptyList(),
    override val metrics: Map<String, ControlMetrics> = emptyMap(),
    private val journal: MutableList<String>,
    private val onConnect: (NodeScope<P>) -> Unit = {},
) : ComponentBinding<P> {
    @Composable
    override fun Render(node: NodeScope<P>, modifier: Modifier) = Unit

    override fun connect(node: NodeScope<P>) {
        journal += "connect $id ${node.id}"
        onConnect(node)
    }

    override fun reset(node: NodeScope<P>) {
        journal += "reset $id ${node.id}"
    }

    override fun disconnect(node: NodeScope<P>) {
        journal += "disconnect $id ${node.id}"
    }
}

private object StaleIslandBoxCodec : ComponentCodec<IslandBoxProps> by IslandBoxCodec {
    override val fingerprint: Long = IslandBoxCodec.fingerprint xor 0x1234L
}
