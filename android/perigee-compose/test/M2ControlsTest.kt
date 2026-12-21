package dev.perigee.compose

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.AlignmentLine
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.layout.Placeable
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.unit.constrainWidth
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
import dev.perigee.builtins.SliderBinding
import dev.perigee.builtins.StackBackController
import dev.perigee.builtins.TextInputBinding
import dev.perigee.builtins.TextInputEditorState
import dev.perigee.builtins.ViewportThrottle
import dev.perigee.builtins.activeStackChild
import dev.perigee.builtins.contentScaleFor
import dev.perigee.builtins.effectiveStackCanDismiss
import dev.perigee.builtins.measureTextInput
import dev.perigee.builtins.textInputKeyboardOptions
import dev.perigee.builtins.textInputMeasureConstraints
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
import kotlin.test.assertNotEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNotSame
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
    fun all_34_builtins_match_providers_fixture_and_reject_text_label_for_text_input() {
        var root = File("").absoluteFile
        while (!File(root, "crates").exists()) root = root.parentFile!!
        val file = File(root, "crates/perigee-builtins/generated/fixtures/providers.json")
        val cases = (Json(file.readText()).value() as Map<String, List<Map<String, Any?>>>).getValue("cases")
        assertEquals(46, cases.size, "4 M1 + 9 M2 + 33 M3 Expressive/Pager/Pdf/Web/Canvas/Overlay/Phase3b built-ins")

        val registry = PlatformRegistry(
            listOf(
                BuiltinsPlatformPlugin(),
                FoundationButtonPlugin(),
                TestPlugin(DisplayLabelAsEditorBinding),
            ),
            design = BuiltinsPlatformPlugin.DESIGN,
        )
        val choices = allBuiltinChoices(registry)
        assertEquals(46, choices.size)
        val selected = registry.select(choices)
        val byName = selected.associateBy { it.codec.name }

        // Fixed control metrics declared by built-in controls match Surroundings defaults.
        for (metric in listOf("switch", "slider", "image", "segmented", "progress", "loading_indicator", "icon", "icon_button", "checkbox", "radio", "search_bar", "picker", "nav_rail.bar", "nav_rail.bar.expanded")) {
            assertTrue(metric in DEFAULT_CONTROL_METRICS, "default metric $metric")
        }
        assertTrue("switch" in byName.getValue("@perigee/switch").metrics)
        assertTrue("slider" in byName.getValue("@perigee/slider").metrics)
        assertTrue("image" in byName.getValue("@perigee/image").metrics)
        assertTrue("segmented" in byName.getValue("@perigee/segmented").metrics)
        assertTrue("progress" in byName.getValue("@perigee/progress").metrics)
        assertTrue("loading_indicator" in byName.getValue("@perigee/loading-indicator").metrics)
        assertTrue("split_button.filled" in byName.getValue("@perigee/split-button").metrics)
        assertTrue("fab.medium" in byName.getValue("@perigee/fab").metrics)
        assertTrue("icon" in byName.getValue("@perigee/icon").metrics)
        assertTrue("icon_button" in byName.getValue("@perigee/icon-button").metrics)
        assertTrue("checkbox" in byName.getValue("@perigee/checkbox").metrics)
        assertTrue("radio" in byName.getValue("@perigee/radio").metrics)
        assertTrue("chip.filter" in byName.getValue("@perigee/chip").metrics)
        assertTrue("search_bar" in byName.getValue("@perigee/search-bar").metrics)
        assertTrue("picker" in byName.getValue("@perigee/picker").metrics)
        assertTrue("nav_rail.bar" in byName.getValue("@perigee/nav-rail").metrics)
        assertTrue("nav_rail.bar.expanded" in byName.getValue("@perigee/nav-rail").metrics)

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

        // UTF-16 surrogate pair boundary clamping: never land between high and low surrogate of "😀".
        val emojiText = "A\uD83D\uDE00B" // length 4: 'A'(0), high(1), low(2), 'B'(3)
        val clampedEmoji = TextInputEditorState.clampSelection(
            TextFieldValue(
                text = emojiText,
                selection = TextRange(2, 2),
                composition = TextRange(1, 2),
            ),
        )
        assertEquals(TextRange(1, 1), clampedEmoji.selection, "cursor mid-surrogate must step back to 1")
        assertEquals(TextRange(1, 1), clampedEmoji.composition, "composition mid-surrogate must step back to 1")

        // Reversed TextRange selection normalizes start <= end in EditEmission and clamps mid-surrogate.
        val emojiState = TextInputEditorState(initialText = emojiText, initialSeq = 0)
        val reversedEdit = emojiState.onUserValueChange(
            TextFieldValue(text = emojiText, selection = TextRange(4, 2)),
        )
        assertNotNull(reversedEdit)
        assertEquals(TextRange(4, 1), emojiState.fieldValue.selection)
        assertEquals(1, reversedEdit.selectionStart, "emitted selectionStart must be normalized min")
        assertEquals(4, reversedEdit.selectionEnd, "emitted selectionEnd must be normalized max")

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
        assertEquals(screenNode.scope, activeStackChild(listOf(screenNode.scope), "details"))
        assertFalse(effectiveStackCanDismiss(stackNode.look.props as StackProps, screenNode.scope))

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

        // Verify a separate standalone TextInput node with the same id is NOT reset by replay's batch.
        val standaloneNode = Node(
            id = 9,
            binding = TextInputBinding,
            look = Look(TextInputProps(value = "Initial", editSeq = 3), dev.perigee.api.SharedProps(), emptyList(), stackEmitter),
            place = Place(PxRect(0, 0, 200, 48), null, measureRev = 11L),
        )
        @Suppress("UNCHECKED_CAST")
        val standaloneScope = standaloneNode.scope as NodeScope<TextInputProps>
        TextInputBinding.connect(standaloneScope)
        val standaloneState = TextInputBinding.stateFor(standaloneScope)
        standaloneState.onUserValueChange(TextFieldValue("dirty draft", TextRange(11)))
        assertEquals("dirty draft", standaloneState.fieldValue.text)

        // Batch rebinding node 9 on replay resets replay's node 9 without touching standaloneNode.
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
        assertEquals("dirty draft", standaloneState.fieldValue.text)
        TextInputBinding.disconnect(standaloneScope)
        assertFalse(TextInputBinding.hasStateFor(standaloneScope))

        replay.detach()
    }

    @Test
    fun two_simultaneous_surfaces_with_same_node_id_isolate_textInput_and_slider_state() {
        val registry = PlatformRegistry(
            listOf(BuiltinsPlatformPlugin()),
            design = BuiltinsPlatformPlugin.DESIGN,
        )
        val choices = allBuiltinChoices(registry)
        val components = registry.select(choices)
        fun kindOf(component: String): Int = choices.indexOfFirst { it.name == component } + 1

        val engine = FakeEngine(choices)
        val surfaceA = SurfaceRenderer(engine, MountId(1, 1), components, {}, {})
        val surfaceB = SurfaceRenderer(engine, MountId(2, 1), components, {}, {})
        surfaceA.offer(surroundings())
        surfaceB.offer(surroundings())
        assertTrue(surfaceA.start())
        assertTrue(surfaceB.start())

        val targetA = engine.listeners[0].first
        val targetB = engine.listeners[1].first

        fun snapshotFor(target: Target, initialText: String, sliderValue: Double) = ToRenderer.Snapshot(
            target = target,
            revision = 1,
            environment = 1,
            nodes = listOf(
                NodeRecord(
                    id = 1,
                    kind = kindOf("@perigee/view"),
                    parent = null,
                    props = emptyMap(),
                    binding = Binding.None,
                    rect = M2_RECT,
                    content = null,
                ),
                NodeRecord(
                    id = 7,
                    kind = kindOf("@perigee/slider"),
                    parent = 1,
                    props = mapOf(
                        1 to PropValue.Number(sliderValue),
                        2 to PropValue.Number(0.0),
                        3 to PropValue.Number(10.0),
                    ),
                    binding = Binding(1, eventMask(SliderCodec.ON_CHANGE, SliderCodec.ON_COMMIT)),
                    rect = PxRect(0, 0, 120, 48),
                    content = null,
                ),
                NodeRecord(
                    id = 9,
                    kind = kindOf("@perigee/text-input"),
                    parent = 1,
                    props = mapOf(
                        1 to PropValue.Str(initialText),
                        4 to PropValue.Bool(true),
                        6 to PropValue.Whole(1),
                    ),
                    binding = Binding(1, eventMask(TextInputCodec.ON_EDIT, TextInputCodec.ON_SUBMIT)),
                    rect = PxRect(0, 60, 200, 48),
                    content = null,
                    measureRev = 11L,
                ),
            ),
        )

        surfaceA.receiveForTest(snapshotFor(targetA, initialText = "Alpha", sliderValue = 2.0))
        surfaceB.receiveForTest(snapshotFor(targetB, initialText = "Beta", sliderValue = 8.0))

        @Suppress("UNCHECKED_CAST")
        val sliderA = surfaceA.store[7]!!.scope as NodeScope<SliderProps>
        @Suppress("UNCHECKED_CAST")
        val sliderB = surfaceB.store[7]!!.scope as NodeScope<SliderProps>
        @Suppress("UNCHECKED_CAST")
        val inputA = surfaceA.store[9]!!.scope as NodeScope<TextInputProps>
        @Suppress("UNCHECKED_CAST")
        val inputB = surfaceB.store[9]!!.scope as NodeScope<TextInputProps>

        assertEquals(7L, sliderA.id)
        assertEquals(7L, sliderB.id)
        assertNotSame(sliderA, sliderB)
        assertEquals(9L, inputA.id)
        assertEquals(9L, inputB.id)
        assertNotSame(inputA, inputB)

        val editorA = TextInputBinding.stateFor(inputA)
        val editorB = TextInputBinding.stateFor(inputB)
        assertNotSame(editorA, editorB)
        assertEquals("Alpha", editorA.fieldValue.text)
        assertEquals("Beta", editorB.fieldValue.text)

        val reporterA = TextInputBinding.sizeReporterFor(inputA)
        val reporterB = TextInputBinding.sizeReporterFor(inputB)
        assertNotSame(reporterA, reporterB)

        // Independent user drafts do not bleed across surfaces.
        editorA.onUserValueChange(TextFieldValue("Alpha draft", TextRange(11)))
        editorB.onUserValueChange(TextFieldValue("Beta draft", TextRange(10)))
        assertEquals("Alpha draft", editorA.fieldValue.text)
        assertEquals("Beta draft", editorB.fieldValue.text)

        // Reporting the same size on surface A does not suppress surface B's report.
        engine.sent.clear()
        assertTrue(reporterA.report(inputA, inputA.measureRev, 200, 120))
        assertTrue(reporterB.report(inputB, inputB.measureRev, 200, 120))
        val reports = engine.sent.filterIsInstance<ToEngine.IslandReport>()
        assertEquals(listOf(targetA, targetB), reports.map { it.target })

        // Rebinding node 7 and node 9 on surface A resets ONLY surface A.
        surfaceA.receiveForTest(
            ToRenderer.Batch(
                target = targetA,
                base = 1,
                revision = 2,
                environment = 1,
                ops = listOf(
                    Op.Bind(7, Binding(2, eventMask(SliderCodec.ON_CHANGE, SliderCodec.ON_COMMIT))),
                    Op.Set(9, mapOf(1 to PropValue.Str("Alpha reset"), 6 to PropValue.Whole(0))),
                    Op.Bind(9, Binding(2, eventMask(TextInputCodec.ON_EDIT, TextInputCodec.ON_SUBMIT))),
                ),
            ),
        )
        assertEquals(1, SliderBinding.resetEpochFor(sliderA))
        assertEquals(0, SliderBinding.resetEpochFor(sliderB))
        assertEquals("Alpha reset", editorA.fieldValue.text)
        assertEquals(0, editorA.localSeq)
        assertNull(reporterA.lastReportedSize)
        assertEquals("Beta draft", editorB.fieldValue.text)
        assertEquals(2, editorB.localSeq)
        assertEquals(IntSize(200, 120), reporterB.lastReportedSize)

        // Stopping surface A disconnects only surface A; surface B keeps its state intact.
        surfaceA.stop()
        assertFalse(SliderBinding.hasStateFor(sliderA))
        assertFalse(TextInputBinding.hasStateFor(inputA))
        assertTrue(SliderBinding.hasStateFor(sliderB))
        assertTrue(TextInputBinding.hasStateFor(inputB))
        assertEquals(0, SliderBinding.resetEpochFor(sliderB))
        assertEquals("Beta draft", TextInputBinding.stateFor(inputB).fieldValue.text)

        // Rebinding surface B after surface A detached still resets surface B cleanly.
        surfaceB.receiveForTest(
            ToRenderer.Batch(
                target = targetB,
                base = 1,
                revision = 2,
                environment = 1,
                ops = listOf(
                    Op.Bind(7, Binding(2, eventMask(SliderCodec.ON_CHANGE, SliderCodec.ON_COMMIT))),
                    Op.Set(9, mapOf(1 to PropValue.Str("Beta reset"), 6 to PropValue.Whole(0))),
                    Op.Bind(9, Binding(2, eventMask(TextInputCodec.ON_EDIT, TextInputCodec.ON_SUBMIT))),
                ),
            ),
        )
        assertEquals(1, SliderBinding.resetEpochFor(sliderB))
        assertEquals("Beta reset", editorB.fieldValue.text)

        surfaceB.stop()
        assertFalse(SliderBinding.hasStateFor(sliderB))
        assertFalse(TextInputBinding.hasStateFor(inputB))
    }

    @Test
    fun textInput_secure_keyboard_options_configure_password_ime() {
        val plainSingle = textInputKeyboardOptions(TextInputProps(multiline = false, secure = false))
        assertEquals(ImeAction.Done, plainSingle.imeAction)
        assertNotEquals(KeyboardType.Password, plainSingle.keyboardType)
        assertNotEquals(false, plainSingle.autoCorrectEnabled)

        val plainMulti = textInputKeyboardOptions(TextInputProps(multiline = true, secure = false))
        assertEquals(ImeAction.Default, plainMulti.imeAction)
        assertNotEquals(KeyboardType.Password, plainMulti.keyboardType)

        val secureSingle = textInputKeyboardOptions(TextInputProps(multiline = false, secure = true))
        assertEquals(KeyboardType.Password, secureSingle.keyboardType)
        assertEquals(false, secureSingle.autoCorrectEnabled)
        assertEquals(KeyboardCapitalization.None, secureSingle.capitalization)
        assertEquals(ImeAction.Done, secureSingle.imeAction)

        val secureMulti = textInputKeyboardOptions(TextInputProps(multiline = true, secure = true))
        assertEquals(KeyboardType.Password, secureMulti.keyboardType)
        assertEquals(false, secureMulti.autoCorrectEnabled)
        assertEquals(KeyboardCapitalization.None, secureMulti.capitalization)
        assertEquals(ImeAction.Default, secureMulti.imeAction)
    }

    @Test
    fun textInput_natural_multiline_sizing_ignores_imposed_estimate_and_reports_on_measureRev_change() {
        val exact = exactly(200, 48)
        val relaxed = textInputMeasureConstraints(exact)
        assertEquals(200, relaxed.minWidth)
        assertEquals(200, relaxed.maxWidth)
        assertEquals(0, relaxed.minHeight)
        assertEquals(Constraints.Infinity, relaxed.maxHeight)

        val registry = PlatformRegistry(
            listOf(BuiltinsPlatformPlugin()),
            design = BuiltinsPlatformPlugin.DESIGN,
        )
        val choices = allBuiltinChoices(registry)
        val components = registry.select(choices)
        fun kindOf(component: String): Int = choices.indexOfFirst { it.name == component } + 1

        val engine = FakeEngine(choices)
        val renderer = SurfaceRenderer(engine, MountId(1, 1), components, {}, {})
        renderer.offer(surroundings())
        assertTrue(renderer.start())
        val target = engine.listeners.single().first

        renderer.receiveForTest(
            ToRenderer.Snapshot(
                target = target,
                revision = 1,
                environment = 1,
                nodes = listOf(
                    NodeRecord(
                        id = 1,
                        kind = kindOf("@perigee/view"),
                        parent = null,
                        props = emptyMap(),
                        binding = Binding.None,
                        rect = M2_RECT,
                        content = null,
                    ),
                    NodeRecord(
                        id = 9,
                        kind = kindOf("@perigee/text-input"),
                        parent = 1,
                        props = mapOf(
                            1 to PropValue.Str("Line 1\nLine 2\nLine 3"),
                            4 to PropValue.Bool(true),
                            6 to PropValue.Whole(1),
                        ),
                        binding = Binding(1, eventMask(TextInputCodec.ON_EDIT, TextInputCodec.ON_SUBMIT)),
                        rect = PxRect(0, 0, 200, 48),
                        content = null,
                        measureRev = 11L,
                    ),
                ),
            ),
        )
        engine.sent.clear()

        @Suppress("UNCHECKED_CAST")
        val inputScope = renderer.store[9]!!.scope as NodeScope<TextInputProps>
        val reporter = TextInputBinding.sizeReporterFor(inputScope)
        val measureScope = FakeMeasureScope()

        var naturalHeight = 132
        var lastChildConstraints: Constraints? = null
        val fakeField = object : Measurable {
            override val parentData: Any? = null
            override fun measure(constraints: Constraints): Placeable {
                lastChildConstraints = constraints
                val measuredWidth = constraints.constrainWidth(200)
                val measuredHeight = constraints.constrainHeight(naturalHeight)
                return FakePlaceable(measuredWidth, measuredHeight)
            }
            override fun minIntrinsicWidth(height: Int) = 200
            override fun maxIntrinsicWidth(height: Int) = 200
            override fun minIntrinsicHeight(width: Int) = naturalHeight
            override fun maxIntrinsicHeight(width: Int) = naturalHeight
        }

        // Initial exact placement imposes the 200x48 engine estimate; measureTextInput must
        // measure natural height (132) instead of echoing 48, while keeping outer layout 200x48.
        // Reporting must NOT run synchronously inside measureTextInput; it dispatches on flush.
        val scheduledFlushes = ArrayDeque<() -> Unit>()
        fun flushScheduled() {
            while (scheduledFlushes.isNotEmpty()) scheduledFlushes.removeFirst()()
        }

        val initialResult = measureScope.measureTextInput(
            inputScope, reporter, fakeField, exactly(200, 48), schedule = { scheduledFlushes += it },
        )
        assertEquals(200, initialResult.width)
        assertEquals(48, initialResult.height)
        assertEquals(Constraints(200, 200, 0, Constraints.Infinity), lastChildConstraints)
        assertEquals(emptyList(), engine.sent, "must not call synchronous FFI during Compose measure")
        assertEquals(1, scheduledFlushes.size)
        flushScheduled()
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, node = 9, environment = 1, measureRev = 11L, sequence = 1L, widthPx = 200, heightPx = 132),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // Engine adopts 200x132 under the same measureRev: no duplicate report or flush scheduled.
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 1,
                revision = 2,
                environment = 1,
                ops = listOf(Op.Place(9, PxRect(0, 0, 200, 132), null, measureRev = 11L)),
            ),
        )
        engine.sent.clear()
        val settledResult = measureScope.measureTextInput(
            inputScope, reporter, fakeField, exactly(200, 132), schedule = { scheduledFlushes += it },
        )
        assertEquals(200, settledResult.width)
        assertEquals(132, settledResult.height)
        assertEquals(0, scheduledFlushes.size)
        flushScheduled()
        assertEquals(emptyList(), engine.sent.filterIsInstance<ToEngine.IslandReport>())

        // Multiple measure passes before flush coalesce into a single report with the latest size.
        naturalHeight = 160
        measureScope.measureTextInput(
            inputScope, reporter, fakeField, exactly(200, 132), schedule = { scheduledFlushes += it },
        )
        naturalHeight = 180
        val grownResult = measureScope.measureTextInput(
            inputScope, reporter, fakeField, exactly(200, 132), schedule = { scheduledFlushes += it },
        )
        assertEquals(200, grownResult.width)
        assertEquals(132, grownResult.height)
        assertEquals(1, scheduledFlushes.size, "multiple measure passes coalesce into one scheduled flush")
        assertEquals(emptyList(), engine.sent)
        flushScheduled()
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, node = 9, environment = 1, measureRev = 11L, sequence = 2L, widthPx = 200, heightPx = 180),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // Deleting lines shrinks natural height back down despite taller exact placement 200x180.
        naturalHeight = 56
        measureScope.measureTextInput(
            inputScope, reporter, fakeField, exactly(200, 180), schedule = { scheduledFlushes += it },
        )
        flushScheduled()
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, node = 9, environment = 1, measureRev = 11L, sequence = 3L, widthPx = 200, heightPx = 56),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // Measure revision bump with unchanged natural size (200x56) MUST emit a fresh report.
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 2,
                revision = 3,
                environment = 1,
                ops = listOf(Op.Place(9, PxRect(0, 0, 200, 56), null, measureRev = 12L)),
            ),
        )
        engine.sent.clear()
        measureScope.measureTextInput(
            inputScope, reporter, fakeField, exactly(200, 56), schedule = { scheduledFlushes += it },
        )
        flushScheduled()
        assertEquals(
            listOf<ToEngine>(
                ToEngine.IslandReport(target, node = 9, environment = 1, measureRev = 12L, sequence = 1L, widthPx = 200, heightPx = 56),
            ),
            engine.sent,
        )
        engine.sent.clear()

        // Repeating the same (measureRev, size) does not duplicate the fresh report.
        measureScope.measureTextInput(
            inputScope, reporter, fakeField, exactly(200, 56), schedule = { scheduledFlushes += it },
        )
        flushScheduled()
        assertEquals(emptyList(), engine.sent.filterIsInstance<ToEngine.IslandReport>())

        // Non-positive dimensions or null measureRev are ignored.
        naturalHeight = 0
        measureScope.measureTextInput(
            inputScope, reporter, fakeField, exactly(200, 56), schedule = { scheduledFlushes += it },
        )
        flushScheduled()
        assertEquals(emptyList(), engine.sent.filterIsInstance<ToEngine.IslandReport>())

        renderer.stop()
    }
}

private class FakePlaceable(width: Int, height: Int) : Placeable() {
    init {
        measuredSize = IntSize(width, height)
    }

    override fun get(alignmentLine: AlignmentLine): Int = AlignmentLine.Unspecified

    override fun placeAt(
        position: IntOffset,
        zIndex: Float,
        layerBlock: (androidx.compose.ui.graphics.GraphicsLayerScope.() -> Unit)?,
    ) = Unit
}

private class FakeMeasureScope : MeasureScope {
    override val density: Float = 1f
    override val fontScale: Float = 1f
    override val layoutDirection: LayoutDirection = LayoutDirection.Ltr

    override fun layout(
        width: Int,
        height: Int,
        alignmentLines: Map<AlignmentLine, Int>,
        rulers: (androidx.compose.ui.layout.RulerScope.() -> Unit)?,
        placementBlock: Placeable.PlacementScope.() -> Unit,
    ): MeasureResult = object : MeasureResult {
        override val width: Int = width
        override val height: Int = height
        override val alignmentLines: Map<AlignmentLine, Int> = alignmentLines
        override fun placeChildren() = Unit
    }
}
