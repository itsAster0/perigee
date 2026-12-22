import PerigeeBridge
import PerigeeCalendar

final class HostCalendar: PlatformCalendar, Sendable {
    let host = DeviceCalendar()
    func status() throws -> String { host.status() }
    func request() throws -> String { try host.request() }
    func sync(name: String, color: String?, timeZone: String, fromMs: Int64,
              events: [PlatformCalendarEvent]) throws -> PlatformCalendarChanges {
        let changes = try host.sync(name: name, color: color, timeZone: timeZone, fromMs: fromMs, events: events.map {
            CalendarEvent(key: $0.key, title: $0.title, startMs: $0.startMs, endMs: $0.endMs, allDay: $0.allDay,
                          location: $0.location, description: $0.description)
        })
        return PlatformCalendarChanges(inserted: changes.inserted, updated: changes.updated, deleted: changes.deleted,
                                       unchanged: changes.unchanged)
    }
    func remove() throws -> Bool { try host.remove() }
}
