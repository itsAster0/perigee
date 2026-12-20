package dev.perigee.compose

import dev.perigee.api.Binding
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ControlKind
import dev.perigee.api.EventPayload
import dev.perigee.api.MountId
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PropValue
import dev.perigee.api.PxRect
import dev.perigee.api.SharedProps
import dev.perigee.api.Target
import dev.perigee.api.ToEngine
import dev.perigee.api.ToRenderer
import dev.perigee.builtins.BackOutcome
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.builtins.LARGE_TOP_BAR_HEIGHT_DP
import dev.perigee.builtins.ScreenBinding
import dev.perigee.builtins.StackBackController
import dev.perigee.builtins.StackBinding
import dev.perigee.builtins.TAB_BAR_HEIGHT_DP
import dev.perigee.builtins.TOP_BAR_HEIGHT_DP
import dev.perigee.builtins.TabsBinding
import dev.perigee.builtins.generated.ScreenProps
import dev.perigee.builtins.generated.StackCodec
import dev.perigee.builtins.generated.StackOnTransitionPhase
import dev.perigee.builtins.generated.StackProps
import dev.perigee.builtins.generated.TabsProps
import dev.perigee.builtins.screenBarHeightDp
import dev.perigee.builtins.tabsBarHeightDp
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotSame
import kotlin.test.assertNull
import kotlin.test.assertTrue

private val NAV_RECT = PxRect(0, 0, 360, 640)

private fun navEventMask(vararg events: Int): Int =
    events.fold(0) { acc, event -> acc or (1 shl (event - 1)) }

private class RecordingLink : Link {
    val events = ArrayList<Triple<Long, Int, EventPayload>>()
    override fun send(node: Long, generation: Int, payload: EventPayload) {
        events += Triple(node, generation, payload)
    }

    override fun reportIsland(
        node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
    ) = Unit
}

class NavigationTest {
    private fun allBuiltinChoices(registry: PlatformRegistry): List<ComponentChoice> =
        registry.controls
            .filter { it.design == BuiltinsPlatformPlugin.DESIGN }
            .sortedBy { it.component }
            .map { ComponentChoice(it.component, it.id) }

    @Suppress("UNCHECKED_CAST")
    private fun stackScope(id: Long, link: Link, props: StackProps = StackProps(), generation: Int = 1): NodeScope<StackProps> {
        val emitter = Emitter(
            link,
            node = id,
            binding = Binding(generation, navEventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION)),
        )
        val node = Node(
            id = id,
            binding = StackBinding,
            look = Look(props, SharedProps(), emptyList(), emitter),
            place = Place(NAV_RECT, null),
        )
        return node.scope as NodeScope<StackProps>
    }

    @Test
    fun stack_binding_isolates_controllers_per_node_instance_not_global_node_id() {
        val linkA = RecordingLink()
        val linkB = RecordingLink()
        // Two independent surfaces/mounts both use node id = 1L.
        val scopeA = stackScope(id = 1L, link = linkA)
        val scopeB = stackScope(id = 1L, link = linkB)

        StackBinding.connect(scopeA)
        StackBinding.connect(scopeB)

        val controllerA = StackBinding.controllerFor(scopeA)
        val controllerB = StackBinding.controllerFor(scopeB)
        assertNotSame(controllerA, controllerB, "same node.id on two surfaces must not share state")

        // Begin predictive back on surface A only; surface B must stay idle.
        assertEquals(1, controllerA.beginPredictiveBack(canDismiss = true, scopeA.emitter))
        assertEquals(1, controllerA.activeToken)
        assertNull(controllerB.activeToken)

        // Surface B independently allocates its own token 1.
        assertEquals(1, controllerB.beginPredictiveBack(canDismiss = true, scopeB.emitter))
        assertEquals(1, controllerB.activeToken)

        // Disconnecting surface A cancels and removes ONLY surface A, leaving surface B intact!
        StackBinding.disconnect(scopeA)
        assertNull(controllerA.activeToken)
        assertEquals(1, controllerB.activeToken, "disconnecting A must not disturb B")
        assertEquals(
            listOf(
                StackOnTransitionPhase.Begin.ordinal,
                StackOnTransitionPhase.Cancel.ordinal,
            ),
            linkA.events.map { (it.third.fields.getValue(2) as PropValue.Choice).index },
        )
        assertEquals(
            listOf(StackOnTransitionPhase.Begin.ordinal),
            linkB.events.map { (it.third.fields.getValue(2) as PropValue.Choice).index },
        )

        // Clean up surface B.
        StackBinding.disconnect(scopeB)
        assertNull(controllerB.activeToken)
    }

    @Test
    fun interrupted_predictive_back_cancels_on_detach_reset_and_reconnect() {
        val registry = PlatformRegistry(
            listOf(BuiltinsPlatformPlugin()),
            design = BuiltinsPlatformPlugin.DESIGN,
        )
        val choices = allBuiltinChoices(registry)
        val components = registry.select(choices)
        val stackKind = choices.indexOfFirst { it.name == "@perigee/stack" } + 1
        val engine = FakeEngine(choices)
        val waiting = ArrayDeque<() -> Unit>()
        val problems = ArrayList<SurfaceProblem>()
        val renderer = SurfaceRenderer(engine, MountId(1, 1), components, { waiting += it }, { problems += it })
        renderer.offer(surroundings())
        renderer.start()
        val target = Target(1, 1, 1)

        val snap = ToRenderer.Snapshot(
            target = target,
            revision = 1,
            environment = 1,
            nodes = listOf(
                NodeRecord(
                    id = 1,
                    kind = stackKind,
                    parent = null,
                    props = mapOf(1 to PropValue.Str("detail"), 2 to PropValue.Bool(true)),
                    binding = Binding(1, navEventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION)),
                    rect = NAV_RECT,
                    content = null,
                ),
            ),
        )
        renderer.receiveForTest(snap)
        assertEquals(emptyList(), problems)
        // Initial connect with no pending token emits only Ack (no spurious cancel).
        assertEquals(
            listOf<ToEngine>(ToEngine.Ack(target, 1)),
            engine.sent.filter { it !is ToEngine.Control && it !is ToEngine.Surroundings },
        )

        @Suppress("UNCHECKED_CAST")
        val scope = renderer.store[1]!!.scope as NodeScope<StackProps>
        val controller = StackBinding.controllerFor(scope)

        // 1. Reset (handler rebind via Op.Bind) while predictive back is active emits Cancel on the new binding.
        engine.sent.clear()
        assertEquals(1, controller.beginPredictiveBack(canDismiss = true, scope.emitter))
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 1,
                revision = 2,
                environment = 1,
                ops = listOf(
                    Op.Bind(1, Binding(2, navEventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION))),
                ),
            ),
        )
        assertNull(controller.activeToken)
        val resetEvents = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(2, resetEvents.size)
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Begin.ordinal), resetEvents[0].payload[2])
        assertEquals(1, resetEvents[0].bindingGeneration)
        assertEquals(PropValue.Whole(1), resetEvents[1].payload[1])
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal), resetEvents[1].payload[2])
        assertEquals(2, resetEvents[1].bindingGeneration, "cancel after rebind uses new binding generation")

        // 2. Rotation / detach while predictive back is active emits Cancel BEFORE Detach!
        engine.sent.clear()
        assertEquals(2, controller.beginPredictiveBack(canDismiss = true, scope.emitter))
        renderer.stop()
        assertNull(controller.activeToken)
        val cancelIndex = engine.sent.indexOfLast {
            it is ToEngine.Event &&
                it.event == StackCodec.ON_TRANSITION &&
                it.payload[1] == PropValue.Whole(2) &&
                it.payload[2] == PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal)
        }
        val detachIndex = engine.sent.indexOfLast {
            it is ToEngine.Control && it.kind == ControlKind.Detach
        }
        assertTrue(cancelIndex >= 0, "detach must emit transition cancel for active predictive back")
        // The engine drops events that name a frame it never sent.
        assertEquals(2, (engine.sent[cancelIndex] as ToEngine.Event).observed)
        assertTrue(detachIndex > cancelIndex, "cancel must be sent before Detach control message")

        // 3. Reconnect onto a fresh attachment where Luau still has a pending token
        // (e.g. previous attachment died or Detach dropped Cancel): connect cancels that exact token.
        engine.sent.clear()
        val renderer2 = SurfaceRenderer(engine, MountId(1, 1), components, { waiting += it }, { problems += it })
        renderer2.offer(surroundings())
        renderer2.start()
        val target2 = Target(1, 1, 2)
        renderer2.receiveForTest(
            ToRenderer.Snapshot(
                target = target2,
                revision = 3,
                environment = 1,
                nodes = listOf(
                    NodeRecord(
                        id = 1,
                        kind = stackKind,
                        parent = null,
                        props = mapOf(
                            1 to PropValue.Str("detail"),
                            2 to PropValue.Bool(true),
                            3 to PropValue.Whole(7),
                        ),
                        binding = Binding(2, navEventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION)),
                        rect = NAV_RECT,
                        content = null,
                    ),
                ),
            ),
        )
        val reconnectEvents = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(1, reconnectEvents.size, "reconnected stack with orphaned pending transition must emit cancel")
        assertEquals(StackCodec.ON_TRANSITION, reconnectEvents[0].event)
        assertEquals(PropValue.Whole(7), reconnectEvents[0].payload[1])
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal), reconnectEvents[0].payload[2])

        // 4. Reconnect also advanced nextToken past orphaned pendingToken (7 -> 8), and removing
        // the Stack node via Op.Remove while a predictive back is active emits Cancel and removes state.
        @Suppress("UNCHECKED_CAST")
        val scope2 = renderer2.store[1]!!.scope as NodeScope<StackProps>
        val controller2 = StackBinding.controllerFor(scope2)
        engine.sent.clear()
        assertEquals(8, controller2.beginPredictiveBack(canDismiss = true, scope2.emitter))
        renderer2.receiveForTest(
            ToRenderer.Batch(
                target = target2,
                base = 3,
                revision = 4,
                environment = 1,
                ops = listOf(Op.Remove(1)),
            ),
        )
        assertNull(controller2.activeToken)
        val removeEvents = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(2, removeEvents.size)
        assertEquals(PropValue.Whole(8), removeEvents[0].payload[1])
        assertEquals(PropValue.Whole(8), removeEvents[1].payload[1])
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal), removeEvents[1].payload[2])
        renderer2.stop()
    }

    @Test
    fun stack_back_controller_cancels_in_flight_token_when_active_route_changes_while_predictable() {
        val link = RecordingLink()
        val emitter = Emitter(
            link,
            node = 10L,
            binding = Binding(1, navEventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION)),
        )
        val controller = StackBackController()

        // Initial route sync registers active route (node 2, "detail") without spurious events.
        assertNull(controller.syncRoute(activeNodeId = 2L, activeId = "detail", canPredictBack = true, emitter = emitter))
        assertEquals(emptyList(), link.events)

        // Start predictive back on route (node 2, "detail").
        assertEquals(1, controller.beginPredictiveBack(canDismiss = true, emitter))
        // Re-syncing the same route while canPredictBack stays true keeps the active token alive.
        assertNull(controller.syncRoute(activeNodeId = 2L, activeId = "detail", canPredictBack = true, emitter = emitter))
        assertEquals(1, controller.activeToken)

        // Changing activeNodeId (2 -> 3) while canPredictBack stays true cancels token 1!
        assertEquals(1, controller.syncRoute(activeNodeId = 3L, activeId = "detail", canPredictBack = true, emitter = emitter))
        assertNull(controller.activeToken)
        assertEquals(
            listOf(
                1 to StackOnTransitionPhase.Begin.ordinal,
                1 to StackOnTransitionPhase.Cancel.ordinal,
            ),
            link.events.map {
                (it.third.fields.getValue(1) as PropValue.Whole).value to
                    (it.third.fields.getValue(2) as PropValue.Choice).index
            },
        )
        link.events.clear()

        // Changing props.activeId ("detail" -> "settings") while canPredictBack stays true cancels token 2!
        assertEquals(2, controller.beginPredictiveBack(canDismiss = true, emitter))
        assertEquals(2, controller.syncRoute(activeNodeId = 3L, activeId = "settings", canPredictBack = true, emitter = emitter))
        assertNull(controller.activeToken)
        assertEquals(
            listOf(
                2 to StackOnTransitionPhase.Begin.ordinal,
                2 to StackOnTransitionPhase.Cancel.ordinal,
            ),
            link.events.map {
                (it.third.fields.getValue(1) as PropValue.Whole).value to
                    (it.third.fields.getValue(2) as PropValue.Choice).index
            },
        )
    }

    @OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
    @Test
    fun sheet_confirmValueChange_respects_updated_dismiss_detent_and_emitter() {
        val link1 = RecordingLink()
        val link2 = RecordingLink()
        val emitter1 = Emitter(
            link1,
            node = 5L,
            binding = Binding(
                1,
                navEventMask(
                    dev.perigee.builtins.generated.SheetCodec.ON_DISMISS,
                    dev.perigee.builtins.generated.SheetCodec.ON_BACK_BLOCKED,
                ),
            ),
        )
        val emitter2 = Emitter(
            link2,
            node = 5L,
            binding = Binding(
                2,
                navEventMask(
                    dev.perigee.builtins.generated.SheetCodec.ON_DISMISS,
                    dev.perigee.builtins.generated.SheetCodec.ON_BACK_BLOCKED,
                ),
            ),
        )

        // Initially dismissible and allowing partial expand.
        assertTrue(
            dev.perigee.builtins.confirmSheetValueChange(
                androidx.compose.material3.SheetValue.Hidden,
                canDismiss = true,
                skipPartial = false,
                emitter = emitter1,
            ),
        )
        assertTrue(
            dev.perigee.builtins.confirmSheetValueChange(
                androidx.compose.material3.SheetValue.PartiallyExpanded,
                canDismiss = true,
                skipPartial = false,
                emitter = emitter1,
            ),
        )

        // Updated to non-dismissible, skipping partial, and rebound to emitter2.
        assertEquals(
            false,
            dev.perigee.builtins.confirmSheetValueChange(
                androidx.compose.material3.SheetValue.Hidden,
                canDismiss = false,
                skipPartial = true,
                emitter = emitter2,
            ),
        )
        assertEquals(
            false,
            dev.perigee.builtins.confirmSheetValueChange(
                androidx.compose.material3.SheetValue.PartiallyExpanded,
                canDismiss = false,
                skipPartial = true,
                emitter = emitter2,
            ),
        )
        assertEquals(emptyList(), link1.events)
        assertEquals(
            listOf(dev.perigee.builtins.generated.SheetCodec.ON_BACK_BLOCKED),
            link2.events.map { it.third.event },
        )
    }

    @Test
    fun stack_back_controller_edge_cases_never_leave_dangling_tokens() {
        val link = RecordingLink()
        val emitter = Emitter(
            link,
            node = 10L,
            binding = Binding(1, navEventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION)),
        )
        val controller = StackBackController()

        // Starting a second predictive back while first is active cancels token 1 before beginning token 2.
        assertEquals(1, controller.beginPredictiveBack(canDismiss = true, emitter))
        assertEquals(2, controller.beginPredictiveBack(canDismiss = true, emitter))
        assertEquals(
            listOf(
                1 to StackOnTransitionPhase.Begin.ordinal,
                1 to StackOnTransitionPhase.Cancel.ordinal,
                2 to StackOnTransitionPhase.Begin.ordinal,
            ),
            link.events.map {
                (it.third.fields.getValue(1) as PropValue.Whole).value to
                    (it.third.fields.getValue(2) as PropValue.Choice).index
            },
        )
        link.events.clear()

        // Blocking back while token 2 is active cancels token 2 first, then emits onBackBlocked.
        assertEquals(BackOutcome.Blocked, controller.handleBack(canDismiss = false, emitter))
        assertNull(controller.activeToken)
        assertEquals(listOf(StackCodec.ON_TRANSITION, StackCodec.ON_BACK_BLOCKED), link.events.map { it.third.event })
        assertEquals(
            PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal),
            link.events[0].third.fields.getValue(2),
        )
        link.events.clear()

        // Duplicate cancel is a no-op.
        assertNull(controller.cancelPredictiveBack(emitter))
        assertEquals(emptyList(), link.events)
    }

    @Test
    fun screen_and_tabs_declare_bar_metrics_matching_rust_layout_and_compose_chrome() {
        // Screen declares standard and large top bar metrics matching DEFAULT_CONTROL_METRICS.
        val screenBar = ScreenBinding.metrics.getValue("screen.bar")
        val screenLargeBar = ScreenBinding.metrics.getValue("screen.bar.large_title")
        assertEquals(TOP_BAR_HEIGHT_DP, screenBar.inset.top)
        assertEquals(LARGE_TOP_BAR_HEIGHT_DP, screenLargeBar.inset.top)
        assertEquals(screenBar, DEFAULT_CONTROL_METRICS.getValue("screen.bar"))
        assertEquals(screenLargeBar, DEFAULT_CONTROL_METRICS.getValue("screen.bar.large_title"))

        // Tabs declares bottom navigation bar metric matching DEFAULT_CONTROL_METRICS.
        val tabsBar = TabsBinding.metrics.getValue("tabs.bar")
        assertEquals(TAB_BAR_HEIGHT_DP, tabsBar.inset.bottom)
        assertEquals(tabsBar, DEFAULT_CONTROL_METRICS.getValue("tabs.bar"))

        // Chrome height helpers match the declared metrics for active/inactive props.
        assertEquals(0f, screenBarHeightDp(ScreenProps(title = "")))
        assertEquals(0f, screenBarHeightDp(ScreenProps(title = "   ")))
        assertEquals(TOP_BAR_HEIGHT_DP, screenBarHeightDp(ScreenProps(title = "Details", largeTitle = false)))
        assertEquals(LARGE_TOP_BAR_HEIGHT_DP, screenBarHeightDp(ScreenProps(title = "Details", largeTitle = true)))

        assertEquals(0f, tabsBarHeightDp(TabsProps(labels = "")))
        assertEquals(0f, tabsBarHeightDp(TabsProps(labels = "   ")))
        assertEquals(TAB_BAR_HEIGHT_DP, tabsBarHeightDp(TabsProps(labels = "Cards|Settings")))
    }
}
