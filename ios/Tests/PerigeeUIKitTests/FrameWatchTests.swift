#if canImport(UIKit)
import XCTest
@testable import PerigeeUIKit

final class FrameWatchTests: XCTestCase {
    func testALateRefreshCountsTheOnesItHeldUp() {
        var batch = FrameBatch()
        XCTAssertNil(batch.add(took: 0.0101, refresh: 0.01))
        XCTAssertNil(batch.add(took: 0.0399, refresh: 0.01))
        XCTAssertNil(batch.add(took: 0, refresh: 0.01))
        XCTAssertNil(batch.add(took: 1, refresh: 0))
        let frames = batch.take()
        XCTAssertEqual(frames?.durations.count, 2)
        XCTAssertEqual(frames?.missed, 3)
        XCTAssertNil(batch.take())
    }

    func testAFullBatchComesBack() {
        var batch = FrameBatch()
        for _ in 1..<FrameBatch.size { XCTAssertNil(batch.add(took: 0.01, refresh: 0.01)) }
        XCTAssertEqual(batch.add(took: 0.01, refresh: 0.01)?.durations.count, FrameBatch.size)
        XCTAssertNil(batch.take())
    }
}
#endif
