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

    func testABarFollowsTheContentAndSettlesOnOneSide() {
        var bar = HideOnScroll()
        XCTAssertEqual(bar.scrolled(0.25, offset: 2), 0.25)
        XCTAssertEqual(bar.scrolled(0.5, offset: 2.5), 0.75)
        XCTAssertEqual(bar.rest(offset: 2.5), 1)
        XCTAssertEqual(bar.scrolled(-0.1, offset: 0), 0)
        bar.scrolled(0.8, offset: 0.8)
        XCTAssertEqual(bar.rest(offset: 0.8), 0, "near the top there is always a bar")
    }

    func testASwipeTakesTheMessageAwayByDistanceOrSpeed() {
        XCTAssertTrue(swipeDismisses(offset: 180, speed: 0, width: 400))
        XCTAssertFalse(swipeDismisses(offset: 100, speed: 0, width: 400))
        XCTAssertTrue(swipeDismisses(offset: -40, speed: -900, width: 400))
        XCTAssertFalse(swipeDismisses(offset: 180, speed: -900, width: 400))
    }
}

#if canImport(UIKit)
import UIKit

/// The parts that need a window and a display link.
final class MotionUIKitTests: XCTestCase {
    private enum Kind: UInt16 { case view = 1, text, tabs, segmented, pager, scroll, progress, snackbar }

    private let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
    private var window: UIWindow!
    private var replay: SurfaceReplay!
    private var engine: FakeEngine!
    private var revision: UInt64 = 1

    private func mount(_ nodes: [NodeRecord], reducedMotion: Bool = false) throws {
        let names = ["view", "text", "tabs", "segmented", "pager", "scroll", "progress", "snackbar"]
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

    func testABarHidesWithTheContentAndScrollRequestsRunOnce() throws {
        try mount([
            node(1, .tabs, in: nil, screen, [1: .string("a"), 2: .string("a|b"), 12: .choice(1)]),
            node(2, .scroll, in: 1, screen, content: PxSize(width: 400, height: 4000)),
            node(3, .view, in: 2, PxRect(left: 0, top: 0, width: 400, height: 2000)),
            node(4, .view, in: 2, PxRect(left: 0, top: 2000, width: 400, height: 2000)),
        ])
        window.layoutIfNeeded()
        let tabs = try XCTUnwrap(try view(1) as? PerigeeTabsView)
        let scroll = try XCTUnwrap(try view(2) as? UIScrollView)
        scroll.contentOffset = CGPoint(x: 0, y: 300)
        scroll.contentOffset = CGPoint(x: 0, y: 320)
        XCTAssertGreaterThan(tabs.tabBar.transform.ty, 0)
        scroll.contentOffset = .zero
        XCTAssertEqual(tabs.tabBar.transform, .identity)

        batch([.set(id: 2, props: [8: .whole(1), 9: .whole(1), 10: .bool(false)])])
        window.layoutIfNeeded()
        XCTAssertEqual(scroll.contentOffset.y, 2000, accuracy: 0.5)
        scroll.contentOffset = CGPoint(x: 0, y: 100)
        batch([.set(id: 2, props: [8: .whole(0)])])
        window.layoutIfNeeded()
        XCTAssertEqual(scroll.contentOffset.y, 100, accuracy: 0.5, "only the sequence scrolls")
        batch([.set(id: 2, props: [7: .number(500), 9: .whole(2), 10: .bool(true)]), .reset(id: 2, prop: 8)])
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
