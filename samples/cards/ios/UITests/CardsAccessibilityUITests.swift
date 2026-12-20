import XCTest

/// Reads the shipped Cards pack through the accessibility tree. This is the tree VoiceOver uses,
/// but these tests don't run VoiceOver: speech, focus order and rotor use need a person.
@MainActor
final class CardsAccessibilityUITests: CardsUITestCase {
    private let minimumTarget: CGFloat = 44

    private func cardButton(containing title: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label CONTAINS %@", title)).firstMatch
    }

    private func launchCards(design: String = "uikit", theme: String = "light") {
        launch(design: design, theme: theme)
        assertAppears(cardButton(containing: "Morning shuttle 1"))
        // The launch arguments apply after the first frame.
        assertAppears(app.buttons[design == "retro" ? "Switch to UIKit design" : "Switch to Retro design"])
        assertAppears(app.buttons[theme == "dark" ? "Switch to light theme" : "Switch to dark theme"])
    }

    private func assertTarget(_ element: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        assertAppears(element, file: file, line: line)
        XCTAssertTrue(element.isHittable, "\(element.label) can't be reached", file: file, line: line)
        // Frames come back as floats, so allow for rounding.
        XCTAssertGreaterThanOrEqual(element.frame.width, minimumTarget - 0.01, element.label, file: file, line: line)
        XCTAssertGreaterThanOrEqual(element.frame.height, minimumTarget - 0.01, element.label, file: file, line: line)
    }

    private func audit(design: String, theme: String) throws {
        launchCards(design: design, theme: theme)
        continueAfterFailure = true
        try app.performAccessibilityAudit()
    }

    func testButtonsHaveNamesTargetsAndWorkingActions() {
        launchCards()
        assertTarget(app.buttons["Add"])
        assertTarget(app.buttons["Clear"])
        app.buttons["Add"].tap()
        app.buttons["Add"].tap()
        assertText("Count:", reads: "Count: 2")
    }

    func testPickingACardUpdatesTheHeadingAndClearRestoresIt() {
        launchCards()
        XCTAssertTrue(app.staticTexts["Cards"].exists)
        cardButton(containing: "Morning shuttle 1").tap()
        assertAppears(app.staticTexts["Card 1"])
        app.buttons["Clear"].tap()
        assertAppears(app.staticTexts["Cards"])
    }

    func testPressableCardIsExposedAsANamedButton() {
        launchCards()
        let card = cardButton(containing: "Morning shuttle 1")
        assertTarget(card)
        card.tap()
        assertAppears(app.staticTexts["Card 1"])
    }

    func testScrollingReachesLaterCards() {
        launchCards()
        let later = app.buttons.matching(NSPredicate(format: "label MATCHES %@", ".* 20(,.*)?")).firstMatch
        for _ in 0..<12 where !later.isHittable { app.scrollViews.firstMatch.swipeUp() }
        XCTAssertTrue(later.isHittable)
        later.tap()
        assertAppears(app.staticTexts["Card 20"])
    }

    func testDesignAndThemeSwitchesKeepNamesTargetsAndState() {
        launchCards()
        app.buttons["Add"].tap()
        assertText("Count:", reads: "Count: 1")

        app.buttons["Switch to Retro design"].tap()
        assertAppears(app.buttons["Switch to UIKit design"])
        assertTarget(app.buttons["Add"])
        assertTarget(app.buttons["Clear"])
        assertText("Count:", reads: "Count: 1")

        app.buttons["Switch to dark theme"].tap()
        assertAppears(app.buttons["Switch to light theme"])
        app.buttons["Add"].tap()
        assertText("Count:", reads: "Count: 2")
    }

    func testAuditUIKitLight() throws { try audit(design: "uikit", theme: "light") }
    func testAuditUIKitDark() throws { try audit(design: "uikit", theme: "dark") }
    func testAuditRetroLight() throws { try audit(design: "retro", theme: "light") }
    func testAuditRetroDark() throws { try audit(design: "retro", theme: "dark") }
}
