package dev.perigee.notifications

import kotlin.test.*

class TapTest {
    @Test fun replacementAndDuplicateTaps() {
        val ledger = mutableMapOf("one" to "current")
        fun take(token: String) = consume("one", token, ledger::get) { ledger.remove(it) }
        assertFalse(take("old"))
        assertTrue(take("current"))
        assertFalse(take("current"))
    }
}
