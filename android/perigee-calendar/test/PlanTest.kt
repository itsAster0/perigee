package dev.perigee.calendar

import kotlin.test.*

private const val DAY = 86_400_000L
private const val ZONE = "Asia/Kolkata"

class PlanTest {
    private fun event(key: String, startMs: Long, endMs: Long) = CalendarEvent(key, "Maths", startMs, endMs)
    private fun CalendarEvent.stored(id: Long, zone: String = ZONE) = StoredEvent(id, endMs, key, row(zone))
    private fun plan(existing: List<StoredEvent>, vararg desired: CalendarEvent, fromMs: Long = 0) =
        planCalendarDiff(existing, desired.map { it.row(ZONE) }, fromMs)

    @Test fun unknownKeysAreInserted() {
        val (a, b) = event("a", 1, 2) to event("b", 3, 4)
        assertEquals(CalendarDiff(listOf(Change.Insert(b.row(ZONE))), 1), plan(listOf(a.stored(1)), a, b))
    }

    @Test fun equalEventsCauseNoWrites() {
        val a = event("a", 1, 2).copy(location = "Room 4", description = "Bring a pen")
        val b = event("b", 0, DAY).copy(allDay = true)
        val diff = plan(listOf(a.stored(1), b.stored(2)), b.copy(location = "", description = ""), a)
        assertEquals(CalendarDiff(emptyList(), 2), diff)
    }

    @Test fun anyFieldUpdatesOnlyItsRow() {
        val a = event("a", DAY, 2 * DAY)
        val other = event("b", 1, 2)
        val edits = listOf(
            a.copy(title = "Physics"), a.copy(startMs = DAY + 1), a.copy(endMs = 2 * DAY + 1), a.copy(allDay = true),
            a.copy(location = "Room 4"), a.copy(description = "Bring a pen"),
        )
        for (edit in edits) {
            val diff = plan(listOf(a.stored(1), other.stored(2)), edit, other)
            assertEquals(CalendarDiff(listOf(Change.Update(1, edit.row(ZONE))), 1), diff)
        }
        val cleared = plan(listOf(a.copy(location = "Room 4").stored(1)), a)
        assertEquals(listOf<Change>(Change.Update(1, a.row(ZONE))), cleared.changes)
    }

    @Test fun aNewZoneUpdatesTimedEventsOnly() {
        val timed = event("a", 1, 2)
        val allDay = event("b", 0, DAY).copy(allDay = true)
        assertEquals(EventRow(allDay, "UTC"), allDay.row(ZONE))
        val diff = plan(listOf(timed.stored(1, "Europe/Paris"), allDay.stored(2, "Europe/Paris")), timed, allDay)
        assertEquals(CalendarDiff(listOf(Change.Update(1, timed.row(ZONE))), 1), diff)
    }

    @Test fun missingKeysAreDeletedFromTheStartOn() {
        val existing = listOf(event("old", 1, 99).stored(1), event("edge", 1, 100).stored(2), event("new", 200, 300).stored(3))
        assertEquals(CalendarDiff(listOf(Change.Delete(2), Change.Delete(3)), 0), plan(existing, fromMs = 100))
    }

    @Test fun historyIsNeitherMatchedNorChanged() {
        val existing = listOf(event("a", 1, 99).stored(1))
        assertEquals(CalendarDiff(emptyList(), 0), plan(existing, event("a", 2, 99), event("b", 1, 99), fromMs = 100))
        // The same key can return later as a new event.
        val again = event("a", 200, 300)
        assertEquals(listOf<Change>(Change.Insert(again.row(ZONE))), plan(existing, again, fromMs = 100).changes)
        val edge = event("c", 1, 100)
        assertEquals(listOf<Change>(Change.Insert(edge.row(ZONE))), plan(existing, edge, fromMs = 100).changes)
    }

    @Test fun aManagedEventCanMoveIntoThePast() {
        val moved = event("a", 1, 50)
        val diff = plan(listOf(event("a", 200, 300).stored(1)), moved, fromMs = 100)
        assertEquals(CalendarDiff(listOf(Change.Update(1, moved.row(ZONE))), 0), diff)
    }

    @Test fun aRepeatedKeyLeavesOneEvent() {
        val a = event("a", 200, 300)
        val existing = listOf(event("a", 1, 99).stored(1), a.stored(2))
        assertEquals(CalendarDiff(listOf(Change.Delete(1)), 1), plan(existing, a))
    }

    @Test fun unknownRowsAreReplaced() {
        val a = event("a", 200, 300)
        val diff = plan(listOf(StoredEvent(1, 300, null, null)), a)
        assertEquals(listOf(Change.Insert(a.row(ZONE)), Change.Delete(1)), diff.changes)
        assertEquals(CalendarChanges(1, 0, 1, 0), diff.counts())
    }

    @Test fun colorsAreOpaqueUnlessTheySayOtherwise() {
        assertEquals(0xff1a73e8.toInt(), parseColor("#1A73e8"))
        assertEquals(0x801a73e8.toInt(), parseColor("#801A73E8"))
        assertEquals(0xff000000.toInt(), parseColor("#000000"))
        for (text in listOf("", "#", "1A73E8", "#FFF", "#1A73EG", "#1A73E8F", "#+1A73E", "blue")) {
            assertFailsWith<IllegalArgumentException>(text) { parseColor(text) }
        }
    }

    @Test fun batchesAreBoundedByCountAndSize() {
        fun split(vararg sizes: Int) = sizes.toList().batches(3, 10) { it }
        assertEquals(emptyList(), split())
        assertEquals(listOf(listOf(1, 1, 1), listOf(1)), split(1, 1, 1, 1))
        assertEquals(listOf(listOf(6, 4), listOf(1), listOf(99), listOf(1)), split(6, 4, 1, 99, 1))
    }
}
