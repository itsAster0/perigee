package dev.perigee.compose

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import dev.perigee.api.Attachment
import dev.perigee.api.ErrorCode
import dev.perigee.api.EventPayload
import dev.perigee.api.MountId
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.api.Protocol
import dev.perigee.api.ProtocolException
import dev.perigee.api.ToRenderer

/** Where events go. It belongs to one attachment for good, so an old one never gets a new address. */
internal interface Link {
    val attachmentId: Long get() = 0L
    fun send(node: Long, generation: Int, payload: EventPayload)
    fun reportIsland(node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int)
}

/** Why a surface shows the host's own screen instead. */
data class SurfaceProblem(val code: String, val message: String)

/** Repair allowance for one mount, kept across detach/reattach and activity rotation. */
internal class RepairAllowance {
    var spent: Boolean = false
        private set

    fun spend(): Boolean {
        if (spent) return false
        spent = true
        return true
    }

    fun reset() {
        spent = false
    }
}

/**
 * Receives one mount's messages and publishes them, for as long as one composition shows it. Use it
 * on the main thread. Only messages come from the engine's thread.
 */
@Stable
internal class SurfaceRenderer(
    private val engine: PerigeeEngine,
    private val mount: MountId,
    private val components: List<ComponentBinding<*>>,
    /** Runs something on the main thread later, in order. */
    private val post: (() -> Unit) -> Unit,
    private val onProblem: (SurfaceProblem) -> Unit,
    private val allowance: RepairAllowance = RepairAllowance(),
    private var onTakeoverFailed: ((String) -> Unit)? = null,
) {
    var store by mutableStateOf(NodeStore(components))
        private set
    private var connection: Connection? = null
    private var nextEnvironment = 0L
    private var newest: Surroundings? = null

    /** Something was drawn at least once since the last attach. */
    var presented by mutableStateOf(0L)
        private set

    /** Incremented when a palette-only change is applied locally on the UI thread. */
    var paletteRevision by mutableLongStateOf(0L)
        private set

    /** The newest local palette revision drawn since the last attach. */
    var palettePresented by mutableLongStateOf(0L)
        private set

    private inner class Connection : Link {
        lateinit var attachment: Attachment
        override val attachmentId: Long
            get() = if (::attachment.isInitialized) attachment.target.attachment else 0L
        val store = this@SurfaceRenderer.store
        val staged = LinkedHashMap<Long, Surroundings>()
        var live = true
        var ending = false
        var paused = false
        var publishing = false
        var repairing = false
        /** The newest revision that arrived, published or not. */
        var seen = 0L
        /** The newest revision published whole. */
        private var good = 0L
        /** The newest revision already scheduled from the draw phase. */
        var noted = 0L
        /** The newest local palette revision already scheduled from the draw phase. */
        var notedPalette = 0L
        /** The authoritative surroundings of the last published engine message. */
        private var publishedSurroundings: Surroundings? = null
        /** Locally applied palette ahead of the engine's confirmation batch. */
        private var localPalette: HostPalette? = null
        private var localPaletteEnv = 0L
        private var sequence = 0L
        private val deferred = ArrayList<() -> Unit>()

        override fun send(node: Long, generation: Int, payload: EventPayload) {
            if (!live || paused) return
            if (ending && good == 0L) return
            // The store is empty by the time a control cleans up.
            val observed = if (ending) good else store.revision
            val send = {
                if (live) tell { attachment.event(node, generation, observed, ++sequence, payload) }
            }
            // A listener that answers a commit sees it whole, and the engine hears of it first.
            if (publishing) deferred += send else send()
        }

        override fun reportIsland(
            node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
        ) {
            if (!live || paused) return
            if (widthPx !in 0..MAX_ISLAND_PX || heightPx !in 0..MAX_ISLAND_PX) return
            val send = {
                if (live) tell { attachment.islandReport(node, envRev, measureRev, sequence, widthPx, heightPx) }
            }
            if (publishing) deferred += send else send()
        }

        fun drainAccepted() {
            if (!live) return
            deferred.toList().also { deferred.clear() }.forEach { it() }
        }

        fun offer(surroundings: Surroundings) {
            val revision = ++nextEnvironment
            staged[revision] = surroundings
            // The engine answers with the newest. If it answers with one that is gone, ask again.
            while (staged.size > MAX_STAGED) staged.remove(staged.keys.first())
            val base = publishedSurroundings
            if (base != null &&
                !repairing &&
                store.revision > 0L &&
                surroundings.text === base.text &&
                surroundings.palette != store.palette &&
                surroundings.environment.copy(
                    themeRevision = base.environment.themeRevision,
                    dark = base.environment.dark,
                ) == base.environment
            ) {
                localPalette = surroundings.palette
                localPaletteEnv = revision
                Snapshot.withMutableSnapshot {
                    store.applyPalette(surroundings.palette)
                    paletteRevision += 1L
                }
            }
            try {
                attachment.environment(revision, surroundings.environment)
            } catch (error: PerigeeException) {
                // `RendererLost` or `Failed` is on its way. Failing here would block that recovery.
                val ended = error.code == ErrorCode.Retired || error.code == ErrorCode.NoMount
                if (ended && onTakeoverFailed == null) return
                fail(error.code.name.lowercase(), error.message.orEmpty())
            }
        }

        fun receive(message: ToRenderer) {
            if (!live || message.target != attachment.target) return
            seen = maxOf(seen, message.revision)
            if (message is ToRenderer.Batch) {
                if (repairing) return
                if (message.revision <= store.revision) {
                    // The ack may have got lost. An older one proves nothing.
                    if (message.revision == store.revision) tell { attachment.ack(message.revision) }
                    return
                }
            }
            // The newest one is always here, so the answer to a resync will find it.
            val surroundings = staged[message.environment] ?: return repair()
            val prepared = try {
                store.stage(message)
            } catch (refusal: Refusal) {
                // A snapshot needs nothing from before, so another one wouldn't be better.
                if (refusal is Refusal.Gap && message is ToRenderer.Batch) repair()
                else fail("incompatible", refusal.message.orEmpty())
                return
            }
            publish(message, prepared, surroundings)
        }

        private fun publish(message: ToRenderer, prepared: NodeStore.Staged, surroundings: Surroundings) {
            val pendingPalette = localPalette
            val effectiveSurroundings = if (pendingPalette != null && message.environment < localPaletteEnv) {
                surroundings.copy(palette = pendingPalette)
            } else {
                surroundings
            }
            publishing = true
            var gone = emptyList<Node>()
            try {
                val changes = store.commit(
                    prepared, message.revision, message.environment, effectiveSurroundings, this,
                )
                gone = changes.disconnected
                gone.forEach(Node::disconnect)
                changes.reset.forEach(Node::reset)
                changes.connected.forEach(Node::connect)
            } catch (error: Exception) {
                // Some listeners may be connected and others not.
                val rollback = onTakeoverFailed
                if (rollback != null) {
                    onTakeoverFailed = null
                    stop(gone)
                    rollback("$error")
                    return
                }
                recover("$error", gone)
                return
            } finally {
                publishing = false
            }
            onTakeoverFailed = null
            good = message.revision
            publishedSurroundings = surroundings
            if (message.environment >= localPaletteEnv) {
                localPalette = null
                localPaletteEnv = 0L
            }
            staged.keys.removeAll { it < message.environment }
            repairing = false
            tell { attachment.ack(message.revision) }
            deferred.toList().also { deferred.clear() }.forEach { it() }
        }

        private fun repair() {
            repairing = true
            localPalette = null
            localPaletteEnv = 0L
            tell { attachment.resync(seen) }
        }

        fun end(gone: List<Node>) {
            if (!live || ending) return
            ending = true
            // Cancellations, such as an interrupted back gesture's, go out before the detach, also
            // when a design switch paused input. The engine finishes what it accepted before that.
            paused = false
            // After a failed publish. What listeners said about that frame must not acknowledge it.
            publishing = false
            deferred.clear()
            for (node in gone + store.clear()) runCatching { node.disconnect() }
            live = false
            tell { attachment.detach() }
        }

        private inline fun tell(call: () -> Unit) = try {
            call()
        } catch (_: PerigeeException) {
            // The mount ended or another renderer took over. The engine reports which.
        }
    }

    fun start(): Boolean {
        check(connection == null) { "already started" }
        store = NodeStore(components)
        presented = 0
        paletteRevision = 0
        palettePresented = 0
        val next = Connection()
        connection = next
        try {
            next.attachment = engine.attach(mount) { bytes ->
                // Decoded here, on the engine thread, so that main only publishes.
                val decoded = runCatching { Protocol.decode(bytes) }
                post {
                    decoded.fold(next::receive) { error ->
                        if (!next.live) return@fold
                        val code = (error as? ProtocolException)?.reason?.name ?: "Malformed"
                        fail(code.lowercase(), error.message.orEmpty())
                    }
                }
            }
        } catch (error: PerigeeException) {
            connection = null
            val rollback = onTakeoverFailed
            if (rollback != null) {
                onTakeoverFailed = null
                rollback(error.message.orEmpty())
                return false
            }
            onProblem(SurfaceProblem(error.code.name.lowercase(), error.message.orEmpty()))
            return false
        }
        newest?.let(next::offer)
        return next.live
    }

    fun pauseInput() {
        connection?.paused = true
    }

    fun resumeInput() {
        connection?.paused = false
    }

    fun drainAccepted() {
        connection?.drainAccepted()
    }

    internal fun receiveForTest(message: ToRenderer) {
        connection?.receive(message)
    }

    fun offer(surroundings: Surroundings) {
        if (surroundings == newest) return
        newest = surroundings
        connection?.offer(surroundings)
    }

    /** This revision has been drawn. */
    fun drawn(revision: Long) {
        if (revision > presented) presented = revision
    }

    /** This local palette revision has been drawn. */
    fun paletteDrawn(revision: Long) {
        if (revision > palettePresented) palettePresented = revision
    }

    /** Safe to call from Compose's draw phase: defers snapshot state writes off the draw pass. */
    fun onDrawn(revision: Long, paletteRev: Long = paletteRevision) {
        val active = connection ?: return
        if (!active.live) return
        val revChanged = revision > active.noted
        val palChanged = paletteRev > active.notedPalette
        if (!revChanged && !palChanged) return
        if (revChanged) active.noted = revision
        if (palChanged) active.notedPalette = paletteRev
        post {
            if (connection === active && active.live) {
                if (revChanged) drawn(revision)
                if (palChanged) paletteDrawn(paletteRev)
            }
        }
    }

    fun confirmHealthy() {
        val connection = connection ?: return
        val revision = presented
        if (!connection.live || revision == 0L) return
        try {
            connection.attachment.confirmHealthy(revision)
            allowance.reset()
        } catch (_: PerigeeException) {
            // Too late. Another renderer has to confirm it.
        }
    }

    fun stop(gone: List<Node> = emptyList()) {
        connection?.end(gone)
        connection = null
    }

    /** The native side can't be trusted, but the engine's tree can. Start over with it, once. */
    fun recover(why: String, gone: List<Node> = emptyList()) {
        if (connection == null) return
        stop(gone)
        if (!allowance.spend()) return fail("renderer", why)
        start()
    }

    private fun fail(code: String, message: String) {
        val rollback = onTakeoverFailed
        onTakeoverFailed = null
        stop()
        if (rollback != null) {
            rollback(message)
            return
        }
        onProblem(SurfaceProblem(code, message))
    }

    private companion object {
        const val MAX_STAGED = 64
    }
}
