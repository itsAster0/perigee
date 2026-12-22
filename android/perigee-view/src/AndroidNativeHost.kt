package dev.perigee.view

import android.app.Activity
import android.app.Application
import android.content.ComponentCallbacks2
import android.os.Bundle
import dev.perigee.api.EventDispatchResult
import dev.perigee.api.EventDispatcher
import dev.perigee.api.MemoryPressure
import dev.perigee.api.NativeEvent
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.Value
import java.util.IdentityHashMap
import java.util.concurrent.ExecutorService
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * Opaque, immutable token representing one live activity instance.
 * Deliberately holds no reference to the Android [Activity] so listeners cannot retain it.
 */
data class ActivityToken(val id: Long, val name: String)

/**
 * Background [EventDispatcher] backed by a single daemon worker thread so OS callbacks and
 * receivers never invoke plugin handlers or scripts on the main thread.
 */
class BackgroundEventDispatcher(
    threadName: String = DEFAULT_THREAD_NAME,
) : EventDispatcher, AutoCloseable {
    private val closed = AtomicBoolean(false)
    private val executor: ExecutorService = ThreadPoolExecutor(1, 1, 0, TimeUnit.MILLISECONDS, ArrayBlockingQueue(64)) { runnable ->
        Thread(runnable, threadName).apply { isDaemon = true }
    }

    val isClosed: Boolean get() = closed.get()

    override fun dispatch(block: () -> Unit) {
        if (closed.get()) return
        executor.execute(block)
    }

    override fun close() {
        if (closed.compareAndSet(false, true)) {
            executor.shutdownNow()
        }
    }

    companion object {
        const val DEFAULT_THREAD_NAME: String = "perigee-native-events"
    }
}

/**
 * Small Android lifecycle and app-private event adapter for [NativeIntegrationHost].
 *
 * Maps Android process and activity lifecycle callbacks onto [host] using opaque [ActivityToken]s
 * so neither the host nor registered plugins retain [Activity] references across recreation.
 * Decoupled from BoltFFI and plugin internals.
 */
class AndroidNativeBridge(
    val host: NativeIntegrationHost,
    engine: PerigeeEngine? = null,
) {
    private val lock = Any()
    @Volatile
    private var attachedEngine: PerigeeEngine? = engine
    private val nextTokenId = AtomicLong(0L)
    private val activities = IdentityHashMap<Any, ActivityToken>()
    private val startedActivities = IdentityHashMap<Any, Unit>()

    /** Attaches or clears the [PerigeeEngine] that receives memory pressure and grant revocation signals. */
    fun attachEngine(engine: PerigeeEngine?) {
        attachedEngine = engine
    }

    /** Number of live activity instances currently tracked by this bridge. */
    val trackedActivityCount: Int
        get() = synchronized(lock) { activities.size }

    /** Number of currently started (visible) activity instances tracked by this bridge. */
    val startedActivityCount: Int
        get() = synchronized(lock) { startedActivities.size }

    /** Dispatches process startup once per host. Idempotent. */
    fun onStartup() {
        host.onStartup()
    }

    /** Dispatches a foreground transition to [host]. */
    fun onForeground() {
        host.onForeground()
    }

    /** Dispatches a background transition to [host]. */
    fun onBackground() {
        host.onBackground()
    }

    /** Releases all tracked activity references and tears down [host]. Idempotent. */
    fun onTeardown() {
        attachedEngine = null
        synchronized(lock) {
            activities.clear()
            startedActivities.clear()
        }
        host.onTeardown()
    }

    /**
     * Translates Android [ComponentCallbacks2] trim memory levels into engine [MemoryPressure]
     * notifications (`Moderate` or `Critical`) when an engine is attached.
     */
    @Suppress("DEPRECATION")
    fun onTrimMemory(level: Int) {
        if (host.isTornDown) return
        val pressure = when (level) {
            ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL,
            ComponentCallbacks2.TRIM_MEMORY_COMPLETE,
            -> MemoryPressure.Critical

            ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE,
            ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW,
            ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN,
            ComponentCallbacks2.TRIM_MEMORY_BACKGROUND,
            ComponentCallbacks2.TRIM_MEMORY_MODERATE,
            -> MemoryPressure.Moderate

            else -> return
        }
        attachedEngine?.memoryPressure(pressure)
    }

    /**
     * Cancels all active permission-bound jobs in [host] for [permission], and revokes [grant]
     * on the attached [PerigeeEngine] when provided.
     */
    fun onPermissionRevoked(permission: String, grant: String? = null): Int {
        var cancelled = 0
        var firstFailure: Throwable? = null
        try {
            cancelled = host.onPermissionRevoked(permission)
        } catch (t: Throwable) {
            firstFailure = t
        }
        if (grant != null) {
            try {
                attachedEngine?.revokeGrant(grant)
            } catch (t: Throwable) {
                if (firstFailure == null) firstFailure = t else firstFailure.addSuppressed(t)
            }
        }
        if (firstFailure != null) throw firstFailure
        return cancelled
    }

    /**
     * Attaches activity-scoped listeners for [activity] using an opaque [ActivityToken].
     * Idempotent for an already-tracked activity; returns `null` if [host] is torn down.
     */
    fun onActivityCreated(activity: Any): ActivityToken? {
        val token = synchronized(lock) {
            if (host.isTornDown) return null
            activities[activity]?.let { return it }
            val label = activity::class.java.simpleName.ifEmpty { "Activity" }
            ActivityToken(nextTokenId.incrementAndGet(), label).also {
                activities[activity] = it
            }
        }
        try {
            host.attachActivity(token)
        } catch (t: Throwable) {
            synchronized(lock) { activities.remove(activity) }
            throw t
        }
        if (host.isTornDown) {
            synchronized(lock) {
                activities.remove(activity)
                startedActivities.remove(activity)
            }
            return null
        }
        return token
    }

    /**
     * Records [activity] as started (visible), forwarding [onForeground] when the first
     * activity enters the foreground.
     */
    fun onActivityStarted(activity: Any) {
        val enteredForeground = synchronized(lock) {
            if (host.isTornDown) return
            val wasEmpty = startedActivities.isEmpty()
            startedActivities[activity] = Unit
            wasEmpty
        }
        if (enteredForeground) {
            host.onForeground()
        }
    }

    /**
     * Records [activity] as stopped, forwarding [onBackground] when the last started
     * activity leaves the foreground.
     */
    fun onActivityStopped(activity: Any) {
        val enteredBackground = synchronized(lock) {
            if (startedActivities.remove(activity) == null) return
            startedActivities.isEmpty()
        }
        if (enteredBackground && !host.isTornDown) {
            host.onBackground()
        }
    }

    /**
     * Detaches all activity-scoped listeners for [activity] and drops the bridge's reference
     * so destroyed activities are never leaked across recreation. Idempotent.
     */
    fun onActivityDestroyed(activity: Any) {
        val token: ActivityToken?
        val enteredBackground: Boolean
        synchronized(lock) {
            token = activities.remove(activity)
            val wasStarted = startedActivities.remove(activity) != null
            enteredBackground = wasStarted && startedActivities.isEmpty()
        }
        if (enteredBackground && !host.isTornDown) {
            host.onBackground()
        }
        if (token != null) {
            host.detachActivity(token)
        }
    }

    /**
     * App-private receiver delivery helper. Validates [channel] and [payload] as a [NativeEvent]
     * and forwards it through [host.dispatchEvent] off the caller/OS callback thread.
     */
    fun deliver(
        channel: String,
        payload: Value,
        expiresAtMs: Long? = null,
    ): EventDispatchResult = host.dispatchEvent(
        NativeEvent(
            channel = channel,
            payload = payload,
            expiresAtMs = expiresAtMs,
        ),
    )

    /**
     * Returns an [Application.ActivityLifecycleCallbacks] adapter that forwards process startup
     * and activity create/start/stop/destroy callbacks to this bridge.
     */
    fun activityCallbacks(): Application.ActivityLifecycleCallbacks =
        object : Application.ActivityLifecycleCallbacks {
            override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {
                onStartup()
                this@AndroidNativeBridge.onActivityCreated(activity)
            }

            override fun onActivityStarted(activity: Activity) {
                this@AndroidNativeBridge.onActivityStarted(activity)
            }

            override fun onActivityResumed(activity: Activity) = Unit
            override fun onActivityPaused(activity: Activity) = Unit

            override fun onActivityStopped(activity: Activity) {
                this@AndroidNativeBridge.onActivityStopped(activity)
            }

            override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit

            override fun onActivityDestroyed(activity: Activity) {
                this@AndroidNativeBridge.onActivityDestroyed(activity)
            }
        }

    companion object {
        /** Creates a daemon background [EventDispatcher] for Android host event delivery. */
        fun backgroundDispatcher(
            threadName: String = BackgroundEventDispatcher.DEFAULT_THREAD_NAME,
        ): BackgroundEventDispatcher = BackgroundEventDispatcher(threadName)
    }
}
