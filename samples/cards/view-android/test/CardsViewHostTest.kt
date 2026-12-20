package dev.perigee.cards.view

import dev.perigee.api.Attachment
import dev.perigee.api.Binding
import dev.perigee.api.ComponentChoice
import dev.perigee.api.Contrast
import dev.perigee.api.Edges
import dev.perigee.api.Environment
import dev.perigee.api.EventPayload
import dev.perigee.api.MessageListener
import dev.perigee.api.Metrics
import dev.perigee.api.MountId
import dev.perigee.api.MountListener
import dev.perigee.api.NodeRecord
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PropValue
import dev.perigee.api.PxRect
import dev.perigee.api.Target
import dev.perigee.api.ToRenderer
import dev.perigee.view.Material3ViewPlugin
import dev.perigee.view.PerigeeViewHost
import dev.perigee.view.RetroViewPlugin
import dev.perigee.view.ViewBuiltinsPlugin
import dev.perigee.view.ViewPalette
import dev.perigee.view.ViewSurfaceReplay
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class CardsViewHostTest {
    private fun allBuiltinChoices(): List<ComponentChoice> = listOf(
        ComponentChoice("@perigee/view", ViewBuiltinsPlugin.VIEW),
        ComponentChoice("@perigee/text", ViewBuiltinsPlugin.TEXT),
        ComponentChoice("@perigee/button", ViewBuiltinsPlugin.BUTTON),
        ComponentChoice("@perigee/scroll", ViewBuiltinsPlugin.SCROLL),
        ComponentChoice("@perigee/image", ViewBuiltinsPlugin.IMAGE),
        ComponentChoice("@perigee/switch", ViewBuiltinsPlugin.SWITCH),
        ComponentChoice("@perigee/slider", ViewBuiltinsPlugin.SLIDER),
        ComponentChoice("@perigee/text-input", ViewBuiltinsPlugin.TEXT_INPUT),
        ComponentChoice("@perigee/list", ViewBuiltinsPlugin.LIST),
        ComponentChoice("@perigee/stack", ViewBuiltinsPlugin.STACK),
        ComponentChoice("@perigee/screen", ViewBuiltinsPlugin.SCREEN),
        ComponentChoice("@perigee/tabs", ViewBuiltinsPlugin.TABS),
        ComponentChoice("@perigee/sheet", ViewBuiltinsPlugin.SHEET),
        ComponentChoice("@perigee/segmented", ViewBuiltinsPlugin.SEGMENTED),
        ComponentChoice("@perigee/progress", ViewBuiltinsPlugin.PROGRESS),
        ComponentChoice("@perigee/loading-indicator", ViewBuiltinsPlugin.LOADING_INDICATOR),
        ComponentChoice("@perigee/floating-toolbar", ViewBuiltinsPlugin.FLOATING_TOOLBAR),
        ComponentChoice("@perigee/split-button", ViewBuiltinsPlugin.SPLIT_BUTTON),
        ComponentChoice("@perigee/fab", ViewBuiltinsPlugin.FAB),
        ComponentChoice("@perigee/icon", ViewBuiltinsPlugin.ICON),
        ComponentChoice("@perigee/icon-button", ViewBuiltinsPlugin.ICON_BUTTON),
        ComponentChoice("@perigee/checkbox", ViewBuiltinsPlugin.CHECKBOX),
        ComponentChoice("@perigee/radio", ViewBuiltinsPlugin.RADIO),
        ComponentChoice("@perigee/chip", ViewBuiltinsPlugin.CHIP),
        ComponentChoice("@perigee/dialog", ViewBuiltinsPlugin.DIALOG),
        ComponentChoice("@perigee/snackbar", ViewBuiltinsPlugin.SNACKBAR),
        ComponentChoice("@perigee/search-bar", ViewBuiltinsPlugin.SEARCH_BAR),
        ComponentChoice("@perigee/menu", ViewBuiltinsPlugin.MENU),
        ComponentChoice("@perigee/picker", ViewBuiltinsPlugin.PICKER),
        ComponentChoice("@perigee/nav-rail", ViewBuiltinsPlugin.NAV_RAIL),
    )

    @Test
    fun registryResolvesBuiltinsAndRetroDesigns() {
        val registry = createCardsViewRegistry()
        val choices = allBuiltinChoices()

        val defaults = registry.select(choices).associate { it.codec.name to it.id }
        assertEquals(ViewBuiltinsPlugin.VIEW, defaults["@perigee/view"])
        assertEquals(ViewBuiltinsPlugin.BUTTON, defaults["@perigee/button"])
        assertEquals(ViewBuiltinsPlugin.SWITCH, defaults["@perigee/switch"])
        assertEquals(ViewBuiltinsPlugin.SLIDER, defaults["@perigee/slider"])
        assertEquals(ViewBuiltinsPlugin.TEXT, defaults["@perigee/text"])
        assertEquals(ViewBuiltinsPlugin.SCROLL, defaults["@perigee/scroll"])

        val retro = registry.resolve(choices, design = RetroViewPlugin.DESIGN).associate { it.codec.name to it.id }
        assertEquals(RetroViewPlugin.PANEL, retro["@perigee/view"])
        assertEquals(RetroViewPlugin.BUTTON, retro["@perigee/button"])
        assertEquals(RetroViewPlugin.SWITCH, retro["@perigee/switch"])
        assertEquals(RetroViewPlugin.SLIDER, retro["@perigee/slider"])
        assertEquals(ViewBuiltinsPlugin.TEXT, retro["@perigee/text"])
        assertEquals(ViewBuiltinsPlugin.SCROLL, retro["@perigee/scroll"])

        val material3 = registry.resolve(choices, design = Material3ViewPlugin.DESIGN).associate { it.codec.name to it.id }
        assertEquals(Material3ViewPlugin.VIEW, material3["@perigee/view"])
        assertEquals(Material3ViewPlugin.BUTTON, material3["@perigee/button"])
        assertEquals(Material3ViewPlugin.SWITCH, material3["@perigee/switch"])
        assertEquals(Material3ViewPlugin.SLIDER, material3["@perigee/slider"])
        assertEquals(Material3ViewPlugin.TABS, material3["@perigee/tabs"])
        assertEquals(Material3ViewPlugin.SCREEN, material3["@perigee/screen"])
        assertEquals(Material3ViewPlugin.TEXT_INPUT, material3["@perigee/text-input"])
        assertEquals(Material3ViewPlugin.SHEET, material3["@perigee/sheet"])
        assertEquals(Material3ViewPlugin.SEGMENTED, material3["@perigee/segmented"])
        assertEquals(Material3ViewPlugin.PROGRESS, material3["@perigee/progress"])
        assertEquals(Material3ViewPlugin.LOADING_INDICATOR, material3["@perigee/loading-indicator"])
        assertEquals(Material3ViewPlugin.FLOATING_TOOLBAR, material3["@perigee/floating-toolbar"])
        assertEquals(Material3ViewPlugin.SPLIT_BUTTON, material3["@perigee/split-button"])
        assertEquals(Material3ViewPlugin.FAB, material3["@perigee/fab"])
        assertEquals(Material3ViewPlugin.ICON_BUTTON, material3["@perigee/icon-button"])
        assertEquals(Material3ViewPlugin.CHECKBOX, material3["@perigee/checkbox"])
        assertEquals(Material3ViewPlugin.RADIO, material3["@perigee/radio"])
        assertEquals(Material3ViewPlugin.CHIP, material3["@perigee/chip"])
        assertEquals(Material3ViewPlugin.DIALOG, material3["@perigee/dialog"])
        assertEquals(Material3ViewPlugin.SNACKBAR, material3["@perigee/snackbar"])
        assertEquals(Material3ViewPlugin.SEARCH_BAR, material3["@perigee/search-bar"])
        assertEquals(Material3ViewPlugin.MENU, material3["@perigee/menu"])
        assertEquals(Material3ViewPlugin.PICKER, material3["@perigee/picker"])
        assertEquals(Material3ViewPlugin.NAV_RAIL, material3["@perigee/nav-rail"])
        assertEquals(ViewBuiltinsPlugin.ICON, material3["@perigee/icon"])
        assertEquals(ViewBuiltinsPlugin.TEXT, material3["@perigee/text"])
        assertEquals(ViewBuiltinsPlugin.SCROLL, material3["@perigee/scroll"])

        val restored = registry.resolve(choices, design = ViewBuiltinsPlugin.DESIGN).associate { it.codec.name to it.id }
        assertEquals(defaults, restored)
    }

    @Test
    fun hostLiveSelectDesignSwitchesMaterial3RetroAndRestoresAndroidView() {
        val choices = allBuiltinChoices()
        val engine = FakeCardsViewEngine(choices)
        val registry = createCardsViewRegistry()
        val replay = ViewSurfaceReplay(engine, registry)
        val host = PerigeeViewHost(engine, replay.textPort, registry, surface = 1)
        var stateChanges = 0
        host.addStateListener { stateChanges += 1 }

        assertEquals(
            ViewBuiltinsPlugin.BUTTON,
            host.activeBindings.first { it.codec.name == "@perigee/button" }.id,
        )
        assertEquals(
            ViewBuiltinsPlugin.VIEW,
            host.activeBindings.first { it.codec.name == "@perigee/view" }.id,
        )

        host.selectDesign(design = Material3ViewPlugin.DESIGN)
        assertEquals(1, stateChanges)
        assertEquals(
            Material3ViewPlugin.BUTTON,
            host.activeBindings.first { it.codec.name == "@perigee/button" }.id,
        )
        assertEquals(
            Material3ViewPlugin.VIEW,
            host.activeBindings.first { it.codec.name == "@perigee/view" }.id,
        )
        assertEquals(
            Material3ViewPlugin.SWITCH,
            host.activeBindings.first { it.codec.name == "@perigee/switch" }.id,
        )
        assertEquals(
            Material3ViewPlugin.SLIDER,
            host.activeBindings.first { it.codec.name == "@perigee/slider" }.id,
        )

        host.selectDesign(design = RetroViewPlugin.DESIGN)
        assertEquals(2, stateChanges)
        assertEquals(
            RetroViewPlugin.BUTTON,
            host.activeBindings.first { it.codec.name == "@perigee/button" }.id,
        )
        assertEquals(
            RetroViewPlugin.PANEL,
            host.activeBindings.first { it.codec.name == "@perigee/view" }.id,
        )
        assertEquals(
            RetroViewPlugin.SWITCH,
            host.activeBindings.first { it.codec.name == "@perigee/switch" }.id,
        )
        assertEquals(
            RetroViewPlugin.SLIDER,
            host.activeBindings.first { it.codec.name == "@perigee/slider" }.id,
        )

        host.selectDesign(design = ViewBuiltinsPlugin.DESIGN)
        assertEquals(3, stateChanges)
        assertEquals(
            ViewBuiltinsPlugin.BUTTON,
            host.activeBindings.first { it.codec.name == "@perigee/button" }.id,
        )
        assertEquals(
            ViewBuiltinsPlugin.VIEW,
            host.activeBindings.first { it.codec.name == "@perigee/view" }.id,
        )

        host.dispose()
    }

    @Test
    fun paletteOnlySwitchInvalidatesWithZeroRelayouts() {
        val choices = allBuiltinChoices()
        val engine = FakeCardsViewEngine(choices)
        val registry = createCardsViewRegistry()
        val replay = ViewSurfaceReplay(engine, registry)
        replay.attach(testEnvironment(), ViewPalette.Light)
        val target = engine.lastTarget

        replay.deliver(
            ToRenderer.Snapshot(
                target = target,
                revision = 1L,
                environment = 1L,
                nodes = listOf(
                    NodeRecord(1L, kind = 1, parent = null, props = emptyMap(), binding = Binding.None, rect = PxRect(0, 0, 400, 800), content = null),
                    NodeRecord(2L, kind = 2, parent = 1L, props = mapOf(1 to PropValue.Str("Cards")), binding = Binding.None, rect = PxRect(16, 16, 120, 28), content = null),
                    NodeRecord(3L, kind = 3, parent = 1L, props = mapOf(1 to PropValue.Str("Add")), binding = Binding(1, 1), rect = PxRect(280, 16, 88, 48), content = null),
                ),
            ),
        )

        val relayoutsBefore = replay.relayoutCount
        replay.applyPaletteOnly(ViewPalette.Dark)
        assertEquals(relayoutsBefore, replay.relayoutCount, "palette switch must trigger zero relayouts")
        assertTrue(replay.paletteInvalidateCount >= 3L)
        assertEquals(ViewPalette.Dark, replay.palette)
        replay.detach()
    }

    @Test
    fun evaluateViewA11yAuditChecksHeadingsLabelsTouchTargetsAndTextStats() {
        val stats = ViewTextPortStats(measureCalls = 42L, cacheHits = 80L, drawReuses = 75L)
        val passing = evaluateViewA11yAudit(
            nodes = listOf(
                ViewA11yAuditNode("Cards", isHeading = true, isClickable = false, widthDp = 240f, heightDp = 28f),
                ViewA11yAuditNode("Count: 0", isHeading = false, isClickable = false, widthDp = 64f, heightDp = 20f),
                ViewA11yAuditNode("Add", isHeading = false, isClickable = true, widthDp = 72f, heightDp = 48f),
                ViewA11yAuditNode("Card 1, First card body", isHeading = false, isClickable = true, widthDp = 360f, heightDp = 76f),
            ),
            textStats = stats,
        )
        assertTrue(passing.passed)
        assertEquals(1, passing.headingCount)
        assertEquals(4, passing.labeledCount)
        assertEquals(2, passing.clickableCount)
        assertEquals(0, passing.unlabeledInteractiveCount)
        assertEquals(0, passing.undersizedInteractiveCount)
        assertEquals(48f, passing.minInteractiveDp)
        assertEquals(
            "VIEW_AUDIT: headings=1 labeled=4 clickable=2 unlabeled=0 undersized=0 min_dp=48 draw_reuses=75 pass=true measure_calls=42 cache_hits=80",
            passing.formatLog(),
        )

        val failing = evaluateViewA11yAudit(
            nodes = listOf(
                ViewA11yAuditNode(null, isHeading = false, isClickable = true, widthDp = 60f, heightDp = 40f),
                ViewA11yAuditNode("Clear", isHeading = false, isClickable = true, widthDp = 60f, heightDp = 44f),
            ),
            textStats = ViewTextPortStats(measureCalls = 10L, cacheHits = 10L, drawReuses = 10L),
        )
        assertFalse(failing.passed)
        assertEquals(0, failing.headingCount)
        assertEquals(1, failing.labeledCount)
        assertEquals(2, failing.clickableCount)
        assertEquals(1, failing.unlabeledInteractiveCount)
        assertEquals(2, failing.undersizedInteractiveCount)
        assertEquals(40f, failing.minInteractiveDp)
        assertTrue(failing.formatLog().contains("pass=false"))
    }

    @Test
    fun feedGeneratesEditReorderAndBulkWorkloads() {
        val sample = List(5) { idx -> Card(idx + 1, "Title ${idx + 1}", "Body ${idx + 1}") }
        val feed = Feed(sample)
        assertEquals(5, feed.size)

        val edit = feed.update("edit")
        assertEquals("edit", edit.input["op"])
        assertEquals(1, edit.input["seq"])

        val reorder = feed.update("reorder")
        assertEquals("reorder", reorder.input["op"])
        assertEquals(5, reorder.input["from"])
        assertEquals(1, reorder.input["to"])
        assertEquals("Title 5", reorder.value)

        val bulk = feed.update("bulk")
        assertTrue(bulk.input.containsKey("cards"))
    }
}

private fun testEnvironment(): Environment = Environment(
    width = 400,
    height = 800,
    insets = Edges(0, 0, 0, 0),
    density = 2f,
    fontScale = 1f,
    locale = "en",
    rtl = false,
    contrast = Contrast.Standard,
    reducedMotion = false,
    reducedTransparency = false,
    differentiateWithoutColor = false,
    fontRevision = 0,
    themeRevision = 0,
    metrics = Metrics(1, emptyMap()),
)

private class FakeCardsViewEngine(
    override val components: List<ComponentChoice>,
) : PerigeeEngine {
    private var nextMountGen = 1
    private var nextAttachment = 1L
    var lastTarget: Target = Target(1, 1, 1L)
        private set

    override fun loadBundle(targeting: Map<String, String>): String = "cards-view-test"

    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean): MountId =
        MountId(surface, nextMountGen++)

    override fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>) = Unit

    override fun updateInput(mount: MountId, value: Any?) = Unit

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val target = Target(mount.surface, mount.generation, nextAttachment++)
        lastTarget = target
        return object : Attachment {
            override val target: Target = target
            override fun environment(revision: Long, environment: Environment) = Unit
            override fun event(
                node: Long,
                bindingGeneration: Int,
                observed: Long,
                sequence: Long,
                payload: EventPayload,
            ) = Unit
            override fun islandReport(
                node: Long,
                environment: Long,
                measureRev: Long,
                sequence: Long,
                widthPx: Int,
                heightPx: Int,
            ) = Unit
            override fun ack(revision: Long) = Unit
            override fun resync(seen: Long) = Unit
            override fun confirmHealthy(seen: Long) = Unit
            override fun detach() = Unit
        }
    }

    override fun dispose(mount: MountId) = Unit
    override fun addListener(listener: MountListener) = Unit
    override fun removeListener(listener: MountListener) = Unit
    override fun close() = Unit
}
