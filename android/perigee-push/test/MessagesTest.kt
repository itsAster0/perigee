package dev.perigee.push

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

private class Memory : MessageStore {
    var rows = emptyList<PushMessage>()
    var broken = false
    override fun read() = rows
    override fun write(messages: List<PushMessage>) {
        check(!broken)
        rows = messages
    }
}

class MessagesTest {
    private fun message(id: String) = PushMessage(id, "Tïtle", null, mapOf("topic" to "x", "n" to "\"1\""), 5)

    @Test fun messagesGoToAVisibleListenerOrElseToAJob() {
        val log = MessageLog(Memory())
        assertFalse(log.add(message("a"), visible = true))
        val heard = mutableListOf<Int>()
        log.watch { heard.add(it) }
        assertTrue(log.add(message("b"), visible = true))
        assertFalse(log.add(message("c"), visible = false))
        assertEquals(listOf(1, 2), heard)
        assertEquals(listOf(message("a"), message("b"), message("c")), log.drain())
        assertEquals(emptyList(), log.drain())
        // The process has a listener, but no stream is open any more.
        log.watch { false }
        assertFalse(log.add(message("d"), visible = true))
    }

    @Test fun aFullStoreKeepsTheNewest() {
        val log = MessageLog(Memory())
        repeat(MAX_MESSAGES + 3) { log.add(message("$it"), visible = false) }
        val rows = log.drain()
        assertEquals(MAX_MESSAGES, rows.size)
        assertEquals("3", rows.first().id)
    }

    @Test fun aFailedDrainHandsOutNothing() {
        val store = Memory()
        val log = MessageLog(store)
        log.add(message("a"), visible = false)
        store.broken = true
        assertFailsWith<IllegalStateException> { log.drain() }
        store.broken = false
        assertEquals(1, log.drain().size)
    }

    @Test fun aTokenIsReportedOnceAndWhenItChanges() {
        val tokens = TokenLog()
        tokens.update("a")
        val heard = mutableListOf<String>()
        tokens.watch { heard.add(it) }
        tokens.update("a")
        tokens.update("b")
        assertEquals(listOf("a", "b"), heard)
    }

    @Test fun theIntentOfFirebaseNamesTheMessage() {
        val extras = mapOf(
            "google.message_id" to "0:1", "from" to "123", "google.ttl" to "5", "gcm.n.analytics_data" to "x",
            "collapse_key" to "app", "route" to "inbox", "id" to "4",
        )
        val opening = opening(extras, 9)!!
        assertEquals("0:1", opening.id)
        assertTrue(opening.push)
        assertEquals("inbox", opening.route)
        assertEquals(mapOf("id" to "4"), opening.params)
        assertNull(opening(extras - "google.message_id", 9))
        assertNull(opening(extras + ("route" to "a\nb"), 9)!!.route)
        assertNull(opening(extras + ("big" to "x".repeat(9000)), 9))
    }
}
