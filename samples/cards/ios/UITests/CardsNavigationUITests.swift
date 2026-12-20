import XCTest

/// Drags real touches through a stack and a sheet that the Rust engine mounted from `Navigation/app.luau`.
@MainActor
final class CardsNavigationUITests: CardsUITestCase {
    private func launchFixture(arguments: [String] = []) throws {
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "navigation", withExtension: "bundle"))
        app.launchEnvironment["PERIGEE_UITEST_BUNDLE"] = try Data(contentsOf: url).base64EncodedString()
        launch(arguments: arguments)
        assertAppears(app.buttons["Open detail"])
        assertStack(begin: 0, commit: 0, cancel: 0, blocked: 0)
    }

    private func assertStack(
        begin: Int, commit: Int, cancel: Int, blocked: Int,
        file: StaticString = #filePath, line: UInt = #line
    ) {
        assertText(
            "Stack:",
            reads: "Stack: begin \(begin), commit \(commit), cancel \(cancel), blocked \(blocked)",
            file: file, line: line
        )
    }

    private func assertSheet(
        dismissed: Int, blocked: Int,
        file: StaticString = #filePath, line: UInt = #line
    ) {
        assertText("Sheet:", reads: "Sheet: dismissed \(dismissed), blocked \(blocked)", file: file, line: line)
    }

    private func openDetail() {
        app.buttons["Open detail"].tap()
        assertAppears(app.staticTexts["Detail content"])
        XCTAssertFalse(app.staticTexts["Home content"].exists, "the covered screen must leave the accessibility tree")
    }

    /// Drags from a screen edge. The finger rests before it lifts, so distance alone decides the outcome.
    private func edgeSwipe(fromRight: Bool = false, to fraction: CGFloat) {
        let window = app.windows.firstMatch
        let start = window.coordinate(withNormalizedOffset: CGVector(dx: fromRight ? 1 : 0, dy: 0.6))
            .withOffset(CGVector(dx: fromRight ? -1 : 1, dy: 0))
        let end = window.coordinate(withNormalizedOffset: CGVector(dx: fromRight ? 1 - fraction : fraction, dy: 0.6))
        start.press(forDuration: 0.05, thenDragTo: end, withVelocity: .default, thenHoldForDuration: 0.3)
    }

    private func dragSheet(by points: CGFloat) {
        let top = app.staticTexts["Sheet content"].coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0))
        top.press(
            forDuration: 0.05,
            thenDragTo: top.withOffset(CGVector(dx: 0, dy: points)),
            withVelocity: .default,
            thenHoldForDuration: 0.3
        )
    }

    private func openSheet() {
        app.buttons["Open sheet"].tap()
        assertAppears(app.staticTexts["Sheet content"])
        XCTAssertFalse(app.buttons["Open sheet"].exists, "a modal sheet must isolate the screen behind it")
    }

    private func assertSheetCloses(file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(
            app.staticTexts["Sheet content"].waitForNonExistence(timeout: 10), "the sheet stayed open",
            file: file, line: line
        )
        assertAppears(app.buttons["Open sheet"], file: file, line: line)
    }

    func testEdgeSwipeCancelsCommitsAndReportsEachPhaseOnce() throws {
        try launchFixture()
        openDetail()

        edgeSwipe(to: 0.2)
        assertStack(begin: 1, commit: 0, cancel: 1, blocked: 0)
        XCTAssertTrue(app.staticTexts["Detail content"].exists)
        XCTAssertFalse(app.staticTexts["Home content"].exists)

        edgeSwipe(to: 0.8)
        assertStack(begin: 2, commit: 1, cancel: 1, blocked: 0)
        assertAppears(app.staticTexts["Home content"])
        XCTAssertFalse(app.staticTexts["Detail content"].exists)

        // The root has nothing behind it.
        edgeSwipe(to: 0.8)
        assertStack(begin: 2, commit: 1, cancel: 1, blocked: 0)
        XCTAssertTrue(app.buttons["Open detail"].isHittable)
    }

    func testBlockedEdgeSwipeKeepsTheScreenUntilItUnlocks() throws {
        try launchFixture()
        openDetail()
        app.buttons["Lock screen"].tap()
        assertAppears(app.buttons["Unlock screen"])

        edgeSwipe(to: 0.8)
        assertStack(begin: 0, commit: 0, cancel: 0, blocked: 1)
        XCTAssertTrue(app.staticTexts["Detail content"].isHittable)

        app.buttons["Unlock screen"].tap()
        assertAppears(app.buttons["Lock screen"])
        edgeSwipe(to: 0.8)
        assertStack(begin: 1, commit: 1, cancel: 0, blocked: 1)
        assertAppears(app.staticTexts["Home content"])
    }

    func testBackButtonNamesItsDestinationAndPops() throws {
        try launchFixture()
        openDetail()
        let back = app.buttons["Back to Home"]
        assertAppears(back)
        XCTAssertTrue(back.isHittable)
        back.tap()
        assertStack(begin: 1, commit: 1, cancel: 0, blocked: 0)
        assertAppears(app.staticTexts["Home content"])
    }

    func testRightToLeftSwipesBackFromTheRightEdge() throws {
        try launchFixture(arguments: ["-AppleTextDirection", "YES", "-NSForceRightToLeftWritingDirection", "YES"])
        openDetail()
        edgeSwipe(to: 0.8)
        assertStack(begin: 0, commit: 0, cancel: 0, blocked: 0)
        edgeSwipe(fromRight: true, to: 0.8)
        assertStack(begin: 1, commit: 1, cancel: 0, blocked: 0)
        assertAppears(app.staticTexts["Home content"])
    }

    func testSheetSwipeCancelsDismissesAndReopens() throws {
        try launchFixture()
        openSheet()

        dragSheet(by: 40)
        assertSheet(dismissed: 0, blocked: 0)
        XCTAssertTrue(app.staticTexts["Sheet content"].isHittable)

        dragSheet(by: 600)
        assertSheetCloses()
        assertSheet(dismissed: 1, blocked: 0)

        openSheet()
        dragSheet(by: 600)
        assertSheetCloses()
        assertSheet(dismissed: 2, blocked: 0)
    }

    func testLockedSheetReportsOneBlockedSwipeAndStaysOpen() throws {
        try launchFixture()
        openSheet()
        app.buttons["Lock sheet"].tap()
        assertAppears(app.buttons["Unlock sheet"])

        dragSheet(by: 600)
        assertSheet(dismissed: 0, blocked: 1)
        XCTAssertTrue(app.buttons["Unlock sheet"].isHittable)

        app.buttons["Unlock sheet"].tap()
        assertAppears(app.buttons["Lock sheet"])
        dragSheet(by: 600)
        assertSheetCloses()
        assertSheet(dismissed: 1, blocked: 1)
    }

    func testClosingASheetFromLuaIsNotAUserDismissal() throws {
        try launchFixture()
        openSheet()
        app.buttons["Close sheet"].tap()
        assertSheetCloses()
        assertSheet(dismissed: 0, blocked: 0)
        openSheet()
        dragSheet(by: 600)
        assertSheetCloses()
        assertSheet(dismissed: 1, blocked: 0)
    }
}
