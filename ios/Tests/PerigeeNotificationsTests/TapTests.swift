import XCTest
@testable import PerigeeNotifications

final class TapTests: XCTestCase {
    func testReplaceCancelAndRelaunch() {
        let suite = UUID().uuidString
        let store = UserDefaults(suiteName: suite)!
        defer { store.removePersistentDomain(forName: suite) }
        let first = TapLedger(store)
        XCTAssertTrue(first.set("news", token: "old"))
        XCTAssertTrue(first.set("news", token: "new"))
        let cold = TapLedger(store)
        XCTAssertFalse(cold.take("news", token: "old"))
        XCTAssertTrue(cold.take("news", token: "new"))
        XCTAssertFalse(first.take("news", token: "new"))
        for i in 0..<48 { XCTAssertTrue(first.set(String(i), token: "x")) }
        XCTAssertFalse(first.set("overflow", token: "x"))
        XCTAssertTrue(first.set("1", token: nil))
        XCTAssertFalse(cold.take("1", token: "x"))
    }
}
