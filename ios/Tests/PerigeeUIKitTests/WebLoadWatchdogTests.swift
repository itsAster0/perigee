import Foundation
import XCTest
@testable import PerigeeUIKit

final class WebLoadWatchdogTests: XCTestCase {
    private var scheduled: [(delayMs: Int32, item: DispatchWorkItem)] = []
    private var stalls = 0

    private func makeWatchdog() -> PerigeeWebLoadWatchdog {
        let dog = PerigeeWebLoadWatchdog { [unowned self] in scheduled.append(($0, $1)) }
        dog.onStall = { [unowned self] in stalls += 1 }
        return dog
    }

    /// Runs every timer, as the main queue would. Cancelled ones do nothing.
    private func expireAll() {
        let items = scheduled
        scheduled = []
        for (_, item) in items { item.perform() }
    }

    func testAStalledLoadReportsOnce() {
        let dog = makeWatchdog()
        dog.start()
        XCTAssertEqual(scheduled.map(\.delayMs), [15_000])
        expireAll()
        XCTAssertEqual(stalls, 1)
        dog.advance(to: 50)
        XCTAssertTrue(scheduled.isEmpty)

        dog.start()
        expireAll()
        XCTAssertEqual(stalls, 2)
    }

    func testOnlyAdvancingProgressRestartsTheTimer() {
        let dog = makeWatchdog()
        dog.start()
        dog.advance(to: 10)
        dog.advance(to: 10)
        dog.advance(to: 5)
        XCTAssertEqual(scheduled.count, 2)
        XCTAssertTrue(scheduled[0].item.isCancelled)
        XCTAssertFalse(scheduled[1].item.isCancelled)
        dog.advance(to: 100)
        expireAll()
        XCTAssertEqual(stalls, 0)
    }

    func testStopZeroAndDeinitCancelTheTimer() {
        var dog: PerigeeWebLoadWatchdog? = makeWatchdog()
        dog?.start()
        dog?.stop()
        dog?.advance(to: 20)
        dog?.start()
        dog?.timeoutMs = 0
        dog?.start()
        XCTAssertEqual(scheduled.count, 2)
        dog?.timeoutMs = 3_000
        dog?.start()
        XCTAssertEqual(scheduled.last?.delayMs, 3_000)
        dog = nil
        expireAll()
        XCTAssertEqual(stalls, 0)
    }

    func testANewTimeoutAppliesToTheRunningLoad() {
        let dog = makeWatchdog()
        dog.start()
        dog.timeoutMs = 3_000
        XCTAssertEqual(scheduled.map(\.delayMs), [15_000, 3_000])
        expireAll()
        XCTAssertEqual(stalls, 1)
    }

    func testTheDefaultScheduleUsesTheMainQueue() {
        let dog = PerigeeWebLoadWatchdog()
        let stalled = expectation(description: "stalled")
        dog.onStall = { stalled.fulfill() }
        dog.timeoutMs = 10
        dog.start()
        wait(for: [stalled], timeout: 2)
    }
}
