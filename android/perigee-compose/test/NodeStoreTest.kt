package dev.perigee.compose

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import dev.perigee.api.Binding
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ControlKind
import dev.perigee.api.EventPayload
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PropValue
import dev.perigee.api.PxRect
import dev.perigee.api.Target
import dev.perigee.api.ToEngine
import dev.perigee.api.ToRenderer
import dev.perigee.builtins.BuiltinsPlatformPlugin
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertSame

private const val TEXT = 3
private const val VIEW = 4
private const val PAD = 5
private val RECT = PxRect(0, 0, 10, 10)
private val TAP = EventPayload.of(1)

private fun target(attachment: Long = 1) = Target(1, 1, attachment)

private fun record(id: Long, kind: Int, parent: Long? = 1, generation: Int = 0, text: String? = null) = NodeRecord(
    id, kind, parent, text?.let { mapOf(1 to PropValue.Str(it)) } ?: emptyMap(),
    if (generation == 0) Binding.None else Binding(generation, 1), RECT, null,
)

/** A view with a text and a pad in it. */
private fun snapshot(revision: Long = 1, attachment: Long = 1, environment: Long = 1) = ToRenderer.Snapshot(
    target(attachment), revision, environment,
    listOf(record(1, VIEW, parent = null), record(2, TEXT, text = "one"), record(3, PAD, generation = 1)),
)

private fun batch(vararg ops: Op, base: Long = 1, revision: Long = base + 1, environment: Long = 1) =
    ToRenderer.Batch(target(), base, revision, environment, ops.toList())

private fun say(text: String, node: Long = 2) = Op.Set(node, mapOf(1 to PropValue.Str(text)))

class NodeStoreTest {
    /** Skips the bytes. `VectorsTest` covers them. */
    private fun Rig.receive(message: ToRenderer) = renderer.receiveForTest(message)
    private fun Rig.ready() = start().also { it.receive(snapshot()); it.engine.sent.clear() }
    private fun Rig.text(id: Long = 2) =
        (node(id).look.props as dev.perigee.builtins.generated.TextProps).text.plain

    private fun resync(seen: Long) = ToEngine.Control(target(), ControlKind.Resync, seen)

    @Test
    fun incompatible_message_changes_nothing_and_is_not_repaired() {
        val bad = listOf(
            Op.Set(2, mapOf(77 to PropValue.Bool(true))),
            Op.Set(2, mapOf(1 to PropValue.Bool(true))),
            Op.Set(2, mapOf(0x7fff0 to PropValue.Bool(true))),
            Op.Set(3, mapOf(99 to PropValue.Bool(true))),
            Op.Create(9, 40),
        )
        for (op in bad) {
            val rig = Rig().ready()
            rig.receive(batch(say("two"), op))
            assertEquals(listOf<ToEngine>(ToEngine.Control(target(), ControlKind.Detach, 0)), rig.replies, "$op")
            assertEquals("incompatible", rig.problems.single().code)
        }
    }

    @Test
    fun message_of_another_version_is_reported() {
        val rig = Rig().start()
        rig.deliver(byteArrayOf(99, 0, 2))
        assertEquals(emptyList(), rig.problems)
        rig.main()
        assertEquals("protocol", rig.problems.single().code)
    }

    @Test
    fun gap_changes_nothing_and_asks_once() {
        val gaps = listOf(
            batch(say("two"), say("x", node = 9)),
            batch(say("two"), base = 4),
            batch(say("two"), Op.Create(2, TEXT)),
            batch(say("two"), Op.Create(9, TEXT)),
            batch(say("two"), Op.Create(9, TEXT), Op.Insert(9, 1, 5)),
            batch(say("two"), Op.Move(1, 1, 0)),
            batch(say("two"), Op.Remove(2), Op.Remove(2)),
            batch(say("two"), Op.Bind(3, Binding(1, 1))),
        )
        for (message in gaps) {
            val rig = Rig().ready()
            rig.receive(message)
            rig.receive(batch(say("three"), base = message.revision))
            assertEquals(listOf<ToEngine>(resync(message.revision)), rig.replies, "$message")
            assertEquals("one", rig.text())
            assertEquals(1, rig.store.revision)
            rig.receive(snapshot(revision = 9))
            assertEquals(ToEngine.Ack(target(), 9), rig.replies.last())
            assertEquals(emptyList(), rig.problems)
        }
    }

    @Test
    fun bad_repair_snapshot_gives_up() {
        val rig = Rig().ready()
        rig.receive(batch(say("x", node = 9)))
        rig.receive(ToRenderer.Snapshot(target(), 3, 1, listOf(record(1, VIEW, parent = 8))))
        assertEquals("incompatible", rig.problems.single().code)
        assertEquals(1, rig.engine.listeners.size)
    }

    @Test
    fun ack_sent_after_commit_only() {
        val rig = Rig().start()
        val seen = ArrayList<Long>()
        rig.engine.onSend = { if (it is ToEngine.Ack) seen += rig.store.revision }
        rig.receive(snapshot())
        rig.receive(batch(say("two")))
        assertEquals(listOf(1L, 2L), seen)
        assertEquals(0, rig.renderer.presented, "nothing has been drawn")
    }

    @Test
    fun duplicate_is_acked_again_but_not_applied() {
        val rig = Rig().ready()
        rig.receive(batch(say("two")))
        rig.receive(batch(say("another")))
        assertEquals("two", rig.text())
        assertEquals(List<ToEngine>(2) { ToEngine.Ack(target(), 2) }, rig.replies)
    }

    @Test
    fun late_batch_from_old_attachment_is_dropped() {
        val rig = Rig().ready()
        rig.deliver(byteArrayOf(99, 0, 2))
        rig.renderer.stop()
        rig.renderer.start()
        rig.main()
        rig.receive(batch(say("two")))
        assertEquals(emptyList(), rig.problems)
        assertEquals(0, rig.store.revision)
    }

    @Test
    fun listener_cannot_reenter_partial_commit() {
        val rig = Rig()
        rig.pad.onConnect = { pad ->
            assertEquals(1, rig.store.revision)
            pad.emitter.emit(TAP)
            assertEquals(emptyList(), rig.replies)
        }
        rig.start().receive(snapshot())
        assertEquals(
            listOf(ToEngine.Ack(target(), 1), ToEngine.Event(target(), 3, 1, 1, 1, 1, emptyMap())), rig.replies,
        )
    }

    @Test
    fun failing_listener_gets_one_fresh_renderer() {
        val rig = Rig()
        var emitter: Emitter? = null
        rig.pad.onConnect = { pad ->
            emitter = emitter ?: pad.emitter
            error("broken")
        }
        rig.start().receive(snapshot())
        assertEquals(listOf<ToEngine>(ToEngine.Control(target(), ControlKind.Detach, 0)), rig.replies)
        assertEquals(2, rig.engine.listeners.size)
        emitter!!.emit(TAP)
        assertEquals(1, rig.replies.size, "input of the old one is off")
        rig.receive(snapshot(attachment = 2, environment = 2))
        assertEquals("renderer", rig.problems.single().code)
        assertEquals(2, rig.engine.listeners.size)
        assertEquals(List(2) { "disconnect 3" }, rig.pad.journal, "each half-made one is cleaned up")
    }

    @Test
    fun fresh_renderer_recovers() {
        val rig = Rig()
        var broken = true
        rig.pad.onConnect = { if (broken) { broken = false; error("once") } }
        rig.start().receive(snapshot())
        rig.receive(snapshot(attachment = 2, environment = 2))
        assertEquals(emptyList(), rig.problems)
        assertEquals(listOf("disconnect 3", "connect 3"), rig.pad.journal)
        assertEquals(ToEngine.Ack(target(2), 1), rig.replies.last())
    }

    @Test
    fun reused_binding_resets_listeners() {
        val rig = Rig().ready()
        rig.receive(batch(Op.Bind(3, Binding(2, 1))))
        rig.receive(batch(Op.Set(3, mapOf(1 to PropValue.Number(2.0))), base = 2))
        assertEquals(listOf("connect 3", "reset 3"), rig.pad.journal)
        rig.receive(batch(Op.Remove(3), base = 3))
        assertEquals("disconnect 3", rig.pad.journal.last())
    }

    @Test
    fun late_press_cannot_reach_new_binding() {
        val rig = Rig().ready()
        val old = rig.node(3).look.emitter
        rig.receive(batch(Op.Bind(3, Binding(2, 1))))
        rig.engine.sent.clear()
        old.emit(TAP)
        rig.node(3).look.emitter.emit(TAP)
        assertEquals(listOf(1, 2), rig.replies.map { (it as ToEngine.Event).bindingGeneration })
        assertEquals(listOf(1L, 2L), rig.replies.map { (it as ToEngine.Event).sequence })
    }

    @Test
    fun unbound_event_is_not_sent() {
        val rig = Rig().ready()
        rig.receive(batch(Op.Bind(3, Binding(2, 0))))
        rig.engine.sent.clear()
        rig.node(3).look.emitter.emit(TAP)
        assertEquals(emptyList(), rig.replies)
    }

    @Test
    fun snapshot_keeps_nodes_and_bindings() {
        val rig = Rig().ready()
        val (text, pad) = rig.node(2) to rig.node(3)
        val emitter = pad.look.emitter
        rig.receive(snapshot(revision = 5))
        assertSame(text, rig.node(2))
        assertSame(pad, rig.node(3))
        assertSame(emitter, rig.node(3).look.emitter)
        assertEquals(listOf("connect 3"), rig.pad.journal)
        val fewer = ToRenderer.Snapshot(target(), 6, 1, listOf(record(1, VIEW, null), record(3, TEXT, text = "x")))
        rig.receive(fewer)
        assertNull(rig.store[2])
        assertNotEquals(pad, rig.node(3))
        assertEquals(listOf("connect 3", "disconnect 3"), rig.pad.journal)
    }

    @Test
    fun moving_a_node_changes_no_look() {
        val rig = Rig().ready()
        val looks = listOf(1L, 2L, 3L).map { rig.node(it).look }
        rig.receive(batch(Op.Place(2, PxRect(5, 5, 10, 10), null)))
        looks.zip(listOf(1L, 2L, 3L)).forEach { (look, id) -> assertSame(look, rig.node(id).look) }
        assertEquals(5, rig.node(2).place.rect.x)
        rig.receive(batch(Op.Move(3, 1, 0), base = 2))
        assertEquals(listOf(3L, 2L), rig.node(1).look.children.map { it.id })
        assertSame(looks[1], rig.node(2).look)
    }

    @Test
    fun number_can_be_used_again_in_one_batch() {
        val rig = Rig().ready()
        rig.receive(batch(Op.Remove(3), Op.Create(3, TEXT), say("new", node = 3), Op.Insert(3, 1, 0)))
        assertEquals("new", rig.text(3))
        assertEquals(listOf("connect 3", "disconnect 3"), rig.pad.journal)
    }

    @Test
    fun colours_and_text_change_with_the_matching_batch() {
        val rig = Rig().ready()
        val night = palette.copy(surface = Color.Black, surfaceInk = Color.White, dark = true)
        rig.renderer.offer(surroundings(theme = 1, palette = night))
        assertEquals(palette, rig.store.palette)
        rig.receive(batch(say("two"), environment = 2))
        assertEquals(night, rig.store.palette)
        assertNotNull(rig.store.text)
    }

    @Test
    fun missing_surroundings_bring_a_repair() {
        val rig = Rig().ready()
        rig.receive(batch(say("two"), environment = 7))
        assertEquals(listOf<ToEngine>(resync(2)), rig.replies)
        assertEquals("one", rig.text())
        rig.receive(snapshot(revision = 3))
        assertEquals(ToEngine.Ack(target(), 3), rig.replies.last())
    }

    @Test
    fun health_needs_something_drawn() {
        val rig = Rig().ready()
        rig.renderer.confirmHealthy()
        assertEquals(emptyList(), rig.replies)
        rig.renderer.drawn(rig.store.revision)
        rig.renderer.confirmHealthy()
        assertEquals(listOf<ToEngine>(ToEngine.Control(target(), ControlKind.ConfirmHealthy, 1)), rig.replies)
    }

    @Test
    fun confirmHealthy_confirms_presented_revision_not_unapplied_seen() {
        val rig = Rig().ready()
        rig.renderer.drawn(1L)
        // A gapped batch advances `seen` to 5 without being applied or drawn.
        rig.receive(batch(say("two"), base = 4, revision = 5))
        rig.engine.sent.clear()
        rig.renderer.confirmHealthy()
        assertEquals(
            listOf<ToEngine>(ToEngine.Control(target(), ControlKind.ConfirmHealthy, 1L)),
            rig.replies,
            "confirmHealthy must confirm presented revision, not unapplied seen revision",
        )
    }

    @Test
    fun cleanup_on_failed_first_frame_does_not_emit_observed_zero() {
        val rig = Rig()
        var connects = 0
        rig.pad.onConnect = {
            connects += 1
            if (connects == 2) error("second node broke first frame")
        }
        rig.pad.onDisconnect = { pad ->
            // Cleanup tries to emit an event while good == 0L.
            pad.emitter.emit(TAP)
        }
        rig.start()
        val firstFrame = ToRenderer.Snapshot(
            target(1), revision = 1, environment = 1,
            nodes = listOf(
                record(1, VIEW, parent = null),
                record(2, PAD, generation = 1),
                record(3, PAD, generation = 1),
            ),
        )
        rig.receive(firstFrame)
        val events = rig.engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(emptyList(), events, "cleanup after unapplied first frame must not emit observed = 0")
    }

    @Test
    fun rotation_after_terminal_renderer_fail_does_not_start_zombie_renderer_while_retry_recovers() {
        val pad = PadBinding()
        var failConnect = true
        pad.onConnect = { if (failConnect) error("broken") }
        val choices = listOf(
            ComponentChoice("@perigee/button", "@perigee/material-button"),
            ComponentChoice("@perigee/scroll", "@perigee/compose-scroll"),
            ComponentChoice("@perigee/text", "@perigee/compose-text"),
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@test/pad", pad.id),
        )
        val engine = FakeEngine(choices)
        val registry = PlatformRegistry(listOf(BuiltinsPlatformPlugin(), TestPlugin(pad)))
        val waiting = ArrayDeque<() -> Unit>()
        val host = SurfaceHost(engine, ComposeTextPort(noFonts), registry, 1, null, {}, { waiting += it })

        val lease1 = host.attach()
        lease1.offer(surroundings())
        // First failure spends the one repair allowance (attachment 1 -> 2).
        host.renderer!!.receiveForTest(snapshot(attachment = 1, environment = 1))
        assertNull(host.problem)
        assertEquals(2, engine.listeners.size)
        // Second failure exhausts allowance -> terminal SurfaceRenderer.fail().
        host.renderer!!.receiveForTest(snapshot(attachment = 2, environment = 2))
        assertEquals("renderer", host.problem?.code)
        assertNull(host.renderer)

        // Simulate rotation after terminal failure: MUST NOT attach a zombie renderer!
        lease1.end()
        val lease2 = host.attach()
        lease2.offer(surroundings(width = 800, height = 400))
        assertEquals(2, engine.listeners.size, "rotation after terminal fail() must not start a new attachment")
        assertNull(host.renderer, "rotation after terminal fail() must not recreate renderer")
        assertEquals("renderer", host.problem?.code)

        // Explicit retry() recovers cleanly and allows attaching again.
        failConnect = false
        host.retry()
        assertNull(host.problem)
        lease2.end()
        val lease3 = host.attach()
        lease3.offer(surroundings(width = 800, height = 400))
        assertEquals(3, engine.listeners.size, "retry() must allow fresh attachment")
        assertNotNull(host.renderer)
        host.renderer!!.receiveForTest(snapshot(attachment = 3, environment = 1))
        assertEquals(1L, host.renderer!!.store.revision)

        // Recoverable BlockedFallback keeps mount attached across rotation and clears on Resumed.
        engine.emitMountEvent(
            dev.perigee.api.MountEvent(
                host.mount!!,
                dev.perigee.api.MountEventKind.BlockedFallback,
                "blocked",
                "render",
                1L,
                "temporarily blocked",
                1,
            ),
        )
        while (waiting.isNotEmpty()) waiting.removeFirst()()
        assertEquals("blocked", host.problem?.code)
        assertNotNull(host.mount, "BlockedFallback keeps mount alive")

        lease3.end()
        val lease4 = host.attach()
        lease4.offer(surroundings(width = 400, height = 800))
        assertEquals(4, engine.listeners.size, "BlockedFallback allows reattach on rotation")
        engine.emitMountEvent(
            dev.perigee.api.MountEvent(
                host.mount!!,
                dev.perigee.api.MountEventKind.Resumed,
                "",
                "",
                1L,
                "resumed",
                0,
            ),
        )
        while (waiting.isNotEmpty()) waiting.removeFirst()()
        assertNull(host.problem, "Resumed clears BlockedFallback problem")

        lease4.end()
        host.dispose()
    }

    @Test
    fun registry_refuses_what_it_cannot_tell_apart_or_draw() {
        assertFailsWith<IllegalArgumentException> {
            PlatformRegistry(listOf(TestPlugin(PadBinding(), PadBinding())))
        }
        val registry = PlatformRegistry(listOf(TestPlugin(PadBinding())))
        assertFailsWith<IllegalArgumentException> {
            registry.select(listOf(dev.perigee.api.ComponentChoice("@test/pad", "@test/other")))
        }
        assertFailsWith<IllegalArgumentException> {
            registry.select(listOf(dev.perigee.api.ComponentChoice("@test/pad", null)))
        }
    }

    @Test
    fun rotation_does_not_reset_repair_allowance() {
        val pad = PadBinding()
        var failConnect = true
        pad.onConnect = { if (failConnect) error("broken") }
        val choices = listOf(
            ComponentChoice("@perigee/button", "@perigee/material-button"),
            ComponentChoice("@perigee/scroll", "@perigee/compose-scroll"),
            ComponentChoice("@perigee/text", "@perigee/compose-text"),
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@test/pad", pad.id),
        )
        val engine = FakeEngine(choices)
        val registry = PlatformRegistry(listOf(BuiltinsPlatformPlugin(), TestPlugin(pad)))
        val waiting = ArrayDeque<() -> Unit>()
        val host = SurfaceHost(engine, ComposeTextPort(noFonts), registry, 1, null, {}, { waiting += it })

        // First attachment fails once and spends the mount's one repair allowance.
        val lease1 = host.attach()
        lease1.offer(surroundings())
        host.renderer!!.receiveForTest(snapshot(attachment = 1, environment = 1))
        assertNull(host.problem, "first failure should spend the one repair")
        assertEquals(2, engine.listeners.size)

        // Simulate activity rotation: detach old lease and attach a new one on the same mount.
        lease1.end()
        val lease2 = host.attach()
        lease2.offer(surroundings(width = 800, height = 400))
        assertEquals(3, engine.listeners.size)

        // Failing again after rotation must NOT grant another repair.
        host.renderer!!.receiveForTest(snapshot(attachment = 3, environment = 1))
        assertEquals("renderer", host.problem?.code)
        assertEquals(3, engine.listeners.size)

        // Explicit retry resets the repair allowance and lets a new mount recover once again.
        host.retry()
        assertNull(host.renderer, "retry must clear stopped renderer immediately")
        assertNull(host.mount)
        assertNull(host.problem)
        assertEquals(0L, host.presented)

        val lease3 = host.attach()
        lease3.offer(surroundings())
        val firstAfterRetry = engine.listeners.size.toLong()
        host.renderer!!.receiveForTest(snapshot(attachment = firstAfterRetry, environment = 1))
        assertNull(host.problem, "retry should restore one repair allowance")

        // Succeeding and confirming a healthy frame closes the incident and restores the allowance.
        failConnect = false
        val repaired = engine.listeners.size.toLong()
        host.renderer!!.receiveForTest(snapshot(attachment = repaired, environment = 2))
        host.renderer!!.drawn(1L)
        host.confirmHealthy()

        failConnect = true
        lease3.end()
        val lease4 = host.attach()
        lease4.offer(surroundings(width = 600, height = 800))
        val afterHealthy = engine.listeners.size.toLong()
        host.renderer!!.receiveForTest(snapshot(attachment = afterHealthy, environment = 1))
        assertNull(host.problem, "confirmHealthy should reset the repair allowance")
        lease4.end()
        host.dispose()
    }

    @Test
    fun clear_resets_text_and_palette_state() {
        val rig = Rig().ready()
        assertNotNull(rig.store.text)
        assertNotNull(rig.store.palette)
        rig.store.clear()
        assertEquals(emptyList(), rig.store.roots)
        assertEquals(0L, rig.store.revision)
        assertNull(rig.store.text)
        assertNull(rig.store.palette)
    }

    @Test
    fun onDrawn_defers_presented_write_off_draw_pass() {
        val rig = Rig().ready()
        rig.renderer.onDrawn(1L)
        assertEquals(0L, rig.renderer.presented, "must not mutate state synchronously during draw")
        rig.main()
        assertEquals(1L, rig.renderer.presented)

        // A queued callback from a stopped attachment must not update the new attachment.
        rig.renderer.onDrawn(2L)
        rig.renderer.stop()
        rig.renderer.start()
        rig.main()
        assertEquals(0L, rig.renderer.presented)
    }

    @Test
    fun themeClock_does_not_mutate_on_pure_reads_and_survives_rotation() {
        val clock = ThemeClock()
        val night = palette.copy(surface = Color.Black, surfaceInk = Color.White, dark = true)
        // Pure reads before commit (e.g. abandoned composition) do not advance the clock.
        assertEquals(1, clock.nextFor(palette))
        assertEquals(1, clock.nextFor(palette))
        clock.commit(palette, 1)
        assertEquals(1, clock.nextFor(palette))
        assertEquals(2, clock.nextFor(night))
        assertEquals(2, clock.nextFor(night))
        clock.commit(night, 2)
        assertEquals(2, clock.nextFor(night))
        assertEquals(3, clock.nextFor(palette))
    }

    @Test
    fun borderGeometry_clamps_small_and_zero_nodes() {
        val normal = checkNotNull(borderGeometry(Size(100f, 40f), border = 2f, radius = 8f))
        assertEquals(Offset(1f, 1f), normal.topLeft)
        assertEquals(Size(98f, 38f), normal.size)
        assertEquals(7f, normal.cornerRadius)
        assertEquals(2f, normal.strokeWidth)

        val tiny = checkNotNull(borderGeometry(Size(2f, 2f), border = 6f, radius = 8f))
        assertEquals(Offset(1f, 1f), tiny.topLeft)
        assertEquals(Size(0f, 0f), tiny.size)
        assertEquals(0f, tiny.cornerRadius)
        assertEquals(2f, tiny.strokeWidth)

        assertNull(borderGeometry(Size(0f, 10f), border = 2f, radius = 4f))
        assertNull(borderGeometry(Size(10f, 10f), border = 0f, radius = 4f))
    }

    @Test
    fun incremental_batch_commits_create_set_move_remove_and_replace() {
        val rig = Rig().start()
        val initial = ToRenderer.Snapshot(
            target(), revision = 1, environment = 1,
            nodes = listOf(
                record(1, VIEW, parent = null),
                record(2, VIEW, parent = 1),
                record(3, TEXT, parent = 2, text = "leaf"),
                record(4, PAD, parent = 1, generation = 1),
                record(5, VIEW, parent = null),
            ),
        )
        rig.receive(initial)
        assertEquals(5, rig.store.size)
        assertEquals(listOf(1L, 5L), rig.store.roots.map { it.id })
        val node1 = rig.node(1)
        val node2 = rig.node(2)
        val node3 = rig.node(3)
        val node4 = rig.node(4)
        val node5 = rig.node(5)
        val look5Before = node5.look

        // Create + Set + Insert + Place under node 2 (root 5 and node 1 untouched).
        val look1Before = node1.look
        rig.receive(
            batch(
                Op.Create(6, TEXT),
                say("added", node = 6),
                Op.Insert(6, 2, 1),
                Op.Place(6, PxRect(1, 2, 30, 40), null),
                base = 1, revision = 2,
            ),
        )
        assertEquals(6, rig.store.size)
        assertEquals("added", rig.text(6))
        assertEquals(listOf(3L, 6L), rig.node(2).look.children.map { it.id })
        assertEquals(2L, rig.node(6).parent)
        assertSame(look1Before, rig.node(1).look, "untouched ancestor must not rebuild Look")
        assertSame(look5Before, rig.node(5).look, "untouched root must not rebuild Look")

        // Single-node Set + Place leaves roots and unrelated nodes untouched.
        val rootsBefore = rig.store.roots
        val look2Before = rig.node(2).look
        rig.receive(
            batch(
                say("updated", node = 3),
                Op.Place(3, PxRect(4, 5, 60, 20), null),
                base = 2, revision = 3,
            ),
        )
        assertEquals("updated", rig.text(3))
        assertEquals(PxRect(4, 5, 60, 20), rig.node(3).place.rect)
        assertSame(rootsBefore, rig.store.roots)
        assertSame(look2Before, rig.node(2).look)
        assertSame(node3, rig.node(3))

        // No-op Move (same parent, same index) and root no-op Move leave Look and roots identical.
        val look2BeforeNoOp = rig.node(2).look
        rig.receive(
            batch(
                Op.Move(3, 2, 0),
                Op.Move(5, SURFACE, 1),
                base = 3, revision = 4,
            ),
        )
        assertSame(look2BeforeNoOp, rig.node(2).look)
        assertSame(rootsBefore, rig.store.roots)

        // Move child across containers (move 6 from 2 to 5) and reorder roots (move 5 to 0).
        val look6Before = rig.node(6).look
        rig.receive(
            batch(
                Op.Move(6, 5, 0),
                Op.Move(5, SURFACE, 0),
                base = 4, revision = 5,
            ),
        )
        assertEquals(listOf(5L, 1L), rig.store.roots.map { it.id })
        assertEquals(listOf(3L), rig.node(2).look.children.map { it.id })
        assertEquals(listOf(6L), rig.node(5).look.children.map { it.id })
        assertEquals(5L, rig.node(6).parent)
        assertSame(look6Before, rig.node(6).look)

        // Remove nested subtree (2 -> 3) drops both parent and descendant from the store.
        rig.receive(batch(Op.Remove(2), base = 5, revision = 6))
        assertEquals(4, rig.store.size)
        assertNull(rig.store[2])
        assertNull(rig.store[3])
        assertEquals(listOf(4L), rig.node(1).look.children.map { it.id })

        // Replace node 4 (PAD -> TEXT) under the same ID in one incremental batch.
        rig.receive(
            batch(
                Op.Remove(4),
                Op.Create(4, TEXT),
                say("replaced", node = 4),
                Op.Insert(4, 1, 0),
                base = 6, revision = 7,
            ),
        )
        assertEquals(4, rig.store.size)
        assertNotEquals(node4, rig.node(4))
        assertEquals("replaced", rig.text(4))
        assertSame(rig.node(4), rig.node(1).look.children.single())
        assertEquals(listOf("connect 4", "disconnect 4"), rig.pad.journal)

        // Snapshot repair after incremental edits keeps matching nodes and prunes dropped ones.
        val replacementText4 = rig.node(4)
        rig.receive(
            ToRenderer.Snapshot(
                target(), revision = 8, environment = 1,
                nodes = listOf(
                    record(1, VIEW, parent = null),
                    record(4, TEXT, parent = 1, text = "kept"),
                ),
            ),
        )
        assertEquals(2, rig.store.size)
        assertSame(node1, rig.node(1))
        assertSame(replacementText4, rig.node(4))
        assertEquals("kept", rig.text(4))
        assertNull(rig.store[5])
        assertNull(rig.store[6])
        assertEquals(listOf(1L), rig.store.roots.map { it.id })
    }

    @Test
    fun stage_and_commit_failure_leave_store_unchanged() {
        class ExplodingProps(val failOnEquals: Boolean = false) {
            override fun equals(other: Any?): Boolean {
                if (failOnEquals || (other as? ExplodingProps)?.failOnEquals == true) {
                    throw IllegalStateException("boom")
                }
                return other is ExplodingProps
            }

            override fun hashCode(): Int = failOnEquals.hashCode()
        }

        val explodingCodec = object : dev.perigee.api.ComponentCodec<ExplodingProps> {
            override val name = "@test/exploding"
            override val version = "1.0"
            override val fingerprint = 2L
            override val initial = ExplodingProps()
            override fun set(props: ExplodingProps, id: Int, value: PropValue) =
                ExplodingProps(failOnEquals = value.bool())
            override fun reset(props: ExplodingProps, id: Int) = initial
        }
        val explodingBinding = object : ComponentBinding<ExplodingProps> {
            override val codec = explodingCodec
            override val id = "@test/exploding-control"
            override val design = "@test/design"
            override val behaviors = emptyList<String>()

            @androidx.compose.runtime.Composable
            override fun Render(node: NodeScope<ExplodingProps>, modifier: androidx.compose.ui.Modifier) = Unit
        }
        val pad = PadBinding()
        val bindings = components(pad) + explodingBinding
        val explodingKind = bindings.size
        val store = NodeStore(bindings)
        val link = object : Link {
            override fun send(node: Long, generation: Int, payload: EventPayload) = Unit
            override fun reportIsland(
                node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
            ) = Unit
        }
        val env1 = surroundings()
        val initial = ToRenderer.Snapshot(
            target(), revision = 1, environment = 1,
            nodes = listOf(
                record(1, VIEW, parent = null),
                record(2, TEXT, parent = 1, text = "one"),
                record(3, PAD, parent = 1, generation = 1),
                record(4, explodingKind, parent = 1),
            ),
        )
        store.commit(store.stage(initial), revision = 1, envRev = 1, surroundings = env1, link = link)
        assertEquals(4, store.size)
        val oldPad = store[3]!!
        val oldRoot = store[1]!!

        // 1. Staging failure mid-batch leaves store untouched.
        assertFailsWith<Refusal.Gap> {
            store.stage(
                batch(
                    Op.Create(5, TEXT),
                    Op.Insert(5, 1, 0),
                    Op.Remove(3),
                    say("two", node = 2),
                    Op.Set(999, mapOf(1 to PropValue.Str("missing"))),
                    base = 1, revision = 2,
                ),
            )
        }
        assertEquals(4, store.size)
        assertNull(store[5])
        assertSame(oldPad, store[3])
        assertEquals("one", (store[2]!!.look.props as dev.perigee.builtins.generated.TextProps).text.plain)

        // 2. Commit failure inside Snapshot.withMutableSnapshot rolls back snapshot state and
        //    leaves `nodes`, `roots`, `revision`, and existing Node fields untouched.
        val failingBatch = batch(
            say("two", node = 2),
            Op.Remove(3),
            Op.Create(5, TEXT),
            say("five", node = 5),
            Op.Insert(5, 1, 0),
            Op.Set(4, mapOf(1 to PropValue.Bool(true))),
            base = 1, revision = 2,
        )
        val staged = store.stage(failingBatch)
        val night = palette.copy(surface = Color.Black, surfaceInk = Color.White, dark = true)
        val env2 = surroundings(theme = 2, palette = night)
        val err = assertFailsWith<IllegalStateException> {
            store.commit(staged, revision = 2, envRev = 2, surroundings = env2, link = link)
        }
        assertEquals("boom", err.message)

        // Store must be completely consistent with revision 1.
        assertEquals(4, store.size)
        assertNull(store[5], "newly created node must not enter nodes on failed commit")
        assertSame(oldPad, store[3], "removed node must remain in nodes on failed commit")
        assertSame(oldRoot, store[1])
        assertEquals("one", (store[2]!!.look.props as dev.perigee.builtins.generated.TextProps).text.plain)
        assertEquals(listOf(2L, 3L, 4L), store[1]!!.look.children.map { it.id })
        assertEquals(listOf(1L), store.roots.map { it.id })
        assertEquals(1L, store.revision)
        assertEquals(env1.palette, store.palette)
        assertSame(env1.text, store.text)
        assertEquals(1L, oldPad.parent)

        // A valid incremental batch still commits cleanly after the failed one.
        val recovery = store.stage(batch(say("recovered", node = 2), base = 1, revision = 2))
        store.commit(recovery, revision = 2, envRev = 2, surroundings = env2, link = link)
        assertEquals(2L, store.revision)
        assertEquals("recovered", (store[2]!!.look.props as dev.perigee.builtins.generated.TextProps).text.plain)
        assertEquals(night, store.palette)
    }

    @Test
    fun staged_incremental_batches_avoid_unnecessary_copies() {
        val rig = Rig().start()
        rig.receive(
            ToRenderer.Snapshot(
                target(), revision = 1, environment = 1,
                nodes = listOf(
                    record(1, VIEW, parent = null),
                    record(2, VIEW, parent = 1),
                    record(3, TEXT, parent = 2, text = "deep"),
                ),
            ),
        )

        // Single-node Op.Set and Op.Place do not copy rootIds, removed, or parent children.
        val setStaged = rig.store.stage(batch(say("updated", node = 3), Op.Place(3, PxRect(1, 2, 3, 4), null)))
        assertNull(setStaged.rootIds)
        assertEquals(false, setStaged.hasRemoved)
        assertEquals(setOf(3L), setStaged.drafts.keys)
        assertNull(setStaged.drafts.getValue(3L).children)

        // No-op Op.Move does not copy parent children or rootIds.
        val noOpMove = rig.store.stage(batch(Op.Move(3, 2, 0), Op.Move(1, SURFACE, 0)))
        assertNull(noOpMove.rootIds)
        assertNull(noOpMove.drafts[2L]?.children)

        // Deep Op.Insert drafts only the inserted node and its direct parent, not untouched ancestors.
        val deepInsert = rig.store.stage(batch(Op.Create(4, TEXT), Op.Insert(4, 2, 1)))
        assertNull(deepInsert.rootIds)
        assertEquals(setOf(4L, 2L), deepInsert.drafts.keys)
    }

    @Test
    fun textStyleCache_reuses_style_for_non_style_changes_and_updates_for_every_style_field() {
        val port = ComposeTextPort(noFonts)
        val env1 = port.environment(styles, androidx.compose.ui.unit.Density(1f), emptyList(), emptyMap())
        val env2 = port.environment(styles, androidx.compose.ui.unit.Density(2f), emptyList(), emptyMap())
        val base = dev.perigee.builtins.generated.TextProps(text = dev.perigee.api.RichText("hello"))
        val cache = dev.perigee.builtins.TextStyleCache(base, env1)
        val initial = cache.get(base, env1)
        assertEquals(dev.perigee.builtins.textStyleForProps(base, env1), initial)

        // Non-style fields must return the exact same cached TextStyle instance.
        val nonStyleUpdates = listOf(
            base.copy(text = dev.perigee.api.RichText("world")),
            base.copy(color = dev.perigee.api.ColorValue.Literal(1, 2, 3, 4)),
            base.copy(maxLines = 2),
            base.copy(ellipsis = false),
        )
        for (updated in nonStyleUpdates) {
            assertSame(initial, cache.get(updated, env1))
        }

        // Every style-affecting field and environment change must refresh the cached style.
        val styleUpdates = listOf(
            base.copy(role = dev.perigee.builtins.generated.TextRole.Title) to env1,
            base.copy(size = 18.0) to env1,
            base.copy(weight = 700) to env1,
            base.copy(tracking = 0.5) to env1,
            base.copy(leading = 24.0) to env1,
            base.copy(direction = dev.perigee.builtins.generated.TextDirection.Rtl) to env1,
            base.copy(align = dev.perigee.builtins.generated.TextAlign.Center) to env1,
            base to env2,
        )
        for ((props, env) in styleUpdates) {
            val expected = dev.perigee.builtins.textStyleForProps(props, env)
            val actual = cache.get(props, env)
            assertEquals(expected, actual)
            assertSame(actual, cache.get(props.copy(text = dev.perigee.api.RichText("again")), env))
        }
    }

    @Test
    fun composeTextPort_fast_paths_preserve_parity_and_generation_lookup() {
        val port = ComposeTextPort(noFonts)
        val env1 = port.environment(styles, androidx.compose.ui.unit.Density(1f), emptyList(), emptyMap())
        val env2 = port.environment(styles, androidx.compose.ui.unit.Density(2f), emptyList(), emptyMap())
        assertSame(env2, port.find(env2.metrics.generation))
        assertSame(env1, port.find(env1.metrics.generation))

        // Default role recipes reuse cached TextStyle instances and equal textStyleFor().
        for (role in dev.perigee.api.TypeRole.entries) {
            val recipe = dev.perigee.api.TextRecipe(role)
            val first = measureStyleFor(recipe, env1)
            val second = measureStyleFor(recipe, env1)
            assertSame(first, second)
            assertEquals(textStyleFor(recipe, env1), first)
        }
        val custom = dev.perigee.api.TextRecipe(
            dev.perigee.api.TypeRole.Body, size = 20.0, weight = 600, tracking = 0.5,
            leading = 28.0, direction = dev.perigee.api.Flow.Rtl,
        )
        assertEquals(textStyleFor(custom, env1), measureStyleFor(custom, env1))

        // measureAnnotated matches annotated() across empty, plain, color-only, styled, and multi-span inputs.
        assertEquals(annotated(emptyList()), measureAnnotated(emptyList()))
        val plain = listOf(dev.perigee.api.TextSpan("hello"))
        assertEquals(annotated(plain), measureAnnotated(plain))
        val colorOnly = listOf(
            dev.perigee.api.TextSpan("tinted", color = dev.perigee.api.ColorValue.Literal(1, 2, 3, 4)),
        )
        assertEquals("tinted", measureAnnotated(colorOnly).text)
        assertEquals(emptyList(), measureAnnotated(colorOnly).spanStyles)
        val styled = listOf(dev.perigee.api.TextSpan("bold", weight = 700, italic = true))
        assertEquals(annotated(styled), measureAnnotated(styled))
        val multi = listOf(
            dev.perigee.api.TextSpan("a"),
            dev.perigee.api.TextSpan("b", size = 18.0),
        )
        assertEquals(annotated(multi), measureAnnotated(multi))
    }

    @Test
    fun nodeScope_exposes_live_attachment_for_controller_lease_verification_and_clears_on_disconnect() {
        val rig = Rig()
        var connectAttachment = -1L
        var disconnectAttachment = -1L
        rig.pad.onConnect = { scope -> connectAttachment = scope.attachment }
        rig.pad.onDisconnect = { scope -> disconnectAttachment = scope.attachment }

        rig.start().receive(snapshot(attachment = 1))
        val padScope = rig.node(3).scope
        assertEquals(1L, connectAttachment)
        assertEquals(1L, padScope.attachment)

        val kindHash = dev.perigee.api.handleKindHash("@test/pad", "controller")
        val lease = dev.perigee.api.HandleLease(leaseId = 7L, attachment = 1L, kindHash = kindHash, generation = 1L)
        val registry = dev.perigee.api.ControllerLeaseRegistry()
        val controller = "pad-controller"
        registry.authorize(lease, nodeId = 3L, controller = controller)

        assertSame(
            controller,
            registry.acquire(lease, padScope.attachment, padScope.id, kindHash, String::class.java),
        )
        // Wrong node scope on the same attachment cannot acquire node 3's lease.
        val textScope = rig.node(2).scope
        assertEquals(1L, textScope.attachment)
        assertNull(registry.acquire(lease, textScope.attachment, textScope.id, kindHash, String::class.java))

        // After disconnect, attachment becomes 0L and lease acquisition fails.
        rig.receive(batch(Op.Remove(3)))
        assertEquals(0L, disconnectAttachment)
        assertEquals(0L, padScope.attachment)
        assertNull(registry.acquire(lease, padScope.attachment, padScope.id, kindHash, String::class.java))
    }

    @Test
    fun pure_palette_change_applies_immediately_and_still_notifies_engine() {
        val port = ComposeTextPort(noFonts)
        val initial = surroundings(theme = 0, palette = palette, port = port)
        val rig = Rig().start(initial)
        rig.receive(snapshot(revision = 1, environment = 1))
        rig.engine.sent.clear()

        val night = palette.copy(surface = Color.Black, surfaceInk = Color.White, dark = true)
        val darkSurroundings = surroundings(theme = 1, palette = night, port = port)
        rig.renderer.offer(darkSurroundings)

        // Applied immediately on UI thread before any engine batch arrives.
        assertEquals(night, rig.store.palette)
        assertEquals(1L, rig.renderer.paletteRevision)
        assertEquals(0L, rig.renderer.palettePresented)
        // Engine still receives the environment update asynchronously.
        val envMessages = rig.engine.sent.filterIsInstance<ToEngine.Surroundings>()
        assertEquals(1, envMessages.size)
        assertEquals(2L, envMessages.single().revision)
        assertEquals(1, envMessages.single().environment.themeRevision)

        // Draw phase notes the local palette repaint off the draw pass.
        rig.renderer.onDrawn(rig.store.revision, rig.renderer.paletteRevision)
        assertEquals(0L, rig.renderer.palettePresented)
        rig.main()
        assertEquals(1L, rig.renderer.palettePresented)

        // An in-flight batch for the older environment must not flash back to the old palette.
        rig.receive(batch(say("inflight"), base = 1, revision = 2, environment = 1))
        assertEquals("inflight", rig.text())
        assertEquals(night, rig.store.palette)

        // The engine's confirmation batch for the new environment settles cleanly.
        rig.receive(batch(base = 2, revision = 3, environment = 2))
        assertEquals(night, rig.store.palette)
    }

    @Test
    fun non_palette_environment_change_does_not_take_local_palette_shortcut() {
        val port = ComposeTextPort(noFonts)
        val initial = surroundings(width = 400, theme = 0, palette = palette, port = port)
        val rig = Rig().start(initial)
        rig.receive(snapshot(revision = 1, environment = 1))
        rig.engine.sent.clear()

        val night = palette.copy(surface = Color.Black, surfaceInk = Color.White, dark = true)
        // Both width and palette changed: must wait for engine layout batch.
        val resizedNight = surroundings(width = 800, theme = 1, palette = night, port = port)
        rig.renderer.offer(resizedNight)
        assertEquals(palette, rig.store.palette)
        assertEquals(0L, rig.renderer.paletteRevision)

        // Both fontScale and palette changed: must wait for engine batch.
        val scaledNight = initial.copy(
            environment = initial.environment.copy(fontScale = 1.3f, themeRevision = 2),
            palette = night,
        )
        rig.renderer.offer(scaledNight)
        assertEquals(palette, rig.store.palette)
        assertEquals(0L, rig.renderer.paletteRevision)

        // Matching engine batch commits the new palette atomically.
        rig.receive(batch(base = 1, revision = 2, environment = 3))
        assertEquals(night, rig.store.palette)
    }
}
