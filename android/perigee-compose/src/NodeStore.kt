package dev.perigee.compose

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
    private var nodes = HashMap<Long, Node>()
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

    /** Checks a whole message and prepares the result, without touching anything on screen. */
    fun stage(message: ToRenderer): Staged = when (message) {
        is ToRenderer.Batch -> {
            if (message.base != revision) throw Refusal.Gap("builds on ${message.base}, but $revision is here")
            Staged(nodes).also { staged -> message.ops.forEach(staged::apply) }
        }
        is ToRenderer.Snapshot -> Staged(emptyMap(), nodes).also { it.fill(message.nodes) }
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
        private val base: Map<Long, Node>,
        /** Nodes that a snapshot may take over, so that scrolling and focus survive a repair. */
        private val known: Map<Long, Node> = emptyMap(),
    ) {
        val drafts = LinkedHashMap<Long, Draft>()
        val removed = HashSet<Long>()
        private val top: MutableList<Long> =
            if (known.isEmpty()) roots.mapTo(ArrayList()) { it.id } else ArrayList()
        val rootIds: List<Long> get() = top
        val isSnapshot = base.isEmpty()

        init {
            // A snapshot for a store that was never filled also starts from nothing.
            if (isSnapshot) top.clear()
        }

        private fun draft(id: Long): Draft = drafts[id] ?: run {
            val node = base[id]?.takeIf { id !in removed } ?: throw Refusal.Gap("no node $id")
            Draft(id, node.binding, node).also { drafts[id] = it }
        }

        private fun children(parent: Long): MutableList<Long> {
            if (parent == SURFACE) return top
            val draft = draft(parent)
            return draft.children ?: run {
                val now = draft.node?.look?.children?.mapTo(ArrayList()) { it.id } ?: ArrayList()
                now.also { draft.children = it }
            }
        }

        private fun create(id: Long, kind: Int): Draft {
            val binding = components.getOrNull(kind - 1) ?: throw Refusal.Incompatible("unknown component #$kind")
            if (id == SURFACE || id in drafts || (id in base && id !in removed)) {
                throw Refusal.Gap("node $id is already there")
            }
            val node = known[id]?.takeIf { it.binding === binding }
            val draft = Draft(id, binding, node)
            draft.parent = null
            if (node != null) {
                // A snapshot says everything, so nothing old may remain.
                draft.props = binding.codec.initial
                draft.shared = SharedProps()
                draft.children = ArrayList()
            }
            removed.remove(id)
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
                above = draft(above).parent ?: break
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
                    detach(draft)
                    insert(draft, op.parent, op.index)
                }
                is Op.Remove -> {
                    detach(draft(op.id))
                    val doomed = arrayListOf(op.id)
                    while (doomed.isNotEmpty()) {
                        val id = doomed.removeAt(doomed.lastIndex)
                        doomed += children(id)
                        drafts.remove(id)
                        removed += id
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
            removed += known.keys - drafts.keys
        }

        fun finish() {
            drafts.values.find { it.parent == null }?.let { throw Refusal.Gap("node ${it.id} has no place") }
        }
    }

    /** What else a commit has to tell the bindings. */
    class Changes(val connected: List<Node>, val reset: List<Node>, val disconnected: List<Node>)

    /** Shows everything at once. If it throws, nothing has changed. */
    fun commit(
        staged: Staged,
        revision: Long,
        envRev: Long,
        surroundings: Surroundings,
        link: Link,
    ): Changes {
        val next = if (staged.isSnapshot) HashMap() else HashMap(nodes)
        val connected = ArrayList<Node>()
        val reset = ArrayList<Node>()
        val gone = staged.removed.mapNotNull { nodes[it] }
        // A node that another kind replaced under the same number.
        val replaced = staged.drafts.values.mapNotNull { draft -> nodes[draft.id]?.takeIf { it !== draft.node } }
        next.keys.removeAll(staged.removed)
        for (draft in staged.drafts.values) {
            val node = draft.node ?: Node(
                draft.id, draft.binding,
                Look(draft.props, draft.shared, emptyList(), Emitter(link, draft.id, draft.handlers)), draft.place,
            ).also {
                it.measureLink = link
                it.measureEnvRev = envRev
                it.lastMeasureRev = draft.place.measureRev
                it.measureSeq = 0L
                connected += it
            }
            next[draft.id] = node
        }
        fun node(id: Long) = next.getValue(id)
        Snapshot.withMutableSnapshot {
            for (draft in staged.drafts.values) {
                val node = node(draft.id)
                val before = node.look
                // Reconnect emitters when handlers change or a new attachment took over.
                val emitter =
                    if (draft.handlers == node.handlers && node.measureLink === link) before.emitter
                    else Emitter(link, draft.id, draft.handlers)
                val children = draft.children?.map(::node) ?: before.children
                val look = Look(draft.props, draft.shared, children, emitter)
                if (look != before) node.look = look
                if (draft.place != node.place) node.place = draft.place
            }
            val tops = staged.rootIds.map(::node)
            if (tops != roots) roots = tops
            palette = surroundings.palette
            text = surroundings.text
            this.revision = revision
        }
        // From here on nothing can fail.
        for (draft in staged.drafts.values) {
            val node = node(draft.id)
            node.parent = draft.parent ?: SURFACE
            if (node.measureLink !== link || node.lastMeasureRev != draft.place.measureRev) {
                node.measureLink = link
                node.measureEnvRev = envRev
                node.lastMeasureRev = draft.place.measureRev
                node.measureSeq = 0L
            }
            if (node.handlers.generation != draft.handlers.generation) {
                if (draft.node != null) reset += node
                node.handlers = draft.handlers
            }
        }
        nodes = next
        return Changes(connected, reset, gone + replaced)
    }

    /** Empties the store and returns what was in it. */
    fun clear(): List<Node> {
        val all = nodes.values.toList()
        nodes = HashMap()
        Snapshot.withMutableSnapshot {
            roots = emptyList()
            revision = 0
            palette = null
            text = null
        }
        return all
    }
}
