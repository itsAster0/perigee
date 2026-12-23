import XCTest
@testable import PerigeeBackground

final class JobsTests: XCTestCase {
    func testStopReplaceAndColdStart() throws {
        let suite = UUID().uuidString
        let store = UserDefaults(suiteName: suite)!
        defer { store.removePersistentDomain(forName: suite) }
        func open() -> BackgroundJobs {
            BackgroundJobs(slots: ["refresh": "org.example.refresh"], store: store,
                submit: { _, _, _ in true }, cancel: { _ in }, execute: { _, _, _ in Outcome("success") })
        }
        let first = open()
        let job = Job(id: "refresh", handler: "run", input: "one", network: true, intervalMs: 900000, delayMs: 0)
        XCTAssertTrue(first.schedule(job, hash: String(repeating: "1", count: 64)))
        let cold = open()
        let run = try XCTUnwrap(cold.begin("refresh"))
        XCTAssertNil(cold.begin("refresh"))
        run.stop()
        XCTAssertNil(cold.begin("refresh"))
        XCTAssertFalse(cold.finish(run, Outcome("success")))
        XCTAssertEqual(cold.records().first?.error, "cancelled")
        let second = try XCTUnwrap(cold.begin("refresh"))
        XCTAssertTrue(cold.cancel("refresh"))
        XCTAssertTrue(second.stopped)
        XCTAssertFalse(cold.finish(second, Outcome("retry")))
        XCTAssertTrue(cold.records().isEmpty)
    }

    func testAWakeDuringARunFollowsIt() {
        final class Log: @unchecked Sendable {
            private let lock = NSLock()
            private var lines: [String] = []
            func add(_ line: String) { lock.withLock { lines.append(line) } }
            var all: [String] { lock.withLock { lines } }
        }
        let log = Log()
        let store = UserDefaults(suiteName: "dev.perigee.wake.tests")!
        let (began, gate) = (DispatchSemaphore(value: 0), DispatchSemaphore(value: 0))
        let jobs = BackgroundJobs(slots: [:], store: store, submit: { _, _, _ in false }, cancel: { _ in },
            execute: { job, _, _ in
                log.add("run \(job.input)")
                began.signal()
                gate.wait()
                return Outcome(job.input == "one" ? "success" : "failure")
            })
        let done = expectation(description: "done")
        done.expectedFulfillmentCount = 3
        func wake(_ input: String) {
            let job = Job(id: "push", handler: "push", input: input, network: false, intervalMs: 0, delayMs: 0)
            jobs.wake(job, hash: "") {
                log.add("\(input) \($0)")
                done.fulfill()
            }
        }
        wake("one")
        began.wait()
        wake("two")
        wake("three")
        gate.signal()
        began.wait()
        gate.signal()
        wait(for: [done], timeout: 5)
        // Both later messages share one run, and each caller hears of the run that covers it.
        XCTAssertEqual(log.all.filter { $0.hasPrefix("run") }, ["run one", "run three"])
        XCTAssertEqual(Set(log.all.filter { !$0.hasPrefix("run") }), ["one true", "two false", "three false"])
        XCTAssertTrue(jobs.records().isEmpty)
    }

    func testAWakeAnswersInTimeEvenBehindAnotherJob() {
        let store = UserDefaults(suiteName: "dev.perigee.wake.tests")!
        let gate = DispatchSemaphore(value: 0)
        let jobs = BackgroundJobs(slots: [:], store: store, submit: { _, _, _ in false }, cancel: { _ in },
            execute: { job, _, _ in
                if job.id == "slow" { gate.wait() } else { XCTFail("ran too late") }
                return Outcome("success")
            })
        jobs.wakeLimit = 0.05
        let done = expectation(description: "done")
        done.expectedFulfillmentCount = 2
        for id in ["slow", "push"] {
            jobs.wake(Job(id: id, handler: id, input: "", network: false, intervalMs: 0, delayMs: 0), hash: "") {
                XCTAssertFalse($0)
                done.fulfill()
            }
        }
        wait(for: [done], timeout: 5)
        gate.signal()
        let after = expectation(description: "after")
        jobs.wakeLimit = 5
        jobs.wake(Job(id: "slow", handler: "", input: "", network: false, intervalMs: 0, delayMs: 0), hash: "") {
            XCTAssertTrue($0)
            after.fulfill()
        }
        gate.signal()
        wait(for: [after], timeout: 5)
    }
}
