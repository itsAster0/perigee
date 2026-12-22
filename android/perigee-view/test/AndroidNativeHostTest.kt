package dev.perigee.view

import android.content.ComponentCallbacks2
import dev.perigee.api.ActivityLifecycleListener
import dev.perigee.api.EventDispatchResult
import dev.perigee.api.EventDispatcher
import dev.perigee.api.HostLifecycleEvent
import dev.perigee.api.MemoryPressure
import dev.perigee.api.NativeEvent
import dev.perigee.api.NativeIntegrationError
import dev.perigee.api.NativeIntegrationException
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.api.NativeIntegrationPlugin
import dev.perigee.api.NativeRegistrar
import dev.perigee.api.Value
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class AndroidNativeHostTest {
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

    @Test
    fun process_lifecycle_transitions_are_idempotent_and_stop_after_teardown() {
        val seen = mutableListOf<HostLifecycleEvent>()
        val plugin = object : NativeIntegrationPlugin {
            override val id = "@test/lifecycle"
            override val platforms = setOf("android")
            override fun register(registrar: NativeRegistrar) {
                registrar.appListener { seen += it }
            }
        }
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(plugin),
            dispatcher = ManualDispatcher(),
        )
        val bridge = AndroidNativeBridge(host)

        bridge.onStartup()
        bridge.onStartup()
        bridge.onForeground()
        bridge.onForeground()
        bridge.onBackground()
        bridge.onBackground()
        bridge.onForeground()
        bridge.onTeardown()
        bridge.onTeardown()
        bridge.onForeground()
        bridge.onBackground()

        assertEquals(
            listOf(
                HostLifecycleEvent.Startup,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Background,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Teardown,
            ),
            seen,
        )
    }

    @Test
    fun activity_recreation_uses_opaque_tokens_and_releases_old_activities() {
        val appEvents = mutableListOf<HostLifecycleEvent>()
        val attachedTokens = mutableListOf<Any>()
        val detachedTokens = mutableListOf<Any>()
        val plugin = object : NativeIntegrationPlugin {
            override val id = "@test/activity"
            override val platforms = setOf("android")
            override fun register(registrar: NativeRegistrar) {
                registrar.appListener { appEvents += it }
                registrar.activityListener {
                    object : ActivityLifecycleListener {
                        override fun onAttach(activityToken: Any) {
                            attachedTokens += activityToken
                        }

                        override fun onDetach(activityToken: Any) {
                            detachedTokens += activityToken
                        }
                    }
                }
            }
        }
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(plugin),
            dispatcher = ManualDispatcher(),
        )
        val bridge = AndroidNativeBridge(host)
        bridge.onStartup()

        val activity1 = FakeActivity("first")
        val activity2 = FakeActivity("second")

        val token1 = assertNotNull(bridge.onActivityCreated(activity1))
        assertEquals(token1, bridge.onActivityCreated(activity1)) // idempotent
        assertEquals(1, bridge.trackedActivityCount)
        assertEquals(1, host.attachedActivityCount)
        assertFalse(attachedTokens.any { it === activity1 }, "token must not expose Activity reference")

        bridge.onActivityStarted(activity1)
        assertEquals(1, bridge.startedActivityCount)

        // Overlapping recreation: activity2 starts before activity1 stops and is destroyed.
        val token2 = assertNotNull(bridge.onActivityCreated(activity2))
        assertNotEquals(token1, token2)
        bridge.onActivityStarted(activity2)
        assertEquals(2, bridge.trackedActivityCount)
        assertEquals(2, bridge.startedActivityCount)

        bridge.onActivityStopped(activity1)
        bridge.onActivityDestroyed(activity1)
        bridge.onActivityDestroyed(activity1) // idempotent
        assertEquals(1, bridge.trackedActivityCount)
        assertEquals(1, bridge.startedActivityCount)
        assertEquals(1, host.attachedActivityCount)
        assertEquals(listOf<Any>(token1), detachedTokens)

        // Destroying activity2 without an explicit onActivityStopped still transitions to background.
        bridge.onActivityDestroyed(activity2)
        assertEquals(0, bridge.trackedActivityCount)
        assertEquals(0, bridge.startedActivityCount)
        assertEquals(0, host.attachedActivityCount)
        assertEquals(listOf<Any>(token1, token2), detachedTokens)

        assertEquals(
            listOf(
                HostLifecycleEvent.Startup,
                HostLifecycleEvent.Foreground,
                HostLifecycleEvent.Background,
            ),
            appEvents,
        )

        bridge.onTeardown()
        assertNull(bridge.onActivityCreated(FakeActivity("after-teardown")))
        assertEquals(0, bridge.trackedActivityCount)
    }

    @Test
    fun teardown_detaches_remaining_activities_and_clears_bridge_state() {
        val detached = mutableListOf<Any>()
        val plugin = object : NativeIntegrationPlugin {
            override val id = "@test/teardown"
            override val platforms = setOf("android")
            override fun register(registrar: NativeRegistrar) {
                registrar.activityListener {
                    object : ActivityLifecycleListener {
                        override fun onAttach(activityToken: Any) = Unit
                        override fun onDetach(activityToken: Any) {
                            detached += activityToken
                        }
                    }
                }
            }
        }
        val host = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(plugin),
            dispatcher = ManualDispatcher(),
        )
        val bridge = AndroidNativeBridge(host)
        val t1 = assertNotNull(bridge.onActivityCreated(FakeActivity("a1")))
        val t2 = assertNotNull(bridge.onActivityCreated(FakeActivity("a2")))
        bridge.onActivityStarted(FakeActivity("started"))

        bridge.onTeardown()
        assertEquals(0, bridge.trackedActivityCount)
        assertEquals(0, bridge.startedActivityCount)
        assertEquals(0, host.attachedActivityCount)
        assertEquals(listOf<Any>(t2, t1), detached)
    }

    @Test
    fun deliver_validates_events_and_dispatches_off_caller_thread() {
        val callerThread = Thread.currentThread().name
        val deliveryThread = AtomicReference<String?>(null)
        val delivered = AtomicReference<NativeEvent?>(null)
        val latch = CountDownLatch(1)

        val receiverPlugin = object : NativeIntegrationPlugin {
            override val id = "@test/receiver"
            override val platforms = setOf("android")
            override fun register(registrar: NativeRegistrar) {
                registrar.receiver("@test/private/event") { event ->
                    deliveryThread.set(Thread.currentThread().name)
                    delivered.set(event)
                    latch.countDown()
                }
            }
        }

        // Manual dispatcher proves deliver() never runs synchronously and honors in-flight expiry.
        var manualNow = 100L
        val manualDispatcher = ManualDispatcher()
        val manualReceived = mutableListOf<NativeEvent>()
        val manualPlugin = object : NativeIntegrationPlugin {
            override val id = "@test/manual-receiver"
            override val platforms = setOf("android")
            override fun register(registrar: NativeRegistrar) {
                registrar.receiver("@test/private/manual") { manualReceived += it }
            }
        }
        val manualHost = NativeIntegrationHost.create(
            platform = "android",
            plugins = listOf(manualPlugin),
            dispatcher = manualDispatcher,
            clockMs = { manualNow },
        )
        val manualBridge = AndroidNativeBridge(manualHost)
        assertEquals(
            EventDispatchResult.Dispatched,
            manualBridge.deliver("@test/private/manual", Value.Str("in-flight"), expiresAtMs = 150L),
        )
        assertEquals(1, manualDispatcher.pendingCount)
        assertTrue(manualReceived.isEmpty())
        manualNow = 150L
        assertEquals(1, manualDispatcher.runAll())
        assertTrue(manualReceived.isEmpty(), "expired in-flight event must be dropped before receiver runs")

        val bg = AndroidNativeBridge.backgroundDispatcher("test-native-bridge")
        bg.use { dispatcher ->
            val host = NativeIntegrationHost.create(
                platform = "android",
                plugins = listOf(receiverPlugin),
                dispatcher = dispatcher,
                clockMs = { 500L },
            )
            val bridge = AndroidNativeBridge(host)

            assertFailsWith<IllegalArgumentException> {
                bridge.deliver("   ", Value.Null)
            }
            assertEquals(
                EventDispatchResult.Expired,
                bridge.deliver("@test/private/event", Value.Str("stale"), expiresAtMs = 500L),
            )

            val payload = Value.record("label" to Value.Str("ready"), "seq" to Value.Number(1.0))
            assertEquals(
                EventDispatchResult.Dispatched,
                bridge.deliver("@test/private/event", payload, expiresAtMs = 1_000L),
            )
            assertTrue(latch.await(5, TimeUnit.SECONDS))
            assertEquals("test-native-bridge", deliveryThread.get())
            assertNotEquals(callerThread, deliveryThread.get())
            assertEquals(payload, delivered.get()?.payload)
            assertFalse(dispatcher.isClosed)
        }
        assertTrue(bg.isClosed)
    }

    @Suppress("DEPRECATION")
    @Test
    fun onTrimMemory_forwards_moderate_and_critical_pressure_to_attached_engine() {
        val host = NativeIntegrationHost.create(
            platform = "android",
            dispatcher = ManualDispatcher(),
        )
        val engine = FakeViewEngine()
        val bridge = AndroidNativeBridge(host, engine)

        bridge.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE)
        bridge.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
        bridge.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_BACKGROUND)
        bridge.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL)
        bridge.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
        bridge.onTrimMemory(0) // ignored

        assertEquals(
            listOf(
                MemoryPressure.Moderate,
                MemoryPressure.Moderate,
                MemoryPressure.Moderate,
                MemoryPressure.Critical,
                MemoryPressure.Critical,
            ),
            engine.memoryPressures,
        )

        // Detaching engine or tearing down stops further forwarding.
        bridge.attachEngine(null)
        bridge.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
        assertEquals(5, engine.memoryPressures.size)

        bridge.attachEngine(engine)
        bridge.onTeardown()
        bridge.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
        assertEquals(5, engine.memoryPressures.size)
    }

    @Test
    fun onPermissionRevoked_cancels_active_jobs_and_revokes_engine_grant() {
        val host = NativeIntegrationHost.create(
            platform = "android",
            dispatcher = ManualDispatcher(),
        )
        val engine = FakeViewEngine()
        val bridge = AndroidNativeBridge(host, engine)
        val permission = "android.permission.CAMERA"

        // Denied before permission checker grants it.
        val denied = host.startPermissionJob(permission) {}
        assertTrue(denied.isFailure)
        assertEquals(
            NativeIntegrationError.PermissionDenied,
            (denied.exceptionOrNull() as NativeIntegrationException).error,
        )

        var granted = true
        host.setPermissionChecker { it == permission && granted }
        var revocations = 0
        val jobId = host.startPermissionJob(permission) { revocations++ }.getOrThrow()
        assertEquals(1, host.activePermissionJobCount)

        // Mid-flight OS revocation cancels the job exactly once and revokes the engine grant.
        granted = false
        assertEquals(1, bridge.onPermissionRevoked(permission, grant = "camera.capture"))
        assertEquals(1, revocations)
        assertEquals(0, host.activePermissionJobCount)
        assertEquals(listOf("camera.capture"), engine.revokedGrants)
        assertFalse(host.finishPermissionJob(jobId))

        // Repeat revocation does not re-fire job callback, and omits engine grant when null.
        assertEquals(0, bridge.onPermissionRevoked(permission))
        assertEquals(1, revocations)
        assertEquals(listOf("camera.capture"), engine.revokedGrants)
    }
}
