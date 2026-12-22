package dev.perigee.view

import dev.perigee.api.Attachment
import dev.perigee.api.CompactMessage
import dev.perigee.api.ErrorCode
import dev.perigee.api.EventPayload
import dev.perigee.api.MountId
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.api.Protocol
import dev.perigee.api.ProtocolException
import dev.perigee.api.ToRenderer

/** Event channel bound permanently to one attachment so retired attachments never redirect events. */
internal interface ViewLink {
    val attachmentId: Long get() = 0L
    fun send(node: Long, generation: Int, payload: EventPayload)
    fun reportIsland(node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int)
}

/** Describes why a surface shows the host's own fallback view instead of rendered UI. */
data class ViewSurfaceProblem(val code: String, val message: String)

/** Repair allowance for one mount, preserved across detach/reattach and Activity rotation. */
internal class ViewRepairAllowance {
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
 * Protocol v3 renderer state machine driving a [ViewNodeStore] against a [PerigeeEngine].
 *
 * Depends strictly on `dev.perigee.api` (zero BoltFFI, zero Compose). Messages arrive on the engine
 * thread, decode off the main thread, and publish incrementally on the main thread via [post].
 */
internal class ViewSurfaceRenderer(
    private val engine: PerigeeEngine,
    private val mount: MountId,
    private val components: List<ViewComponentBinding<*>>,
    private val post: (() -> Unit) -> Unit,
    private val onProblem: (ViewSurfaceProblem) -> Unit,
    private val allowance: ViewRepairAllowance = ViewRepairAllowance(),
    private val mountAdapter: ViewMountAdapter? = null,
    private var onTakeoverFailed: ((String) -> Unit)? = null,
    private val onFramePending: (() -> Unit)? = null,
) {
    var store: ViewNodeStore = ViewNodeStore(components, mountAdapter)
        private set

    private var connection: Connection? = null
    private var nextEnvironment: Long = 0L
    private var newest: ViewSurroundings? = null

    /** The newest revision actually drawn on screen since the last attach. */
    var presented: Long = 0L
        private set

    /** Monotonic counter of palette-only updates applied on this attachment. */
    var paletteRevision: Long = 0L
        private set

    /** The newest palette-only revision actually drawn on screen since the last attach. */
    var palettePresented: Long = 0L
        private set

    private inner class Connection : ViewLink {
        lateinit var attachment: Attachment
        override val attachmentId: Long
            get() = if (::attachment.isInitialized) attachment.target.attachment else 0L
        val store = this@ViewSurfaceRenderer.store
        val staged = LinkedHashMap<Long, ViewSurroundings>()
        var live = true
        var ending = false
        var paused = false
        var publishing = false
        var repairing = false
        var seen = 0L
        private var good = 0L
        var noted = 0L
        var notedPalette = 0L
        private var publishedSurroundings: ViewSurroundings? = null
        private var localPalette: ViewPalette? = null
        private var localPaletteEnv: Long = 0L
        private var sequence = 0L
        private val deferred = ArrayList<() -> Unit>()

        override fun send(node: Long, generation: Int, payload: EventPayload) {
            if (!live || paused) return
            if (ending && good == 0L) return
            val observed = if (ending) good else store.revision
            val send = {
                if (live) tell { attachment.event(node, generation, observed, ++sequence, payload) }
            }
            if (publishing) deferred += send else send()
        }

        override fun reportIsland(
            node: Long, envRev: Long, measureRev: Long, sequence: Long, widthPx: Int, heightPx: Int,
        ) {
            if (!live || paused) return
            if (widthPx !in 0..MAX_VIEW_ISLAND_PX || heightPx !in 0..MAX_VIEW_ISLAND_PX) return
            val send = {
                if (live) tell { attachment.islandReport(node, envRev, measureRev, sequence, widthPx, heightPx) }
            }
            if (publishing) deferred += send else send()
        }

        fun drainAccepted() {
            if (!live) return
            deferred.toList().also { deferred.clear() }.forEach { it() }
        }

        fun offer(surroundings: ViewSurroundings) {
            val revision = ++nextEnvironment
            staged[revision] = surroundings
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
                    appState = base.environment.appState,
                    is24Hour = base.environment.is24Hour,
                ) == base.environment
            ) {
                localPalette = surroundings.palette
                localPaletteEnv = revision
                applyPaletteOnly(surroundings.palette)
            }
            try {
                attachment.environment(revision, surroundings.environment)
            } catch (error: PerigeeException) {
                val ended = error.code == ErrorCode.Retired || error.code == ErrorCode.NoMount
                if (ended && onTakeoverFailed == null) return
                fail(error.code.name.lowercase(), error.message.orEmpty())
            }
        }

        fun receiveCompact(message: CompactMessage) {
            if (!live || message.target != attachment.target) return
            seen = maxOf(seen, message.revision)
            if (message is CompactMessage.Batch) {
                if (repairing) return
                if (message.revision <= store.revision) {
                    if (message.revision == store.revision) tell { attachment.ack(message.revision) }
                    return
                }
            }
            val surroundings = staged[message.environment] ?: return repair()
            val prepared = try {
                store.stageCompact(message)
            } catch (refusal: ViewRefusal) {
                if (refusal is ViewRefusal.Gap && message is CompactMessage.Batch) repair()
                else fail("incompatible", refusal.message.orEmpty())
                return
            }
            publish(message.revision, message.environment, prepared, surroundings)
        }

        fun receive(message: ToRenderer) {
            if (!live || message.target != attachment.target) return
            seen = maxOf(seen, message.revision)
            if (message is ToRenderer.Batch) {
                if (repairing) return
                if (message.revision <= store.revision) {
                    if (message.revision == store.revision) tell { attachment.ack(message.revision) }
                    return
                }
            }
            val surroundings = staged[message.environment] ?: return repair()
            val prepared = try {
                store.stage(message)
            } catch (refusal: ViewRefusal) {
                if (refusal is ViewRefusal.Gap && message is ToRenderer.Batch) repair()
                else fail("incompatible", refusal.message.orEmpty())
                return
            }
            publish(message.revision, message.environment, prepared, surroundings)
        }

        private fun publish(
            messageRevision: Long,
            messageEnvironment: Long,
            prepared: ViewNodeStore.Staged,
            surroundings: ViewSurroundings,
        ) {
            val pendingPalette = localPalette
            val effectiveSurroundings = if (pendingPalette != null && messageEnvironment < localPaletteEnv) {
                surroundings.copy(palette = pendingPalette)
            } else {
                surroundings
            }
            publishing = true
            var gone = emptyList<ViewNode>()
            try {
                val changes = store.commit(
                    prepared, messageRevision, messageEnvironment, effectiveSurroundings, this,
                )
                gone = changes.disconnected
                gone.forEach(ViewNode::disconnect)
                changes.reset.forEach(ViewNode::reset)
                changes.connected.forEach(ViewNode::connect)
            } catch (error: Exception) {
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
            good = messageRevision
            publishedSurroundings = surroundings
            if (messageEnvironment >= localPaletteEnv) {
                localPalette = null
                localPaletteEnv = 0L
            }
            if (staged.size > 1) {
                staged.keys.removeAll { it < messageEnvironment }
            }
            repairing = false
            onFramePending?.invoke()
            tell { attachment.ack(messageRevision) }
            if (deferred.isNotEmpty()) {
                deferred.toList().also { deferred.clear() }.forEach { it() }
            }
        }

        private fun repair() {
            repairing = true
            localPalette = null
            localPaletteEnv = 0L
            tell { attachment.resync(seen) }
        }

        fun end(gone: List<ViewNode>) {
            if (!live || ending) return
            ending = true
            paused = false
            publishing = false
            deferred.clear()
            for (node in gone + store.clear()) runCatching { node.disconnect() }
            live = false
            tell { attachment.detach() }
        }

        private inline fun tell(call: () -> Unit) = try {
            call()
        } catch (_: PerigeeException) {
            // Mount ended or another renderer took over; engine reports via MountEvent.
        }
    }

    fun start(): Boolean {
        check(connection == null) { "already started" }
        store = ViewNodeStore(components, mountAdapter)
        presented = 0L
        paletteRevision = 0L
        palettePresented = 0L
        val next = Connection()
        connection = next
        try {
            next.attachment = engine.attach(mount) { bytes ->
                val decoded = runCatching { Protocol.decodeCompact(bytes) }
                post {
                    decoded.fold(next::receiveCompact) { error ->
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
            onProblem(ViewSurfaceProblem(error.code.name.lowercase(), error.message.orEmpty()))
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

    fun offer(surroundings: ViewSurroundings) {
        if (surroundings == newest) return
        newest = surroundings
        connection?.offer(surroundings)
    }

    /** Re-tints all live views for a palette-only change with zero engine layout. */
    fun applyPaletteOnly(palette: ViewPalette) {
        if (store.palette == palette) return
        paletteRevision += 1L
        store.applyPaletteOnly(palette)
        onFramePending?.invoke()
    }

    /** Delivers a decoded message directly in unit tests (zero BoltFFI). */
    internal fun receive(message: ToRenderer) {
        connection?.receive(message)
    }

    fun drawn(revision: Long) {
        if (revision > presented) presented = revision
    }

    fun paletteDrawn(revision: Long) {
        if (revision > palettePresented) palettePresented = revision
    }

    /** Coalesces drawn revision and local palette revision into at most one main-thread post. */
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
        val active = connection ?: return
        val revision = presented
        if (!active.live || revision == 0L) return
        try {
            active.attachment.confirmHealthy(revision)
            allowance.reset()
        } catch (_: PerigeeException) {
            // Another renderer took over.
        }
    }

    fun stop(gone: List<ViewNode> = emptyList()) {
        connection?.end(gone)
        connection = null
    }

    fun recover(why: String, gone: List<ViewNode> = emptyList()) {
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
        onProblem(ViewSurfaceProblem(code, message))
    }

    private companion object {
        const val MAX_STAGED = 64
    }
}
