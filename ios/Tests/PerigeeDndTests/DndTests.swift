import XCTest
import PerigeeDnd

final class DndTests: XCTestCase {
    private let dnd = Dnd()

    func testStatusReportsNoSupport() {
        XCTAssertEqual(dnd.status().supported, false)
        XCTAssertEqual(dnd.status().granted, false)
    }

    func testEveryActionIsUnsupported() {
        let window = DndWindow(fromMs: 1, toMs: 2, label: "Maths")
        let actions: [() throws -> Bool] = [
            dnd.openAccessSettings,
            { try self.dnd.setRule(name: "Classes", triggerDescription: "In class", windows: [window]) },
            dnd.removeRule,
        ]
        for action in actions {
            XCTAssertThrowsError(try action()) { XCTAssertEqual(($0 as? DndError)?.rawValue, "unsupported") }
        }
    }
}
