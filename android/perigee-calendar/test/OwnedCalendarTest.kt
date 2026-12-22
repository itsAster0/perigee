package dev.perigee.calendar

import kotlin.test.*

class OwnedCalendarTest {
    private class Device : CalendarSystem {
        var calendar: StoredCalendar? = null
        val rows = sortedMapOf<Long, EventRow>()
        val writes = mutableListOf<String>()
        private var next = 1L

        override fun find() = calendar
        override fun create(look: CalendarLook): Long {
            check(calendar == null)
            writes += "create"
            return 7L.also { calendar = StoredCalendar(it, look) }
        }
        override fun describe(id: Long, look: CalendarLook) {
            writes += "describe"
            calendar = StoredCalendar(id, look)
        }
        override fun events(id: Long, fromMs: Long): List<StoredEvent> {
            assertEquals(calendar?.id, id)
            return rows.filterValues { it.event.endMs >= fromMs }.map { (id, row) -> StoredEvent(id, row.event.endMs, row.event.key, row) }
        }
        override fun apply(id: Long, changes: List<Change>) {
            assertEquals(calendar?.id, id)
            for (change in changes) when (change) {
                is Change.Insert -> { writes += "insert"; rows[next++] = change.row }
                is Change.Update -> { writes += "update"; rows[change.id] = change.row }
                is Change.Delete -> { writes += "delete"; rows.remove(change.id) }
            }
        }
        override fun remove() = (calendar != null).also { calendar = null; rows.clear() }
        fun written() = writes.toList().also { writes.clear() }
    }

    private val device = Device()
    private val maths = CalendarEvent("maths", "Maths", 100, 200)
    private val lab = CalendarEvent("lab", "Lab", 300, 400)
    private val classes = CalendarSchedule("Classes", "#1A73E8", "Asia/Kolkata", 0, listOf(maths, lab))

    @Test fun theFirstSyncCreatesTheCalendar() {
        assertEquals(CalendarChanges(2, 0, 0, 0), device.sync(classes))
        assertEquals(CalendarLook("Classes", 0xff1a73e8.toInt(), "Asia/Kolkata"), device.calendar?.look)
        assertEquals(listOf("create", "insert", "insert"), device.written())
        assertEquals(CalendarChanges(0, 0, 0, 2), device.sync(classes))
        assertEquals(emptyList(), device.written())
    }

    @Test fun theLookIsWrittenOnlyWhenItChanges() {
        device.sync(classes.copy(color = null))
        assertEquals(DEFAULT_COLOR, device.calendar?.look?.color)
        device.sync(classes)
        device.written()
        device.sync(classes.copy(color = null))
        assertEquals(emptyList(), device.written())
        assertEquals(CalendarChanges(0, 0, 0, 2), device.sync(classes.copy(name = "Semester 2", color = null)))
        assertEquals(listOf("describe"), device.written())
        assertEquals(CalendarLook("Semester 2", 0xff1a73e8.toInt(), "Asia/Kolkata"), device.calendar?.look)
        assertEquals(CalendarChanges(0, 2, 0, 0), device.sync(classes.copy(name = "Semester 2", timeZone = "Europe/Paris")))
        assertEquals("Europe/Paris", device.calendar?.look?.timeZone)
    }

    @Test fun aLaterStartKeepsHistory() {
        device.sync(classes)
        assertEquals(CalendarChanges(0, 0, 1, 0), device.sync(classes.copy(fromMs = 201, events = emptyList())))
        assertEquals(listOf("maths"), device.rows.values.map { it.event.key })
    }

    @Test fun aBrokenColorChangesNothing() {
        assertFailsWith<IllegalArgumentException> { device.sync(classes.copy(color = "blue")) }
        assertEquals(emptyList(), device.written())
    }
}
