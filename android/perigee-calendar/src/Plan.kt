package dev.perigee.calendar

/**
 * Times are Unix milliseconds, and `endMs` is excluded. An all-day event starts and ends at
 * midnight UTC.
 */
data class CalendarEvent(
    val key: String,
    val title: String,
    val startMs: Long,
    val endMs: Long,
    val allDay: Boolean = false,
    val location: String? = null,
    val description: String? = null,
)

/** What the calendar holds from `fromMs` on. Without a `color` it keeps the one it has. */
data class CalendarSchedule(
    val name: String,
    val color: String?,
    val timeZone: String,
    val fromMs: Long,
    val events: List<CalendarEvent>,
)

data class CalendarChanges(val inserted: Int, val updated: Int, val deleted: Int, val unchanged: Int)

/** An event with its own zone, as the device stores it. */
internal data class EventRow(val event: CalendarEvent, val timeZone: String)

/** Without a row, the event holds something that this app never writes. */
internal data class StoredEvent(val id: Long, val endMs: Long, val key: String?, val row: EventRow?)

internal sealed interface Change {
    data class Insert(val row: EventRow) : Change
    data class Update(val id: Long, val row: EventRow) : Change
    data class Delete(val id: Long) : Change
}

internal data class CalendarDiff(val changes: List<Change>, val unchanged: Int) {
    fun counts() = CalendarChanges(changes.count { it is Change.Insert }, changes.count { it is Change.Update },
        changes.count { it is Change.Delete }, unchanged)
}

/** An absent text and an empty one are the same. Android wants all-day events in UTC. */
internal fun CalendarEvent.row(timeZone: String) = EventRow(
    copy(location = location?.ifEmpty { null }, description = description?.ifEmpty { null }),
    if (allDay) "UTC" else timeZone,
)

/**
 * Stored events that ended before [fromMs] are history: they are neither matched nor changed. A
 * wanted event that ended before then is not added, but one that is still managed can move there.
 */
internal fun planCalendarDiff(existing: List<StoredEvent>, desired: List<EventRow>, fromMs: Long): CalendarDiff {
    val managed = existing.filter { it.endMs >= fromMs }
    val byKey = managed.groupBy { it.key }
    val kept = mutableSetOf<Long>()
    val changes = mutableListOf<Change>()
    var unchanged = 0
    for (row in desired) {
        // A key can appear twice after history came back into range. One event stays.
        val matches = byKey[row.event.key].orEmpty()
        val match = matches.firstOrNull { it.row == row } ?: matches.firstOrNull()
        if (match != null) kept += match.id
        when {
            match == null -> if (row.event.endMs >= fromMs) changes += Change.Insert(row)
            match.row == row -> unchanged++
            else -> changes += Change.Update(match.id, row)
        }
    }
    managed.filter { it.id !in kept }.mapTo(changes) { Change.Delete(it.id) }
    return CalendarDiff(changes, unchanged)
}

/** `#RRGGBB` or `#AARRGGBB` as an ARGB number. */
internal fun parseColor(text: String): Int {
    val hex = text.removePrefix("#")
    require(hex.length + 1 == text.length && (hex.length == 6 || hex.length == 8) && hex.all { it in HEX })
    return hex.padStart(8, 'f').toLong(16).toInt()
}

private const val HEX = "0123456789abcdefABCDEF"

/** Splits a list so that each part fits in one call to another process. */
internal fun <T> List<T>.batches(maxItems: Int, maxSize: Int, size: (T) -> Int): List<List<T>> {
    val batches = mutableListOf<MutableList<T>>()
    var used = 0
    for (item in this) {
        val next = size(item)
        if (batches.isEmpty() || batches.last().size == maxItems || used + next > maxSize) {
            batches += mutableListOf<T>()
            used = 0
        }
        batches.last() += item
        used += next
    }
    return batches
}
