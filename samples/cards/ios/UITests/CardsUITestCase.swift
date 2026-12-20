import XCTest

/// Launches the real Cards app with its Rust engine. Nothing here changes a simulator setting.
@MainActor
class CardsUITestCase: XCTestCase {
    let app = XCUIApplication()

    override func setUp() async throws {
        continueAfterFailure = false
    }

    func launch(design: String = "uikit", theme: String = "light", arguments: [String] = []) {
        // The app restores these per scene, so each launch states them.
        app.launchArguments = ["--design", design, "--theme", theme] + arguments
        app.launch()
    }

    func assertAppears(
        _ element: XCUIElement,
        _ message: String = "",
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        XCTAssertTrue(element.waitForExistence(timeout: 15), "\(element) is missing. \(message)", file: file, line: line)
    }

    /// Waits until the only text that starts with `prefix` reads `expected`, and reports what it reads otherwise.
    func assertText(
        _ prefix: String,
        reads expected: String,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        let text = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
        let reached = expectation(for: NSPredicate(format: "label == %@", expected), evaluatedWith: text)
        let result = XCTWaiter().wait(for: [reached], timeout: 10)
        XCTAssertEqual(result, .completed, "reads \(text.exists ? text.label : "nothing")", file: file, line: line)
    }
}
