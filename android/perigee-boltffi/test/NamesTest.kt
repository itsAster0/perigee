package dev.perigee.boltffi

import dev.perigee.api.ErrorCode
import dev.perigee.api.MountEventKind
import dev.perigee.boltffi.generated.PerigeeErrorCode
import dev.perigee.boltffi.generated.PerigeeEventKind
import kotlin.test.Test
import kotlin.test.assertEquals

/** The rest of the adapter needs the native library, so a device checks it. */
class NamesTest {
    private fun plain(value: Enum<*>) = value.name.replace("_", "").lowercase()

    @Test
    fun generated_names_match_the_api() {
        assertEquals(PerigeeErrorCode.entries.map(::plain), PerigeeErrorCode.entries.map { plain(it.api()) })
        assertEquals(PerigeeErrorCode.entries.size, ErrorCode.entries.size)
        assertEquals(PerigeeEventKind.entries.map(::plain), PerigeeEventKind.entries.map { plain(it.api()) })
        assertEquals(PerigeeEventKind.entries.size, MountEventKind.entries.size)
    }
}
