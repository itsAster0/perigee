package dev.perigee.tracker

import android.content.ComponentCallbacks2
import dev.perigee.api.Attachment
import dev.perigee.api.ComponentChoice
import dev.perigee.api.Contrast
import dev.perigee.api.Edges
import dev.perigee.api.Environment
import dev.perigee.api.ErrorCode
import dev.perigee.api.EventDispatcher
import dev.perigee.api.EventPayload
import dev.perigee.api.MemoryPressure
import dev.perigee.api.MessageListener
import dev.perigee.api.Metrics
import dev.perigee.api.MountEvent
import dev.perigee.api.MountEventKind
import dev.perigee.api.MountId
import dev.perigee.api.MountListener
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.api.RichText
import dev.perigee.api.Target
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ScreenProps
import dev.perigee.builtins.generated.TabsProps
import dev.perigee.builtins.generated.TextProps
import dev.perigee.compose.AndroidNativeBridge
import dev.perigee.compose.SurfaceProblem
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertSame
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
            automationEnabled = true,
        )

        // Mounting through grantingEngine applies user grants atomically on surface 1.
        val mounted = controller.grantingEngine.mount(1, testEnv(), controller.mountInput())
        assertEquals(MountId(1, 1), mounted)
        assertEquals(listOf(1 to listOf("tracker.read", "tracker.write")), engine.surfaceGrants)
        assertEquals(0, engine.updatedInputs.size)
        assertEquals(controller.mountInput(), engine.initialInput)

        // Switching accounts retires session 0, advances session to 1, and remounts with student-b.
        val remountedInputs = ArrayList<Map<String, Any>>()
        val accountOutcome = controller.handleCommand(
            "account:student-b",
            onRemount = { remountedInputs += it },
        )
        assertEquals("account:student-b:session=1", accountOutcome)
        assertEquals(listOf(0L), engine.retiredSessions)
        assertEquals("student-b", controller.currentAccount)
        assertEquals(1L, controller.currentSession)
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
    fun releaseEntryPointsIgnoreLaunchAndIntentAutomationInputs() {
        val releaseConfig = resolveTrackerLaunchConfig(
            automationEnabled = false,
            intentAccount = "student-b",
            intentGrants = "tracker.read,admin.override",
            restored = null,
        )
        assertEquals(DEFAULT_TRACKER_ACCOUNT, releaseConfig.account)
        assertEquals(DEFAULT_TRACKER_GRANTS, releaseConfig.grants)
        assertEquals(0, releaseConfig.grantRevision)
        assertFalse(releaseConfig.automationEnabled)

        val debugConfig = resolveTrackerLaunchConfig(
            automationEnabled = true,
            intentAccount = "student-b",
            intentGrants = "tracker.read",
            restored = null,
        )
        assertEquals("student-b", debugConfig.account)
        assertEquals(listOf("tracker.read"), debugConfig.grants)
        assertTrue(debugConfig.automationEnabled)

        val engine = FakeTrackerEngine()
        val harness = createSessionHarness(
            config = releaseConfig,
            engineFactory = { engine },
        )
        harness.session.startIfNeeded()
        harness.runPendingAsync()

        var remounts = 0
        var inputUpdates = 0
        var audits = 0
        val controller = assertNotNull(harness.session.activeController)
        for (cmd in listOf(
            "account:student-b",
            "revoke:tracker.write",
            "grants:",
            "memory:critical",
            "a11y_audit",
        )) {
            assertEquals(
                "ignored:release",
                controller.handleCommand(
                    command = cmd,
                    onRemount = { remounts += 1 },
                    onUpdateInput = { inputUpdates += 1 },
                    onA11yAudit = { audits += 1; "TRACKER_AUDIT: ran" },
                ),
            )
            assertEquals(
                "ignored:release",
                harness.session.handleCommand(cmd) { audits += 1; "TRACKER_AUDIT: ran" },
            )
        }

        assertEquals(DEFAULT_TRACKER_ACCOUNT, controller.currentAccount)
        assertEquals(DEFAULT_TRACKER_GRANTS, controller.currentGrants)
        assertEquals(0L, controller.currentSession)
        assertTrue(engine.retiredSessions.isEmpty())
        assertTrue(engine.revokedGrants.isEmpty())
        assertTrue(engine.memoryPressures.isEmpty())
        assertEquals(0, remounts)
        assertEquals(0, inputUpdates)
        assertEquals(0, audits)
    }

    @Test
    fun rotationRetainsEngineRepositoryNoteAndRouteWithoutClosingEngine() {
        val engine = FakeTrackerEngine()
        val harness = createSessionHarness(
            config = resolveTrackerLaunchConfig(
                automationEnabled = true,
                intentAccount = "student-a",
                intentGrants = null,
            ),
            engineFactory = { engine },
        )
        val activity1 = Any()
        harness.session.onActivityCreated(activity1)
        harness.session.onActivityStarted(activity1)
        harness.session.startIfNeeded()
        harness.runPendingAsync()

        val initialSurface = assertNotNull(harness.lastSurface)
        assertSame(engine, harness.session.activeEngine)
        assertEquals(1, harness.bridge.trackedActivityCount)

        // Confirm usable initial overview frame, then simulate confirmed note edit & route navigation.
        initialSurface.renderedProps = usableDetailProps("Note: Bring lab notebook")
        initialSurface.presented = 1L
        assertTrue(harness.session.confirmPresentationIfUsable(initialSurface))
        assertEquals(1, initialSurface.confirmHealthyCalls)

        engine.repositoryNotes["student-a:cs204"] = "Bring lab notebook"
        engine.activeRoute = "detail"

        // Rotate: Activity 1 stops & destroys, Activity 2 creates & starts with the SAME retained session.
        val activity2 = Any()
        harness.session.onActivityStopped(activity1)
        harness.session.onActivityDestroyed(activity1)
        assertFalse(engine.closed, "Rotation must not close the engine owning the repository")
        assertEquals(0, engine.closeCount)
        assertFalse(initialSurface.disposed, "Rotation must not dispose the live surface mount")
        assertFalse(harness.nativeHost.isTornDown)
        assertFalse(harness.dispatcher.closed)

        harness.session.onActivityCreated(activity2)
        harness.session.onActivityStarted(activity2)
        harness.session.startIfNeeded()
        assertEquals(1, harness.engineCreations, "Rotation must reuse the retained engine")
        assertEquals(1, harness.bridge.trackedActivityCount)

        // Repository note, account, and route all survive rotation.
        assertEquals("student-a", harness.session.activeController?.currentAccount)
        assertEquals("Bring lab notebook", engine.repositoryNotes["student-a:cs204"])
        assertEquals("detail", engine.activeRoute)

        // New Activity attachment re-presents the detail route and confirms health on the new attachment.
        initialSurface.presented = 0L
        assertFalse(harness.session.confirmPresentationIfUsable(initialSurface))
        initialSurface.presented = 1L
        assertTrue(harness.session.confirmPresentationIfUsable(initialSurface))
        assertEquals(2, initialSurface.confirmHealthyCalls)

        // Permanent finish (ViewModel.onCleared) releases everything once.
        harness.session.onActivityStopped(activity2)
        harness.session.onActivityDestroyed(activity2)
        harness.session.close()
        assertTrue(initialSurface.disposed)
        assertTrue(engine.closed)
        assertEquals(1, engine.closeCount)
        assertTrue(harness.nativeHost.isTornDown)
        assertTrue(harness.dispatcher.closed)
    }

    @Test
    fun rotationDuringAsyncStartupReusesInFlightEngineAndCloseCancelsLateEngine() {
        val engine = FakeTrackerEngine()
        val harness = createSessionHarness(
            config = resolveTrackerLaunchConfig(automationEnabled = false, null, null),
            engineFactory = { engine },
        )
        val act1 = Any()
        val act2 = Any()
        harness.session.onActivityCreated(act1)
        harness.session.startIfNeeded()

        // Rotate before background startup finishes.
        harness.session.onActivityDestroyed(act1)
        harness.session.onActivityCreated(act2)
        harness.session.startIfNeeded()
        harness.runPendingAsync()

        assertEquals(1, harness.engineCreations)
        assertFalse(engine.closed)
        assertNotNull(harness.session.surface)

        // Now verify closing before async startup completes closes the late engine immediately.
        val lateEngine = FakeTrackerEngine()
        val closedHarness = createSessionHarness(
            config = resolveTrackerLaunchConfig(automationEnabled = false, null, null),
            engineFactory = { lateEngine },
        )
        closedHarness.session.startIfNeeded()
        closedHarness.session.close()
        closedHarness.runPendingAsync()

        assertTrue(lateEngine.closed)
        assertNull(closedHarness.session.surface)
    }

    @Test
    fun presentationConfirmationRequiresDrawnUsableRootAndRejectsSpinnerOrFallback() {
        val harness = createSessionHarness(
            config = resolveTrackerLaunchConfig(automationEnabled = false, null, null),
            engineFactory = { FakeTrackerEngine() },
        )
        harness.session.startIfNeeded()
        harness.runPendingAsync()

        val surface = assertNotNull(harness.lastSurface)

        // Drawn == 0 (not presented yet).
        surface.renderedProps = usableOverviewProps()
        surface.presented = 0L
        assertFalse(harness.session.confirmPresentationIfUsable(surface))
        assertEquals(0, surface.confirmHealthyCalls)

        // Drawn > 0 but only a spinner / loading label (no Tabs/Screen).
        surface.presented = 1L
        surface.renderedProps = listOf(TextProps(text = RichText("Loading courses...")))
        assertFalse(harness.session.confirmPresentationIfUsable(surface))
        assertEquals(0, surface.confirmHealthyCalls)

        // Drawn > 0 with an active surface problem (failed-root fallback).
        surface.renderedProps = usableOverviewProps()
        surface.problem = SurfaceProblem("renderer", "failed")
        assertFalse(harness.session.confirmPresentationIfUsable(surface))
        assertEquals(0, surface.confirmHealthyCalls)

        // Usable drawn Overview clears the problem check, confirms health once, and cancels timeout.
        surface.problem = null
        assertTrue(harness.session.confirmPresentationIfUsable(surface))
        assertEquals(1, surface.confirmHealthyCalls)
        assertFalse(harness.session.confirmPresentationIfUsable(surface), "Duplicate confirm on same attachment is a no-op")
        assertEquals(1, surface.confirmHealthyCalls)

        // Firing any stale scheduled timers after confirmation does not fail the healthy session.
        harness.fireScheduledTimers()
        assertNull(harness.session.problem)

        // Also validate revoked overview, detail, and account trees as usable roots.
        assertTrue(isTrackerUsable { check -> usableRevokedOverviewProps().any(check) })
        assertTrue(isTrackerUsable { check -> usableDetailProps("Note: Ready").any(check) })
        assertTrue(isTrackerUsable { check -> usableAccountProps().any(check) })
        assertFalse(isTrackerUsable { check -> listOf(TabsProps("Courses", "Courses|Account")).any(check) })
    }

    @Test
    fun silentEngineOverdueTimeoutTriggersIndependentRecovery() {
        val harness = createSessionHarness(
            config = resolveTrackerLaunchConfig(automationEnabled = false, null, null),
            engineFactory = { FakeTrackerEngine() },
        )
        val recoveryEvents = ArrayList<SurfaceProblem?>()
        harness.session.attachRecoveryListener { recoveryEvents += it }
        harness.session.startIfNeeded()
        harness.runPendingAsync()

        val surface = assertNotNull(harness.lastSurface)
        assertNull(harness.session.problem)

        // Engine never presents a usable frame before the overdue deadline.
        harness.fireScheduledTimers()

        val problem = assertNotNull(harness.session.problem)
        assertEquals("timeout", problem.code)
        assertTrue(surface.disposed, "Timed-out surface must be disposed")
        assertNull(harness.session.surface)
        assertEquals(listOf<SurfaceProblem?>(problem), recoveryEvents)
        assertTrue(harness.session.canRetry)
    }

    @Test
    fun terminalFailureOffersBoundedRetryRejectsIncompatibleAndSupportsIndependentClose() {
        val engines = ArrayList<FakeTrackerEngine>()
        val harness = createSessionHarness(
            config = resolveTrackerLaunchConfig(
                automationEnabled = true,
                intentAccount = "student-b",
                intentGrants = "tracker.read",
            ),
            engineFactory = { FakeTrackerEngine().also { engines += it } },
        )
        val recoveryEvents = ArrayList<SurfaceProblem?>()
        harness.session.attachRecoveryListener { recoveryEvents += it }
        harness.session.startIfNeeded()
        harness.runPendingAsync()

        val firstSurface = assertNotNull(harness.lastSurface)
        assertEquals(1, engines.size)

        // Terminal failure arrives on the live surface.
        firstSurface.problem = SurfaceProblem("panicked", "raw internal stack")
        firstSurface.emitMountEvent(
            MountEvent(
                mount = assertNotNull(firstSurface.mount),
                kind = MountEventKind.Failed,
                code = "panicked",
                message = "raw internal stack",
            ),
        )

        assertEquals("panicked", harness.session.problem?.code)
        assertTrue(firstSurface.disposed)
        assertNull(harness.session.surface)
        assertTrue(harness.session.canRetry)
        assertEquals("panicked", recoveryEvents.last()?.code)

        // Rotating while in recovery preserves the active problem and does not restart automatically.
        val actAfterRotate = Any()
        harness.session.onActivityCreated(actAfterRotate)
        harness.session.startIfNeeded()
        assertEquals(1, engines.size)
        assertEquals("panicked", harness.session.problem?.code)

        // First retry starts a fresh engine and preserves account & grants.
        harness.session.retry()
        harness.runPendingAsync()
        assertEquals(2, engines.size)
        assertTrue(engines[0].closed)
        assertNull(harness.session.problem)
        assertNull(recoveryEvents.last())
        assertEquals("student-b", harness.session.activeController?.currentAccount)
        assertEquals(listOf("tracker.read"), harness.session.activeController?.currentGrants)

        // Same failure recurring before healthy confirmation disables further retries; only Close remains.
        harness.session.fail(SurfaceProblem("panicked", "again"))
        assertEquals("panicked", harness.session.problem?.code)
        assertFalse(harness.session.canRetry, "Same recurring failure must not allow infinite retry")

        // Terminal close works independently of the failed surface.
        var finished = false
        harness.session.close()
        finished = true
        assertTrue(finished)
        assertTrue(harness.session.isClosed)
        assertTrue(engines[1].closed)
        assertTrue(harness.nativeHost.isTornDown)
        assertTrue(harness.dispatcher.closed)

        // Incompatible bundle failure is never retryable.
        val incompatibleHarness = createSessionHarness(
            config = resolveTrackerLaunchConfig(automationEnabled = false, null, null),
            engineFactory = {
                FakeTrackerEngine(loadFailure = PerigeeException(ErrorCode.Incompatible, "bad format"))
            },
        )
        incompatibleHarness.session.startIfNeeded()
        incompatibleHarness.runPendingAsync()
        assertEquals("incompatible", incompatibleHarness.session.problem?.code)
        assertFalse(incompatibleHarness.session.canRetry)
    }

    @Test
    fun savedStateValidatesAndRestoresAccountAndGrantsAcrossProcessDeath() {
        // Corrupt/unknown version is rejected cleanly.
        assertNull(
            TrackerSavedState.restore(
                version = 99,
                account = "student-b",
                grants = listOf("tracker.read"),
                grantRevision = 3,
            ),
        )

        // Disallowed grants, invalid account characters, and negative revision are sanitized.
        val sanitized = assertNotNull(
            TrackerSavedState.restore(
                version = TrackerSavedState.CURRENT_VERSION,
                account = "bad\naccount",
                grants = listOf("tracker.read", "admin.all", "tracker.read"),
                grantRevision = -7,
            ),
        )
        assertEquals(DEFAULT_TRACKER_ACCOUNT, sanitized.account)
        assertEquals(listOf("tracker.read"), sanitized.grants)
        assertEquals(0, sanitized.grantRevision)

        // Explicit empty grant list preserves revoked access instead of re-granting defaults.
        val revoked = assertNotNull(
            TrackerSavedState.restore(
                version = TrackerSavedState.CURRENT_VERSION,
                account = "student-b",
                grants = emptyList(),
                grantRevision = 4,
            ),
        )
        assertEquals("student-b", revoked.account)
        assertEquals(emptyList(), revoked.grants)
        assertEquals(4, revoked.grantRevision)

        // Full round-trip: mutate session state, snapshot saved state, simulate process death in release mode.
        val firstHarness = createSessionHarness(
            config = resolveTrackerLaunchConfig(automationEnabled = true, null, null),
            engineFactory = { FakeTrackerEngine() },
        )
        firstHarness.session.startIfNeeded()
        firstHarness.runPendingAsync()
        assertEquals("account:student-b:session=1", firstHarness.session.handleCommand("account:student-b"))
        assertEquals("revoked:tracker.write", firstHarness.session.handleCommand("revoke:tracker.write"))

        val saved = firstHarness.session.snapshotSavedState()
        assertEquals("student-b", saved.account)
        assertEquals(listOf("tracker.read"), saved.grants)
        assertEquals(2, saved.grantRevision)

        // Process dies and restarts in release mode with hostile launch extras; validated saved state wins.
        val restored = assertNotNull(
            TrackerSavedState.restore(saved.version, saved.account, saved.grants, saved.grantRevision),
        )
        val restoredConfig = resolveTrackerLaunchConfig(
            automationEnabled = false,
            intentAccount = "hostile-account",
            intentGrants = "tracker.read,tracker.write",
            restored = restored,
        )
        assertEquals("student-b", restoredConfig.account)
        assertEquals(listOf("tracker.read"), restoredConfig.grants)
        assertEquals(2, restoredConfig.grantRevision)
        assertFalse(restoredConfig.automationEnabled)

        val restoredEngine = FakeTrackerEngine()
        val secondHarness = createSessionHarness(
            config = restoredConfig,
            engineFactory = { restoredEngine },
        )
        secondHarness.session.startIfNeeded()
        secondHarness.runPendingAsync()

        val controller = assertNotNull(secondHarness.session.activeController)
        assertEquals("student-b", controller.currentAccount)
        assertEquals(listOf("tracker.read"), controller.currentGrants)
        assertEquals(2, controller.grantRevision)
        assertEquals(0L, controller.currentSession, "Fresh process starts with a fresh engine session")

        val mountId = controller.grantingEngine.mount(1, testEnv(), controller.mountInput())
        assertEquals(MountId(1, 1), mountId)
        assertEquals(listOf(1 to listOf("tracker.read")), restoredEngine.surfaceGrants)
        assertEquals(mapOf("account" to "student-b", "grant_rev" to 2), restoredEngine.initialInput)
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

private fun usableOverviewProps(): List<Any> = listOf(
    TabsProps(selected = "Courses", labels = "Courses|Account"),
    ScreenProps(routeId = "overview:1"),
    TextProps(text = RichText("Course Attendance")),
    ButtonProps(label = "Refresh"),
)

private fun usableRevokedOverviewProps(): List<Any> = listOf(
    TabsProps(selected = "Courses", labels = "Courses|Account"),
    ScreenProps(routeId = "overview:1"),
    TextProps(text = RichText("Course Attendance")),
    TextProps(text = RichText("[Revoked] Attendance access unavailable")),
)

private fun usableDetailProps(noteLine: String): List<Any> = listOf(
    TabsProps(selected = "Courses", labels = "Courses|Account"),
    ScreenProps(routeId = "detail:2"),
    ButtonProps(label = "Back"),
    TextProps(text = RichText(noteLine)),
)

private fun usableAccountProps(): List<Any> = listOf(
    TabsProps(selected = "Account", labels = "Courses|Account"),
    ScreenProps(routeId = "account"),
    TextProps(text = RichText("Account & Permissions")),
    ButtonProps(label = "Sync courses now"),
)

private class CloseableTestDispatcher : EventDispatcher, AutoCloseable {
    var closed = false
    override fun dispatch(block: () -> Unit) {
        if (!closed) block()
    }
    override fun close() {
        closed = true
    }
}

private class TestScheduler : TrackerScheduler {
    private val scheduled = ArrayList<ScheduledWork>()

    private class ScheduledWork(val work: () -> Unit) : AutoCloseable {
        var cancelled = false
        override fun close() {
            cancelled = true
        }
    }

    override fun post(work: () -> Unit) {
        work()
    }

    override fun schedule(delayMs: Long, work: () -> Unit): AutoCloseable {
        val entry = ScheduledWork(work)
        scheduled += entry
        return entry
    }

    fun fireAll() {
        val pending = scheduled.toList()
        scheduled.clear()
        for (entry in pending) {
            if (!entry.cancelled) entry.work()
        }
    }
}

private class FakeTrackerSurface(
    override val mount: MountId? = MountId(1, 1),
    private val onEvent: (MountEvent) -> Unit,
) : TrackerSurfaceHandle {
    override var presented: Long = 0L
    override var problem: SurfaceProblem? = null
    var renderedProps: List<Any> = emptyList()
    var confirmHealthyCalls: Int = 0
    var disposed: Boolean = false
    val inputUpdates = ArrayList<Any?>()

    override fun shows(check: (props: Any) -> Boolean): Boolean = renderedProps.any(check)

    override fun updateInput(value: Any?) {
        inputUpdates += value
    }

    override fun confirmHealthy() {
        confirmHealthyCalls += 1
    }

    override fun dispose() {
        disposed = true
    }

    fun emitMountEvent(event: MountEvent) {
        onEvent(event)
    }
}

private class SessionHarness(
    val session: TrackerSession,
    val nativeHost: NativeIntegrationHost,
    val bridge: AndroidNativeBridge,
    val dispatcher: CloseableTestDispatcher,
    private val scheduler: TestScheduler,
    private val pendingAsync: ArrayDeque<() -> Unit>,
    val surfaceHolder: () -> FakeTrackerSurface?,
    val engineCreationCount: () -> Int,
) {
    val lastSurface: FakeTrackerSurface? get() = surfaceHolder()
    val engineCreations: Int get() = engineCreationCount()

    fun runPendingAsync() {
        while (pendingAsync.isNotEmpty()) pendingAsync.removeFirst()()
    }

    fun fireScheduledTimers() {
        scheduler.fireAll()
    }
}

private fun createSessionHarness(
    config: TrackerLaunchConfig,
    engineFactory: () -> FakeTrackerEngine,
): SessionHarness {
    val dispatcher = CloseableTestDispatcher()
    val nativeHost = NativeIntegrationHost.create(
        platform = "android",
        plugins = emptyList(),
        acceptedRequirements = emptySet(),
        dispatcher = dispatcher,
    )
    val bridge = AndroidNativeBridge(nativeHost)
    val scheduler = TestScheduler()
    val pendingAsync = ArrayDeque<() -> Unit>()
    var lastSurface: FakeTrackerSurface? = null
    var engineCreations = 0
    var nextGen = 1

    val session = TrackerSession(
        config = config,
        bridge = bridge,
        dispatcher = dispatcher,
        scheduler = scheduler,
        runAsync = { work -> pendingAsync += work },
        createEngine = {
            engineCreations += 1
            engineFactory()
        },
        createSurface = { _, surfaceId, _, onEvent ->
            FakeTrackerSurface(mount = MountId(surfaceId, nextGen++), onEvent = onEvent).also {
                lastSurface = it
            }
        },
    )

    return SessionHarness(
        session = session,
        nativeHost = nativeHost,
        bridge = bridge,
        dispatcher = dispatcher,
        scheduler = scheduler,
        pendingAsync = pendingAsync,
        surfaceHolder = { lastSurface },
        engineCreationCount = { engineCreations },
    )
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

private class FakeTrackerEngine(
    private val loadFailure: Throwable? = null,
) : PerigeeEngine {
    override val components: List<ComponentChoice> = emptyList()
    val surfaceGrants = ArrayList<Pair<Int, List<String>>>()
    val revokedGrants = ArrayList<String>()
    val retiredSessions = ArrayList<Long>()
    val memoryPressures = ArrayList<MemoryPressure>()
    val updatedInputs = ArrayList<Pair<MountId, Any?>>()
    val repositoryNotes = LinkedHashMap<String, String>()
    var activeRoute: String = "overview"
    var closed: Boolean = false
        private set
    var closeCount: Int = 0
        private set
    private var nextMountGen = 1
    private var nextAttachment = 1L

    override fun loadBundle(targeting: Map<String, String>): String {
        loadFailure?.let { throw it }
        return "tracker-hash"
    }

    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean): MountId =
        MountId(surface, nextMountGen++)

    var initialInput: Any? = null
    override fun mountWithGrants(surface: Int, environment: Environment, input: Any?, headless: Boolean, grants: List<String>): MountId {
        surfaceGrants += surface to grants
        initialInput = input
        return mount(surface, environment, input, headless)
    }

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
    override fun close() {
        closed = true
        closeCount += 1
    }
}
