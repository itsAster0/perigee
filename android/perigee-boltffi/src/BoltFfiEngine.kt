package dev.perigee.boltffi

import dev.perigee.api.Attachment
import dev.perigee.api.ComponentChoice
import dev.perigee.api.ControlKind
import dev.perigee.api.ControlSpec
import dev.perigee.api.DevReloadTarget
import dev.perigee.api.Environment
import dev.perigee.api.ErrorCode
import dev.perigee.api.EventPayload
import dev.perigee.api.HostConfig
import dev.perigee.api.MemoryPressure
import dev.perigee.api.MessageListener
import dev.perigee.api.MountEvent
import dev.perigee.api.MountEventKind
import dev.perigee.api.MountId
import dev.perigee.api.MountListener
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.api.Protocol
import dev.perigee.api.ProtocolException
import dev.perigee.api.Target
import dev.perigee.api.TextPort
import dev.perigee.api.TextUnavailableException
import dev.perigee.api.ToEngine
import dev.perigee.boltffi.generated.FfiException
import dev.perigee.boltffi.generated.PerigeeComponent
import dev.perigee.boltffi.generated.PerigeeControl
import dev.perigee.boltffi.generated.PerigeeEntry
import dev.perigee.boltffi.generated.PerigeeError
import dev.perigee.boltffi.generated.PerigeeErrorCode
import dev.perigee.boltffi.generated.PerigeeEvent
import dev.perigee.boltffi.generated.PerigeeEventKind
import dev.perigee.boltffi.generated.PerigeeHost
import dev.perigee.boltffi.generated.PerigeeHostConfig
import dev.perigee.boltffi.generated.PerigeeHostError
import dev.perigee.boltffi.generated.PerigeeMount
import dev.perigee.boltffi.generated.PerigeeRenderer
import dev.perigee.boltffi.generated.PerigeeSink
import dev.perigee.boltffi.generated.PerigeeTextPort
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.thread
import kotlin.concurrent.write
import dev.perigee.boltffi.generated.PerigeeEngine as NativeEngine

/** The generated function that an app's bridge exports, with the app's own arguments filled in. */
internal typealias BridgeStart = (PerigeeRenderer, PerigeeTextPort, PerigeeSink, PerigeeHost) -> NativeEngine

internal interface NativeHandle : AutoCloseable {
    fun loadBundle(targeting: List<PerigeeEntry>): String
    fun components(): List<PerigeeComponent>
    fun mount(surface: UInt, headless: Boolean, environment: ByteArray, input: ByteArray?, grants: List<String>): PerigeeMount
    fun startHeadless(environment: ByteArray, input: ByteArray?, channels: List<String>, grants: List<String>, deadlineMs: ULong): ULong
    fun sendHostEvent(channel: String, payload: ByteArray, ttlMs: ULong)
    fun cancelHeadless(context: ULong)
    fun receive(message: ByteArray)
    fun prepareDesign(mount: PerigeeMount, design: String?, overrides: List<PerigeeEntry>)
    fun updateInput(mount: PerigeeMount, value: ByteArray)
    fun dispose(mount: PerigeeMount)
    fun setSurfaceGrants(surface: UInt, grants: List<String>)
    fun revokeGrant(grant: String)
    fun retireSession(session: ULong)
    fun memoryPressure(level: UByte)
    fun reloadCandidate(candidate: ByteArray): String
    fun inspect(surface: UInt): String
    fun stop()
    fun join()
}

private class GeneratedHandle(private val native: NativeEngine) : NativeHandle {
    override fun loadBundle(targeting: List<PerigeeEntry>) = native.loadBundle(targeting)
    override fun components() = native.components()
    override fun mount(surface: UInt, headless: Boolean, environment: ByteArray, input: ByteArray?, grants: List<String>) =
        native.mountWithGrants(surface, headless, environment, input, grants)
    override fun startHeadless(environment: ByteArray, input: ByteArray?, channels: List<String>, grants: List<String>, deadlineMs: ULong) =
        native.startHeadless(environment, input, channels, grants, deadlineMs)
    override fun sendHostEvent(channel: String, payload: ByteArray, ttlMs: ULong) = native.sendHostEvent(channel, payload, ttlMs)
    override fun cancelHeadless(context: ULong) = native.cancelHeadless(context)
    override fun receive(message: ByteArray) = native.receive(message)
    override fun prepareDesign(mount: PerigeeMount, design: String?, overrides: List<PerigeeEntry>) =
        native.prepareDesign(mount, design, overrides)
    override fun updateInput(mount: PerigeeMount, value: ByteArray) = native.updateInput(mount, value)
    override fun dispose(mount: PerigeeMount) = native.dispose(mount)
    override fun setSurfaceGrants(surface: UInt, grants: List<String>) = native.setSurfaceGrants(surface, grants)
    override fun revokeGrant(grant: String) = native.revokeGrant(grant)
    override fun retireSession(session: ULong) = native.retireSession(session)
    override fun memoryPressure(level: UByte) = native.memoryPressure(level)
    override fun reloadCandidate(candidate: ByteArray) = native.reloadCandidate(candidate)
    override fun inspect(surface: UInt) = native.inspect(surface)
    override fun stop() = native.stop()
    override fun join() = native.join()
    override fun close() = native.close()
}

/**
 * [PerigeeEngine] over the generated bindings. No generated type gets past it, and nobody else may
 * close the native object, because a call on another thread could still be using it.
 */
class BoltFfiEngine internal constructor(
    private val text: TextPort,
    controls: List<ControlSpec>,
    design: String? = null,
    overrides: Map<String, String> = emptyMap(),
    openHandle: (PerigeeRenderer, PerigeeTextPort, PerigeeSink, PerigeeHost) -> NativeHandle,
    private val spawnClose: (() -> Unit) -> Unit = { work ->
        thread(name = "perigee-close", isDaemon = true, block = work)
    },
) : PerigeeEngine, dev.perigee.api.HeadlessEngine, DevReloadTarget {
    constructor(
        text: TextPort,
        controls: List<ControlSpec>,
        design: String? = null,
        overrides: Map<String, String> = emptyMap(),
        bundle: ByteArray,
        debug: Boolean,
        hostConfig: HostConfig = HostConfig(),
    ) : this(text, controls, design, overrides, start = { renderer, port, sink, host ->
        dev.perigee.boltffi.generated.perigeeEngine(
            renderer,
            bundle,
            debug,
            hostConfig.generated(),
            port,
            sink,
            host,
        )
    })

    internal constructor(
        text: TextPort,
        controls: List<ControlSpec>,
        design: String? = null,
        overrides: Map<String, String> = emptyMap(),
        start: BridgeStart,
    ) : this(
        text, controls, design, overrides,
        openHandle = { renderer, port, sink, host -> GeneratedHandle(start(renderer, port, sink, host)) },
    )

    private val listeners = CopyOnWriteArrayList<MountListener>()
    private val routes = ConcurrentHashMap<Target, MessageListener>()
    private val attachments = AtomicLong()
    private val closed = AtomicBoolean()

    /** Held for reading during each call, so that the native object outlives all of them. */
    private val lock = ReentrantReadWriteLock()
    private var released = false

    private val textPort = object : PerigeeTextPort {
        override fun measure(request: ByteArray): ByteArray = this@BoltFfiEngine.measure(request)
        override fun measureBatch(requests: ByteArray): ByteArray = this@BoltFfiEngine.measureBatch(requests)
    }

    private val native: NativeHandle = translated {
        openHandle(renderer(controls, design, overrides), textPort, ::deliver, ::notify)
    }

    override val components: List<ComponentChoice> = try {
        call { it.components() }.map { ComponentChoice(it.name, it.control) }
    } catch (error: Throwable) {
        lock.write {
            released = true
            runCatching { native.close() }
        }
        throw error
    }

    private inline fun <T> call(work: (NativeHandle) -> T): T = lock.read {
        if (released) throw PerigeeException(ErrorCode.Stopped, "the engine is closed")
        translated { work(native) }
    }

    override fun loadBundle(targeting: Map<String, String>): String = call { it.loadBundle(entries(targeting)) }

    override fun startHeadless(environment: Environment, input: Any?, channels: List<String>, grants: List<String>, deadlineMs: Long): Long {
        if (deadlineMs <= 0) throw PerigeeException(ErrorCode.Invalid, "Expected positive deadline")
        return call {
            it.startHeadless(Protocol.encode(environment), input?.let(Protocol::encodeData), channels, grants, deadlineMs.toULong())
        }.toLong()
    }

    override fun sendHostEvent(channel: String, payload: Any?, ttlMs: Long) {
        if (ttlMs < 0) throw PerigeeException(ErrorCode.Invalid, "Negative event lifetime")
        call { it.sendHostEvent(channel, Protocol.encodeData(payload), ttlMs.toULong()) }
    }

    override fun cancelHeadless(context: Long) = call { it.cancelHeadless(context.toULong()) }

    override fun mount(surface: Int, environment: Environment, input: Any?, headless: Boolean): MountId =
        mountWithGrants(surface, environment, input, headless, emptyList())

    override fun mountWithGrants(surface: Int, environment: Environment, input: Any?, headless: Boolean, grants: List<String>): MountId {
        val data = translated { input?.let(Protocol::encodeData) }
        return call { it.mount(surface.toUInt(), headless, Protocol.encode(environment), data, grants) }.api()
    }

    override fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>) =
        call { it.prepareDesign(mount.generated(), design, entries(overrides)) }

    override fun updateInput(mount: MountId, value: Any?) {
        val data = translated { Protocol.encodeData(value) }
        call { it.updateInput(mount.generated(), data) }
    }

    override fun dispose(mount: MountId) = call { it.dispose(mount.generated()) }

    override fun setSurfaceGrants(surface: Int, grants: List<String>) =
        call { it.setSurfaceGrants(surface.toUInt(), grants) }

    override fun revokeGrant(grant: String) =
        call { it.revokeGrant(grant) }

    override fun retireSession(session: Long) =
        call { it.retireSession(session.toULong()) }

    override fun memoryPressure(level: MemoryPressure) =
        call { it.memoryPressure(level.wireValue) }

    /** Debug-only hot reload of an encoded candidate bundle. Returns the accepted bundle hash. */
    override fun reloadCandidate(candidate: ByteArray): String = call { it.reloadCandidate(candidate) }

    /** Debug-only structural inspection of a live surface encoded as safe JSON. */
    override fun inspect(surface: Int): String = call { it.inspect(surface.toUInt()) }

    private fun send(message: ToEngine) {
        val bytes = translated { Protocol.encode(message) }
        call { it.receive(bytes) }
    }

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val target = Target(mount.surface, mount.generation, attachments.incrementAndGet())
        // The answer may arrive before the call returns.
        routes[target] = listener
        try {
            send(ToEngine.Control(target, ControlKind.Attach, 0))
        } catch (error: PerigeeException) {
            routes.remove(target)
            throw error
        }
        routes.keys.removeAll { it.mount == mount && it.attachment < target.attachment }
        return Connection(target)
    }

    private inner class Connection(override val target: Target) : Attachment {
        override fun environment(revision: Long, environment: Environment) =
            send(ToEngine.Surroundings(target, revision, environment))

        override fun event(
            node: Long, bindingGeneration: Int, observed: Long, sequence: Long, payload: EventPayload,
        ) = send(
            ToEngine.Event(target, node, bindingGeneration, observed, payload.event, sequence, payload.fields),
        )

        override fun islandReport(
            node: Long, environment: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
        ) = send(ToEngine.IslandReport(target, node, environment, measureRev, sequence, widthPx, heightPx))

        override fun ack(revision: Long) = send(ToEngine.Ack(target, revision))
        override fun resync(seen: Long) = send(ToEngine.Control(target, ControlKind.Resync, seen))
        override fun confirmHealthy(seen: Long) = send(ToEngine.Control(target, ControlKind.ConfirmHealthy, seen))

        override fun detach() {
            routes.remove(target)
            send(ToEngine.Control(target, ControlKind.Detach, 0))
        }
    }

    override fun addListener(listener: MountListener) {
        listeners += listener
    }

    override fun removeListener(listener: MountListener) {
        listeners -= listener
    }

    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        try {
            call { it.stop() }
        } finally {
            spawnClose {
                // Callbacks may still call in meanwhile. They get a typed error.
                runCatching { native.join() }
                lock.write {
                    released = true
                    runCatching { native.close() }
                }
                routes.clear()
                listeners.clear()
            }
        }
    }

    // The rest runs on the engine thread. Anything that isn't a `PerigeeHostError` is turned into one.

    private fun measure(request: ByteArray): ByteArray = answered {
        Protocol.encode(text.measure(Protocol.decodeTextRequest(request)))
    }

    private fun measureBatch(requests: ByteArray): ByteArray = answered {
        Protocol.encodeTextMetricsBatch(text.measureBatch(Protocol.decodeTextRequests(requests)))
    }

    private fun deliver(target: PerigeeTarget, message: ByteArray) = answered {
        // Without a route it has just been detached, and the engine is about to hear of it.
        routes[target.api()]?.onMessage(message) ?: Unit
    }

    private fun notify(event: PerigeeEvent) = answered {
        val heard = event.api()
        if (heard.kind == MountEventKind.Failed || heard.kind == MountEventKind.Disposed) {
            routes.keys.removeAll { it.mount == heard.mount }
        }
        var first: Throwable? = null
        for (listener in listeners) {
            // Each one hears it, whatever the others do.
            runCatching { listener.onMountEvent(heard) }.onFailure { first = first ?: it }
        }
        first?.let { throw it }
        Unit
    }
}

private typealias PerigeeTarget = dev.perigee.boltffi.generated.PerigeeTarget

private inline fun <T> translated(work: () -> T): T = try {
    work()
} catch (error: ProtocolException) {
    throw PerigeeException(ErrorCode.Malformed, error.reason.name)
} catch (error: PerigeeError) {
    throw PerigeeException(error.code.api(), error.reason)
} catch (_: FfiException) {
    throw PerigeeException(ErrorCode.Panicked, "Bridge operation failed")
}

internal inline fun <T> answered(work: () -> T): T = try {
    work()
} catch (_: TextUnavailableException) {
    throw PerigeeHostError.Unavailable
} catch (_: Throwable) {
    throw PerigeeHostError.Failed("host callback failed")
}

private fun renderer(controls: List<ControlSpec>, design: String?, overrides: Map<String, String>) =
    PerigeeRenderer(
        controls.map {
            PerigeeControl(it.id, it.design, it.component, it.fingerprint.toULong(), it.behaviors, it.variants)
        },
        design, entries(overrides),
    )

private fun entries(map: Map<String, String>) =
    map.entries.sortedBy { it.key }.map { (key, value) -> PerigeeEntry(key, value) }

internal const val HOST_UTC_OFFSET_MINUTES_KEY = "perigee.utc_offset_minutes"
internal const val HOST_TIMEZONE_ID_KEY = "perigee.timezone_id"

internal fun HostConfig.generated(): PerigeeHostConfig {
    val merged = LinkedHashMap<String, String>(entries.size + 2)
    val tz = java.util.TimeZone.getDefault()
    merged[HOST_UTC_OFFSET_MINUTES_KEY] = (tz.getOffset(System.currentTimeMillis()) / 60_000).toString()
    merged[HOST_TIMEZONE_ID_KEY] = tz.id
    merged.putAll(entries)
    return PerigeeHostConfig(dataDir, cacheDir, entries(merged))
}

// The numbers are the same on both sides. `NamesTest` compares the names.
internal fun PerigeeErrorCode.api() = ErrorCode.entries[value]
internal fun PerigeeEventKind.api() = MountEventKind.entries[value]

private fun MountId.generated() = PerigeeMount(surface.toUInt(), generation.toUInt())
private fun PerigeeMount.api() = MountId(surface.toInt(), mountGen.toInt())
private fun PerigeeTarget.api() = Target(mount.surface.toInt(), mount.mountGen.toInt(), attachment.toLong())
private fun PerigeeEvent.api() =
    MountEvent(mount.api(), kind.api(), code, phase, incident.toLong(), message, count.toInt())
