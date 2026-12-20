#if canImport(UIKit)
import Foundation
import PerigeeAPI
import PerigeeTrackerBoltFFI
import PerigeeUIKit
import UIKit
import XCTest

final class TrackerBoltFFIIntegrationTests: XCTestCase {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeTrackerBoltFFITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // BoltFFI
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
    }

    private func loadTrackerBundle() throws -> Data {
        let url = Self.repoRoot.appendingPathComponent("samples/tracker/tracker-android/assets/tracker.bundle")
        return try Data(contentsOf: url)
    }

    private func makeSurroundings(
        textPort: TextKit2Port,
        controls: [String: ControlMetrics],
        dark: Bool = false,
        themeRevision: Int32 = 1,
        generation: Int32 = 1
    ) -> UIKitSurroundings {
        let scale: CGFloat = 3.0
        let widthPt: CGFloat = 393
        let heightPt: CGFloat = 852
        let env = Environment(
            width: Int32(widthPt * scale),
            height: Int32(heightPt * scale),
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: Float(scale),
            fontScale: 1.0,
            locale: "en-US",
            rtl: false,
            contrast: .standard,
            reducedMotion: false,
            reducedTransparency: false,
            differentiateWithoutColor: false,
            fontRevision: 1,
            themeRevision: themeRevision,
            metrics: Metrics(generation: generation, controls: controls)
        )
        return UIKitSurroundings(
            environment: env,
            palette: dark ? .defaultDark : .defaultLight,
            textPort: textPort
        )
    }

    @discardableResult
    private func waitUntil(
        timeout: TimeInterval = 10.0,
        _ condition: () -> Bool
    ) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if condition() { return true }
            RunLoop.main.run(until: Date().addingTimeInterval(0.01))
        }
        return condition()
    }

    private func allViews(in root: UIView) -> [UIView] {
        var result: [UIView] = [root]
        for sub in root.subviews {
            result.append(contentsOf: allViews(in: sub))
        }
        return result
    }

    private func allTextStrings(in root: UIView) -> [String] {
        allViews(in: root).compactMap { view -> String? in
            guard let textView = view as? PerigeeTextView else { return nil }
            return textView.accessibilityLabel
        }
    }

    func testTrackerLiveRustUIKitMountGrantsRevocationAndRetroDesignSwitch() throws {
        let bundle = try loadTrackerBundle()

        let textPort = TextKit2Port(
            traitCollection: UITraitCollection(preferredContentSizeCategory: .large),
            cacheCapacity: 512
        )
        textPort.update(traitCollection: UITraitCollection(preferredContentSizeCategory: .large), generation: 1)

        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
            design: BuiltinsUIKitPlugin.design
        )

        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: true,
            text: textPort,
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }

        let hash = try engine.loadBundle()
        XCTAssertFalse(hash.isEmpty)

        let rootView = UIView(frame: CGRect(x: 0, y: 0, width: 393, height: 852))
        let initialInput: PerigeeData = .object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(0),
        ])
        let host = try SurfaceHost(
            engine: engine,
            textPort: textPort,
            registry: registry,
            surface: 1,
            input: initialInput,
            rootView: rootView
        )
        defer { host.dispose() }

        let controls = UIKitPlatformRegistry.controlMetrics(for: host.activeComponents)
        host.offer(makeSurroundings(textPort: textPort, controls: controls))

        // Wait for initial mount, then apply grants as the host controller does.
        XCTAssertTrue(
            waitUntil { host.mount != nil && (host.renderer?.store.revision ?? 0) > 0 },
            "Tracker initial frame did not render (problem: \(String(describing: host.problem)))"
        )
        XCTAssertNil(host.problem)

        // Grant tracker.read + tracker.write and bump grant_rev so Tracker opens its repo session.
        engine.setSurfaceGrants(surface: 1, grants: ["tracker.read", "tracker.write"])
        try host.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(1),
        ]))

        XCTAssertTrue(
            waitUntil {
                let texts = self.allTextStrings(in: rootView)
                return texts.contains("Course Attendance")
                    && texts.contains("Below 75% only")
                    && texts.contains { $0.contains("below 75%") }
            },
            "Tracker did not load courses after granting tracker.read/write; texts=\(allTextStrings(in: rootView))"
        )

        // Verify native UIKit navigation & controls mounted cleanly.
        let views = allViews(in: rootView)
        let tabsView = try XCTUnwrap(views.compactMap { $0 as? PerigeeTabsView }.first)
        XCTAssertEqual(tabsView.tabBar.items?.map { $0.title ?? "" }, ["Courses", "Account"])
        XCTAssertFalse(views.compactMap { $0 as? PerigeeStackView }.isEmpty)
        XCTAssertFalse(views.compactMap { $0 as? PerigeeTextInputView }.isEmpty)
        XCTAssertFalse(views.compactMap { $0 as? PerigeeSwitchView }.isEmpty)
        XCTAssertFalse(views.compactMap { $0 as? PerigeeListView }.isEmpty)

        // Live design switch to retro on live Tracker mount.
        try host.selectDesign(design: RetroUIKitPlugin.design)
        XCTAssertEqual(host.activeDesign, RetroUIKitPlugin.design)
        XCTAssertTrue(
            waitUntil {
                (host.renderer?.store.revision ?? 0) > 0
                    && self.allTextStrings(in: rootView).contains("Course Attendance")
            },
            "Tracker did not render after live selectDesign('retro')"
        )

        // Live OS permission revocation: revoke tracker.read and verify UI switches to revoked banner.
        engine.revokeGrant("tracker.read")
        try host.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(2),
        ]))

        XCTAssertTrue(
            waitUntil {
                self.allTextStrings(in: rootView).contains("[Revoked] Attendance access unavailable")
            },
            "Tracker did not display revoked banner after revokeGrant('tracker.read'); texts=\(allTextStrings(in: rootView))"
        )

        host.dispose()
        engine.closeAndWait()
    }
}
#endif
