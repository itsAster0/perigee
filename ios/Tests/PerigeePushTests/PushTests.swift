import PerigeeNotifications
import XCTest
@testable import PerigeePush

private final class Box<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [T] = []
    func add(_ item: T) { lock.withLock { items.append(item) } }
    var all: [T] { lock.withLock { items } }
}

final class PushTests: XCTestCase {
    private var folder: URL!
    private let suite = "dev.perigee.push.tests"

    override func setUp() {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        UserDefaults(suiteName: suite)!.removePersistentDomain(forName: suite)
    }

    override func tearDown() { try? FileManager.default.removeItem(at: folder) }

    private func push(register: @escaping @Sendable () -> Void = {},
                      wake: @escaping RemotePush.Wake = { $0(true) }) -> RemotePush {
        RemotePush(register: register, folder: folder, store: UserDefaults(suiteName: suite)!, wake: wake)
    }

    /// Off the main thread, as the bridge calls it.
    private func token(_ push: RemotePush, timeout: TimeInterval = 5) -> Result<String?, any Error> {
        let answer = Box<Result<String?, any Error>>()
        let done = expectation(description: "token")
        DispatchQueue.global().async {
            answer.add(Result { try push.token(timeout: timeout) })
            done.fulfill()
        }
        wait(for: [done], timeout: 10)
        return answer.all[0]
    }

    func testATokenArrivesAndChanges() throws {
        let asked = Box<Void>()
        let push = push(register: { asked.add(()) })
        let heard = Box<String>()
        let first = expectation(description: "first")
        push.watchToken {
            heard.add($0)
            if $0 == "01ab" { first.fulfill() }
        }
        while asked.all.isEmpty { usleep(1000) }
        push.registered(Data([0x01, 0xAB]))
        wait(for: [first], timeout: 5)
        push.registered(Data([0x01, 0xAB]))
        push.failed(NSError(domain: NSURLErrorDomain, code: -1))
        XCTAssertEqual(try token(push).get(), "01ab")
        push.registered(Data([0xFF]))
        XCTAssertEqual(heard.all, ["01ab", "ff"])
        XCTAssertEqual(try token(push).get(), "ff")
        XCTAssertThrowsError(try push.token())
    }

    func testAMissingEntitlementIsOffAndOtherErrorsFail() throws {
        func registering(_ domain: String, _ code: Int) -> RemotePush {
            let holder = Box<RemotePush>()
            let push = push(register: {
                DispatchQueue.global().async { holder.all[0].failed(NSError(domain: domain, code: code)) }
            })
            holder.add(push)
            return push
        }
        XCTAssertNil(try token(registering(NSCocoaErrorDomain, 3000)).get())
        XCTAssertThrowsError(try token(registering(NSURLErrorDomain, -1009)).get())
        XCTAssertThrowsError(try token(push(), timeout: 0.05).get())
    }

    private func receive(_ push: RemotePush, _ info: [AnyHashable: Any], visible: Bool) -> Bool {
        let answer = Box<Bool>()
        let done = expectation(description: "received")
        push.received(info, visible: visible) {
            answer.add($0)
            done.fulfill()
        }
        wait(for: [done], timeout: 5)
        return answer.all[0]
    }

    func testMessagesGoToAVisibleListenerOrElseToAJob() throws {
        let jobs = Box<Void>()
        let first = push(wake: { done in
            jobs.add(())
            done(false)
        })
        let alert: [AnyHashable: Any] = [
            "aps": ["alert": ["title": "Hi", "body": "There"], "content-available": 1],
            "topic": "x", "count": 3, "tags": ["a", "b"],
        ]
        XCTAssertFalse(receive(first, alert, visible: true))
        XCTAssertEqual(jobs.all.count, 1)

        // Another process.
        let push = push(wake: { done in
            jobs.add(())
            done(true)
        })
        let heard = Box<Int>()
        let waiting = expectation(description: "waiting")
        push.watchMessages {
            heard.add($0)
            if $0 == 1 { waiting.fulfill() }
            return true
        }
        wait(for: [waiting], timeout: 5)
        XCTAssertTrue(receive(push, ["aps": ["alert": "Plain"]], visible: true))
        XCTAssertEqual(jobs.all.count, 1)
        XCTAssertTrue(receive(push, [:], visible: false))
        XCTAssertEqual(jobs.all.count, 2)
        XCTAssertEqual(heard.all, [1, 2])

        let messages = try push.drainMessages()
        XCTAssertEqual(messages.map(\.title), ["Hi", nil, nil])
        XCTAssertEqual(messages.map(\.body), ["There", "Plain", nil])
        XCTAssertEqual(messages[0].data, ["topic": "x", "count": "3", "tags": "[\"a\",\"b\"]"])
        XCTAssertEqual(try push.drainMessages(), [])
    }

    func testAFullStoreKeepsTheNewest() throws {
        let log = MessageLog(folder.appendingPathComponent("messages.json"))
        for at in 0..<(MessageLog.limit + 3) {
            _ = try log.add(PushMessage(id: "\(at)", title: nil, body: nil, data: [:], atMs: 0), visible: false)
        }
        let all = try log.drain()
        XCTAssertEqual(all.count, MessageLog.limit)
        XCTAssertEqual(all.first?.id, "3")
    }

    func testATapCountsOnceAndNamesTheMessage() {
        let push = push()
        let sent = Date(timeIntervalSince1970: 5)
        let info: [AnyHashable: Any] = ["aps": ["alert": "x"], "route": "inbox", "id": 4]
        let opening = push.opening(id: "a", sentAt: sent, info: info)
        XCTAssertEqual(opening?.route, "inbox")
        XCTAssertEqual(opening?.params, ["id": "4"])
        XCTAssertEqual(opening?.push, true)
        XCTAssertNil(push.opening(id: "a", sentAt: sent, info: info))
        // A collapse ID is the request ID of each message that it replaces.
        XCTAssertNotNil(push.opening(id: "a", sentAt: sent + 1, info: info))
        XCTAssertNil(push.opening(id: "b", sentAt: sent, info: ["route": "a\nb"])?.route)
    }
}
