package dev.perigee.tracker

import android.content.ComponentCallbacks2
import dev.perigee.api.Attachment
import dev.perigee.api.ComponentChoice
import dev.perigee.api.Contrast
import dev.perigee.api.ControlKind
import dev.perigee.api.Edges
import dev.perigee.api.Environment
import dev.perigee.api.EventDispatcher
import dev.perigee.api.EventPayload
import dev.perigee.api.MemoryPressure
import dev.perigee.api.MessageListener
import dev.perigee.api.Metrics
import dev.perigee.api.MountId
import dev.perigee.api.MountListener
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.Target
import dev.perigee.api.ToEngine
import dev.perigee.compose.AndroidNativeBridge
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class TrackerHostTest {
    @Test
    fun parseGrantListHandlesDefaultsCustomAndEmpty() {
        assertEquals(listOf("tracker.read", "tracker.write"), parseGrantList(null))
        assertEquals(emptyList(), parseGrantList(""))
        assertEquals(emptyList(), parseGrantList("   "))
        assertEquals(listOf("tracker.read"), parseGrantList("tracker.read"))
        assertEquals(
            listOf("tracker.read", "tracker.write"),
            parseGrantList(" tracker.read , tracker.write , tracker.read "),
        )
    }

    @Test
    fun grantsSessionRetirementAndMemoryPressureContract() {
        val engine = FakeTrackerEngine()
        val nativeHost = NativeIntegrationHost.create(
            platform = "android",
            plugins = emptyList(),
            acceptedRequirements = emptySet(),
            dispatcher = EventDispatcher { it() },
        )
        val bridge = AndroidNativeBridge(nativeHost)
        bridge.onStartup()

        val controller = TrackerHostController(
            engine = engine,
            bridge = bridge,
            surface = 1,
            initialAccount = "student-a",
            initialGrants = DEFAULT_TRACKER_GRANTS,
        )

        // Mounting through grantingEngine applies user grants immediately on surface 1.
        val mounted = controller.grantingEngine.mount(1, testEnv(), controller.mountInput())
        assertEquals(MountId(1, 1), mounted)
        assertEquals(listOf(1 to listOf("tracker.read", "tracker.write")), engine.surfaceGrants)
        assertEquals(1, engine.updatedInputs.size)

        // Switching accounts retires session 1, advances session to 2, and remounts with student-b.
        val remountedInputs = ArrayList<Map<String, Any>>()
        val accountOutcome = controller.handleCommand(
            "account:student-b",
            onRemount = { remountedInputs += it },
        )
        assertEquals("account:student-b:session=2", accountOutcome)
        assertEquals(listOf(1L), engine.retiredSessions)
        assertEquals("student-b", controller.currentAccount)
        assertEquals(2L, controller.currentSession)
        assertEquals(1, remountedInputs.size)
        assertEquals("student-b", remountedInputs[0]["account"])

        // Revoking a grant forwards to engine.revokeGrant and updates input revision.
        val updatedInputs = ArrayList<Map<String, Any>>()
        val revokeOutcome = controller.handleCommand(
            "revoke:tracker.write",
            onUpdateInput = { updatedInputs += it },
        )
        assertEquals("revoked:tracker.write", revokeOutcome)
        assertEquals(listOf("tracker.write"), engine.revokedGrants)
        assertEquals(listOf("tracker.read"), controller.currentGrants)
        assertEquals(1, updatedInputs.size)

        // Updating grants via `grants:` replaces surface grants.
        val grantsOutcome = controller.handleCommand(
            "grants:tracker.read,tracker.write",
            onUpdateInput = { updatedInputs += it },
        )
        assertEquals("grants:tracker.read,tracker.write", grantsOutcome)
        assertEquals(
            1 to listOf("tracker.read", "tracker.write"),
            engine.surfaceGrants.last(),
        )
        assertEquals(2, updatedInputs.size)

        // Memory pressure commands and Android onTrimMemory both forward to engine.memoryPressure.
        assertEquals("memory:moderate", controller.handleCommand("memory:moderate"))
        assertEquals("memory:critical", controller.handleCommand("memory:critical"))
        @Suppress("DEPRECATION")
        controller.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL)
        assertEquals(
            listOf(MemoryPressure.Moderate, MemoryPressure.Critical, MemoryPressure.Critical),
            engine.memoryPressures,
        )
    }

    @Test
    fun accessibilityAuditEvaluatesHeadingsLabelsAndTouchTargets() {
        val passing = evaluateA11yAudit(
            listOf(
                A11yAuditNode("Course Attendance", isHeading = true, isClickable = false, widthDp = 320f, heightDp = 32f),
                A11yAuditNode("Filter courses", isHeading = false, isClickable = true, widthDp = 320f, heightDp = 56f),
                A11yAuditNode("Refresh", isHeading = false, isClickable = true, widthDp = 96f, heightDp = 48f),
                A11yAuditNode("CS 204 Algorithms, 70% attendance", isHeading = false, isClickable = true, widthDp = 320f, heightDp = 72f),
            ),
        )
        assertTrue(passing.passed)
        assertEquals(1, passing.headingCount)
        assertEquals(4, passing.labeledCount)
        assertEquals(3, passing.clickableCount)
        assertEquals(0, passing.unlabeledInteractiveCount)
        assertEquals(0, passing.undersizedInteractiveCount)
        assertEquals(48f, passing.minInteractiveDp)
        assertEquals(
            "TRACKER_AUDIT: headings=1 labeled=4 clickable=3 unlabeled=0 undersized=0 min_dp=48 pass=true",
            passing.formatLog(),
        )

        val failing = evaluateA11yAudit(
            listOf(
                A11yAuditNode(null, isHeading = false, isClickable = true, widthDp = 32f, heightDp = 32f),
            ),
        )
        assertFalse(failing.passed)
        assertEquals(1, failing.unlabeledInteractiveCount)
        assertEquals(1, failing.undersizedInteractiveCount)
        assertEquals(32f, failing.minInteractiveDp)
    }
}

private fun testEnv(): Environment = Environment(
    width = 400,
    height = 840,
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
    themeRevision = 0,
    metrics = Metrics(1, emptyMap()),
)

private class FakeTrackerEngine : PerigeeEngine {
    override val components: List<ComponentChoice> = emptyList()
    val surfaceGrants = ArrayList<Pair<Int, List<String>>>()
    val revokedGrants = ArrayList<String>()
    val retiredSessions = ArrayList<Long>()
    val memoryPressures = ArrayList<MemoryPressure>()
    val updatedInputs = ArrayList<Pair<MountId, Any?>>()
    private var nextMountGen = 1
    private var nextAttachment = 1L

    override fun loadBundle(targeting: Map<String, String>): String = "tracker-hash"

    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean): MountId =
        MountId(surface, nextMountGen++)

    override fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>) = Unit

    override fun updateInput(mount: MountId, value: Any?) {
        updatedInputs += mount to value
    }

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val target = Target(mount.surface, mount.generation, nextAttachment++)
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

    override fun setSurfaceGrants(surface: Int, grants: List<String>) {
        surfaceGrants += surface to grants
    }

    override fun revokeGrant(grant: String) {
        revokedGrants += grant
    }

    override fun retireSession(session: Long) {
        retiredSessions += session
    }

    override fun memoryPressure(level: MemoryPressure) {
        memoryPressures += level
    }

    override fun addListener(listener: MountListener) = Unit
    override fun removeListener(listener: MountListener) = Unit
    override fun close() = Unit
}
