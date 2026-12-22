package dev.perigee.notifications

import kotlin.test.*

class TapTest {
    private val open = NoticeAction("open", "Open", "job", mapOf("id" to "7"))
    private val pause = NoticeAction("pause", "Pause")
    private val notice = Notice("one", "news", "Title", "Body", route = "inbox", params = mapOf("id" to "1"),
        actions = listOf(open, pause))
    private var tokens = 0
    private fun fresh() = "token${++tokens}"
    private fun row(notice: Notice) = Row(fresh(), notice, "Main", 1)

    @Test fun aTapOpensTheBodyOrItsButtonAndRetiresTheNotice() {
        val row = row(notice)
        assertNull(row.open("old", null, ::fresh))
        assertNull(row.open("", null, ::fresh))
        val body = assertNotNull(row.open(row.token, null, ::fresh))
        assertEquals("inbox" to mapOf("id" to "1"), body.route to body.params)
        assertNull(body.next)
        val button = assertNotNull(row.open(row.token, "open", ::fresh))
        assertEquals("job" to mapOf("id" to "7"), button.route to button.params)
        assertNull(row.open(row.token, "pause", ::fresh))
        assertNull(row.open(row.token, "gone", ::fresh))
        assertNull(row(notice.copy(route = "")).open("token2", null, ::fresh))
    }

    @Test fun aNoticeThatStaysTakesEachIntentOnce() {
        val row = row(notice.copy(autoCancel = false))
        val next = assertNotNull(row.open(row.token, null, ::fresh)?.next)
        // Android repeats the first intent when it recreates the activity.
        assertNull(next.open(row.token, null, ::fresh))
        assertNotNull(next.open(next.token, "open", ::fresh))
    }

    @Test fun onlyNewTargetsVoidATapThatIsOnItsWay() {
        val row = row(notice)
        assertEquals(row.token, tokenFor(row, notice.copy(body = "Later", subText = "x"), ::fresh))
        assertNotEquals(row.token, tokenFor(row, notice.copy(route = "other"), ::fresh))
        assertNotEquals(row.token, tokenFor(row, notice.copy(actions = listOf(pause)), ::fresh))
        assertNotEquals(row.token, tokenFor(null, notice, ::fresh))
    }
}
