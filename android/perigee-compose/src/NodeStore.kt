package dev.perigee.compose

import androidx.collection.LongObjectMap
import androidx.collection.MutableLongObjectMap
import androidx.collection.MutableLongSet
import androidx.collection.emptyLongObjectMap
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import dev.perigee.api.Binding
import dev.perigee.api.EventPayload
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PropValue
import dev.perigee.api.PxRect
import dev.perigee.api.PxSize
import dev.perigee.api.SchemaException
import dev.perigee.api.SharedProps
import dev.perigee.api.ToRenderer

/** Sends what a user did on one node to the handler that was there at that time. */
@Stable
class Emitter internal constructor(
    private val link: Link,
    private val node: Long,
    private val binding: Binding,
) {
    fun handles(event: Int): Boolean = binding.has(event)

    /** Does nothing without a handler, or once this screen no longer counts. */
    fun emit(payload: EventPayload) {
        if (handles(payload.event)) link.send(node, binding.generation, payload)
    }
}

/** What a commit changes about how a node looks. Composition reads it. */
internal data class Look(
    val props: Any,
    val shared: SharedProps,
    val children: List<Node>,
    val emitter: Emitter,
) {
    val childScopes: List<NodeScope<*>> by lazy(LazyThreadSafetyMode.PUBLICATION) {
        if (children.isEmpty()) emptyList() else children.map { it.scope }
    }
}

/** Where a node is. Only layout reads it, so moving a node composes nothing. */
internal data class Place(val rect: PxRect, val content: PxSize?, val measureRev: Long? = null)

internal const val MAX_ISLAND_PX: Int = 1_000_000

@Stable
internal class Node(val id: Long, val binding: ComponentBinding<*>, look: Look, place: Place) {
    var look by mutableStateOf(look)
    var place by mutableStateOf(place)
    var parent: Long = SURFACE
    var handlers: Binding = Binding.None
    var measureLink: Link? = null
    var measureEnvRev: Long = 0L
    var lastMeasureRev: Long? = place.measureRev
    var measureSeq: Long = 0L
    private var connected = false
    val scope = NodeScope<Any>(this)

    @Suppress("UNCHECKED_CAST") // Its own codec made the properties.
    private val listener get() = binding as ComponentBinding<Any>

    fun connect() {
        connected = true
        listener.connect(scope)
    }

    fun reset() = listener.reset(scope)

    /** Once, however often it is asked, and only after [connect]. */
    fun disconnect() {
        if (!connected) return
        connected = false
        measureLink = null
        listener.disconnect(scope)
    }
}

/** What a [ComponentBinding] sees of its node. Reading it in composition follows its changes. */
@Stable
class NodeScope<P : Any> internal constructor(internal val node: Node) {
    val id: Long get() = node.id

    /** Active attachment ID owning this node, or `0L` if detached. */
    val attachment: Long get() = node.measureLink?.attachmentId ?: 0L

    @Suppress("UNCHECKED_CAST") // The codec of the same binding made them.
    val props: P get() = node.look.props as P
    val shared: SharedProps get() = node.look.shared
    val emitter: Emitter get() = node.look.emitter

    /** Laid-out rectangle in physical pixels, relative to the parent. Reading in layout follows moves. */
    val rect: PxRect get() = node.place.rect

    /** Laid-out scrollable content extent in physical pixels, or null if not a scroll container. */
    val contentSize: PxSize? get() = node.place.content

    /** Read-only child scopes in engine order. Reading in composition follows child changes. */
    val children: List<NodeScope<*>> get() = node.look.childScopes

    /** Engine-issued measurement revision for island nodes, or null for non-islands. */
    val measureRev: Long? get() = node.place.measureRev

    /**
     * Reports the measured pixel size of an island node to the engine. Automatically captures the
     * active attachment target, node ID, environment revision, measurement revision and sequence.
     */
    fun reportSize(widthPx: Int, heightPx: Int) {
        val rev = node.place.measureRev ?: return
        if (widthPx !in 0..MAX_ISLAND_PX || heightPx !in 0..MAX_ISLAND_PX) return
        val link = node.measureLink ?: return
        val seq = ++node.measureSeq
        link.reportIsland(node.id, node.measureEnvRev, rev, seq, widthPx, heightPx)
    }
}

internal const val SURFACE = 0L

/** A message that can't be published. The tree on screen hasn't changed. */
internal sealed class Refusal(message: String) : Exception(message) {
    /** Something before it is missing. A full snapshot helps. */
    class Gap(message: String) : Refusal(message)

    /** The two sides disagree about components or properties. Nothing sent again would help. */
    class Incompatible(message: String) : Refusal(message)
}

/** The tree on screen. Used only on the main thread, except that Compose may read its states. */
@Stable
internal class NodeStore(private val components: List<ComponentBinding<*>>) {
    private var nodes = MutableLongObjectMap<Node>()
    var roots by mutableStateOf(emptyList<Node>())
        private set

    /** What is published. It says nothing about what has been drawn. */
    var revision by mutableStateOf(0L)
        private set
    /** The host's state that this tree was laid out with. Null before the first commit. */
    var palette by mutableStateOf<HostPalette?>(null)
        private set
    var text by mutableStateOf<TextEnvironment?>(null)
        private set

    operator fun get(id: Long): Node? = nodes[id]
    val size: Int get() = nodes.size

    /** Applies a palette-only change immediately on the UI thread without touching the tree. */
    fun applyPalette(next: HostPalette) {
        if (palette == next) return
        Snapshot.withMutableSnapshot {
            palette = next
        }
    }

    /** Checks a whole message and prepares the result, without touching anything on screen. */
    fun stage(message: ToRenderer): Staged = when (message) {
        is ToRenderer.Batch -> {
            if (message.base != revision) throw Refusal.Gap("builds on ${message.base}, but $revision is here")
            Staged(nodes, isSnapshot = false).also { staged -> message.ops.forEach(staged::apply) }
        }
        is ToRenderer.Snapshot -> Staged(emptyLongObjectMap(), nodes, isSnapshot = true).also { it.fill(message.nodes) }
    }.also { it.finish() }

    /** One node in preparation. */
    internal class Draft(val id: Long, val binding: ComponentBinding<*>, val node: Node?) {
        var props: Any = node?.look?.props ?: binding.codec.initial
        var shared: SharedProps = node?.look?.shared ?: SharedProps()
        var children: MutableList<Long>? = null
        var handlers: Binding = node?.handlers ?: Binding.None
        var place: Place = node?.place ?: Place(PxRect.Zero, null)
        var parent: Long? = node?.parent
    }

    /** Copies only what a message touches. */
    internal inner class Staged(
        private val base: LongObjectMap<Node>,
        /** Nodes that a snapshot may take over, so that scrolling and focus survive a repair. */
        private val known: LongObjectMap<Node> = emptyLongObjectMap(),
        val isSnapshot: Boolean = base.isEmpty(),
    ) {
        val drafts = LinkedHashMap<Long, Draft>()
        private var _removed: MutableLongSet? = null
        val hasRemoved: Boolean get() = _removed?.isNotEmpty() == true
        private var top: MutableList<Long>? = if (isSnapshot) ArrayList() else null
        val rootIds: List<Long>? get() = top

        inline fun forEachRemoved(block: (Long) -> Unit) {
            _removed?.forEach(block)
        }

        private fun isRemoved(id: Long): Boolean = _removed?.contains(id) == true

        private fun markRemoved(id: Long) {
            (_removed ?: MutableLongSet().also { _removed = it }).add(id)
        }

        private fun unmarkRemoved(id: Long) {
            _removed?.remove(id)
        }

        private fun topList(): MutableList<Long> =
            top ?: roots.mapTo(ArrayList()) { it.id }.also { top = it }

        private fun draft(id: Long): Draft = drafts[id] ?: run {
            val node = base[id]?.takeIf { !isRemoved(id) } ?: throw Refusal.Gap("no node $id")
            Draft(id, node.binding, node).also { drafts[id] = it }
        }

        private fun parentOf(id: Long): Long? {
            drafts[id]?.let { return it.parent }
            val node = base[id]?.takeIf { !isRemoved(id) } ?: throw Refusal.Gap("no node $id")
            return node.parent
        }

        private fun children(parent: Long): MutableList<Long> {
            if (parent == SURFACE) return topList()
            val draft = draft(parent)
            return draft.children ?: run {
                val now = draft.node?.look?.children?.mapTo(ArrayList()) { it.id } ?: ArrayList()
                now.also { draft.children = it }
            }
        }

        private fun create(id: Long, kind: Int): Draft {
            val binding = components.getOrNull(kind - 1) ?: throw Refusal.Incompatible("unknown component #$kind")
            if (id == SURFACE || id in drafts || (base.containsKey(id) && !isRemoved(id))) {
                throw Refusal.Gap("node $id is already there")
            }
            val node = known[id]?.takeIf { it.binding === binding }
            val draft = Draft(id, binding, node)
            draft.parent = null
            if (node != null) {
                // A snapshot says everything, so nothing old may remain.
                draft.props = binding.codec.initial
                draft.shared = SharedProps()
                if (node.look.children.isNotEmpty()) draft.children = ArrayList()
            }
            unmarkRemoved(id)
            drafts[id] = draft
            return draft
        }

        private inline fun checked(id: Long, work: () -> Unit) = try {
            work()
        } catch (error: SchemaException) {
            throw Refusal.Incompatible("node $id: ${error.message}")
        }

        private fun set(draft: Draft, props: Map<Int, PropValue>) = checked(draft.id) {
            @Suppress("UNCHECKED_CAST")
            val binding = draft.binding as ComponentBinding<Any>
            for ((id, value) in props) {
                if (id < SharedProps.FIRST) draft.props = binding.codec.set(draft.props, id, value)
                else draft.shared = draft.shared.set(id, value)
            }
        }

        private fun insert(draft: Draft, parent: Long, index: Int) {
            if (draft.parent != null) throw Refusal.Gap("node ${draft.id} already has a place")
            var above = parent
            while (above != SURFACE) {
                if (above == draft.id) throw Refusal.Gap("node $above would contain itself")
                above = parentOf(above) ?: break
            }
            val siblings = children(parent)
            if (index !in 0..siblings.size) throw Refusal.Gap("no place $index in node $parent")
            siblings.add(index, draft.id)
            draft.parent = parent
        }

        private fun detach(draft: Draft) {
            val parent = draft.parent ?: throw Refusal.Gap("node ${draft.id} has no place")
            children(parent).remove(draft.id)
            draft.parent = null
        }

        private fun isNoOpMove(draft: Draft, parent: Long, index: Int): Boolean {
            if (draft.parent != parent) return false
            if (parent == SURFACE) {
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
                val existing = (parentDraft?.node ?: base[parent])?.look?.children ?: return false
                index in existing.indices && existing[index].id == draft.id
            }
        }

        fun apply(op: Op) {
            when (op) {
                is Op.Create -> create(op.id, op.kind)
                is Op.Set -> set(draft(op.id), op.props)
                is Op.Reset -> {
                    val draft = draft(op.id)
                    @Suppress("UNCHECKED_CAST")
                    val binding = draft.binding as ComponentBinding<Any>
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
                        val existing = drafts.remove(id)
                        if (existing != null) {
                            val kids = existing.children
                            if (kids != null) doomed.addAll(kids)
                            else existing.node?.look?.children?.forEach { doomed += it.id }
                        } else {
                            base[id]?.look?.children?.forEach { doomed += it.id }
                        }
                        markRemoved(id)
                    }
                }
                is Op.Bind -> {
                    val draft = draft(op.id)
                    if (op.binding.generation <= draft.handlers.generation) {
                        throw Refusal.Gap("node ${op.id} has newer handlers")
                    }
                    draft.handlers = op.binding
                }
                is Op.Place -> draft(op.id).place = Place(op.rect, op.content, op.measureRev)
                is Op.SetText -> {
                    val draft = draft(op.id)
                    @Suppress("UNCHECKED_CAST")
                    val binding = draft.binding as ComponentBinding<Any>
                    val value = PropValue.Str(op.text)
                    checked(op.id) {
                        if (op.prop < SharedProps.FIRST) draft.props = binding.codec.set(draft.props, op.prop, value)
                        else draft.shared = draft.shared.set(op.prop, value)
                    }
                }
                is Op.ShiftChildren -> {
                    val kids = children(op.parent)
                    val end = op.start + op.count
                    if (op.start < 0 || op.count < 0 || end > kids.size) {
                        throw Refusal.Gap("shift range ${op.start}..$end out of bounds for ${op.parent}")
                    }
                    if (op.dx != 0 || op.dy != 0) {
                        for (i in op.start until end) {
                            val d = draft(kids[i])
                            val r = d.place.rect
                            d.place = Place(PxRect(r.x + op.dx, r.y + op.dy, r.width, r.height), d.place.content, d.place.measureRev)
                        }
                    }
                }
            }
        }

        fun fill(records: List<NodeRecord>) {
            for (record in records) {
                val draft = create(record.id, record.kind)
                set(draft, record.props)
                draft.handlers = record.binding
                draft.place = Place(record.rect, record.content, record.measureRev)
                val parent = record.parent ?: SURFACE
                insert(draft, parent, children(parent).size)
            }
            if (known.isNotEmpty()) {
                known.forEachKey { id ->
                    if (id !in drafts) markRemoved(id)
                }
            }
        }

        fun finish() {
            for (draft in drafts.values) {
                if (draft.parent == null) throw Refusal.Gap("node ${draft.id} has no place")
            }
        }
    }

    /** What else a commit has to tell the bindings. */
    class Changes(val connected: List<Node>, val reset: List<Node>, val disconnected: List<Node>)

    private inline fun updateCommitted(
        node: Node,
        draft: Draft,
        envRev: Long,
        link: Link,
        onReset: (Node) -> Unit,
    ) {
        node.parent = draft.parent ?: SURFACE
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

    /** Shows everything at once. If it throws, nothing has changed. */
    fun commit(
        staged: Staged,
        revision: Long,
        envRev: Long,
        surroundings: Surroundings,
        link: Link,
    ): Changes = traceSection("perigee.apply:$revision") {
        var created: MutableLongObjectMap<Node>? = null
        var connected: ArrayList<Node>? = null
        var disconnected: ArrayList<Node>? = null
        if (staged.hasRemoved) {
            staged.forEachRemoved { id ->
                val old = nodes[id] ?: return@forEachRemoved
                (disconnected ?: ArrayList<Node>().also { disconnected = it }).add(old)
            }
        }
        for (draft in staged.drafts.values) {
            if (draft.node == null) {
                // A node that another kind replaced under the same number.
                nodes[draft.id]?.let { old ->
                    (disconnected ?: ArrayList<Node>().also { disconnected = it }).add(old)
                }
                val node = Node(
                    draft.id, draft.binding,
                    Look(draft.props, draft.shared, emptyList(), Emitter(link, draft.id, draft.handlers)), draft.place,
                ).also {
                    it.handlers = draft.handlers
                    it.measureLink = link
                    it.measureEnvRev = envRev
                    it.lastMeasureRev = draft.place.measureRev
                    it.measureSeq = 0L
                }
                (created ?: MutableLongObjectMap<Node>().also { created = it })[draft.id] = node
                (connected ?: ArrayList<Node>().also { connected = it }).add(node)
            }
        }
        fun node(id: Long): Node = created?.get(id) ?: checkNotNull(nodes[id]) { "missing node $id" }
        Snapshot.withMutableSnapshot {
            for (draft in staged.drafts.values) {
                val node = draft.node ?: checkNotNull(created?.get(draft.id)) { "missing created node ${draft.id}" }
                val before = node.look
                // Reconnect emitters when handlers change or a new attachment took over.
                val emitter =
                    if (draft.handlers == node.handlers && node.measureLink === link) before.emitter
                    else Emitter(link, draft.id, draft.handlers)
                val children = draft.children?.let { ids ->
                    if (ids.isEmpty()) emptyList() else ids.map(::node)
                } ?: before.children
                if (draft.props !== before.props && draft.props != before.props ||
                    draft.shared !== before.shared && draft.shared != before.shared ||
                    children !== before.children && children != before.children ||
                    emitter !== before.emitter
                ) {
                    node.look = Look(draft.props, draft.shared, children, emitter)
                }
                if (draft.place != node.place) node.place = draft.place
            }
            staged.rootIds?.let { ids ->
                val tops = if (ids.isEmpty()) emptyList() else ids.map(::node)
                if (tops != roots) roots = tops
            }
            palette = surroundings.palette
            text = surroundings.text
            this.revision = revision
        }
        // From here on nothing can fail.
        var reset: ArrayList<Node>? = null
        if (staged.isSnapshot) {
            val next = MutableLongObjectMap<Node>(staged.drafts.size)
            for (draft in staged.drafts.values) {
                val node = draft.node ?: checkNotNull(created?.get(draft.id)) { "missing created node ${draft.id}" }
                updateCommitted(node, draft, envRev, link) {
                    (reset ?: ArrayList<Node>().also { reset = it }).add(it)
                }
                next[draft.id] = node
            }
            nodes = next
        } else {
            for (draft in staged.drafts.values) {
                val node = draft.node ?: checkNotNull(created?.get(draft.id)) { "missing created node ${draft.id}" }
                updateCommitted(node, draft, envRev, link) {
                    (reset ?: ArrayList<Node>().also { reset = it }).add(it)
                }
            }
            if (staged.hasRemoved) {
                staged.forEachRemoved { id -> nodes.remove(id) }
            }
            created?.let(nodes::putAll)
        }
        Changes(connected ?: emptyList(), reset ?: emptyList(), disconnected ?: emptyList())
    }

    /** Empties the store and returns what was in it. */
    fun clear(): List<Node> {
        val all = ArrayList<Node>(nodes.size).apply { nodes.forEachValue { add(it) } }
        nodes = MutableLongObjectMap()
        Snapshot.withMutableSnapshot {
            roots = emptyList()
            revision = 0
            palette = null
            text = null
        }
        return all
    }
}
