public struct CalendarEvent: Sendable, Equatable {
    public let key, title: String
    public let startMs, endMs: Int64
    public let allDay: Bool
    public let location, description: String?

    public init(key: String, title: String, startMs: Int64, endMs: Int64, allDay: Bool = false,
                location: String? = nil, description: String? = nil) {
        self.key = key
        self.title = title
        self.startMs = startMs
        self.endMs = endMs
        self.allDay = allDay
        self.location = location
        self.description = description
    }
}

public struct CalendarChanges: Sendable, Equatable {
    public let inserted, updated, deleted, unchanged: Int32
}

public enum CalendarError: String, Error { case unsupported }

/// iOS has no calendar that only its app can edit, so only `status` answers.
public struct DeviceCalendar: Sendable {
    public init() {}
    public func status() -> String { "unsupported" }
    public func request() throws -> String { throw CalendarError.unsupported }
    public func sync(name: String, color: String?, timeZone: String, fromMs: Int64,
                     events: [CalendarEvent]) throws -> CalendarChanges {
        throw CalendarError.unsupported
    }
    public func remove() throws -> Bool { throw CalendarError.unsupported }
}
