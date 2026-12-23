package dev.perigee.notifications

import kotlin.test.Test
import kotlin.test.assertEquals

class OpeningsTest {
    @Test fun theLatestTapWaitsUntilItIsTaken() {
        fun tap(id: String) = Opening(id, false, null, "inbox", emptyMap(), 0)
        val openings = Openings()
        openings.add(tap("a"))
        openings.add(tap("b"))
        val heard = mutableListOf<String>()
        // A listener whose stream is closed takes nothing.
        openings.watch { false }
        openings.watch { heard.add(it.id) }
        openings.add(tap("c"))
        openings.watch { heard.add("again " + it.id) }
        assertEquals(listOf("b", "c"), heard)
    }
}
