package dev.example.chiphost

import dev.perigee.api.*
import dev.perigee.app.plugins
import dev.perigee.compose.PlatformRegistry
import java.io.File
import kotlin.test.*

/** Check the host's actual generated registry against the independently generated contracts. */
@Suppress("UNCHECKED_CAST")
class ContractsTest {
    private val registry = PlatformRegistry(plugins())
    private val root = generateSequence(File("").absoluteFile) { it.parentFile }
        .first { File(it, "tests/vectors").isDirectory }

    @Test fun compatibility() {
        val contracts = listOf("crates/perigee-builtins", "tests/external-plugin").flatMap { module ->
            val file = File(root, "$module/generated/fixtures/providers.json")
            (Json(file.readText()).value() as Map<String, List<Map<String, Any>>>).getValue("cases")
        }.associateBy { it["component"] }
        assertEquals(contracts.keys, registry.controls.map { it.component }.toSet())
        for (control in registry.controls) {
            val contract = contracts.getValue(control.component)
            fun matches(provider: Map<String, Any>) =
                provider["fingerprint"] == "%016x".format(control.fingerprint) &&
                    provider["behaviors"] == control.behaviors.sorted() &&
                    provider["variants"] == control.variants
            val accepted = contract["accepted"] as List<Map<String, Any>>
            assertTrue(accepted.any(::matches), control.id)
            for (bad in contract["refused"] as List<Map<String, Any>>) {
                assertFalse(matches(bad.getValue("provider") as Map<String, Any>), bad["why"].toString())
            }
        }
    }

    @Test fun rendererSessions() {
        val codecs = registry.select(registry.controls.map { ComponentChoice(it.component, it.id) })
            .associate { it.codec.name to it.codec }
        assertNotNull(codecs["@example/chip"])
        for (session in Json.vectors("sessions.json")) {
            val replay = Replay(codecs)
            for (step in session["steps"] as List<Map<String, Any>>) {
                val (kind, value) = step.entries.single()
                when (kind) {
                    "engine" -> replay.receive(Protocol.decode(bytes(value as String)))
                    "nodes" -> replay.verify(value as List<Map<String, Any?>>)
                    "lost", "tell" -> continue
                    else -> {
                        val expected = value as? List<String> ?: listOf(value as String)
                        assertEquals(expected, replay.respond(kind).map { hex(Protocol.encode(it)) }, kind)
                    }
                }
            }
        }
    }
}
