package dev.perigee.view

import dev.perigee.api.AppState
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
import dev.perigee.api.Json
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
import dev.perigee.builtins.generated.ImageProps
import dev.perigee.builtins.generated.ListProps
import dev.perigee.builtins.generated.ScreenCodec
import dev.perigee.builtins.generated.SheetCodec
import dev.perigee.builtins.generated.StackCodec
import dev.perigee.builtins.generated.StackOnTransitionPhase
import dev.perigee.builtins.generated.TextAlign
import android.content.Context
import android.text.Layout
import android.view.View
import dev.perigee.builtins.generated.ViewCodec
import dev.perigee.api.ControlKind
import dev.perigee.api.Target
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
    @Test
    fun byte_budget_evicts_cold_text_and_rejects_oversized_entries() {
        val cache = ViewTextLayoutCache(maxEntries = 100, maxBytes = 4096)
        fun key(text: String) = ViewTextLayoutKey(1, listOf(TextSpan(text)), TextRecipe(TypeRole.Body), false, 1, false, 300)
        val entry = ViewShapedText(null, dev.perigee.api.TextMetrics(300, 24, floatArrayOf(18f), intArrayOf(2), 1, false), true, true)
        cache.putDefinite(key("a"), entry)
        cache.putDefinite(key("b"), entry)
        val used = cache.estimatedBytes
        cache.putDefinite(key("b"), entry)
        assertEquals(used, cache.estimatedBytes)
        assertNotNull(cache.lookup(key("a")))
        cache.putDefinite(key("c"), entry)
        assertNull(cache.lookup(key("b")))
        val huge = key("x".repeat(4096))
        cache.putDefinite(huge, entry)
        assertNull(cache.lookup(huge))
        assertNotNull(cache.lookup(key("a")))
        assertTrue(cache.estimatedBytes in 1L..4096L)
        cache.clear()
        assertEquals(0L, cache.estimatedBytes)
    }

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

        // Role line-height and role tracking stay open when size overrides the role's font size.
        val bodyDefault = resolveTextStyle(TextRecipe(TypeRole.Body), ViewTextStyles.Default)
        assertEquals(0.25f, bodyDefault.letterSpacingSp)
        val large = resolveTextStyle(TextRecipe(TypeRole.Body, size = 30.0), ViewTextStyles.Default)
        assertNull(large.lineHeightSp)
        assertEquals(0f, large.letterSpacingSp)
        val curvedStyles = ViewTextStyles.Default.copy(trackingForSizeSp = { sz -> -0.02f * sz })
        assertEquals(-0.6f, resolveTextStyle(TextRecipe(TypeRole.Body, size = 30.0), curvedStyles).letterSpacingSp, 0.001f)
        val custom = resolveTextStyle(
            TextRecipe(TypeRole.Body, size = 30.0, leading = 40.0, weight = 700, tracking = 1.0, direction = Flow.Rtl),
            curvedStyles,
        )
        assertEquals(30f, custom.fontSizeSp)
        assertEquals(40f, custom.lineHeightSp)
        assertEquals(1f, custom.letterSpacingSp)
        assertEquals(700, custom.fontWeight)
        assertEquals(Flow.Rtl, custom.direction)

        // A span keeps the weight of the text around it unless it sets its own.
        assertEquals(700, spanWeight(TextSpan("tilted", italic = true), custom))
        assertEquals(600, spanWeight(TextSpan("strong", weight = 600), custom))

        // Compose's TextMotion.Static: antialiased and hinted, neither SUBPIXEL nor LINEAR.
        assertTrue((PERIGEE_TEXT_PAINT_FLAGS and android.graphics.Paint.ANTI_ALIAS_FLAG) != 0)
        assertEquals(0, PERIGEE_TEXT_PAINT_FLAGS and android.graphics.Paint.SUBPIXEL_TEXT_FLAG)
        assertEquals(0, PERIGEE_TEXT_PAINT_FLAGS and android.graphics.Paint.LINEAR_TEXT_FLAG)

        // Centered CSS/Compose line box splits half-leading equally and never shrinks below font height.
        val monBox = computeCenteredLineBoxMetrics(naturalAscent = -29, naturalDescent = 9, leadingPx = 42.525f) // 16.2dp @ 2.625x
        assertEquals(43, monBox.boxHeightPx)
        assertEquals(43, monBox.descent - monBox.ascent)
        assertEquals(-31, monBox.ascent) // 5px extra -> 2px top, 3px bottom
        assertEquals(12, monBox.descent)
        val clampedShort = computeCenteredLineBoxMetrics(naturalAscent = -30, naturalDescent = 10, leadingPx = 20f)
        assertEquals(40, clampedShort.boxHeightPx)
        assertEquals(-30, clampedShort.ascent)
        assertEquals(10, clampedShort.descent)

        // Single-line headless text measures at full `leading` height (repro: 16.2dp + 25.2dp = 41.4dp @ 2x).
        val leadBatch = port.measureBatchRequests(
            listOf(
                TextRequest(listOf(TextSpan("Mon")), TextRecipe(TypeRole.Body, size = 12.0, leading = 16.2), false, null, 2.0, 1.0, 0, first.metrics.generation, "en", false, TextWidth.Max),
                TextRequest(listOf(TextSpan("21")), TextRecipe(TypeRole.Body, size = 18.0, leading = 25.2), false, null, 2.0, 1.0, 0, first.metrics.generation, "en", false, TextWidth.Max),
            ),
        )
        assertEquals(33, leadBatch[0].height) // ceil(16.2 * 2) = 33px
        assertEquals(51, leadBatch[1].height) // ceil(25.2 * 2) = 51px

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

    // 8. Native predictive back coordinator for Stack (blocked/commit/cancel/lifecycle) and Sheet overlay priority.

    private fun navEventMask(vararg events: Int): Int =
        events.fold(0) { acc, event -> acc or (1 shl (event - 1)) }

    @Test
    fun native_predictive_back_handles_stack_blocked_commit_cancel_lifecycle_and_sheet_overlay() {
        val choices = fullChoices()
        val stackKind = choices.indexOfFirst { it.name == "@perigee/stack" } + 1
        val screenKind = choices.indexOfFirst { it.name == "@perigee/screen" } + 1
        val sheetKind = choices.indexOfFirst { it.name == "@perigee/sheet" } + 1

        val engine = FakeViewEngine(choices)
        val registry = ViewPlatformRegistry(listOf(ViewBuiltinsPlugin()), design = ViewBuiltinsPlugin.DESIGN)
        val waiting = ArrayDeque<() -> Unit>()
        val problems = ArrayList<ViewSurfaceProblem>()
        val renderer = ViewSurfaceRenderer(
            engine = engine,
            mount = dev.perigee.api.MountId(1, 1),
            components = registry.select(choices),
            post = { waiting += it },
            onProblem = { problems += it },
        )
        renderer.offer(testSurroundings())
        renderer.start()
        val target = Target(1, 1, 1)

        val stackBinding = Binding(1, navEventMask(StackCodec.ON_BACK_BLOCKED, StackCodec.ON_TRANSITION))
        val screenBinding = Binding(1, navEventMask(ScreenCodec.ON_BACK_BLOCKED))
        val sheetBinding = Binding(1, navEventMask(SheetCodec.ON_DISMISS, SheetCodec.ON_BACK_BLOCKED))

        // Mount Stack with 2 screens (home, detail) and a closed Sheet.
        renderer.receiveForTest(
            ToRenderer.Snapshot(
                target = target,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, stackKind, null, mapOf(1 to PropValue.Str("detail"), 2 to PropValue.Bool(true)), stackBinding, PxRect(0, 0, 400, 800), null),
                    NodeRecord(2L, screenKind, 1L, mapOf(1 to PropValue.Str("Home"), 3 to PropValue.Bool(true), 4 to PropValue.Str("home")), screenBinding, PxRect(0, 0, 400, 800), null),
                    NodeRecord(3L, screenKind, 1L, mapOf(1 to PropValue.Str("Detail"), 3 to PropValue.Bool(true), 4 to PropValue.Str("detail")), screenBinding, PxRect(0, 0, 400, 800), null),
                    NodeRecord(4L, sheetKind, null, mapOf(1 to PropValue.Bool(false), 3 to PropValue.Bool(true)), sheetBinding, PxRect(0, 0, 400, 800), null),
                ),
            ),
        )
        assertEquals(emptyList(), problems)

        val dispatcher = LocalViewBackDispatcher()
        @Suppress("UNCHECKED_CAST")
        val stackScope = renderer.store[1L]!!.scope as ViewNodeScope<dev.perigee.builtins.generated.StackProps>
        @Suppress("UNCHECKED_CAST")
        val sheetScope = renderer.store[4L]!!.scope as ViewNodeScope<dev.perigee.builtins.generated.SheetProps>
        var lastStackProgress = -1f
        var lastSheetProgress = -1f
        val stackHandler = ViewStackBackHandler(
            controller = ViewStackBinding.controllerFor(stackScope),
            onProgress = { lastStackProgress = it },
        )
        val sheetHandler = ViewSheetBackHandler(
            onProgress = { lastSheetProgress = it },
        )

        stackHandler.sync(stackScope, dispatcher, attached = true)
        sheetHandler.sync(sheetScope, dispatcher, attached = true)
        assertEquals(1, dispatcher.activeCallbackCount, "closed sheet must not register back callback")

        // A. Stack predictive back: start -> progress -> cancel.
        engine.sent.clear()
        assertTrue(dispatcher.beginPredictiveBack())
        assertTrue(dispatcher.progressPredictiveBack(0.4f))
        assertEquals(0.4f, lastStackProgress)
        assertTrue(dispatcher.cancelPredictiveBack())
        assertEquals(0f, lastStackProgress)
        val cancelEvents = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(2, cancelEvents.size)
        assertEquals(PropValue.Whole(1), cancelEvents[0].payload[1])
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Begin.ordinal), cancelEvents[0].payload[2])
        assertEquals(PropValue.Whole(1), cancelEvents[1].payload[1])
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal), cancelEvents[1].payload[2])

        // B. Stack predictive back: start -> progress -> commit uses the same token.
        engine.sent.clear()
        assertTrue(dispatcher.beginPredictiveBack())
        assertTrue(dispatcher.progressPredictiveBack(0.75f))
        assertTrue(dispatcher.commitPredictiveBack())
        assertEquals(0f, lastStackProgress)
        val commitEvents = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(2, commitEvents.size)
        assertEquals(PropValue.Whole(2), commitEvents[0].payload[1])
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Begin.ordinal), commitEvents[0].payload[2])
        assertEquals(PropValue.Whole(2), commitEvents[1].payload[1])
        assertEquals(PropValue.Choice(StackOnTransitionPhase.Commit.ordinal), commitEvents[1].payload[2])

        // C. Blocked active screen (screen.canDismiss = false): predictive start emits nothing; commit emits both screen + stack onBackBlocked.
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 1L,
                revision = 2L,
                environment = 1L,
                ops = listOf(Op.Set(3L, mapOf(3 to PropValue.Bool(false)))),
            ),
        )
        stackHandler.sync(stackScope, dispatcher, attached = true)
        engine.sent.clear()
        assertTrue(dispatcher.beginPredictiveBack())
        assertTrue(dispatcher.progressPredictiveBack(0.5f))
        assertEquals(emptyList(), engine.sent.filterIsInstance<ToEngine.Event>(), "blocked predictive start must not emit prematurely")
        assertTrue(dispatcher.cancelPredictiveBack())
        assertEquals(emptyList(), engine.sent.filterIsInstance<ToEngine.Event>(), "cancelling blocked gesture emits nothing")

        assertTrue(dispatcher.beginPredictiveBack())
        assertTrue(dispatcher.commitPredictiveBack())
        val blockedEvents = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(2, blockedEvents.size)
        assertEquals(3L, blockedEvents[0].node)
        assertEquals(ScreenCodec.ON_BACK_BLOCKED, blockedEvents[0].event)
        assertEquals(1L, blockedEvents[1].node)
        assertEquals(StackCodec.ON_BACK_BLOCKED, blockedEvents[1].event)

        // Restore dismissible screen.
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 2L,
                revision = 3L,
                environment = 1L,
                ops = listOf(Op.Set(3L, mapOf(3 to PropValue.Bool(true)))),
            ),
        )
        stackHandler.sync(stackScope, dispatcher, attached = true)

        // D. Open Sheet (PRIORITY_OVERLAY) intercepts BEFORE Stack: start -> progress -> cancel, then start -> commit.
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 3L,
                revision = 4L,
                environment = 1L,
                ops = listOf(Op.Set(4L, mapOf(1 to PropValue.Bool(true), 3 to PropValue.Bool(true)))),
            ),
        )
        sheetHandler.sync(sheetScope, dispatcher, attached = true)
        assertEquals(2, dispatcher.activeCallbackCount)

        engine.sent.clear()
        assertTrue(dispatcher.beginPredictiveBack())
        assertTrue(dispatcher.progressPredictiveBack(0.6f))
        assertEquals(0.6f, lastSheetProgress)
        assertTrue(dispatcher.cancelPredictiveBack())
        assertEquals(0f, lastSheetProgress)
        assertEquals(emptyList(), engine.sent.filterIsInstance<ToEngine.Event>(), "cancelled sheet gesture must not dismiss")

        assertTrue(dispatcher.beginPredictiveBack())
        assertTrue(dispatcher.commitPredictiveBack())
        val sheetDismiss = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(1, sheetDismiss.size)
        assertEquals(4L, sheetDismiss[0].node)
        assertEquals(SheetCodec.ON_DISMISS, sheetDismiss[0].event)

        // E. Non-dismissible open Sheet blocks back and emits SheetCodec.ON_BACK_BLOCKED without reaching Stack.
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 4L,
                revision = 5L,
                environment = 1L,
                ops = listOf(Op.Set(4L, mapOf(3 to PropValue.Bool(false)))),
            ),
        )
        sheetHandler.sync(sheetScope, dispatcher, attached = true)
        engine.sent.clear()
        assertTrue(dispatcher.beginPredictiveBack())
        assertTrue(dispatcher.progressPredictiveBack(0.5f))
        assertEquals(0f, lastSheetProgress, "blocked sheet must not shift progress visually")
        assertTrue(dispatcher.commitPredictiveBack())
        val sheetBlocked = engine.sent.filterIsInstance<ToEngine.Event>()
        assertEquals(1, sheetBlocked.size)
        assertEquals(4L, sheetBlocked[0].node)
        assertEquals(SheetCodec.ON_BACK_BLOCKED, sheetBlocked[0].event)

        // F. Closing Sheet unregisters overlay so back falls back through to Stack, and detaching during predictive back sends Cancel before Detach!
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 5L,
                revision = 6L,
                environment = 1L,
                ops = listOf(Op.Set(4L, mapOf(1 to PropValue.Bool(false)))),
            ),
        )
        sheetHandler.sync(sheetScope, dispatcher, attached = true)
        assertEquals(1, dispatcher.activeCallbackCount)

        engine.sent.clear()
        assertTrue(dispatcher.beginPredictiveBack())
        renderer.stop()
        val cancelIdx = engine.sent.indexOfLast {
            it is ToEngine.Event &&
                it.event == StackCodec.ON_TRANSITION &&
                it.payload[2] == PropValue.Choice(StackOnTransitionPhase.Cancel.ordinal)
        }
        val detachIdx = engine.sent.indexOfLast { it is ToEngine.Control && it.kind == ControlKind.Detach }
        assertTrue(cancelIdx >= 0, "stop() must cancel active predictive back")
        assertTrue(detachIdx > cancelIdx, "cancel must be sent before Detach")
        stackHandler.detach()
        sheetHandler.detach()
        assertEquals(0, dispatcher.activeCallbackCount)
    }

    // 9. Real system palette fast path without engine layout (matching Compose SurfaceRenderer.offer).

    @Test
    fun system_palette_surroundings_fast_path_applies_immediately_without_engine_layout_or_flicker() {
        val engine = FakeViewEngine()
        val port = ViewTextPort.headless()
        val adapter = RecordingViewMountAdapter()
        val waiting = ArrayDeque<() -> Unit>()
        var pendingFrames = 0
        val renderer = ViewSurfaceRenderer(
            engine = engine,
            mount = dev.perigee.api.MountId(1, 1),
            components = vectorRegistry().select(engine.components),
            post = { waiting += it },
            onProblem = {},
            mountAdapter = adapter,
            onFramePending = { pendingFrames += 1 },
        )

        val day = testSurroundings(theme = 0, palette = ViewPalette.Light, port = port)
        renderer.offer(day)
        renderer.start()
        val target = engine.listeners.single().first

        renderer.receiveForTest(
            ToRenderer.Snapshot(
                target = target,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 4, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 400, 800), content = null),
                    NodeRecord(2L, kind = 3, parent = 1L, props = mapOf(1 to PropValue.Str("Card")), binding = Binding.None, rect = PxRect(16, 16, 200, 28), content = null),
                ),
            ),
        )
        assertEquals(1L, renderer.store.relayoutCount)
        assertEquals(0L, renderer.paletteRevision)
        assertEquals(1, pendingFrames)

        // Offer new surroundings differing ONLY in themeRevision + palette (real system dark mode change!).
        engine.sent.clear()
        val night = day.copy(
            environment = day.environment.copy(themeRevision = 1),
            palette = ViewPalette.Dark,
        )
        renderer.offer(night)

        // BEFORE engine sends ANY batch back: palette is ALREADY applied locally with ZERO relayout!
        assertEquals(ViewPalette.Dark, renderer.store.palette, "local palette fast path must apply immediately")
        assertEquals(1L, renderer.paletteRevision)
        assertEquals(1L, renderer.store.relayoutCount, "fast path must trigger ZERO relayouts")
        assertEquals(2L, adapter.paletteInvalidateCount)
        assertEquals(2, pendingFrames)
        assertEquals(1, engine.sent.filterIsInstance<ToEngine.Surroundings>().size, "still notifies engine")

        // An in-flight earlier engine batch (envRev=1 < localPaletteEnv=2) must NOT flicker back to Light!
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 1L,
                revision = 2L,
                environment = 1L,
                ops = listOf(Op.Set(2L, mapOf(1 to PropValue.Str("Card Updated")))),
            ),
        )
        assertEquals(ViewPalette.Dark, renderer.store.palette, "older engine batch must preserve pending local palette")

        // Engine confirmation batch for envRev=2 with empty ops causes ZERO relayout and ZERO redundant palette invalidation!
        val relayoutsBeforeConfirm = renderer.store.relayoutCount
        val paletteInvalidatesBeforeConfirm = adapter.paletteInvalidateCount
        renderer.receiveForTest(
            ToRenderer.Batch(
                target = target,
                base = 2L,
                revision = 3L,
                environment = 2L,
                ops = emptyList(),
            ),
        )
        assertEquals(relayoutsBeforeConfirm, renderer.store.relayoutCount)
        assertEquals(paletteInvalidatesBeforeConfirm, adapter.paletteInvalidateCount)
        assertEquals(ViewPalette.Dark, renderer.store.palette)

        // Duplicate applyPaletteOnly with same palette is a no-op (no bogus paletteRevision or pending frame).
        val pRevBeforeDup = renderer.paletteRevision
        val pendingBeforeDup = pendingFrames
        renderer.applyPaletteOnly(ViewPalette.Dark)
        assertEquals(pRevBeforeDup, renderer.paletteRevision)
        assertEquals(pendingBeforeDup, pendingFrames)

        renderer.stop()
    }

    @Test
    fun app_state_and_clock_alone_never_relayout_and_never_hold_back_a_new_palette() {
        val engine = FakeViewEngine()
        val renderer = ViewSurfaceRenderer(
            engine = engine,
            mount = dev.perigee.api.MountId(1, 1),
            components = vectorRegistry().select(engine.components),
            post = { it() },
            onProblem = {},
        )
        val day = testSurroundings()
        renderer.offer(day)
        renderer.start()
        val target = engine.listeners.single().first
        renderer.receiveForTest(
            ToRenderer.Snapshot(
                target = target,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 4, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 400, 800), content = null),
                ),
            ),
        )
        val relayouts = renderer.store.relayoutCount
        engine.sent.clear()

        val left = day.copy(environment = day.environment.copy(appState = AppState.Background))
        renderer.offer(left)
        assertEquals(0L, renderer.paletteRevision)

        // The user changed the theme and the clock while they were away.
        val back = left.copy(
            environment = day.environment.copy(appState = AppState.Active, is24Hour = true, themeRevision = 1, dark = true),
            palette = ViewPalette.Dark,
        )
        renderer.offer(back)
        assertEquals(ViewPalette.Dark, renderer.store.palette, "no wait for the engine")
        assertEquals(
            listOf(AppState.Background to false, AppState.Active to true),
            engine.sent.filterIsInstance<ToEngine.Surroundings>().map { it.environment.appState to it.environment.is24Hour },
        )

        for (environment in 2L..3L) {
            renderer.receiveForTest(
                ToRenderer.Batch(target, base = environment - 1, revision = environment, environment = environment, ops = emptyList()),
            )
        }
        assertEquals(3L, renderer.store.revision)
        assertEquals(relayouts, renderer.store.relayoutCount)
        renderer.stop()
    }

    // 10. Avoid redundant frame callbacks (coalesced onDrawn + zero duplicate posts).

    @Test
    fun frame_draw_notifications_coalesce_and_skip_redundant_posts() {
        val engine = FakeViewEngine()
        val port = ViewTextPort.headless()
        val posted = ArrayDeque<() -> Unit>()
        var postCount = 0
        val renderer = ViewSurfaceRenderer(
            engine = engine,
            mount = dev.perigee.api.MountId(1, 1),
            components = vectorRegistry().select(engine.components),
            post = { work ->
                postCount += 1
                posted += work
            },
            onProblem = {},
        )
        val day = testSurroundings(theme = 0, palette = ViewPalette.Light, port = port)
        renderer.offer(day)
        renderer.start()
        val target = engine.listeners.single().first

        renderer.receiveForTest(
            ToRenderer.Snapshot(
                target = target,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 4, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 400, 800), content = null),
                ),
            ),
        )
        renderer.offer(day.copy(environment = day.environment.copy(themeRevision = 1), palette = ViewPalette.Dark))
        assertEquals(1L, renderer.store.revision)
        assertEquals(1L, renderer.paletteRevision)

        postCount = 0
        // Single coalesced onDrawn advances BOTH presented and palettePresented in ONE post!
        renderer.onDrawn(renderer.store.revision, renderer.paletteRevision)
        assertEquals(1, postCount, "revision + paletteRevision must coalesce into a single post")

        // Repeated frame draws with unchanged revisions must schedule ZERO additional posts!
        renderer.onDrawn(renderer.store.revision, renderer.paletteRevision)
        renderer.onDrawn(renderer.store.revision, renderer.paletteRevision)
        assertEquals(1, postCount, "redundant frame callbacks must not schedule extra posts")

        while (posted.isNotEmpty()) posted.removeFirst()()
        assertEquals(1L, renderer.presented)
        assertEquals(1L, renderer.palettePresented)

        renderer.stop()
    }

    // 11. Forced RTL BoringLayout guard + definite-width text contract.

    @Test
    fun forced_rtl_bypasses_boring_layout_and_definite_width_contract_holds() {
        // Pure BoringLayout guard tests.
        assertTrue(
            canAttemptBoringLayout(
                isPlainString = true,
                leadingPx = null,
                alignment = Layout.Alignment.ALIGN_NORMAL,
                direction = Flow.Content,
                rtl = false,
                text = "Hello",
            ),
        )
        assertFalse(
            canAttemptBoringLayout(
                isPlainString = true,
                leadingPx = null,
                alignment = Layout.Alignment.ALIGN_NORMAL,
                direction = Flow.Rtl,
                rtl = false,
                text = "Hello",
            ),
            "forced Flow.Rtl on Latin text must never use BoringLayout",
        )
        assertFalse(
            canAttemptBoringLayout(
                isPlainString = true,
                leadingPx = null,
                alignment = Layout.Alignment.ALIGN_NORMAL,
                direction = Flow.Rtl,
                rtl = true,
                text = "Hello",
            ),
        )
        assertFalse(
            canAttemptBoringLayout(
                isPlainString = true,
                leadingPx = null,
                alignment = Layout.Alignment.ALIGN_NORMAL,
                direction = Flow.Content,
                rtl = true,
                text = "123",
            ),
            "neutral/digit text in RTL host resolves RTL and must bypass BoringLayout",
        )
        assertFalse(
            canAttemptBoringLayout(
                isPlainString = true,
                leadingPx = null,
                alignment = Layout.Alignment.ALIGN_NORMAL,
                direction = Flow.Content,
                rtl = false,
                text = "مرحبا",
            ),
            "Arabic text must bypass BoringLayout",
        )

        val port = ViewTextPort.headless()
        val env = port.environment(ViewTextStyles.Default, density = 2f, fontScale = 1f)

        // Headless shaper also marks forced RTL as non-boring and non-LTR, preventing invalid natural reuse.
        val rtlRecipe = TextRecipe(TypeRole.Body, direction = Flow.Rtl)
        val latin = listOf(TextSpan("Hello"))
        val rtlMax = port.measure(
            TextRequest(latin, rtlRecipe, false, 1, 2.0, 1.0, env.fontRevision, env.metrics.generation, "en", false, TextWidth.Max),
        )
        val rtlWider = port.resolveForDraw(
            environment = env,
            spans = latin,
            recipe = rtlRecipe,
            ellipsis = false,
            maxLines = 1,
            rtl = false,
            widthPx = rtlMax.width + 120,
        )
        assertFalse(rtlWider.isBoring, "forced Flow.Rtl must never produce BoringLayout")
        assertFalse(rtlWider.isLtrOrEmpty, "forced Flow.Rtl must report non-LTR")
        assertEquals(rtlMax.width + 120, rtlWider.metrics.width)

        // Definite-width contract: measure(Definite(px)) MUST ALWAYS return metrics.width == px,
        // even when a narrower TextWidth.Max natural layout is already cached!
        val shortSpans = listOf(TextSpan("Hi"))
        val body = TextRecipe(TypeRole.Body)
        val maxMetrics = port.measure(
            TextRequest(shortSpans, body, false, 1, 2.0, 1.0, env.fontRevision, env.metrics.generation, "en", false, TextWidth.Max),
        )
        assertTrue(maxMetrics.width < 300)

        val defMetrics = port.measure(
            TextRequest(shortSpans, body, false, 1, 2.0, 1.0, env.fontRevision, env.metrics.generation, "en", false, TextWidth.Definite(300)),
        )
        assertEquals(300, defMetrics.width, "TextWidth.Definite(300) must return width=300 even after Max cache")
        assertEquals(maxMetrics.height, defMetrics.height)

        // Negative definite width clamps safely to 0.
        val negDef = port.measure(
            TextRequest(shortSpans, body, false, 1, 2.0, 1.0, env.fontRevision, env.metrics.generation, "en", false, TextWidth.Definite(-12)),
        )
        assertEquals(0, negDef.width)

        // Exact definite-width cache requires exact width match (fitsDefinite).
        val cache = ViewTextLayoutCache(maxEntries = 8)
        val shaped300 = ViewShapedText(
            layout = null,
            metrics = dev.perigee.api.TextMetrics(300, 24, floatArrayOf(18f), intArrayOf(2), 1, false),
            isBoring = true,
            isLtrOrEmpty = true,
        )
        assertTrue(shaped300.fitsDefinite(300))
        assertFalse(shaped300.fitsDefinite(320), "fitsDefinite must require exact definite width")
        assertFalse(shaped300.fitsDefinite(280))
        cache.putDefinite(ViewTextLayoutKey(1, shortSpans, body, false, 1, false, 300), shaped300)
        assertNotNull(cache.lookup(ViewTextLayoutKey(1, shortSpans, body, false, 1, false, 300)))
        assertNull(cache.lookup(ViewTextLayoutKey(1, shortSpans, body, false, 1, false, 301)))

        // Arabic in LTR host must NOT reuse narrower natural layout at wider definite width.
        val arabic = listOf(TextSpan("مرحبا"))
        val arMax = port.measure(
            TextRequest(arabic, body, false, 1, 2.0, 1.0, env.fontRevision, env.metrics.generation, "ar", false, TextWidth.Max),
        )
        val arDrawWider = port.resolveForDraw(
            environment = env,
            spans = arabic,
            recipe = body,
            ellipsis = false,
            maxLines = 1,
            rtl = false,
            widthPx = arMax.width + 100,
        )
        assertEquals(arMax.width + 100, arDrawWider.metrics.width)
        assertFalse(arDrawWider.isLtrOrEmpty)

        // TextPort.measureBatch uses measureBatchRequests and honors definite widths.
        val batchOut = port.measureBatch(
            listOf(
                TextRequest(shortSpans, body, false, 1, 2.0, 1.0, env.fontRevision, env.metrics.generation, "en", false, TextWidth.Definite(240)),
                TextRequest(latin, body, false, 1, 2.0, 1.0, env.fontRevision, env.metrics.generation, "en", false, TextWidth.Definite(180)),
            ),
        )
        assertEquals(listOf(240, 180), batchOut.map { it.width })
    }

    // 12. Optional Material 3 View design alongside Retro + live switching without new dependencies.

    @Test
    fun material3_view_design_coexists_with_retro_and_switches_live() {
        val choices = fullChoices()
        val engine = FakeViewEngine(choices)
        val registry = ViewPlatformRegistry(
            plugins = listOf(ViewBuiltinsPlugin(), Material3ViewPlugin(), RetroViewPlugin()),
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
        val lease = host.attach(RecordingViewMountAdapter())
        lease.offer(testSurroundings(port = port, controls = host.controls))
        val originalMount = host.mount
        assertNotNull(originalMount)

        // Switch default -> material3 on the same mount.
        host.selectDesign(design = Material3ViewPlugin.DESIGN)
        assertEquals(originalMount, host.mount)
        assertEquals(Material3ViewPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(Material3ViewPlugin.VIEW, host.activeBindings[3].id)
        assertEquals(Material3ViewPlugin.SWITCH, host.activeBindings[4].id)
        assertEquals(Material3ViewPlugin.SLIDER, host.activeBindings[5].id)
        assertEquals(ViewBuiltinsPlugin.TEXT, host.activeBindings[2].id)
        assertEquals(64f, host.controls["button.filled"]?.minWidth)
        assertEquals(48f, host.controls["button.filled"]?.minHeight)
        assertEquals(128f, host.controls["slider"]?.minWidth)

        // Switch material3 -> retro seamlessly (no ambiguity across all 13 built-in components!).
        host.selectDesign(design = RetroViewPlugin.DESIGN)
        assertEquals(originalMount, host.mount)
        assertEquals(RetroViewPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(RetroViewPlugin.PANEL, host.activeBindings[3].id)
        assertEquals(RetroViewPlugin.SWITCH, host.activeBindings[4].id)
        assertEquals(RetroViewPlugin.SLIDER, host.activeBindings[5].id)
        assertEquals(72f, host.controls["button.filled"]?.minWidth)

        // Per-control mix: Material 3 design with Retro button override.
        host.selectDesign(
            design = Material3ViewPlugin.DESIGN,
            overrides = mapOf("@perigee/button" to RetroViewPlugin.BUTTON),
        )
        assertEquals(RetroViewPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(Material3ViewPlugin.SWITCH, host.activeBindings[4].id)
        assertEquals(Material3ViewPlugin.SLIDER, host.activeBindings[5].id)

        // Switch back to android-view default.
        host.selectDesign(design = ViewBuiltinsPlugin.DESIGN)
        assertEquals(ViewBuiltinsPlugin.BUTTON, host.activeBindings[0].id)
        assertEquals(ViewBuiltinsPlugin.VIEW, host.activeBindings[3].id)

        // Verify Material 3 baseline palettes & typography tokens exist.
        assertFalse(ViewPalette.Material3Light.dark)
        assertTrue(ViewPalette.Material3Dark.dark)
        assertEquals(14f, Material3ViewPlugin.TEXT_STYLES.body.fontSizeSp)
        assertEquals(22f, Material3ViewPlugin.TEXT_STYLES.title.fontSizeSp)

        lease.end()
        host.dispose()
    }

    @Test
    fun canvas_group_measures_dirty_child_even_when_dimensions_are_unchanged() {
        // Unchanged clean child skips redundant measure.
        assertFalse(
            shouldMeasureChild(
                needsNativeMeasure = false,
                layoutRequested = false,
                measuredWidth = 360,
                measuredHeight = 640,
                targetWidth = 360,
                targetHeight = 640,
            ),
        )
        // Dirty child (e.g. ui.Show/ui.For inserted descendants inside a fixed-size container) MUST measure
        // so Android sets PFLAG_LAYOUT_REQUIRED and runs onLayout() for new descendants.
        assertTrue(
            shouldMeasureChild(
                needsNativeMeasure = false,
                layoutRequested = true,
                measuredWidth = 360,
                measuredHeight = 640,
                targetWidth = 360,
                targetHeight = 640,
            ),
        )
        // Size change or native-measured child also measures.
        assertTrue(
            shouldMeasureChild(
                needsNativeMeasure = false,
                layoutRequested = false,
                measuredWidth = 360,
                measuredHeight = 600,
                targetWidth = 360,
                targetHeight = 640,
            ),
        )
        assertTrue(
            shouldMeasureChild(
                needsNativeMeasure = true,
                layoutRequested = false,
                measuredWidth = 360,
                measuredHeight = 640,
                targetWidth = 360,
                targetHeight = 640,
            ),
        )
    }

    @Test
    fun material3_expressive_controls_and_segmented_progress_helpers_behave_deterministically() {
        // Segmented option parsing & selection indexing.
        assertEquals(listOf("Day", "Week", "Month"), parseSegmentedOptions("Day | Week | Month"))
        assertEquals(listOf("A", "B"), parseSegmentedOptions("A, B"))
        assertEquals(emptyList(), parseSegmentedOptions("   "))
        assertEquals(1, resolvedSegmentedIndex(listOf("Day", "Week", "Month"), "Week"))
        assertEquals(-1, resolvedSegmentedIndex(listOf("Day", "Week"), "Missing"))

        // Progress clamping & default accessible label.
        assertEquals(0f, clampProgressFraction(-0.5))
        assertEquals(1f, clampProgressFraction(2.0))
        assertEquals(0f, clampProgressFraction(Double.NaN))
        assertEquals(0.42f, clampProgressFraction(0.42))
        assertEquals("Loading", defaultProgressLabel(dev.perigee.builtins.generated.ProgressProps()))
        assertEquals("75%", defaultProgressLabel(dev.perigee.builtins.generated.ProgressProps(value = 0.75)))

        // Expressive button corner radius morphs from full pill (20dp) -> Small (8dp) per ButtonSmallTokens.
        assertEquals(40f, computeExpressiveButtonCornerRadiusPx(80f, 2f, 0f))
        assertEquals(16f, computeExpressiveButtonCornerRadiusPx(80f, 2f, 1f))
        assertEquals(28f, computeExpressiveButtonCornerRadiusPx(80f, 2f, 0.5f))

        // Official MotionScheme.Expressive damped harmonic spring physics.
        val fastSpatial = Material3MotionScheme.ExpressiveFastSpatial
        assertEquals(0f, fastSpatial.evaluate(0f))
        assertTrue(fastSpatial.evaluate(0.11f) > 1.0f, "Under-damped ExpressiveFastSpatial (zeta=0.6) must overshoot")
        assertTrue(kotlin.math.abs(fastSpatial.evaluate(1.0f) - 1.0f) < 0.01f, "Spring must settle to 1.0")
        val fastEffects = Material3MotionScheme.ExpressiveFastEffects
        assertTrue(fastEffects.evaluate(0.05f) <= 1.001f, "Critically damped ExpressiveFastEffects (zeta=1.0) must not overshoot")

        // Exact 7-polygon M3 Expressive LoadingIndicator morph sequence & wavy progress amplitude taper.
        assertEquals(7, Material3ExpressiveShapes.IndeterminateSequence.size)
        for (shape in Material3ExpressiveShapes.IndeterminateSequence) {
            assertEquals(Material3ExpressiveShapes.SAMPLE_COUNT * 2, shape.points.size)
        }
        assertEquals(0f, Material3WavyPath.determinateAmplitudeFactor(0.02f))
        assertEquals(1f, Material3WavyPath.determinateAmplitudeFactor(0.5f))
        assertEquals(0f, Material3WavyPath.determinateAmplitudeFactor(0.99f))
        assertEquals(0f, Material3WavyPath.determinateAmplitudeFactor(0.1f))
        assertEquals(1f, Material3WavyPath.determinateAmplitudeFactor(0.11f))
        assertEquals(1f, Material3WavyPath.determinateAmplitudeFactor(0.94f))
        assertEquals(0f, Material3WavyPath.determinateAmplitudeFactor(0.95f))

        // Exact 15% ButtonGroup sibling press-expansion keeps total width invariant.
        val expandedWidths = Material3ButtonGroupLayout.computeWidths(
            count = 3,
            totalWidth = 304f,
            gap = 2f,
            pressedIndex = 1,
            pressProgress = 1f,
        )
        assertTrue(expandedWidths[1] > 110f, "Pressed middle segment must expand ~15%")
        assertTrue(expandedWidths[0] < 100f && expandedWidths[2] < 100f, "Adjacent segments must compress symmetrically")
        assertEquals(300f, expandedWidths.sum(), 0.01f)

        // Floating pill navigation bar geometry: 62dp tall, 14dp margin, floating 10dp above bottom safe area.
        val pill = computeFloatingPillBounds(
            viewWidthPx = 800f,
            viewHeightPx = 1600f,
            tabCount = 4,
            density = 2f,
            bottomSafeAreaPx = 48f,
        )
        assertEquals(124f, pill.height, 0.01f)
        assertEquals(1600f - 20f - 48f, pill.bottom, 0.01f)

        // Connected segment corners: outer ends full pill, inner connected edges 8dp, active segment full pill.
        val leading = computeConnectedSegmentRadii(index = 0, count = 3, isSelected = false, outerRadiusPx = 20f, innerRadiusPx = 8f, rtl = false)
        assertEquals(20f, leading[0])
        assertEquals(8f, leading[2])
        val middle = computeConnectedSegmentRadii(index = 1, count = 3, isSelected = false, outerRadiusPx = 20f, innerRadiusPx = 8f, rtl = false)
        assertEquals(8f, middle[0])
        assertEquals(8f, middle[2])
        val activeMiddle = computeConnectedSegmentRadii(index = 1, count = 3, isSelected = true, outerRadiusPx = 20f, innerRadiusPx = 8f, rtl = false)
        assertEquals(20f, activeMiddle[0])
        assertEquals(20f, activeMiddle[2])

        // Expressive typography + tabular numerals (`tnum`) feature propagation.
        assertEquals(500, Material3ViewPlugin.EXPRESSIVE_TEXT_STYLES.title.fontWeight)
        assertEquals(700, Material3ViewPlugin.EXPRESSIVE_TEXT_STYLES.label.fontWeight)
        assertEquals("tnum", Material3ViewPlugin.TABULAR_EXPRESSIVE_TEXT_STYLES.body.fontFeatureSettings)
        val resolved = resolveTextStyle(
            TextRecipe(TypeRole.Body),
            Material3ViewPlugin.TABULAR_EXPRESSIVE_TEXT_STYLES,
        )
        assertEquals("tnum", resolved.fontFeatureSettings)

        // Full 47-control registry swaps cleanly to Material 3 Expressive and back.
        val registry = ViewPlatformRegistry(
            plugins = listOf(ViewBuiltinsPlugin(), Material3ViewPlugin(), RetroViewPlugin()),
            design = ViewBuiltinsPlugin.DESIGN,
        )
        val choices = registry.controls
            .filter { it.design == ViewBuiltinsPlugin.DESIGN }
            .sortedBy { it.component }
            .map { ComponentChoice(it.component, it.id) }
        assertEquals(47, choices.size)

        val m3 = registry.resolve(choices, design = Material3ViewPlugin.DESIGN).associate { it.codec.name to it.id }
        assertEquals(Material3ViewPlugin.APP_BAR, m3["@perigee/app-bar"])
        assertEquals(Material3ViewPlugin.BUTTON_GROUP, m3["@perigee/button-group"])
        assertEquals(Material3ViewPlugin.FAB_MENU, m3["@perigee/fab-menu"])
        assertEquals(ViewBuiltinsPlugin.PAGER, m3["@perigee/pager"])
        assertEquals(Material3ViewPlugin.VIEW, m3["@perigee/view"])
        assertEquals(Material3ViewPlugin.BUTTON, m3["@perigee/button"])
        assertEquals(Material3ViewPlugin.SWITCH, m3["@perigee/switch"])
        assertEquals(Material3ViewPlugin.SLIDER, m3["@perigee/slider"])
        assertEquals(Material3ViewPlugin.TABS, m3["@perigee/tabs"])
        assertEquals(Material3ViewPlugin.SCREEN, m3["@perigee/screen"])
        assertEquals(Material3ViewPlugin.TEXT_INPUT, m3["@perigee/text-input"])
        assertEquals(Material3ViewPlugin.SHEET, m3["@perigee/sheet"])
        assertEquals(Material3ViewPlugin.SEGMENTED, m3["@perigee/segmented"])
        assertEquals(Material3ViewPlugin.PROGRESS, m3["@perigee/progress"])
        assertEquals(Material3ViewPlugin.LOADING_INDICATOR, m3["@perigee/loading-indicator"])
        assertEquals(Material3ViewPlugin.FLOATING_TOOLBAR, m3["@perigee/floating-toolbar"])
        assertEquals(Material3ViewPlugin.SPLIT_BUTTON, m3["@perigee/split-button"])
        assertEquals(Material3ViewPlugin.FAB, m3["@perigee/fab"])
        assertEquals(Material3ViewPlugin.ICON_BUTTON, m3["@perigee/icon-button"])
        assertEquals(Material3ViewPlugin.CHECKBOX, m3["@perigee/checkbox"])
        assertEquals(Material3ViewPlugin.RADIO, m3["@perigee/radio"])
        assertEquals(Material3ViewPlugin.CHIP, m3["@perigee/chip"])
        assertEquals(Material3ViewPlugin.DIALOG, m3["@perigee/dialog"])
        assertEquals(Material3ViewPlugin.SNACKBAR, m3["@perigee/snackbar"])
        assertEquals(Material3ViewPlugin.SEARCH_BAR, m3["@perigee/search-bar"])
        assertEquals(Material3ViewPlugin.MENU, m3["@perigee/menu"])
        assertEquals(Material3ViewPlugin.PICKER, m3["@perigee/picker"])
        assertEquals(Material3ViewPlugin.NAV_RAIL, m3["@perigee/nav-rail"])
        assertEquals(ViewBuiltinsPlugin.ICON, m3["@perigee/icon"])
        assertEquals(ViewBuiltinsPlugin.TEXT, m3["@perigee/text"])

        // Pure ISO date/time parser & formatter for Picker.
        assertEquals(ParsedDate(2026, 12, 20), parseIsoDate("2026-12-20"))
        assertEquals("2026-12-20", formatIsoDate(2026, 12, 20))
        assertEquals(ParsedTime(9, 5), parseIsoTime("09:05"))
        assertEquals("09:05", formatIsoTime(9, 5))
        assertEquals(null, parseIsoDate("invalid"))
        assertEquals(null, parseIsoTime("25:99"))

        // Standard vector icon names & aliases resolve cleanly.
        for (icon in listOf(
            "home", "calendar-days", "calendar-clock", "calendar-off", "calendar-minus",
            "chart-column", "columns-3", "undo-2", "files", "graduation-cap", "sparkles",
            "fingerprint", "fingerprint-pattern", "utensils", "log-out", "plug", "unplug",
            "add", "close", "chevron-left", "map-pin", "briefcase", "flask", "flask-conical",
            "flame", "camera", "list", "list-todo", "bed", "party-popper", "pen-line", "flag",
            "triangle-alert", "cloud-off", "ellipsis", "sun-medium", "book-open-text",
            "square-activity",
        )) {
            assertTrue(ViewVectorIcons.isKnown(icon), "expected built-in vector icon $icon")
        }
        assertTrue(ViewVectorIcons.hasFilledVariant("home"), "home has a dedicated filled variant")
        assertFalse(ViewVectorIcons.hasFilledVariant("utensils"), "utensils keeps outline glyph when selected")

        // Custom SVG path icon registration parses standard path commands and registers by name.
        PerigeeVectorIcons.register("brand-badge", "M4 12 L12 4 L20 12 L12 20 Z")
        assertTrue(PerigeeVectorIcons.isKnown("brand-badge"))
        val parsedCmds = parseSvgPathCommands("M4 12 L12 4 L20 12 L12 20 Z")
        assertEquals(5, parsedCmds.size)
        PerigeeVectorIcons.unregister("brand-badge")
        assertFalse(PerigeeVectorIcons.isKnown("brand-badge"))

        // Material 3 Expressive floating tabs:
        // - overlay child content (zero bottom inset reserve)
        // - width = tabs * 94dp clamped to [216dp, 388dp] with 12dp horizontal margin
        // - light active pill uses primaryContainer@72% + primary@16% rim + onPrimaryContainer ink
        // - dark active pill uses onSurface@13% + onSurface@10% rim + onSurface ink
        assertEquals(0f, M3_TABS_BAR_METRICS.inset.bottom)
        val pill2 = computeFloatingPillBounds(viewWidthPx = 412f, viewHeightPx = 800f, density = 1f, bottomSafeAreaPx = 24f, tabCount = 2)
        assertEquals(216f, pill2.right - pill2.left, 0.01f)
        val pill4 = computeFloatingPillBounds(viewWidthPx = 412f, viewHeightPx = 800f, density = 1f, bottomSafeAreaPx = 24f, tabCount = 4)
        assertEquals(376f, pill4.right - pill4.left, 0.01f)
        val pill5 = computeFloatingPillBounds(viewWidthPx = 500f, viewHeightPx = 800f, density = 1f, bottomSafeAreaPx = 24f, tabCount = 5)
        assertEquals(388f, pill5.right - pill5.left, 0.01f)
        val pillNarrow = computeFloatingPillBounds(viewWidthPx = 300f, viewHeightPx = 800f, density = 1f, bottomSafeAreaPx = 24f, tabCount = 4)
        assertEquals(276f, pillNarrow.right - pillNarrow.left, 0.01f)
        assertEquals(12f, pillNarrow.left, 0.01f)

        val rootLightTheme = ViewTheme(parent = null, overrides = emptyMap(), host = { ViewPalette.Light })
        val rootDarkTheme = ViewTheme(parent = null, overrides = emptyMap(), host = { ViewPalette.Dark })
        val defaultLightTokens = Material3ColorTokens.resolve(rootLightTheme)
        val defaultLightPill = resolveMaterial3TabActivePillStyle(
            tokens = defaultLightTokens,
            useAccentOverride = false,
            dark = false,
        )
        assertEquals(defaultLightTokens.primaryContainer and 0x00FFFFFF, defaultLightPill.fill and 0x00FFFFFF)
        val lightPillAlpha = (defaultLightPill.fill ushr 24) and 0xFF
        assertTrue(lightPillAlpha in 175..195, "expected ~0.72 light active pill alpha, got $lightPillAlpha")
        assertEquals(defaultLightTokens.primary and 0x00FFFFFF, defaultLightPill.rim and 0x00FFFFFF)
        val lightRimAlpha = (defaultLightPill.rim ushr 24) and 0xFF
        assertTrue(lightRimAlpha in 35..46, "expected ~0.16 light rim alpha, got $lightRimAlpha")
        assertEquals(defaultLightTokens.onPrimaryContainer, defaultLightPill.ink)

        val defaultDarkTokens = Material3ColorTokens.resolve(rootDarkTheme)
        val defaultDarkPill = resolveMaterial3TabActivePillStyle(
            tokens = defaultDarkTokens,
            useAccentOverride = false,
            dark = true,
        )
        assertEquals(defaultDarkTokens.onSurface and 0x00FFFFFF, defaultDarkPill.fill and 0x00FFFFFF)
        val darkPillAlpha = (defaultDarkPill.fill ushr 24) and 0xFF
        assertTrue(darkPillAlpha in 28..38, "expected ~0.13 dark active pill alpha, got $darkPillAlpha")
        assertEquals(defaultDarkTokens.onSurface and 0x00FFFFFF, defaultDarkPill.rim and 0x00FFFFFF)
        val darkRimAlpha = (defaultDarkPill.rim ushr 24) and 0xFF
        assertTrue(darkRimAlpha in 20..30, "expected ~0.10 dark rim alpha, got $darkRimAlpha")
        assertEquals(defaultDarkTokens.onSurface, defaultDarkPill.ink)

        // Effective root theme polarity follows surface overrides (light OS + dark surface -> dark;
        // dark OS + light surface -> light), inspecting single-child root wrappers.
        val darkOverrideTheme = rootLightTheme.nested(
            listOf(
                mapOf(
                    ColorRole.Surface to ColorPair(
                        fill = ColorValue.Literal(0xFF0E0F11.toInt(), 0xFF0E0F11.toInt(), 0xFF0E0F11.toInt(), 0xFF0E0F11.toInt()),
                        ink = ColorValue.Literal(0xFFF5F5F7.toInt(), 0xFFF5F5F7.toInt(), 0xFFF5F5F7.toInt(), 0xFFF5F5F7.toInt()),
                    ),
                ),
            ),
        )
        val lightOverrideTheme = rootDarkTheme.nested(
            listOf(
                mapOf(
                    ColorRole.Surface to ColorPair(
                        fill = ColorValue.Literal(0xFFF8F9FA.toInt(), 0xFFF8F9FA.toInt(), 0xFFF8F9FA.toInt(), 0xFFF8F9FA.toInt()),
                        ink = ColorValue.Literal(0xFF1B1C1C.toInt(), 0xFF1B1C1C.toInt(), 0xFF1B1C1C.toInt(), 0xFF1B1C1C.toInt()),
                    ),
                ),
            ),
        )
        val darkWrappedRoot = leaf(1L, ViewBoxBinding, ViewCodec.initial).apply {
            theme = rootLightTheme
            children = listOf(leaf(2L, ViewBoxBinding, ViewCodec.initial).apply { theme = darkOverrideTheme })
        }
        assertTrue(resolveEffectiveRootDark(listOf(darkWrappedRoot), fallbackDark = false))
        val lightWrappedRoot = leaf(3L, ViewBoxBinding, ViewCodec.initial).apply {
            theme = rootDarkTheme
            children = listOf(leaf(4L, ViewBoxBinding, ViewCodec.initial).apply { theme = lightOverrideTheme })
        }
        assertFalse(resolveEffectiveRootDark(listOf(lightWrappedRoot), fallbackDark = true))
        assertTrue(resolveEffectiveRootDark(emptyList(), fallbackDark = true))
        // Material3SurfaceView elevation is shadow-only (zero accent overlay tint at any elevation).
        assertEquals(0f, material3ElevationTintAlpha(0.0, dark = false))
        assertEquals(0f, material3ElevationTintAlpha(0.0, dark = true))
        assertEquals(0f, material3ElevationTintAlpha(-1.0, dark = true))
        assertEquals(0f, material3ElevationTintAlpha(1.0, dark = false))
        assertEquals(0f, material3ElevationTintAlpha(3.0, dark = false))
        assertEquals(0f, material3ElevationTintAlpha(6.0, dark = true))

        // Full 5-role M3 typography scale (display, headline, title, body, label) resolves through ViewTextRecipe.
        assertEquals(36f, resolveTextStyle(TextRecipe(TypeRole.Display), ViewTextStyles.Default).fontSizeSp)
        assertEquals(24f, resolveTextStyle(TextRecipe(TypeRole.Headline), ViewTextStyles.Default).fontSizeSp)
        assertEquals(22f, resolveTextStyle(TextRecipe(TypeRole.Title), ViewTextStyles.Default).fontSizeSp)
        assertEquals(14f, resolveTextStyle(TextRecipe(TypeRole.Body), ViewTextStyles.Default).fontSizeSp)
        assertEquals(14f, resolveTextStyle(TextRecipe(TypeRole.Label), ViewTextStyles.Default).fontSizeSp)
        assertEquals("tnum", ViewTextStyles.Default.withTabularNumerals().display.fontFeatureSettings)
        assertEquals("tnum", ViewTextStyles.Default.withTabularNumerals().headline.fontFeatureSettings)
        assertEquals(dev.perigee.builtins.generated.CheckboxOnChangeChecked.On, nextCheckboxState(dev.perigee.builtins.generated.CheckboxChecked.Off))
        assertEquals(dev.perigee.builtins.generated.CheckboxOnChangeChecked.Off, nextCheckboxState(dev.perigee.builtins.generated.CheckboxChecked.On))
        assertEquals(dev.perigee.builtins.generated.CheckboxOnChangeChecked.On, nextCheckboxState(dev.perigee.builtins.generated.CheckboxChecked.Mixed))

        // Tabs content clip bounds keep child pixels strictly above the bottom tab bar (and safe-area reserve).
        assertEquals(1440f, tabsContentClipBottomPx(viewHeightPx = 1600, barReservePx = 160f, hasTabs = true))
        assertEquals(1600f, tabsContentClipBottomPx(viewHeightPx = 1600, barReservePx = 160f, hasTabs = false))
        assertEquals(0f, tabsContentClipBottomPx(viewHeightPx = 100, barReservePx = 160f, hasTabs = true))

        // Scroll viewport clip rect tracks (scrollX, scrollY, width, height) for both vertical and horizontal scroll.
        assertEquals(PxRect(0, 240, 360, 500), scrollViewportClipRect(scrollX = 0, scrollY = 240, width = 360, height = 500))
        assertEquals(PxRect(180, 0, 360, 120), scrollViewportClipRect(scrollX = 180, scrollY = 0, width = 360, height = 120))

        // Regression: Android View.setOnClickListener(null) sets isClickable = true internally,
        // so setClickable(false) MUST always run after setOnClickListener(null).
        var simulatedClickable = true
        val callOrder = mutableListOf<String>()
        applyClickActionOrder(
            clickable = false,
            hasAction = false,
            setListener = { attach ->
                callOrder += "listener:$attach"
                // Simulates AOSP View.java: setOnClickListener ALWAYS flips isClickable = true.
                simulatedClickable = true
            },
            setClickable = { value ->
                callOrder += "clickable:$value"
                simulatedClickable = value
            },
        )
        assertEquals(listOf("listener:false", "clickable:false"), callOrder)
        assertFalse(simulatedClickable, "non-clickable View must remain !isClickable after clearing listener")

        // Disabled clickable view must also finish with !isClickable.
        var disabledClickable = true
        applyClickActionOrder(
            clickable = false,
            hasAction = true,
            setListener = { disabledClickable = true },
            setClickable = { value -> disabledClickable = value },
        )
        assertFalse(disabledClickable, "disabled View must remain !isClickable")

        // Per-corner radii (with RTL mirroring), dashed border props, Tab/Tablist a11y roles,
        // sticky indices parser, and pager snap calculation.
        val connectedTop = dev.perigee.api.SharedProps(
            radiusTopStart = 22.0,
            radiusTopEnd = 22.0,
            radiusBottomStart = 6.0,
            radiusBottomEnd = 6.0,
            borderStyle = dev.perigee.api.BorderStyle.Dashed,
            borderDash = 8.0,
            borderGap = 4.0,
            role = dev.perigee.api.RoleOverride.Tab,
        )
        assertTrue(hasPerCornerRadius(connectedTop))
        val ltrRadii = resolveCornerRadiiPx(200f, 100f, connectedTop, density = 2f, rtl = false)
        assertEquals(listOf(44f, 44f, 44f, 44f, 12f, 12f, 12f, 12f), ltrRadii.toList())
        val asymmetric = dev.perigee.api.SharedProps(radiusTopStart = 20.0, radiusBottomEnd = 8.0)
        val rtlRadii = resolveCornerRadiiPx(200f, 100f, asymmetric, density = 1f, rtl = true)
        assertEquals(listOf(0f, 0f, 20f, 20f, 0f, 0f, 8f, 8f), rtlRadii.toList())
        val tabMeta = resolveAccessibilityMetadata(connectedTop)
        assertEquals("android.app.ActionBar\$Tab", tabMeta.className)
        val tablistMeta = resolveAccessibilityMetadata(dev.perigee.api.SharedProps(role = dev.perigee.api.RoleOverride.Tablist))
        assertEquals("android.widget.TabWidget", tablistMeta.className)

        assertEquals(setOf(0, 2, 5), parseStickyIndices("0|2, 5"))
        assertEquals(emptySet<Int>(), parseStickyIndices("  "))
        assertEquals(1, computeSnappedPage(scrollPosPx = 310, pageStridePx = 400, velocityPxPerSec = 0f, minFlingVelocity = 200, currentPage = 0, pageCount = 3))
        assertEquals(2, computeSnappedPage(scrollPosPx = 420, pageStridePx = 400, velocityPxPerSec = 500f, minFlingVelocity = 200, currentPage = 1, pageCount = 3))
        assertEquals(0, computeSnappedPage(scrollPosPx = 380, pageStridePx = 400, velocityPxPerSec = -500f, minFlingVelocity = 200, currentPage = 1, pageCount = 3))

        // Text.tabular_nums flows into TextRecipe, ResolvedTextStyle, and shared measure/draw cache key.
        val tnumProps = dev.perigee.builtins.generated.TextProps(
            text = dev.perigee.api.RichText(listOf(TextSpan("34/39"))),
            size = 14.0,
            tabularNums = true,
        )
        val tnumRecipe = tnumProps.toTextRecipe()
        assertTrue(tnumRecipe.tabularNums)
        assertEquals("tnum", resolveTextStyle(tnumRecipe, ViewTextStyles.Default).fontFeatureSettings)
        assertEquals(null, resolveTextStyle(tnumRecipe.copy(tabularNums = false), ViewTextStyles.Default).fontFeatureSettings)
        val tnumPort = ViewTextPort.headless()
        val tnumEnv = tnumPort.environment(ViewTextStyles.Default, density = 2f, fontScale = 1f)
        val tnumSpans = listOf(TextSpan("34/39"))
        val measuredTnum = tnumPort.measure(
            TextRequest(tnumSpans, tnumRecipe, true, null, 2.0, 1.0, tnumEnv.fontRevision, tnumEnv.metrics.generation, "en", false, TextWidth.Max),
        )
        val callsAfterMeasure = tnumPort.measureCalls
        val drawReused = tnumPort.resolveForDraw(
            environment = tnumEnv,
            spans = tnumSpans,
            recipe = tnumRecipe,
            ellipsis = true,
            maxLines = null,
            rtl = false,
            widthPx = measuredTnum.width,
        )
        assertEquals(callsAfterMeasure, tnumPort.measureCalls, "tabular_nums draw must reuse exact measured cache entry")
        assertEquals(measuredTnum.width, drawReused.metrics.width)

        // Text.emphasized flows into TextRecipe, bumps weight in resolveTextStyle (matching draw),
        // and reuses the exact engine-measured layout cache entry without re-measuring.
        val emphProps = dev.perigee.builtins.generated.TextProps(
            text = dev.perigee.api.RichText(listOf(TextSpan("Emphasized Title"))),
            size = 16.0,
            emphasized = true,
        )
        val emphRecipe = emphProps.toTextRecipe()
        assertTrue(emphRecipe.emphasized)
        val plainStyle = resolveTextStyle(emphRecipe.copy(emphasized = false), ViewTextStyles.Default)
        val emphStyle = resolveTextStyle(emphRecipe, ViewTextStyles.Default)
        assertEquals((plainStyle.fontWeight + 150).coerceIn(500, 800), emphStyle.fontWeight)
        // Explicit weight takes precedence over emphasized.
        assertEquals(700, resolveTextStyle(emphRecipe.copy(weight = 700), ViewTextStyles.Default).fontWeight)
        val measuredEmph = tnumPort.measure(
            TextRequest(listOf(TextSpan("Emphasized Title")), emphRecipe, true, null, 2.0, 1.0, tnumEnv.fontRevision, tnumEnv.metrics.generation, "en", false, TextWidth.Max),
        )
        val emphCallsAfterMeasure = tnumPort.measureCalls
        val emphReused = tnumPort.resolveForDraw(
            environment = tnumEnv,
            spans = listOf(TextSpan("Emphasized Title")),
            recipe = emphRecipe,
            ellipsis = true,
            maxLines = null,
            rtl = false,
            widthPx = measuredEmph.width,
        )
        assertEquals(emphCallsAfterMeasure, tnumPort.measureCalls, "emphasized draw must reuse exact measured cache entry")
        assertEquals(measuredEmph.width, emphReused.metrics.width)

        // PerigeeImageSources.submitOffThread executes decoding off the calling thread.
        val callerThread = Thread.currentThread()
        val decodeLatch = java.util.concurrent.CountDownLatch(1)
        var workerThreadName = ""
        PerigeeImageSources.submitOffThread(
            work = {
                workerThreadName = Thread.currentThread().name
                Thread.currentThread() !== callerThread
            },
            onResult = { ranOffCaller ->
                assertTrue(ranOffCaller, "image decode must run off the caller/UI thread")
                decodeLatch.countDown()
            },
        )
        assertTrue(decodeLatch.await(2, java.util.concurrent.TimeUnit.SECONDS), "off-thread image decode timed out")
        assertTrue(workerThreadName.startsWith("perigee-image-decode-"), "unexpected worker thread $workerThreadName")

        // Reactive Tabs.bar_visible (default true) gates tab bar hit-testing, clipping, and codec prop 5.
        assertTrue(dev.perigee.builtins.generated.TabsCodec.initial.barVisible)
        val hiddenTabs = dev.perigee.builtins.generated.TabsCodec.set(
            dev.perigee.builtins.generated.TabsCodec.initial,
            5,
            PropValue.Bool(false),
        )
        assertFalse(hiddenTabs.barVisible)
        assertTrue(tabsBarInteractive(barVisible = true, tabCount = 2))
        assertFalse(tabsBarInteractive(barVisible = false, tabCount = 2))
        assertFalse(tabsBarInteractive(barVisible = true, tabCount = 0))
        assertEquals(1600f, tabsContentClipBottomPx(1600, 112f, tabsBarInteractive(barVisible = false, tabCount = 2)))

        // AndroidDocumentPicker MIME filter normalization for ACTION_OPEN_DOCUMENT.
        val (emptyPrimary, emptyExtras) = AndroidDocumentPicker.resolveMimeFilter(emptyList())
        assertEquals("*/*", emptyPrimary)
        assertEquals(null, emptyExtras)
        val xlsxMime = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        val (singlePrimary, singleExtras) = AndroidDocumentPicker.resolveMimeFilter(listOf(" $xlsxMime "))
        assertEquals(xlsxMime, singlePrimary)
        assertEquals(null, singleExtras)
        val (multiPrimary, multiExtras) = AndroidDocumentPicker.resolveMimeFilter(listOf(xlsxMime, "text/csv"))
        assertEquals("*/*", multiPrimary)
        assertEquals(listOf(xlsxMime, "text/csv"), multiExtras?.toList())

        // Reactive display_scale (0xA002): spToPx preserves OS fontScale, ViewTextPort caches by density,
        // and ViewNodeStore propagates root displayScale into effectiveDensity across the tree.
        val scaledShared = dev.perigee.api.SharedProps().set(0xA002, PropValue.Number(1.1))
        assertEquals(1.1, scaledShared.displayScale, 1e-6)
        assertEquals(1.0, scaledShared.reset(0xA002).displayScale, 1e-6)
        // 16sp * (3.0 * 1.1) * 1.25 OS fontScale = 17.6sp * 3.0 * 1.25 = 66.0px.
        assertEquals(66.0f, spToPx(16f, density = 3.3f, fontScale = 1.25f, displayMetrics = null), 1e-4f)

        val scalePort = ViewTextPort.headless()
        val baseTextEnv = scalePort.environment(ViewTextStyles.Default, density = 3.0f, fontScale = 1.25f)
        val scaleSpans = listOf(TextSpan("ABC"))
        val scaleRecipe = dev.perigee.builtins.generated.TextProps(
            text = dev.perigee.api.RichText(scaleSpans),
            size = 16.0,
        ).toTextRecipe()
        val mBase = scalePort.measure(
            TextRequest(scaleSpans, scaleRecipe, true, null, 3.0, 1.25, baseTextEnv.fontRevision, baseTextEnv.metrics.generation, "en", false, TextWidth.Max),
        )
        val mZoom = scalePort.measure(
            TextRequest(scaleSpans, scaleRecipe, true, null, 3.3, 1.25, baseTextEnv.fontRevision, baseTextEnv.metrics.generation, "en", false, TextWidth.Max),
        )
        assertTrue(mZoom.width > mBase.width, "110% zoomed density must measure wider than 100%")
        val callsBeforeZoomDraw = scalePort.measureCalls
        val zoomDraw = scalePort.resolveForDraw(
            environment = baseTextEnv.withDensity(3.3f),
            spans = scaleSpans,
            recipe = scaleRecipe,
            ellipsis = true,
            maxLines = null,
            rtl = false,
            widthPx = mZoom.width,
        )
        assertEquals(callsBeforeZoomDraw, scalePort.measureCalls, "zoomed draw must reuse measured cache entry")
        assertEquals(mZoom.width, zoomDraw.metrics.width)

        // Material3TabsView edge-to-edge bottom clip, configurable bar_bottom_margin, and safe hit bounds.
        assertEquals(10.0, dev.perigee.builtins.generated.TabsCodec.initial.barBottomMargin, 1e-6)
        val customMarginTabs = dev.perigee.builtins.generated.TabsCodec.set(
            dev.perigee.builtins.generated.TabsCodec.initial,
            6,
            PropValue.Number(18.0),
        )
        assertEquals(18.0, customMarginTabs.barBottomMargin, 1e-6)
        // Edge-to-edge child content draws all the way behind bottom gesture inset; non-edge-to-edge clips above it.
        assertEquals(2400f, material3TabsContentClipBottomPx(viewHeightPx = 2400, safeBottomPx = 72f, edgeToEdge = true), 1e-3f)
        assertEquals(2328f, material3TabsContentClipBottomPx(viewHeightPx = 2400, safeBottomPx = 72f, edgeToEdge = false), 1e-3f)
        // Floating pill stays safely above safeBottomPx + barBottomMargin * density.
        val pillDefault = computeFloatingPillBounds(viewWidthPx = 1080f, viewHeightPx = 2400f, tabCount = 2, density = 3f, bottomSafeAreaPx = 72f)
        assertEquals(2400f - 72f - 30f, pillDefault.bottom, 1e-3f)
        val pillCustom = computeFloatingPillBounds(viewWidthPx = 1080f, viewHeightPx = 2400f, tabCount = 2, density = 3f, bottomSafeAreaPx = 72f, bottomMarginDp = 18f)
        assertEquals(2400f - 72f - 54f, pillCustom.bottom, 1e-3f)
        assertEquals(pillCustom.bottom - 186f, pillCustom.top, 1e-3f)
        // Hit target covers floating pill cleanly while allowing touches below the pill (gesture area / edge content) through.
        assertTrue(isPointInFloatingPill(540f, pillCustom.centerY, pillCustom, density = 3f))
        assertFalse(isPointInFloatingPill(540f, pillCustom.top - 24f, pillCustom, density = 3f))
        assertFalse(isPointInFloatingPill(540f, 2390f, pillCustom, density = 3f))
    }
    @Test
    fun image_sources_resolve_stored_file_ids_without_paths() {
        assertEquals("f_01", ImageProps(file = "f_01").file)
        assertEquals("", ImageProps(file = "f_01").source)
        val stored = java.io.File.createTempFile("perigee-image", ".png").apply { writeBytes(byteArrayOf(1, 2, 3)) }
        val empty = java.io.File.createTempFile("perigee-image", ".png")
        val asked = ArrayList<String>()
        try {
            assertNull(PerigeeImageSources.resolve("f_01"), "nothing resolves before the host registers")
            PerigeeImageSources.registerResolver { id ->
                asked += id
                when (id) {
                    "f_01" -> stored
                    "f_empty" -> empty
                    "f_dir" -> stored.parentFile
                    "f_throws" -> error("store closed")
                    else -> null
                }
            }
            assertEquals(stored, PerigeeImageSources.resolve("f_01"))
            for (id in listOf("f_empty", "f_dir", "f_throws", "f_missing")) assertNull(PerigeeImageSources.resolve(id), id)
            // Anything that could be a path never reaches the host.
            asked.clear()
            for (id in listOf("", "../f_01", "/data/f_01", "a.png", "a b", "f%2e", "\u00e9", "x".repeat(97))) {
                assertNull(PerigeeImageSources.resolve(id), id)
            }
            assertTrue(asked.isEmpty(), "asked for $asked")
            PerigeeImageSources.clearResolver()
            assertNull(PerigeeImageSources.resolve("f_01"))
        } finally {
            PerigeeImageSources.clearResolver()
            stored.delete()
            empty.delete()
        }

        // `file` wins over `source`. A `perigee-file://` source names the same store.
        assertEquals("f_01", PerigeeImageSources.storedId("hero", "f_01"))
        assertEquals("f_02", PerigeeImageSources.storedId("perigee-file://f_02", null))
        assertEquals("f_02", PerigeeImageSources.storedId(" Perigee-File://f_02", " "))
        assertNull(PerigeeImageSources.storedId("hero", null))
        assertNull(PerigeeImageSources.storedId("file:///data/a.png", null))

        // Decoding is bounded: a photo is sampled down and an implausible size is refused.
        assertEquals(1, PerigeeImageSources.sampleSize(2048, 1024))
        assertEquals(2, PerigeeImageSources.sampleSize(4032, 3024))
        assertEquals(3, PerigeeImageSources.sampleSize(100, 4097))
        assertNull(PerigeeImageSources.sampleSize(0, 10))
        assertNull(PerigeeImageSources.sampleSize(65_000, 65_000))
    }

    @Test
    fun builtin_icons_are_lucide_paths_that_parse_completely() {
        val vectors = Json.vectors("icons.json")
        assertEquals(vectors.map { it["name"] as String }.toSet(), LucideIcons.paths.keys)
        fun check(name: String, data: String): FloatArray {
            val parsed = parseSvgPath(data)
            assertTrue(parsed.complete, "$name stops early: $data")
            assertEquals(0, parsed.degenerateArcs, "$name has an arc that draws nothing: $data")
            val bounds = svgCommandsBounds(parsed.commands)
            assertTrue(bounds.all { it in 0f..24f }, "$name leaves the 24x24 box: ${bounds.toList()}")
            return bounds
        }
        for (icon in vectors) {
            val name = icon["name"] as String
            val paths = (icon["paths"] as List<*>).map { it as String }
            assertEquals(paths, LucideIcons.paths.getValue(name), name)
            assertTrue(ViewVectorIcons.isKnown(name), name)
            val bounds = paths.map { check(name, it) }
            val width = bounds.maxOf { it[2] } - bounds.minOf { it[0] }
            val height = bounds.maxOf { it[3] } - bounds.minOf { it[1] }
            // A chevron is the narrowest glyph and a minus the flattest. None is inset any further.
            assertTrue(maxOf(width, height) >= 6f, "$name is empty or shrunk: $width x $height")

            val fills = (icon["fills"] as List<*>).map { fill -> (fill as Map<*, *>)["paths"] as List<*> }
            val drawn = LucideIcons.fills[name].orEmpty()
            assertEquals(fills, drawn.map { it.paths.toList() }, name)
            assertEquals(fills.isNotEmpty(), ViewVectorIcons.hasFilledVariant(name), name)
            drawn.forEach { fill -> fill.paths.forEach { check(name, it) } }
        }
        // Names with their own Lucide glyph are never aliased to another icon.
        for (name in LucideIcons.paths.keys) assertEquals(name, ViewVectorIcons.canonicalName(name))
        // An arc back to its own start draws nothing.
        assertEquals(1, parseSvgPath("M4 4a2 2 0 0 1 0 0").degenerateArcs)
        assertFalse(parseSvgPath("M4 4L").complete)
        assertFalse(parseSvgPath("M4 4H8Z5").complete, "a number after Z ends the path")
    }

    @Test
    fun material3_expressive_shapes_follow_the_official_polygons() {
        val shapes = Material3ExpressiveShapes
        fun lobes(outline: Material3ExpressiveShapes.Outline): Int {
            val n = Material3ExpressiveShapes.SAMPLE_COUNT
            val r = FloatArray(n) {
                kotlin.math.hypot(outline.points[it * 2] - outline.centerX, outline.points[it * 2 + 1] - outline.centerY)
            }
            val spread = r.max() - r.min()
            var count = 0
            for (i in 0 until n) {
                val prev = r[(i - 1 + n) % n]
                val next = r[(i + 1) % n]
                if (r[i] > prev && r[i] >= next && r[i] > r.min() + spread * 0.5f) count++
            }
            return count
        }
        // Outline bounds and rotation diameter of `MaterialShapes` after `RoundedPolygon.normalized()`,
        // measured from graphics-shapes 1.1.0 and material3 1.5.0-alpha22.
        val official = listOf(
            shapes.Circle to floatArrayOf(0.0081f, 0.0040f, 1.0000f, 0.9960f),
            shapes.SoftBurst to floatArrayOf(0.0296f, 0.0082f, 0.9704f, 0.9918f),
            shapes.Cookie12Sided to floatArrayOf(0.0103f, 0.0052f, 0.9897f, 0.9845f),
            shapes.Cookie9Sided to floatArrayOf(0.0183f, 0.0142f, 0.9817f, 0.9676f),
            shapes.Cookie7Sided to floatArrayOf(0.0267f, 0.0218f, 0.9733f, 0.9542f),
            shapes.Cookie6Sided to floatArrayOf(0.0540f, 0.0227f, 0.9460f, 0.9773f),
            shapes.Cookie4Sided to floatArrayOf(0.0622f, 0.0621f, 0.9381f, 0.9379f),
            shapes.Pentagon to floatArrayOf(0.0141f, 0.0428f, 0.9859f, 0.9572f),
            shapes.Pill to floatArrayOf(0f, 0f, 1f, 1f),
            shapes.Sunny to floatArrayOf(0.0093f, 0.0062f, 0.9969f, 0.9938f),
            shapes.Oval to floatArrayOf(0.0151f, 0.0151f, 0.9849f, 0.9849f),
            shapes.Clover4Leaf to floatArrayOf(0.0281f, 0.0281f, 0.9719f, 0.9719f),
            shapes.Clover8Leaf to floatArrayOf(0.0366f, 0.0366f, 0.9634f, 0.9634f),
            shapes.Diamond to floatArrayOf(0.0848f, 0.0074f, 0.9152f, 1f),
            shapes.Gem to floatArrayOf(0.0153f, 0.0001f, 0.9849f, 1f),
            shapes.Flower to floatArrayOf(0f, 0f, 1f, 1f),
            shapes.Burst to floatArrayOf(0.0010f, 0.0005f, 0.9990f, 0.9985f),
            shapes.Heart to floatArrayOf(0.0169f, 0.0813f, 0.9831f, 0.9451f),
        )
        official.forEachIndexed { index, (outline, bounds) ->
            val xs = outline.points.filterIndexed { i, _ -> i % 2 == 0 }
            val ys = outline.points.filterIndexed { i, _ -> i % 2 == 1 }
            val drawn = listOf(xs.min(), ys.min(), xs.max(), ys.max())
            drawn.forEachIndexed { edge, value -> assertEquals(bounds[edge], value, 0.002f, "shape $index edge $edge of $drawn") }
        }
        val cookie9Xs = shapes.Cookie9Sided.points.filterIndexed { i, _ -> i % 2 == 0 }
        val cookie9Ys = shapes.Cookie9Sided.points.filterIndexed { i, _ -> i % 2 == 1 }
        val cookie9Span = maxOf(cookie9Xs.max() - cookie9Xs.min(), cookie9Ys.max() - cookie9Ys.min())
        assertTrue(cookie9Span in 0.955f..0.980f, "Cookie9Sided curve should sit ~2.5-4% inside control-point box, got $cookie9Span")
        assertEquals(9, lobes(shapes.Cookie9Sided))
        assertEquals(7, lobes(shapes.Cookie7Sided))
        assertEquals(8, lobes(shapes.Sunny))
        assertEquals(10, lobes(shapes.SoftBurst))
        assertEquals(4, lobes(shapes.Cookie4Sided))
        assertEquals(4, lobes(shapes.Clover4Leaf))
        // The pill runs along the diagonal: two far ends.
        assertEquals(2, lobes(shapes.Pill))
        // Rotation-safe scale and an overshooting morph spring that ends at rest.
        assertEquals(1f / 1.1553f, shapes.IndeterminateScale, 0.002f)
        val samples = (0..100).map { shapes.MorphInterpolator.getInterpolation(it / 100f) }
        assertTrue(samples.max() > 1f, "the morph spring overshoots")
        assertEquals(1f, samples.last(), 0.01f)
    }

    @Test
    fun material3_buttons_publish_sized_frames_and_toggle_colors() {
        val metrics = Material3ButtonBinding.metrics
        val filled = metrics.getValue("button.filled")
        assertEquals(48f, filled.minHeight)
        assertEquals(null, filled.label)
        val large = metrics.getValue("button.filled.large")
        assertEquals(96f, large.minHeight)
        assertEquals(48f, large.inset.start)
        assertEquals(32f, large.inset.top)
        assertEquals(24f, large.label?.sizeSp)
        assertEquals(136f, metrics.getValue("button.tonal.xlarge").minHeight)
        assertEquals(56f, metrics.getValue("button.outlined.medium").minHeight)
        assertEquals(12f, metrics.getValue("button.plain.xsmall").inset.start)
        assertFalse("button.filled.small" in metrics, "the default size keeps the variant frame")

        val recipe = TextRecipe(TypeRole.Label, control = "button.filled.xlarge")
        val styled = resolveTextStyle(recipe, Material3ViewPlugin.TEXT_STYLES, metrics)
        assertEquals(32f, styled.fontSizeSp)
        assertEquals(40f, styled.lineHeightSp)
        assertEquals(400, styled.fontWeight)
        assertEquals(14f, resolveTextStyle(TextRecipe(TypeRole.Label, control = "button.filled"), Material3ViewPlugin.TEXT_STYLES, metrics).fontSizeSp)

        val theme = ViewTheme.root { ViewPalette.Material3Light }
        val tokens = Material3ColorTokens.resolve(theme)
        val toggle = ButtonProps(label = "Bold", toggle = true)
        assertEquals(tokens.surfaceContainer, resolveMaterial3ButtonColors(toggle, theme).fill)
        assertEquals(tokens.primary, resolveMaterial3ButtonColors(toggle.copy(checked = true), theme).fill)
        assertEquals(
            tokens.secondary,
            resolveMaterial3ButtonColors(toggle.copy(checked = true, variant = ButtonVariant.Tonal), theme).fill,
        )
        val outlined = resolveMaterial3ButtonColors(toggle.copy(checked = true, variant = ButtonVariant.Outlined), theme)
        assertEquals(tokens.inverseSurface, outlined.fill)
        assertEquals(tokens.inverseOnSurface, outlined.ink)
        // A plain (non-toggle) filled button keeps the primary container.
        assertEquals(tokens.primary, resolveMaterial3ButtonColors(ButtonProps(label = "Go"), theme).fill)
    }

    @Test
    fun material3_navigation_uses_docked_and_wide_rail_tokens() {
        val docked = computeDockedBarBounds(viewWidthPx = 800f, viewHeightPx = 1600f, density = 2f, navOverlapPx = 48f)
        assertEquals(128f, docked.height, 0.01f)
        assertEquals(1600f - 48f, docked.bottom, 0.01f)
        assertEquals(800f, docked.width, 0.01f)
        val flush = computeDockedBarBounds(viewWidthPx = 800f, viewHeightPx = 1600f, density = 2f, navOverlapPx = 0f)
        assertEquals(1600f, flush.bottom, 0.01f)
        assertEquals(64f, Material3TabsBinding.metrics.getValue("tabs.bar.docked").inset.bottom)
        assertEquals(0f, Material3TabsBinding.metrics.getValue("tabs.bar").inset.bottom)
        assertEquals(96f, M3_NAV_RAIL_COLLAPSED_METRICS.inset.start)
    }

    @Test
    fun material3_tokens_and_switch_honor_dark_theme_overrides_under_light_host() {
        fun literal(argb: Int) = ColorValue.Literal(argb, argb, argb, argb)

        val lightRoot = ViewTheme.root { ViewPalette.Light }
        val darkBg = 0xFF121414.toInt()
        val darkInk = 0xFFE3E2E2.toInt()
        val darkSec = 0xFF2E3D4B.toInt()
        val darkOverridden = lightRoot.nested(
            listOf(
                mapOf(
                    ColorRole.Surface to ColorPair(fill = literal(darkBg), ink = literal(darkInk)),
                    ColorRole.Secondary to ColorPair(fill = literal(darkSec), ink = literal(darkInk)),
                ),
            ),
        )

        assertFalse(lightRoot.isEffectiveDark())
        assertTrue(darkOverridden.isEffectiveDark())

        val tokens = Material3ColorTokens.resolve(darkOverridden)
        assertEquals(darkBg, tokens.surface)
        assertEquals(darkInk, tokens.onSurface)
        assertEquals(darkSec, tokens.secondaryContainer, "Slider/tonal inactive track must honor Secondary override")
        assertEquals(darkInk, tokens.onSecondaryContainer)
        assertTrue(
            argbLuminance(tokens.surfaceContainerHighest) < 0.35,
            "surfaceContainerHighest must be dark when Surface override is dark, got ${Integer.toHexString(tokens.surfaceContainerHighest)}",
        )
        assertTrue(
            tokens.surfaceContainerHighest != ViewPalette.Light.tonal,
            "must not leak light host tonal into dark overridden theme",
        )

        val uncheckedSwitch = resolveMaterial3SwitchColors(checked = false, theme = darkOverridden)
        assertEquals(tokens.surfaceContainerHighest, uncheckedSwitch.track)
        assertEquals(tokens.outline, uncheckedSwitch.border)
        assertEquals(tokens.outline, uncheckedSwitch.thumb)
        assertTrue(uncheckedSwitch.track != ViewPalette.Light.tonal)

        val checkedSwitch = resolveMaterial3SwitchColors(checked = true, theme = darkOverridden)
        assertEquals(tokens.primary, checkedSwitch.track)
        assertEquals(tokens.onPrimary, checkedSwitch.thumb)
        assertNull(checkedSwitch.border)

        val tonalButton = resolveMaterial3ButtonColors(ButtonProps(variant = ButtonVariant.Tonal), darkOverridden)
        assertEquals(darkSec, tonalButton.fill)
        assertEquals(darkInk, tonalButton.ink)

        // Surface-only dark override (without explicit Secondary) derives a dark secondaryContainer
        // instead of falling back to light-mode ViewPalette.Light.tonal.
        val surfaceOnlyDark = lightRoot.nested(
            listOf(mapOf(ColorRole.Surface to ColorPair(fill = literal(darkBg), ink = literal(darkInk)))),
        )
        val surfaceOnlyTokens = Material3ColorTokens.resolve(surfaceOnlyDark)
        assertTrue(surfaceOnlyTokens.secondaryContainer != ViewPalette.Light.tonal)
        assertTrue(argbLuminance(surfaceOnlyTokens.secondaryContainer) < 0.35)
        assertTrue(surfaceOnlyTokens.primaryContainer != ViewPalette.Light.tonal)
        assertTrue(surfaceOnlyTokens.outline != ViewPalette.Light.outline)

        // Explicit SurfaceHigh / SurfaceHighest / Outline / Tertiary overrides are honored even when
        // surface & accent match Material3Light defaults.
        val m3LightRoot = ViewTheme.root { ViewPalette.Material3Light }
        val customHigh = 0xFF334455.toInt()
        val customHighest = 0xFF445566.toInt()
        val customOutline = 0xFF667788.toInt()
        val customOutlineVar = 0xFF778899.toInt()
        val customTertiary = 0xFF885566.toInt()
        val customTertiaryInk = 0xFFFFFFFF.toInt()
        val roleOverrides = m3LightRoot.nested(
            listOf(
                mapOf(
                    ColorRole.SurfaceHigh to ColorPair(fill = literal(customHigh), ink = literal(darkInk)),
                    ColorRole.SurfaceHighest to ColorPair(fill = literal(customHighest), ink = literal(darkInk)),
                    ColorRole.Outline to ColorPair(fill = literal(customOutline), ink = literal(customOutlineVar)),
                    ColorRole.Tertiary to ColorPair(fill = literal(customTertiary), ink = literal(customTertiaryInk)),
                ),
            ),
        )
        val roleTokens = Material3ColorTokens.resolve(roleOverrides)
        assertEquals(customHigh, roleTokens.surfaceContainerHigh)
        assertEquals(customHighest, roleTokens.surfaceContainerHighest)
        assertEquals(customOutline, roleTokens.outline)
        assertEquals(customOutlineVar, roleTokens.outlineVariant)
        // A readable text colour as the ink would draw rims and dividers stronger than the outline.
        val softLine = 0xFFC7C6C6.toInt()
        val textInk = 0xFF464747.toInt()
        assertEquals(softLine, quieterLine(outline = softLine, ink = textInk, surface = 0xFFFFFFFF.toInt()))
        assertEquals(textInk, quieterLine(outline = softLine, ink = textInk, surface = 0xFF121414.toInt()))
        assertEquals(customTertiary, roleTokens.tertiaryContainer)
        assertEquals(customTertiaryInk, roleTokens.onTertiaryContainer)

        // Reverse polarity: Light surface override on a Dark host palette resolves light containers.
        val darkRoot = ViewTheme.root { ViewPalette.Dark }
        val lightOnDark = darkRoot.nested(
            listOf(
                mapOf(
                    ColorRole.Surface to ColorPair(
                        fill = literal(0xFFFFFFFF.toInt()),
                        ink = literal(0xFF1C1B1F.toInt()),
                    ),
                ),
            ),
        )
        assertFalse(lightOnDark.isEffectiveDark())
        val lightOnDarkTokens = Material3ColorTokens.resolve(lightOnDark)
        assertTrue(argbLuminance(lightOnDarkTokens.surfaceContainerHighest) > 0.7)
        assertTrue(argbLuminance(lightOnDarkTokens.secondaryContainer) > 0.7)
        assertTrue(lightOnDarkTokens.secondaryContainer != ViewPalette.Dark.tonal)

        // AndroidSystemActions MIME collapsing for multi-file share intents.
        assertEquals("*/*", AndroidSystemActions.commonMimeType(emptyList()))
        assertEquals("application/pdf", AndroidSystemActions.commonMimeType(listOf("application/pdf", "application/pdf")))
        assertEquals("image/*", AndroidSystemActions.commonMimeType(listOf("image/png", "image/jpeg")))
        assertEquals("*/*", AndroidSystemActions.commonMimeType(listOf("application/pdf", "image/png")))
    }

    private val silentLink = object : ViewLink {
        override fun send(node: Long, generation: Int, payload: dev.perigee.api.EventPayload) {}
        override fun reportIsland(node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int) {}
    }

    private fun leaf(id: Long, binding: ViewComponentBinding<*>, props: Any, shared: SharedProps = SharedProps()) = ViewNode(
        id = id,
        binding = binding,
        props = props,
        shared = shared,
        place = ViewPlace(PxRect(12, 12, 200, 24), null),
        emitter = ViewEmitter(silentLink, id, Binding.None),
        theme = ViewTheme.root { ViewPalette.Light },
    )

    @Test
    fun inline_text_is_offered_only_when_shared_props_need_no_view() {
        val text = dev.perigee.builtins.generated.TextCodec.initial
        assertNotNull(inlineDrawingFor(leaf(10L, ViewTextBinding, text)))
        assertNull(inlineDrawingFor(leaf(11L, ViewTextBinding, text, SharedProps(role = RoleOverride.Heading))))
        assertNull(
            inlineDrawingFor(
                leaf(12L, ViewTextBinding, text, SharedProps(background = ColorValue.Role(ColorRole.Surface, ColorPart.Fill))),
            ),
        )
        assertNull(inlineDrawingFor(leaf(13L, ViewTextBinding, text, SharedProps(live = Live.Polite))))
        assertNull(inlineDrawingFor(leaf(14L, ViewTextBinding, text, SharedProps(opacity = 0.5))))
        assertNull(inlineDrawingFor(leaf(15L, ViewBoxBinding, ViewCodec.initial)), "View draws no inline content")
    }

    @Test
    fun inline_text_reports_the_same_accessibility_as_its_own_view() {
        val props = dev.perigee.builtins.generated.TextCodec.initial
        val metadata = textAccessibility(props, SharedProps(), density = 2f)
        assertEquals(props.text.plain.takeIf { it.isNotEmpty() }, metadata.contentDescription)
        assertFalse(metadata.isFocusable, "plain text is read in context, like a TextView")
        assertFalse(metadata.isHidden)
        assertFalse(needsOwnView(SharedProps()))
    }

    /** An outside control using the public hooks gets the same inline drawing and recycling. */
    private class InlinePadBinding(private val inline: Boolean, override val recycleLimit: Int) :
        ViewComponentBinding<PadProps> {
        override val codec = PadCodec
        override val id = "@test/inline-pad"
        override val design = "@test/design"
        override val behaviors = emptyList<String>()
        override val drawsInline: Boolean get() = inline
        val offered = ArrayList<ViewInlineDrawing?>()
        var accept = true

        override fun createView(context: Context): View = error("not created in JVM tests")
        override fun updateView(view: View, node: ViewNodeScope<PadProps>) = Unit

        override fun inlineDrawing(node: ViewNodeScope<PadProps>, previous: ViewInlineDrawing?): ViewInlineDrawing {
            offered += previous
            return previous ?: object : ViewInlineDrawing {
                override fun draw(canvas: android.graphics.Canvas, widthPx: Int, heightPx: Int) = Unit
                override fun describe(info: android.view.accessibility.AccessibilityNodeInfo) = Unit
            }
        }
    }

    @Test
    fun outside_controls_draw_inline_through_the_public_hook() {
        val binding = InlinePadBinding(inline = true, recycleLimit = 0)
        val node = leaf(20L, binding, PadProps())
        val first = assertNotNull(inlineDrawingFor(node))
        node.inline = first
        assertSame(first, inlineDrawingFor(node), "the drawing it holds is offered back for reuse")
        assertEquals(listOf(null, first), binding.offered)
        assertNull(inlineDrawingFor(leaf(21L, binding, PadProps(), SharedProps(label = "Pad"))))
        assertNull(inlineDrawingFor(leaf(22L, InlinePadBinding(inline = false, recycleLimit = 0), PadProps())))
    }

    @Test
    fun recycle_pools_are_per_control_bounded_and_ask_the_control_first() {
        val pools = ViewRecyclePools<String>()
        val outside = InlinePadBinding(inline = false, recycleLimit = 2)
        val off = InlinePadBinding(inline = false, recycleLimit = 0)
        val cleared = ArrayList<String>()
        val recycle = { view: String -> cleared += view; view != "broken" }
        assertTrue(pools.offer(outside, "a", recycle))
        assertFalse(pools.offer(outside, "broken", recycle), "the control may refuse a view")
        assertTrue(pools.offer(outside, "b", recycle))
        assertFalse(pools.offer(outside, "c", recycle), "pool is full at the control's limit")
        assertFalse(pools.offer(off, "d", recycle), "a limit of 0 keeps nothing")
        assertEquals(listOf("a", "broken", "b"), cleared)
        assertEquals(2, pools.size(outside))
        assertEquals("b", pools.take(outside))
        assertNull(pools.take(off))
        pools.clear()
        assertNull(pools.take(outside))
        assertEquals(64, ViewTextBinding.recycleLimit)
        assertEquals(32, ViewBoxBinding.recycleLimit)
    }

    @Test
    fun text_port_close_clears_cache_and_still_shapes_without_workers() {
        val port = ViewTextPort.headless()
        val env = port.environment(density = 2f, fontScale = 1f)
        val recipe = dev.perigee.builtins.generated.TextCodec.initial.toTextRecipe()
        val batch = List(12) { i ->
            TextRequest(
                spans = listOf(TextSpan("Card title $i")),
                recipe = recipe,
                ellipsis = false,
                maxLines = null,
                density = if (i % 2 == 0) 2.0 else 3.0,
                fontScale = 1.0,
                fontRevision = env.fontRevision,
                generation = env.metrics.generation,
                locale = "en",
                rtl = false,
                width = TextWidth.Definite(300),
            )
        }
        val first = port.measureBatchRequests(batch)
        assertEquals(12, first.size)
        assertTrue(first[1].height > first[0].height, "batch requests honor per-request density")
        assertTrue(port.layoutCache.definiteSize > 0)

        port.close()
        assertEquals(0, port.layoutCache.definiteSize, "close releases cached layouts")
        val afterClose = port.measureBatchRequests(batch)
        assertEquals(
            first.map { listOf(it.width, it.height, it.lines, it.overflow, it.baselines.toList(), it.lineEnds.toList()) },
            afterClose.map { listOf(it.width, it.height, it.lines, it.overflow, it.baselines.toList(), it.lineEnds.toList()) },
            "closed port falls back cleanly without spawning workers",
        )
    }

    @Test
    fun recycled_views_never_assign_null_layout_params() {
        val lp = PerigeeCanvasGroup.LayoutParams(PxRect(12, 24, 180, 48), needsNativeMeasure = false)
        resetRecycledLayoutParams(lp)
        assertEquals(PxRect.Zero, lp.rect)
        assertEquals(0, lp.width)
        assertEquals(0, lp.height)
        resetRecycledLayoutParams(null)

        // Guard against Android's View.setLayoutParams(null) NPE across the entire perigee-view source tree.
        val srcDir = java.io.File("src").takeIf { it.isDirectory }
            ?: java.io.File("android/perigee-view/src")
        val offenders = srcDir.walkTopDown()
            .filter { it.isFile && it.extension == "kt" }
            .flatMap { file ->
                file.readLines().mapIndexedNotNull { idx, line ->
                    val trimmed = line.trimStart()
                    if (trimmed.startsWith("//") || trimmed.startsWith("/*") || trimmed.startsWith("*")) {
                        return@mapIndexedNotNull null
                    }
                    val code = line.substringBefore("//")
                    if (Regex("""\blayoutParams\s*=\s*null\b|setLayoutParams\s*\(\s*null\s*\)""").containsMatchIn(code)) {
                        "${file.name}:${idx + 1}: ${line.trim()}"
                    } else {
                        null
                    }
                }.asSequence()
            }
            .toList()
        assertTrue(offenders.isEmpty(), "Android View.setLayoutParams(null) throws NPE: $offenders")
    }

    @Test
    fun phase1_ui_fixes_display_scale_per_corner_clip_inline_needs_view_radio_and_file_provider() {
        // 1c. RoleOverride.Radio resolves to Android RadioButton accessibility metadata.
        val radioMeta = resolveAccessibilityMetadata(
            SharedProps(role = RoleOverride.Radio, checked = Checked.On),
        )
        assertEquals("android.widget.RadioButton", radioMeta.className)
        assertTrue(radioMeta.isFocusable)

        // 2. Per-corner radius disables uniform ViewOutlineProvider clipping so canvas.clipPath runs.
        assertTrue(canUseHardwareOutlineClip(SharedProps(clip = true, radius = 12.0)))
        assertTrue(canUseHardwareOutlineClip(SharedProps(clip = true, shape = dev.perigee.api.ShapeKind.Pill)))
        assertFalse(canUseHardwareOutlineClip(SharedProps(clip = true, radiusTopStart = 22.0, radiusBottomEnd = 6.0)))
        assertFalse(canUseHardwareOutlineClip(SharedProps(clip = true, shape = dev.perigee.api.ShapeKind.Cookie9)))

        // 2. needsOwnView catches shape, radius, and per-corner radii on inline-capable nodes.
        assertTrue(needsOwnView(SharedProps(shape = dev.perigee.api.ShapeKind.Pill)))
        assertTrue(needsOwnView(SharedProps(radius = 8.0)))
        assertTrue(needsOwnView(SharedProps(radiusTopStart = 12.0)))
        assertFalse(needsOwnView(SharedProps()))

        // 2. displayScale is preserved on placeOnly, packedPlaces, and shiftOps incremental commits.
        val registry = ViewPlatformRegistry(listOf(ViewBuiltinsPlugin()))
        val selected = registry.select(
            listOf(
                ComponentChoice("@perigee/text", ViewBuiltinsPlugin.TEXT),
                ComponentChoice("@perigee/view", ViewBuiltinsPlugin.VIEW),
            ),
        )
        val store = ViewNodeStore(selected)
        val target = Target(1, 1, 1L)
        val surroundings = testSurroundings(width = 1080, height = 1920, density = 2.0f)
        val snap = store.stage(
            ToRenderer.Snapshot(
                target = target,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(
                        id = 1L,
                        kind = 2, // @perigee/view
                        parent = null,
                        props = mapOf(0xA002 to PropValue.Number(1.25)),
                        binding = Binding.None,
                        rect = PxRect(0, 0, 1080, 1920),
                        content = null,
                    ),
                    NodeRecord(
                        id = 2L,
                        kind = 1, // @perigee/text
                        parent = 1L,
                        props = mapOf(1 to PropValue.Str("Scaled")),
                        binding = Binding.None,
                        rect = PxRect(0, 0, 200, 40),
                        content = null,
                    ),
                ),
            ),
        )
        store.commit(snap, 1L, 1L, surroundings, silentLink)
        val childNode = { store.roots.single().children.single() }
        assertEquals(2.5f, childNode().density, 0.001f)
        assertEquals(2.5f, childNode().textEnvironment!!.density, 0.001f)

        // Incremental Op.Place (placeOnly) must keep effectiveDensity = 2.5f.
        val placed = store.stage(
            ToRenderer.Batch(
                target = target,
                base = 1L,
                revision = 2L,
                environment = 1L,
                ops = listOf(Op.Place(2L, PxRect(0, 20, 200, 40), null, null)),
            ),
        )
        store.commit(placed, 2L, 1L, surroundings, silentLink)
        assertEquals(2.5f, childNode().density, 0.001f)
        assertEquals(2.5f, childNode().textEnvironment!!.density, 0.001f)

        // Incremental Op.ShiftChildren must keep effectiveDensity = 2.5f.
        val shifted = store.stage(
            ToRenderer.Batch(
                target = target,
                base = 2L,
                revision = 3L,
                environment = 1L,
                ops = listOf(Op.ShiftChildren(1L, 0, 1, 0, 16)),
            ),
        )
        store.commit(shifted, 3L, 1L, surroundings, silentLink)
        assertEquals(2.5f, childNode().density, 0.001f)
        assertEquals(2.5f, childNode().textEnvironment!!.density, 0.001f)

        // SVG elliptical arcs (W3C F.6.5/F.6.6) render full circles (~20x20 bounds), not flat chords.
        val ringCmds = parseSvgPathCommands("M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12Z")
        val ringBounds = svgCommandsBounds(ringCmds)
        assertEquals(2f, ringBounds[0], 0.25f)
        assertEquals(2f, ringBounds[1], 0.25f)
        assertEquals(22f, ringBounds[2], 0.25f)
        assertEquals(22f, ringBounds[3], 0.25f)
        assertEquals(20f, ringBounds[2] - ringBounds[0], 0.25f)
        assertEquals(20f, ringBounds[3] - ringBounds[1], 0.25f)
        // Compact unspaced arc flags (e.g. Lucide `a2 2 0 012 2`) parse cleanly too.
        val compactArc = parseSvgPathCommands("M10 10a2 2 0 012 2")
        assertTrue(compactArc.any { it is SvgPathCommand.CubicTo })

        // Theme override `accent_container` controls Material3 primaryContainer/onPrimaryContainer
        // even when `accent` is also overridden.
        val lit = { argb: Int -> ColorValue.Literal(argb, argb, argb, argb) }
        val rootLight = ViewTheme(parent = null, overrides = emptyMap(), host = { ViewPalette.Light })
        val customAccentContainer = rootLight.nested(
            listOf(
                mapOf(
                    ColorRole.Accent to ColorPair(fill = lit(0xFF000000.toInt()), ink = lit(0xFFFFFFFF.toInt())),
                    ColorRole.AccentContainer to ColorPair(fill = lit(0xFF3B3B42.toInt()), ink = lit(0xFFFFFFFF.toInt())),
                ),
            ),
        )
        val customTokens = Material3ColorTokens.resolve(customAccentContainer)
        assertEquals(0xFF3B3B42.toInt(), customTokens.primaryContainer)
        assertEquals(0xFFFFFFFF.toInt(), customTokens.onPrimaryContainer)
        val customTabPill = resolveMaterial3TabActivePillStyle(customTokens, useAccentOverride = true, dark = false)
        assertEquals(0xFF3B3B42.toInt() and 0x00FFFFFF, customTabPill.fill and 0x00FFFFFF)
        assertEquals(0xFFFFFFFF.toInt(), customTabPill.ink)

        // 1a. PerigeeFileProvider enforces read-only mode, root containment, and display names.
        PerigeeFileProvider.clearForTests()
        val tempRoot = java.nio.file.Files.createTempDirectory("perigee-fp-test").toFile()
        val outsideFile = java.io.File.createTempFile("outside", ".txt")
        try {
            val stored = java.io.File(tempRoot, "f_0001a2.pdf").apply { writeText("%PDF-1.7") }
            val authority = "dev.perigee.test.files"
            PerigeeFileProvider.configure(authority, tempRoot)
            assertTrue(PerigeeFileProvider.isConfigured(authority))
            assertTrue(PerigeeFileProvider.isReadOnlyOpenMode("r"))
            assertFalse(PerigeeFileProvider.isReadOnlyOpenMode("rw"))
            assertFalse(PerigeeFileProvider.isReadOnlyOpenMode("w"))

            val (token, safeName) = PerigeeFileProvider.registerGrantPath(
                authority = authority,
                file = stored,
                displayName = "../../Report 2026.pdf",
                mimeType = "application/pdf",
            )
            assertEquals("Report 2026.pdf", safeName)
            val resolved = PerigeeFileProvider.resolveSegments(authority, listOf("grant", token, safeName))
            assertNotNull(resolved)
            assertEquals(stored.canonicalFile, resolved.file)
            assertEquals("Report 2026.pdf", resolved.displayName)
            assertEquals("application/pdf", resolved.mimeType)
            assertNull(PerigeeFileProvider.resolveSegments("other.authority", listOf("grant", token, safeName)))
            assertNull(PerigeeFileProvider.resolveSegments(authority, listOf("files", "..", outsideFile.name)))

            assertFailsWith<SecurityException> {
                PerigeeFileProvider.registerGrantPath(authority, outsideFile, "leak.txt", "text/plain")
            }
        } finally {
            PerigeeFileProvider.clearForTests()
            outsideFile.delete()
            tempRoot.deleteRecursively()
        }

        // ui.Pdf and ui.Web pure helpers: page layout/visibility, cookie parsing, commands, and host resolver.
        val tops = computePdfPageTops(intArrayOf(400, 500, 300), gapPx = 10)
        assertEquals(listOf(10, 420, 930), tops.toList())
        assertEquals(0, computePdfVisiblePage(0, 600, tops, intArrayOf(400, 500, 300)))
        assertEquals(1, computePdfVisiblePage(400, 600, tops, intArrayOf(400, 500, 300)))
        assertEquals(2, computePdfVisiblePage(800, 600, tops, intArrayOf(400, 500, 300)))

        val parsedHeaderCookies = parseWebCookies(
            "sid=abc; Domain=.example.org; Path=/app; Secure; HttpOnly\ntheme=dark",
            "https://portal.example.org/home",
        )
        assertEquals(2, parsedHeaderCookies.size)
        assertEquals("https://example.org/app", parsedHeaderCookies[0].url)
        assertTrue(parsedHeaderCookies[0].secure && parsedHeaderCookies[0].httpOnly)
        assertEquals("https://portal.example.org/", parsedHeaderCookies[1].url)

        val parsedJsonCookies = parseWebCookies(
            """[{"name":"jwt","value":"xyz","domain":"example.org","path":"/","secure":true,"http_only":false}]""",
            "https://example.org/",
        )
        assertEquals(1, parsedJsonCookies.size)
        assertEquals("jwt", parsedJsonCookies[0].name)
        assertEquals("xyz", parsedJsonCookies[0].value)

        assertEquals(WebCommand.Back, parseWebCommand("back"))
        assertEquals(WebCommand.Forward, parseWebCommand("forward"))
        assertEquals(WebCommand.Reload, parseWebCommand("reload"))
        assertEquals(WebCommand.Stop, parseWebCommand("stop"))
        assertEquals(WebCommand.Load("https://example.org"), parseWebCommand("load:https://example.org"))
        assertNull(parseWebCommand("unknown"))

        // Phase 3a primitives: transition presets, overlay anchor clamping, and shared transform/pressed props.
        assertNull(ViewMotionScheme.Default.spec(dev.perigee.api.TransitionPreset.None))
        assertEquals(Material3MotionScheme.ExpressiveFastSpatial, ViewMotionScheme.Default.spec(dev.perigee.api.TransitionPreset.FastSpatial))
        assertEquals(Material3MotionScheme.ExpressiveDefaultEffects, ViewMotionScheme.Default.spec(dev.perigee.api.TransitionPreset.DefaultEffects))
        val (ox, oy) = resolveOverlayChildOffset(
            parentW = 400,
            parentH = 800,
            childW = 120,
            childH = 80,
            anchorXPx = 390,
            anchorYPx = 780,
            placement = dev.perigee.builtins.generated.OverlayPlacement.Anchor,
        )
        assertEquals(280, ox)
        assertEquals(720, oy)
        val sharedTransforms = SharedProps().applyShared(
            mapOf(
                0x8210 to PropValue.Number(12.0),
                0x8212 to PropValue.Number(1.1),
                0x8214 to PropValue.Number(45.0),
                0x8215 to PropValue.Bool(true),
                0x8217 to PropValue.Choice(1),
                0x8219 to PropValue.Number(0.95),
            ),
        )
        assertEquals(12.0, sharedTransforms.translateX, 0.001)
        assertEquals(1.1, sharedTransforms.scaleX, 0.001)
        assertEquals(45.0, sharedTransforms.rotation, 0.001)
        assertTrue(sharedTransforms.ripple)
        assertEquals(dev.perigee.api.TransitionPreset.FastSpatial, sharedTransforms.transition)
        assertEquals(0.95, sharedTransforms.pressedScale)

        // Phase 3b: badge formatting and M3E component resolution.
        assertEquals(null, formatBadgeText("", null, 99))
        assertEquals("7", formatBadgeText("", 7, 99))
        assertEquals("99+", formatBadgeText("", 120, 99))
        assertEquals("NEW", formatBadgeText("NEW", 5, 99))

        // Device-owner auth biometric error classification distinguishes no_lock vs cancelled vs unavailable.
        assertEquals("no_lock", AndroidSystemActions.classifyBiometricError(14))
        assertEquals("cancelled", AndroidSystemActions.classifyBiometricError(10))
        assertEquals("cancelled", AndroidSystemActions.classifyBiometricError(5))
        assertEquals("cancelled", AndroidSystemActions.classifyBiometricError(13))
        assertEquals("unavailable", AndroidSystemActions.classifyBiometricError(1))

        // Expanded M3E shapes (cookie12 + full MaterialShapes) & circle <-> organic morph support.
        assertTrue(Material3ExpressiveShapes.canMorph(dev.perigee.api.ShapeKind.Pill, dev.perigee.api.ShapeKind.Cookie12))
        assertTrue(Material3ExpressiveShapes.canMorph(dev.perigee.api.ShapeKind.Cookie12, dev.perigee.api.ShapeKind.Heart))
        assertFalse(Material3ExpressiveShapes.canMorph(dev.perigee.api.ShapeKind.Rect, dev.perigee.api.ShapeKind.Pill))
        for (shape in listOf(
            dev.perigee.api.ShapeKind.Cookie12,
            dev.perigee.api.ShapeKind.Cookie4,
            dev.perigee.api.ShapeKind.Cookie6,
            dev.perigee.api.ShapeKind.Clover8,
            dev.perigee.api.ShapeKind.Oval,
            dev.perigee.api.ShapeKind.Diamond,
            dev.perigee.api.ShapeKind.Pentagon,
            dev.perigee.api.ShapeKind.Gem,
            dev.perigee.api.ShapeKind.Flower,
            dev.perigee.api.ShapeKind.Burst,
            dev.perigee.api.ShapeKind.Heart,
        )) {
            assertNotNull(Material3ExpressiveShapes.outlineForShape(shape), "missing outline for $shape")
        }

        // All 17 newly added Lucide built-in icons are known.
        for (icon in listOf(
            "circle-user", "calendar-range", "bell-ring", "calendar-check", "wrench",
            "refresh-ccw", "refresh-cw", "bug", "sun-moon", "vibrate", "zoom-in",
            "sliders-horizontal", "github", "instagram", "radio", "bell-off", "calendar-sync",
            "hash", "award", "at-sign", "inbox", "rotate-cw",
        )) {
            assertTrue(ViewVectorIcons.isKnown(icon), "missing built-in icon $icon")
        }

        // Self-drawing PerigeeCanvasGroup subclasses keep WILL_NOT_DRAW cleared even when
        // applySharedStyle runs with background == null (regression guard for ui.Sheet SKIP_DRAW).
        assertFalse(computeWillNotDraw(alwaysDrawsSelf = true, shared = SharedProps(), hasInlineChildren = false))
        assertTrue(computeWillNotDraw(alwaysDrawsSelf = false, shared = SharedProps(), hasInlineChildren = false))
        assertFalse(
            computeWillNotDraw(
                alwaysDrawsSelf = false,
                shared = SharedProps(background = ColorValue.Role(ColorRole.Surface, ColorPart.Fill)),
                hasInlineChildren = false,
            ),
        )
        assertFalse(computeWillNotDraw(alwaysDrawsSelf = false, shared = SharedProps(), hasInlineChildren = true))
        val baseGetter = PerigeeCanvasGroup::class.java.getDeclaredMethod("getAlwaysDrawsSelf")
        for (cls in listOf(
            PerigeeSheetView::class.java,
            Material3SheetView::class.java,
            PerigeeDialogView::class.java,
            PerigeeOverlayView::class.java,
            PerigeeFloatingToolbarView::class.java,
            PerigeeCardView::class.java,
            PerigeeNavigationDrawerView::class.java,
        )) {
            var cur: Class<*>? = cls
            var foundOverride = false
            while (cur != null && cur != PerigeeCanvasGroup::class.java) {
                if (cur.declaredMethods.any { it.name == baseGetter.name && it.parameterCount == 0 }) {
                    foundOverride = true
                    break
                }
                cur = cur.superclass
            }
            assertTrue(foundOverride, "${cls.simpleName} must override alwaysDrawsSelf to clear WILL_NOT_DRAW")
        }

        // Nested window-modal DFS portal order & topmost-only back dismissal:
        // outer Sheet (id 2) -> 100dp View (id 3) -> inner Sheet (id 4).
        val modalSelected = ViewPlatformRegistry(listOf(ViewBuiltinsPlugin())).resolve(
            listOf(
                ComponentChoice("@perigee/view", ViewBuiltinsPlugin.VIEW),
                ComponentChoice("@perigee/text", ViewBuiltinsPlugin.TEXT),
                ComponentChoice("@perigee/sheet", ViewBuiltinsPlugin.SHEET),
            ),
        )
        val modalStore = ViewNodeStore(modalSelected)
        val modalTarget = Target(1, 2, 1L)
        val modalSnap = modalStore.stage(
            ToRenderer.Snapshot(
                target = modalTarget,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 1, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 360, 640), content = null),
                    NodeRecord(2L, kind = 3, parent = 1L, props = mapOf(1 to PropValue.Bool(true)), binding = Binding(1, 0), rect = PxRect(0, 0, 360, 640), content = null),
                    NodeRecord(3L, kind = 1, parent = 2L, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 360, 100), content = null),
                    NodeRecord(4L, kind = 3, parent = 3L, props = mapOf(1 to PropValue.Bool(true)), binding = Binding(1, 0), rect = PxRect(0, 0, 360, 640), content = null),
                    NodeRecord(5L, kind = 2, parent = 3L, props = mapOf(1 to PropValue.Str("sibling")), binding = Binding.None, rect = PxRect(0, 0, 100, 24), content = null),
                ),
            ),
        )
        modalStore.commit(modalSnap, 1L, 1L, testSurroundings(width = 360, height = 640), silentLink)
        val isModal: (ViewNode) -> Boolean = { it.binding.id == ViewBuiltinsPlugin.SHEET || it.binding.id == Material3ViewPlugin.SHEET }
        val collectedModals = collectWindowModalsDfs(modalStore.roots, isModal)
        assertEquals(listOf(2L, 4L), collectedModals.map { it.id })
        val smallBox = modalStore[3L]!!
        assertEquals(listOf(5L), filterNonModalChildren(smallBox.children, isModal).map { it.id })

        // Sheet content viewport clamping: a 900px screen medium sheet constrains a full-height
        // Scroll child to the visible sheet surface below the drag handle, and expands cleanly at large.
        val mediumClamped = computeSheetContentFrame(
            parentHeight = 900,
            detent = dev.perigee.builtins.generated.SheetDetent.Medium,
            handleReservePx = 36,
            childRect = PxRect(0, 0, 400, 900),
        )
        assertEquals(PxRect(0, 441, 400, 459), mediumClamped)
        val largeClamped = computeSheetContentFrame(
            parentHeight = 900,
            detent = dev.perigee.builtins.generated.SheetDetent.Large,
            handleReservePx = 36,
            childRect = PxRect(0, 0, 400, 900),
        )
        assertEquals(PxRect(0, 144, 400, 756), largeClamped)

        // Fit detent follows measured child extent (plus drag handle + bottom inset), capped to
        // available viewport height below top inset rather than reserving a fixed 45%.
        val fitShortTop = computeSheetBaseTopPx(
            parentHeight = 900,
            detent = dev.perigee.builtins.generated.SheetDetent.Fit,
            handleReservePx = 36,
            fitContentHeightPx = 120,
            topInsetPx = 24,
            bottomInsetPx = 24,
        )
        assertEquals(720, fitShortTop) // 900 - (36 + 120 + 24)
        val fitShortFrame = computeSheetContentFrame(
            parentHeight = 900,
            detent = dev.perigee.builtins.generated.SheetDetent.Fit,
            handleReservePx = 36,
            childRect = PxRect(0, 0, 400, 120),
            fitContentHeightPx = 120,
            topInsetPx = 24,
            bottomInsetPx = 24,
        )
        assertEquals(PxRect(0, 756, 400, 120), fitShortFrame)

        val fitTallTop = computeSheetBaseTopPx(
            parentHeight = 900,
            detent = dev.perigee.builtins.generated.SheetDetent.Fit,
            handleReservePx = 36,
            fitContentHeightPx = 600,
            topInsetPx = 24,
            bottomInsetPx = 24,
        )
        assertEquals(240, fitTallTop) // 900 - (36 + 600 + 24)
        val fitTallFrame = computeSheetContentFrame(
            parentHeight = 900,
            detent = dev.perigee.builtins.generated.SheetDetent.Fit,
            handleReservePx = 36,
            childRect = PxRect(0, 0, 400, 600),
            fitContentHeightPx = 600,
            topInsetPx = 24,
            bottomInsetPx = 24,
        )
        assertEquals(PxRect(0, 276, 400, 600), fitTallFrame)

        // Oversized Scroll intrinsic content inside a Fit sheet caps cleanly at topInsetPx and
        // clamps the scroll viewport between handle and bottom inset.
        val fitOverflowTop = computeSheetBaseTopPx(
            parentHeight = 900,
            detent = dev.perigee.builtins.generated.SheetDetent.Fit,
            handleReservePx = 36,
            fitContentHeightPx = 1200,
            topInsetPx = 24,
            bottomInsetPx = 24,
        )
        assertEquals(24, fitOverflowTop)
        val fitOverflowScroll = computeSheetContentFrame(
            parentHeight = 900,
            detent = dev.perigee.builtins.generated.SheetDetent.Fit,
            handleReservePx = 36,
            childRect = PxRect(0, 0, 400, 900),
            fitContentHeightPx = 1200,
            topInsetPx = 24,
            bottomInsetPx = 24,
        )
        assertEquals(PxRect(0, 60, 400, 816), fitOverflowScroll)

        // M3 Expressive pull-to-refresh fraction: linear 0..1 up to 80dp threshold, damped overshoot above.
        assertEquals(0f, computePullToRefreshFraction(0f, 80f), 0.001f)
        assertEquals(0.5f, computePullToRefreshFraction(40f, 80f), 0.001f)
        assertEquals(1f, computePullToRefreshFraction(80f, 80f), 0.001f)
        val overshoot = computePullToRefreshFraction(160f, 80f)
        assertTrue(overshoot > 1f && overshoot < 1.5f, "expected damped overshoot, got $overshoot")
        assertEquals(56f, computePullToRefreshIndicatorCenterY(0f, 1f, 80f, 24f), 0.001f)

        // Explicit `surface_variant` and `outline_variant` overrides flow into Material3ColorTokens
        // without hijacking `outline.ink`.
        val svTheme = ViewTheme.root { ViewPalette.Light }.nested(
            listOf(
                mapOf(
                    ColorRole.Outline to ColorPair(fill = lit(0xFF79747E.toInt()), ink = lit(0xFF111111.toInt())),
                    ColorRole.OutlineVariant to ColorPair(fill = lit(0xFFCAC4D0.toInt()), ink = lit(0xFF1D1B20.toInt())),
                    ColorRole.SurfaceVariant to ColorPair(fill = lit(0xFFE7E0EC.toInt()), ink = lit(0xFF49454F.toInt())),
                ),
            ),
        )
        val svTokens = Material3ColorTokens.resolve(svTheme)
        assertEquals(0xFFCAC4D0.toInt(), svTokens.outlineVariant)
        assertEquals(0xFF49454F.toInt(), svTokens.onSurfaceVariant)

        // Inline filled icon path variant splitting (`outline::filled` and `outline::fill::filled`).
        assertTrue(ViewVectorIcons.hasInlineFilledVariant("M0 0L10 10::M0 0L10 10Z"))
        assertFalse(ViewVectorIcons.hasInlineFilledVariant("M0 0L10 10"))
        assertEquals("M0 0L10 10" to false, ViewVectorIcons.splitInlineSvgPath("M0 0L10 10::M0 0L10 10Z", filled = false))
        assertEquals("M0 0L10 10Z" to false, ViewVectorIcons.splitInlineSvgPath("M0 0L10 10::M0 0L10 10Z", filled = true))
        assertEquals("M0 0L10 10Z" to true, ViewVectorIcons.splitInlineSvgPath("M0 0L10 10::fill::M0 0L10 10Z", filled = true))

        // Every verbatim Lucide built-in icon parses into non-empty vector commands.
        for ((iconName, pathData) in ViewVectorIcons.builtinLucideSvgPathsForTest) {
            val cmds = parseSvgPathCommands(pathData)
            assertTrue(cmds.isNotEmpty(), "empty Lucide path for $iconName")
        }

        // Batch 2 pure helpers: programmatic scroll commands, scrub velocity settling.
        assertEquals(ParsedScrollCommand(ScrollCommandKind.Y, 0.0, true), parseScrollCommand("y:0:1"))
        assertEquals(ParsedScrollCommand(ScrollCommandKind.Index, 7.0, false), parseScrollCommand("index:7:0"))
        assertEquals(ParsedScrollCommand(ScrollCommandKind.X, 120.5, true), parseScrollCommand("x:120.5"))
        assertEquals(null, parseScrollCommand(""))
        assertEquals(null, parseScrollCommand("unknown:5:1"))

        assertEquals(2, computeScrubSettledSlot(currentSlot = 1.2f, velocitySlotsPerSec = 4.0f, count = 4))
        assertEquals(0, computeScrubSettledSlot(currentSlot = 0.4f, velocitySlotsPerSec = -6.0f, count = 4))
        assertEquals(3, computeScrubSettledSlot(currentSlot = 2.6f, velocitySlotsPerSec = 10.0f, count = 4))

        // Back dispatcher LIFO + single active-state bridge dismisses ONLY the topmost sheet
        // (whether nested or two open siblings), leaving earlier open sheets untouched.
        val backDisp = LocalViewBackDispatcher()
        val bridgeStates = mutableListOf<Boolean>()
        backDisp.onActiveStateChanged = { bridgeStates += it }
        val dismissed = mutableListOf<Long>()
        val outerReg = backDisp.register(ViewBackDispatcher.PRIORITY_OVERLAY, object : ViewBackCallback {
            override fun onBackInvoked() { dismissed += 2L }
        })
        val innerReg = backDisp.register(ViewBackDispatcher.PRIORITY_OVERLAY, object : ViewBackCallback {
            override fun onBackInvoked() { dismissed += 4L }
        })
        assertEquals(listOf(true), bridgeStates)
        assertTrue(backDisp.dispatchBackPress())
        assertEquals(listOf(4L), dismissed)
        innerReg.unregister()
        assertTrue(backDisp.dispatchBackPress())
        assertEquals(listOf(4L, 2L), dismissed)
        outerReg.unregister()
        assertEquals(listOf(true, false), bridgeStates)

        // Snackbar inversePrimary remains readable against dark inverseSurface even for monochrome #000000 light accent.
        val monoLight = ViewTheme.root { ViewPalette.Light }.nested(
            listOf(mapOf(ColorRole.Accent to ColorPair(fill = lit(0xFF000000.toInt()), ink = lit(0xFFFFFFFF.toInt())))),
        )
        val monoTokens = Material3ColorTokens.resolve(monoLight)
        val invSurfLum = argbLuminance(monoTokens.inverseSurface)
        val invPrimLum = argbLuminance(monoTokens.inversePrimary)
        assertTrue(
            kotlin.math.abs(invPrimLum - invSurfLum) >= 0.40f,
            "monochrome inversePrimary must contrast with inverseSurface (got $invPrimLum vs $invSurfLum)",
        )

        // Untracked controlled TextInput (edit_seq = 0) ignores stale rapid-typing echoes while still honoring external clear.
        val rapid = ViewTextInputEditorState("", initialSeq = 0)
        val typed = "ABCDEFGH"
        for (i in 1..typed.length) {
            rapid.onUserEdit(typed.substring(0, i), i, i, composing = false)
        }
        assertEquals("ABCDEFGH", rapid.text)
        // Stale echoes arriving out-of-phase must never clobber the live typed buffer.
        assertFalse(rapid.applyProgrammatic("A", editSeq = 0))
        assertFalse(rapid.applyProgrammatic("AB", editSeq = 0))
        assertFalse(rapid.applyProgrammatic("ABC", editSeq = 0))
        assertEquals("ABCDEFGH", rapid.text)
        // Catching up to current text is a no-op; external Clear ("") still applies.
        assertFalse(rapid.applyProgrammatic("ABCDEFGH", editSeq = 0))
        assertTrue(rapid.applyProgrammatic("", editSeq = 0))
        assertEquals("", rapid.text)

        // Progress circular shape outline mapping covers all organic M3E shapes and returns null for plain Circle.
        assertNull(progressShapeToShapeKind(dev.perigee.builtins.generated.ProgressShape.Circle))
        assertEquals(dev.perigee.api.ShapeKind.Cookie9, progressShapeToShapeKind(dev.perigee.builtins.generated.ProgressShape.Cookie9))
        assertEquals(dev.perigee.api.ShapeKind.Cookie12, progressShapeToShapeKind(dev.perigee.builtins.generated.ProgressShape.Cookie12))
        assertEquals(dev.perigee.api.ShapeKind.Heart, progressShapeToShapeKind(dev.perigee.builtins.generated.ProgressShape.Heart))

        // TextInput one_time_code stays alphanumeric text (not digits-only), while explicit keyboard_type selects numeric/decimal/phone/url.
        val otpType = resolveTextInputType(
            dev.perigee.builtins.generated.TextInputCodec.initial.copy(
                contentType = dev.perigee.builtins.generated.TextInputContentType.OneTimeCode,
                capitalization = dev.perigee.builtins.generated.TextInputCapitalization.None,
                autocorrect = false,
            ),
        )
        assertEquals(android.text.InputType.TYPE_CLASS_TEXT, otpType and android.text.InputType.TYPE_MASK_CLASS)
        assertTrue((otpType and android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS) != 0)
        val numOtpType = resolveTextInputType(
            dev.perigee.builtins.generated.TextInputCodec.initial.copy(
                contentType = dev.perigee.builtins.generated.TextInputContentType.OneTimeCode,
                keyboardType = dev.perigee.builtins.generated.TextInputKeyboardType.Number,
            ),
        )
        assertEquals(android.text.InputType.TYPE_CLASS_NUMBER, numOtpType and android.text.InputType.TYPE_MASK_CLASS)
        val decType = resolveTextInputType(
            dev.perigee.builtins.generated.TextInputCodec.initial.copy(
                keyboardType = dev.perigee.builtins.generated.TextInputKeyboardType.Decimal,
            ),
        )
        assertEquals(
            android.text.InputType.TYPE_CLASS_NUMBER or android.text.InputType.TYPE_NUMBER_FLAG_DECIMAL,
            decType,
        )

        // Password visibility toggle: `props.secure` alone controls masking while keeping password autofill.
        val maskedPw = resolveTextInputType(
            dev.perigee.builtins.generated.TextInputCodec.initial.copy(
                contentType = dev.perigee.builtins.generated.TextInputContentType.Password,
                secure = true,
            ),
        )
        assertEquals(
            android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD,
            maskedPw,
        )
        val visiblePw = resolveTextInputType(
            dev.perigee.builtins.generated.TextInputCodec.initial.copy(
                contentType = dev.perigee.builtins.generated.TextInputContentType.Password,
                secure = false,
            ),
        )
        assertEquals(
            android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,
            visiblePw,
        )
        val visibleNewPw = resolveTextInputType(
            dev.perigee.builtins.generated.TextInputCodec.initial.copy(
                contentType = dev.perigee.builtins.generated.TextInputContentType.NewPassword,
                secure = false,
            ),
        )
        assertEquals(
            android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,
            visibleNewPw,
        )

        // Toggling `secure` on a controlled TextInput must suppress Android's internal
        // `setInputType()` selection-reset/afterTextChanged callback, avoid redundant
        // `setSingleLine()`, emit no spurious `on_edit`, and preserve selection (4, 4) across echo.
        val ctrl = ViewTextInputController()
        var fakeText = ""
        var fakeSelStart = 0
        var fakeSelEnd = 0
        var singleLineCalls = 0
        var inputTypeCalls = 0
        val emitted = mutableListOf<ViewEditEmission>()

        fun simulateAndroidTextViewResetAndWatcher() {
            fakeSelStart = 0
            fakeSelEnd = 0
            ctrl.onAfterTextChanged(fakeText, fakeSelStart, fakeSelEnd, composing = false)?.let {
                emitted += it
            }
        }

        fun bindProps(prev: dev.perigee.builtins.generated.TextInputProps, next: dev.perigee.builtins.generated.TextInputProps) {
            ctrl.applyInputConfigIfNeeded(
                prev = prev,
                next = next,
                readSelection = { fakeSelStart to fakeSelEnd },
                readTextLength = { fakeText.length },
                applySingleLine = {
                    singleLineCalls += 1
                    simulateAndroidTextViewResetAndWatcher()
                },
                applyInputType = {
                    inputTypeCalls += 1
                    simulateAndroidTextViewResetAndWatcher()
                },
                applySelection = { start, end ->
                    fakeSelStart = start
                    fakeSelEnd = end
                },
            )
            if (ctrl.editorState.applyProgrammatic(next.value, next.editSeq)) {
                ctrl.withSyncing {
                    fakeText = ctrl.editorState.text
                    fakeSelStart = ctrl.editorState.selectionStart
                    fakeSelEnd = ctrl.editorState.selectionEnd
                }
            }
        }

        val initialProps = dev.perigee.builtins.generated.TextInputCodec.initial.copy(
            contentType = dev.perigee.builtins.generated.TextInputContentType.Password,
            secure = true,
            value = "",
            editSeq = 0,
        )
        bindProps(dev.perigee.builtins.generated.TextInputCodec.initial, initialProps)
        assertEquals(1, singleLineCalls)
        assertEquals(1, inputTypeCalls)
        assertTrue(emitted.isEmpty())

        // User types "abcd" with cursor at index 4.
        fakeText = "abcd"
        fakeSelStart = 4
        fakeSelEnd = 4
        ctrl.onAfterTextChanged(fakeText, fakeSelStart, fakeSelEnd, composing = false)?.let {
            emitted += it
        }
        assertEquals(1, emitted.size)
        val typedSeq = emitted.single().seq
        assertEquals(4, ctrl.editorState.selectionStart)
        assertEquals(4, ctrl.editorState.selectionEnd)

        // Script echoes the typed value and edit_seq.
        val echoedProps = initialProps.copy(value = "abcd", editSeq = typedSeq)
        bindProps(initialProps, echoedProps)
        assertEquals(4, fakeSelStart)
        assertEquals(4, fakeSelEnd)

        // User toggles password visibility (`secure = false`).
        val revealedProps = echoedProps.copy(secure = false)
        bindProps(echoedProps, revealedProps)
        assertEquals(1, singleLineCalls, "secure toggle must not redundantly call setSingleLine")
        assertEquals(2, inputTypeCalls)
        assertEquals(1, emitted.size, "secure toggle must not emit a spurious on_edit")
        assertEquals(4, fakeSelStart)
        assertEquals(4, fakeSelEnd)
        assertEquals(4, ctrl.editorState.selectionStart)
        assertEquals(4, ctrl.editorState.selectionEnd)
        assertEquals(typedSeq, ctrl.editorState.localSeq)

        // Subsequent echo / re-bind keeps cursor at index 4.
        bindProps(revealedProps, revealedProps.copy(editSeq = ctrl.editorState.localSeq))
        assertEquals(4, fakeSelStart)
        assertEquals(4, fakeSelEnd)
        assertEquals(1, emitted.size)

        // Scroll drag tracker: screen-coord deltas stay monotonic even when the view shifts up by
        // collapsing a sibling header, sub-pixel deltas accumulate without stalling, and pointer
        // handoff resets cleanly with zero jump.
        val drag = ViewScrollDragTracker()
        drag.beginPointer(pointerId = 0, screenX = 100f, screenY = 500f)
        var scrolledY = 0
        var headerOffset = 0
        // Simulate 5 monotonic upward moves of 0.4px each (would stall with naive roundToInt()).
        for (step in 1..5) {
            val fingerScreenY = 500f - step * 0.4f
            val (rawDx, rawDy) = drag.rawDelta(100f, fingerScreenY)
            assertTrue(rawDy > 0f, "screen-space dy must stay positive on upward drag")
            val (_, intDy) = drag.consumeIntDelta(rawDx, rawDy)
            scrolledY += intDy
            // Even when a sibling header collapses and shifts the scroll view's top by -intDy,
            // screen coordinates are unaffected, so the next delta never flips sign.
            headerOffset = (headerOffset + intDy).coerceIn(0, 64)
        }
        assertEquals(2, scrolledY)
        assertEquals(2, headerOffset)
        // Pointer handoff to finger #1 at a different screen Y produces zero jump.
        drag.beginPointer(pointerId = 1, screenX = 120f, screenY = 300f)
        assertEquals(1, drag.activePointerId)
        val (handoffDx, handoffDy) = drag.rawDelta(120f, 290f)
        assertEquals(0f, handoffDx)
        assertEquals(10f, handoffDy)

        // Layout-clamp scroll changes must not emit a non-zero user dy.
        val clampedDispatch = resolveScrollChangeDispatch(
            l = 0,
            t = 400,
            oldl = 0,
            oldt = 464,
            density = 2f,
            clamping = true,
        )
        assertTrue(clampedDispatch.emitOnScroll)
        assertEquals(0.0, clampedDispatch.dxDp)
        assertEquals(0.0, clampedDispatch.dyDp)

        val userDispatch = resolveScrollChangeDispatch(
            l = 0,
            t = 464,
            oldl = 0,
            oldt = 400,
            density = 2f,
            clamping = false,
        )
        assertTrue(userDispatch.emitOnScroll)
        assertEquals(32.0, userDispatch.dyDp)

        // Organic shapes on leaf PerigeeCanvasGroup (childCount == 0) must skip dispatchDraw child clip.
        val organicShared = SharedProps(shape = dev.perigee.api.ShapeKind.Cookie9)
        assertFalse(needsCanvasChildClip(childCount = 0, sharedProps = organicShared, outlineClipActive = false, shapeMorphActive = false))
        assertFalse(needsCanvasChildClip(childCount = 0, sharedProps = organicShared, outlineClipActive = false, shapeMorphActive = true))
        assertTrue(needsCanvasChildClip(childCount = 1, sharedProps = organicShared, outlineClipActive = false, shapeMorphActive = false))
        assertFalse(needsCanvasChildClip(childCount = 0, sharedProps = SharedProps(clip = true), outlineClipActive = false, shapeMorphActive = false))
        assertTrue(needsCanvasChildClip(childCount = 1, sharedProps = SharedProps(clip = true), outlineClipActive = false, shapeMorphActive = false))
        assertFalse(needsCanvasChildClip(childCount = 1, sharedProps = SharedProps(clip = true), outlineClipActive = true, shapeMorphActive = false))
    }

    @Test
    fun material3SwitchUsesOnPrimaryContainerIconAndHonorsThumbIcons() {
        val white = 0xFFFFFFFF.toInt()
        val darkThumb = 0xFF1B1B21.toInt()
        val containerFill = 0xFFD5D3DC.toInt()
        val black = 0xFF000000.toInt()
        fun literal(argb: Int) = dev.perigee.api.ColorValue.Literal(argb, argb, argb, argb)

        val customTheme = ViewTheme.root { ViewPalette.Material3Dark }.nested(
            listOf(
                mapOf(
                    ColorRole.Accent to ColorPair(fill = literal(white), ink = literal(darkThumb)),
                    ColorRole.AccentContainer to ColorPair(fill = literal(containerFill), ink = literal(black)),
                ),
            ),
        )
        val tokens = Material3ColorTokens.resolve(customTheme)
        val checkedColors = resolveMaterial3SwitchColors(checked = true, theme = customTheme)
        assertEquals(white, checkedColors.track)
        assertEquals(darkThumb, checkedColors.thumb)
        assertEquals(black, checkedColors.icon, "Switch checked icon must use onPrimaryContainer, not primary")
        assertNull(checkedColors.border)

        val uncheckedColors = resolveMaterial3SwitchColors(checked = false, theme = customTheme)
        assertEquals(tokens.surfaceContainerHighest, uncheckedColors.track)
        assertEquals(tokens.outline, uncheckedColors.border)
        assertEquals(tokens.outline, uncheckedColors.thumb)
        assertEquals(tokens.surfaceContainerHighest, uncheckedColors.icon)

        val lightChecked = resolveMaterial3SwitchColors(
            checked = true,
            theme = ViewTheme.root { ViewPalette.Material3Light },
        )
        assertEquals(Material3ColorTokens.ExpressiveLight.onPrimaryContainer, lightChecked.icon)
        val darkChecked = resolveMaterial3SwitchColors(
            checked = true,
            theme = ViewTheme.root { ViewPalette.Material3Dark },
        )
        assertEquals(Material3ColorTokens.ExpressiveDark.onPrimaryContainer, darkChecked.icon)

        assertEquals(
            Material3SwitchThumbIcon.Vector("star", 16f),
            resolveMaterial3SwitchThumbIcon(dev.perigee.builtins.generated.SwitchProps(checked = true, checkedIcon = "star")),
        )
        assertEquals(
            Material3SwitchThumbIcon.DefaultCheck,
            resolveMaterial3SwitchThumbIcon(dev.perigee.builtins.generated.SwitchProps(checked = true)),
        )
        assertEquals(
            Material3SwitchThumbIcon.DefaultCheck,
            resolveMaterial3SwitchThumbIcon(dev.perigee.builtins.generated.SwitchProps(checked = true, checkedIcon = "   ")),
        )
        assertEquals(
            Material3SwitchThumbIcon.Vector("x", 16f),
            resolveMaterial3SwitchThumbIcon(dev.perigee.builtins.generated.SwitchProps(checked = false, uncheckedIcon = "x")),
        )
        assertEquals(
            Material3SwitchThumbIcon.None,
            resolveMaterial3SwitchThumbIcon(dev.perigee.builtins.generated.SwitchProps(checked = false)),
        )
        assertEquals(
            Material3SwitchThumbIcon.None,
            resolveMaterial3SwitchThumbIcon(dev.perigee.builtins.generated.SwitchProps(checked = false, checkedIcon = "star")),
        )

        assertEquals(16f, resolveMaterial3SwitchThumbRestDiameterDp(thumbProgress = 0f, hasUncheckedIcon = false))
        assertEquals(24f, resolveMaterial3SwitchThumbRestDiameterDp(thumbProgress = 1f, hasUncheckedIcon = false))
        assertEquals(24f, resolveMaterial3SwitchThumbRestDiameterDp(thumbProgress = 0f, hasUncheckedIcon = true))
        assertEquals(24f, resolveMaterial3SwitchThumbRestDiameterDp(thumbProgress = 1f, hasUncheckedIcon = true))
    }

    @Test
    fun androidSystemActionsPrintFileHelpersSanitizeCopyAndCancel() {
        assertEquals("report.pdf", AndroidSystemActions.sanitizePrintDocumentName("../dir/report.pdf", "f_01.pdf"))
        assertEquals("f_01.pdf", AndroidSystemActions.sanitizePrintDocumentName("   ", "f_01.pdf"))
        assertEquals("Document", AndroidSystemActions.sanitizePrintDocumentName("..", "/"))
        assertEquals(
            android.print.PrintDocumentInfo.CONTENT_TYPE_PHOTO,
            AndroidSystemActions.resolvePrintContentType("image/png"),
        )
        assertEquals(
            android.print.PrintDocumentInfo.CONTENT_TYPE_DOCUMENT,
            AndroidSystemActions.resolvePrintContentType("application/pdf"),
        )

        val tmpFile = java.io.File.createTempFile("perigee-print-test", ".pdf")
        try {
            val payload = "%PDF-1.7\nprint-body-payload".toByteArray()
            tmpFile.writeBytes(payload)

            val out = java.io.ByteArrayOutputStream()
            val ok = AndroidSystemActions.copyFileForPrint(tmpFile, out) { false }
            assertTrue(ok)
            assertEquals(payload.toList(), out.toByteArray().toList())

            val cancelledOut = java.io.ByteArrayOutputStream()
            val cancelledOk = AndroidSystemActions.copyFileForPrint(tmpFile, cancelledOut) { true }
            assertFalse(cancelledOk)
            assertEquals(0, cancelledOut.size())
        } finally {
            tmpFile.delete()
        }

        val missing = java.io.File(tmpFile.parentFile, "perigee-missing-${System.nanoTime()}.pdf")
        assertFailsWith<java.io.IOException> {
            AndroidSystemActions.copyFileForPrint(missing, java.io.ByteArrayOutputStream()) { false }
        }
    }

    @Test
    fun dropdownMenuPlacementSizingColorsAndDestructiveParsing() {
        val entries = listOf("Rename", "Duplicate", "-", "Delete")
        val icons = listOf("edit", "", "", "trash")
        val groups = menuGroups(entries)
        assertEquals(listOf(listOf(0, 1), listOf(3)), groups)

        // Content width respects 112..280dp bounds and 24dp icon + 12dp gap + 12dp horizontal padding.
        val (narrowW, totalH) = computeDropdownMenuContentSizeDp(entries, listOf("", "", "", ""), groups) { 20f }
        assertEquals(112f, narrowW)
        assertEquals(8f * 2f + 48f * 3f + 17f, totalH)

        val (iconW, _) = computeDropdownMenuContentSizeDp(entries, icons, groups) { label -> label.length * 10f }
        // "Duplicate" = 90 + 24 = 114; "Rename" with icon = 60 + 36 + 24 = 120.
        assertEquals(120f, iconW)

        val (wideW, _) = computeDropdownMenuContentSizeDp(entries, icons, groups) { 400f }
        assertEquals(280f, wideW)

        // End-aligned 48x48 header button at right edge of 412x800 window: opens below, shifted left to 8dp margin.
        val rightEdge = computeDropdownMenuPlacement(
            anchorLeft = 364f,
            anchorTop = 8f,
            anchorRight = 412f,
            anchorBottom = 56f,
            windowLeft = 0f,
            windowTop = 0f,
            windowRight = 412f,
            windowBottom = 800f,
            contentWidth = 140f,
            contentHeight = 160f,
            margin = 8f,
            rtl = false,
        )
        assertEquals(264f, rightEdge.x) // 412 - 8 - 140
        assertEquals(56f, rightEdge.y) // right below anchor
        assertFalse(rightEdge.opensAbove)
        assertFalse(rightEdge.scrolls)
        assertEquals(0f, rightEdge.pivotYFraction)
        assertTrue(rightEdge.pivotXFraction > 0.7f, "transform origin should stay near the right-edge anchor")

        // Anchor near bottom of window: flips above anchor with pivotY == 1f.
        val bottomAnchor = computeDropdownMenuPlacement(
            anchorLeft = 16f,
            anchorTop = 720f,
            anchorRight = 64f,
            anchorBottom = 768f,
            windowLeft = 0f,
            windowTop = 0f,
            windowRight = 412f,
            windowBottom = 800f,
            contentWidth = 140f,
            contentHeight = 160f,
            margin = 8f,
            rtl = false,
        )
        assertEquals(16f, bottomAnchor.x)
        assertEquals(560f, bottomAnchor.y) // 720 - 160
        assertTrue(bottomAnchor.opensAbove)
        assertFalse(bottomAnchor.scrolls)
        assertEquals(1f, bottomAnchor.pivotYFraction)

        // RTL mirrors start alignment to anchorRight - menuWidth and clamps at 8dp left margin.
        val rtlLeftEdge = computeDropdownMenuPlacement(
            anchorLeft = 0f,
            anchorTop = 8f,
            anchorRight = 48f,
            anchorBottom = 56f,
            windowLeft = 0f,
            windowTop = 0f,
            windowRight = 412f,
            windowBottom = 800f,
            contentWidth = 140f,
            contentHeight = 160f,
            margin = 8f,
            rtl = true,
        )
        assertEquals(8f, rtlLeftEdge.x)
        assertEquals(56f, rtlLeftEdge.y)

        val rtlRight = computeDropdownMenuPlacement(
            anchorLeft = 356f,
            anchorTop = 8f,
            anchorRight = 404f,
            anchorBottom = 56f,
            windowLeft = 0f,
            windowTop = 0f,
            windowRight = 412f,
            windowBottom = 800f,
            contentWidth = 140f,
            contentHeight = 160f,
            margin = 8f,
            rtl = true,
        )
        assertEquals(264f, rtlRight.x) // 404 - 140

        // Tall menu exceeding both sides picks the larger side and enables scrolling.
        val tall = computeDropdownMenuPlacement(
            anchorLeft = 16f,
            anchorTop = 100f,
            anchorRight = 64f,
            anchorBottom = 148f,
            windowLeft = 0f,
            windowTop = 0f,
            windowRight = 412f,
            windowBottom = 400f,
            contentWidth = 160f,
            contentHeight = 500f,
            margin = 8f,
            rtl = false,
        )
        assertFalse(tall.opensAbove)
        assertTrue(tall.scrolls)
        assertEquals(148f, tall.y)
        assertEquals(244f, tall.height) // 400 - 8 - 148

        // Colors use surfaceContainer, elevation level 2 (3dp), extraSmall (4dp) corner, and error for destructive items.
        val lightTheme = ViewTheme.root { ViewPalette.Material3Light }
        val colors = resolveDropdownMenuColors(vibrant = false, theme = lightTheme)
        assertEquals(Material3ColorTokens.ExpressiveLight.surfaceContainer, colors.container)
        assertEquals(lightTheme.resolve(ColorRole.Critical, ColorPart.Fill), colors.destructiveInk)
        assertEquals(3f, M3_MENU_ELEVATION_DP)
        assertEquals(4f, M3_MENU_CORNER_DP)
        assertEquals(setOf("Delete", "Remove"), parseMenuDestructiveSet("Delete|Remove"))
    }

    @Test
    fun webScriptingOriginsScriptsErrorClassificationAndMessageLimits() {
        // Exact origin normalization and allowlist parsing (wildcards, paths, and userinfo rejected).
        assertEquals("https://example.com", normalizeWebOrigin("HTTPS://Example.COM:443/path?x=1#h"))
        assertEquals("http://localhost:8080", normalizeWebOrigin("http://localhost:8080/app"))
        assertEquals("http://example.com", normalizeWebOrigin("http://example.com:80"))
        assertNull(normalizeWebOrigin("javascript:alert(1)"))
        assertNull(normalizeWebOrigin("https://*.example.com"))
        assertNull(normalizeWebOrigin("https://user:pass@example.com"))

        val origins = parseWebScriptOrigins(
            "HTTPS://Example.COM:443\nhttps://*.evil.com\nhttps://example.com/with-path\nhttp://localhost:8080",
        )
        assertEquals(setOf("https://example.com", "http://localhost:8080"), origins)
        assertEquals(
            setOf("https://a.test", "http://b.test:3000"),
            parseWebScriptOrigins("""["https://a.test:443","http://b.test:3000","https://*.bad.test"]"""),
        )
        assertTrue(isWebOriginAllowed("https://example.com/login?next=/home", origins))
        assertTrue(isWebOriginAllowed("http://localhost:8080/dashboard", origins))
        assertFalse(isWebOriginAllowed("https://sub.example.com/", origins))
        assertFalse(isWebOriginAllowed("http://example.com/", origins))
        assertFalse(isWebOriginAllowed("https://example.com/", emptySet()))

        // Script list parsing.
        val scripts = parseWebScripts(
            """[{"source":"window.__a=1","at":"start"},{"source":"window.perigee.postMessage('t',document.title)","at":"end"},{"source":"console.log(1)"}]""",
        )
        assertEquals(3, scripts.size)
        assertEquals(WebScriptAt.Start, scripts[0].at)
        assertEquals("window.__a=1", scripts[0].source)
        assertEquals(WebScriptAt.End, scripts[1].at)
        assertEquals(WebScriptAt.End, scripts[2].at)

        // Bridge and wrapped scripts include main-frame and exact-origin guards.
        val bridgeJs = buildAndroidBridgeBootstrapJs(origins, "tok-123", useWebMessageListener = false)
        assertTrue(bridgeJs.contains("window.top!==window"))
        assertTrue(bridgeJs.contains("\"https://example.com\""))
        assertTrue(bridgeJs.contains("window.__perigeeNative.postMessage(__tok, n, b)"))

        val wrappedJs = buildWrappedWebScriptJs(origins, "window.__boot=true", idempotentKey = "s0")
        assertTrue(wrappedJs.contains("window.__perigeeRan"))
        assertTrue(wrappedJs.contains("window.__boot=true"))

        // Error kind classification and payload size caps.
        assertEquals(
            dev.perigee.builtins.generated.WebOnErrorKind.Timeout,
            classifyAndroidWebError(android.webkit.WebViewClient.ERROR_TIMEOUT),
        )
        assertEquals(
            dev.perigee.builtins.generated.WebOnErrorKind.Network,
            classifyAndroidWebError(android.webkit.WebViewClient.ERROR_HOST_LOOKUP),
        )
        assertTrue(validateWebMessagePayload("title", "\"Example\""))
        assertFalse(validateWebMessagePayload("a".repeat(MAX_WEB_MESSAGE_NAME_BYTES + 1), "\"ok\""))
        assertFalse(validateWebMessagePayload("big", "x".repeat(MAX_WEB_MESSAGE_BODY_BYTES + 1)))
    }

    @Test
    fun stackTransitionSpringSpecResolution() {
        val customMotion = ViewMotionScheme.Default.with(
            mapOf(
                dev.perigee.api.TransitionPreset.DefaultSpatial to dev.perigee.api.SpringOverride(
                    damping = 0.72,
                    stiffness = 410.0,
                ),
                dev.perigee.api.TransitionPreset.FastSpatial to dev.perigee.api.SpringOverride(
                    damping = 0.65,
                    stiffness = 950.0,
                ),
            ),
        )
        assertEquals(customMotion.defaultSpatial, resolveStackTransitionSpring("", customMotion))
        assertEquals(customMotion.fastSpatial, resolveStackTransitionSpring("fast_spatial", customMotion))
        assertEquals(customMotion.slowEffects, resolveStackTransitionSpring("slow_effects", customMotion))
        assertNull(resolveStackTransitionSpring("none", customMotion))
        assertEquals(
            Material3SpringSpec(dampingRatio = 0.9f, stiffness = 500f),
            resolveStackTransitionSpring("spring:0.9,500", customMotion),
        )
        // Missing half inherits from the theme's defaultSpatial.
        assertEquals(
            Material3SpringSpec(dampingRatio = 1.0f, stiffness = 410f),
            resolveStackTransitionSpring("spring:1.0,", customMotion),
        )
        assertEquals(
            Material3SpringSpec(dampingRatio = 0.72f, stiffness = 620f),
            resolveStackTransitionSpring("spring:,620", customMotion),
        )
    }

    @Test
    fun textInputAckWithEqualTextNeverTriggersSetTextOrDefersDuringComposition() {
        // Non-composing edit -> acknowledge same text with matching edit_seq: returns false, advances lastAppliedSeq.
        val plain = ViewTextInputEditorState(initialText = "", initialSeq = 0)
        val e1 = plain.onUserEdit("D", rawSelStart = 1, rawSelEnd = 1, composing = false)
        assertNotNull(e1)
        assertEquals(1, e1.seq)
        assertFalse(plain.applyProgrammatic("D", editSeq = e1.seq), "acknowledgement must not trigger setText")
        assertEquals(1, plain.lastAppliedSeq)
        assertEquals("D", plain.text)

        // Rapid character-by-character typing with per-edit acknowledgements (Gboard composition active).
        val composing = ViewTextInputEditorState(initialText = "", initialSeq = 0)
        var typed = ""
        for (ch in "DEMO2026") {
            typed += ch
            val ev = composing.onUserEdit(typed, rawSelStart = typed.length, rawSelEnd = typed.length, composing = true)
            assertNotNull(ev)
            assertFalse(
                composing.applyProgrammatic(ev.text, editSeq = ev.seq),
                "acknowledging composing text must return false and must not queue deferred replacement",
            )
            assertEquals(ev.seq, composing.lastAppliedSeq)
            assertNull(composing.deferredReplacement)
        }
        // Ending composition does not apply any stale deferred replacement.
        composing.onUserEdit("DEMO2026", rawSelStart = 8, rawSelEnd = 8, composing = false)
        assertEquals("DEMO2026", composing.text)
        assertEquals(8, composing.lastAppliedSeq)

        // An acknowledgement with a newer edit_seq drops an older deferred replacement while composing.
        val dropDeferred = ViewTextInputEditorState(initialText = "a", initialSeq = 1)
        val c1 = dropDeferred.onUserEdit("ab", rawSelStart = 2, rawSelEnd = 2, composing = true)!!
        assertFalse(dropDeferred.applyProgrammatic("OVERRIDE", editSeq = c1.seq))
        assertEquals("OVERRIDE" to c1.seq, dropDeferred.deferredReplacement)
        val c2 = dropDeferred.onUserEdit("abc", rawSelStart = 3, rawSelEnd = 3, composing = true)!!
        assertFalse(dropDeferred.applyProgrammatic("abc", editSeq = c2.seq))
        assertNull(dropDeferred.deferredReplacement)
        assertEquals(c2.seq, dropDeferred.lastAppliedSeq)

        // Genuine replacement with different text still applies cleanly.
        assertTrue(plain.applyProgrammatic("REPLACED", editSeq = 1))
        assertEquals("REPLACED", plain.text)
    }

    @Test
    fun appSettingsTargetsResolvePagesAndFallbackToDetails() {
        val pkg = "dev.example.app"
        val details = AndroidSystemActions.AppSettingsTarget(
            action = android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
            packageUri = "package:$pkg",
        )
        assertEquals(listOf(details), AndroidSystemActions.resolveAppSettingsTargets(pkg, "details", sdkInt = 36))
        assertEquals(
            listOf(
                AndroidSystemActions.AppSettingsTarget(
                    action = android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS,
                    packageExtra = pkg,
                ),
                details,
            ),
            AndroidSystemActions.resolveAppSettingsTargets(pkg, "notifications", sdkInt = 35),
        )
        assertEquals(
            listOf(
                AndroidSystemActions.AppSettingsTarget(
                    action = android.provider.Settings.ACTION_APP_NOTIFICATION_PROMOTION_SETTINGS,
                    packageExtra = pkg,
                ),
                details,
            ),
            AndroidSystemActions.resolveAppSettingsTargets(pkg, "promoted_notifications", sdkInt = 36),
        )
        // Below Android 16 (API 36), promoted_notifications falls straight back to details.
        assertEquals(
            listOf(details),
            AndroidSystemActions.resolveAppSettingsTargets(pkg, "promoted_notifications", sdkInt = 35),
        )
    }
}
