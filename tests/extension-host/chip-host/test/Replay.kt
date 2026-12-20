package dev.example.chiphost

import dev.perigee.api.*
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.TextProps
import kotlin.test.assertEquals

/** Independent receiver of the shared sessions, using only public wire types and host codecs. */
internal class Replay(private val codecs: Map<String, ComponentCodec<*>>) {
    private val nodes = mutableMapOf<Long, NodeRecord>()
    private val children = mutableMapOf<Long?, MutableList<Long>>()
    private var revision = 0L
    private var reply: ToEngine? = null
    private var target = Target(1, 1, 0)
    private var sequence = 0L
    private var environment = 0L

    private fun surroundings(theme: Int): ToEngine {
        val controls = listOf("filled", "outlined", "plain", "tonal").associate {
            "button.$it" to ControlMetrics(minWidth = 58f, minHeight = 40f)
        }
        val rotated = target.attachment > 1
        val env = Environment(
            if (rotated) 800 else 400, if (rotated) 400 else 800, Edges(0, 0, 0, 0),
            1f, 1f, "en", false, Contrast.Standard, false, false, false, 0, theme, Metrics(1, controls),
        )
        return ToEngine.Surroundings(target, ++environment, env)
    }

    fun respond(kind: String): List<ToEngine> = when (kind) {
        "attach" -> {
            target = target.copy(attachment = target.attachment + 1)
            sequence = 0
            revision = 0
            nodes.clear()
            children.clear()
            listOf(ToEngine.Control(target, ControlKind.Attach, 0), surroundings(0))
        }
        "environment" -> listOf(surroundings(1))
        "healthy" -> listOf(ToEngine.Control(target, ControlKind.ConfirmHealthy, revision))
        "ack", "resync" -> listOf(checkNotNull(reply).also { reply = null })
        "press", "tap" -> {
            val node = nodes.getValue(if (kind == "press") 3L else 4L)
            val payload = if (kind == "press") dev.perigee.builtins.generated.ButtonCodec.onPress()
                else EventPayload.of(1, 1 to 5.0, 2 to 5.0)
            check(node.binding.has(payload.event))
            listOf(ToEngine.Event(target, node.id, node.binding.generation, revision,
                payload.event, ++sequence, payload.fields))
        }
        else -> error("unknown fixture step $kind")
    }

    fun receive(message: ToRenderer) {
        assertEquals(target, message.target)
        check(reply == null)
        when (message) {
            is ToRenderer.Snapshot -> {
                nodes.clear()
                children.clear()
                for (record in message.nodes) {
                    nodes[record.id] = record
                    children.getOrPut(record.parent) { mutableListOf() }.add(record.id)
                }
            }
            is ToRenderer.Batch -> {
                if (message.base != revision) {
                    reply = ToEngine.Control(message.target, ControlKind.Resync, message.revision)
                    return
                }
                message.ops.forEach(::apply)
            }
        }
        revision = message.revision
        reply = ToEngine.Ack(message.target, revision)
    }

    private fun remove(id: Long) {
        val record = checkNotNull(nodes.remove(id))
        children[record.parent]?.remove(id)
        children.remove(id)?.forEach(::remove)
    }

    private fun apply(op: Op) {
        val id = op.id
        if (op is Op.Remove) return remove(id)
        if (op is Op.Create) {
            nodes[id] = NodeRecord(id, op.kind, null, emptyMap(), Binding.None, PxRect.Zero, null)
            return
        }
        val old = nodes.getValue(id)
        fun place(parent: Long, index: Int): NodeRecord {
            children[old.parent]?.remove(id)
            val owner = parent.takeUnless { it == 0L }
            children.getOrPut(owner) { mutableListOf() }.add(index, id)
            return old.copy(parent = owner)
        }
        nodes[id] = when (op) {
            is Op.Set -> old.copy(props = old.props + op.props)
            is Op.Reset -> old.copy(props = old.props - op.prop)
            is Op.Bind -> old.copy(binding = op.binding)
            is Op.Place -> old.copy(rect = op.rect, content = op.content)
            is Op.Move -> place(op.parent, op.index)
            is Op.Insert -> place(op.parent, op.index)
            else -> error("unexpected operation $op")
        }
    }

    @Suppress("UNCHECKED_CAST")
    private fun label(node: NodeRecord): String? {
        // The recording uses a test pad as component 5. It has no label.
        if (node.kind == 5) return null
        val name = listOf("button", "scroll", "text", "view")[node.kind - 1]
        val codec = codecs.getValue("@perigee/$name") as ComponentCodec<Any>
        var props = codec.initial
        for ((key, value) in node.props) if (key < SharedProps.FIRST) props = codec.set(props, key, value)
        return when (props) {
            is ButtonProps -> props.label
            is TextProps -> props.text.plain
            else -> null
        }
    }

    fun verify(expected: List<Map<String, Any?>>) {
        val ordered = mutableListOf<Long>()
        fun visit(parent: Long?) {
            for (id in children[parent].orEmpty()) {
                ordered.add(id)
                visit(id)
            }
        }
        visit(null)
        assertEquals(nodes.size, ordered.size)
        assertEquals(expected.map { it["id"] }, ordered.map(Long::toDouble))
        for ((id, row) in ordered.zip(expected)) {
            val node = nodes.getValue(id)
            assertEquals(row["kind"], node.kind.toDouble())
            assertEquals(row["parent"], node.parent?.toDouble())
            assertEquals(row["binding_gen"], node.binding.generation.toDouble())
            assertEquals(row["events"], node.binding.events.toDouble())
            assertEquals(row["rect"], with(node.rect) { listOf(x, y, width, height).map(Int::toDouble) })
            assertEquals(row["content"], node.content?.let { listOf(it.width.toDouble(), it.height.toDouble()) })
            assertEquals(row["props"], label(node)?.let { mapOf("1" to mapOf("str" to it)) }.orEmpty())
        }
    }
}
