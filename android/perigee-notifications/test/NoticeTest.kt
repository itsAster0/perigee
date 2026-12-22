package dev.perigee.notifications

import kotlin.test.*

class NoticeTest {
    private val plain = Notice("one", "news", "Title", "Body")

    @Test fun progressFollowsTheClock() {
        val timed = NoticeProgress(max = 200, fromMs = 1000, toMs = 3000)
        assertEquals(listOf(0, 0, 50, 100, 200, 200), listOf(0L, 1000, 1500, 2000, 3000, 9000).map(timed::valueAt))
        assertEquals(100, NoticeProgress(value = 130).valueAt(0))
        assertEquals(7, NoticeProgress(value = 7).valueAt(Long.MAX_VALUE))
        assertFalse(NoticeProgress(promoted = true).hasBar)
        assertTrue(NoticeProgress(indeterminate = true).hasBar)
    }

    @Test fun olderVersionsFallBackToPlainStyles() {
        val marked = plain.copy(bigText = "Long", progress = NoticeProgress(value = 1, max = 3, segments = listOf(1, 2)))
        assertEquals(NoticeStyle.Progress, marked.style(36))
        assertEquals(NoticeStyle.BigText, marked.style(35))
        assertEquals(NoticeStyle.Plain, plain.copy(progress = NoticeProgress(value = 1)).style(36))
        assertEquals(NoticeStyle.Progress, plain.copy(progress = NoticeProgress(value = 1, promoted = true)).style(36))
        val countdown = plain.copy(bigText = "Long", progress = NoticeProgress(promoted = true))
        assertEquals(NoticeStyle.BigText, countdown.style(36))
        assertEquals(NoticeStyle.Lines, countdown.copy(lines = listOf("a")).style(36))
        assertEquals(NoticeStyle.Plain, plain.style(36))
    }

    @Test fun semanticTonesResolveAndSelectProgressStyle() {
        val tonedBar = plain.copy(progress = NoticeProgress(value = 50, segmentTones = listOf("safe")))
        assertEquals(NoticeStyle.Progress, tonedBar.style(36))
        assertEquals(NoticeStyle.Plain, tonedBar.style(35))
        assertEquals(android.app.Notification.SEMANTIC_STYLE_INFO, semanticStyleCode("info"))
        assertEquals(android.app.Notification.SEMANTIC_STYLE_SAFE, semanticStyleCode("safe"))
        assertEquals(android.app.Notification.SEMANTIC_STYLE_CAUTION, semanticStyleCode("caution"))
        assertEquals(android.app.Notification.SEMANTIC_STYLE_DANGER, semanticStyleCode("danger"))
        assertNull(semanticStyleCode(""))
        assertNull(semanticStyleCode("none"))
        assertNull(semanticStyleCode(null))
    }
}
