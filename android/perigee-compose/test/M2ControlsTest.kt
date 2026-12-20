package dev.perigee.compose

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import dev.perigee.api.Binding
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ComponentCodec
import dev.perigee.api.EventPayload
import dev.perigee.api.Json
import dev.perigee.api.MountId
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PropValue
import dev.perigee.api.PxRect
import dev.perigee.api.PxSize
import dev.perigee.api.Target
import dev.perigee.api.ToEngine
import dev.perigee.api.ToRenderer
import dev.perigee.builtins.BackOutcome
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.builtins.FoundationButtonPlugin
import dev.perigee.builtins.StackBackController
import dev.perigee.builtins.TextInputBinding
import dev.perigee.builtins.TextInputEditorState
import dev.perigee.builtins.ViewportThrottle
import dev.perigee.builtins.activeStackChild
import dev.perigee.builtins.contentScaleFor
import dev.perigee.builtins.effectiveStackCanDismiss
import dev.perigee.builtins.generated.ImageCodec
import dev.perigee.builtins.generated.ImageFit
import dev.perigee.builtins.generated.ImageProps
import dev.perigee.builtins.generated.ListAxis
import dev.perigee.builtins.generated.ListCodec
import dev.perigee.builtins.generated.ListProps
import dev.perigee.builtins.generated.ScreenCodec
import dev.perigee.builtins.generated.ScreenProps
import dev.perigee.builtins.generated.SheetCodec
import dev.perigee.builtins.generated.SheetDetent
import dev.perigee.builtins.generated.SheetProps
import dev.perigee.builtins.generated.SliderCodec
import dev.perigee.builtins.generated.SliderProps
import dev.perigee.builtins.generated.StackCodec
import dev.perigee.builtins.generated.StackOnTransitionPhase
import dev.perigee.builtins.generated.StackProps
import dev.perigee.builtins.generated.SwitchCodec
import dev.perigee.builtins.generated.SwitchProps
import dev.perigee.builtins.generated.TabsCodec
import dev.perigee.builtins.generated.TabsProps
import dev.perigee.builtins.generated.TextInputCodec
import dev.perigee.builtins.generated.TextInputProps
import dev.perigee.builtins.handleSheetDismissAttempt
import dev.perigee.builtins.parseTabLabels
import dev.perigee.builtins.sliderRange
import dev.perigee.builtins.sliderSteps
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private val M2_RECT = PxRect(0, 0, 360, 640)

private fun eventMask(vararg events: Int): Int =
    events.fold(0) { acc, event -> acc or (1 shl (event - 1)) }

private object DisplayLabelAsEditorBinding : ComponentBinding<TextInputProps> {
    override val codec: ComponentCodec<TextInputProps> = TextInputCodec
    override val id: String = "@test/display-label-as-editor"
    override val design: String = "@test/broken"
    override val behaviors: List<String> = listOf("accessible_name")

    @Composable
    override fun Render(node: NodeScope<TextInputProps>, modifier: Modifier) = Unit
}

class M2ControlsTest {
    private fun allBuiltinChoices(registry: PlatformRegistry): List<ComponentChoice> =
        registry.controls
            .filter { it.design == BuiltinsPlatformPlugin.DESIGN }
            .sortedBy { it.component }
            .map { ComponentChoice(it.component, it.id) }

    @Suppress("UNCHECKED_CAST")
    @Test
    fun all_13_builtins_match_providers_fixture_and_reject_text_label_for_text_input() {
        var root = File("").absoluteFile
        while (!File(root, "crates").exists()) root = root.parentFile!!
        val file = File(root, "crates/perigee-builtins/generated/fixtures/providers.json")
        val cases = (Json(file.readText()).value() as Map<String, List<Map<String, Any?>>>).getValue("cases")
        assertEquals(13, cases.size, "4 M1 + 9 M2 built-ins")

        val registry = PlatformRegistry(
            listOf(
                BuiltinsPlatformPlugin(),
                FoundationButtonPlugin(),
                TestPlugin(DisplayLabelAsEditorBinding),
            ),
            design = BuiltinsPlatformPlugin.DESIGN,
        )
        val choices = allBuiltinChoices(registry)
        assertEquals(13, choices.size)
        val selected = registry.select(choices)
        val byName = selected.associateBy { it.codec.name }

        // Fixed control metrics declared by Switch, Slider and Image match Surroundings defaults.
        for (metric in listOf("switch", "slider", "image")) {
            assertTrue(metric in DEFAULT_CONTROL_METRICS, "default metric $metric")
        }
        assertTrue("switch" in byName.getValue("@perigee/switch").metrics)
        assertTrue("slider" in byName.getValue("@perigee/slider").metrics)
        assertTrue("image" in byName.getValue("@perigee/image").metrics)

        // Offering @perigee/compose-text (a display label) for @perigee/text-input MUST be rejected.
        val wrongComp = assertFailsWith<IllegalArgumentException> {
            registry.resolve(
                choices,
                design = BuiltinsPlatformPlugin.DESIGN,
                overrides = mapOf("@perigee/text-input" to "@perigee/compose-text"),
            )
        }
        assertTrue(wrongComp.message.orEmpty().contains("draws a different component"))

        // Offering a TextInput provider lacking editable/ime/focus/keyboard/disabled behaviors MUST be rejected.
        val missingBehaviors = assertFailsWith<IllegalArgumentException> {
            registry.resolve(
                choices,
                design = BuiltinsPlatformPlugin.DESIGN,
                overrides = mapOf("@perigee/text-input" to DisplayLabelAsEditorBinding.id),
            )
        }
        val message = missingBehaviors.message.orEmpty()
        assertTrue(message.contains("editable"), message)
        assertTrue(message.contains("ime"), message)
    }

    @Test
    fun textInput_editor_sequencing_ime_deferral_bounds_and_reset() {
        val state = TextInputEditorState(initialText = "hello", initialSeq = 40)

        // Two live user edits advance localSeq to 41, then 42.
        val edit41 = state.onUserValueChange(TextFieldValue("hello!", TextRange(6)))
        assertNotNull(edit41)
        assertEquals(41, edit41.seq)
        assertEquals(6, edit41.selectionStart)
        assertEquals(6, edit41.selectionEnd)

        val edit42 = state.onUserValueChange(TextFieldValue("hello!!", TextRange(7)))
        assertNotNull(edit42)
        assertEquals(42, edit42.seq)

        // Stale delayed programmatic clear based on edit 41 MUST be ignored while edit 42 is live.
        assertFalse(state.applyProgrammatic(text = "", editSeq = 41))
        assertEquals("hello!!", state.fieldValue.text)
        assertEquals(42, state.localSeq)

        // Programmatic replacement at current/newer sequence applies cleanly.
        assertTrue(state.applyProgrammatic(text = "cleared", editSeq = 42))
        assertEquals("cleared", state.fieldValue.text)
        assertEquals(TextRange(7), state.fieldValue.selection)

        // Active IME composition defers programmatic replacement until composition commits.
        val composingEdit = state.onUserValueChange(
            TextFieldValue(text = "ni", selection = TextRange(2), composition = TextRange(0, 2)),
        )
        assertNotNull(composingEdit)
        assertEquals(43, composingEdit.seq)
        assertFalse(state.applyProgrammatic(text = "from_script", editSeq = 43))
        assertEquals("ni", state.fieldValue.text, "must not disturb active IME composition")
        assertEquals("from_script" to 43, state.deferredReplacement)

        // Subcase 1: IME finishes composing without changing text -> deferred replacement applies.
        val finishSame = state.onUserValueChange(
            TextFieldValue(text = "ni", selection = TextRange(2), composition = null),
        )
        assertNull(finishSame)
        assertEquals("from_script", state.fieldValue.text)
        assertNull(state.deferredReplacement)

        // Subcase 2: IME composing again, script sends replacement, then IME commits new text -> stale deferred dropped!
        val composing2 = state.onUserValueChange(
            TextFieldValue(text = "wo", selection = TextRange(2), composition = TextRange(0, 2)),
        )
        assertNotNull(composing2)
        assertEquals(44, composing2.seq)
        assertFalse(state.applyProgrammatic(text = "stale_override", editSeq = 44))
        val committed = state.onUserValueChange(
            TextFieldValue(text = "我", selection = TextRange(1), composition = null),
        )
        assertNotNull(committed)
        assertEquals(45, committed.seq)
        assertEquals("我", state.fieldValue.text, "committed IME text wins over stale deferred replacement")
        assertNull(state.deferredReplacement)

        // UTF-16 selection clamping handles out-of-range offsets safely.
        val clamped = TextInputEditorState.clampSelection(
            TextFieldValue(text = "ab", selection = TextRange(0, 99), composition = TextRange(1, 50)),
        )
        assertEquals(TextRange(0, 2), clamped.selection)
        assertEquals(TextRange(1, 2), clamped.composition)

        // reset() clears local draft, sequence counters and deferred replacement.
        assertFalse(state.applyProgrammatic(text = "x", editSeq = 44))
        state.reset(initialText = "fresh", initialSeq = 0)
        assertEquals("fresh", state.fieldValue.text)
        assertEquals(0, state.localSeq)
        assertEquals(0, state.lastAppliedSeq)
        assertNull(state.deferredReplacement)
    }

    @Test
    fun controls_helpers_and_binding_reset_work_deterministically() {
        assertEquals(0f..1f, sliderRange(0.0, 1.0))
        assertTrue(sliderRange(5.0, 5.0).endInclusive > 5f)
        assertEquals(0, sliderSteps(0.0, 1.0, null))
        assertEquals(0, sliderSteps(0.0, 1.0, 0.0))
        assertEquals(9, sliderSteps(0.0, 10.0, 1.0))
        assertEquals(3, sliderSteps(0.0, 1.0, 0.25))

        assertEquals(ContentScale.Fit, contentScaleFor(ImageFit.Contain))
        assertEquals(ContentScale.Crop, contentScaleFor(ImageFit.Cover))
        assertEquals(ContentScale.FillBounds, contentScaleFor(ImageFit.Fill))
        assertEquals(ContentScale.None, contentScaleFor(ImageFit.None))

        assertEquals(listOf("Home", "Feed", "Profile"), parseTabLabels("Home|Feed|Profile"))
        assertEquals(listOf("One", "Two"), parseTabLabels(" One , Two , "))
        assertEquals(emptyList(), parseTabLabels("   "))

        // ViewportThrottle coalesces tiny deltas and computes scroll velocity.
        val throttle = ViewportThrottle(minDeltaPx = 10)
        val first = throttle.sample(0, 0, 64.0, 600, nowMs = 1000L)
        assertNotNull(first)
        assertEquals(0, first.topPx)
        assertEquals(600, first.heightPx)
        assertEquals(0.0, first.velocity)

        // Sub-threshold movement is suppressed.
        assertNull(throttle.sample(0, 5, 64.0, 600, nowMs = 1050L))

        // Movement >= 10px emits with velocity (100px over 100ms = 1000 px/s).
        val moved = throttle.sample(1, 36, 64.0, 600, nowMs = 1100L)
        assertNotNull(moved)
        assertEquals(100, moved.topPx)
        assertEquals(1000.0, moved.velocity)

        // Viewport height resize emits even with identical topPx.
        val resized = throttle.sample(1, 36, 64.0, 720, nowMs = 1200L)
        assertNotNull(resized)
        assertEquals(720, resized.heightPx)
    }

    @Test
    fun navigation_back_blocking_transitions_and_list_viewport_via_surfaceReplay() {
        val registry = PlatformRegistry(
            listOf(BuiltinsPlatformPlugin()),
            design = BuiltinsPlatformPlugin.DESIGN,
        )
        val choices = allBuiltinChoices(registry)
        fun kindOf(component: String): Int = choices.indexOfFirst { it.name == component } + 1

        val engine = FakeEngine(choices)
        val replay = SurfaceReplay(engine, registry, MountId(1, 1))
        replay.attach(surroundings().environment)
        val target = Target(1, 1, 1)

        val snapshot = ToRenderer.Snapshot(
            target = target,
            revision = 1,
            environment = 1,
            nodes = listOf(
                NodeRecord(
                    id = 1,
                    kind = kindOf("@perigee/stack"),
                    parent = null,
                    props = mapOf(1 to PropValue.Str("details"), 2 to PropValue.Bool(true)),
                    binding = Binding(1, eventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION)),
                    rect = M2_RECT,
                    content = null,
                ),
                NodeRecord(
                    id = 2,
                    kind = kindOf("@perigee/screen"),
                    parent = 1,
                    props = mapOf(
                        1 to PropValue.Str("Details"),
                        2 to PropValue.Bool(true),
                        3 to PropValue.Bool(false),
                        4 to PropValue.Str("details"),
                    ),
                    binding = Binding(1, eventMask(ScreenCodec.ON_BACK_BLOCKED)),
                    rect = M2_RECT,
                    content = null,
                ),
                NodeRecord(
                    id = 3,
                    kind = kindOf("@perigee/tabs"),
                    parent = 2,
                    props = mapOf(1 to PropValue.Str("Cards"), 2 to PropValue.Str("Cards|Settings")),
                    binding = Binding(1, eventMask(TabsCodec.ON_SELECT)),
                    rect = M2_RECT,
                    content = null,
                ),
                NodeRecord(
                    id = 4,
                    kind = kindOf("@perigee/list"),
                    parent = 3,
                    props = mapOf(
                        1 to PropValue.Number(72.0),
                        2 to PropValue.Str("row-1"),
                        3 to PropValue.Whole(6),
                        4 to PropValue.Choice(0),
                    ),
                    binding = Binding(1, eventMask(ListCodec.ON_VIEWPORT)),
                    rect = M2_RECT,
                    content = PxSize(360, 1440),
                ),
                NodeRecord(
                    id = 5,
                    kind = kindOf("@perigee/sheet"),
                    parent = 2,
                    props = mapOf(
                        1 to PropValue.Bool(true),
                        2 to PropValue.Choice(SheetDetent.Large.ordinal),
                        3 to PropValue.Bool(false),
                    ),
                    binding = Binding(1, eventMask(SheetCodec.ON_DISMISS, SheetCodec.ON_BACK_BLOCKED)),
                    rect = M2_RECT,
                    content = null,
                ),
                NodeRecord(
                    id = 6,
                    kind = kindOf("@perigee/switch"),
                    parent = 4,
                    props = mapOf(1 to PropValue.Bool(true), 2 to PropValue.Bool(false), 3 to PropValue.Str("Wi-Fi")),
                    binding = Binding(1, eventMask(SwitchCodec.ON_CHANGE)),
                    rect = PxRect(0, 0, 52, 32),
                    content = null,
                ),
                NodeRecord(
                    id = 7,
                    kind = kindOf("@perigee/slider"),
                    parent = 4,
                    props = mapOf(
                        1 to PropValue.Number(0.5),
                        2 to PropValue.Number(0.0),
                        3 to PropValue.Number(10.0),
                        4 to PropValue.Number(0.5),
                    ),
                    binding = Binding(1, eventMask(SliderCodec.ON_CHANGE, SliderCodec.ON_COMMIT)),
                    rect = PxRect(0, 40, 120, 48),
                    content = null,
                ),
                NodeRecord(
                    id = 8,
                    kind = kindOf("@perigee/image"),
                    parent = 4,
                    props = mapOf(
                        1 to PropValue.Str("drawable:card_banner"),
                        2 to PropValue.Choice(ImageFit.Cover.ordinal),
                        3 to PropValue.Color(ColorValue.Role(ColorRole.Accent, ColorPart.Fill)),
                        4 to PropValue.Str("Banner"),
                    ),
                    binding = Binding.None,
                    rect = PxRect(0, 96, 48, 48),
                    content = null,
                ),
                NodeRecord(
                    id = 9,
                    kind = kindOf("@perigee/text-input"),
                    parent = 4,
                    props = mapOf(
                        1 to PropValue.Str("Initial"),
                        2 to PropValue.Str("Type here"),
                        4 to PropValue.Bool(true),
                        6 to PropValue.Whole(3),
                    ),
                    binding = Binding(1, eventMask(TextInputCodec.ON_EDIT, TextInputCodec.ON_SUBMIT)),
                    rect = PxRect(0, 152, 200, 48),
                    content = null,
                    measureRev = 11L,
                ),
            ),
        )
        replay.deliver(snapshot)
        assertEquals(emptyList(), replay.problems)

        // Verify decoded props on all 9 M2 nodes.
        assertEquals(StackProps(activeId = "details", canDismiss = true), replay.node(1)?.props)
        assertEquals(ScreenProps(title = "Details", largeTitle = true, canDismiss = false, routeId = "details"), replay.node(2)?.props)
        assertEquals(TabsProps(selected = "Cards", labels = "Cards|Settings"), replay.node(3)?.props)
        assertEquals(ListProps(estimatedRowHeight = 72.0, anchorKey = "row-1", overscan = 6, axis = ListAxis.Vertical), replay.node(4)?.props)
        assertEquals(SheetProps(open = true, detent = SheetDetent.Large, canDismiss = false), replay.node(5)?.props)
        assertEquals(SwitchProps(checked = true, disabled = false, label = "Wi-Fi"), replay.node(6)?.props)
        assertEquals(SliderProps(value = 0.5, min = 0.0, max = 10.0, step = 0.5, disabled = false), replay.node(7)?.props)
        assertEquals(
            ImageProps(
                source = "drawable:card_banner",
                fit = ImageFit.Cover,
                tint = ColorValue.Role(ColorRole.Accent, ColorPart.Fill),
                alt = "Banner",
            ),
            replay.node(8)?.props,
        )
        assertEquals(
            TextInputProps(value = "Initial", placeholder = "Type here", disabled = false, multiline = true, secure = false, editSeq = 3),
            replay.node(9)?.props,
        )

        // Test StackBackController + Sheet dismiss + List viewport + controls through real Emitter!
        val fakeEvents = ArrayList<EventPayload>()
        val recordingLink = object : Link {
            override fun send(node: Long, generation: Int, payload: EventPayload) {
                fakeEvents += payload
            }

            override fun reportIsland(
                node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
            ) = Unit
        }
        val stackEmitter = Emitter(
            recordingLink,
            node = 1,
            binding = Binding(1, eventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION)),
        )
        val stackNode = Node(
            id = 1,
            binding = registry.select(choices)[kindOf("@perigee/stack") - 1],
            look = Look(StackProps(activeId = "details", canDismiss = true), dev.perigee.api.SharedProps(), emptyList(), stackEmitter),
            place = Place(M2_RECT, null),
        )
        val screenNode = Node(
            id = 2,
            binding = registry.select(choices)[kindOf("@perigee/screen") - 1],
            look = Look(ScreenProps(title = "Details", canDismiss = false, routeId = "details"), dev.perigee.api.SharedProps(), emptyList(), stackEmitter),
            place = Place(M2_RECT, null),
        )
        assertEquals(screenNode, activeStackChild(listOf(screenNode), "details"))
        assertFalse(effectiveStackCanDismiss(stackNode.look.props as StackProps, screenNode))

        val controller = StackBackController()
        // Blocked back emits onBackBlocked only.
        assertEquals(BackOutcome.Blocked, controller.handleBack(false, stackEmitter))
        assertEquals(listOf(StackCodec.ON_BACK_BLOCKED), fakeEvents.map { it.event })
        fakeEvents.clear()

        // Predictive back begin -> cancel emits matching token.
        val token1 = controller.beginPredictiveBack(true, stackEmitter)
        assertEquals(1, token1)
        assertEquals(1, controller.cancelPredictiveBack(stackEmitter))
        assertEquals(
            listOf(
                StackCodec.ON_TRANSITION to PropValue.Choice(StackOnTransitionPhase.Begin.ordinal),
                StackCodec.ON_TRANSITION to PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal),
            ),
            fakeEvents.map { it.event to it.fields.getValue(2) },
        )
        fakeEvents.clear()

        // Permitted back emits Begin -> Commit with token 2.
        assertEquals(BackOutcome.Committed(2), controller.handleBack(true, stackEmitter))
        assertEquals(
            listOf(
                PropValue.Whole(2) to PropValue.Choice(StackOnTransitionPhase.Begin.ordinal),
                PropValue.Whole(2) to PropValue.Choice(StackOnTransitionPhase.Commit.ordinal),
            ),
            fakeEvents.map { it.fields.getValue(1) to it.fields.getValue(2) },
        )
        fakeEvents.clear()

        // Sheet dismiss blocked vs allowed.
        val sheetEmitter = Emitter(
            recordingLink,
            node = 5,
            binding = Binding(1, eventMask(SheetCodec.ON_DISMISS, SheetCodec.ON_BACK_BLOCKED)),
        )
        assertFalse(handleSheetDismissAttempt(canDismiss = false, sheetEmitter))
        assertTrue(handleSheetDismissAttempt(canDismiss = true, sheetEmitter))
        assertEquals(listOf(SheetCodec.ON_BACK_BLOCKED, SheetCodec.ON_DISMISS), fakeEvents.map { it.event })

        // Verify live event emission & island report through SurfaceReplay!
        engine.sent.clear()
        replay.emit(3, TabsCodec.onSelect("Settings"))
        replay.emit(4, ListCodec.onViewport(topPx = 144, heightPx = 640, velocity = 320.5))
        replay.emit(6, SwitchCodec.onChange(false))
        replay.emit(7, SliderCodec.onChange(4.5))
        replay.emit(7, SliderCodec.onCommit(4.5))
        replay.emit(9, TextInputCodec.onEdit(text = "Updated", seq = 4, selectionStart = 7, selectionEnd = 7))
        replay.emit(9, TextInputCodec.onSubmit(text = "Updated"))
        replay.reportSize(9, widthPx = 220, heightPx = 96)

        val events = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(7, events.size)
        assertEquals(PropValue.Str("Settings"), events[0].payload[1])
        assertEquals(PropValue.Whole(144), events[1].payload[1])
        assertEquals(PropValue.Whole(640), events[1].payload[2])
        assertEquals(PropValue.Number(320.5), events[1].payload[3])
        assertEquals(PropValue.Bool(false), events[2].payload[1])
        assertEquals(PropValue.Number(4.5), events[3].payload[1])
        assertEquals(PropValue.Number(4.5), events[4].payload[1])
        assertEquals(PropValue.Str("Updated"), events[5].payload[1])
        assertEquals(PropValue.Whole(4), events[5].payload[2])
        assertEquals(PropValue.Str("Updated"), events[6].payload[1])

        val islandReports = engine.sent.filterIsInstance<ToEngine.IslandReport>()
        assertEquals(1, islandReports.size)
        assertEquals(9L, islandReports[0].node)
        assertEquals(11L, islandReports[0].measureRev)
        assertEquals(220, islandReports[0].widthPx)
        assertEquals(96, islandReports[0].heightPx)

        // Verify TextInputBinding.reset clears local state when handler generation bumps.
        val editorNode = Node(
            id = 9,
            binding = TextInputBinding,
            look = Look(TextInputProps(value = "Initial", editSeq = 3), dev.perigee.api.SharedProps(), emptyList(), stackEmitter),
            place = Place(PxRect(0, 0, 200, 48), null, measureRev = 11L),
        )
        @Suppress("UNCHECKED_CAST")
        val inputScope = editorNode.scope as NodeScope<TextInputProps>
        TextInputBinding.connect(inputScope)
        val editorState = TextInputBinding.stateFor(inputScope)
        editorState.onUserValueChange(TextFieldValue("dirty draft", TextRange(11)))
        assertEquals("dirty draft", editorState.fieldValue.text)

        // Batch rebinding node 9 triggers TextInputBinding.reset(node) via SurfaceReplay.
        replay.deliver(
            ToRenderer.Batch(
                target = target,
                base = 1,
                revision = 2,
                environment = 1,
                ops = listOf(
                    Op.Set(9, mapOf(1 to PropValue.Str("Rebound"), 6 to PropValue.Whole(0))),
                    Op.Bind(9, Binding(2, eventMask(TextInputCodec.ON_EDIT, TextInputCodec.ON_SUBMIT))),
                ),
            ),
        )
        assertEquals("Rebound", editorState.fieldValue.text)
        assertEquals(0, editorState.localSeq)

        replay.detach()
    }
}
