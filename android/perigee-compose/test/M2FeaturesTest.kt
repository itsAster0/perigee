package dev.perigee.compose

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import dev.perigee.api.Binding
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ComponentCodec
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.ControlKind
import dev.perigee.api.ErrorCode
import dev.perigee.api.EventPayload
import dev.perigee.api.MessageListener
import dev.perigee.api.MountId
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PerigeeException
import dev.perigee.api.PropValue
import dev.perigee.api.PxRect
import dev.perigee.api.Target
import dev.perigee.api.ToEngine
import dev.perigee.api.ToRenderer
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.builtins.FoundationButtonPlugin
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotEquals
import kotlin.test.assertNotSame
import kotlin.test.assertNull
import kotlin.test.assertSame
import kotlin.test.assertTrue

private const val VIEW = 4
private const val PAD = 5
private val RECT = PxRect(0, 0, 100, 50)

private class AltPadBinding(
    override val id: String,
    override val design: String,
    override val codec: ComponentCodec<PadProps> = PadCodec,
    override val behaviors: List<String> = listOf("edit", "focus"),
    override val variants: List<String> = listOf("plain"),
    override val metrics: Map<String, ControlMetrics> = mapOf("pad.plain" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 40f, 40f)),
    val journal: MutableList<String> = ArrayList(),
) : ComponentBinding<PadProps> {
    var onConnect: (NodeScope<PadProps>) -> Unit = {}
    var onDisconnect: (NodeScope<PadProps>) -> Unit = {}

    @Composable
    override fun Render(node: NodeScope<PadProps>, modifier: Modifier) = Unit

    override fun connect(node: NodeScope<PadProps>) {
        onConnect(node)
        journal += "connect $id ${node.id}"
    }

    override fun reset(node: NodeScope<PadProps>) {
        journal += "reset $id ${node.id}"
    }

    override fun disconnect(node: NodeScope<PadProps>) {
        onDisconnect(node)
        journal += "disconnect $id ${node.id}"
    }
}

private object WrongComponentCodec : ComponentCodec<PadProps> {
    override val name = "@test/label"
    override val version = "1.0"
    override val fingerprint = 1L
    override val initial = PadProps()
    override fun set(props: PadProps, id: Int, value: PropValue) = props
    override fun reset(props: PadProps, id: Int) = props
}

private object StaleFingerprintCodec : ComponentCodec<PadProps> {
    override val name = "@test/pad"
    override val version = "1.0"
    override val fingerprint = 999L
    override val initial = PadProps()
    override fun set(props: PadProps, id: Int, value: PropValue) = props
    override fun reset(props: PadProps, id: Int) = props
}

class M2FeaturesTest {
    @Test
    fun an_environment_for_a_retired_link_leaves_recovery_to_the_engine() {
        val rig = Rig().start()
        rig.engine.onSend = { message ->
            if (message is ToEngine.Surroundings) throw PerigeeException(ErrorCode.Retired, "retired")
        }
        rig.renderer.offer(surroundings(width = 500))
        assertEquals(emptyList(), rig.problems)
        rig.engine.onSend = {}
        rig.renderer.recover("lost")
        assertEquals(2, rig.engine.listeners.size)
        assertEquals(emptyList(), rig.problems)
    }

    @Test
    fun cleanup_after_a_failed_publish_names_the_last_good_frame() {
        val rig = Rig().start()
        fun snapshot(revision: Long, vararg pads: Long) = ToRenderer.Snapshot(
            Target(1, 1, 1), revision, environment = 1,
            nodes = listOf(NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null)) +
                pads.map { NodeRecord(it, PAD, 1, emptyMap(), Binding(1, 1), RECT, null) },
        )
        rig.renderer.receiveForTest(snapshot(1, 2))
        rig.engine.sent.clear()
        rig.pad.onConnect = { pad ->
            pad.emitter.emit(EventPayload.of(1))
            error("broken")
        }
        rig.pad.onDisconnect = { if (it.id == 2L) it.emitter.emit(EventPayload.of(1)) }
        rig.renderer.receiveForTest(snapshot(2, 2, 3))
        // An event also acknowledges its frame, so none may name the broken one.
        val events = rig.engine.sent.filterIsInstance<ToEngine.Event>()
        assertTrue(events.isNotEmpty(), "the cleanup event goes out")
        assertEquals(setOf(2L to 1L), events.map { it.node to it.observed }.toSet())
        assertEquals(2, rig.engine.listeners.size, "and the renderer starts over")
    }

    @Test
    fun nodeScope_reportSize_captures_identities_sequences_and_bounds() {
        val rig = Rig()
        var islandScope: NodeScope<PadProps>? = null
        rig.pad.onConnect = { scope ->
            islandScope = scope
            // Calling reportSize inside connect defers until after Ack.
            scope.reportSize(140, 90)
        }
        rig.start()
        val target = Target(1, 1, 1)
        val snapshot = ToRenderer.Snapshot(
            target, revision = 1, environment = 1,
            nodes = listOf(
                NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null, measureRev = null),
                NodeRecord(2, PAD, 1, emptyMap(), Binding.None, RECT, null, measureRev = 7L),
            ),
        )
        rig.renderer.receiveForTest(snapshot)
        assertEquals(
            listOf(
                ToEngine.Ack(target, 1),
                ToEngine.IslandReport(target, node = 2, environment = 1, measureRev = 7L, sequence = 1L, widthPx = 140, heightPx = 90),
            ),
            rig.replies,
        )
        rig.engine.sent.clear()

        // Non-island node ignores reportSize completely.
        rig.node(1).scope.reportSize(50, 50)
        assertEquals(emptyList(), rig.replies)

        // Out-of-range dimensions are ignored without advancing sequence.
        val scope = islandScope!!
        assertEquals(7L, scope.measureRev)
        scope.reportSize(-1, 50)
        scope.reportSize(50, -5)
        scope.reportSize(1_000_001, 50)
        scope.reportSize(50, 1_000_001)
        assertEquals(emptyList(), rig.replies)

        // Next valid report increments sequence to 2 under the same envRev and measureRev.
        scope.reportSize(160, 110)
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, node = 2, environment = 1, measureRev = 7L, sequence = 2L, widthPx = 160, heightPx = 110),
            ),
            rig.replies,
        )
        rig.engine.sent.clear()

        // Paint-only palette update preserves captured envRev (1) and sequence counter (2 -> 3).
        val night = palette.copy(dark = true)
        rig.renderer.offer(surroundings(theme = 1, palette = night))
        rig.renderer.receiveForTest(ToRenderer.Batch(target, base = 1, revision = 2, environment = 2, ops = emptyList()))
        rig.engine.sent.clear()
        scope.reportSize(165, 115)
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, node = 2, environment = 1, measureRev = 7L, sequence = 3L, widthPx = 165, heightPx = 115),
            ),
            rig.replies,
        )
        rig.engine.sent.clear()

        // Advancing measureRev via Op.Place resets sequence to 1 and captures the new envRev (2).
        rig.renderer.receiveForTest(
            ToRenderer.Batch(
                target, base = 2, revision = 3, environment = 2,
                ops = listOf(Op.Place(2, RECT, null, measureRev = 8L)),
            ),
        )
        rig.engine.sent.clear()
        assertEquals(8L, scope.measureRev)
        scope.reportSize(200, 120)
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, node = 2, environment = 2, measureRev = 8L, sequence = 1L, widthPx = 200, heightPx = 120),
            ),
            rig.replies,
        )
        rig.engine.sent.clear()

        // Detaching stops further reports from the retired scope.
        rig.renderer.stop()
        rig.engine.sent.clear()
        scope.reportSize(210, 130)
        assertEquals(emptyList(), rig.replies)
    }

    @Test
    fun surfaceHost_selectDesign_validates_switches_reconnects_and_isolates_metrics() {
        val journal = ArrayList<String>()
        val primaryPad = AltPadBinding("@test/flat-pad", "@test/flat", journal = journal)
        val altPad = AltPadBinding("@test/round-pad", "@test/round", journal = journal)
        val labelOnlyPad = AltPadBinding(
            "@test/display-label", "@test/broken", behaviors = listOf("focus"), journal = journal,
        )
        val wrongComp = AltPadBinding(
            "@test/wrong-comp", "@test/broken", codec = WrongComponentCodec, journal = journal,
        )
        val staleFp = AltPadBinding(
            "@test/stale-fp", "@test/broken", codec = StaleFingerprintCodec, journal = journal,
        )
        val missingMetric = AltPadBinding(
            "@test/no-metric", "@test/broken", metrics = emptyMap(), journal = journal,
        )

        val choices = listOf(
            ComponentChoice("@perigee/button", "@perigee/material-button"),
            ComponentChoice("@perigee/scroll", "@perigee/compose-scroll"),
            ComponentChoice("@perigee/text", "@perigee/compose-text"),
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@test/pad", primaryPad.id),
        )
        val engine = FakeEngine(choices)
        val registry = PlatformRegistry(
            listOf(
                BuiltinsPlatformPlugin(),
                FoundationButtonPlugin(),
                TestPlugin(primaryPad, altPad, labelOnlyPad, wrongComp, staleFp, missingMetric),
            ),
            design = "@perigee/material",
        )
        val waiting = ArrayDeque<() -> Unit>()
        val port = ComposeTextPort(noFonts)
        val host = SurfaceHost(engine, port, registry, 1, null, {}, { waiting += it })

        val lease = host.attach()
        val initialSurroundings = surroundings(port = port)
        lease.offer(initialSurroundings)
        val initialMount = host.mount!!
        val initialGen = (engine.sent.last { it is ToEngine.Surroundings } as ToEngine.Surroundings).environment.metrics.generation
        val firstAttachmentCount = engine.listeners.size

        // Deliver initial snapshot with a bound pad node.
        val snap1 = ToRenderer.Snapshot(
            Target(1, 1, 1), revision = 1, environment = 1,
            nodes = listOf(
                NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
            ),
        )
        host.renderer!!.receiveForTest(snap1)
        val oldEmitter = host.renderer!!.store[2]!!.look.emitter

        // Invalid selections MUST throw BEFORE touching the live surface or attachment!
        assertFailsWith<IllegalArgumentException>("display label offered as editor") {
            host.selectDesign(overrides = mapOf("@test/pad" to "@test/display-label"))
        }
        assertFailsWith<IllegalArgumentException>("wrong component") {
            host.selectDesign(overrides = mapOf("@test/pad" to "@test/wrong-comp"))
        }
        assertFailsWith<IllegalArgumentException>("stale fingerprint") {
            host.selectDesign(overrides = mapOf("@test/pad" to "@test/stale-fp"))
        }
        assertFailsWith<IllegalArgumentException>("missing required metric") {
            host.selectDesign(overrides = mapOf("@test/pad" to "@test/no-metric"))
        }
        assertFailsWith<IllegalArgumentException>("ambiguous without design or override") {
            host.selectDesign(design = null, overrides = emptyMap())
        }
        assertEquals(firstAttachmentCount, engine.listeners.size, "failed validations never replace attachment")
        assertSame(primaryPad, host.renderer!!.store[2]!!.binding)

        // Paint-only palette update leaves attachment untouched.
        val night = palette.copy(surface = Color.Black, dark = true)
        lease.offer(surroundings(theme = 1, palette = night, port = port))
        assertEquals(firstAttachmentCount, engine.listeners.size)

        // Valid live switch: overrides @test/pad to @test/round-pad (same ControlMetrics sizes!)
        // and button to @perigee/foundation-button on the SAME mount.
        engine.sent.clear()
        primaryPad.onDisconnect = { it.emitter.emit(EventPayload.of(1)) }
        host.selectDesign(
            design = "@perigee/material",
            overrides = mapOf(
                "@perigee/button" to "@perigee/foundation-button",
                "@test/pad" to "@test/round-pad",
            ),
        )
        assertEquals(initialMount, host.mount, "switch keeps the same mount")
        val cleanup = engine.sent.indexOfFirst { it is ToEngine.Event && it.target.attachment == 1L }
        val detached = engine.sent.indexOfFirst { it is ToEngine.Control && it.kind == ControlKind.Detach }
        assertTrue(cleanup in 0 until detached, "a control's cleanup event goes out before the detach")
        assertEquals(1, (engine.sent[cleanup] as ToEngine.Event).observed)
        assertEquals(firstAttachmentCount + 1, engine.listeners.size, "attachment replaced once")

        // New attachment must offer a distinct Metrics.generation even when sizes match.
        val newEnv = engine.sent.last { it is ToEngine.Surroundings } as ToEngine.Surroundings
        assertNotEquals(initialGen, newEnv.environment.metrics.generation)

        // Retired emitter from old attachment is ignored and cannot reach engine.
        val sentBeforeOldEmit = engine.sent.size
        oldEmitter.emit(EventPayload.of(1))
        assertEquals(sentBeforeOldEmit, engine.sent.size, "retired emitter dropped")

        // Deliver fresh takeover snapshot with the SAME Binding(1, 1): emitter MUST be reconnected!
        val newTarget = engine.listeners.last().first
        val snap2 = ToRenderer.Snapshot(
            newTarget, revision = 2, environment = 1,
            nodes = listOf(
                NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
            ),
        )
        host.renderer!!.receiveForTest(snap2)
        assertSame(altPad, host.renderer!!.store[2]!!.binding)
        val newEmitter = host.renderer!!.store[2]!!.look.emitter
        assertNotSame(oldEmitter, newEmitter)

        engine.sent.clear()
        newEmitter.emit(EventPayload.of(1))
        assertEquals(
            listOf<ToEngine>(ToEngine.Event(newTarget, 2, 1, 2, 1, 1, emptyMap())),
            engine.sent,
        )
        assertTrue(journal.contains("disconnect @test/flat-pad 2"))
        assertTrue(journal.contains("connect @test/round-pad 2"))

        lease.end()
        host.dispose()
    }

    @Test
    fun surfaceHost_selectDesign_rolls_back_on_takeover_publication_failure() {
        val journal = ArrayList<String>()
        val primaryPad = AltPadBinding("@test/flat-pad", "@test/flat", journal = journal)
        val crashingPad = AltPadBinding("@test/crash-pad", "@test/crash", journal = journal).apply {
            onConnect = { error("new provider crashed during takeover") }
        }
        val choices = listOf(
            ComponentChoice("@perigee/button", "@perigee/material-button"),
            ComponentChoice("@perigee/scroll", "@perigee/compose-scroll"),
            ComponentChoice("@perigee/text", "@perigee/compose-text"),
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@test/pad", primaryPad.id),
        )
        val engine = FakeEngine(choices)
        val registry = PlatformRegistry(
            listOf(BuiltinsPlatformPlugin(), TestPlugin(primaryPad, crashingPad)),
            design = "@perigee/material",
        )
        val waiting = ArrayDeque<() -> Unit>()
        val port = ComposeTextPort(noFonts)
        val host = SurfaceHost(engine, port, registry, 1, null, {}, { waiting += it })

        val lease = host.attach()
        lease.offer(surroundings(port = port))
        host.renderer!!.receiveForTest(
            ToRenderer.Snapshot(
                Target(1, 1, 1), revision = 1, environment = 1,
                nodes = listOf(
                    NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                    NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
                ),
            ),
        )
        assertSame(primaryPad, host.renderer!!.store[2]!!.binding)

        engine.inputError = PerigeeException(ErrorCode.Full, "queue full")
        assertEquals(ErrorCode.Full, assertFailsWith<PerigeeException> { host.updateInput("new") }.code)
        // The mount can end before its `Failed` event reaches the main thread.
        for (code in listOf(ErrorCode.NoMount, ErrorCode.Stopped)) {
            engine.inputError = PerigeeException(code, "ended")
            host.updateInput("for the retry")
        }
        engine.inputError = null

        // Switch to crashing provider: attach succeeds (attachment #2), then takeover snapshot crashes in connect().
        host.selectDesign(design = "@perigee/material", overrides = mapOf("@test/pad" to "@test/crash-pad"))
        assertEquals(2, engine.listeners.size)
        host.renderer!!.receiveForTest(
            ToRenderer.Snapshot(
                Target(1, 1, 2), revision = 2, environment = 1,
                nodes = listOf(
                    NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                    NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
                ),
            ),
        )

        assertEquals(listOf(crashingPad.id, primaryPad.id), engine.prepared.map { it["@test/pad"] })
        // Rollback must have restored primaryPad on a fresh attachment (#3) with zero problem!
        assertNull(host.problem, "successful rollback avoids native fallback problem")
        assertEquals(3, engine.listeners.size)
        host.renderer!!.receiveForTest(
            ToRenderer.Snapshot(
                Target(1, 1, 3), revision = 3, environment = 1,
                nodes = listOf(
                    NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                    NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
                ),
            ),
        )
        assertSame(primaryPad, host.renderer!!.store[2]!!.binding)
        assertNull(host.problem)

        engine.onSend = { message ->
            if (message is ToEngine.Surroundings && message.target.attachment == 4L) {
                throw PerigeeException(ErrorCode.Invalid, "environment refused")
            }
        }
        host.selectDesign(design = "@perigee/material", overrides = mapOf("@test/pad" to crashingPad.id))
        assertEquals(5, engine.listeners.size)
        assertEquals(primaryPad.id, engine.prepared.last()["@test/pad"])
        assertNull(host.problem)
        engine.onSend = {}

        // Also test immediate attach failure rollback -> native recovery if rollback attach also fails.
        var failAttach = true
        val failingEngine = object : dev.perigee.api.PerigeeEngine by engine {
            override fun attach(mount: MountId, listener: MessageListener) =
                if (failAttach) throw PerigeeException(ErrorCode.Unavailable, "attach refused")
                else engine.attach(mount, listener)
        }
        val host2 = SurfaceHost(failingEngine, port, registry, 1, null, {}, { waiting += it })
        failAttach = false
        val lease2 = host2.attach()
        lease2.offer(surroundings(port = port))
        failAttach = true
        host2.selectDesign(design = "@perigee/material", overrides = mapOf("@test/pad" to "@test/crash-pad"))
        assertEquals("renderer", host2.problem?.code, "if rollback attach also fails, enter native recovery")

        lease2.end()
        host2.dispose()
        lease.end()
        host.dispose()
    }

    @Test
    fun surfaceHost_selectDesign_preparedSurroundings_includes_defaults_resumes_on_prepare_error_and_preserves_viewport_on_rollback() {
        val journal = ArrayList<String>()
        val primaryPad = AltPadBinding("@test/flat-pad", "@test/flat", journal = journal)
        val crashingPad = AltPadBinding("@test/crash-pad", "@test/crash", journal = journal).apply {
            onConnect = { error("takeover connect failed") }
        }
        val choices = listOf(
            ComponentChoice("@perigee/button", "@perigee/material-button"),
            ComponentChoice("@perigee/scroll", "@perigee/compose-scroll"),
            ComponentChoice("@perigee/text", "@perigee/compose-text"),
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@test/pad", primaryPad.id),
        )
        val engine = FakeEngine(choices)
        val registry = PlatformRegistry(
            listOf(
                BuiltinsPlatformPlugin(),
                FoundationButtonPlugin(),
                TestPlugin(primaryPad, crashingPad),
            ),
            design = "@perigee/material",
        )
        val waiting = ArrayDeque<() -> Unit>()
        val port = ComposeTextPort(noFonts)
        val host = SurfaceHost(engine, port, registry, 1, null, {}, { waiting += it })

        val lease = host.attach()
        lease.offer(surroundings(width = 400, height = 800, port = port))
        host.renderer!!.receiveForTest(
            ToRenderer.Snapshot(
                Target(1, 1, 1), revision = 1, environment = 1,
                nodes = listOf(
                    NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                    NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
                ),
            ),
        )

        // (b) prepareDesign failure MUST resume input on the live attachment.
        engine.prepareError = PerigeeException(ErrorCode.Invalid, "prepare refused")
        val error = assertFailsWith<PerigeeException> {
            host.selectDesign(
                design = "@perigee/material",
                overrides = mapOf("@perigee/button" to "@perigee/foundation-button", "@test/pad" to primaryPad.id),
            )
        }
        assertEquals(ErrorCode.Invalid, error.code)
        engine.prepareError = null

        engine.sent.clear()
        host.renderer!!.store[2]!!.look.emitter.emit(EventPayload.of(1))
        assertEquals(
            1,
            engine.sent.filterIsInstance<ToEngine.Event>().size,
            "input must resume after prepareDesign failure",
        )

        // (a) preparedSurroundings merges DEFAULT_CONTROL_METRICS + nextControls.
        engine.sent.clear()
        host.selectDesign(
            design = "@perigee/material",
            overrides = mapOf(
                "@perigee/button" to "@perigee/foundation-button",
                "@test/pad" to crashingPad.id,
            ),
        )
        val takeoverEnv = engine.sent.last { it is ToEngine.Surroundings } as ToEngine.Surroundings
        for (metricKey in DEFAULT_CONTROL_METRICS.keys) {
            assertTrue(
                metricKey in takeoverEnv.environment.metrics.controls,
                "preparedSurroundings must include default metric $metricKey",
            )
        }
        assertTrue("pad.plain" in takeoverEnv.environment.metrics.controls)

        // (c) Resize occurs while takeover is in flight; rollback preserves latest viewport (900x500)!
        lease.offer(surroundings(width = 900, height = 500, port = port))
        engine.sent.clear()
        host.renderer!!.receiveForTest(
            ToRenderer.Snapshot(
                Target(1, 1, 2), revision = 2, environment = 2,
                nodes = listOf(
                    NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                    NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
                ),
            ),
        )
        assertNull(host.problem)
        val rollbackEnv = engine.sent.last { it is ToEngine.Surroundings } as ToEngine.Surroundings
        assertEquals(900, rollbackEnv.environment.width, "rollback must preserve resized width")
        assertEquals(500, rollbackEnv.environment.height, "rollback must preserve resized height")
        for (metricKey in DEFAULT_CONTROL_METRICS.keys) {
            assertTrue(metricKey in rollbackEnv.environment.metrics.controls)
        }

        // Complete rollback snapshot on attachment #3 so surface is healthy again.
        host.renderer!!.receiveForTest(
            ToRenderer.Snapshot(
                Target(1, 1, 3), revision = 3, environment = 1,
                nodes = listOf(
                    NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                    NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
                ),
            ),
        )

        // (c2) Disposal during takeover prevents rollback from creating a zombie renderer.
        host.selectDesign(
            design = "@perigee/material",
            overrides = mapOf("@test/pad" to crashingPad.id),
        )
        val takeoverRenderer = host.renderer!!
        val listenersBeforeDispose = engine.listeners.size
        host.dispose()
        // Even if a stale takeover message fires on the old renderer, disposed host stays disposed.
        takeoverRenderer.receiveForTest(
            ToRenderer.Snapshot(
                Target(1, 1, 4), revision = 4, environment = 1,
                nodes = listOf(
                    NodeRecord(1, VIEW, null, emptyMap(), Binding.None, RECT, null),
                    NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), RECT, null),
                ),
            ),
        )
        assertEquals(listenersBeforeDispose, engine.listeners.size)
        assertNull(host.renderer)
        assertNull(host.mount)
        lease.end()
    }

    @Test
    fun nodeScope_exposes_public_read_only_rect_contentSize_and_children() {
        val rig = Rig().start()
        val target = Target(1, 1, 1)
        val rootRect = PxRect(0, 0, 360, 640)
        val childRect = PxRect(12, 24, 180, 48)
        val contentSize = dev.perigee.api.PxSize(360, 1200)
        rig.renderer.receiveForTest(
            ToRenderer.Snapshot(
                target = target,
                revision = 1,
                environment = 1,
                nodes = listOf(
                    NodeRecord(1, VIEW, null, emptyMap(), Binding.None, rootRect, contentSize),
                    NodeRecord(2, PAD, 1, emptyMap(), Binding(1, 1), childRect, null),
                ),
            ),
        )
        val rootScope: NodeScope<*> = rig.node(1).scope
        assertEquals(rootRect, rootScope.rect)
        assertEquals(contentSize, rootScope.contentSize)
        assertEquals(listOf(2L), rootScope.children.map { it.id })
        val childScope = rootScope.children.single()
        assertEquals(childRect, childScope.rect)
        assertNull(childScope.contentSize)
        assertEquals(emptyList(), childScope.children)
    }
}
