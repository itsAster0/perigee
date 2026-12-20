package dev.perigee.view

import dev.perigee.api.Binding
import dev.perigee.api.Checked
import dev.perigee.api.ColorPair
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ControllerLeaseRegistry
import dev.perigee.api.Flow
import dev.perigee.api.HandleLease
import dev.perigee.api.Live
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PropValue
import dev.perigee.api.Protocol
import dev.perigee.api.PxRect
import dev.perigee.api.PxSize
import dev.perigee.api.RoleOverride
import dev.perigee.api.SharedProps
import dev.perigee.api.TextRecipe
import dev.perigee.api.TextRequest
import dev.perigee.api.TextSpan
import dev.perigee.api.TextUnavailableException
import dev.perigee.api.TextWidth
import dev.perigee.api.ToEngine
import dev.perigee.api.ToRenderer
import dev.perigee.api.TypeRole
import dev.perigee.api.handleKindHash
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.builtins.generated.ListProps
import dev.perigee.builtins.generated.SheetCodec
import dev.perigee.builtins.generated.StackCodec
import dev.perigee.builtins.generated.StackOnTransitionPhase
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertSame
import kotlin.test.assertTrue

class ViewRendererTest {
    private fun fullChoices(): List<ComponentChoice> = listOf(
        ComponentChoice("@perigee/button", ViewBuiltinsPlugin.BUTTON),
        ComponentChoice("@perigee/scroll", ViewBuiltinsPlugin.SCROLL),
        ComponentChoice("@perigee/text", ViewBuiltinsPlugin.TEXT),
        ComponentChoice("@perigee/view", ViewBuiltinsPlugin.VIEW),
        ComponentChoice("@perigee/switch", ViewBuiltinsPlugin.SWITCH),
        ComponentChoice("@perigee/slider", ViewBuiltinsPlugin.SLIDER),
        ComponentChoice("@perigee/image", ViewBuiltinsPlugin.IMAGE),
        ComponentChoice("@perigee/text-input", ViewBuiltinsPlugin.TEXT_INPUT),
        ComponentChoice("@perigee/list", ViewBuiltinsPlugin.LIST),
        ComponentChoice("@perigee/stack", ViewBuiltinsPlugin.STACK),
        ComponentChoice("@perigee/screen", ViewBuiltinsPlugin.SCREEN),
        ComponentChoice("@perigee/tabs", ViewBuiltinsPlugin.TABS),
        ComponentChoice("@perigee/sheet", ViewBuiltinsPlugin.SHEET),
    )

    // 1. Direct View.layout(l, t, r, b) rect placement (LTR + RTL + incremental moves + content size).

    @Test
    fun direct_rect_placement_handles_ltr_rtl_and_incremental_moves() {
        val engine = FakeViewEngine()
        val replay = ViewSurfaceReplay(engine, vectorRegistry())
        val ltr = testSurroundings(width = 400, height = 800, rtl = false)
        replay.attach(ltr)
        val target = engine.listeners.single().first

        val snapshot = ToRenderer.Snapshot(
            target = target,
            revision = 1L,
            environment = 1L,
            nodes = listOf(
                NodeRecord(1L, kind = 4, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 400, 800), content = null),
                NodeRecord(2L, kind = 3, parent = 1L, props = mapOf(1 to PropValue.Str("Hello")), binding = Binding.None, rect = PxRect(24, 16, 120, 32), content = null),
                NodeRecord(3L, kind = 2, parent = 1L, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 60, 400, 300), content = PxSize(400, 1200)),
            ),
        )
        replay.deliver(snapshot)

        assertEquals(PixelBounds(0, 0, 400, 800), replay.placedBounds(1L))
        assertEquals(PixelBounds(24, 16, 144, 48), replay.placedBounds(2L))
        assertEquals(PixelBounds(0, 60, 400, 360), replay.placedBounds(3L))
        assertEquals(PxSize(400, 1200), replay.node(3L)?.content)

        // Incremental Place moves child #2 without rebuilding tree.
        val moveBatch = ToRenderer.Batch(
            target = target,
            base = 1L,
            revision = 2L,
            environment = 1L,
            ops = listOf(Op.Place(2L, PxRect(40, 20, 100, 36), content = null)),
        )
        replay.deliver(moveBatch)
        assertEquals(PixelBounds(40, 20, 140, 56), replay.placedBounds(2L))

        // RTL mirrors x once against parent width (400 - 40 - 100 = 260).
        val rtl = testSurroundings(width = 400, height = 800, rtl = true)
        replay.offer(rtl)
        val rtlBatch = ToRenderer.Batch(
            target = target,
            base = 2L,
            revision = 3L,
            environment = 2L,
            ops = emptyList(),
        )
        replay.deliver(rtlBatch)
        assertEquals(PixelBounds(260, 20, 360, 56), replay.placedBounds(2L))
    }

    // 2. ViewTextPort measurement, BoringLayout/StaticLayout fast paths, and draw-time cache reuse (zero re-measure).

    @Test
    fun text_port_reuses_engine_measured_layout_at_draw_time_with_zero_remeasurement() {
        val port = ViewTextPort.headless()
        val env = port.environment(ViewTextStyles.Default, density = 2f, fontScale = 1f)
        val recipe = TextRecipe(TypeRole.Body)
        val plainSpans = listOf(TextSpan("Welcome to Perigee"))

        val request = TextRequest(
            spans = plainSpans,
            recipe = recipe,
            ellipsis = true,
            maxLines = 1,
            density = 2.0,
            fontScale = 1.0,
            fontRevision = env.fontRevision,
            generation = env.metrics.generation,
            locale = "en",
            rtl = false,
            width = TextWidth.Definite(320),
        )

        val metrics = port.measure(request)
        assertEquals(1L, port.measureCalls)
        assertEquals(0L, port.cacheHits)
        assertEquals(0L, port.drawReuses)
        assertTrue(metrics.height > 0)
        assertEquals(1, metrics.lines)

        // Draw phase resolves the exact measured layout — even when a span carries a theme colour!
        val coloredSpans = listOf(
            TextSpan("Welcome to Perigee", color = ColorValue.Role(ColorRole.Accent, ColorPart.Ink)),
        )
        val drawResult = port.resolveForDraw(
            environment = env,
            spans = coloredSpans,
            recipe = recipe,
            ellipsis = true,
            maxLines = 1,
            rtl = false,
            widthPx = 320,
        )
        assertEquals(1L, port.measureCalls, "draw must reuse cached layout without re-measuring")
        assertEquals(1L, port.cacheHits)
        assertEquals(1L, port.drawReuses)
        assertEquals(metrics.height, drawResult.metrics.height)

        // Natural unconstrained single-line measurement also satisfies definite draw widths.
        val natSpans = listOf(TextSpan("Short"))
        val natReq = request.copy(spans = natSpans, width = TextWidth.Max)
        val natMetrics = port.measure(natReq)
        assertEquals(2L, port.measureCalls)
        val reusedNat = port.resolveForDraw(
            environment = env,
            spans = natSpans,
            recipe = recipe,
            ellipsis = true,
            maxLines = 1,
            rtl = false,
            widthPx = natMetrics.width + 40,
        )
        assertEquals(2L, port.measureCalls, "natural single-line cache must avoid re-measuring")
        assertEquals(2L, port.drawReuses)
        assertEquals(natMetrics.height, reusedNat.metrics.height)
    }

    @Test
    fun text_port_batch_and_expired_generation_and_recipe_defaults() {
        val port = ViewTextPort.headless()
        val first = port.environment(ViewTextStyles.Default, density = 2f, typefaces = listOf("a"))
        assertSame(first, port.environment(ViewTextStyles.Default, density = 2f, typefaces = listOf("a")))

        val batch = port.measureBatchRequests(
            listOf(
                TextRequest(listOf(TextSpan("One")), TextRecipe(TypeRole.Title), true, 1, 2.0, 1.0, 0, first.metrics.generation, "en", false, TextWidth.Definite(200)),
                TextRequest(listOf(TextSpan("Two")), TextRecipe(TypeRole.Label), false, 2, 2.0, 1.0, 0, first.metrics.generation, "en", false, TextWidth.Min),
            ),
        )
        assertEquals(2, batch.size)
        assertTrue(batch.all { it.height > 0 })

        // Role line-height stays open when size overrides the role's font size.
        val large = resolveTextStyle(TextRecipe(TypeRole.Body, size = 30.0), ViewTextStyles.Default)
        assertNull(large.lineHeightSp)
        val custom = resolveTextStyle(
            TextRecipe(TypeRole.Body, size = 30.0, leading = 40.0, weight = 700, tracking = 1.0, direction = Flow.Rtl),
            ViewTextStyles.Default,
        )
        assertEquals(30f, custom.fontSizeSp)
        assertEquals(40f, custom.lineHeightSp)
        assertEquals(700, custom.fontWeight)
        assertEquals(Flow.Rtl, custom.direction)

        // Evict first generation and verify TextUnavailableException.
        repeat(20) { port.environment(ViewTextStyles.Default, density = 3f + it) }
        assertFailsWith<TextUnavailableException> {
            port.measure(
                TextRequest(listOf(TextSpan("Gone")), TextRecipe(TypeRole.Body), false, null, 2.0, 1.0, 0, first.metrics.generation, "en", false, TextWidth.Max),
            )
        }
    }

    // 3. Zero requestLayout() on palette-only switch + nested ViewTheme resolution.

    @Test
    fun palette_only_switch_invalidates_paint_with_zero_relayouts() {
        val engine = FakeViewEngine()
        val port = ViewTextPort.headless()
        val replay = ViewSurfaceReplay(engine, vectorRegistry(), textPort = port)
        val day = testSurroundings(theme = 0, palette = ViewPalette.Light, port = port)
        replay.attach(day)
        val target = engine.listeners.single().first

        replay.deliver(
            ToRenderer.Snapshot(
                target = target,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 4, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 400, 800), content = null),
                    NodeRecord(2L, kind = 3, parent = 1L, props = mapOf(1 to PropValue.Str("Themed")), binding = Binding.None, rect = PxRect(16, 16, 200, 28), content = null),
                    NodeRecord(3L, kind = 1, parent = 1L, props = mapOf(1 to PropValue.Str("Tap")), binding = Binding(1, 1), rect = PxRect(16, 60, 140, 44), content = null),
                ),
            ),
        )

        val relayoutBefore = replay.relayoutCount
        val invalidateBefore = replay.invalidateCount
        assertEquals(1L, relayoutBefore)

        // Switch palette via engine surroundings (same TextEnvironment, same geometry, empty ops batch).
        val night = day.copy(
            environment = day.environment.copy(themeRevision = 1),
            palette = ViewPalette.Dark,
        )
        replay.offer(night)
        replay.deliver(
            ToRenderer.Batch(
                target = target,
                base = 1L,
                revision = 2L,
                environment = 2L,
                ops = emptyList(),
            ),
        )

        assertEquals(relayoutBefore, replay.relayoutCount, "palette-only commit must trigger ZERO requestLayout()")
        assertTrue(replay.invalidateCount > invalidateBefore, "palette-only commit must invalidate live views")
        assertEquals(3L, replay.paletteInvalidateCount)
        assertEquals(ViewPalette.Dark, replay.palette)

        // Direct host applyPaletteOnly also invalidates without relayout.
        val highContrastLight = ViewPalette.Light.copy(highContrast = true)
        replay.applyPaletteOnly(highContrastLight)
        assertEquals(relayoutBefore, replay.relayoutCount, "direct palette switch must trigger ZERO requestLayout()")
        assertEquals(6L, replay.paletteInvalidateCount)
        assertEquals(highContrastLight, replay.palette)
    }

    @Test
    fun theme_scopes_resolve_outwards_and_respect_appearance_and_contrast() {
        var host = ViewPalette.Light
        val root = ViewTheme.root { host }
        val red = ColorPair(
            ColorValue.Literal(0xFFAA0000.toInt(), 0xFFAA0000.toInt(), 0xFFAA0000.toInt(), 0xFFAA0000.toInt()),
            ColorValue.Literal(0xFFFFFFFF.toInt(), 0xFFFFFFFF.toInt(), 0xFFFFFFFF.toInt(), 0xFFFFFFFF.toInt()),
        )
        val swapped = mapOf(
            ColorRole.Accent to ColorPair(
                ColorValue.Role(ColorRole.Critical, ColorPart.Fill),
                ColorValue.Role(ColorRole.Critical, ColorPart.Ink),
            ),
            ColorRole.Critical to ColorPair(
                ColorValue.Role(ColorRole.Accent, ColorPart.Fill),
                ColorValue.Role(ColorRole.Accent, ColorPart.Ink),
            ),
        )
        val nested = root.nested(listOf(mapOf(ColorRole.Critical to red), swapped))
        assertEquals(0xFFAA0000.toInt(), nested.resolve(ColorRole.Accent, ColorPart.Fill))
        assertEquals(ViewPalette.Light.accent, nested.resolve(ColorRole.Critical, ColorPart.Fill))

        // Follows live host palette updates without rebuilding scopes.
        host = ViewPalette.Dark
        assertEquals(ViewPalette.Dark.accent, nested.resolve(ColorRole.Critical, ColorPart.Fill))

        val literal = ColorValue.Literal(light = 1, dark = 2, lightContrast = 3, darkContrast = 4)
        val resolved = listOf(false to false, true to false, false to true, true to true).map { (d, hc) ->
            ViewTheme.root { ViewPalette.Light.copy(dark = d, highContrast = hc) }.resolve(literal)
        }
        assertEquals(listOf(1, 2, 3, 4), resolved)

        // Button tonal uses palette tonal unless enclosing scope overrides its role.
        val tonalColors = resolveButtonColors(ButtonProps(variant = ButtonVariant.Tonal), root)
        assertEquals(host.tonal, tonalColors.fill)
        assertEquals(host.tonalInk, tonalColors.ink)
    }

    // 4. Live selectDesign("retro") swap + per-control override + rollback on invalid override / takeover failure.

    @Test
    fun live_select_design_swaps_to_retro_and_rolls_back_on_failure() {
        val choices = fullChoices()
        val engine = FakeViewEngine(choices)
        val registry = ViewPlatformRegistry(
            plugins = listOf(ViewBuiltinsPlugin(), RetroViewPlugin()),
            design = ViewBuiltinsPlugin.DESIGN,
        )
        val port = ViewTextPort.headless()
        val queue = ArrayDeque<() -> Unit>()
        val host = PerigeeViewHost(
            engine = engine,
            textPort = port,
            registry = registry,
            surface = 1,
            input = null,
            onEvent = {},
            post = { queue += it },
        )
        val adapter = RecordingViewMountAdapter()
        val lease = host.attach(adapter)
        val initial = testSurroundings(port = port, controls = host.controls)
        lease.offer(initial)

        assertNotNull(host.mount)
        assertEquals(ViewBuiltinsPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(58f, host.controls["button.filled"]?.minWidth)
        assertEquals(1, engine.listeners.size)

        // Deliver snapshot on attachment #1.
        val att1 = engine.listeners.last()
        host.renderer?.receive(
            ToRenderer.Snapshot(
                target = att1.first,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 4, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 400, 800), content = null),
                    NodeRecord(2L, kind = 1, parent = 1L, props = mapOf(1 to PropValue.Str("Go")), binding = Binding(1, 1), rect = PxRect(10, 10, 120, 44), content = null),
                ),
            ),
        )
        while (queue.isNotEmpty()) queue.removeFirst()()
        assertEquals(1L, host.renderer?.store?.revision)

        // Invalid override throws BEFORE touching live mount or attachment.
        assertFailsWith<IllegalArgumentException> {
            host.selectDesign(overrides = mapOf("@perigee/button" to "@perigee/nonexistent-button"))
        }
        assertEquals(ViewBuiltinsPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(1, engine.listeners.size)

        // Live swap to "retro" on the SAME mount updates metrics & re-attaches cleanly.
        val originalMount = host.mount
        host.selectDesign(design = RetroViewPlugin.DESIGN)
        assertEquals(originalMount, host.mount, "selectDesign must keep the same mount")
        assertEquals(RetroViewPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(RetroViewPlugin.PANEL, host.activeBindings[3].id)
        assertEquals(RetroViewPlugin.SWITCH, host.activeBindings[4].id)
        assertEquals(RetroViewPlugin.SLIDER, host.activeBindings[5].id)
        assertEquals(ViewBuiltinsPlugin.TEXT, host.activeBindings[2].id, "unoverridden controls stay on android-view")
        assertEquals(72f, host.controls["button.filled"]?.minWidth)
        assertEquals(60f, host.controls["switch"]?.minWidth)
        assertEquals(136f, host.controls["slider"]?.minWidth)
        assertEquals(2, engine.listeners.size)

        // Per-control override swaps ONLY button back to android-view while keeping retro switch/slider/panel.
        host.selectDesign(
            design = RetroViewPlugin.DESIGN,
            overrides = mapOf("@perigee/button" to ViewBuiltinsPlugin.BUTTON),
        )
        assertEquals(ViewBuiltinsPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(RetroViewPlugin.SWITCH, host.activeBindings[4].id)
        assertEquals(3, engine.listeners.size)

        // Simulate takeover attach failure -> rolls back atomically to previous selection!
        engine.failAttachOnAttempt = 4
        host.selectDesign(design = ViewBuiltinsPlugin.DESIGN)
        assertEquals(ViewBuiltinsPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(RetroViewPlugin.SWITCH, host.activeBindings[4].id, "failed takeover must roll back to previous bindings")
        assertNull(host.problem, "successful rollback must leave surface healthy")

        lease.end()
        host.dispose()
    }

    // 5. ControllerLeaseRegistry binding, rotation/reattach isolation, and cleanup via ViewNodeScope.attachment.

    @Test
    fun controller_lease_registry_binds_rotates_and_cleans_up_via_node_scope_attachment() {
        val leases = ControllerLeaseRegistry()
        val kindHash = handleKindHash("@test/camera", "preview")
        val seenAttachments = ArrayList<Long>()
        val acquired = ArrayList<String?>()
        val pad = PadViewBinding()
        val controllerA = "camera-controller-A"
        val controllerB = "camera-controller-B"

        pad.onConnect = { scope ->
            seenAttachments += scope.attachment
            val lease = scope.props.fields[1]?.handle()
            acquired += lease?.let {
                leases.acquire(it, scope.attachment, scope.nodeId, kindHash, String::class.java)
            }
        }
        pad.onDisconnect = { scope ->
            val lease = scope.props.fields[1]?.handle()
            if (lease != null) leases.releaseLease(lease.leaseId)
        }

        val engine = FakeViewEngine()
        val replay = ViewSurfaceReplay(engine, vectorRegistry(pad))
        replay.attach(testSurroundings())
        val att1 = engine.listeners.last().first

        val lease1 = HandleLease(leaseId = 101L, attachment = att1.attachment, kindHash = kindHash, generation = 1L)
        leases.authorize(lease1, nodeId = 4L, controller = controllerA)

        replay.deliver(
            ToRenderer.Snapshot(
                target = att1,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 4, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 400, 800), content = null),
                    NodeRecord(4L, kind = 5, parent = 1L, props = mapOf(1 to PropValue.Handle(lease1)), binding = Binding.None, rect = PxRect(0, 0, 400, 300), content = null),
                ),
            ),
        )

        assertEquals(listOf(att1.attachment), seenAttachments)
        assertEquals(listOf<String?>(controllerA), acquired)
        assertEquals(att1.attachment, replay.node(4L)?.attachment)

        // Detach (e.g. Activity rotation) cleans up lease1.
        replay.detach()
        assertEquals(0, leases.activeLeaseCount)

        // Reattach creates attachment #2; stale lease1 MUST NOT be acquirable on att2!
        replay.attach(testSurroundings(width = 800, height = 400))
        val att2 = engine.listeners.last().first
        assertNotEquals(att1.attachment, att2.attachment)

        val lease2 = HandleLease(leaseId = 102L, attachment = att2.attachment, kindHash = kindHash, generation = 2L)
        leases.authorize(lease2, nodeId = 4L, controller = controllerB)
        assertNull(leases.acquire(lease1, att2.attachment, 4L, kindHash, String::class.java))

        replay.deliver(
            ToRenderer.Snapshot(
                target = att2,
                revision = 2L,
                environment = 2L,
                nodes = listOf(
                    NodeRecord(1L, kind = 4, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 800, 400), content = null),
                    NodeRecord(4L, kind = 5, parent = 1L, props = mapOf(1 to PropValue.Handle(lease2)), binding = Binding.None, rect = PxRect(0, 0, 800, 300), content = null),
                ),
            ),
        )
        assertEquals(listOf(att1.attachment, att2.attachment), seenAttachments)
        assertEquals(listOf<String?>(controllerA, controllerB), acquired)

        leases.revokeAttachment(att2.attachment)
        assertEquals(0, leases.activeLeaseCount)
    }

    // 6. TalkBack accessibility metadata (headings, contentDescription, roles, states, >= 48dp targets).

    @Test
    fun accessibility_metadata_maps_headings_roles_states_live_regions_and_48dp_targets() {
        val heading = resolveAccessibilityMetadata(
            shared = SharedProps(label = "Inbox", role = RoleOverride.Heading, live = Live.Polite),
            density = 2f,
        )
        assertTrue(heading.isHeading)
        assertEquals("Inbox", heading.contentDescription)
        assertEquals(LIVE_REGION_POLITE, heading.liveRegion)
        assertTrue(heading.isFocusable)

        val button = resolveAccessibilityMetadata(
            shared = SharedProps(selected = true),
            defaultLabel = "Save",
            defaultRoleClassName = "android.widget.Button",
            interactive = true,
            enabled = true,
            density = 3f,
        )
        assertEquals("Save", button.contentDescription)
        assertEquals("android.widget.Button", button.className)
        assertTrue(button.isClickable)
        assertTrue(button.isSelected)
        assertEquals(144, button.minTouchTargetPx, "48dp at 3x density must be >= 144px")

        val mixedCheck = resolveAccessibilityMetadata(
            shared = SharedProps(checked = Checked.Mixed, live = Live.Assertive),
            interactive = true,
            density = 2f,
        )
        assertTrue(mixedCheck.isCheckable)
        assertFalse(mixedCheck.isChecked)
        assertEquals("Partially checked", mixedCheck.stateDescription)
        assertEquals(LIVE_REGION_ASSERTIVE, mixedCheck.liveRegion)
        assertEquals(96, mixedCheck.minTouchTargetPx)

        val hidden = resolveAccessibilityMetadata(shared = SharedProps(hidden = true, label = "Secret"))
        assertTrue(hidden.isHidden)
        assertNull(hidden.contentDescription)
    }

    // 7. Built-in control state machines: TextInput IME/editSeq/UTF-16/reportSize, Stack back, Sheet, Slider, List.

    @Test
    fun text_input_guards_edit_seq_composing_spans_utf16_surrogates_and_island_reports() {
        val state = ViewTextInputEditorState("hi", initialSeq = 0)

        // User edit increments localSeq; stale programmatic echo is ignored.
        val edit1 = state.onUserEdit("hi!", 3, 3, composing = false)
        assertNotNull(edit1)
        assertEquals(1, edit1.seq)
        assertFalse(state.applyProgrammatic("hi", editSeq = 0), "stale programmatic update must be rejected")
        assertEquals("hi!", state.text)

        // Programmatic update while IME composing is deferred until composition commits.
        state.onUserEdit("hi!に", 4, 4, composing = true)
        assertFalse(state.applyProgrammatic("replaced", editSeq = 5))
        assertEquals("hi!に", state.text)
        assertEquals("replaced" to 5, state.deferredReplacement)

        // Ending composition flushes the deferred replacement.
        state.onUserEdit("hi!日", 4, 4, composing = false)
        assertEquals("replaced", state.text)
        assertNull(state.deferredReplacement)

        // UTF-16 boundary clamping never splits a surrogate pair (😀 = 2 code units).
        val emoji = "a\uD83D\uDE00b"
        assertEquals(1, ViewTextInputEditorState.clampUtf16Boundary(emoji, 2))
        assertEquals(3, ViewTextInputEditorState.clampUtf16Boundary(emoji, 3))

        // Island size reporting sends ToEngine.IslandReport with deduplication per measureRev.
        val engine = FakeViewEngine(fullChoices())
        val registry = ViewPlatformRegistry(listOf(ViewBuiltinsPlugin()), design = ViewBuiltinsPlugin.DESIGN)
        val replay = ViewSurfaceReplay(engine, registry)
        replay.attach(testSurroundings())
        val target = engine.listeners.single().first
        replay.deliver(
            ToRenderer.Snapshot(
                target = target,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 8, parent = null, props = mapOf(1 to PropValue.Str("abc")), binding = Binding(1, 3), rect = PxRect(0, 0, 300, 48), content = null, measureRev = 7L),
                ),
            ),
        )
        engine.sent.clear()
        replay.reportSize(1L, 300, 56)
        val report = engine.sent.single() as ToEngine.IslandReport
        assertEquals(1L, report.node)
        assertEquals(7L, report.measureRev)
        assertEquals(300, report.widthPx)
        assertEquals(56, report.heightPx)
    }

    @Test
    fun stack_sheet_slider_and_list_helpers_match_contract() {
        // Stack back & predictive back.
        val emitted = ArrayList<Pair<Int, Map<Int, PropValue>>>()
        val link = object : ViewLink {
            override fun send(node: Long, generation: Int, payload: dev.perigee.api.EventPayload) {
                emitted += payload.event to payload.fields
            }
            override fun reportIsland(node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int) = Unit
        }
        val emitter = ViewEmitter(link, 10L, Binding(1, 3))
        val stack = ViewStackBackController()

        assertEquals(ViewBackOutcome.Blocked, stack.handleBack(canDismiss = false, emitter = emitter))
        assertEquals(StackCodec.ON_BACK_BLOCKED, emitted.last().first)

        val token = stack.beginPredictiveBack(canDismiss = true, emitter = emitter)
        assertEquals(1, token)
        assertEquals(StackCodec.ON_TRANSITION, emitted.last().first)
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Begin.ordinal), emitted.last().second[2])

        assertEquals(1, stack.cancelPredictiveBack(emitter))
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal), emitted.last().second[2])

        val committed = stack.handleBack(canDismiss = true, emitter = emitter)
        assertEquals(ViewBackOutcome.Committed(2), committed)

        // Sheet dismiss / back blocked.
        emitted.clear()
        assertFalse(handleViewSheetDismiss(canDismiss = false, emitter = emitter))
        assertEquals(SheetCodec.ON_BACK_BLOCKED, emitted.single().first)
        emitted.clear()
        assertTrue(handleViewSheetDismiss(canDismiss = true, emitter = emitter))
        assertEquals(SheetCodec.ON_DISMISS, emitted.single().first)

        // Slider range / step quantization.
        val intervals = viewSliderIntervals(0.0, 10.0, 2.5)
        assertEquals(4, intervals)
        assertEquals(2, sliderValueToProgress(5.0, 0.0, 10.0, intervals))
        assertEquals(7.5, sliderProgressToValue(3, 0.0, 10.0, intervals))

        // List window and viewport throttle.
        val win = ViewListWindow.from(ListProps(contentExtent = 2000.0, windowOffset = 300.0, viewportTop = 100.0), density = 2f)
        assertEquals(4000, win.extentPx)
        assertEquals(600, win.originPx)
        assertEquals(720, win.position(120))

        val throttle = ViewViewportThrottle(minDeltaPx = 10)
        assertNotNull(throttle.sampleOffset(0, 600, 1000L, moving = true))
        assertNull(throttle.sampleOffset(4, 600, 1016L, moving = true))
        val moved = throttle.sampleOffset(40, 600, 1040L, moving = true)
        assertNotNull(moved)
        assertEquals(40, moved.topPx)
        assertTrue(moved.velocity > 0.0)
    }
}
