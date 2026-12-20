package dev.perigee.view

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

/**
 * Replays the full shared Protocol v3 `tests/vectors/sessions.json` suite through the real
 * [ViewSurfaceReplay] / [ViewSurfaceRenderer] against [FakeViewEngine] (zero BoltFFI, zero Compose).
 */
class ViewVectorsTest {
    @Test
    fun sessions_replay() {
        for (session in Json.vectors("sessions.json")) {
            replay(session)
        }
    }

    @Suppress("UNCHECKED_CAST")
    private fun replay(session: Map<String, Any?>) {
        val engine = FakeViewEngine()
        val registry = vectorRegistry()
        val replay = ViewSurfaceReplay(engine, registry)
        val kindByControl = VECTOR_COMPONENT_CHOICES.withIndex().associate { (i, c) -> c.control!! to (i + 1) }

        for ((index, step) in (session["steps"] as List<Map<String, Any?>>).withIndex()) {
            val (kind, value) = step.entries.single()
            val where = "${session["name"]}, step $index: $kind"
            when (kind) {
                "attach" -> {
                    if (replay.revision > 0) {
                        replay.detach()
                        engine.sent.clear()
                        replay.attach(testSurroundings(width = 800, height = 400))
                    } else {
                        replay.attach(testSurroundings())
                    }
                }
                "engine" -> {
                    engine.listeners.last().second.onMessage(bytes(value as String))
                    replay.drain()
                }
                "environment" -> {
                    replay.offer(testSurroundings(theme = 1, palette = ViewPalette.Dark))
                }
                "press" -> replay.emit(3L, ButtonCodec.onPress())
                "tap" -> replay.emit(4L, EventPayload.of(1, 1 to 5.0, 2 to 5.0))
                "healthy" -> replay.confirmHealthy()
                "nodes" -> assertEquals(value, replay.asVectorNodes(kindByControl), where)
                "ack", "resync" -> Unit
                "lost", "tell" -> continue
                else -> error(where)
            }
            if (kind == "engine" || kind == "nodes") continue
            val expected = value as? List<String> ?: listOf(value as String)
            assertEquals(expected, engine.sent.map { hex(Protocol.encode(it)) }, where)
            engine.sent.clear()
        }
        assertEquals(emptyList<ToEngine>(), engine.sent)
        assertEquals(emptyList(), replay.problems)
    }

    private fun ViewSurfaceReplay.asVectorNodes(kindByControl: Map<String, Int>): List<Map<String, Any?>> =
        nodes().map { node ->
            val text = when (val props = node.props) {
                is TextProps -> props.text.plain
                is ButtonProps -> props.label
                else -> null
            }
            mapOf<String, Any?>(
                "id" to node.id.toDouble(),
                "kind" to kindByControl.getValue(node.controlId).toDouble(),
                "parent" to node.parent?.toDouble(),
                "props" to text?.let { mapOf("1" to mapOf("str" to it)) }.orEmpty(),
                "binding_gen" to node.binding.generation.toDouble(),
                "events" to node.binding.events.toDouble(),
                "rect" to listOf(node.rect.x, node.rect.y, node.rect.width, node.rect.height).map(Int::toDouble),
                "content" to node.content?.let { listOf(it.width.toDouble(), it.height.toDouble()) },
                "measure_rev" to node.measureRev?.toDouble(),
            )
        }
}
