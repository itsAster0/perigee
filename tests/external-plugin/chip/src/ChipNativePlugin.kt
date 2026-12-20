package dev.example.chips

import dev.perigee.api.ActivityLifecycleListener
import dev.perigee.api.EventDispatcher
import dev.perigee.api.HostLifecycleEvent
import dev.perigee.api.NativeEvent
import dev.perigee.api.NativeEventConsumer
import dev.perigee.api.NativeIntegrationPlugin
import dev.perigee.api.NativeRegistrar
import dev.perigee.api.NativeRequirement
import dev.perigee.api.RequirementKind
import dev.perigee.api.Value
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/** Subscription handle for a live platform listener registered on [ChipNativePlugin]. */
fun interface ChipListenerSubscription : AutoCloseable {
    override fun close()
}

/**
 * Unprivileged Android-only [NativeIntegrationPlugin] fixture built solely against public
 * `dev.perigee.api` contracts.
 *
 * Declares an app-private receiver on [EVENT_CHANNEL] and an activity-scoped lifecycle listener
 * that tracks attach/detach counts cleanly across activity recreation.
 */
class ChipNativePlugin : NativeIntegrationPlugin {
    override val id: String = PLUGIN_ID
    override val platforms: Set<String> = setOf("android")

    private val lock = Any()
    private val _lifecycleHistory = ArrayList<HostLifecycleEvent>()
    private val _deliveredEvents = ArrayList<NativeEvent>()
    private val _activeTokens = LinkedHashSet<Any>()
    private val _attachCount = AtomicInteger(0)
    private val _detachCount = AtomicInteger(0)
    private val _listenerErrors = AtomicInteger(0)
    private val listeners = CopyOnWriteArrayList<ListenerEntry>()
    private val tornDown = AtomicBoolean(false)

    val lifecycleHistory: List<HostLifecycleEvent>
        get() = synchronized(lock) { _lifecycleHistory.toList() }

    val deliveredEvents: List<NativeEvent>
        get() = synchronized(lock) { _deliveredEvents.toList() }

    val attachCount: Int get() = _attachCount.get()
    val detachCount: Int get() = _detachCount.get()
    val activeActivityCount: Int get() = synchronized(lock) { _activeTokens.size }
    val activeTokens: Set<Any> get() = synchronized(lock) { _activeTokens.toSet() }
    val activeListenerCount: Int get() = listeners.size
    val listenerErrorCount: Int get() = _listenerErrors.get()

    override fun register(registrar: NativeRegistrar) {
        registrar.requirement(RECEIVER_REQUIREMENT)
        registrar.requirement(LIFECYCLE_REQUIREMENT)

        registrar.appListener { event ->
            synchronized(lock) { _lifecycleHistory += event }
            if (event == HostLifecycleEvent.Teardown) {
                tornDown.set(true)
                disconnectAllListeners()
            }
        }

        registrar.activityListener {
            object : ActivityLifecycleListener {
                private val detached = AtomicBoolean(false)

                override fun onAttach(activityToken: Any) {
                    synchronized(lock) { _activeTokens += activityToken }
                    _attachCount.incrementAndGet()
                }

                override fun onDetach(activityToken: Any) {
                    if (detached.compareAndSet(false, true)) {
                        synchronized(lock) { _activeTokens -= activityToken }
                        _detachCount.incrementAndGet()
                    }
                }
            }
        }

        registrar.receiver(EVENT_CHANNEL) { event ->
            handleEvent(event)
        }
    }

    /**
     * Subscribes a live [NativeEventConsumer] to app-private events on [EVENT_CHANNEL].
     *
     * Pass an optional [observerDispatcher] to isolate slow or passive observers from the
     * primary event delivery thread. [onDisconnect] is guaranteed to run at most once even
     * when disposal races with late events or host teardown.
     */
    fun addListener(
        consumer: NativeEventConsumer,
        observerDispatcher: EventDispatcher? = null,
        onDisconnect: () -> Unit = {},
    ): ChipListenerSubscription {
        val entry = ListenerEntry(consumer, observerDispatcher, onDisconnect)
        if (tornDown.get()) {
            entry.disconnect()
            return ChipListenerSubscription { entry.disconnect() }
        }
        listeners += entry
        if (tornDown.get()) {
            listeners.remove(entry)
            entry.disconnect()
        }
        return ChipListenerSubscription {
            listeners.remove(entry)
            entry.disconnect()
        }
    }

    private fun handleEvent(event: NativeEvent) {
        if (tornDown.get()) return
        synchronized(lock) { _deliveredEvents += event }
        for (entry in listeners) {
            entry.deliver(event) { _listenerErrors.incrementAndGet() }
        }
    }

    private fun disconnectAllListeners() {
        val snapshot = listeners.toList()
        listeners.clear()
        for (entry in snapshot) {
            entry.disconnect()
        }
    }

    private class ListenerEntry(
        private val consumer: NativeEventConsumer,
        private val observerDispatcher: EventDispatcher?,
        private val onDisconnect: () -> Unit,
    ) {
        private val deliveryLock = Any()
        private val disconnected = AtomicBoolean(false)

        fun deliver(event: NativeEvent, onError: () -> Unit) {
            val targetDispatcher = observerDispatcher
            if (targetDispatcher != null) {
                if (disconnected.get()) return
                targetDispatcher.dispatch {
                    if (disconnected.get()) return@dispatch
                    try {
                        consumer.onEvent(event)
                    } catch (_: Throwable) {
                        onError()
                    }
                }
            } else {
                synchronized(deliveryLock) {
                    if (disconnected.get()) return
                    try {
                        consumer.onEvent(event)
                    } catch (_: Throwable) {
                        onError()
                    }
                }
            }
        }

        fun disconnect() {
            val shouldNotify = if (observerDispatcher != null) {
                disconnected.compareAndSet(false, true)
            } else {
                synchronized(deliveryLock) {
                    disconnected.compareAndSet(false, true)
                }
            }
            if (shouldNotify) {
                onDisconnect()
            }
        }
    }

    companion object {
        const val PLUGIN_ID: String = "@example/chip-native"
        const val EVENT_CHANNEL: String = "@example/chip/event"
        const val RECEIVER_ACTION: String = "dev.example.chiphost.CHIP_EVENT"

        val RECEIVER_REQUIREMENT: NativeRequirement =
            NativeRequirement(RequirementKind.Receiver, RECEIVER_ACTION)
        val LIFECYCLE_REQUIREMENT: NativeRequirement =
            NativeRequirement(RequirementKind.Lifecycle, "activity")
        val REQUIREMENTS: Set<NativeRequirement> =
            setOf(RECEIVER_REQUIREMENT, LIFECYCLE_REQUIREMENT)

        /** Extracts a plain label string from a [NativeEvent] payload, or `null` if absent. */
        fun labelFrom(event: NativeEvent): String? = when (val payload = event.payload) {
            is Value.Str -> payload.value
            is Value.Record -> (payload.fields["label"] as? Value.Str)?.value
            else -> null
        }
    }
}
