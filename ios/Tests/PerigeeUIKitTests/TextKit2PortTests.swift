#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit
import XCTest
@testable import PerigeeUIKit

final class TextKit2PortTests: XCTestCase {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeUIKitTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
    }

    private func loadCorpus() throws -> [(id: String, spans: [MetricSpan])] {
        let url = Self.repoRoot.appendingPathComponent("tests/text-corpus/corpus.json")
        let data = try Data(contentsOf: url)
        let raw = try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        return try raw.map { entry in
            let id = try XCTUnwrap(entry["id"] as? String)
            if let plain = entry["text"] as? String {
                return (id, [MetricSpan(text: plain)])
            }
            let arr = try XCTUnwrap(entry["text"] as? [[String: Any]])
            let spans = try arr.map { s -> MetricSpan in
                let text = try XCTUnwrap(s["text"] as? String)
                let size = (s["size"] as? NSNumber)?.doubleValue
                let weight = (s["weight"] as? NSNumber).map { UInt16($0.intValue) }
                let italic = (s["italic"] as? Bool) ?? false
                return MetricSpan(text: text, size: size, weight: weight, italic: italic)
            }
            return (id, spans)
        }
    }

    func testAllCorpusStringsMeasureValidBoundsOffMainThread() throws {
        let corpus = try loadCorpus()
        XCTAssertEqual(corpus.count, 24)

        let traits = UITraitCollection(preferredContentSizeCategory: .large)
        let port = TextKit2Port(traitCollection: traits, cacheCapacity: 256)
        port.update(traitCollection: traits, generation: 1)

        let exp = expectation(description: "off-thread corpus measurement")
        var measuredCount = 0
        var workerWasBackground = false

        DispatchQueue.global(qos: .userInitiated).async {
            workerWasBackground = !Thread.isMainThread
            do {
                for entry in corpus {
                    let req = TextRequest(
                        spans: entry.spans,
                        style: TextStyle(role: .body),
                        ellipsis: true,
                        maxLines: nil,
                        density: 3.0,
                        fontScale: 1.0,
                        fontRevision: 1,
                        generation: 1,
                        locale: "en-US",
                        rtl: false,
                        width: .definite(600)
                    )
                    let m = try port.measure(req)
                    XCTAssertGreaterThan(m.width, 0, "Zero width for \(entry.id)")
                    XCTAssertGreaterThan(m.height, 0, "Zero height for \(entry.id)")
                    XCTAssertGreaterThanOrEqual(m.lines, 1, "Zero lines for \(entry.id)")
                    XCTAssertEqual(m.baselines.count, Int(m.lines), "Baselines count for \(entry.id)")
                    XCTAssertEqual(m.lineEnds.count, Int(m.lines), "Line ends count for \(entry.id)")
                    // Baselines must be strictly increasing.
                    for i in 1..<m.baselines.count {
                        XCTAssertGreaterThan(m.baselines[i], m.baselines[i - 1], "Non-monotonic baseline in \(entry.id)")
                    }
                    // Also check maxLines truncation and unconstrained max width.
                    let maxReq = TextRequest(
                        spans: entry.spans,
                        style: TextStyle(role: .title),
                        ellipsis: true,
                        maxLines: 2,
                        density: 3.0,
                        fontScale: 1.0,
                        fontRevision: 1,
                        generation: 1,
                        locale: "en-US",
                        rtl: false,
                        width: .definite(300)
                    )
                    let m2 = try port.measure(maxReq)
                    XCTAssertGreaterThan(m2.height, 0, "Zero truncated height for \(entry.id)")
                    measuredCount += 1
                }
            } catch {
                XCTFail("Off-thread measurement threw: \(error)")
            }
            exp.fulfill()
        }

        wait(for: [exp], timeout: 10.0)
        XCTAssertTrue(workerWasBackground)
        XCTAssertEqual(measuredCount, corpus.count)
        XCTAssertEqual(port.measureCalls, corpus.count * 2)
    }

    func testCachedLayoutReuseAndZeroRelayoutOnPaletteOnlySwitch() throws {
        let port = TextKit2Port(
            traitCollection: UITraitCollection(preferredContentSizeCategory: .large),
            cacheCapacity: 64
        )
        let spans = [MetricSpan(text: "Meet 田中さん at café नमस्ते مرحبا")]
        let style = TextStyle(role: .body)
        let req = TextRequest(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "en",
            rtl: false,
            width: .definite(400)
        )

        // Engine thread measures first.
        let m1 = try port.measure(req)
        XCTAssertEqual(port.measureCalls, 1)
        XCTAssertEqual(port.cacheHits, 0)

        // Second identical measurement hits LRU cache.
        let m2 = try port.measure(req)
        XCTAssertEqual(m1, m2)
        XCTAssertEqual(port.measureCalls, 1)
        XCTAssertEqual(port.cacheHits, 1)

        // Now render a PerigeeTextView via SurfaceReplay and confirm it reuses the cached TextKit 2 layout!
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
        ])
        let replay = try SurfaceReplay(engine: engine, registry: registry)

        let envLight = Environment(
            width: 400, height: 800,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: 2.0, fontScale: 1.0, locale: "en", rtl: false,
            contrast: .standard, reducedMotion: false, reducedTransparency: false,
            differentiateWithoutColor: false, fontRevision: 1, themeRevision: 1,
            metrics: Metrics(generation: 1, controls: [:])
        )
        replay.attach(environment: envLight, palette: .defaultLight, textPort: port)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let snapshot = ToRenderer.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1,
                    kind: 1,
                    parent: nil,
                    props: [1: .string("Meet 田中さん at café नमस्ते مرحبا")],
                    binding: .none,
                    rect: PxRect(x: 0, y: 0, width: 400, height: 100),
                    content: nil
                ),
            ]
        ))
        replay.deliver(snapshot)

        // PerigeeTextView MUST have reused the already-measured TextKit 2 layout without calling measure again!
        XCTAssertEqual(port.measureCalls, 1)
        XCTAssertEqual(port.drawReuses, 1)

        let textView = try XCTUnwrap(replay.node(1)?.view as? PerigeeTextView)
        XCTAssertNotNil(textView.cachedLayout)
        XCTAssertEqual(textView.defaultColor, UIKitPalette.defaultLight.surfaceInk)

        // Draw once into an offscreen bitmap context to exercise TextKit 2 rendering attributes.
        let renderer = UIGraphicsImageRenderer(size: CGSize(width: 200, height: 50))
        _ = renderer.image { ctx in
            textView.draw(CGRect(x: 0, y: 0, width: 200, height: 50))
            _ = ctx
        }

        // Reset diagnostics before palette-only switch.
        textView.resetDiagnostics()
        replay.renderer.store.resetDiagnostics()
        let measureCallsBeforePalette = port.measureCalls

        // Deliver a palette-only surroundings update + empty batch (0 ops).
        let envDark = Environment(
            width: 400, height: 800,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: 2.0, fontScale: 1.0, locale: "en", rtl: false,
            contrast: .standard, reducedMotion: false, reducedTransparency: false,
            differentiateWithoutColor: false, fontRevision: 1, themeRevision: 2,
            metrics: Metrics(generation: 1, controls: [:])
        )
        replay.offer(environment: envDark, palette: .defaultDark, textPort: port)
        replay.deliver(.batch(Batch(target: target, base: 1, revision: 2, environment: 2, ops: [])))

        // Assert ZERO relayouts and ZERO text re-measurements on palette-only switch!
        XCTAssertEqual(port.measureCalls, measureCallsBeforePalette)
        XCTAssertEqual(replay.renderer.store.layoutApplyCount, 0)
        XCTAssertEqual(replay.renderer.store.appearanceOnlyCount, 1)
        XCTAssertEqual(textView.layoutPassCount, 0)
        XCTAssertEqual(textView.displayInvalidateCount, 1)
        XCTAssertEqual(textView.defaultColor, UIKitPalette.defaultDark.surfaceInk)
    }
}
#endif
