package dev.perigee.view

import dev.perigee.api.Binding
import dev.perigee.api.ComponentChoice
import dev.perigee.api.EventPayload
import dev.perigee.api.MotionProps
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PresenceEffect
import dev.perigee.api.PropValue
import dev.perigee.api.PxRect
import dev.perigee.api.SharedProps
import dev.perigee.api.SpringOverride
import dev.perigee.api.SwapDirection
import dev.perigee.api.Target
import dev.perigee.api.ToRenderer
import dev.perigee.api.TransitionPreset
import dev.perigee.api.TransitionRepeat
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class ViewMotionTest {
    private val frame = 1f / 60f

    @Test
    fun a_header_folds_first_and_returns_always_or_at_the_top() {
        val always = dev.perigee.builtins.generated.FoldingHeaderReturns.Always
        val top = dev.perigee.builtins.generated.FoldingHeaderReturns.Top
        assertEquals(30, foldStep(0, 100, 30, always, contentAtTop = false))
        assertEquals(10, foldStep(90, 100, 30, top, contentAtTop = false))
        assertEquals(-30, foldStep(90, 100, -30, always, contentAtTop = false))
        assertEquals(0, foldStep(90, 100, -30, top, contentAtTop = false))
        assertEquals(-90, foldStep(90, 100, -300, top, contentAtTop = true))
        assertEquals(0, foldStep(0, 0, 30, always, contentAtTop = true))
    }

    @Test
    fun spring_settles_exactly_on_its_target_at_any_damping() {
        for (damping in listOf(0.4f, 1f, 1.8f)) {
            val spring = ViewSpring(0f, 0.001f)
            spring.target = 100f
            var steps = 0
            while (spring.step(Material3SpringSpec(damping, 400f), frame)) steps += 1
            assertEquals(100f, spring.value, "damping $damping")
            assertEquals(0f, spring.velocity)
            assertTrue(steps in 5..240, "damping $damping took $steps frames")
        }
    }

    @Test
    fun spring_keeps_its_velocity_when_the_target_changes_on_the_way() {
        val spec = Material3SpringSpec(0.8f, 380f)
        val spring = ViewSpring(0f, 0.001f)
        spring.target = 100f
        repeat(4) { spring.step(spec, frame) }
        val value = spring.value
        val velocity = spring.velocity
        assertTrue(velocity > 100f)
        spring.target = 0f
        assertEquals(value, spring.value)
        assertEquals(velocity, spring.velocity)
        spring.step(spec, 0.001f)
        // It still coasts the old way before it turns.
        assertTrue(spring.value > value)
        repeat(240) { spring.step(spec, frame) }
        assertEquals(0f, spring.value)
    }

    @Test
    fun one_long_frame_lands_where_many_short_ones_do() {
        val spec = Material3SpringSpec(0.6f, 200f)
        val once = ViewSpring(0f, 0.0001f).also { it.target = 1f }
        val often = ViewSpring(0f, 0.0001f).also { it.target = 1f }
        once.step(spec, 0.2f)
        repeat(20) { often.step(spec, 0.01f) }
        assertEquals(often.value, once.value, 0.001f)
        assertEquals(often.velocity, once.velocity, 0.01f)
    }

    @Test
    fun nested_themes_replace_only_the_halves_they_name() {
        val root = ViewTheme.root { ViewPalette.Light }
        assertNull(root.motion.spec(TransitionPreset.None))
        val outer = root.nested(springs(TransitionPreset.FastSpatial to SpringOverride(damping = 0.5, stiffness = 900.0)))
        val inner = outer.nested(springs(TransitionPreset.FastSpatial to SpringOverride(stiffness = 300.0)))
        assertEquals(Material3SpringSpec(0.5f, 900f), outer.motion.fastSpatial)
        assertEquals(Material3SpringSpec(0.5f, 300f), inner.motion.fastSpatial)
        assertEquals(root.motion.slowEffects, inner.motion.slowEffects)
    }

    private fun springs(vararg changes: Pair<TransitionPreset, SpringOverride>) =
        SharedProps(motion = MotionProps(springs = mapOf(*changes)))

    @Test
    fun presence_frames_start_gone_and_end_in_place() {
        for (effect in PresenceEffect.entries - PresenceEffect.None) {
            assertEquals(0f, presenceFrame(effect, 0f, 1, 200, 100, 2f, false).alpha, "$effect")
            val there = presenceFrame(effect, 1f, 1, 200, 100, 2f, false)
            assertEquals(1f, there.alpha)
            assertEquals(0f, abs(there.translationX) + abs(there.translationY))
            assertEquals(1f, there.scale)
            assertEquals(1f, there.reveal)
        }
        val forward = presenceSide(SwapDirection.Forward, leaving = false)
        assertEquals(1, forward)
        assertEquals(-1, presenceSide(SwapDirection.Forward, leaving = true))
        assertEquals(-1, presenceSide(SwapDirection.Backward, leaving = false))
        val slide = presenceFrame(PresenceEffect.SlideX, 0f, forward, 1000, 100, 2f, false)
        assertEquals(192f, slide.translationX)
        assertEquals(-192f, presenceFrame(PresenceEffect.SlideX, 0f, forward, 1000, 100, 2f, true).translationX)
    }

    @Test
    fun loops_come_back_to_their_start() {
        val leg = loopLegSeconds(Material3SpringSpec(1f, 800f))
        assertEquals(0f, loopPhase(TransitionRepeat.Reverse, 0f, leg), 0.001f)
        assertEquals(1f, loopPhase(TransitionRepeat.Reverse, leg, leg), 0.001f)
        assertEquals(0f, loopPhase(TransitionRepeat.Reverse, 2f * leg, leg), 0.001f)
        assertEquals(0.5f, loopPhase(TransitionRepeat.Restart, leg * 1.5f, leg), 0.001f)
        assertEquals(1f, loopPhase(TransitionRepeat.None, 3f, leg))
    }

    @Test
    fun numbers_roll_only_where_they_change() {
        val up = assertNotNull(rollPlan("₹1,299", "₹1,304"))
        assertEquals(1, up.direction)
        assertEquals(listOf(RollGlyph(3, '2'), RollGlyph(4, '9'), RollGlyph(5, '9')), up.changed)
        assertEquals(-1, assertNotNull(rollPlan("10", "9")).direction)
        val longer = assertNotNull(rollPlan("99", "100"))
        assertEquals(listOf(RollGlyph(0, null), RollGlyph(1, '9'), RollGlyph(2, '9')), longer.changed)
        assertNull(rollPlan("7", "7"))
        assertNull(rollPlan("Loading", "42"))
        assertNull(rollPlan("", "42"))
        assertEquals(-1234.5, rollNumber("−1,234.5 kg"))
    }

    @Test
    fun tabs_follow_the_outer_pager_only_on_their_surface() {
        val surface = Any()
        val tabs = object : ViewPagerFollower {
            override val followedPager = "outer"
            var at = 0f
            override fun onPagerPosition(position: Float) { at = position }
        }
        val outer = PagerLink("outer", surface, 0.75f)
        val inner = PagerLink("inner", surface, 1f)
        outer.deliver(tabs, surface)
        inner.deliver(tabs, surface)
        outer.deliver(tabs, Any())
        assertEquals(0.75f, tabs.at)
        assertFalse(inner.matches(tabs, surface))
        assertFalse(outer.matches(tabs, Any()))
    }

    @Test
    fun a_bar_follows_the_content_and_settles_on_one_side() {
        assertEquals(0.75f, barCoverage(0.25f, 0.5f, 0.75f))
        assertEquals(1f, barCoverage(0.75f, 0.5f, 2f))
        assertEquals(0f, barCoverage(0.75f, -0.1f, 0f))
        assertEquals(0f, barRest(0.49f, 1f))
        assertEquals(1f, barRest(0.5f, 0.5f))
    }

    @Test
    fun a_swipe_takes_the_message_away_by_distance_or_speed() {
        assertTrue(swipeDismisses(180f, 0f, 400f, 1f))
        assertFalse(swipeDismisses(100f, 0f, 400f, 1f))
        assertTrue(swipeDismisses(-40f, -900f, 400f, 1f))
        assertFalse(swipeDismisses(180f, -900f, 400f, 1f))
    }

    @Test
    fun motion_props_need_a_view() {
        assertTrue(needsOwnView(SharedProps(motion = MotionProps(enter = PresenceEffect.Fade))))
        assertTrue(needsOwnView(SharedProps(motion = MotionProps(pulseKey = "1"))))
        assertFalse(needsOwnView(springs(TransitionPreset.FastSpatial to SpringOverride(1.0, 1.0))))
    }

    @Test
    fun the_store_reports_branches_that_come_and_go() {
        val seen = ArrayList<ViewPresenceChanges>()
        val adapter = object : ViewMountAdapter {
            override fun onNodeCreated(node: ViewNode) = Unit
            override fun onNodeUpdated(node: ViewNode) = Unit
            override fun onLayoutUpdated(
                touchedParents: Set<Long>,
                roots: List<ViewNode>,
                nodesById: Map<Long, ViewNode>,
                rootWidth: Int,
                rtl: Boolean,
                revision: Long,
            ) = Unit
            override fun onPaletteOnlyUpdate(nodes: Collection<ViewNode>) = Unit
            override fun onNodeRemoved(node: ViewNode) = Unit
            override fun onCleared(nodes: List<ViewNode>) = Unit
            override fun onPresence(changes: ViewPresenceChanges) {
                seen += changes
            }
        }
        val registry = ViewPlatformRegistry(listOf(ViewBuiltinsPlugin()))
        val store = ViewNodeStore(registry.select(listOf(ComponentChoice("@perigee/view", ViewBuiltinsPlugin.VIEW))), adapter)
        val surroundings = testSurroundings()
        val moving = mapOf(ENTER to PropValue.Choice(3), EXIT to PropValue.Choice(3))
        fun record(id: Long, parent: Long?, props: Map<Int, PropValue>) =
            NodeRecord(id, 1, parent, props, Binding.None, PxRect(0, 0, 100, 100), null)
        val snapshot = ToRenderer.Snapshot(
            target = target,
            revision = 1L,
            environment = 1L,
            nodes = listOf(record(1L, null, emptyMap()), record(2L, 1L, moving), record(3L, 2L, moving)),
        )
        store.commit(store.stage(snapshot), 1L, 1L, surroundings, link)
        // A snapshot restores what was there, so nothing arrives.
        assertEquals(0, seen.size)

        val swap = ToRenderer.Batch(
            target = target,
            base = 1L,
            revision = 2L,
            environment = 1L,
            ops = listOf(
                Op.Remove(2L),
                Op.Create(4L, 1),
                Op.Set(4L, moving + (DIRECTION to PropValue.Choice(2))),
                Op.Insert(4L, 1L, 0),
                Op.Place(4L, PxRect(0, 0, 100, 100), null),
            ),
        )
        store.commit(store.stage(swap), 2L, 1L, surroundings, link)
        val change = seen.single()
        assertEquals(listOf(4L), change.entering.map { it.id })
        // Node 3 leaves inside node 2, and the new branch gives the direction.
        assertEquals(listOf(2L to SwapDirection.Backward), change.leaving.map { it.node.id to it.direction })
    }

    private val target = Target(1, 1, 1L)

    private val link = object : ViewLink {
        override fun send(node: Long, generation: Int, payload: EventPayload) = Unit
        override fun reportIsland(node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int) = Unit
    }

    private companion object {
        const val ENTER = 0xA020
        const val EXIT = 0xA021
        const val DIRECTION = 0xA023
    }
}
