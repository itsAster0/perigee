package dev.perigee.compose

import dev.perigee.api.Json
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.builtins.FoundationButtonPlugin
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** The engine refuses controls that claim less than a component needs. */
class ProvidersTest {
    @Suppress("UNCHECKED_CAST")
    @Test
    fun controls_claim_what_the_schema_asks() {
        var root = File("").absoluteFile
        while (!File(root, "crates").exists()) root = root.parentFile!!
        val file = File(root, "crates/perigee-builtins/generated/fixtures/providers.json")
        val cases = (Json(file.readText()).value() as Map<String, List<Map<String, Any?>>>).getValue("cases")
        val expected = cases.associate {
            it["component"] as String to (it["accepted"] as List<Map<String, Any?>>).first()
        }
        val controls = PlatformRegistry(listOf(BuiltinsPlatformPlugin(), FoundationButtonPlugin())).controls
        for (control in controls) {
            val needed = expected.getValue(control.component)
            assertEquals(needed["fingerprint"], "%016x".format(control.fingerprint), control.id)
            assertEquals(needed["behaviors"], control.behaviors.sorted(), control.id)
            assertTrue(control.variants.containsAll(needed["variants"] as List<String>), control.id)
        }
        assertEquals(expected.keys, controls.map { it.component }.toSet())
    }
}
