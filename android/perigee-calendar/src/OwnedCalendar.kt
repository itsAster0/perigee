package dev.perigee.calendar

internal data class CalendarLook(val name: String, val color: Int, val timeZone: String)
internal data class StoredCalendar(val id: Long, val look: CalendarLook)

/** Every call is about the one calendar of this app. */
internal interface CalendarSystem {
    fun find(): StoredCalendar?
    fun create(look: CalendarLook): Long
    fun describe(id: Long, look: CalendarLook)
    fun events(id: Long, fromMs: Long): List<StoredEvent>
    fun apply(id: Long, changes: List<Change>)
    /** False if there was none. */
    fun remove(): Boolean
}

/** Holds no state, so a sync that stopped halfway is finished by the next one. */
internal fun CalendarSystem.sync(schedule: CalendarSchedule): CalendarChanges {
    val rows = schedule.events.map { it.row(schedule.timeZone) }
    val before = find()
    val color = schedule.color?.let(::parseColor) ?: before?.look?.color ?: DEFAULT_COLOR
    val look = CalendarLook(schedule.name, color, schedule.timeZone)
    val id = before?.id ?: create(look)
    if (before != null && before.look != look) describe(id, look)
    val diff = planCalendarDiff(events(id, schedule.fromMs), rows, schedule.fromMs)
    if (diff.changes.isNotEmpty()) apply(id, diff.changes)
    return diff.counts()
}

internal const val DEFAULT_COLOR = 0xff3f51b5.toInt()
