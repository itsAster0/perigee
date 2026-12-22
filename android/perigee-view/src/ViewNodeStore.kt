package dev.perigee.view

import android.text.Layout
import dev.perigee.api.Binding
import dev.perigee.api.CompactMessage
import dev.perigee.api.EventPayload
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PackedPlaces
import dev.perigee.api.PresenceEffect
import dev.perigee.api.PropValue
import dev.perigee.api.PxRect
import dev.perigee.api.PxSize
import dev.perigee.api.SchemaException
import dev.perigee.api.SharedProps
import dev.perigee.api.SwapDirection
import dev.perigee.api.ToRenderer

/** Sends user events from one node to the binding generation that was live when it happened. */
class ViewEmitter internal constructor(
    private val link: ViewLink,
    private val node: Long,
    private val binding: Binding,
) {
    fun handles(event: Int): Boolean = binding.has(event)

    /** Does nothing without a handler, or once the attachment has ended. */
    fun emit(payload: EventPayload) {
        if (handles(payload.event)) link.send(node, binding.generation, payload)
    }
}

/** Where a node is placed in physical pixels. */
internal data class ViewPlace(
    val rect: PxRect,
    val content: PxSize?,
    val measureRev: Long? = null,
)

internal const val MAX_VIEW_ISLAND_PX: Int = 1_000_000
internal const val VIEW_SURFACE_ROOT: Long = 0L

/** Retained node entry owned by [ViewNodeStore]. Mutated incrementally in place on commit. */
internal class ViewNode(
    val id: Long,
    val binding: ViewComponentBinding<*>,
    var props: Any,
    var shared: SharedProps,
    var place: ViewPlace,
    var emitter: ViewEmitter,
    var theme: ViewTheme,
) {
    var children: List<ViewNode> = emptyList()
    var parent: Long = VIEW_SURFACE_ROOT
    var handlers: Binding = Binding.None
    var measureLink: ViewLink? = null
    var measureEnvRev: Long = 0L
    var lastMeasureRev: Long? = place.measureRev
    var measureSeq: Long = 0L
    var textEnvironment: ViewTextEnvironment? = null
    var density: Float = 1f
    var rtl: Boolean = false
    /** Set while the parent's container draws this node instead of a View. */
    internal var inline: ViewInlineDrawing? = null
    private var connected = false
    val scope: ViewNodeScope<Any> = ViewNodeScope(this)

    val childScopes: List<ViewNodeScope<*>>
        get() = if (children.isEmpty()) emptyList() else children.map { it.scope }

    @Suppress("UNCHECKED_CAST")
    private val typedBinding: ViewComponentBinding<Any> get() = binding as ViewComponentBinding<Any>

    fun connect() {
        connected = true
        typedBinding.connect(scope)
    }

    fun reset() {
        typedBinding.reset(scope)
    }

    /** Runs once per [connect], even if [connect] threw. */
    fun disconnect() {
        if (!connected) return
        connected = false
        measureLink = null
        typedBinding.disconnect(scope)
    }
}

/**
 * Public read-only handle handed to [ViewComponentBinding] methods (`updateView`, `updatePalette`,
 * `connect`, `reset`, `disconnect`).
 */
class ViewNodeScope<P : Any> internal constructor(internal val node: ViewNode) {
    val nodeId: Long get() = node.id

    /** Alias for [nodeId]. */
    val id: Long get() = node.id

    /** Active attachment ID owning this node (for [dev.perigee.api.ControllerLeaseRegistry]), or 0L if detached. */
    val attachment: Long get() = node.measureLink?.attachmentId ?: 0L

    @Suppress("UNCHECKED_CAST")
    val props: P get() = node.props as P

    val shared: SharedProps get() = node.shared
    val emitter: ViewEmitter get() = node.emitter
    val rect: PxRect get() = node.place.rect
    val contentSize: PxSize? get() = node.place.content
    val measureRev: Long? get() = node.place.measureRev
    val children: List<ViewNodeScope<*>> get() = node.childScopes
    val theme: ViewTheme get() = node.theme
    val textEnvironment: ViewTextEnvironment? get() = node.textEnvironment
    val density: Float get() = node.density
    val rtl: Boolean get() = node.rtl

    /** Emits [payload] to the active handler binding if registered. */
    fun emit(payload: EventPayload) {
        node.emitter.emit(payload)
    }

    /** Reports an island node's measured pixel dimensions to the engine. */
    fun reportSize(widthPx: Int, heightPx: Int) {
        val rev = node.place.measureRev ?: return
        if (widthPx !in 0..MAX_VIEW_ISLAND_PX || heightPx !in 0..MAX_VIEW_ISLAND_PX) return
        val link = node.measureLink ?: return
        val seq = ++node.measureSeq
        link.reportIsland(node.id, node.measureEnvRev, rev, seq, widthPx, heightPx)
    }
}

/** A message that cannot be published. The tree on screen stays intact. */
internal sealed class ViewRefusal(message: String) : Exception(message) {
    /** Missing earlier revision; a full snapshot can repair it. */
    class Gap(message: String) : ViewRefusal(message)

    /** Component or property schema mismatch; resyncing will not help. */
    class Incompatible(message: String) : ViewRefusal(message)
}

/** A branch that leaves, and the direction of the swap that replaces it. */
internal class ViewLeaving(val node: ViewNode, val direction: SwapDirection)

/** The branches that come and go with motion in one message. */
internal class ViewPresenceChanges(val entering: List<ViewNode>, val leaving: List<ViewLeaving>)

/**
 * Bridge between [ViewNodeStore] and either a real Android [PerigeeViewSurface] or a headless
 * recording test adapter. Receives only incremental mutations for touched nodes.
 */
internal interface ViewMountAdapter {
    fun onNodeCreated(node: ViewNode)
    fun onNodeUpdated(node: ViewNode)
    fun onNodeEmitterUpdated(node: ViewNode) = onNodeUpdated(node)
    fun onChildrenShifted(
        parentId: Long,
        parentNode: ViewNode?,
        start: Int,
        count: Int,
        dx: Int,
        dy: Int,
        rtl: Boolean,
        revision: Long,
    ): Boolean = false
    fun onLayoutUpdated(
        touchedParents: Set<Long>,
        roots: List<ViewNode>,
        nodesById: Map<Long, ViewNode>,
        rootWidth: Int,
        rtl: Boolean,
        revision: Long,
    )
    fun onPaletteOnlyUpdate(nodes: Collection<ViewNode>)

    /** Branches that arrive or leave with motion. Comes before any of their Views change. */
    fun onPresence(changes: ViewPresenceChanges) = Unit
    fun onNodeRemoved(node: ViewNode)
    fun onCleared(nodes: List<ViewNode>)
}

/**
 * Retained UI node store applying Protocol v3 [ToRenderer.Batch] and [ToRenderer.Snapshot]
 * messages directly in place without tree diffing or slot tables.
 */
internal class ViewNodeStore(
    private val components: List<ViewComponentBinding<*>>,
    private val mountAdapter: ViewMountAdapter? = null,
) {
    private var nodes = HashMap<Long, ViewNode>()

    var roots: List<ViewNode> = emptyList()
        private set

    var revision: Long = 0L
        private set

    var palette: ViewPalette? = null
        private set

    var text: ViewTextEnvironment? = null
        private set

    private var lastRtl: Boolean = false
    private var lastRootWidth: Int = 0
    private var lastDisplayScale: Float = 1f

    private val rootTheme: ViewTheme = ViewTheme.root { palette ?: ViewPalette.Light }

    /** Count of commits that triggered layout/placement changes. */
    var relayoutCount: Long = 0L
        private set

    /** Count of view paint invalidations (including palette-only switches). */
    var invalidateCount: Long = 0L
        private set

    operator fun get(id: Long): ViewNode? = nodes[id]
    val size: Int get() = nodes.size

    fun stage(message: ToRenderer): Staged = when (message) {
        is ToRenderer.Batch -> {
            if (message.base != revision) {
                throw ViewRefusal.Gap("builds on ${message.base}, but $revision is here")
            }
            Staged(nodes, isSnapshot = false, expectedCapacity = message.ops.size)
                .also { staged -> message.ops.forEach(staged::apply) }
        }
        is ToRenderer.Snapshot -> Staged(emptyMap(), nodes, isSnapshot = true, expectedCapacity = message.nodes.size)
            .also { it.fill(message.nodes) }
    }.also { it.finish() }

    fun stageCompact(message: CompactMessage): Staged = when (message) {
        is CompactMessage.Batch -> {
            if (message.base != revision) {
                throw ViewRefusal.Gap("builds on ${message.base}, but $revision is here")
            }
            Staged(nodes, isSnapshot = false, expectedCapacity = message.ops.size).also { staged ->
                message.ops.forEach(staged::apply)
                message.places?.let(staged::applyPackedPlaces)
            }
        }
        is CompactMessage.Snapshot -> stage(message.snapshot)
    }.also { it.finish() }

    internal class Draft(val id: Long, val binding: ViewComponentBinding<*>, val node: ViewNode?) {
        var props: Any = node?.props ?: binding.codec.initial
        var shared: SharedProps = node?.shared ?: SharedProps()
        var children: MutableList<Long>? = null
        var handlers: Binding = node?.handlers ?: Binding.None
        var place: ViewPlace = node?.place ?: ViewPlace(PxRect.Zero, null)
        var parent: Long? = node?.parent
    }

    internal inner class Staged(
        private val base: Map<Long, ViewNode>,
        private val known: Map<Long, ViewNode> = emptyMap(),
        val isSnapshot: Boolean = base.isEmpty(),
        expectedCapacity: Int = 16,
    ) {
        val drafts = LinkedHashMap<Long, Draft>((expectedCapacity.coerceAtLeast(8) * 4) / 3 + 1)
        var placeOnly: HashMap<Long, Op.Place>? = null
            private set
        var packedPlaces: PackedPlaces? = null
            private set
        var shiftOps: ArrayList<Op.ShiftChildren>? = null
            private set
        private var _removed: HashSet<Long>? = null
        val removed: Set<Long> get() = _removed ?: emptySet()
        val hasRemoved: Boolean get() = _removed?.isNotEmpty() == true
        private var top: MutableList<Long>? = if (isSnapshot) ArrayList() else null
        val rootIds: List<Long>? get() = top

        private fun isRemoved(id: Long): Boolean = _removed?.contains(id) == true

        private fun markRemoved(id: Long) {
            (_removed ?: HashSet<Long>().also { _removed = it }).add(id)
        }

        private fun unmarkRemoved(id: Long) {
            _removed?.remove(id)
        }

        private fun topList(): MutableList<Long> =
            top ?: roots.mapTo(ArrayList()) { it.id }.also { top = it }

        private fun draft(id: Long): Draft = drafts[id] ?: run {
            val node = base[id]?.takeIf { !isRemoved(id) } ?: throw ViewRefusal.Gap("no node $id")
            Draft(id, node.binding, node).also { created ->
                placeOnly?.remove(id)?.let { op ->
                    created.place = ViewPlace(op.rect, op.content, op.measureRev)
                }
                drafts[id] = created
            }
        }

        private fun parentOf(id: Long): Long? {
            drafts[id]?.let { return it.parent }
            val node = base[id]?.takeIf { !isRemoved(id) } ?: throw ViewRefusal.Gap("no node $id")
            return node.parent
        }

        private fun currentChildIds(parent: Long): List<Long> {
            if (parent == VIEW_SURFACE_ROOT) {
                return top ?: roots.map { it.id }
            }
            val parentDraft = drafts[parent]
            if (parentDraft != null) {
                return parentDraft.children ?: parentDraft.node?.children?.map { it.id } ?: emptyList()
            }
            val node = base[parent]?.takeIf { !isRemoved(parent) }
                ?: throw ViewRefusal.Gap("no node $parent")
            return node.children.map { it.id }
        }

        private fun children(parent: Long): MutableList<Long> {
            if (parent == VIEW_SURFACE_ROOT) return topList()
            val draft = draft(parent)
            return draft.children ?: run {
                val now = draft.node?.children?.mapTo(ArrayList()) { it.id } ?: ArrayList()
                now.also { draft.children = it }
            }
        }

        private fun create(id: Long, kind: Int): Draft {
            val binding = components.getOrNull(kind - 1)
                ?: throw ViewRefusal.Incompatible("unknown component #$kind")
            if (id == VIEW_SURFACE_ROOT || id in drafts || (id in base && !isRemoved(id))) {
                throw ViewRefusal.Gap("node $id is already there")
            }
            val node = known[id]?.takeIf { it.binding === binding }
            val draft = Draft(id, binding, node)
            draft.parent = null
            if (node != null) {
                draft.props = binding.codec.initial
                draft.shared = SharedProps()
                if (node.children.isNotEmpty()) draft.children = ArrayList()
            }
            unmarkRemoved(id)
            drafts[id] = draft
            return draft
        }

        private inline fun checked(id: Long, work: () -> Unit) = try {
            work()
        } catch (error: SchemaException) {
            throw ViewRefusal.Incompatible("node $id: ${error.message}")
        }

        private fun set(draft: Draft, props: Map<Int, PropValue>) = checked(draft.id) {
            @Suppress("UNCHECKED_CAST")
            val binding = draft.binding as ViewComponentBinding<Any>
            var hasShared = false
            for ((id, value) in props) {
                if (id < SharedProps.FIRST) draft.props = binding.codec.set(draft.props, id, value)
                else hasShared = true
            }
            if (hasShared) {
                draft.shared = draft.shared.applyShared(props)
            }
        }

        private fun setText(draft: Draft, prop: Int, text: String) = checked(draft.id) {
            val value = PropValue.Str(text)
            if (prop < SharedProps.FIRST) {
                @Suppress("UNCHECKED_CAST")
                val binding = draft.binding as ViewComponentBinding<Any>
                draft.props = binding.codec.set(draft.props, prop, value)
            } else {
                draft.shared = draft.shared.set(prop, value)
            }
        }

        private fun insert(draft: Draft, parent: Long, index: Int) {
            if (draft.parent != null) throw ViewRefusal.Gap("node ${draft.id} already has a place")
            var above = parent
            while (above != VIEW_SURFACE_ROOT) {
                if (above == draft.id) throw ViewRefusal.Gap("node $above would contain itself")
                above = parentOf(above) ?: break
            }
            val siblings = children(parent)
            if (index !in 0..siblings.size) throw ViewRefusal.Gap("no place $index in node $parent")
            siblings.add(index, draft.id)
            draft.parent = parent
        }

        private fun detach(draft: Draft) {
            val parent = draft.parent ?: throw ViewRefusal.Gap("node ${draft.id} has no place")
            children(parent).remove(draft.id)
            draft.parent = null
        }

        private fun isNoOpMove(draft: Draft, parent: Long, index: Int): Boolean {
            if (draft.parent != parent) return false
            if (parent == VIEW_SURFACE_ROOT) {
                val current = top
                return if (current != null) {
                    index in current.indices && current[index] == draft.id
                } else {
                    index in roots.indices && roots[index].id == draft.id
                }
            }
            val parentDraft = drafts[parent]
            val current = parentDraft?.children
            return if (current != null) {
                index in current.indices && current[index] == draft.id
            } else {
                val existing = (parentDraft?.node ?: base[parent])?.children ?: return false
                index in existing.indices && existing[index].id == draft.id
            }
        }

        fun apply(op: Op) {
            when (op) {
                is Op.Create -> create(op.id, op.kind)
                is Op.Set -> set(draft(op.id), op.props)
                is Op.SetText -> setText(draft(op.id), op.prop, op.text)
                is Op.Reset -> {
                    val draft = draft(op.id)
                    @Suppress("UNCHECKED_CAST")
                    val binding = draft.binding as ViewComponentBinding<Any>
                    checked(op.id) {
                        if (op.prop < SharedProps.FIRST) draft.props = binding.codec.reset(draft.props, op.prop)
                        else draft.shared = draft.shared.reset(op.prop)
                    }
                }
                is Op.Insert -> insert(draft(op.id), op.parent, op.index)
                is Op.Move -> {
                    val draft = draft(op.id)
                    if (!isNoOpMove(draft, op.parent, op.index)) {
                        detach(draft)
                        insert(draft, op.parent, op.index)
                    }
                }
                is Op.Remove -> {
                    detach(draft(op.id))
                    val doomed = arrayListOf(op.id)
                    while (doomed.isNotEmpty()) {
                        val id = doomed.removeAt(doomed.lastIndex)
                        placeOnly?.remove(id)
                        val existing = drafts.remove(id)
                        if (existing != null) {
                            val kids = existing.children
                            if (kids != null) doomed.addAll(kids)
                            else existing.node?.children?.forEach { doomed += it.id }
                        } else {
                            base[id]?.children?.forEach { doomed += it.id }
                        }
                        markRemoved(id)
                    }
                }
                is Op.Bind -> {
                    val draft = draft(op.id)
                    if (op.binding.generation <= draft.handlers.generation) {
                        throw ViewRefusal.Gap("node ${op.id} has newer handlers")
                    }
                    draft.handlers = op.binding
                }
                is Op.Place -> {
                    val existingDraft = drafts[op.id]
                    if (existingDraft != null) {
                        existingDraft.place = ViewPlace(op.rect, op.content, op.measureRev)
                    } else {
                        val node = base[op.id]?.takeIf { !isRemoved(op.id) }
                            ?: throw ViewRefusal.Gap("no node ${op.id}")
                        val prev = node.place
                        if (prev.rect != op.rect || prev.content != op.content || prev.measureRev != op.measureRev) {
                            (placeOnly ?: HashMap<Long, Op.Place>().also { placeOnly = it })[op.id] = op
                        } else {
                            placeOnly?.remove(op.id)
                        }
                    }
                }
                is Op.ShiftChildren -> {
                    val kids = currentChildIds(op.parent)
                    val end = op.start + op.count
                    if (op.start < 0 || op.count < 0 || end > kids.size) {
                        throw ViewRefusal.Gap("shift range ${op.start}..$end out of bounds for ${op.parent}")
                    }
                    if (op.dx != 0 || op.dy != 0) {
                        (shiftOps ?: ArrayList<Op.ShiftChildren>().also { shiftOps = it }).add(op)
                    }
                }
            }
        }

        fun applyPackedPlaces(places: PackedPlaces) {
            val ids = places.ids
            val xs = places.xs
            val ys = places.ys
            val ws = places.ws
            val hs = places.hs
            val hc = places.hasContent
            val cws = places.contentWs
            val chs = places.contentHs
            val hm = places.hasMeasureRev
            val mrs = places.measureRevs
            for (i in 0 until places.count) {
                val id = ids[i]
                val existingDraft = drafts[id]
                if (existingDraft != null) {
                    existingDraft.place = ViewPlace(
                        rect = PxRect(xs[i], ys[i], ws[i], hs[i]),
                        content = if (hc[i]) PxSize(cws[i], chs[i]) else null,
                        measureRev = if (hm[i]) mrs[i] else null,
                    )
                } else {
                    if (isRemoved(id) || base[id] == null) {
                        throw ViewRefusal.Gap("no node $id")
                    }
                }
            }
            packedPlaces = places
        }

        fun fill(records: List<NodeRecord>) {
            for (record in records) {
                val draft = create(record.id, record.kind)
                set(draft, record.props)
                draft.handlers = record.binding
                draft.place = ViewPlace(record.rect, record.content, record.measureRev)
                val parent = record.parent ?: VIEW_SURFACE_ROOT
                insert(draft, parent, children(parent).size)
            }
            if (known.isNotEmpty()) {
                for (id in known.keys) {
                    if (id !in drafts) markRemoved(id)
                }
            }
        }

        fun finish() {
            for (draft in drafts.values) {
                if (draft.parent == null) throw ViewRefusal.Gap("node ${draft.id} has no place")
            }
        }
    }

    class Changes(
        val connected: List<ViewNode>,
        val reset: List<ViewNode>,
        val disconnected: List<ViewNode>,
    )

    /**
     * Applies a palette-only change immediately by re-tinting live views via `invalidate()`
     * without running layout (`relayoutCount` stays unchanged).
     */
    fun applyPaletteOnly(nextPalette: ViewPalette) {
        if (palette == nextPalette) return
        palette = nextPalette
        if (nodes.isNotEmpty()) {
            mountAdapter?.onPaletteOnlyUpdate(nodes.values)
            invalidateCount += nodes.size.toLong()
        }
    }

    fun commit(
        staged: Staged,
        revision: Long,
        envRev: Long,
        surroundings: ViewSurroundings,
        link: ViewLink,
    ): Changes = viewTraceSection({ "perigee.view.apply:$revision" }) {
        val prevPalette = palette
        val prevText = text
        val prevRtl = lastRtl
        val prevRootWidth = lastRootWidth
        val prevDisplayScale = lastDisplayScale
        val nextEnv = surroundings.environment
        val nextRootIds = staged.rootIds ?: roots.map { it.id }
        val nextDisplayScale = nextRootIds.firstOrNull()?.let { rootId ->
            (staged.drafts[rootId]?.shared ?: nodes[rootId]?.shared)?.displayScale
        }?.toFloat()?.takeIf { it.isFinite() && it > 0f }?.coerceIn(0.5f, 3.0f) ?: 1f
        val effectiveDensity = nextEnv.density * nextDisplayScale
        val effectiveText = if (nextDisplayScale == 1f) {
            surroundings.text
        } else {
            surroundings.text.withDensity(effectiveDensity)
        }
        val paletteChanged = prevPalette != null && prevPalette != surroundings.palette
        val geometryChanged = prevText !== effectiveText ||
            prevRtl != nextEnv.rtl ||
            prevRootWidth != nextEnv.width ||
            prevDisplayScale != nextDisplayScale

        // Fast path: pure palette-only surroundings update with zero tree mutations -> zero relayout!
        val placeOnly = staged.placeOnly
        val packedPlaces = staged.packedPlaces
        val shiftOps = staged.shiftOps
        if (!staged.isSnapshot && staged.drafts.isEmpty() && placeOnly.isNullOrEmpty() && packedPlaces == null && shiftOps.isNullOrEmpty() && !staged.hasRemoved && !geometryChanged) {
            palette = surroundings.palette
            this.revision = revision
            if (paletteChanged && nodes.isNotEmpty()) {
                mountAdapter?.onPaletteOnlyUpdate(nodes.values)
                invalidateCount += nodes.size.toLong()
            }
            return@viewTraceSection Changes(emptyList(), emptyList(), emptyList())
        }

        var presence: ViewPresenceChanges? = null
        var created: HashMap<Long, ViewNode>? = null
        var connected: ArrayList<ViewNode>? = null
        var disconnected: ArrayList<ViewNode>? = null

        if (staged.hasRemoved) {
            for (id in staged.removed) {
                val old = nodes[id] ?: continue
                (disconnected ?: ArrayList<ViewNode>().also { disconnected = it }).add(old)
            }
        }

        for (draft in staged.drafts.values) {
            if (draft.node == null) {
                nodes[draft.id]?.let { old ->
                    (disconnected ?: ArrayList<ViewNode>().also { disconnected = it }).add(old)
                }
                val node = ViewNode(
                    id = draft.id,
                    binding = draft.binding,
                    props = draft.props,
                    shared = draft.shared,
                    place = draft.place,
                    emitter = ViewEmitter(link, draft.id, draft.handlers),
                    theme = rootTheme,
                ).also {
                    it.handlers = draft.handlers
                    it.measureLink = link
                    it.measureEnvRev = envRev
                    it.lastMeasureRev = draft.place.measureRev
                    it.measureSeq = 0L
                    it.textEnvironment = effectiveText
                    it.density = effectiveDensity
                    it.rtl = nextEnv.rtl
                }
                (created ?: HashMap<Long, ViewNode>().also { created = it })[draft.id] = node
                (connected ?: ArrayList<ViewNode>().also { connected = it }).add(node)
            }
        }

        if (mountAdapter != null) presence = presenceChanges(staged, connected)

        fun resolveNode(id: Long): ViewNode = created?.get(id) ?: nodes.getValue(id)

        val touchedParents = HashSet<Long>()
        val updatedNodes = ArrayList<ViewNode>()
        var emitterOnlyNodes: ArrayList<ViewNode>? = null
        var layoutAffected = staged.isSnapshot || staged.hasRemoved || geometryChanged
        var needsThemePropagation = staged.isSnapshot || geometryChanged || hasThemeScopes

        for (draft in staged.drafts.values) {
            val node = draft.node ?: created!!.getValue(draft.id)
            val isNew = draft.node == null
            val nextEmitter = if (draft.handlers == node.handlers && node.measureLink === link) {
                node.emitter
            } else {
                ViewEmitter(link, draft.id, draft.handlers)
            }
            val nextChildren = draft.children?.let { ids ->
                if (ids.isEmpty()) emptyList() else ids.map(::resolveNode)
            } ?: node.children

            val propsChanged = isNew || (draft.props !== node.props && draft.props != node.props)
            val sharedChanged = isNew || (draft.shared !== node.shared && draft.shared != node.shared)
            val childrenChanged = isNew || (nextChildren !== node.children && nextChildren != node.children)
            val placeChanged = isNew || (draft.place != node.place)
            // Position-only Op.Place shifts (same width/height/content/measureRev) only need
            // parent child-bounds layout, NOT full view re-binding/invalidation/a11y/click re-attach.
            val sizeOrContentChanged = isNew ||
                draft.place.rect.width != node.place.rect.width ||
                draft.place.rect.height != node.place.rect.height ||
                draft.place.content != node.place.content ||
                draft.place.measureRev != node.place.measureRev
            val emitterChanged = nextEmitter !== node.emitter

            if (!themesNothing(draft.shared) || !themesNothing(node.shared)) {
                hasThemeScopes = true
                needsThemePropagation = true
            }

            node.props = draft.props
            node.shared = draft.shared
            node.children = nextChildren
            node.emitter = nextEmitter
            node.place = draft.place
            node.textEnvironment = effectiveText
            node.density = effectiveDensity
            node.rtl = nextEnv.rtl

            val nextParent = draft.parent ?: VIEW_SURFACE_ROOT
            if (isNew || node.parent != nextParent || placeChanged) {
                touchedParents += nextParent
                if (node.parent != nextParent) touchedParents += node.parent
                layoutAffected = true
            }
            if (childrenChanged) {
                touchedParents += node.id
                layoutAffected = true
            }
            if (isNew || propsChanged || sharedChanged || childrenChanged || sizeOrContentChanged) {
                updatedNodes += node
            } else if (emitterChanged) {
                (emitterOnlyNodes ?: ArrayList<ViewNode>().also { emitterOnlyNodes = it }).add(node)
            }
        }

        if (placeOnly != null && placeOnly.isNotEmpty()) {
            for ((id, op) in placeOnly) {
                val node = nodes[id] ?: continue
                val prev = node.place
                val sizeOrContentChanged = op.rect.width != prev.rect.width ||
                    op.rect.height != prev.rect.height ||
                    op.content != prev.content ||
                    op.measureRev != prev.measureRev
                node.place = ViewPlace(op.rect, op.content, op.measureRev)
                node.textEnvironment = effectiveText
                node.density = effectiveDensity
                node.rtl = nextEnv.rtl
                if (node.measureLink !== link || node.lastMeasureRev != op.measureRev) {
                    node.measureLink = link
                    node.measureEnvRev = envRev
                    node.lastMeasureRev = op.measureRev
                    node.measureSeq = 0L
                }
                touchedParents += node.parent
                layoutAffected = true
                if (sizeOrContentChanged || node.emitter.handles(dev.perigee.builtins.generated.ViewCodec.ON_LAYOUT)) {
                    updatedNodes += node
                }
            }
        }

        if (packedPlaces != null && packedPlaces.count > 0) {
            val ids = packedPlaces.ids
            val xs = packedPlaces.xs
            val ys = packedPlaces.ys
            val ws = packedPlaces.ws
            val hs = packedPlaces.hs
            val hc = packedPlaces.hasContent
            val cws = packedPlaces.contentWs
            val chs = packedPlaces.contentHs
            val hm = packedPlaces.hasMeasureRev
            val mrs = packedPlaces.measureRevs
            for (i in 0 until packedPlaces.count) {
                val id = ids[i]
                if (staged.drafts.containsKey(id)) continue
                val node = nodes[id] ?: continue
                val prev = node.place
                val x = xs[i]
                val y = ys[i]
                val w = ws[i]
                val h = hs[i]
                val prevRect = prev.rect
                val prevContent = prev.content
                val contentChanged = if (hc[i]) {
                    prevContent == null || prevContent.width != cws[i] || prevContent.height != chs[i]
                } else {
                    prevContent != null
                }
                val prevMr = prev.measureRev
                val mrChanged = if (hm[i]) prevMr != mrs[i] else prevMr != null
                val rectChanged = prevRect.x != x || prevRect.y != y || prevRect.width != w || prevRect.height != h
                if (!rectChanged && !contentChanged && !mrChanged) continue
                val sizeOrContentChanged = prevRect.width != w || prevRect.height != h || contentChanged || mrChanged
                val nextContent = if (!contentChanged) prevContent else if (hc[i]) PxSize(cws[i], chs[i]) else null
                val nextMr = if (!mrChanged) prevMr else if (hm[i]) mrs[i] else null
                node.place = ViewPlace(PxRect(x, y, w, h), nextContent, nextMr)
                node.textEnvironment = effectiveText
                node.density = effectiveDensity
                node.rtl = nextEnv.rtl
                if (node.measureLink !== link || node.lastMeasureRev != nextMr) {
                    node.measureLink = link
                    node.measureEnvRev = envRev
                    node.lastMeasureRev = nextMr
                    node.measureSeq = 0L
                }
                touchedParents += node.parent
                layoutAffected = true
                if (sizeOrContentChanged || node.emitter.handles(dev.perigee.builtins.generated.ViewCodec.ON_LAYOUT)) {
                    updatedNodes += node
                }
            }
        }

        staged.rootIds?.let { ids ->
            val tops = if (ids.isEmpty()) emptyList() else ids.map(::resolveNode)
            if (tops != roots) {
                roots = tops
                touchedParents += VIEW_SURFACE_ROOT
                layoutAffected = true
            }
        }

        var pureShiftOps: ArrayList<Op.ShiftChildren>? = null
        if (shiftOps != null && shiftOps.isNotEmpty()) {
            for (s in 0 until shiftOps.size) {
                val op = shiftOps[s]
                val kids = if (op.parent == VIEW_SURFACE_ROOT) {
                    roots
                } else {
                    (created?.get(op.parent) ?: nodes[op.parent])?.children ?: continue
                }
                val start = op.start
                val end = minOf(start + op.count, kids.size)
                val dx = op.dx
                val dy = op.dy
                for (i in start until end) {
                    val child = kids[i]
                    val prev = child.place
                    val r = prev.rect
                    child.place = ViewPlace(PxRect(r.x + dx, r.y + dy, r.width, r.height), prev.content, prev.measureRev)
                    child.textEnvironment = effectiveText
                    child.density = effectiveDensity
                    child.rtl = nextEnv.rtl
                }
                if (!geometryChanged && !staged.isSnapshot && !nextEnv.rtl && op.parent !in touchedParents) {
                    (pureShiftOps ?: ArrayList<Op.ShiftChildren>().also { pureShiftOps = it }).add(op)
                } else {
                    touchedParents += op.parent
                    layoutAffected = true
                }
            }
        }

        palette = surroundings.palette
        text = effectiveText
        lastRtl = nextEnv.rtl
        lastRootWidth = nextEnv.width
        lastDisplayScale = nextDisplayScale
        this.revision = revision

        var reset: ArrayList<ViewNode>? = null
        if (staged.isSnapshot) {
            val next = HashMap<Long, ViewNode>((staged.drafts.size * 4) / 3 + 1)
            for (draft in staged.drafts.values) {
                val node = draft.node ?: created!!.getValue(draft.id)
                updateCommitted(node, draft, envRev, link) {
                    (reset ?: ArrayList<ViewNode>().also { reset = it }).add(it)
                }
                next[draft.id] = node
            }
            nodes = next
        } else {
            for (draft in staged.drafts.values) {
                val node = draft.node ?: created!!.getValue(draft.id)
                updateCommitted(node, draft, envRev, link) {
                    (reset ?: ArrayList<ViewNode>().also { reset = it }).add(it)
                }
            }
            if (staged.hasRemoved) {
                for (id in staged.removed) nodes.remove(id)
            }
            created?.let(nodes::putAll)
        }

        // Propagate nested theme scopes top-down only when scopes exist, snapshot mounted, or
        // text/density/rtl surroundings changed — avoiding an O(N) full-tree walk on incremental batches.
        if (needsThemePropagation) {
            var anyScopeFound = false
            propagateThemes(roots, rootTheme, effectiveText, effectiveDensity, nextEnv.rtl) {
                anyScopeFound = true
            }
            hasThemeScopes = anyScopeFound
        }

        // Drive retained platform Views incrementally.
        presence?.let { mountAdapter?.onPresence(it) }
        disconnected?.forEach { old -> mountAdapter?.onNodeRemoved(old) }
        connected?.forEach { added -> mountAdapter?.onNodeCreated(added) }
        if (geometryChanged && !staged.isSnapshot) {
            for (node in nodes.values) {
                mountAdapter?.onNodeUpdated(node)
                invalidateCount += 1L
            }
        } else {
            for (node in updatedNodes) {
                mountAdapter?.onNodeUpdated(node)
                invalidateCount += 1L
            }
            emitterOnlyNodes?.forEach { node ->
                mountAdapter?.onNodeEmitterUpdated(node)
            }
        }
        if (paletteChanged && nodes.isNotEmpty()) {
            mountAdapter?.onPaletteOnlyUpdate(nodes.values)
            invalidateCount += nodes.size.toLong()
        }
        pureShiftOps?.forEach { op ->
            val parentNode = if (op.parent == VIEW_SURFACE_ROOT) null else nodes[op.parent]
            val shifted = mountAdapter?.onChildrenShifted(
                parentId = op.parent,
                parentNode = parentNode,
                start = op.start,
                count = op.count,
                dx = op.dx,
                dy = op.dy,
                rtl = nextEnv.rtl,
                revision = revision,
            ) == true
            if (!shifted) {
                touchedParents += op.parent
                layoutAffected = true
            }
        }
        if (layoutAffected) {
            if (geometryChanged || staged.isSnapshot) {
                touchedParents += VIEW_SURFACE_ROOT
                for (node in nodes.values) {
                    if (node.children.isNotEmpty()) touchedParents += node.id
                }
            }
            mountAdapter?.onLayoutUpdated(
                touchedParents = touchedParents,
                roots = roots,
                nodesById = nodes,
                rootWidth = nextEnv.width,
                rtl = nextEnv.rtl,
                revision = revision,
            )
            relayoutCount += 1L
        }

        Changes(connected ?: emptyList(), reset ?: emptyList(), disconnected ?: emptyList())
    }

    private var hasThemeScopes: Boolean = false

    private fun themesNothing(shared: SharedProps): Boolean =
        shared.scopes.isEmpty() && shared.motion.springs.isEmpty()

    /** The branches that come and go with motion in this message. A snapshot only restores. */
    private fun presenceChanges(staged: Staged, connected: List<ViewNode>?): ViewPresenceChanges? {
        if (staged.isSnapshot) return null
        val entering = connected?.filter { it.shared.motion.enter != PresenceEffect.None }.orEmpty()
        val leaving = if (!staged.hasRemoved) {
            emptyList()
        } else {
            staged.removed.mapNotNull { id ->
                val node = nodes[id] ?: return@mapNotNull null
                // What was inside a branch leaves with its picture.
                if (node.shared.motion.exit == PresenceEffect.None || node.parent in staged.removed) return@mapNotNull null
                // A swap's new branch knows which way the change goes.
                val direction = entering.firstOrNull { staged.drafts[it.id]?.parent == node.parent }
                    ?.shared?.motion?.swapDirection ?: SwapDirection.None
                ViewLeaving(node, direction)
            }
        }
        return if (entering.isEmpty() && leaving.isEmpty()) null else ViewPresenceChanges(entering, leaving)
    }

    private fun propagateThemes(
        list: List<ViewNode>,
        parentTheme: ViewTheme,
        textEnv: ViewTextEnvironment,
        density: Float,
        rtl: Boolean,
        onScopeSeen: () -> Unit,
    ) {
        for (i in list.indices) {
            val node = list[i]
            val effective = if (themesNothing(node.shared)) {
                parentTheme
            } else {
                onScopeSeen()
                parentTheme.nested(node.shared)
            }
            node.theme = effective
            node.textEnvironment = textEnv
            node.density = density
            node.rtl = rtl
            if (node.children.isNotEmpty()) {
                propagateThemes(node.children, effective, textEnv, density, rtl, onScopeSeen)
            }
        }
    }

    private inline fun updateCommitted(
        node: ViewNode,
        draft: Draft,
        envRev: Long,
        link: ViewLink,
        onReset: (ViewNode) -> Unit,
    ) {
        node.parent = draft.parent ?: VIEW_SURFACE_ROOT
        if (node.measureLink !== link || node.lastMeasureRev != draft.place.measureRev) {
            node.measureLink = link
            node.measureEnvRev = envRev
            node.lastMeasureRev = draft.place.measureRev
            node.measureSeq = 0L
        }
        if (node.handlers.generation != draft.handlers.generation) {
            if (draft.node != null) onReset(node)
            node.handlers = draft.handlers
        }
    }

    fun clear(): List<ViewNode> {
        val all = nodes.values.toList()
        nodes = HashMap()
        roots = emptyList()
        revision = 0L
        palette = null
        text = null
        mountAdapter?.onCleared(all)
        return all
    }
}
