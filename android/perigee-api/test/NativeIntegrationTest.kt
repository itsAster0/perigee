package dev.perigee.api

import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotEquals
import kotlin.test.assertTrue

class NativeIntegrationTest {
    private class ManualDispatcher : EventDispatcher {
        private val tasks = ArrayDeque<() -> Unit>()

        val pendingCount: Int get() = tasks.size

        override fun dispatch(block: () -> Unit) {
            tasks.addLast(block)
        }

        fun runAll(): Int {
            var count = 0
            while (tasks.isNotEmpty()) {
                tasks.removeFirst().invoke()
                count++
            }
            return count
        }
    }

    private fun plugin(
        id: String,
        platforms: Set<String> = setOf("android"),
        requiresPlugins: Set<String> = emptySet(),
        registerBlock: (NativeRegistrar) -> Unit = {},
    ): NativeIntegrationPlugin = object : NativeIntegrationPlugin {
        override val id: String = id
        override val platforms: Set<String> = platforms
        override val requiresPlugins: Set<String> = requiresPlugins
        override fun register(registrar: NativeRegistrar) = registerBlock(registrar)
    }

    @Test
    fun `host builds with and without an Android-only plugin across platforms`() {
        val perm = NativeRequirement(RequirementKind.Permission, "android.permission.POST_NOTIFICATIONS")
        val entry = NativeRequirement(RequirementKind.ManifestEntry, "dev.perigee.action", "SYNC")
        var registerCalls = 0
        val androidOnly = plugin("@acme/android-sync", platforms = setOf("android")) { r ->
            registerCalls++
            r.requirement(perm)
            r.requirement(entry)
        }

        // Built without the plugin on android.
        val minimal = NativeIntegrationHost.create(
            platform = "android",
            plugins = emptyList(),
            dispatcher = ManualDispatcher(),
        )
        assertFalse(minimal.hasPlugin("@acme/android-sync"))
        assertEquals(emptySet(), minimal.activePlugins)

        // Built with the plugin on android and accepted requirements.
        val onAndroid = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(androidOnly),
            acceptedRequirements = setOf(perm, entry),
            dispatcher = ManualDispatcher(),
        )
        assertEquals(1, registerCalls)
        assertTrue(onAndroid.hasPlugin("@acme/android-sync"))
        assertEquals(setOf("@acme/android-sync"), onAndroid.activePlugins)
        onAndroid.requirePlugin("@acme/android-sync")
        val androidCaps = onAndroid.checkAvailability(
            required = setOf("@acme/android-sync"),
            optional = setOf("@acme/optional"),
        )
        assertEquals(emptySet(), androidCaps.availableOptional)
        assertEquals(setOf("@acme/optional"), androidCaps.missingOptional)

        // Built with the same Android-only plugin on iOS and desktop: skipped cleanly, no requirements needed.
        for (otherPlatform in listOf("ios", "desktop")) {
            val host = NativeIntegrationHost.create(
                platform = otherPlatform,
                plugins = listOf(androidOnly),
                acceptedRequirements = emptySet(),
                dispatcher = ManualDispatcher(),
            )
            assertFalse(host.hasPlugin("@acme/android-sync"))
            assertEquals(emptySet(), host.activePlugins)
            // Optional import falls back cleanly.
            val report = host.checkAvailability(optional = setOf("@acme/android-sync"))
            assertEquals(emptySet(), report.availableOptional)
            assertEquals(setOf("@acme/android-sync"), report.missingOptional)
            // Required import blocks activation.
            val missing = assertFailsWith<NativeIntegrationException> {
                host.checkAvailability(required = setOf("@acme/android-sync"))
            }
            assertEquals(NativeIntegrationError.RequiredPluginMissing, missing.error)
            assertTrue("@acme/android-sync" in missing.message.orEmpty())
            assertTrue(otherPlatform in missing.message.orEmpty())
        }
        assertEquals(1, registerCalls)
    }

    @Test
    fun `missing plugin dependency is rejected naming both plugins`() {
        val consumer = plugin(
            id = "@acme/feature",
            platforms = setOf("android", "ios"),
            requiresPlugins = setOf("@acme/core-bridge"),
        )

        val missing = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(consumer),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.MissingDependency, missing.error)
        assertTrue("@acme/feature" in missing.message.orEmpty())
        assertTrue("@acme/core-bridge" in missing.message.orEmpty())

        // Dependency exists only on android, so activating consumer on ios rejects it.
        val androidOnlyDep = plugin("@acme/core-bridge", platforms = setOf("android"))
        val unsupportedDep = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "ios",
                plugins = listOf(androidOnlyDep, consumer),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.MissingDependency, unsupportedDep.error)
        assertTrue("@acme/feature" in unsupportedDep.message.orEmpty())
        assertTrue("@acme/core-bridge" in unsupportedDep.message.orEmpty())
        assertTrue("ios" in unsupportedDep.message.orEmpty())
    }

    @Test
    fun `duplicate plugin ID and conflicting registrations are rejected naming both plugins`() {
        val first = plugin("@acme/dup")
        val second = plugin("@acme/dup")
        val dupError = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(first, second),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.DuplicatePlugin, dupError.error)
        assertTrue("@acme/dup" in dupError.message.orEmpty())

        // Conflicting receiver channel across plugins.
        val rxA = plugin("@acme/alpha") { r -> r.receiver("app.sync") {} }
        val rxB = plugin("@acme/beta") { r -> r.receiver("app.sync") {} }
        val rxError = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(rxA, rxB),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.ConflictingReceiver, rxError.error)
        assertTrue("@acme/alpha" in rxError.message.orEmpty())
        assertTrue("@acme/beta" in rxError.message.orEmpty())
        assertTrue("app.sync" in rxError.message.orEmpty())

        // Conflicting manifest entry values across plugins.
        val reqA = NativeRequirement(RequirementKind.ManifestEntry, "dev.perigee.scheme", "alpha")
        val reqB = NativeRequirement(RequirementKind.ManifestEntry, "dev.perigee.scheme", "beta")
        val manA = plugin("@acme/one") { r -> r.requirement(reqA) }
        val manB = plugin("@acme/two") { r -> r.requirement(reqB) }
        val manError = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(manA, manB),
                acceptedRequirements = setOf(reqA, reqB),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.ConflictingRequirement, manError.error)
        assertTrue("@acme/one" in manError.message.orEmpty())
        assertTrue("@acme/two" in manError.message.orEmpty())
        assertTrue("dev.perigee.scheme" in manError.message.orEmpty())

        // Identical shared permission requirements across two plugins are allowed when accepted.
        val sharedPerm = NativeRequirement(RequirementKind.Permission, "android.permission.VIBRATE")
        val p1 = plugin("@acme/p1") { r -> r.requirement(sharedPerm) }
        val p2 = plugin("@acme/p2") { r -> r.requirement(sharedPerm) }
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(p1, p2),
            acceptedRequirements = setOf(sharedPerm),
            dispatcher = ManualDispatcher(),
        )
        assertEquals(setOf(sharedPerm), host.requirements)
    }

    @Test
    fun `undeclared or unaccepted manifest and permission requirements are rejected`() {
        val perm = NativeRequirement(RequirementKind.Permission, "android.permission.CAMERA")
        val manifest = NativeRequirement(RequirementKind.ManifestEntry, "dev.perigee.provider", "cam")
        val camPlugin = plugin("@acme/camera") { r ->
            r.requirement(perm)
            r.requirement(manifest)
        }

        val unaccepted = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(camPlugin),
                acceptedRequirements = setOf(perm),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.UnacceptedRequirement, unaccepted.error)
        assertTrue("@acme/camera" in unaccepted.message.orEmpty())
        assertTrue("dev.perigee.provider" in unaccepted.message.orEmpty())
    }

    @Test
    fun `process lifecycle delivers once per transition with idempotent startup and clean teardown`() {
        val seen = mutableListOf<HostLifecycleEvent>()
        val lifecyclePlugin = plugin("@acme/lifecycle") { r ->
            r.appListener { event -> seen += event }
        }
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(lifecyclePlugin),
            dispatcher = ManualDispatcher(),
        )

        assertFalse(host.isStarted)
        assertFalse(host.isTornDown)

        host.onStartup()
        host.onStartup()
        assertTrue(host.isStarted)

        host.onForeground()
        host.onForeground()
        host.onBackground()
        host.onBackground()
        host.onForeground()
        host.onBackground()

        host.onTeardown()
        host.onTeardown()
        assertTrue(host.isTornDown)

        // Transitions after teardown are ignored.
        host.onStartup()
        host.onForeground()
        host.onBackground()

        assertEquals(
            listOf(
                HostLifecycleEvent.Startup,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Background,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Background,
                HostLifecycleEvent.Teardown,
            ),
            seen,
        )
    }

    @Test
    fun `activity recreation cleans up old listeners and prevents duplicate deliveries`() {
        val log = mutableListOf<String>()
        var nextInstance = 0
        val activityPlugin = plugin("@acme/activity") { r ->
            r.activityListener {
                val id = ++nextInstance
                object : ActivityLifecycleListener {
                    override fun onAttach(activityToken: Any) {
                        log += "attach#$id:$activityToken"
                    }

                    override fun onDetach(activityToken: Any) {
                        log += "detach#$id:$activityToken"
                    }
                }
            }
        }
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(activityPlugin),
            dispatcher = ManualDispatcher(),
        )

        val a1 = "activity-1"
        val a2 = "activity-2"
        val a3 = "activity-3"

        host.attachActivity(a1)
        host.attachActivity(a1) // idempotent
        assertEquals(1, host.attachedActivityCount)

        host.detachActivity(a1)
        host.detachActivity(a1) // idempotent
        assertEquals(0, host.attachedActivityCount)

        // Recreate as a2.
        host.attachActivity(a2)
        assertEquals(1, host.attachedActivityCount)

        // Overlapping Android recreation: a3 attaches before a2 finishes detaching.
        host.attachActivity(a3)
        assertEquals(2, host.attachedActivityCount)
        host.detachActivity(a2)
        assertEquals(1, host.attachedActivityCount)

        // Teardown detaches remaining a3 cleanly; subsequent attach is ignored.
        host.onTeardown()
        assertEquals(0, host.attachedActivityCount)
        host.attachActivity("activity-after-teardown")
        assertEquals(0, host.attachedActivityCount)

        assertEquals(
            listOf(
                "attach#1:activity-1",
                "detach#1:activity-1",
                "attach#2:activity-2",
                "attach#3:activity-3",
                "detach#2:activity-2",
                "detach#3:activity-3",
            ),
            log,
        )
    }

    @Test
    fun `events deliver off caller thread via injected dispatcher`() {
        val callerThread = Thread.currentThread().name
        val handlerThread = AtomicReference<String?>(null)
        val received = AtomicReference<NativeEvent?>(null)
        val latch = CountDownLatch(1)

        val executor = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "perigee-test-dispatcher").apply { isDaemon = true }
        }
        try {
            val receiverPlugin = plugin("@acme/receiver") { r ->
                r.receiver("app.private.ping") { event ->
                    handlerThread.set(Thread.currentThread().name)
                    received.set(event)
                    latch.countDown()
                }
            }
            val host = NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(receiverPlugin),
                dispatcher = EventDispatcher { block -> executor.execute(block) },
            )
            val event = NativeEvent(
                channel = "app.private.ping",
                payload = Value.record("seq" to Value.Number(1.0), "ok" to Value.Bool(true)),
            )
            assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(event))
            assertTrue(latch.await(5, TimeUnit.SECONDS))
            assertEquals(event, received.get())
            assertEquals("perigee-test-dispatcher", handlerThread.get())
            assertNotEquals(callerThread, handlerThread.get())
        } finally {
            executor.shutdownNow()
        }
    }

    @Test
    fun `bounded queue, expiry with manual clock, and missing consumer handling`() {
        var now = 100L
        val dispatcher = ManualDispatcher()
        val host = NativeIntegrationHost.create(
            platform = "android",
            dispatcher = dispatcher,
            clockMs = { now },
            maxQueuedEvents = 2,
        )

        val e1 = NativeEvent("headless.sync", Value.Str("first"), expiresAtMs = 150L)
        val e2 = NativeEvent("headless.sync", Value.Str("second"), expiresAtMs = 250L)
        val e3 = NativeEvent("headless.sync", Value.Str("third"), expiresAtMs = 400L)
        val alreadyExpired = NativeEvent("headless.sync", Value.Str("stale"), expiresAtMs = 100L)

        // Already expired at submission time.
        assertEquals(EventDispatchResult.Expired, host.dispatchEvent(alreadyExpired))
        assertEquals(0, host.queuedEventCount)

        // No consumer attached yet: buffers up to maxQueuedEvents.
        assertEquals(EventDispatchResult.Queued, host.dispatchEvent(e1))
        assertEquals(EventDispatchResult.Queued, host.dispatchEvent(e2))
        assertEquals(2, host.queuedEventCount)

        // Queue is full while e1 and e2 are still unexpired.
        assertEquals(EventDispatchResult.QueueFull, host.dispatchEvent(e3))
        assertEquals(2, host.queuedEventCount)

        // Advance clock so e1 expires; submitting e3 prunes e1 and accepts e3.
        now = 150L
        assertEquals(EventDispatchResult.Queued, host.dispatchEvent(e3))
        assertEquals(2, host.queuedEventCount)

        // Advance clock so e2 also expires before a consumer attaches.
        now = 250L
        val delivered = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            delivered += event
            true
        }
        // Flush runs on dispatcher, not synchronously on setEventConsumer caller thread.
        assertTrue(delivered.isEmpty())
        assertEquals(1, dispatcher.pendingCount)

        dispatcher.runAll()
        assertEquals(listOf(e3), delivered)
        assertEquals(0, host.queuedEventCount)

        val stats = host.eventStats()
        assertEquals(1L, stats.delivered)
        assertEquals(3L, stats.expired) // alreadyExpired + e1 + e2
        assertEquals(1L, stats.droppedFull)
        assertEquals(0L, stats.rejected)
    }

    @Test
    fun `consumer detachment, rejection, zero queue, and in-flight expiry are handled cleanly`() {
        var now = 10L
        val dispatcher = ManualDispatcher()
        val host = NativeIntegrationHost.create(
            platform = "android",
            dispatcher = dispatcher,
            clockMs = { now },
            maxQueuedEvents = 0,
        )

        // Zero queue drops immediately when no consumer is present.
        assertEquals(
            EventDispatchResult.QueueFull,
            host.dispatchEvent(NativeEvent("headless.job", Value.Null)),
        )

        // Consumer receives event unless detached before dispatcher runs.
        val oldDelivered = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            oldDelivered += event
            true
        }
        val inFlight = NativeEvent("headless.job", Value.Str("old-context"), expiresAtMs = 50L)
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(inFlight))

        // Context restarts (consumer detaches) before dispatcher executes the task.
        host.setEventConsumer(null)
        dispatcher.runAll()
        assertTrue(oldDelivered.isEmpty())

        // Event expiring while sitting in dispatcher is dropped before consumer runs.
        val newDelivered = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            newDelivered += event
            true
        }
        val expiringInQueue = NativeEvent("headless.job", Value.Str("late"), expiresAtMs = 20L)
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(expiringInQueue))
        now = 20L
        dispatcher.runAll()
        assertTrue(newDelivered.isEmpty())

        // Consumer rejecting an event records rejection cleanly.
        host.setEventConsumer { false }
        assertEquals(
            EventDispatchResult.Dispatched,
            host.dispatchEvent(NativeEvent("headless.job", Value.Bool(false))),
        )
        dispatcher.runAll()
        assertEquals(1L, host.eventStats().rejected)

        // Teardown rejects further events.
        host.onTeardown()
        assertEquals(
            EventDispatchResult.TornDown,
            host.dispatchEvent(NativeEvent("headless.job", Value.Null)),
        )
    }

    @Test
    fun `Value encodes to Protocol host data and rejects non-finite numbers`() {
        val payload = Value.record(
            "null" to Value.Null,
            "flag" to Value.Bool(true),
            "count" to Value.Number(42.5),
            "text" to Value.Str("hello"),
            "items" to Value.list(Value.Number(1.0), Value.Str("two")),
        )
        val encoded = Protocol.encodeData(payload.toData())
        assertTrue(encoded.isNotEmpty())
        assertFailsWith<IllegalArgumentException> { Value.Number(Double.NaN) }
        assertFailsWith<IllegalArgumentException> { Value.Number(Double.POSITIVE_INFINITY) }
    }

    @Test
    fun `receiver events respect in-flight expiry and teardown, and clearQueuedEvents drops stale backlog`() {
        var now = 0L
        val dispatcher = ManualDispatcher()
        val received = mutableListOf<NativeEvent>()
        val rxPlugin = plugin("@acme/rx") { r ->
            r.receiver("app.ping") { event -> received += event }
        }
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(rxPlugin),
            dispatcher = dispatcher,
            clockMs = { now },
            maxQueuedEvents = 4,
        )
        assertEquals(setOf("app.ping"), host.registeredChannels)

        // Event expires while queued in dispatcher before receiver runs.
        val expiring = NativeEvent("app.ping", Value.Str("late"), expiresAtMs = 10L)
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(expiring))
        now = 10L
        dispatcher.runAll()
        assertTrue(received.isEmpty())
        assertEquals(1L, host.eventStats().expired)

        // Backlog cleared before a new context attaches.
        assertEquals(EventDispatchResult.Queued, host.dispatchEvent(NativeEvent("headless.ch", Value.Str("old"))))
        assertEquals(1, host.queuedEventCount)
        assertEquals(1, host.clearQueuedEvents())
        assertEquals(0, host.queuedEventCount)

        // Event in-flight to receiver is dropped if host tears down before dispatcher executes.
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(NativeEvent("app.ping", Value.Str("after-teardown"))))
        host.onTeardown()
        dispatcher.runAll()
        assertTrue(received.isEmpty())
    }

    @Test
    fun `conflicting Receiver requirements and invalid configurations are rejected`() {
        val rxReq = NativeRequirement(RequirementKind.Receiver, "dev.perigee.ACTION_SYNC")
        val a = plugin("@acme/rx-a") { r -> r.requirement(rxReq) }
        val b = plugin("@acme/rx-b") { r -> r.requirement(rxReq) }
        val err = assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(a, b),
                acceptedRequirements = setOf(rxReq),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.ConflictingRequirement, err.error)
        assertTrue("@acme/rx-a" in err.message.orEmpty())
        assertTrue("@acme/rx-b" in err.message.orEmpty())

        assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(platform = " ", dispatcher = ManualDispatcher())
        }.also { assertEquals(NativeIntegrationError.InvalidConfiguration, it.error) }

        assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(platform = "android", dispatcher = ManualDispatcher(), maxQueuedEvents = -1)
        }.also { assertEquals(NativeIntegrationError.InvalidConfiguration, it.error) }
    }

    @Test
    fun `OS permission denial at start, mid-flight revocation, completion, and teardown`() {
        val host = NativeIntegrationHost.create(
            platform = "android",
            dispatcher = ManualDispatcher(),
        )
        val camera = "android.permission.CAMERA"
        val mic = "android.permission.RECORD_AUDIO"

        // Default checker denies all permissions.
        val deniedByDefault = host.startPermissionJob(camera) {}
        assertTrue(deniedByDefault.isFailure)
        val defaultErr = deniedByDefault.exceptionOrNull() as NativeIntegrationException
        assertEquals(NativeIntegrationError.PermissionDenied, defaultErr.error)
        assertEquals(0, host.activePermissionJobCount)

        // Blank permission is denied even with a permissive checker.
        val granted = linkedSetOf(camera, mic)
        host.setPermissionChecker { it in granted }
        val blankErr = host.startPermissionJob("   ") {}.let { result ->
            assertTrue(result.isFailure)
            result.exceptionOrNull() as NativeIntegrationException
        }
        assertEquals(NativeIntegrationError.PermissionDenied, blankErr.error)

        // Start two camera jobs and one mic job.
        var cam1Revokes = 0
        var cam2Revokes = 0
        var micRevokes = 0
        val cam1 = host.startPermissionJob(camera) { cam1Revokes++ }.getOrThrow()
        val cam2 = host.startPermissionJob(camera) { cam2Revokes++ }.getOrThrow()
        val mic1 = host.startPermissionJob(mic) { micRevokes++ }.getOrThrow()
        assertEquals(3, host.activePermissionJobCount)

        // Completing cam2 before revocation prevents its onRevoked callback from firing.
        assertTrue(host.finishPermissionJob(cam2))
        assertFalse(host.finishPermissionJob(cam2))
        assertEquals(2, host.activePermissionJobCount)

        // Revoking camera mid-flight cancels cam1 exactly once and leaves mic1 intact.
        granted.remove(camera)
        assertEquals(1, host.onPermissionRevoked(camera))
        assertEquals(0, host.onPermissionRevoked(camera))
        assertEquals(1, cam1Revokes)
        assertEquals(0, cam2Revokes)
        assertEquals(0, micRevokes)
        assertEquals(1, host.activePermissionJobCount)
        assertFalse(host.finishPermissionJob(cam1))

        // Starting a new camera job now fails with PermissionDenied.
        val deniedAfterRevoke = host.startPermissionJob(camera) {}
        assertTrue(deniedAfterRevoke.isFailure)
        assertEquals(
            NativeIntegrationError.PermissionDenied,
            (deniedAfterRevoke.exceptionOrNull() as NativeIntegrationException).error,
        )

        // Teardown cancels remaining active permission jobs exactly once and blocks new ones.
        host.onTeardown()
        assertEquals(1, micRevokes)
        assertEquals(0, host.activePermissionJobCount)
        assertFalse(host.finishPermissionJob(mic1))
        val deniedAfterTeardown = host.startPermissionJob(mic) {}
        assertTrue(deniedAfterTeardown.isFailure)
        assertEquals(
            NativeIntegrationError.PermissionDenied,
            (deniedAfterTeardown.exceptionOrNull() as NativeIntegrationException).error,
        )
    }

    @Test
    fun `stalled dispatcher bounds deferred consumer and receiver deliveries by count and bytes`() {
        var now = 100L
        val dispatcher = ManualDispatcher()
        val receiverSeen = mutableListOf<NativeEvent>()
        val rxPlugin = plugin("@acme/rx") { r ->
            r.receiver("app.rx") { event -> receiverSeen += event }
        }
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(rxPlugin),
            dispatcher = dispatcher,
            clockMs = { now },
            maxQueuedEvents = 2,
            maxQueuedBytes = 1024,
        )

        val consumerSeen = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            consumerSeen += event
            true
        }

        val c1 = NativeEvent("headless.ch", Value.Str("one"), expiresAtMs = 150L)
        val c2 = NativeEvent("headless.ch", Value.Str("two"), expiresAtMs = 300L)
        val c3 = NativeEvent("headless.ch", Value.Str("three"), expiresAtMs = 300L)
        val r1 = NativeEvent("app.rx", Value.Str("rx"), expiresAtMs = 300L)

        // Installed consumer cannot enqueue unlimited deferred deliveries when dispatcher is stalled.
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(c1))
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(c2))
        assertEquals(EventDispatchResult.QueueFull, host.dispatchEvent(c3))
        assertEquals(EventDispatchResult.QueueFull, host.dispatchEvent(r1))
        assertEquals(2, host.queuedEventCount)
        assertTrue(host.queuedBytes > 0)
        assertEquals(1, dispatcher.pendingCount)

        // Advancing clock past c1's expiry frees its slot and bytes for r1.
        now = 150L
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(r1))
        assertEquals(2, host.queuedEventCount)

        dispatcher.runAll()
        assertEquals(listOf(c2), consumerSeen)
        assertEquals(listOf(r1), receiverSeen)
        assertEquals(0, host.queuedEventCount)
        assertEquals(0, host.queuedBytes)
        val stats = host.eventStats()
        assertEquals(2L, stats.delivered)
        assertEquals(1L, stats.expired)
        assertEquals(2L, stats.droppedFull)
        assertEquals(0, stats.queued)
        assertEquals(0, stats.queuedBytes)

        // Byte cap applies equally to waiting events, consumer deliveries, and receiver deliveries.
        val byteDispatcher = ManualDispatcher()
        val byteReceiverSeen = mutableListOf<NativeEvent>()
        val byteHost = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(plugin("@acme/byte-rx") { r -> r.receiver("app.rx") { byteReceiverSeen += it } }),
            dispatcher = byteDispatcher,
            clockMs = { now },
            maxQueuedEvents = 16,
            maxQueuedBytes = 160,
        )
        val medium = NativeEvent("headless.ch", Value.Str("a".repeat(80)))
        val huge = NativeEvent("headless.ch", Value.Str("b".repeat(200)))

        // Waiting for consumer: enforces byte cap even well below event count cap.
        assertEquals(EventDispatchResult.Queued, byteHost.dispatchEvent(medium))
        assertEquals(EventDispatchResult.QueueFull, byteHost.dispatchEvent(medium))
        assertEquals(EventDispatchResult.QueueFull, byteHost.dispatchEvent(huge))
        assertEquals(1, byteHost.queuedEventCount)
        assertTrue(byteHost.queuedBytes in 1..160)

        // Receiver delivery shares the same retained byte budget while dispatcher is stalled.
        val mediumRx = NativeEvent("app.rx", Value.Str("r".repeat(80)))
        assertEquals(EventDispatchResult.QueueFull, byteHost.dispatchEvent(mediumRx))

        // Install consumer and drain; retained bytes drop to 0 and capacity opens back up.
        val byteConsumerSeen = mutableListOf<NativeEvent>()
        byteHost.setEventConsumer { event ->
            byteConsumerSeen += event
            true
        }
        assertEquals(EventDispatchResult.QueueFull, byteHost.dispatchEvent(medium))
        byteDispatcher.runAll()
        assertEquals(listOf(medium), byteConsumerSeen)
        assertEquals(0, byteHost.queuedEventCount)
        assertEquals(0, byteHost.queuedBytes)

        assertEquals(EventDispatchResult.Dispatched, byteHost.dispatchEvent(mediumRx))
        assertEquals(EventDispatchResult.QueueFull, byteHost.dispatchEvent(medium))
        byteDispatcher.runAll()
        assertEquals(listOf(mediumRx), byteReceiverSeen)
        assertEquals(0, byteHost.queuedBytes)

        assertFailsWith<NativeIntegrationException> {
            NativeIntegrationHost.create(
                platform = "android",
                dispatcher = ManualDispatcher(),
                maxQueuedBytes = -1,
            )
        }.also { assertEquals(NativeIntegrationError.InvalidConfiguration, it.error) }
    }

    @Test
    fun `replacing event consumer preserves only offline events`() {
        val dispatcher = ManualDispatcher()
        val host = NativeIntegrationHost.create(
            platform = "android",
            dispatcher = dispatcher,
            maxQueuedEvents = 8,
        )

        val e1 = NativeEvent("headless.sync", Value.Str("buffered-1"))
        val e2 = NativeEvent("headless.sync", Value.Str("buffered-2"))
        val e3 = NativeEvent("headless.sync", Value.Str("deferred-3"))

        assertEquals(EventDispatchResult.Queued, host.dispatchEvent(e1))
        assertEquals(EventDispatchResult.Queued, host.dispatchEvent(e2))

        val firstSeen = mutableListOf<NativeEvent>()
        val secondSeen = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            firstSeen += event
            true
        }
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(e3))

        // Replace consumer before stalled dispatcher drains; only offline events go to the replacement.
        host.setEventConsumer { event ->
            secondSeen += event
            true
        }
        dispatcher.runAll()

        assertTrue(firstSeen.isEmpty())
        assertEquals(listOf(e1, e2), secondSeen)
        assertEquals(0, host.queuedEventCount)
        assertEquals(0, host.queuedBytes)
        assertEquals(2L, host.eventStats().delivered)

        // Clearing a consumer cancels consumer-targeted deferred deliveries but preserves offline-buffered events.
        val e4 = NativeEvent("headless.sync", Value.Str("buffered-4"))
        host.setEventConsumer(null)
        assertEquals(EventDispatchResult.Queued, host.dispatchEvent(e4))
        val thirdSeen = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            thirdSeen += event
            true
        }
        val e5 = NativeEvent("headless.sync", Value.Str("deferred-5"))
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(e5))
        host.setEventConsumer(null)
        dispatcher.runAll()
        assertTrue(thirdSeen.isEmpty())
        assertEquals(1, host.queuedEventCount)

        val fourthSeen = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            fourthSeen += event
            true
        }
        dispatcher.runAll()
        assertEquals(listOf(e4), fourthSeen)
        assertEquals(0, host.queuedEventCount)
        assertEquals(0, host.queuedBytes)
    }

    @Test
    fun `throwing activity attach rolls back attached listeners and isolates rollback errors`() {
        val log = mutableListOf<String>()
        var failSecondAttach = true
        var failFirstDetach = false

        val p1 = plugin("@acme/l1") { r ->
            r.activityListener {
                object : ActivityLifecycleListener {
                    override fun onAttach(activityToken: Any) {
                        log += "attach:1:$activityToken"
                    }

                    override fun onDetach(activityToken: Any) {
                        log += "detach:1:$activityToken"
                        if (failFirstDetach) throw IllegalStateException("detach-1-boom")
                    }
                }
            }
        }
        val p2 = plugin("@acme/l2") { r ->
            r.activityListener {
                object : ActivityLifecycleListener {
                    override fun onAttach(activityToken: Any) {
                        log += "attach:2:$activityToken"
                        if (failSecondAttach) throw IllegalArgumentException("attach-2-boom")
                    }

                    override fun onDetach(activityToken: Any) {
                        log += "detach:2:$activityToken"
                    }
                }
            }
        }
        val p3 = plugin("@acme/l3") { r ->
            r.activityListener {
                object : ActivityLifecycleListener {
                    override fun onAttach(activityToken: Any) {
                        log += "attach:3:$activityToken"
                    }

                    override fun onDetach(activityToken: Any) {
                        log += "detach:3:$activityToken"
                    }
                }
            }
        }

        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(p1, p2, p3),
            dispatcher = ManualDispatcher(),
        )

        failFirstDetach = true
        val attachErr = assertFailsWith<IllegalArgumentException> {
            host.attachActivity("act-1")
        }
        assertEquals("attach-2-boom", attachErr.message)
        assertEquals(1, attachErr.suppressedExceptions.size)
        assertEquals("detach-1-boom", attachErr.suppressedExceptions.single().message)
        assertEquals(0, host.attachedActivityCount)
        assertEquals(listOf("attach:1:act-1", "attach:2:act-1", "detach:1:act-1"), log)

        // Teardown must not invoke onDetach on rolled-back or unattached listeners.
        log.clear()
        failFirstDetach = false
        failSecondAttach = false
        host.attachActivity("act-1")
        assertEquals(1, host.attachedActivityCount)
        host.onTeardown()
        assertEquals(0, host.attachedActivityCount)
        assertEquals(
            listOf(
                "attach:1:act-1",
                "attach:2:act-1",
                "attach:3:act-1",
                "detach:3:act-1",
                "detach:2:act-1",
                "detach:1:act-1",
            ),
            log,
        )
    }

    @Test
    fun `lifecycle callbacks and event deliveries isolate exceptions across listeners and events`() {
        val lifecycleLog = mutableListOf<String>()
        val p1 = plugin("@acme/app1") { r ->
            r.appListener { event ->
                lifecycleLog += "1:$event"
                if (event == HostLifecycleEvent.Startup || event == HostLifecycleEvent.Foreground) {
                    throw IllegalStateException("app1-$event")
                }
            }
        }
        val p2 = plugin("@acme/app2") { r ->
            r.appListener { event -> lifecycleLog += "2:$event" }
        }
        val p3 = plugin("@acme/app3") { r ->
            r.appListener { event ->
                lifecycleLog += "3:$event"
                if (event == HostLifecycleEvent.Startup) {
                    throw IllegalArgumentException("app3-$event")
                }
            }
        }

        val dispatcher = ManualDispatcher()
        val rxReceived = mutableListOf<String>()
        val rxPlugin = plugin("@acme/rx") { r ->
            r.receiver("app.rx") { event ->
                val text = (event.payload as Value.Str).value
                rxReceived += text
                if (text == "boom") throw RuntimeException("rx-boom")
            }
        }
        val deliveryErrors = mutableListOf<Pair<String, String>>()
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(p1, p2, p3, rxPlugin),
            dispatcher = dispatcher,
            onDeliveryError = { event, err ->
                deliveryErrors += event.channel to (err.message ?: "")
                if (event.channel == "headless.ch") throw IllegalStateException("error-hook-boom")
            },
        )

        // Startup delivers to every listener despite multiple throwing listeners.
        val startupErr = assertFailsWith<IllegalStateException> { host.onStartup() }
        assertEquals("app1-Startup", startupErr.message)
        assertEquals(1, startupErr.suppressedExceptions.size)
        assertEquals("app3-Startup", startupErr.suppressedExceptions.single().message)
        assertTrue(host.isStarted)

        val fgErr = assertFailsWith<IllegalStateException> { host.onForeground() }
        assertEquals("app1-Foreground", fgErr.message)
        host.onBackground()
        assertEquals(
            listOf(
                "1:Startup", "2:Startup", "3:Startup",
                "1:Foreground", "2:Foreground", "3:Foreground",
                "1:Background", "2:Background", "3:Background",
            ),
            lifecycleLog,
        )

        // Throwing receiver and throwing consumer must not abort remaining deliveries or wedge the pump.
        val consumerReceived = mutableListOf<String>()
        host.setEventConsumer { event ->
            val text = (event.payload as Value.Str).value
            consumerReceived += text
            if (text == "boom") throw RuntimeException("consumer-boom")
            true
        }

        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(NativeEvent("app.rx", Value.Str("boom"))))
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(NativeEvent("app.rx", Value.Str("ok-rx"))))
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(NativeEvent("headless.ch", Value.Str("boom"))))
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(NativeEvent("headless.ch", Value.Str("ok-consumer"))))

        dispatcher.runAll()
        assertEquals(listOf("boom", "ok-rx"), rxReceived)
        assertEquals(listOf("boom", "ok-consumer"), consumerReceived)
        assertEquals(listOf("app.rx" to "rx-boom", "headless.ch" to "consumer-boom"), deliveryErrors)

        val stats = host.eventStats()
        assertEquals(2L, stats.delivered)
        assertEquals(2L, stats.failed)
        assertEquals(0, stats.queued)
        assertEquals(0, stats.queuedBytes)

        // Further deliveries after errors still drain normally.
        assertEquals(EventDispatchResult.Dispatched, host.dispatchEvent(NativeEvent("headless.ch", Value.Str("after"))))
        dispatcher.runAll()
        assertEquals(listOf("boom", "ok-consumer", "after"), consumerReceived)
        assertEquals(3L, host.eventStats().delivered)
    }
}
