package dev.perigee.api

/** Host memory pressure level forwarded to the engine to trim reconstructible caches. */
public enum class MemoryPressure(public val wireValue: UByte) {
    Moderate(1u),
    Critical(2u),
}

public enum class ErrorCode {
    Stopped, NoMount, Retired, Full, Invalid, Protocol, Malformed, Incompatible, Unavailable, Panicked,
}

/** Compare the [code]. A shrinker may rename or merge classes. */
public class PerigeeException(public val code: ErrorCode, reason: String) : Exception("$code: $reason")

/** Host-supplied startup paths and key-value configuration forwarded to an app's native bridge. */
public data class HostConfig(
    val dataDir: String? = null,
    val cacheDir: String? = null,
    val entries: Map<String, String> = emptyMap(),
)

/** The component with this position, counted from 1, and the ID of the control that draws it. */
public data class ComponentChoice(val name: String, val control: String?)

/** A native control, as the engine compares it with the component it claims to draw. */
public data class ControlSpec(
    val id: String,
    val design: String,
    val component: String,
    val fingerprint: Long,
    val behaviors: List<String>,
    val variants: List<String>,
)

public enum class MountEventKind {
    Started, FirstFrameApplied, Healthy,
    /** No layout, and the last frame stays. */
    BlockedKeepFrame,
    /** No layout, and the host shows its own screen. */
    BlockedFallback,
    Resumed, RendererLost, Contained, Warning, ReportsDropped, Failed, Disposed,
}

public data class MountEvent(
    val mount: MountId,
    val kind: MountEventKind,
    val code: String = "",
    val phase: String = "",
    val incident: Long = 0,
    /** For logs. Never show it in an app. */
    val message: String = "",
    val count: Int = 0,
)

public fun interface MountListener {
    /** On the engine thread. It should only pass the event on. */
    public fun onMountEvent(event: MountEvent)
}

public fun interface MessageListener {
    /** On the engine thread. It should only pass the message on. Throwing ends the attachment. */
    public fun onMessage(bytes: ByteArray)
}

/**
 * One engine, whatever carries its messages. Every call except [loadBundle] returns at once, from
 * any thread, and throws [PerigeeException] if nothing was accepted.
 */
public interface PerigeeEngine : AutoCloseable {
    /** In the order of the numbers that messages use. */
    public val components: List<ComponentChoice>

    /** May read files, so never call it on the main thread. Returns the bundle's hash. */
    public fun loadBundle(targeting: Map<String, String> = emptyMap()): String

    /** [input] is plain data: see [Protocol.encodeData]. */
    public fun mount(surface: Int, environment: Environment, input: Any? = null, headless: Boolean = false): MountId

    /** Admit the initial turn with these grants or reject it before creating a mount. */
    public fun mountWithGrants(surface: Int, environment: Environment, input: Any?, headless: Boolean, grants: List<String>): MountId {
        if (grants.isNotEmpty()) throw PerigeeException(ErrorCode.Unavailable, "Initial grants unsupported")
        return mount(surface, environment, input, headless)
    }

    /** Preserve accepted events and apply these providers with the next attachment. */
    public fun prepareDesign(mount: MountId, design: String?, overrides: Map<String, String>)

    /** Replaces the last value that the scripts haven't seen. */
    public fun updateInput(mount: MountId, value: Any?)

    /** Retires the mount's previous attachment. The first message is a snapshot. */
    public fun attach(mount: MountId, listener: MessageListener): Attachment

    /** [MountEventKind.Disposed] follows when everything is released. */
    public fun dispose(mount: MountId)

    /** Replaces user grants for the active mount on [surface]. */
    public fun setSurfaceGrants(surface: Int, grants: List<String>) {}

    /** Revokes [grant] across all active and pending mounts and headless contexts. */
    public fun revokeGrant(grant: String) {}

    /** Retires [session], cancelling tasks/streams, releasing handles/leases and unmounting its surfaces. */
    public fun retireSession(session: Long) {}

    /** Signals host memory pressure to trim reconstructible caches. */
    public fun memoryPressure(level: MemoryPressure) {}

    public fun addListener(listener: MountListener)
    public fun removeListener(listener: MountListener)

    /** Ends every mount. Returns at once and finishes in the background. */
    override fun close()
}

/** One renderer's connection. Nothing from it counts after [detach] or a later attach. */
public interface Attachment {
    public val target: Target

    /** The engine sends nothing before the first one. */
    public fun environment(revision: Long, environment: Environment)
    public fun event(node: Long, bindingGeneration: Int, observed: Long, sequence: Long, payload: EventPayload)
    public fun islandReport(
        node: Long,
        environment: Long,
        measureRev: Long,
        sequence: Long,
        widthPx: Int,
        heightPx: Int,
    )
    public fun ack(revision: Long)
    public fun resync(seen: Long)
    public fun confirmHealthy(seen: Long)
    public fun detach()
}

/** Renderer-free work. Deadlines and event lifetimes are durations in milliseconds. */
public interface HeadlessEngine {
    public fun startHeadless(environment: Environment, input: Any?, channels: List<String>, grants: List<String>, deadlineMs: Long): Long
    public fun sendHostEvent(channel: String, payload: Any?, ttlMs: Long)
    public fun cancelHeadless(context: Long)
}
