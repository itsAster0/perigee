package dev.perigee.dnd

import kotlin.test.*

class ScheduleTest {
    private fun window(from: Long, to: Long, label: String = "") = DndWindow(from, to, label)

    @Test fun windowsThatOverlapNestOrTouchShareASpan() {
        assertEquals(listOf(Span(10, 40)), listOf(window(10, 30), window(20, 40)).spans())
        assertEquals(listOf(Span(10, 40)), listOf(window(10, 40), window(20, 30)).spans())
        assertEquals(listOf(Span(10, 40)), listOf(window(10, 20), window(20, 40)).spans())
        assertEquals(listOf(Span(10, 20), Span(21, 40)), listOf(window(10, 20), window(21, 40)).spans())
        // The long window outlives the one that started after it.
        assertEquals(listOf(Span(10, 90)), listOf(window(10, 80), window(20, 30), window(70, 90)).spans())
    }

    @Test fun orderAndEmptyWindowsDoNotMatter() {
        val mixed = listOf(window(50, 60), window(10, 20), window(35, 35), window(45, 30), window(15, 25), window(10, 20))
        assertEquals(listOf(Span(10, 25), Span(50, 60)), mixed.spans())
        assertEquals(emptyList(), emptyList<DndWindow>().spans())
    }

    @Test fun theNextChangeIsTheEndOfThisSpanOrTheStartOfTheNext() {
        val day = listOf(window(50, 60, "Lab"), window(10, 20, "Maths"), window(20, 30, "Physics"))
        assertEquals(Moment(false, null, 10), day.at(0))
        assertEquals(Moment(true, "Maths", 30), day.at(10))
        assertEquals(Moment(true, "Maths", 30), day.at(19))
        assertEquals(Moment(true, "Physics", 30), day.at(20))
        assertEquals(Moment(false, null, 50), day.at(30))
        assertEquals(Moment(true, "Lab", 60), day.at(59))
    }

    @Test fun anExpiredScheduleNeverWakesAgain() {
        val over = Moment(false, null, null)
        assertEquals(over, listOf(window(10, 20), window(30, 40)).at(40))
        assertEquals(over, emptyList<DndWindow>().at(0))
    }

    @Test fun theLabelIsThatOfTheWindowThatStartedLast() {
        val nested = listOf(window(10, 100, "Exam"), window(30, 40, "Break"))
        assertEquals(listOf("Exam", "Break", "Exam"), listOf(20L, 30, 40).map { nested.at(it).label })
        assertEquals("First", listOf(window(10, 20, "First"), window(10, 30, "Second")).at(10).label)
    }

    @Test fun aScheduleSurvivesJson() {
        val hard = "\"Ünï\" \\ / \n\r\t\u0001\u2028 🔕 }],{"
        val schedules = listOf(
            DndSchedule("Classes", "", emptyList()),
            DndSchedule(hard, hard, listOf(window(1, 253402300799999, hard), window(5, 6), window(0, 3, "b"))),
        )
        for (schedule in schedules) assertEquals(schedule, decodeSchedule(schedule.encode()))
        assertEquals(
            """{"name":"A\"\u000a","trigger_description":"b","windows":[{"from_ms":1,"to_ms":2,"label":"c"}]}""",
            DndSchedule("A\"\n", "b", listOf(window(1, 2, "c"))).encode(),
        )
    }

    @Test fun savedTextFromAnotherWriterDecodesOrIsDropped() {
        assertEquals(
            DndSchedule("é/", "b", listOf(window(1, 2, "c"))),
            decodeSchedule("""
                { "windows" : [ { "label":"c", "extra":[true, null, -1], "to_ms":2 , "from_ms":1 } ],
                  "trigger_description":"b", "name":"\u00e9\/" }
            """),
        )
        val whole = DndSchedule("A", "b", listOf(window(1, 2, "c"))).encode()
        for (end in 0 until whole.length) assertNull(decodeSchedule(whole.take(end)), "cut at $end")
        for (bad in listOf("null", "[]", "{}", "$whole,", """{"name":1,"trigger_description":"","windows":[]}""",
            """{"name":"","trigger_description":"","windows":[1]}""", """{"name":"\x"}""", """{"name":"\u00g0"}""")) {
            assertNull(decodeSchedule(bad), bad)
        }
    }
}
