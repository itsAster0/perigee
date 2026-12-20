package dev.example.chiphost

import dev.example.chips.ChipNativePlugin
import dev.example.chips.generated.ChipProps
import dev.perigee.api.*
import dev.perigee.app.plugins
import dev.perigee.compose.AndroidNativeBridge
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceReplay
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.test.*

class NativeLifecycleTest {
    private class ManualDispatcher : EventDispatcher {
        private val pending = ArrayDeque<() -> Unit>()

        val pendingCount: Int get() = pending.size

        override fun dispatch(block: () -> Unit) {
            pending.addLast(block)
        }

        fun runAll(): Int {
            var count = 0
            while (pending.isNotEmpty()) {
                pending.removeFirst().invoke()
                count++
            }
            return count
        }
    }

    private class FakeActivity(val tag: String)

    private fun testPlugin(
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
    fun hostBuildWithAndWithoutChipNativePluginAcrossPlatforms() {
        // Build without ChipNativePlugin on Android: optional fallback succeeds, required blocks.
        val withoutPlugin = createChipNativeHost(
            platform = "android",
            chipNative = null,
            acceptedRequirements = emptySet(),
            dispatcher = ManualDispatcher(),
        )
        assertFalse(withoutPlugin.hasPlugin(ChipNativePlugin.PLUGIN_ID))
        assertEquals(emptySet(), withoutPlugin.activePlugins)
        val withoutCaps = withoutPlugin.checkAvailability(optional = setOf(ChipNativePlugin.PLUGIN_ID))
        assertEquals(emptySet(), withoutCaps.availableOptional)
        assertEquals(setOf(ChipNativePlugin.PLUGIN_ID), withoutCaps.missingOptional)
        val missingOnAndroid = assertFailsWith<NativeIntegrationException> {
            withoutPlugin.checkAvailability(required = setOf(ChipNativePlugin.PLUGIN_ID))
        }
        assertEquals(NativeIntegrationError.RequiredPluginMissing, missingOnAndroid.error)

        // Build with ChipNativePlugin on Android: active when requirements accepted.
        val onAndroid = createChipNativeHost(
            platform = "android",
            chipNative = ChipNativePlugin(),
            acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
            dispatcher = ManualDispatcher(),
        )
        assertTrue(onAndroid.hasPlugin(ChipNativePlugin.PLUGIN_ID))
        val androidCaps = onAndroid.checkAvailability(
            required = setOf(ChipNativePlugin.PLUGIN_ID),
            optional = setOf("@example/nonexistent"),
        )
        assertEquals("android", androidCaps.platform)
        assertEquals(emptySet(), androidCaps.availableOptional)
        assertEquals(setOf("@example/nonexistent"), androidCaps.missingOptional)

        // Undeclared / unaccepted requirements on Android are rejected with plugin ID.
        val unaccepted = assertFailsWith<NativeIntegrationException> {
            createChipNativeHost(
                platform = "android",
                chipNative = ChipNativePlugin(),
                acceptedRequirements = emptySet(),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.UnacceptedRequirement, unaccepted.error)
        assertTrue(ChipNativePlugin.PLUGIN_ID in unaccepted.message.orEmpty())

        // Build with ChipNativePlugin on desktop and iOS: skipped cleanly, optional falls back, required blocks.
        for (platform in listOf("desktop", "ios")) {
            val host = createChipNativeHost(
                platform = platform,
                chipNative = ChipNativePlugin(),
                acceptedRequirements = emptySet(),
                dispatcher = ManualDispatcher(),
            )
            assertFalse(host.hasPlugin(ChipNativePlugin.PLUGIN_ID))
            val report = host.checkAvailability(optional = setOf(ChipNativePlugin.PLUGIN_ID))
            assertEquals(emptySet(), report.availableOptional)
            assertEquals(setOf(ChipNativePlugin.PLUGIN_ID), report.missingOptional)

            val blocked = assertFailsWith<NativeIntegrationException> {
                host.checkAvailability(required = setOf(ChipNativePlugin.PLUGIN_ID))
            }
            assertEquals(NativeIntegrationError.RequiredPluginMissing, blocked.error)
            assertTrue(ChipNativePlugin.PLUGIN_ID in blocked.message.orEmpty())
            assertTrue(platform in blocked.message.orEmpty())
        }

        // Missing dependency: consumer requiring @example/chip-native fails when absent or unsupported.
        val consumer = testPlugin(
            id = "@example/chip-sync",
            platforms = setOf("android", "desktop", "ios"),
            requiresPlugins = setOf(ChipNativePlugin.PLUGIN_ID),
        )
        val missingDep = assertFailsWith<NativeIntegrationException> {
            createChipNativeHost(
                platform = "android",
                chipNative = null,
                extraPlugins = listOf(consumer),
                acceptedRequirements = emptySet(),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.MissingDependency, missingDep.error)
        assertTrue("@example/chip-sync" in missingDep.message.orEmpty())
        assertTrue(ChipNativePlugin.PLUGIN_ID in missingDep.message.orEmpty())

        val unsupportedDep = assertFailsWith<NativeIntegrationException> {
            createChipNativeHost(
                platform = "desktop",
                chipNative = ChipNativePlugin(),
                extraPlugins = listOf(consumer),
                acceptedRequirements = emptySet(),
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.MissingDependency, unsupportedDep.error)
        assertTrue("desktop" in unsupportedDep.message.orEmpty())

        // Conflicting registrations: duplicate ID, conflicting receiver channel, and conflicting Receiver requirement.
        val dupError = assertFailsWith<NativeIntegrationException> {
            createChipNativeHost(
                platform = "android",
                chipNative = ChipNativePlugin(),
                extraPlugins = listOf(ChipNativePlugin()),
                acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.DuplicatePlugin, dupError.error)

        val collidingChannel = testPlugin("@example/channel-conflict") { r ->
            r.receiver(ChipNativePlugin.EVENT_CHANNEL) {}
        }
        val channelErr = assertFailsWith<NativeIntegrationException> {
            createChipNativeHost(
                platform = "android",
                chipNative = ChipNativePlugin(),
                extraPlugins = listOf(collidingChannel),
                acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.ConflictingReceiver, channelErr.error)
        assertTrue(ChipNativePlugin.PLUGIN_ID in channelErr.message.orEmpty())
        assertTrue("@example/channel-conflict" in channelErr.message.orEmpty())

        val collidingReq = testPlugin("@example/receiver-req-conflict") { r ->
            r.requirement(ChipNativePlugin.RECEIVER_REQUIREMENT)
        }
        val reqErr = assertFailsWith<NativeIntegrationException> {
            createChipNativeHost(
                platform = "android",
                chipNative = ChipNativePlugin(),
                extraPlugins = listOf(collidingReq),
                acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
                dispatcher = ManualDispatcher(),
            )
        }
        assertEquals(NativeIntegrationError.ConflictingRequirement, reqErr.error)
        assertTrue(ChipNativePlugin.PLUGIN_ID in reqErr.message.orEmpty())
        assertTrue("@example/receiver-req-conflict" in reqErr.message.orEmpty())
    }

    @Test
    fun repeatedStartupForegroundBackgroundAndActivityRecreation() {
        val plugin = ChipNativePlugin()
        val dispatcher = ManualDispatcher()
        val host = createChipNativeHost(
            platform = "android",
            chipNative = plugin,
            acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
            dispatcher = dispatcher,
        )
        val bridge = AndroidNativeBridge(host)

        val received = mutableListOf<String>()
        val subscription = plugin.addListener({ event ->
            ChipNativePlugin.labelFrom(event)?.let { received += it }
            true
        })

        // Repeated startup only dispatches Startup once.
        bridge.onStartup()
        bridge.onStartup()

        // Activity 1 lifecycle with repeated foreground/background transitions.
        val activity1 = FakeActivity("main-1")
        val token1 = assertNotNull(bridge.onActivityCreated(activity1))
        bridge.onActivityStarted(activity1)
        bridge.onActivityStopped(activity1)
        bridge.onActivityStarted(activity1)

        assertEquals(
            EventDispatchResult.Dispatched,
            bridge.deliver(ChipNativePlugin.EVENT_CHANNEL, Value.record("label" to Value.Str("before-recreate"))),
        )
        dispatcher.runAll()
        assertEquals(listOf("before-recreate"), received)

        // Activity recreation: activity1 destroyed -> activity2 created and started.
        bridge.onActivityStopped(activity1)
        bridge.onActivityDestroyed(activity1)
        assertEquals(0, bridge.trackedActivityCount)
        assertEquals(0, plugin.activeActivityCount)
        assertFalse(token1 in plugin.activeTokens)

        val activity2 = FakeActivity("main-2")
        val token2 = assertNotNull(bridge.onActivityCreated(activity2))
        assertNotEquals(token1, token2)
        bridge.onActivityStarted(activity2)
        assertEquals(1, bridge.trackedActivityCount)
        assertEquals(1, plugin.activeActivityCount)
        assertEquals(setOf<Any>(token2), plugin.activeTokens)
        assertEquals(2, plugin.attachCount)
        assertEquals(1, plugin.detachCount)

        // Overlapping recreation: activity3 created and started before activity2 stops/destroys.
        val activity3 = FakeActivity("main-3")
        val token3 = assertNotNull(bridge.onActivityCreated(activity3))
        bridge.onActivityStarted(activity3)
        bridge.onActivityStopped(activity2)
        bridge.onActivityDestroyed(activity2)
        assertEquals(1, bridge.trackedActivityCount)
        assertEquals(setOf<Any>(token3), plugin.activeTokens)
        assertEquals(3, plugin.attachCount)
        assertEquals(2, plugin.detachCount)

        // Exactly one delivery per event after multiple recreations.
        assertEquals(
            EventDispatchResult.Dispatched,
            bridge.deliver(ChipNativePlugin.EVENT_CHANNEL, Value.record("label" to Value.Str("after-recreate"))),
        )
        dispatcher.runAll()
        assertEquals(listOf("before-recreate", "after-recreate"), received)
        assertEquals(2, plugin.deliveredEvents.size)
        assertEquals(2L, host.eventStats().delivered)

        // Teardown detaches remaining activity3 and disconnects live listener cleanly.
        bridge.onActivityStopped(activity3)
        bridge.onTeardown()
        assertEquals(0, bridge.trackedActivityCount)
        assertEquals(0, plugin.activeActivityCount)
        assertEquals(3, plugin.detachCount)
        assertEquals(0, plugin.activeListenerCount)
        subscription.close()

        assertEquals(
            listOf(
                HostLifecycleEvent.Startup,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Background,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Background,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Background,
                HostLifecycleEvent.Teardown,
            ),
            plugin.lifecycleHistory,
        )
    }

    @Test
    fun liveLabelDrivenByPlatformListenerThroughSurfaceReplay() {
        val plugin = ChipNativePlugin()
        val dispatcher = ManualDispatcher()
        val host = createChipNativeHost(
            platform = "android",
            chipNative = plugin,
            acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
            dispatcher = dispatcher,
        )
        val bridge = AndroidNativeBridge(host)

        val choices = listOf(
            ComponentChoice("@perigee/view", "@perigee/compose-view"),
            ComponentChoice("@example/chip", "@example/material-chip"),
        )
        val engine = StubEngine(choices)
        val replay = SurfaceReplay(engine, PlatformRegistry(plugins()))
        val target = Target(1, 1, 1)
        val rect = PxRect(0, 0, 140, 48)
        var revision = 1L

        replay.attach(nativeTestEnvironment())
        replay.deliver(
            ToRenderer.Snapshot(
                target,
                revision = revision,
                environment = 1,
                nodes = listOf(
                    NodeRecord(1, kind = 1, parent = null, props = emptyMap(), binding = Binding.None, rect = rect, content = null),
                    NodeRecord(2, kind = 2, parent = 1, props = mapOf(1 to PropValue.Str("Initial")), binding = Binding.None, rect = rect, content = null),
                ),
            ),
        )
        assertEquals(ChipProps(label = "Initial"), replay.node(2)?.props)

        // Register a stalled observer on its own dispatcher AND a throwing observer.
        val observerEntered = CountDownLatch(1)
        val releaseObserver = CountDownLatch(1)
        val observerExecutor = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "stalled-observer").apply { isDaemon = true }
        }
        val observerDisconnects = AtomicInteger(0)
        val throwingDisconnects = AtomicInteger(0)
        val labelDisconnects = AtomicInteger(0)

        try {
            val stalledSub = plugin.addListener(
                consumer = {
                    observerEntered.countDown()
                    releaseObserver.await(5, TimeUnit.SECONDS)
                    true
                },
                observerDispatcher = EventDispatcher { block -> observerExecutor.execute(block) },
                onDisconnect = { observerDisconnects.incrementAndGet() },
            )
            val throwingSub = plugin.addListener(
                consumer = { throw IllegalStateException("diagnostic observer fault") },
                onDisconnect = { throwingDisconnects.incrementAndGet() },
            )

            // Live label listener pushes incoming native event labels into SurfaceReplay.
            val labelSub = plugin.addListener(
                consumer = { event ->
                    val label = ChipNativePlugin.labelFrom(event) ?: return@addListener false
                    val nextRevision = ++revision
                    replay.deliver(
                        ToRenderer.Batch(
                            target,
                            base = nextRevision - 1,
                            revision = nextRevision,
                            environment = 1,
                            ops = listOf(Op.Set(2, mapOf(1 to PropValue.Str(label)))),
                        ),
                    )
                    true
                },
                onDisconnect = { labelDisconnects.incrementAndGet() },
            )

            // Deliver first event: stalled observer blocks on its own thread, throwing observer throws,
            // yet live label still updates immediately on SurfaceReplay!
            assertEquals(
                EventDispatchResult.Dispatched,
                bridge.deliver(ChipNativePlugin.EVENT_CHANNEL, Value.record("label" to Value.Str("Live #1"))),
            )
            dispatcher.runAll()
            assertTrue(observerEntered.await(5, TimeUnit.SECONDS), "stalled observer should have started")
            assertEquals(ChipProps(label = "Live #1"), replay.node(2)?.props)
            assertEquals(1, plugin.listenerErrorCount)

            // Deliver second event while the observer is still stalled.
            assertEquals(
                EventDispatchResult.Dispatched,
                bridge.deliver(ChipNativePlugin.EVENT_CHANNEL, Value.record("label" to Value.Str("Live #2"))),
            )
            dispatcher.runAll()
            assertEquals(ChipProps(label = "Live #2"), replay.node(2)?.props)
            assertEquals(2, plugin.listenerErrorCount)
            assertEquals(emptyList(), replay.problems)

            // Disposing stalled observer does not block and disconnects each producer exactly once.
            stalledSub.close()
            stalledSub.close()
            throwingSub.close()
            labelSub.close()
            labelSub.close()
            assertEquals(1, observerDisconnects.get())
            assertEquals(1, throwingDisconnects.get())
            assertEquals(1, labelDisconnects.get())
        } finally {
            releaseObserver.countDown()
            observerExecutor.shutdownNow()
        }

        // Race disconnect against late events on a real background dispatcher.
        AndroidNativeBridge.backgroundDispatcher("chip-race-test").use { bgDispatcher ->
            val racePlugin = ChipNativePlugin()
            val raceHost = createChipNativeHost(
                platform = "android",
                chipNative = racePlugin,
                acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
                dispatcher = bgDispatcher,
            )
            val raceBridge = AndroidNativeBridge(raceHost)

            val disconnects = AtomicInteger(0)
            val closed = AtomicBoolean(false)
            val lateAfterClose = AtomicInteger(0)
            val firstDelivered = CountDownLatch(1)

            val sub = racePlugin.addListener(
                consumer = {
                    firstDelivered.countDown()
                    if (closed.get()) {
                        lateAfterClose.incrementAndGet()
                    }
                    true
                },
                onDisconnect = { disconnects.incrementAndGet() },
            )

            // Flood late events while concurrently disconnecting from another thread.
            val senderDone = CountDownLatch(1)
            val sender = Executors.newSingleThreadExecutor()
            try {
                sender.execute {
                    repeat(50) { index ->
                        raceBridge.deliver(
                            ChipNativePlugin.EVENT_CHANNEL,
                            Value.record("label" to Value.Str("race-$index")),
                        )
                    }
                    senderDone.countDown()
                }
                assertTrue(firstDelivered.await(5, TimeUnit.SECONDS))
                sub.close()
                closed.set(true)
                sub.close()
                assertTrue(senderDone.await(5, TimeUnit.SECONDS))

                // Deliver one more event strictly after close() returned and flush the background queue.
                val drained = CountDownLatch(1)
                raceBridge.deliver(ChipNativePlugin.EVENT_CHANNEL, Value.record("label" to Value.Str("post-close")))
                bgDispatcher.dispatch { drained.countDown() }
                assertTrue(drained.await(5, TimeUnit.SECONDS))

                assertEquals(1, disconnects.get())
                assertEquals(0, lateAfterClose.get())
            } finally {
                sender.shutdownNow()
                raceBridge.onTeardown()
            }
        }

        replay.detach()
        bridge.onTeardown()
    }

    @Test
    fun headlessConsumerTypedNativeEventsWithoutRenderer() {
        var now = 1_000L
        val dispatcher = ManualDispatcher()
        val host = createChipNativeHost(
            platform = "android",
            chipNative = ChipNativePlugin(),
            acceptedRequirements = ChipNativePlugin.REQUIREMENTS,
            dispatcher = dispatcher,
            clockMs = { now },
            maxQueuedEvents = 2,
        )
        val bridge = AndroidNativeBridge(host)
        val headlessChannel = "@example/headless/sync"

        // Already-expired event rejected immediately.
        assertEquals(
            EventDispatchResult.Expired,
            bridge.deliver(headlessChannel, Value.record("seq" to Value.Number(0.0)), expiresAtMs = 1_000L),
        )
        assertEquals(0, host.queuedEventCount)

        // No consumer attached yet: buffers up to bounded queue capacity (2).
        val event1Payload = Value.record("seq" to Value.Number(1.0), "kind" to Value.Str("delta"))
        val event2Payload = Value.record("seq" to Value.Number(2.0), "kind" to Value.Str("delta"))
        val event3Payload = Value.record("seq" to Value.Number(3.0), "kind" to Value.Str("snapshot"))

        assertEquals(EventDispatchResult.Queued, bridge.deliver(headlessChannel, event1Payload, expiresAtMs = 1_100L))
        assertEquals(EventDispatchResult.Queued, bridge.deliver(headlessChannel, event2Payload, expiresAtMs = 1_500L))
        assertEquals(2, host.queuedEventCount)

        // Third event dropped when queue is full.
        assertEquals(EventDispatchResult.QueueFull, bridge.deliver(headlessChannel, event3Payload, expiresAtMs = 2_000L))
        assertEquals(1L, host.eventStats().droppedFull)

        // Advance manual clock past event1 expiry: submitting event3 prunes event1 and queues event3.
        now = 1_100L
        assertEquals(EventDispatchResult.Queued, bridge.deliver(headlessChannel, event3Payload, expiresAtMs = 2_000L))
        assertEquals(2, host.queuedEventCount)

        // Attach headless consumer (context generation 1): queued events flush off caller thread.
        val ctx1Events = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            ctx1Events += event
            true
        }
        assertTrue(ctx1Events.isEmpty(), "flush must run on dispatcher, not caller thread")
        assertEquals(1, dispatcher.pendingCount)
        dispatcher.runAll()
        assertEquals(listOf(event2Payload, event3Payload), ctx1Events.map { it.payload })
        assertEquals(0, host.queuedEventCount)

        // Cancellation: event dispatched to ctx1 is dropped if consumer is cancelled before drain.
        assertEquals(
            EventDispatchResult.Dispatched,
            bridge.deliver(headlessChannel, Value.record("seq" to Value.Number(4.0)), expiresAtMs = 2_500L),
        )
        host.setEventConsumer(null)
        dispatcher.runAll()
        assertEquals(2, ctx1Events.size)

        // Stale events after context restart:
        // 1) Queued backlog while no consumer is live is cleared on restart.
        assertEquals(
            EventDispatchResult.Queued,
            bridge.deliver(headlessChannel, Value.record("seq" to Value.Number(5.0)), expiresAtMs = 3_000L),
        )
        assertEquals(1, host.queuedEventCount)
        assertEquals(1, host.clearQueuedEvents())
        assertEquals(0, host.queuedEventCount)

        // 2) In-flight event targeting ctx2 is dropped if ctx3 replaces it before drain.
        val ctx2Events = mutableListOf<NativeEvent>()
        val ctx3Events = mutableListOf<NativeEvent>()
        host.setEventConsumer { event ->
            ctx2Events += event
            true
        }
        assertEquals(
            EventDispatchResult.Dispatched,
            bridge.deliver(headlessChannel, Value.record("seq" to Value.Number(6.0)), expiresAtMs = 3_000L),
        )
        // Context restarts to ctx3 before dispatcher runs ctx2's pending event.
        host.setEventConsumer { event ->
            ctx3Events += event
            true
        }
        dispatcher.runAll()
        assertTrue(ctx2Events.isEmpty(), "cancelled ctx2 must not receive stale event")
        assertTrue(ctx3Events.isEmpty(), "new ctx3 must not receive ctx2's stale event")

        // In-flight expiry before drain.
        assertEquals(
            EventDispatchResult.Dispatched,
            bridge.deliver(headlessChannel, Value.record("seq" to Value.Number(7.0)), expiresAtMs = 1_200L),
        )
        now = 1_200L
        dispatcher.runAll()
        assertTrue(ctx3Events.isEmpty())

        // Fresh event for ctx3 delivers cleanly.
        val freshPayload = Value.record("seq" to Value.Number(8.0), "kind" to Value.Str("fresh"))
        assertEquals(
            EventDispatchResult.Dispatched,
            bridge.deliver(headlessChannel, freshPayload, expiresAtMs = 5_000L),
        )
        dispatcher.runAll()
        assertEquals(listOf(freshPayload), ctx3Events.map { it.payload })

        // Teardown rejects further events.
        bridge.onTeardown()
        assertEquals(
            EventDispatchResult.TornDown,
            bridge.deliver(headlessChannel, Value.Null),
        )
    }
}

private fun nativeTestEnvironment(): Environment = Environment(
    width = 400,
    height = 800,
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

private class StubEngine(override val components: List<ComponentChoice>) : PerigeeEngine {
    private var nextAttachment = 1L

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val target = Target(mount.surface, mount.generation, nextAttachment++)
        return object : Attachment {
            override val target = target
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

    override fun loadBundle(targeting: Map<String, String>) = ""
    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean) = MountId(surface, 1)
    override fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>) = Unit
    override fun updateInput(mount: MountId, value: Any?) = Unit
    override fun dispose(mount: MountId) = Unit
    override fun addListener(listener: MountListener) = Unit
    override fun removeListener(listener: MountListener) = Unit
    override fun close() = Unit
}
