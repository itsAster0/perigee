package dev.perigee.api

import java.util.Collections

/**
 * Plain data that can cross a native integration boundary into scripts.
 * Never holds functions, VM objects, or platform references.
 */
public sealed interface Value {
    public data object Null : Value
    public data class Bool(val value: Boolean) : Value
    public data class Number(val value: Double) : Value {
        init {
            require(value.isFinite()) { "number must be finite" }
        }
    }
    public data class Str(val value: String) : Value
    public data class List(val items: kotlin.collections.List<Value>) : Value
    public data class Record(val fields: Map<String, Value>) : Value

    /** Converts to plain host data accepted by [Protocol.encodeData]. */
    public fun toData(): Any? = when (this) {
        Null -> null
        is Bool -> value
        is Number -> value
        is Str -> value
        is List -> items.map { it.toData() }
        is Record -> fields.mapValues { (_, field) -> field.toData() }
    }

    public companion object {
        public fun record(vararg fields: Pair<String, Value>): Record = Record(fields.toMap())
        public fun list(vararg items: Value): List = List(items.toList())
    }
}

/** Platform build or manifest requirement declared by a [NativeIntegrationPlugin]. */
public enum class RequirementKind {
    Permission,
    ManifestEntry,
    Dependency,
    Receiver,
    Lifecycle,
}

/** One requirement that the host must explicitly accept for a target platform. */
public data class NativeRequirement(
    val kind: RequirementKind,
    val name: String,
    val value: String? = null,
) {
    init {
        require(name.isNotBlank()) { "requirement name must not be blank" }
    }
}

/** A validated OS or host event routed to a channel handler or live consumer. */
public data class NativeEvent(
    val channel: String,
    val payload: Value,
    /** Millisecond timestamp at which this event expires (`clockMs() >= expiresAtMs`), or `null` if none. */
    val expiresAtMs: Long? = null,
) {
    init {
        require(channel.isNotBlank()) { "event channel must not be blank" }
    }
}

/** Process-level lifecycle transitions owned by the host application. */
public enum class HostLifecycleEvent {
    Startup,
    Foreground,
    Background,
    Teardown,
}

/** Process-wide lifecycle listener registered once per host. */
public fun interface AppLifecycleListener {
    public fun onLifecycle(event: HostLifecycleEvent)
}

/** Listener scoped to a single activity or scene instance. */
public interface ActivityLifecycleListener {
    public fun onAttach(activityToken: Any)
    public fun onDetach(activityToken: Any)
}

/** Live consumer of [NativeEvent]s, such as a headless context or subscription bridge. */
public fun interface NativeEventConsumer {
    /** Returns `true` if accepted, or `false` when no consumer is live or the event is rejected. */
    public fun onEvent(event: NativeEvent): Boolean
}

/** Schedules native event delivery off the OS callback thread. */
public fun interface EventDispatcher {
    public fun dispatch(block: () -> Unit)
}

/** Checks whether an OS runtime permission is currently granted. */
public fun interface PermissionChecker {
    public fun isGranted(permission: String): Boolean
}

/** Extension registrar passed to [NativeIntegrationPlugin.register]. */
public interface NativeRegistrar {
    /** Declares a platform requirement that the host must explicitly accept. */
    public fun requirement(requirement: NativeRequirement)

    /** Registers a process-wide lifecycle listener once. */
    public fun appListener(listener: AppLifecycleListener)

    /** Registers a factory whose listener is attached per activity instance and discarded on detach. */
    public fun activityListener(factory: () -> ActivityLifecycleListener)

    /** Registers an app-private receiver hook for [channel]. Duplicate channels are rejected. */
    public fun receiver(channel: String, handler: (NativeEvent) -> Unit)
}

/** Platform-neutral contract implemented by native integration plugins. */
public interface NativeIntegrationPlugin {
    public val id: String
    public val platforms: Set<String>
    public val requiresPlugins: Set<String> get() = emptySet()

    public fun register(registrar: NativeRegistrar)
}

public enum class NativeIntegrationError {
    DuplicatePlugin,
    MissingDependency,
    UnacceptedRequirement,
    ConflictingRequirement,
    ConflictingReceiver,
    RequiredPluginMissing,
    PermissionDenied,
    InvalidConfiguration,
}

public class NativeIntegrationException(
    public val error: NativeIntegrationError,
    message: String,
) : Exception("$error: $message")

/** Result of checking required and optional plugin capabilities for the active platform. */
public data class CapabilityReport(
    val platform: String,
    val availableOptional: Set<String>,
    val missingOptional: Set<String>,
)

/** Outcome of submitting a [NativeEvent] to [NativeIntegrationHost.dispatchEvent]. */
public enum class EventDispatchResult {
    Dispatched,
    Queued,
    Expired,
    QueueFull,
    TornDown,
}

/** Snapshot of event delivery counters owned by [NativeIntegrationHost]. */
public data class EventStats(
    val delivered: Long,
    val expired: Long,
    val droppedFull: Long,
    val rejected: Long,
    val queued: Int,
    val queuedBytes: Int = 0,
    val failed: Long = 0L,
)

/**
 * Pure JVM coordinator owned by the app host.
 *
 * Validates plugin composition and platform requirements at construction time, owns process and
 * activity lifecycle fan-out, and routes [NativeEvent]s off the caller thread through an injected
 * [EventDispatcher] with expiry and bounded queueing.
 */
public class NativeIntegrationHost private constructor(
    public val platform: String,
    public val activePlugins: Set<String>,
    private val skippedPluginPlatforms: Map<String, Set<String>>,
    public val requirements: Set<NativeRequirement>,
    private val appListeners: List<AppLifecycleListener>,
    private val activityListenerFactories: List<() -> ActivityLifecycleListener>,
    private val receivers: Map<String, (NativeEvent) -> Unit>,
    private val dispatcher: EventDispatcher,
    private val clockMs: () -> Long,
    private val maxQueuedEvents: Int,
    private val maxQueuedBytes: Int,
    private val onDeliveryError: ((NativeEvent, Throwable) -> Unit)?,
) {
    private class PermissionJob(
        val permission: String,
        val onRevoked: () -> Unit,
    )

    private class QueuedEvent(
        val event: NativeEvent,
        val bytes: Int,
    )

    private sealed class DeferredDelivery(
        val event: NativeEvent,
        val bytes: Int,
    ) {
        class Receiver(
            event: NativeEvent,
            bytes: Int,
            val handler: (NativeEvent) -> Unit,
        ) : DeferredDelivery(event, bytes)

        class Consumer(
            event: NativeEvent,
            bytes: Int,
        ) : DeferredDelivery(event, bytes)
    }

    private sealed interface DeliveryWork {
        val event: NativeEvent

        class Receiver(
            override val event: NativeEvent,
            val handler: (NativeEvent) -> Unit,
        ) : DeliveryWork

        class Consumer(
            override val event: NativeEvent,
            val target: NativeEventConsumer,
        ) : DeliveryWork
    }

    private val lock = Any()
    private var started = false
    private var tornDown = false
    private var foreground: Boolean? = null
    private val activeActivities = LinkedHashMap<Any, MutableList<ActivityLifecycleListener>>()
    private var permissionChecker: PermissionChecker = PermissionChecker { false }
    private var nextPermissionJobId = 0L
    private val permissionJobs = LinkedHashMap<String, PermissionJob>()
    private var consumer: NativeEventConsumer? = null
    private val pendingQueue = ArrayDeque<QueuedEvent>()
    private var pendingBytes = 0
    private val deferredQueue = ArrayDeque<DeferredDelivery>()
    private var deferredBytes = 0
    private var drainScheduled = false
    private var deliveredCount = 0L
    private var expiredCount = 0L
    private var droppedFullCount = 0L
    private var rejectedCount = 0L
    private var failedCount = 0L

    public val registeredChannels: Set<String> get() = Collections.unmodifiableSet(receivers.keys)

    public val isStarted: Boolean get() = synchronized(lock) { started }

    public val isTornDown: Boolean get() = synchronized(lock) { tornDown }

    public val attachedActivityCount: Int get() = synchronized(lock) { activeActivities.size }

    public val queuedEventCount: Int get() = synchronized(lock) { pendingQueue.size + deferredQueue.size }

    public val queuedBytes: Int get() = synchronized(lock) { pendingBytes + deferredBytes }

    public val activePermissionJobCount: Int get() = synchronized(lock) { permissionJobs.size }

    /** Replaces the OS permission checker used by [startPermissionJob]. */
    public fun setPermissionChecker(checker: PermissionChecker) {
        synchronized(lock) {
            permissionChecker = checker
        }
    }

    /**
     * Checks [permission] via the installed [PermissionChecker] and registers an active job whose
     * [onRevoked] callback runs at most once if [permission] is revoked or the host tears down.
     */
    public fun startPermissionJob(permission: String, onRevoked: () -> Unit): Result<String> {
        if (permission.isBlank()) {
            return Result.failure(
                NativeIntegrationException(
                    NativeIntegrationError.PermissionDenied,
                    "permission must not be blank",
                ),
            )
        }
        synchronized(lock) {
            if (tornDown) {
                return Result.failure(
                    NativeIntegrationException(
                        NativeIntegrationError.PermissionDenied,
                        "host is torn down; permission '$permission' cannot start a job",
                    ),
                )
            }
            if (!permissionChecker.isGranted(permission)) {
                return Result.failure(
                    NativeIntegrationException(
                        NativeIntegrationError.PermissionDenied,
                        "permission '$permission' is denied",
                    ),
                )
            }
            val jobId = "perm-job-${++nextPermissionJobId}"
            permissionJobs[jobId] = PermissionJob(permission, onRevoked)
            return Result.success(jobId)
        }
    }

    /** Marks a permission-bound job complete so later revocations will not cancel it. */
    public fun finishPermissionJob(jobId: String): Boolean = synchronized(lock) {
        permissionJobs.remove(jobId) != null
    }

    /**
     * Cancels all active jobs bound to [permission], invoking each job's `onRevoked` callback
     * exactly once outside the lock, and returns how many jobs were cancelled.
     */
    public fun onPermissionRevoked(permission: String): Int {
        val cancelled = ArrayList<() -> Unit>()
        synchronized(lock) {
            val iterator = permissionJobs.entries.iterator()
            while (iterator.hasNext()) {
                val entry = iterator.next()
                if (entry.value.permission == permission) {
                    cancelled += entry.value.onRevoked
                    iterator.remove()
                }
            }
        }
        var firstFailure: Throwable? = null
        for (callback in cancelled) {
            try {
                callback()
            } catch (t: Throwable) {
                if (firstFailure == null) firstFailure = t else firstFailure.addSuppressed(t)
            }
        }
        if (firstFailure != null) throw firstFailure
        return cancelled.size
    }

    public fun hasPlugin(id: String): Boolean = id in activePlugins

    /** Throws [NativeIntegrationException] if [id] is not active on [platform]. */
    public fun requirePlugin(id: String) {
        if (hasPlugin(id)) return
        val supported = skippedPluginPlatforms[id]
        val detail = if (supported != null) {
            "required plugin '$id' is not supported on platform '$platform' (supports: ${supported.sorted()})"
        } else {
            "required plugin '$id' is not registered on platform '$platform'"
        }
        throw NativeIntegrationException(NativeIntegrationError.RequiredPluginMissing, detail)
    }

    /**
     * Validates all [required] plugin IDs are active and partitions [optional] IDs into available
     * and missing sets so callers can choose declared fallbacks cleanly.
     */
    public fun checkAvailability(
        required: Set<String> = emptySet(),
        optional: Set<String> = emptySet(),
    ): CapabilityReport {
        for (id in required) {
            requirePlugin(id)
        }
        val available = LinkedHashSet<String>()
        val missing = LinkedHashSet<String>()
        for (id in optional) {
            if (hasPlugin(id)) available += id else missing += id
        }
        return CapabilityReport(
            platform = platform,
            availableOptional = available,
            missingOptional = missing,
        )
    }

    /** Dispatches [HostLifecycleEvent.Startup] once per process. Idempotent. */
    public fun onStartup() {
        val shouldDispatch = synchronized(lock) {
            if (started || tornDown) {
                false
            } else {
                started = true
                true
            }
        }
        if (shouldDispatch) {
            dispatchLifecycle(HostLifecycleEvent.Startup)
        }
    }

    /** Dispatches [HostLifecycleEvent.Foreground] once per transition into the foreground. */
    public fun onForeground() {
        val shouldDispatch = synchronized(lock) {
            if (tornDown || foreground == true) {
                false
            } else {
                foreground = true
                true
            }
        }
        if (shouldDispatch) {
            dispatchLifecycle(HostLifecycleEvent.Foreground)
        }
    }

    /** Dispatches [HostLifecycleEvent.Background] once per transition into the background. */
    public fun onBackground() {
        val shouldDispatch = synchronized(lock) {
            if (tornDown || foreground == false) {
                false
            } else {
                foreground = false
                true
            }
        }
        if (shouldDispatch) {
            dispatchLifecycle(HostLifecycleEvent.Background)
        }
    }

    /**
     * Detaches any remaining activities, drops queued events, detaches the event consumer, and
     * dispatches [HostLifecycleEvent.Teardown] once. Idempotent.
     */
    public fun onTeardown() {
        val remainingActivities: List<Pair<Any, List<ActivityLifecycleListener>>>
        val remainingPermissionJobs: List<() -> Unit>
        val shouldDispatch = synchronized(lock) {
            if (tornDown) {
                remainingActivities = emptyList()
                remainingPermissionJobs = emptyList()
                false
            } else {
                tornDown = true
                consumer = null
                pendingQueue.clear()
                pendingBytes = 0
                deferredQueue.clear()
                deferredBytes = 0
                drainScheduled = false
                remainingActivities = activeActivities.entries.map { (token, listeners) -> token to listeners.toList() }
                activeActivities.clear()
                remainingPermissionJobs = permissionJobs.values.map { it.onRevoked }
                permissionJobs.clear()
                true
            }
        }
        if (!shouldDispatch) return

        var firstFailure: Throwable? = null
        for (callback in remainingPermissionJobs.asReversed()) {
            try {
                callback()
            } catch (t: Throwable) {
                if (firstFailure == null) firstFailure = t else firstFailure.addSuppressed(t)
            }
        }
        for ((token, listeners) in remainingActivities.asReversed()) {
            firstFailure = detachListeners(token, listeners, firstFailure)
        }
        for (listener in appListeners.asReversed()) {
            try {
                listener.onLifecycle(HostLifecycleEvent.Teardown)
            } catch (t: Throwable) {
                if (firstFailure == null) firstFailure = t else firstFailure.addSuppressed(t)
            }
        }
        if (firstFailure != null) throw firstFailure
    }

    /**
     * Attaches fresh activity listeners for [activityToken]. Calling again for an already-attached
     * token is a no-op. If any listener throws during [ActivityLifecycleListener.onAttach],
     * already-attached listeners are detached in reverse order before rethrowing.
     */
    public fun attachActivity(activityToken: Any) {
        val shouldCreate = synchronized(lock) { !tornDown && activityToken !in activeActivities }
        if (!shouldCreate) return

        val created = activityListenerFactories.map { factory -> factory() }
        val attached = ArrayList<ActivityLifecycleListener>(created.size)
        val installed = synchronized(lock) {
            if (tornDown || activityToken in activeActivities) {
                false
            } else {
                activeActivities[activityToken] = attached
                true
            }
        }
        if (!installed) return

        for (listener in created) {
            val stillTracked = synchronized(lock) {
                !tornDown && activeActivities[activityToken] === attached
            }
            if (!stillTracked) return

            try {
                listener.onAttach(activityToken)
            } catch (t: Throwable) {
                val toRollback = synchronized(lock) {
                    if (activeActivities[activityToken] === attached) {
                        activeActivities.remove(activityToken)
                        attached.toList()
                    } else {
                        emptyList()
                    }
                }
                if (toRollback.isNotEmpty()) {
                    detachListeners(activityToken, toRollback, t)
                }
                throw t
            }

            val recorded = synchronized(lock) {
                if (!tornDown && activeActivities[activityToken] === attached) {
                    attached += listener
                    true
                } else {
                    false
                }
            }
            if (!recorded) {
                val failure = detachListeners(activityToken, listOf(listener), null)
                if (failure != null) throw failure
                return
            }
        }
    }

    /** Detaches and discards all activity listeners bound to [activityToken]. Idempotent. */
    public fun detachActivity(activityToken: Any) {
        val removed = synchronized(lock) { activeActivities.remove(activityToken)?.toList() } ?: return
        val failure = detachListeners(activityToken, removed, null)
        if (failure != null) throw failure
    }

    /**
     * Installs, replaces, or clears the live [NativeEventConsumer] for events without a plugin
     * receiver.
     *
     * Installing or replacing a consumer prevents any further deliveries to the previous consumer
     * while preserving offline-buffered events in FIFO order. Replacing or clearing the consumer
     * cancels consumer-targeted deferred deliveries while keeping offline-buffered events queued
     * until a consumer attaches, they expire, or [clearQueuedEvents] is called.
     */
    public fun setEventConsumer(consumer: NativeEventConsumer?) {
        val shouldSchedule = synchronized(lock) {
            if (tornDown) return
            if (this.consumer != null) {
                val iterator = deferredQueue.iterator()
                while (iterator.hasNext()) {
                    val entry = iterator.next()
                    if (entry is DeferredDelivery.Consumer) {
                        deferredBytes -= entry.bytes
                        iterator.remove()
                    }
                }
            }
            this.consumer = consumer
            if (!drainScheduled && hasDeliverableWorkLocked()) {
                drainScheduled = true
                true
            } else {
                false
            }
        }
        if (shouldSchedule) {
            scheduleDrain()
        }
    }

    /** Discards all currently offline-buffered events, returning how many were removed. */
    public fun clearQueuedEvents(): Int = synchronized(lock) {
        val removed = pendingQueue.size
        pendingQueue.clear()
        pendingBytes = 0
        removed
    }

    /**
     * Routes [event] off the caller thread through [dispatcher] to a registered channel receiver
     * or live [NativeEventConsumer], or buffers it when no consumer is ready. All retained events
     * (waiting or deferred on a stalled dispatcher) are bounded by count and bytes.
     */
    public fun dispatchEvent(event: NativeEvent): EventDispatchResult {
        val eventBytes = estimateEventBytes(event)
        var shouldSchedule = false

        val result = synchronized(lock) {
            if (tornDown) return@synchronized EventDispatchResult.TornDown

            val now = clockMs()
            if (isExpired(event, now)) {
                expiredCount++
                return@synchronized EventDispatchResult.Expired
            }

            pruneExpiredLocked(now)
            val retainedCount = pendingQueue.size + deferredQueue.size
            val retainedBytes = pendingBytes + deferredBytes
            val deliveryCountLimit = if (maxQueuedEvents == 0) 1 else maxQueuedEvents

            val receiver = receivers[event.channel]
            if (receiver != null) {
                if (retainedCount >= deliveryCountLimit || eventBytes > maxQueuedBytes - retainedBytes) {
                    droppedFullCount++
                    return@synchronized EventDispatchResult.QueueFull
                }
                deferredQueue.addLast(DeferredDelivery.Receiver(event, eventBytes, receiver))
                deferredBytes += eventBytes
                if (!drainScheduled) {
                    drainScheduled = true
                    shouldSchedule = true
                }
                return@synchronized EventDispatchResult.Dispatched
            }

            if (consumer != null) {
                if (retainedCount >= deliveryCountLimit || eventBytes > maxQueuedBytes - retainedBytes) {
                    droppedFullCount++
                    return@synchronized EventDispatchResult.QueueFull
                }
                deferredQueue.addLast(DeferredDelivery.Consumer(event, eventBytes))
                deferredBytes += eventBytes
                if (!drainScheduled) {
                    drainScheduled = true
                    shouldSchedule = true
                }
                return@synchronized EventDispatchResult.Dispatched
            }

            if (maxQueuedEvents == 0 ||
                retainedCount >= maxQueuedEvents ||
                eventBytes > maxQueuedBytes - retainedBytes
            ) {
                droppedFullCount++
                return@synchronized EventDispatchResult.QueueFull
            }

            pendingQueue.addLast(QueuedEvent(event, eventBytes))
            pendingBytes += eventBytes
            EventDispatchResult.Queued
        }

        if (shouldSchedule) {
            scheduleDrain()
        }
        return result
    }

    public fun eventStats(): EventStats = synchronized(lock) {
        EventStats(
            delivered = deliveredCount,
            expired = expiredCount,
            droppedFull = droppedFullCount,
            rejected = rejectedCount,
            queued = pendingQueue.size + deferredQueue.size,
            queuedBytes = pendingBytes + deferredBytes,
            failed = failedCount,
        )
    }

    private fun hasDeliverableWorkLocked(): Boolean =
        deferredQueue.isNotEmpty() || (consumer != null && pendingQueue.isNotEmpty())

    private fun scheduleDrain() {
        try {
            dispatcher.dispatch { drainDeliveries() }
        } catch (t: Throwable) {
            synchronized(lock) { drainScheduled = false }
            throw t
        }
    }

    private fun drainDeliveries() {
        try {
            while (true) {
                val work: DeliveryWork? = synchronized(lock) {
                    if (tornDown) {
                        drainScheduled = false
                        return@synchronized null
                    }
                    pruneExpiredLocked(clockMs())
                    val activeConsumer = consumer
                    when {
                        activeConsumer != null && pendingQueue.isNotEmpty() -> {
                            val next = pendingQueue.removeFirst()
                            pendingBytes -= next.bytes
                            DeliveryWork.Consumer(next.event, activeConsumer)
                        }
                        deferredQueue.isNotEmpty() -> {
                            val next = deferredQueue.removeFirst()
                            deferredBytes -= next.bytes
                            when (next) {
                                is DeferredDelivery.Receiver -> DeliveryWork.Receiver(next.event, next.handler)
                                is DeferredDelivery.Consumer -> {
                                    if (activeConsumer != null) {
                                        DeliveryWork.Consumer(next.event, activeConsumer)
                                    } else {
                                        null
                                    }
                                }
                            }
                        }
                        else -> {
                            drainScheduled = false
                            null
                        }
                    }
                }
                if (work == null) {
                    val done = synchronized(lock) { !drainScheduled }
                    if (done) return
                    continue
                }
                when (work) {
                    is DeliveryWork.Receiver -> {
                        val failure = try {
                            work.handler(work.event)
                            null
                        } catch (t: Throwable) {
                            t
                        }
                        if (failure == null) {
                            synchronized(lock) { deliveredCount++ }
                        } else {
                            synchronized(lock) { failedCount++ }
                            reportDeliveryError(work.event, failure)
                        }
                    }
                    is DeliveryWork.Consumer -> {
                        var accepted = false
                        val failure = try {
                            accepted = work.target.onEvent(work.event)
                            null
                        } catch (t: Throwable) {
                            t
                        }
                        if (failure == null) {
                            synchronized(lock) {
                                if (accepted) deliveredCount++ else rejectedCount++
                            }
                        } else {
                            synchronized(lock) { failedCount++ }
                            reportDeliveryError(work.event, failure)
                        }
                    }
                }
            }
        } catch (t: Throwable) {
            synchronized(lock) { drainScheduled = false }
            throw t
        }
    }

    private fun reportDeliveryError(event: NativeEvent, error: Throwable) {
        val hook = onDeliveryError ?: return
        try {
            hook(event, error)
        } catch (_: Throwable) {
            // Error hooks must not abort remaining deliveries or wedge the drain loop.
        }
    }

    private fun pruneExpiredLocked(nowMs: Long) {
        val pendingIterator = pendingQueue.iterator()
        while (pendingIterator.hasNext()) {
            val entry = pendingIterator.next()
            if (isExpired(entry.event, nowMs)) {
                pendingBytes -= entry.bytes
                pendingIterator.remove()
                expiredCount++
            }
        }
        val deferredIterator = deferredQueue.iterator()
        while (deferredIterator.hasNext()) {
            val entry = deferredIterator.next()
            if (isExpired(entry.event, nowMs)) {
                deferredBytes -= entry.bytes
                deferredIterator.remove()
                expiredCount++
            }
        }
    }

    private fun dispatchLifecycle(event: HostLifecycleEvent) {
        var firstFailure: Throwable? = null
        for (listener in appListeners) {
            try {
                listener.onLifecycle(event)
            } catch (t: Throwable) {
                if (firstFailure == null) firstFailure = t else firstFailure.addSuppressed(t)
            }
        }
        if (firstFailure != null) throw firstFailure
    }

    private fun detachListeners(
        token: Any,
        listeners: List<ActivityLifecycleListener>,
        existingFailure: Throwable?,
    ): Throwable? {
        var firstFailure = existingFailure
        for (listener in listeners.asReversed()) {
            try {
                listener.onDetach(token)
            } catch (t: Throwable) {
                if (firstFailure == null) firstFailure = t else firstFailure.addSuppressed(t)
            }
        }
        return firstFailure
    }

    private fun isExpired(event: NativeEvent, nowMs: Long): Boolean {
        val expiresAt = event.expiresAtMs ?: return false
        return nowMs >= expiresAt
    }

    public companion object {
        public const val DEFAULT_MAX_QUEUED_EVENTS: Int = 64
        public const val DEFAULT_MAX_QUEUED_BYTES: Int = 256 * 1024

        private fun utf8ByteCount(text: String): Long {
            var bytes = 0L
            var i = 0
            while (i < text.length) {
                val ch = text[i]
                when {
                    ch.code < 0x80 -> bytes += 1L
                    ch.code < 0x800 -> bytes += 2L
                    Character.isHighSurrogate(ch) && i + 1 < text.length && Character.isLowSurrogate(text[i + 1]) -> {
                        bytes += 4L
                        i++
                    }
                    else -> bytes += 3L
                }
                i++
            }
            return bytes
        }

        private fun estimateValueBytes(value: Value): Long = when (value) {
            Value.Null -> 8L
            is Value.Bool -> 8L
            is Value.Number -> 16L
            is Value.Str -> 16L + utf8ByteCount(value.value)
            is Value.List -> {
                var total = 24L
                for (item in value.items) {
                    total = (total + estimateValueBytes(item)).coerceAtMost(Int.MAX_VALUE.toLong())
                }
                total
            }
            is Value.Record -> {
                var total = 32L
                for ((key, field) in value.fields) {
                    total = (total + 16L + utf8ByteCount(key) + estimateValueBytes(field))
                        .coerceAtMost(Int.MAX_VALUE.toLong())
                }
                total
            }
        }

        private fun estimateEventBytes(event: NativeEvent): Int {
            val total = 32L + utf8ByteCount(event.channel) + estimateValueBytes(event.payload)
            return total.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
        }

        public fun create(
            platform: String,
            plugins: List<NativeIntegrationPlugin> = emptyList(),
            acceptedRequirements: Set<NativeRequirement> = emptySet(),
            dispatcher: EventDispatcher,
            clockMs: () -> Long = System::currentTimeMillis,
            maxQueuedEvents: Int = DEFAULT_MAX_QUEUED_EVENTS,
            maxQueuedBytes: Int = DEFAULT_MAX_QUEUED_BYTES,
            onDeliveryError: ((NativeEvent, Throwable) -> Unit)? = null,
        ): NativeIntegrationHost {
            if (platform.isBlank()) {
                throw NativeIntegrationException(
                    NativeIntegrationError.InvalidConfiguration,
                    "platform must not be blank",
                )
            }
            if (maxQueuedEvents < 0) {
                throw NativeIntegrationException(
                    NativeIntegrationError.InvalidConfiguration,
                    "maxQueuedEvents must not be negative: $maxQueuedEvents",
                )
            }
            if (maxQueuedBytes < 0) {
                throw NativeIntegrationException(
                    NativeIntegrationError.InvalidConfiguration,
                    "maxQueuedBytes must not be negative: $maxQueuedBytes",
                )
            }

            val allPlugins = LinkedHashMap<String, NativeIntegrationPlugin>(plugins.size)
            for (plugin in plugins) {
                if (plugin.id.isBlank()) {
                    throw NativeIntegrationException(
                        NativeIntegrationError.InvalidConfiguration,
                        "plugin ID must not be blank",
                    )
                }
                if (plugin.platforms.isEmpty() || plugin.platforms.any { it.isBlank() }) {
                    throw NativeIntegrationException(
                        NativeIntegrationError.InvalidConfiguration,
                        "plugin '${plugin.id}' must declare at least one non-blank platform",
                    )
                }
                if (plugin.id in allPlugins) {
                    throw NativeIntegrationException(
                        NativeIntegrationError.DuplicatePlugin,
                        "duplicate plugin ID '${plugin.id}'",
                    )
                }
                allPlugins[plugin.id] = plugin
            }

            val activeList = ArrayList<NativeIntegrationPlugin>()
            val activeIds = LinkedHashSet<String>()
            val skippedPlatforms = LinkedHashMap<String, Set<String>>()
            for (plugin in plugins) {
                if (platform in plugin.platforms) {
                    activeList += plugin
                    activeIds += plugin.id
                } else {
                    skippedPlatforms[plugin.id] = plugin.platforms.toSet()
                }
            }

            for (plugin in activeList) {
                for (dependency in plugin.requiresPlugins) {
                    if (dependency !in activeIds) {
                        val skipped = allPlugins[dependency]
                        val detail = if (skipped != null) {
                            "plugin '${plugin.id}' requires plugin '$dependency', which does not support " +
                                "platform '$platform' (supports: ${skipped.platforms.sorted()})"
                        } else {
                            "plugin '${plugin.id}' requires missing plugin '$dependency'"
                        }
                        throw NativeIntegrationException(NativeIntegrationError.MissingDependency, detail)
                    }
                }
            }

            val requirementsByKey = LinkedHashMap<Pair<RequirementKind, String>, Pair<String, NativeRequirement>>()
            val declaredRequirements = ArrayList<Pair<String, NativeRequirement>>()
            val allRequirements = LinkedHashSet<NativeRequirement>()
            val appListeners = ArrayList<AppLifecycleListener>()
            val activityFactories = ArrayList<() -> ActivityLifecycleListener>()
            val receivers = LinkedHashMap<String, Pair<String, (NativeEvent) -> Unit>>()

            for (plugin in activeList) {
                val registrar = object : NativeRegistrar {
                    override fun requirement(requirement: NativeRequirement) {
                        val key = requirement.kind to requirement.name
                        val existing = requirementsByKey[key]
                        if (existing != null) {
                            val (otherPluginId, existingReq) = existing
                            if (existingReq.value != requirement.value) {
                                throw NativeIntegrationException(
                                    NativeIntegrationError.ConflictingRequirement,
                                    "conflicting ${requirement.kind} requirement '${requirement.name}': " +
                                        "plugin '$otherPluginId' declared '${existingReq.value}' while " +
                                        "plugin '${plugin.id}' declared '${requirement.value}'",
                                )
                            }
                            if (requirement.kind == RequirementKind.Receiver && otherPluginId != plugin.id) {
                                throw NativeIntegrationException(
                                    NativeIntegrationError.ConflictingRequirement,
                                    "conflicting Receiver requirement '${requirement.name}': " +
                                        "declared by both '$otherPluginId' and '${plugin.id}'",
                                )
                            }
                        } else {
                            requirementsByKey[key] = plugin.id to requirement
                        }
                        declaredRequirements += plugin.id to requirement
                        allRequirements += requirement
                    }

                    override fun appListener(listener: AppLifecycleListener) {
                        appListeners += listener
                    }

                    override fun activityListener(factory: () -> ActivityLifecycleListener) {
                        activityFactories += factory
                    }

                    override fun receiver(channel: String, handler: (NativeEvent) -> Unit) {
                        if (channel.isBlank()) {
                            throw NativeIntegrationException(
                                NativeIntegrationError.InvalidConfiguration,
                                "plugin '${plugin.id}' registered a blank receiver channel",
                            )
                        }
                        val existing = receivers[channel]
                        if (existing != null) {
                            throw NativeIntegrationException(
                                NativeIntegrationError.ConflictingReceiver,
                                "conflicting receiver for channel '$channel': " +
                                    "registered by both '${existing.first}' and '${plugin.id}'",
                            )
                        }
                        receivers[channel] = plugin.id to handler
                    }
                }
                plugin.register(registrar)
            }

            for ((pluginId, req) in declaredRequirements) {
                if (req !in acceptedRequirements) {
                    val valueSuffix = req.value?.let { "='$it'" } ?: ""
                    throw NativeIntegrationException(
                        NativeIntegrationError.UnacceptedRequirement,
                        "plugin '$pluginId' requires unaccepted ${req.kind} '${req.name}'$valueSuffix on platform '$platform'",
                    )
                }
            }

            return NativeIntegrationHost(
                platform = platform,
                activePlugins = Collections.unmodifiableSet(activeIds),
                skippedPluginPlatforms = skippedPlatforms,
                requirements = Collections.unmodifiableSet(allRequirements),
                appListeners = appListeners,
                activityListenerFactories = activityFactories,
                receivers = receivers.mapValues { (_, pair) -> pair.second },
                dispatcher = dispatcher,
                clockMs = clockMs,
                maxQueuedEvents = maxQueuedEvents,
                maxQueuedBytes = maxQueuedBytes,
                onDeliveryError = onDeliveryError,
            )
        }
    }
}
