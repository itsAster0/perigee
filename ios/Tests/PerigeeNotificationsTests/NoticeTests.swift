import UserNotifications
import XCTest
@testable import PerigeeNotifications

final class NoticeTests: XCTestCase {
    private var suite = ""
    private var store: UserDefaults!

    override func setUp() {
        suite = UUID().uuidString
        store = UserDefaults(suiteName: suite)
    }

    override func tearDown() { store.removePersistentDomain(forName: suite) }

    private var notice: Notice {
        var notice = Notice(id: "sync", title: "Syncing", body: "3 of 9")
        notice.route = "sync"
        notice.params = ["job": "7"]
        notice.actions = [
            NoticeAction(id: "pause", title: "Pause", params: ["job": "7"]),
            NoticeAction(id: "open", title: "Open", route: "job", params: ["id": "7"]),
        ]
        return notice
    }

    private func event(_ at: Int64) -> ActionEvent {
        ActionEvent(id: "sync", action: "pause", params: ["at": String(at)], atMs: at)
    }

    func testContentAndCategory() {
        var rich = notice
        rich.bigText = "Three of nine files"
        rich.lines = ["a.txt", "b.txt"]
        rich.subText = "Work"
        let content = rich.content(token: "t", quiet: false)
        XCTAssertEqual(content.body, "Three of nine files\na.txt\nb.txt")
        XCTAssertEqual(content.subtitle, "Work")
        XCTAssertNotNil(content.sound)
        XCTAssertNil(rich.content(token: "t", quiet: true).sound)
        XCTAssertEqual(content.categoryIdentifier, rich.category.identifier)
        XCTAssertEqual(rich.category.actions.map(\.options), [[], [.foreground]])
        // The system stores this as a property list.
        XCTAssertTrue(PropertyListSerialization.propertyList(content.userInfo, isValidFor: .binary))
        XCTAssertEqual(Notice(id: "a", title: "A", body: "").content(token: "t", quiet: false).categoryIdentifier, "")
    }

    func testTapsOpenOnceAndEventsStayInTheBackground() {
        let taps = Taps(ledger: TapLedger(store), events: EventLog(store), openings: Openings())
        var opened: [String] = []
        func press(_ action: String, _ token: String) -> Bool {
            let info = notice.content(token: token, quiet: false).userInfo
            return taps.handle(action: action, id: "sync", info: info) { route, params in
                opened.append(route + params.keys.joined())
            }
        }
        let body = UNNotificationDefaultActionIdentifier
        taps.ledger.set("sync", token: "one")
        XCTAssertFalse(press(body, "old"))
        XCTAssertTrue(press(body, "one"))
        XCTAssertFalse(press(body, "one"))
        taps.ledger.set("sync", token: "two")
        XCTAssertTrue(press(prefix + "open", "two"))
        XCTAssertFalse(press(prefix + "gone", "two"))
        XCTAssertEqual(opened, ["syncjob", "jobid"])
        // Only the latest tap waits for the app.
        final class Heard: @unchecked Sendable { var openings: [Opening] = [] }
        let heard = Heard()
        taps.openings.watch { _ in false }
        taps.openings.watch {
            heard.openings.append($0)
            return true
        }
        taps.openings.watch { _ in XCTFail("taken twice"); return true }
        XCTAssertEqual(heard.openings.map(\.action), ["open"])
        XCTAssertEqual(heard.openings.first?.id, "sync")
        XCTAssertEqual(heard.openings.first?.route, "job")

        taps.ledger.set("sync", token: "three")
        XCTAssertTrue(press(prefix + "pause", "three"))
        XCTAssertFalse(press(prefix + "pause", "three"))
        XCTAssertEqual(opened.count, 2)
        let events = taps.events.drain()
        XCTAssertEqual(events.map(\.action), ["pause"])
        XCTAssertEqual(events.first?.params, ["job": "7"])
    }

    func testPressesOutliveTheProcessAndDrainOnce() {
        EventLog(store).press(event(1), token: "a")
        let restarted = EventLog(store)
        XCTAssertFalse(restarted.press(event(1), token: "a"))
        XCTAssertTrue(restarted.press(event(2), token: "b"))
        XCTAssertEqual(restarted.drain(), [event(1), event(2)])
        XCTAssertEqual(EventLog(store).drain(), [])
        for at in 0..<Int64(EventLog.limit + 3) { restarted.press(event(at), token: "t\(at)") }
        let kept = restarted.drain()
        XCTAssertEqual(kept.count, EventLog.limit)
        XCTAssertEqual(kept.first, event(3))
    }

    func testAListenerHearsWaitingAndNewPresses() {
        final class Heard: @unchecked Sendable { var counts: [Int] = [] }
        let heard = Heard()
        let log = EventLog(store)
        log.press(event(1), token: "a")
        log.watch { heard.counts.append($0) }
        log.press(event(2), token: "b")
        XCTAssertEqual(log.drain().count, 2)
        log.press(event(3), token: "c")
        XCTAssertEqual(heard.counts, [1, 2, 1])
    }
}
