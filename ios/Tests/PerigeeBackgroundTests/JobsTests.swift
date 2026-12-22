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
}
