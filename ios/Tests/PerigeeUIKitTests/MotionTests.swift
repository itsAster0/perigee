import Foundation
import PerigeeAPI
import XCTest
@testable import PerigeeUIKit

final class MotionTests: XCTestCase {
    private let frame = 1.0 / 60

    func testSpringSettlesExactlyOnItsTargetAtAnyDamping() {
        for damping in [0.4, 1, 1.8] {
            var spring = SpringValue(0, threshold: 0.001)
            spring.target = 100
            var steps = 0
            while spring.step(MotionSpring(damping, 400), frame), steps < 1000 { steps += 1 }
            XCTAssertEqual(spring.value, 100, "damping \(damping)")
            XCTAssertTrue(spring.settled)
            XCTAssertTrue((5...240).contains(steps), "damping \(damping) took \(steps) frames")
        }
    }

    func testSpringKeepsItsVelocityWhenTheTargetChangesOnTheWay() {
        let spec = MotionSpring(0.8, 380)
        var spring = SpringValue(0, threshold: 0.001)
        spring.target = 100
        for _ in 0..<4 { spring.step(spec, frame) }
        let value = spring.value
        XCTAssertGreaterThan(spring.velocity, 100)
        spring.target = 0
        XCTAssertEqual(spring.value, value)
        spring.step(spec, 0.001)
        // It still coasts the old way before it turns.
        XCTAssertGreaterThan(spring.value, value)
        for _ in 0..<240 { spring.step(spec, frame) }
        XCTAssertEqual(spring.value, 0)
    }

    func testOneLongFrameLandsWhereManyShortOnesDo() {
        let spec = MotionSpring(0.6, 200)
        var once = SpringValue(0, threshold: 0.0001)
        var often = once
        once.target = 1
        often.target = 1
        once.step(spec, 0.2)
        for _ in 0..<20 { often.step(spec, 0.01) }
        XCTAssertEqual(once.value, often.value, accuracy: 1e-6)
        XCTAssertEqual(once.velocity, often.velocity, accuracy: 1e-6)
    }

    func testNestedSchemesReplaceOnlyTheHalvesTheyName() {
        let root = MotionScheme()
        let outer = root.with([.fastSpatial: SpringOverride(damping: 0.5, stiffness: 900)])
        let inner = outer.with([.fastSpatial: SpringOverride(stiffness: 300)])
        XCTAssertNil(root.spring(.none))
        XCTAssertEqual(inner.spring(.fastSpatial), MotionSpring(0.5, 300))
        XCTAssertEqual(inner.spring(.slowEffects), root.spring(.slowEffects))
        XCTAssertTrue(MotionScheme(reduced: true).with([.slowSpatial: SpringOverride(damping: 1)]).reduced)
    }

    func testPresenceFramesStartGoneAndEndInPlace() {
        for effect in PresenceEffect.allCases where effect != .none {
            XCTAssertEqual(PresenceFrame(effect, progress: 0, side: 1, width: 200, height: 100).alpha, 0)
            XCTAssertEqual(PresenceFrame(effect, progress: 1, side: 1, width: 200, height: 100), PresenceFrame())
        }
        XCTAssertEqual(PresenceFrame.side(.forward, leaving: false), 1)
        XCTAssertEqual(PresenceFrame.side(.forward, leaving: true), -1)
        XCTAssertEqual(PresenceFrame.side(.backward, leaving: false), -1)
        XCTAssertEqual(PresenceFrame(.slideX, progress: 0, side: 1, width: 1000, height: 100).x, 96)
        XCTAssertEqual(PresenceFrame(.slideX, progress: 0, side: 1, width: 1000, height: 100, rtl: true).x, -96)
    }

    func testLoopsComeBackToTheirStart() {
        let leg = MotionLoop.leg(MotionSpring(1, 800))
        XCTAssertEqual(MotionLoop.phase(.reverse, seconds: 0, leg: leg), 0, accuracy: 1e-6)
        XCTAssertEqual(MotionLoop.phase(.reverse, seconds: leg, leg: leg), 1, accuracy: 1e-6)
        XCTAssertEqual(MotionLoop.phase(.reverse, seconds: 2 * leg, leg: leg), 0, accuracy: 1e-6)
        XCTAssertEqual(MotionLoop.phase(.restart, seconds: 1.5 * leg, leg: leg), 0.5, accuracy: 1e-6)
    }

    func testNumbersRollOnlyWhereTheyChange() throws {
        let up = try XCTUnwrap(RollPlan(from: "₹1,299", to: "₹1,304"))
        XCTAssertEqual(up.direction, 1)
        XCTAssertEqual(up.changed.map(\.index), [3, 4, 5])
        XCTAssertEqual(up.changed.map(\.from), ["2", "9", "9"])
        XCTAssertEqual(RollPlan(from: "10", to: "9")?.direction, -1)
        XCTAssertEqual(RollPlan(from: "99", to: "100")?.changed.first?.from, nil)
        XCTAssertNil(RollPlan(from: "7", to: "7"))
        XCTAssertNil(RollPlan(from: "Loading", to: "42"))
        XCTAssertEqual(RollPlan.number("\u{2212}1,234.5 kg"), -1234.5)
    }

    func testScrubProjectsVelocityAndClampsToTheTabRange() {
        XCTAssertEqual(scrubTarget(position: 1.2, velocity: 4, count: 4), 2)
        XCTAssertEqual(scrubTarget(position: 0.4, velocity: -6, count: 4), 0)
        XCTAssertEqual(scrubTarget(position: 2.6, velocity: 10, count: 4), 3)
    }

    func testABarFollowsTheContentAndSettlesOnOneSide() {
        XCTAssertEqual(barCoverage(0.25, delta: 0.5, offset: 0.75), 0.75)
        XCTAssertEqual(barCoverage(0.75, delta: 0.5, offset: 2), 1)
        XCTAssertEqual(barCoverage(0.75, delta: -0.1, offset: 0), 0)
        XCTAssertEqual(barRest(0.49, offset: 1), 0)
        XCTAssertEqual(barRest(0.5, offset: 0.5), 1)
    }

    func testASwipeTakesTheMessageAwayByDistanceOrSpeed() {
        XCTAssertTrue(swipeDismisses(offset: 180, speed: 0, width: 400))
        XCTAssertFalse(swipeDismisses(offset: 100, speed: 0, width: 400))
        XCTAssertTrue(swipeDismisses(offset: -40, speed: -900, width: 400))
        XCTAssertFalse(swipeDismisses(offset: 180, speed: -900, width: 400))
    }

    func testStackTransitionSpecResolvesTokensAndCustomSprings() {
        let motion = MotionScheme().with([
            .defaultSpatial: SpringOverride(damping: 0.75, stiffness: 420),
            .fastSpatial: SpringOverride(damping: 0.62, stiffness: 920),
        ])
        XCTAssertEqual(PerigeeStackTransitionSpec.resolve("", motion: motion), MotionSpring(0.75, 420))
        XCTAssertEqual(PerigeeStackTransitionSpec.resolve("fast_spatial", motion: motion), MotionSpring(0.62, 920))
        XCTAssertEqual(PerigeeStackTransitionSpec.resolve("slow_effects", motion: motion), motion.slowEffects)
        XCTAssertNil(PerigeeStackTransitionSpec.resolve("none", motion: motion))
        XCTAssertEqual(PerigeeStackTransitionSpec.resolve("spring:0.9,500", motion: motion), MotionSpring(0.9, 500))
        XCTAssertEqual(PerigeeStackTransitionSpec.resolve("spring:1.0,", motion: motion), MotionSpring(1.0, 420))
        XCTAssertEqual(PerigeeStackTransitionSpec.resolve("spring:,640", motion: motion), MotionSpring(0.75, 640))
    }

    func testWebScriptParserOriginsScriptsEvalEncodingAndErrorKind() {
        XCTAssertEqual(PerigeeWebScriptParser.normalizeOrigin("HTTPS://Example.COM:443/path?a=1#b"), "https://example.com")
        XCTAssertEqual(PerigeeWebScriptParser.normalizeOrigin("http://localhost:8080/home"), "http://localhost:8080")
        XCTAssertNil(PerigeeWebScriptParser.normalizeOrigin("https://*.example.com"))
        XCTAssertNil(PerigeeWebScriptParser.normalizeOrigin("javascript:alert(1)"))

        let origins = PerigeeWebScriptParser.parseOrigins(
            "HTTPS://Example.COM:443\nhttps://*.bad.test\nhttps://example.com/with-path\nhttp://localhost:8080"
        )
        XCTAssertEqual(origins, Set(["https://example.com", "http://localhost:8080"]))
        XCTAssertTrue(PerigeeWebScriptParser.isOriginAllowed("https://example.com/app", allowedOrigins: origins))
        XCTAssertFalse(PerigeeWebScriptParser.isOriginAllowed("https://other.example.com/app", allowedOrigins: origins))
        XCTAssertFalse(PerigeeWebScriptParser.isOriginAllowed("https://example.com/app", allowedOrigins: []))

        let scripts = PerigeeWebScriptParser.parseScripts(
            #"[{"source":"window.__s=1","at":"start"},{"source":"window.perigee.postMessage('t',document.title)","at":"end"}]"#
        )
        XCTAssertEqual(scripts.count, 2)
        XCTAssertEqual(scripts[0], PerigeeWebScript(source: "window.__s=1", at: .start))
        XCTAssertEqual(scripts[1].at, .end)

        XCTAssertEqual(PerigeeWebScriptParser.encodeEvalResult(nil), "null")
        XCTAssertEqual(PerigeeWebScriptParser.encodeEvalResult(NSNull()), "null")
        XCTAssertEqual(PerigeeWebScriptParser.encodeEvalResult("hello"), "\"hello\"")
        XCTAssertEqual(PerigeeWebScriptParser.encodeEvalResult(NSNumber(value: true)), "true")
        XCTAssertEqual(PerigeeWebScriptParser.encodeEvalResult(NSNumber(value: 42)), "42")
        XCTAssertEqual(PerigeeWebScriptParser.encodeEvalResult(["ok": 1]), "{\"ok\":1}")

        let timeoutErr = NSError(domain: NSURLErrorDomain, code: NSURLErrorTimedOut)
        let netErr = NSError(domain: NSURLErrorDomain, code: NSURLErrorNotConnectedToInternet)
        XCTAssertEqual(PerigeeWebScriptParser.classifyError(timeoutErr), .timeout)
        XCTAssertEqual(PerigeeWebScriptParser.classifyError(netErr), .network)

        XCTAssertTrue(PerigeeWebScriptParser.validateMessagePayload(name: "ping", body: "{\"ok\":true}"))
        XCTAssertFalse(
            PerigeeWebScriptParser.validateMessagePayload(
                name: "big",
                body: String(repeating: "a", count: PerigeeWebScriptParser.maxMessageBodyBytes + 1)
            )
        )
    }
}

#if canImport(UIKit)
import UIKit

/// The parts that need a window and a display link.
final class MotionUIKitTests: XCTestCase {
    private enum Kind: UInt16 { case view = 1, text, tabs, segmented, pager, scroll, progress, snackbar, list }

    private let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
    private var window: UIWindow!
    private var replay: SurfaceReplay!
    private var engine: FakeEngine!
    private var revision: UInt64 = 1

    private func mount(_ nodes: [NodeRecord], reducedMotion: Bool = false) throws {
        let names = ["view", "text", "tabs", "segmented", "pager", "scroll", "progress", "snackbar", "list"]
        engine = FakeEngine(components: names.map {
            ComponentChoice(name: "@perigee/\($0)", control: "@perigee/uikit-\($0)")
        })
        window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 800))
        replay = try SurfaceReplay(
            engine: engine, registry: UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()]), rootView: window
        )
        window.isHidden = false
        replay.attach(
            environment: Environment(
                width: 400, height: 800, insets: Edges(start: 0, top: 0, end: 0, bottom: 0), density: 1,
                fontScale: 1, locale: "en", rtl: false, contrast: .standard, reducedMotion: reducedMotion,
                reducedTransparency: false, differentiateWithoutColor: false, fontRevision: 1, themeRevision: 1,
                metrics: Metrics(generation: 1, controls: [:])
            ),
            textPort: TextKit2Port()
        )
        revision = 1
        replay.deliver(.snapshot(Snapshot(target: target, revision: 1, environment: 1, nodes: nodes)))
        XCTAssertEqual(replay.revision, 1)
    }

    private func node(
        _ id: UInt64, _ kind: Kind, in parent: UInt64?, _ rect: PxRect, _ props: PropSet = [:],
        events: UInt32 = 0, content: PxSize? = nil
    ) -> NodeRecord {
        NodeRecord(
            id: id, kind: kind.rawValue, parent: parent, props: props,
            binding: events == 0 ? .none : Binding(generation: 1, events: events), rect: rect, content: content
        )
    }

    private func batch(_ ops: [Op]) {
        replay.deliver(.batch(Batch(target: target, base: revision, revision: revision + 1, environment: 1, ops: ops)))
        revision += 1
        XCTAssertEqual(replay.revision, revision)
    }

    private func wait(_ seconds: Double) {
        RunLoop.main.run(until: Date(timeIntervalSinceNow: seconds))
    }

    private func view(_ id: UInt64) throws -> UIView { try XCTUnwrap(replay.node(id)?.view) }

    private func place(_ rect: PxRect) -> (UInt64) -> Op {
        { .place(id: $0, rect: rect, content: nil, measureRev: nil) }
    }

    private let screen = PxRect(left: 0, top: 0, width: 400, height: 800)
    private let row = PxRect(left: 0, top: 0, width: 400, height: 100)
    private let nextRow = PxRect(left: 0, top: 100, width: 400, height: 100)
    private let enter: UInt16 = 0xA020
    private let exit: UInt16 = 0xA021

    func testABranchAnimatesInAndLeavesOnlyAPictureBehind() throws {
        try mount([node(1, .view, in: nil, screen), node(2, .view, in: 1, nextRow)])
        let root = try view(1)
        batch([
            .create(id: 3, kind: Kind.view.rawValue),
            .set(id: 3, props: [enter: .choice(PresenceEffect.scale.rawValue), exit: .choice(PresenceEffect.fade.rawValue)]),
            .insert(id: 3, parent: 1, index: 0),
            place(row)(3),
        ])
        let branch = try view(3)
        XCTAssertEqual(branch.alpha, 0, accuracy: 0.01)
        XCTAssertEqual(branch.transform.a, 0.8, accuracy: 0.01)
        wait(1)
        XCTAssertEqual(branch.alpha, 1)
        XCTAssertEqual(branch.transform, .identity)

        let layers = root.layer.sublayers?.count ?? 0
        batch([.remove(id: 3)])
        XCTAssertNil(replay.node(3))
        XCTAssertEqual(root.subviews.count, 1)
        XCTAssertEqual(root.layer.sublayers?.count, layers, "the picture takes the branch's place")
        wait(1)
        XCTAssertEqual(root.layer.sublayers?.count, layers - 1)
    }

    func testSiblingsGlideAroundABranchThatExpands() throws {
        try mount([node(1, .view, in: nil, screen), node(2, .view, in: 1, row)])
        batch([
            .create(id: 3, kind: Kind.view.rawValue),
            .set(id: 3, props: [enter: .choice(PresenceEffect.expand.rawValue)]),
            .insert(id: 3, parent: 1, index: 0),
            place(row)(3),
            place(nextRow)(2),
        ])
        let sibling = try view(2)
        XCTAssertEqual(sibling.transform.ty, -100, accuracy: 1, "it starts where it was")
        XCTAssertNotNil(try view(3).layer.mask)
        wait(1)
        XCTAssertEqual(sibling.frame, CGRect(x: 0, y: 100, width: 400, height: 100))
        XCTAssertNil(try view(3).layer.mask)
    }

    func testLayoutTransitionsKeepTheirPlaceAndSizeOnTheWay() throws {
        let small = PxRect(left: 0, top: 0, width: 100, height: 100)
        let large = PxRect(left: 200, top: 0, width: 200, height: 300)
        try mount([
            node(1, .view, in: nil, screen),
            node(2, .view, in: 1, small, [0x8231: .choice(TransitionPreset.defaultSpatial.rawValue)]),
        ])
        batch([place(large)(2)])
        let box = try view(2)
        XCTAssertEqual(box.frame.minX, 0, accuracy: 1)
        XCTAssertEqual(box.bounds.width, 100, accuracy: 1)
        wait(1.2)
        XCTAssertEqual(box.frame, CGRect(x: 200, y: 0, width: 200, height: 300))
    }

    func testReducedMotionSnapsEverything() throws {
        let loop: PropSet = [
            enter: .choice(PresenceEffect.fade.rawValue), 0x8230: .choice(TransitionRepeat.reverse.rawValue),
            SharedPropID.opacity: .number(0.4),
        ]
        try mount([node(1, .view, in: nil, screen)], reducedMotion: true)
        batch([
            .create(id: 2, kind: Kind.view.rawValue), .set(id: 2, props: loop),
            .insert(id: 2, parent: 1, index: 0), place(row)(2),
        ])
        XCTAssertEqual(try view(2).alpha, 0.4, accuracy: 0.01)
        wait(0.2)
        XCTAssertEqual(try view(2).alpha, 0.4, accuracy: 0.01)
    }

    func testLoopsRunAndAPulseComesBack() throws {
        try mount([
            node(1, .view, in: nil, screen),
            node(2, .view, in: 1, row, [0x8230: .choice(TransitionRepeat.reverse.rawValue), SharedPropID.opacity: .number(0)]),
            node(3, .view, in: 1, nextRow, [0x8232: .string("a")]),
        ])
        var seen: Set<Int> = []
        for _ in 0..<20 {
            wait(0.05)
            seen.insert(Int((try view(2).alpha * 10).rounded()))
        }
        XCTAssertGreaterThan(seen.count, 3)
        XCTAssertEqual(try view(3).transform, .identity)
        batch([.set(id: 3, props: [0x8232: .string("b")])])
        wait(0.05)
        XCTAssertGreaterThan(try view(3).transform.a, 1.005)
        wait(1)
        XCTAssertEqual(try view(3).transform, .identity)
    }

    func testTabsAndSegmentsFollowThePagerWhileItMoves() throws {
        try mount([
            node(1, .view, in: nil, screen),
            node(2, .segmented, in: 1, row, [1: .string("One|Two|Three"), 2: .string("One"), 8: .string("days")]),
            node(3, .pager, in: 1, PxRect(left: 0, top: 100, width: 400, height: 500), [5: .string("days")], events: 0b10),
            node(4, .view, in: 3, row), node(5, .view, in: 3, row), node(6, .view, in: 3, row),
            node(7, .tabs, in: 1, screen, [1: .string("a"), 2: .string("a|b|c"), 11: .string("days")]),
        ])
        window.layoutIfNeeded()
        let segmented = try XCTUnwrap(try view(2) as? PerigeeSegmentedView)
        let tabs = try XCTUnwrap(try view(7) as? PerigeeTabsView)
        let pager = try XCTUnwrap(try view(3) as? PerigeePagerView)
        let pill = try XCTUnwrap(segmented.subviews.first { !($0 is UISegmentedControl) })
        XCTAssertFalse(pill.isHidden)
        let start = pill.frame.minX
        pager.setContentOffset(CGPoint(x: 600, y: 0), animated: false)
        XCTAssertEqual(pill.frame.minX - start, 1.5 * segmented.segmentedControl.frame.width / 3, accuracy: 0.5)
        XCTAssertEqual(segmented.segmentedControl.selectedSegmentIndex, 2)
        XCTAssertEqual(tabs.tabBar.selectedItem?.tag, 2)
        let progress = engine.sent.contains {
            if case let .event(event) = $0 { return event.node == 3 && event.event == 2 }
            return false
        }
        XCTAssertTrue(progress)

        // Without the pager the native selection is back.
        batch([.remove(id: 3)])
        wait(0.05)
        XCTAssertTrue(pill.isHidden)
    }

    func testTabsOnlyFollowTheOuterPager() throws {
        try mount([
            node(1, .tabs, in: nil, screen, [1: .string("a"), 2: .string("a|b"), 11: .string("outer")]),
            node(2, .pager, in: 1, screen, [5: .string("outer")]),
            node(3, .view, in: 2, screen), node(4, .view, in: 2, screen),
            node(5, .pager, in: 3, screen, [5: .string("inner")]),
            node(6, .view, in: 5, screen), node(7, .view, in: 5, screen),
        ])
        window.layoutIfNeeded()
        let tabs = try XCTUnwrap(try view(1) as? PerigeeTabsView)
        let outer = try XCTUnwrap(try view(2) as? PerigeePagerView)
        let inner = try XCTUnwrap(try view(5) as? PerigeePagerView)
        inner.contentOffset.x = 400
        XCTAssertEqual(tabs.tabBar.selectedItem?.tag, 0)
        let linked = try XCTUnwrap(PagerLinks.shared.pager(for: tabs))
        XCTAssertTrue(linked === outer)
        linked.scrub(to: 0.75)
        outer.layoutIfNeeded()
        XCTAssertEqual(outer.contentOffset.x, 300, accuracy: 0.5)
        XCTAssertEqual(tabs.tabBar.selectedItem?.tag, 1)
        inner.contentOffset.x = 0
        XCTAssertEqual(PagerLinks.shared.position(for: tabs), 0.75)
        XCTAssertEqual(tabs.tabBar.selectedItem?.tag, 1)
        linked.finishScrub(at: 1, animated: false)
        XCTAssertEqual(outer.contentOffset.x, 400, accuracy: 0.5)
    }

    func testListIndexCountsMountedRowsFromTheWindowOrigin() throws {
        try mount([
            node(1, .list, in: nil, screen, [
                5: .number(4000), 6: .number(1200), 11: .string("index:1:1"), 12: .whole(1),
            ]),
            node(2, .view, in: 1, row),
            node(3, .view, in: 1, nextRow),
        ])
        window.layoutIfNeeded()
        let list = try XCTUnwrap(try view(1) as? PerigeeListView)
        XCTAssertEqual(list.contentOffset.y + list.adjustedContentInset.top, 1300, accuracy: 0.5)
        let placed = list.contentOffset.y
        batch([.set(id: 1, props: [11: .string("index:2:0"), 12: .whole(2)])])
        window.layoutIfNeeded()
        XCTAssertEqual(list.contentOffset.y, placed, accuracy: 0.5, "unmounted rows have no position")
    }

    func testBarTranslationAndHitTestingFollowTheSameSpring() throws {
        try mount([
            node(1, .tabs, in: nil, screen, [1: .string("a"), 2: .string("a|b"), 10: .choice(1)]),
        ], reducedMotion: true)
        window.layoutIfNeeded()
        let tabs = try XCTUnwrap(try view(1) as? PerigeeTabsView)
        let height = tabs.tabBar.bounds.height
        tabs.contentScrolled(by: height / 2, offset: height / 2)
        XCTAssertEqual(tabs.tabBar.transform.ty, height / 2, accuracy: 0.01)
        XCTAssertTrue(tabs.tabBar.isUserInteractionEnabled)
        tabs.contentSettled(offset: height / 2)
        XCTAssertEqual(tabs.tabBar.transform.ty, height, accuracy: 0.01)
        XCTAssertFalse(tabs.tabBar.isUserInteractionEnabled)
        batch([.set(id: 1, props: [1: .string("b")])])
        XCTAssertEqual(tabs.tabBar.transform, .identity)
        XCTAssertTrue(tabs.tabBar.isUserInteractionEnabled)
    }

    func testABarHidesWithTheContentAndScrollRequestsRunOnce() throws {
        try mount([
            node(1, .tabs, in: nil, screen, [1: .string("a"), 2: .string("a|b"), 10: .choice(1)]),
            node(2, .scroll, in: 1, screen, [5: .string("y:120:1"), 6: .whole(1)], content: PxSize(width: 400, height: 4000)),
            node(3, .view, in: 2, PxRect(left: 0, top: 0, width: 400, height: 2000)),
            node(4, .view, in: 2, PxRect(left: 0, top: 2000, width: 400, height: 2000)),
        ])
        window.layoutIfNeeded()
        let tabs = try XCTUnwrap(try view(1) as? PerigeeTabsView)
        let scroll = try XCTUnwrap(try view(2) as? UIScrollView)
        XCTAssertEqual(scroll.contentOffset.y, 120, accuracy: 0.5, "mount places immediately")
        scroll.contentOffset = .zero
        scroll.contentOffset = CGPoint(x: 0, y: 300)
        scroll.contentOffset = CGPoint(x: 0, y: 320)
        XCTAssertGreaterThan(tabs.tabBar.transform.ty, 0)
        scroll.contentOffset = .zero
        XCTAssertEqual(tabs.tabBar.transform, .identity)

        batch([.set(id: 2, props: [5: .string("index:1:0"), 6: .whole(2)])])
        window.layoutIfNeeded()
        XCTAssertEqual(scroll.contentOffset.y, 2000, accuracy: 0.5)
        scroll.contentOffset = CGPoint(x: 0, y: 100)
        batch([.set(id: 2, props: [5: .string("index:0:0")])])
        window.layoutIfNeeded()
        XCTAssertEqual(scroll.contentOffset.y, 100, accuracy: 0.5, "only the sequence scrolls")
        batch([.set(id: 2, props: [5: .string("y:500:1"), 6: .whole(3)])])
        window.layoutIfNeeded()
        wait(1)
        XCTAssertEqual(scroll.contentOffset.y, 500, accuracy: 0.5)
    }

    func testProgressGrowsAndASnackbarComesAndGoes() throws {
        try mount([
            node(1, .view, in: nil, screen),
            node(2, .progress, in: 1, PxRect(left: 0, top: 0, width: 400, height: 8), [1: .number(0.8)]),
            node(3, .progress, in: 1, PxRect(left: 0, top: 20, width: 400, height: 8), [1: .number(0.8), 10: .bool(false)]),
            node(4, .snackbar, in: 1, screen, [1: .bool(false), 2: .string("Saved")], events: 0b11),
        ])
        let growing = try XCTUnwrap(try view(2) as? PerigeeProgressView).linearProgressView
        XCTAssertLessThan(growing.progress, 0.1)
        XCTAssertEqual(try XCTUnwrap(try view(3) as? PerigeeProgressView).linearProgressView.progress, 0.8, accuracy: 0.01)
        let snackbar = try XCTUnwrap(try view(4) as? PerigeeSnackbarView)
        XCTAssertTrue(snackbar.isHidden)
        batch([.set(id: 4, props: [1: .bool(true)])])
        XCTAssertFalse(snackbar.isHidden)
        XCTAssertLessThan(snackbar.barView.alpha, 0.1)
        wait(1)
        XCTAssertEqual(growing.progress, 0.8, accuracy: 0.01)
        XCTAssertEqual(snackbar.barView.alpha, 1)
        batch([.set(id: 4, props: [1: .bool(false)])])
        XCTAssertFalse(snackbar.isHidden, "it leaves with motion")
        wait(0.6)
        XCTAssertTrue(snackbar.isHidden)
    }

    func testRollingTextDrawsBothNumbersAndSettles() throws {
        try mount([
            node(1, .view, in: nil, screen),
            node(2, .text, in: 1, row, [1: .string("₹1,299"), 3: .number(40), 14: .bool(true)]),
        ])
        let text = try XCTUnwrap(try view(2) as? PerigeeTextView)
        func picture() -> Data? {
            UIGraphicsImageRenderer(bounds: text.bounds).image { _ in text.draw(text.bounds) }.pngData()
        }
        let before = picture()
        batch([.set(id: 2, props: [1: .string("₹1,304")])])
        wait(0.08)
        let rolling = picture()
        wait(1)
        let after = picture()
        XCTAssertNotEqual(before, rolling)
        XCTAssertNotEqual(rolling, after)
        XCTAssertNotNil(text.cachedLayout?.lineCells(count: 6))
    }
}
#endif
