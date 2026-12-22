package dev.perigee.boltffi

import dev.perigee.boltffi.generated.PlatformCalendar
import dev.perigee.boltffi.generated.PlatformCalendarChanges
import dev.perigee.boltffi.generated.PlatformCalendarEvent
import dev.perigee.calendar.AndroidCalendar
import dev.perigee.calendar.CalendarEvent
import dev.perigee.calendar.CalendarSchedule

class HostCalendar(private val host: AndroidCalendar) : PlatformCalendar {
    override fun status() = host.status()
    override fun request() = host.request()
    override fun sync(name: String, color: String?, timeZone: String, fromMs: Long, events: List<PlatformCalendarEvent>) =
        host.sync(CalendarSchedule(name, color, timeZone, fromMs, events.map {
            CalendarEvent(it.key, it.title, it.startMs, it.endMs, it.allDay, it.location, it.description)
        })).run { PlatformCalendarChanges(inserted, updated, deleted, unchanged) }
    override fun remove() = host.remove()
}
