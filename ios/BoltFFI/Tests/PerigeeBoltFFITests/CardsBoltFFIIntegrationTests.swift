#if canImport(UIKit)
import Foundation
import PerigeeAPI
import PerigeeBoltFFI
import PerigeeUIKit
import UIKit
import XCTest

final class CardsBoltFFIIntegrationTests: XCTestCase {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeBoltFFITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // BoltFFI
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
    }

    private func loadCardsBundle() throws -> Data {
        let url = Self.repoRoot.appendingPathComponent("samples/cards/android/assets/cards.bundle")
        return try Data(contentsOf: url)
    }

    private func loadCardsInput() throws -> PerigeeData {
        let url = Self.repoRoot.appendingPathComponent("samples/data/cards.json")
        let data = try Data(contentsOf: url)
        let raw = try JSONSerialization.jsonObject(with: data, options: [])
        let items = try XCTUnwrap(raw as? [[String: Any]])
        XCTAssertEqual(items.count, 200, "Expected 200 cards fixture")
        let cards: [PerigeeData] = items.map { item in
            .object([
                "id": .number((item["id"] as? NSNumber)?.doubleValue ?? 0),
                "title": .string(item["title"] as? String ?? ""),
                "body": .string(item["body"] as? String ?? ""),
            ])
        }
        return .object(["cards": .array(cards)])
    }

    private func makeSurroundings(
        textPort: TextKit2Port,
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
            metrics: Metrics(generation: generation, controls: ButtonUIKitBinding.defaultMetrics)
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

    private func findButton(labeled title: String, in root: UIView) -> PerigeeButtonView? {
        allViews(in: root)
            .compactMap { $0 as? PerigeeButtonView }
            .first { $0.configuration?.title == title || $0.accessibilityLabel == title }
    }

    func testCards200LiveRustUIKitRoundTripPaletteSwitchRetroAndAccessibility() throws {
        let bundle = try loadCardsBundle()
        let cardsInput = try loadCardsInput()

        let textPort = TextKit2Port(
            traitCollection: UITraitCollection(preferredContentSizeCategory: .large),
            cacheCapacity: 1024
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

        let bundleHash = try engine.loadBundle()
        XCTAssertFalse(bundleHash.isEmpty)
        XCTAssertFalse(engine.components.isEmpty)

        let rootView = UIView(frame: CGRect(x: 0, y: 0, width: 393, height: 852))
        let host = try SurfaceHost(
            engine: engine,
            textPort: textPort,
            registry: registry,
            surface: 1,
            input: cardsInput,
            rootView: rootView
        )
        defer { host.dispose() }

        let lightSurroundings = makeSurroundings(textPort: textPort, dark: false, themeRevision: 1, generation: 1)
        host.offer(lightSurroundings)

        // 1. Wait for first frame with all 200 cards rendered through real Rust Luau + Taffy + TextKit 2.
        XCTAssertTrue(
            waitUntil { (host.renderer?.store.revision ?? 0) > 0 && self.findButton(labeled: "Add", in: rootView) != nil },
            "First frame did not render within timeout (problem: \(String(describing: host.problem)))"
        )
        XCTAssertNil(host.problem)

        let texts = allTextStrings(in: rootView)
        XCTAssertTrue(texts.contains("Count: 0"), "Expected initial 'Count: 0'")
        XCTAssertTrue(texts.contains("Morning shuttle 1"), "Expected first card rendered")
        XCTAssertTrue(texts.contains { $0.hasSuffix(" 200") }, "Expected 200th card rendered")
        let scrollViews = allViews(in: rootView).compactMap { $0 as? UIScrollView }
        XCTAssertFalse(scrollViews.isEmpty, "Expected Cards scroll container")
        XCTAssertTrue(scrollViews[0].clipsToBounds, "Scroll container must clip scrolled children to its bounds")
        XCTAssertGreaterThan(scrollViews[0].contentSize.height, 4000, "200 cards should produce tall scroll contentSize")
        XCTAssertGreaterThan(textPort.measureCalls, 0, "Expected real Rust text measurement calls")

        // Verify direct UIView.frame placement produced non-zero frames for rendered text views.
        let textViews = allViews(in: rootView).compactMap { $0 as? PerigeeTextView }
        XCTAssertGreaterThanOrEqual(textViews.count, 402, "Expected header + 200 titles + 200 bodies")
        XCTAssertTrue(textViews.allSatisfy { $0.frame.width > 0 && $0.frame.height > 0 })

        // 2. Verify VoiceOver accessibility traits/labels and >= 44pt hit targets on live Cards tree.
        let headerTitle = textViews.first { $0.accessibilityTraits.contains(.header) }
        XCTAssertNotNil(headerTitle, "Expected header title with .header VoiceOver trait")
        XCTAssertTrue(headerTitle?.accessibilityTraits.contains(.staticText) == true)

        let addButton = try XCTUnwrap(findButton(labeled: "Add", in: rootView))
        let clearButton = try XCTUnwrap(findButton(labeled: "Clear", in: rootView))
        XCTAssertTrue(addButton.accessibilityTraits.contains(.button))
        XCTAssertEqual(addButton.accessibilityLabel, "Add")
        XCTAssertTrue(clearButton.accessibilityTraits.contains(.button))
        XCTAssertEqual(clearButton.accessibilityLabel, "Clear")

        // Verify >= 44pt effective hit target even near the center/edges.
        let center = CGPoint(x: addButton.bounds.midX, y: addButton.bounds.midY)
        XCTAssertTrue(addButton.point(inside: center, with: nil))
        XCTAssertTrue(addButton.point(inside: CGPoint(x: center.x, y: center.y - 21), with: nil))
        XCTAssertTrue(addButton.point(inside: CGPoint(x: center.x, y: center.y + 21), with: nil))
        XCTAssertGreaterThanOrEqual(addButton.frame.height, 44.0 - 0.5)

        // 3. Press Add button and verify Count: 1 updates through real Rust engine round-trip.
        let revBeforeAdd = host.renderer?.store.revision ?? 0
        addButton.triggerPress()
        XCTAssertTrue(
            waitUntil {
                (host.renderer?.store.revision ?? 0) > revBeforeAdd
                    && self.allTextStrings(in: rootView).contains("Count: 1")
            },
            "Pressing Add did not update 'Count: 1'"
        )

        // 4. Palette-only switch: verify 0 relayouts and 0 engine text re-measures.
        rootView.layoutIfNeeded()
        for tv in textViews {
            tv.resetDiagnostics()
        }
        textPort.resetDiagnostics()

        let revBeforeTheme = host.renderer?.store.revision ?? 0
        let sampleTextView = try XCTUnwrap(textViews.first)
        let colorBefore = sampleTextView.defaultColor

        let darkSurroundings = makeSurroundings(textPort: textPort, dark: true, themeRevision: 2, generation: 1)
        host.offer(darkSurroundings)

        XCTAssertTrue(
            waitUntil {
                (host.renderer?.store.revision ?? 0) >= revBeforeTheme
                    && sampleTextView.displayInvalidateCount > 0
            },
            "Palette-only update did not repaint text views"
        )
        // Give engine a brief window to ensure no delayed re-measures occur.
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))

        XCTAssertEqual(textPort.measureCalls, 0, "Palette-only switch must trigger 0 engine text re-measures")
        let totalLayoutPasses = textViews.reduce(0) { $0 + $1.layoutPassCount }
        XCTAssertEqual(totalLayoutPasses, 0, "Palette-only switch must trigger 0 UIKit relayouts")
        XCTAssertNotEqual(sampleTextView.defaultColor, colorBefore, "Expected text color to resolve for dark palette")

        // 5. Live selectDesign(design: "retro") on the live 200-card mount!
        try host.selectDesign(design: RetroUIKitPlugin.design)
        XCTAssertEqual(host.activeDesign, RetroUIKitPlugin.design)
        XCTAssertTrue(host.activeComponents.contains { $0.id == "@perigee/retro-button" })

        XCTAssertTrue(
            waitUntil {
                (host.renderer?.store.revision ?? 0) > 0
                    && self.allTextStrings(in: rootView).contains("Count: 1")
                    && self.findButton(labeled: "Add", in: rootView) != nil
            },
            "Live selectDesign('retro') did not render fresh retro controls with preserved state"
        )
        XCTAssertNil(host.problem)

        // Press Add on the newly swapped retro button -> Count: 2.
        let retroAdd = try XCTUnwrap(findButton(labeled: "Add", in: rootView))
        let revBeforeRetroAdd = host.renderer?.store.revision ?? 0
        retroAdd.triggerPress()
        XCTAssertTrue(
            waitUntil {
                (host.renderer?.store.revision ?? 0) > revBeforeRetroAdd
                    && self.allTextStrings(in: rootView).contains("Count: 2")
            },
            "Retro button press did not advance Count to 2"
        )

        // 6. Verify resource accounting and memory pressure work cleanly.
        let liveUsage = try engine.usage()
        XCTAssertEqual(liveUsage.uiContexts, 1)
        XCTAssertGreaterThan(liveUsage.heapBytes, 0)
        engine.memoryPressure(.moderate)

        // 7. Clean shutdown and post-close stopped error.
        host.dispose()
        engine.closeAndWait()
        XCTAssertThrowsError(try engine.loadBundle()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
    }

    func testHostCallbackErrorsAreRedactedAcrossBoltFFI() throws {
        struct SecretLeakError: Error, CustomStringConvertible {
            var description: String { "TOP_SECRET_TOKEN_12345" }
        }
        final class FailingTextPort: TextPort {
            func measure(_ request: TextRequest) throws -> TextMetrics {
                throw SecretLeakError()
            }
            func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics] {
                throw SecretLeakError()
            }
        }

        let bundle = try loadCardsBundle()
        let cardsInput = try loadCardsInput()
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin()],
            design: BuiltinsUIKitPlugin.design
        )
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: true,
            text: FailingTextPort(),
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }

        _ = try engine.loadBundle()
        let lock = NSLock()
        var events: [MountEvent] = []
        let token = engine.addListener { event in
            lock.lock()
            events.append(event)
            lock.unlock()
        }
        defer { engine.removeListener(token) }

        let env = makeSurroundings(textPort: TextKit2Port()).environment
        let mount = try engine.mount(surface: 1, environment: env, input: cardsInput, headless: false)
        let attachment = try engine.attach(mount: mount) { _ in }
        defer { attachment.detach() }

        XCTAssertTrue(
            waitUntil(timeout: 5.0) {
                lock.lock(); defer { lock.unlock() }
                return events.contains { $0.kind == .failed || $0.kind == .blockedFallback || $0.kind == .warning }
            },
            "Expected engine to emit failure/fallback event when TextPort throws"
        )
        lock.lock()
        let captured = events
        lock.unlock()
        for event in captured {
            XCTAssertFalse(
                event.message.contains("TOP_SECRET_TOKEN_12345"),
                "Host callback error leaked secret text into Rust event: \(event.message)"
            )
        }
    }
}
#endif
