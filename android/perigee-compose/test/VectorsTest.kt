package dev.perigee.compose

import dev.perigee.api.EventPayload
import dev.perigee.api.Json
import dev.perigee.api.Protocol
import dev.perigee.api.ToEngine
import dev.perigee.api.bytes
import dev.perigee.api.hex
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.TextProps
import kotlin.test.Test
import kotlin.test.assertEquals

/** Replays the engine's recorded conversations. Each reply has to match byte for byte. */
class VectorsTest {
    @Test
    fun sessions_replay() {
        for (session in Json.vectors("sessions.json")) replay(session)
    }

    @Suppress("UNCHECKED_CAST")
    private fun replay(session: Map<String, Any?>) {
        val engine = FakeEngine()
        val rig = Rig(engine)
        for ((index, step) in (session["steps"] as List<Map<String, Any?>>).withIndex()) {
            val (kind, value) = step.entries.single()
            val where = "${session["name"]}, step $index: $kind"
            when (kind) {
                "attach" -> {
                    if (rig.store.revision > 0) {
                        // The engine also copes without this goodbye, so the recording has none.
                        rig.renderer.stop()
                        engine.sent.clear()
                        rig.start(surroundings(800, 400))
                    } else {
                        rig.start()
                    }
                }
                "engine" -> { rig.deliver(bytes(value as String)); rig.main() }
                "environment" -> {
                    val night = palette.copy(dark = true)
                    rig.renderer.offer(surroundings(theme = 1, palette = night))
                }
                "press" -> rig.node(3).look.emitter.emit(ButtonCodec.onPress())
                "tap" -> rig.node(4).look.emitter.emit(EventPayload.of(1, 1 to 5.0, 2 to 5.0))
                "healthy" -> {
                    rig.renderer.drawn(rig.store.revision)
                    rig.renderer.confirmHealthy()
                }
                "nodes" -> assertEquals(value, rig.nodes(), where)
                "ack", "resync" -> {}
                "lost", "tell" -> continue
                else -> error(where)
            }
            if (kind == "engine" || kind == "nodes") continue
            val expected = value as? List<String> ?: listOf(value as String)
            assertEquals(expected, engine.sent.map { hex(Protocol.encode(it)) }, where)
            engine.sent.clear()
        }
        assertEquals(emptyList<ToEngine>(), engine.sent)
        assertEquals(emptyList(), rig.problems)
    }

    private fun Rig.nodes(): List<Map<String, Any?>> {
        val all = ArrayList<Map<String, Any?>>()
        fun visit(node: Node, parent: Node?) {
            val rect = node.place.rect
            val text = when (val props = node.look.props) {
                is TextProps -> props.text.plain
                is ButtonProps -> props.label
                else -> null
            }
            all += mapOf<String, Any?>(
                "id" to node.id.toDouble(), "kind" to components().indexOfFirst { it.id == node.binding.id } + 1.0,
                "parent" to parent?.id?.toDouble(),
                "props" to text?.let { mapOf("1" to mapOf("str" to it)) }.orEmpty(),
                "binding_gen" to node.handlers.generation.toDouble(), "events" to node.handlers.events.toDouble(),
                "rect" to listOf(rect.x, rect.y, rect.width, rect.height).map(Int::toDouble),
                "content" to node.place.content?.let { listOf(it.width.toDouble(), it.height.toDouble()) },
                "measure_rev" to node.place.measureRev?.toDouble(),
            )
            node.look.children.forEach { visit(it, node) }
        }
        store.roots.forEach { visit(it, null) }
        return all
    }
}
