package dev.perigee.cards.checks

import android.os.Handler
import android.os.Looper
import dev.perigee.api.Attachment
import dev.perigee.api.Environment
import dev.perigee.api.EventPayload
import dev.perigee.api.MessageListener
import dev.perigee.api.MountEvent
import dev.perigee.api.MountId
import dev.perigee.api.NodeRecord
import dev.perigee.api.Op
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.Protocol
import dev.perigee.api.PxRect
import dev.perigee.api.TextMetrics
import dev.perigee.api.TextPort
import dev.perigee.api.TextRequest
import dev.perigee.api.ToRenderer
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger

/** The real engine, with a record of what passes between it and the renderer. */
class Spy(private val engine: PerigeeEngine) : PerigeeEngine by engine {
    class Delivery(val bytes: ByteArray, val copy: ByteArray, val onMain: Boolean)
    class Sent(val node: Long, val binding: Int, val observed: Long, val sequence: Long)

    val deliveries = CopyOnWriteArrayList<Delivery>()
    val ops = CopyOnWriteArrayList<Op>()
    val events = CopyOnWriteArrayList<Sent>()
    val attachments = CopyOnWriteArrayList<Attachment>()
    val heard = CopyOnWriteArrayList<MountEvent>()
    val nodes = Mirror()

    /** Messages wait in [held] instead of reaching the renderer. */
    @Volatile var holding = false
    val held = CopyOnWriteArrayList<() -> Unit>()

    /** Changes a message on its way. Null loses it. */
    @Volatile var tamper: (ToRenderer, ByteArray) -> ByteArray? = { _, bytes -> bytes }

    /** Acknowledgements take this long. */
    @Volatile var ackDelayMs = 0L
    /** Overrides [Environment.reducedMotion] on outbound environment updates when non-null. */
    @Volatile var reducedMotionOverride: Boolean? = null
    @Volatile var lastEnvironment: Environment? = null
    val resyncs = AtomicInteger()
    val environments = AtomicInteger()
    private val later = Handler(Looper.getMainLooper())

    init {
        engine.addListener { heard += it }
    }

    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        val attachment = engine.attach(mount) { bytes ->
            deliveries += Delivery(bytes, bytes.copyOf(), Looper.myLooper() == Looper.getMainLooper())
            val message = Protocol.decode(bytes)
            if (message is ToRenderer.Batch) ops += message.ops
            nodes.apply(message)
            val sent = tamper(message, bytes) ?: return@attach
            if (holding) held += { listener.onMessage(sent) } else listener.onMessage(sent)
        }
        attachments += attachment
        return object : Attachment by attachment {
            override fun event(
                node: Long, bindingGeneration: Int, observed: Long, sequence: Long, payload: EventPayload,
            ) {
                events += Sent(node, bindingGeneration, observed, sequence)
                attachment.event(node, bindingGeneration, observed, sequence, payload)
            }

            override fun ack(revision: Long) {
                if (ackDelayMs == 0L) return attachment.ack(revision)
                later.postDelayed({ runCatching { attachment.ack(revision) } }, ackDelayMs)
            }

            override fun resync(seen: Long) {
                resyncs.incrementAndGet()
                attachment.resync(seen)
            }

            override fun environment(revision: Long, environment: Environment) {
                val sent = reducedMotionOverride?.let { environment.copy(reducedMotion = it) } ?: environment
                lastEnvironment = sent
                environments.incrementAndGet()
                attachment.environment(revision, sent)
            }
        }
    }
}

/** Enough of the tree to find where something is. */
class Mirror {
    private class Entry(var kind: Int, var parent: Long?, var props: Map<Int, Any>, var rect: PxRect, var binding: Int)

    private val nodes = HashMap<Long, Entry>()

    @Synchronized
    fun apply(message: ToRenderer) {
        when (message) {
            is ToRenderer.Snapshot -> {
                nodes.clear()
                for (it: NodeRecord in message.nodes) {
                    nodes[it.id] = Entry(it.kind, it.parent, it.props, it.rect, it.binding.generation)
                }
            }
            is ToRenderer.Batch -> for (op in message.ops) when (op) {
                is Op.Create -> nodes[op.id] = Entry(op.kind, null, emptyMap(), PxRect.Zero, 0)
                is Op.Set -> nodes.getValue(op.id).let { it.props = it.props + op.props }
                is Op.SetText -> nodes.getValue(op.id).let { it.props = it.props + (op.prop to dev.perigee.api.PropValue.Str(op.text)) }
                is Op.Reset -> nodes.getValue(op.id).let { it.props = it.props - op.prop }
                is Op.Insert -> nodes.getValue(op.id).parent = op.parent
                is Op.Move -> nodes.getValue(op.id).parent = op.parent
                is Op.Remove -> nodes.remove(op.id)
                is Op.Bind -> nodes.getValue(op.id).binding = op.binding.generation
                is Op.Place -> nodes.getValue(op.id).rect = op.rect
                is Op.ShiftChildren -> {
                    val kids = nodes.entries.filter { (_, e) -> (e.parent ?: 0L) == op.parent }.map { it.value }
                    for (i in op.start until minOf(op.start + op.count, kids.size)) {
                        val r = kids[i].rect
                        kids[i].rect = PxRect(r.x + op.dx, r.y + op.dy, r.width, r.height)
                    }
                }
            }
        }
    }

    /** The node whose first property is this text. */
    @Synchronized
    fun find(text: String): Long = nodes.entries.firstOrNull { (_, it) ->
        (it.props[1] as? dev.perigee.api.PropValue.Str)?.value == text
    }?.key ?: error("nothing shows `$text`")

    /** Counted from the surface's corner. */
    @Synchronized
    fun rect(id: Long): PxRect {
        val entry = nodes.getValue(id)
        val parent = entry.parent?.takeIf { it != 0L } ?: return entry.rect
        val outer = rect(parent)
        return entry.rect.copy(x = entry.rect.x + outer.x, y = entry.rect.y + outer.y)
    }

    @Synchronized
    fun parent(id: Long): Long = nodes.getValue(id).parent ?: 0

    @Synchronized
    fun binding(id: Long): Int = nodes.getValue(id).binding
}

/** The real measurer, with a record of its answers. It can be slow. */
class SpyText(private val port: TextPort) : TextPort {
    val requests = AtomicInteger()
    val answers = ConcurrentHashMap<TextRequest, TextMetrics>()
    @Volatile var delayMs = 0L

    override fun measure(request: TextRequest): TextMetrics {
        if (delayMs > 0) Thread.sleep(delayMs)
        return port.measure(request).also {
            answers[request] = it
            requests.incrementAndGet()
        }
    }
}
