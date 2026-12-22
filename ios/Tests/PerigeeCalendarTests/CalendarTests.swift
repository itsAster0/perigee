import XCTest
import PerigeeCalendar

final class CalendarTests: XCTestCase {
    private let calendar = DeviceCalendar()

    func testStatusReportsNoSupport() {
        XCTAssertEqual(calendar.status(), "unsupported")
    }

    func testEveryActionIsUnsupported() {
        let event = CalendarEvent(key: "maths", title: "Maths", startMs: 1, endMs: 2)
        let actions: [() throws -> Void] = [
            { _ = try self.calendar.request() },
            { _ = try self.calendar.sync(name: "Classes", color: nil, timeZone: "UTC", fromMs: 0, events: [event]) },
            { _ = try self.calendar.remove() },
        ]
        for action in actions {
            XCTAssertThrowsError(try action()) { XCTAssertEqual(($0 as? CalendarError)?.rawValue, "unsupported") }
        }
    }
}
