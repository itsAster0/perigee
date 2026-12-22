package dev.perigee.notifications

import kotlin.test.*

class FramesTest {
    /** Survives a [Frames] instance, as the files and the system do. */
    private class Phone : FrameDevice {
        override var enabled = true
        var saved = emptyMap<String, FrameGroup>()
        var works = true
        var writes = 0
        var wakes = emptyMap<String, Long>()
        val screen = mutableMapOf<String, Row>()
        val log = mutableListOf<String>()
        val alarm get() = wakes.values.minOrNull()

        override fun load() = saved
        override fun save(groups: Map<String, FrameGroup>) = works.also {
            writes++
            if (it) saved = groups
        }
        override fun wakes() = wakes
        override fun arm(wakes: Map<String, Long>) { this.wakes = wakes }
        override fun onScreen() = screen.keys.toSet()
        override fun icon(name: String) = name.length
        override fun show(row: Row, nowMs: Long) {
            val quiet = row.key in screen && row.notice.onlyAlertOnce
            log += "$nowMs ${row.key} ${row.notice.title} ${row.notice.progress?.valueAt(nowMs)} ${if (quiet) "silent" else "loud"}"
            screen[row.key] = row
        }
        override fun hide(key: String) { screen -= key }
        override fun refresh(row: Row) { screen[row.key] = row }
    }

    private val phone = Phone()
    private var tokens = 0
    /** A new instance each time: nothing may depend on the process staying alive. */
    private val frames get() = Frames(phone) { "token${++tokens}" }

    private fun frame(id: String, from: Long, end: Long, title: String = id, change: Notice.() -> Notice = { this }) =
        NoticeFrame(from, end, Notice(id, "news", title, "", route = "day").change())

    private fun timed(id: String, from: Long, end: Long) =
        frame(id, from, end) { copy(progress = NoticeProgress(fromMs = from, toMs = end)) }

    private fun schedule(now: Long, vararg set: NoticeFrame, group: String = "day", every: Long = 0) =
        frames.schedule(group, FrameGroup(set.toList(), every, "Main", "icon"), now)

    /** Runs every alarm up to [end] and returns their times. */
    private fun run(end: Long): List<Long> = buildList {
        while (true) {
            val at = phone.alarm?.takeIf { it <= end } ?: break
            check(lastOrNull() != at) { "an alarm that changes nothing" }
            add(at)
            frames.wake(at)
        }
    }

    private fun drawn() = phone.log.toList().also { phone.log.clear() }

    @Test fun framesShowInTheirWindowOnly() {
        assertTrue(schedule(100, frame("over", 0, 100), frame("a", 50, 200), frame("b", 100, 150), frame("c", 300, 400)))
        assertEquals(setOf("day/a", "day/b"), phone.screen.keys)
        assertEquals(3, phone.saved.getValue("day").frames.size)
        assertEquals(listOf(150L, 200, 300), run(399))
        assertEquals(setOf("day/c"), phone.screen.keys)
        assertEquals(listOf("100 day/a a null loud", "100 day/b b null loud", "300 day/c c null loud"), drawn())
        assertEquals(listOf(400L), run(Long.MAX_VALUE))
        assertTrue(phone.screen.isEmpty() && phone.saved.isEmpty() && phone.wakes.isEmpty())
    }

    @Test fun theSameIdChangesInPlaceAndSilently() {
        schedule(0, frame("now", 0, 100, "one"), frame("now", 100, 200, "two"), frame("now", 150, 180, "three"))
        assertEquals(listOf(100L, 150, 180), run(190))
        schedule(190, frame("now", 100, 300, "moved"), frame("next", 300, 400))
        assertEquals(listOf("0 day/now one null loud", "100 day/now two null silent", "150 day/now three null silent",
            "180 day/now two null silent", "190 day/now moved null silent"), drawn())
        schedule(200, frame("next", 300, 400))
        assertTrue(phone.screen.isEmpty())
        assertEquals(300, phone.alarm)
    }

    @Test fun redrawsStopBetweenFramesAndAtAFullBar() {
        schedule(0, timed("a", 0, 1000), frame("plain", 5000, 9000), timed("b", 20_000, 20_500).copy(endMs = 30_000), every = 300)
        assertEquals(listOf(300L, 600, 900, 1000, 5000, 9000, 20_000, 20_300, 20_600, 30_000), run(40_000))
        assertEquals(listOf("0 day/a a 0 loud", "300 day/a a 30 silent", "600 day/a a 60 silent", "900 day/a a 90 silent",
            "5000 day/plain plain null loud", "20000 day/b b 0 loud", "20300 day/b b 60 silent", "20600 day/b b 100 silent"),
            drawn())
    }

    @Test fun aRedrawWritesNothing() {
        schedule(0, timed("a", 0, 1000), every = 300)
        assertEquals(1, phone.writes)
        run(900)
        assertEquals(1, phone.writes)
    }

    @Test fun aLateAlarmSkipsWhatItMissed() {
        schedule(0, frame("a", 10, 20), frame("b", 20, 30), frame("c", 30, 90))
        frames.wake(50)
        assertEquals(listOf("50 day/c c null loud"), drawn())
        // An early one changes nothing.
        frames.wake(60)
        assertEquals(90, phone.alarm)
        assertTrue(drawn().isEmpty())
    }

    @Test fun aDismissedFrameStaysAwayUntilTheNextOne() {
        schedule(0, timed("a", 0, 1000), timed("a", 1000, 2000), every = 300)
        phone.screen.clear()
        // One redraw finds it gone. After that only the next frame needs an alarm.
        assertEquals(listOf(300L, 1000), run(1000))
        assertEquals(listOf("0 day/a a 0 loud", "1000 day/a a 0 loud"), drawn())
    }

    @Test fun groupsNeverTouchEachOther() {
        phone.screen["x"] = Row("t", Notice("x", "news", "Post", ""), "Main", 1)
        schedule(0, timed("x", 0, 1000), group = "a", every = 300)
        schedule(100, timed("x", 0, 900), group = "b", every = 300)
        drawn()
        schedule(200, frame("y", 0, 50), group = "b")
        assertEquals(setOf("x", "a/x"), phone.screen.keys)
        assertEquals(300, phone.alarm)
        schedule(200, frame("y", 250, 5000), group = "b")
        assertTrue(drawn().isEmpty())
        assertEquals(listOf(250L), run(250))
        assertEquals(listOf("250 b/y y null loud"), drawn())
        assertTrue(frames.clear("a", 260))
        assertEquals(setOf("x", "b/y"), phone.screen.keys)
        assertEquals(mapOf("b" to 5000L), phone.wakes)
        assertTrue(frames.clear("b", 260) && frames.clear("never", 260))
        assertEquals(setOf("x"), phone.screen.keys)
        assertNull(phone.alarm)
    }

    @Test fun aRestartShowsCurrentFramesAndArmsAgain() {
        schedule(0, frame("a", 0, 100), frame("b", 40, 60), frame("c", 200, 300))
        drawn()
        // A reboot clears the screen and the alarm.
        phone.screen.clear()
        phone.wakes = emptyMap()
        frames.restart(70)
        assertEquals(listOf("70 day/a a null loud"), drawn())
        assertEquals(100, phone.alarm)
        assertEquals(2, phone.saved.getValue("day").frames.size)
    }

    @Test fun aNewClockMovesEveryGroup() {
        schedule(0, frame("a", 100, 200), group = "a")
        schedule(0, frame("b", 100, 400), group = "b")
        frames.recheck(150)
        assertEquals(setOf("a/a", "b/b"), phone.screen.keys)
        frames.recheck(50)
        assertTrue(phone.screen.isEmpty())
        assertEquals(100, phone.alarm)
        frames.recheck(250)
        assertEquals(setOf("b/b"), phone.screen.keys)
        assertEquals(setOf("b"), phone.saved.keys)
    }

    @Test fun withoutPermissionFramesWaitQuietly() {
        phone.enabled = false
        assertFalse(schedule(0, timed("a", 0, 1000), frame("b", 1000, 2000), every = 300))
        assertEquals(1000, phone.alarm)
        phone.enabled = true
        run(1000)
        assertEquals(listOf("1000 day/b b null loud"), drawn())
        phone.enabled = false
        schedule(1500, frame("b", 1000, 2000), frame("c", 1600, 3000))
        assertTrue(phone.screen.isEmpty() && drawn().isEmpty())
        // Turned on again, the current frame returns with the next alarm.
        phone.enabled = true
        run(2000)
        assertEquals(listOf("1600 day/b b null loud", "1600 day/c c null loud"), drawn())
    }

    @Test fun aFailedWriteKeepsTheOldSet() {
        schedule(0, frame("a", 0, 100))
        drawn()
        phone.works = false
        assertFalse(schedule(10, frame("b", 0, 200)))
        assertEquals(setOf("day/a"), phone.screen.keys)
        assertEquals(100, phone.alarm)
    }

    @Test fun groupsAreBounded() {
        repeat(MAX_GROUPS) { assertTrue(schedule(0, frame("a", 0, 100), group = "g$it")) }
        assertFalse(schedule(0, frame("a", 0, 100), group = "more"))
        assertTrue(schedule(0, frame("a", 0, 100), group = "g0"))
    }

    @Test fun aRedrawKeepsTheOriginalTimeout() {
        val short = timed("a", 0, 1000).let { it.copy(notice = it.notice.copy(timeoutMs = 700)) }
        schedule(100, short, every = 300)
        assertEquals(700, phone.screen.getValue("day/a").notice.timeoutMs)
        run(400)
        assertEquals(400, phone.screen.getValue("day/a").notice.timeoutMs)
        run(700)
        assertEquals(100, phone.screen.getValue("day/a").notice.timeoutMs)
    }

    @Test fun tapsAndRedrawsShareAToken() {
        val stays: Notice.() -> Notice = { copy(autoCancel = false, progress = NoticeProgress(fromMs = 0, toMs = 1000)) }
        schedule(0, frame("a", 0, 1000, change = stays), every = 300)
        val first = phone.screen.getValue("day/a").token
        run(300)
        assertEquals(first, phone.screen.getValue("day/a").token)
        assertEquals("day", assertNotNull(frames.open("day/a", first, null)).route)
        assertNull(frames.open("day/a", first, null))
        val second = phone.screen.getValue("day/a").token
        run(600)
        assertEquals(second, phone.screen.getValue("day/a").token)
        assertNull(frames.open("other/a", second, null))
        assertNull(frames.open("day/b", second, null))
    }

    @Test fun aTapRetiresAFrameUntilItIsScheduledAgain() {
        schedule(0, timed("a", 0, 1000), every = 300)
        val token = phone.screen.getValue("day/a").token
        assertNotNull(frames.open("day/a", token, null))
        assertTrue(phone.screen.isEmpty())
        assertNull(frames.open("day/a", token, null))
        run(900)
        assertTrue(phone.screen.isEmpty())
        schedule(950, timed("a", 0, 1000))
        assertNotNull(frames.open("day/a", phone.screen.getValue("day/a").token, null))
    }

    @Test fun twoHundredFramesRunInOrder() {
        schedule(0, *Array(200) { frame("class", it * 100L, it * 100L + 100, "Class $it") })
        assertEquals(List(200) { it * 100L + 100 }, run(20_000))
        assertEquals("19900 day/class Class 199 null silent", drawn().last())
        assertTrue(phone.saved.isEmpty())
    }
}
