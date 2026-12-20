#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit
import XCTest
@testable import PerigeeUIKit

@MainActor
final class NavigationIntegrationTests: XCTestCase {
    private func makeEnvironment(
        width: Int32 = 800,
        height: Int32 = 1600,
        density: Float = 2.0,
        fontScale: Float = 1.0,
        fontRevision: Int32 = 1,
        themeRevision: Int32 = 1,
        locale: String = "en",
        rtl: Bool = false,
        reducedMotion: Bool = true
    ) -> Environment {
        Environment(
            width: width,
            height: height,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: density,
            fontScale: fontScale,
            locale: locale,
            rtl: rtl,
            contrast: .standard,
            reducedMotion: reducedMotion,
            reducedTransparency: false,
            differentiateWithoutColor: false,
            fontRevision: fontRevision,
            themeRevision: themeRevision,
            metrics: Metrics(generation: 1, controls: ButtonUIKitBinding.defaultMetrics)
        )
    }

    private func allNavChoices() -> [ComponentChoice] {
        [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),     // kind 1
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),     // kind 2
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"), // kind 3
            ComponentChoice(name: "@perigee/scroll", control: "@perigee/uikit-scroll"), // kind 4
            ComponentChoice(name: "@perigee/stack", control: "@perigee/uikit-stack"),   // kind 5
            ComponentChoice(name: "@perigee/screen", control: "@perigee/uikit-screen"), // kind 6
            ComponentChoice(name: "@perigee/tabs", control: "@perigee/uikit-tabs"),     // kind 7
            ComponentChoice(name: "@perigee/sheet", control: "@perigee/uikit-sheet"),   // kind 8
        ]
    }

    private func eventMask(_ events: UInt8...) -> UInt32 {
        events.reduce(0) { acc, ev in acc | (UInt32(1) << UInt32(ev - 1)) }
    }

    /// Host `UIViewController` for multi-step sheet lifecycle tests in hostless SwiftPM `xctest`,
    /// where `UIApplicationMain` is absent so stock `UIViewController.present` transitions remain
    /// `isBeingPresented == true` indefinitely. Still exercises real `PerigeeSheetViewController`
    /// and real `UISheetPresentationController` detents/delegates.
    private final class SheetHostViewController: UIViewController {
        private var activePresented: UIViewController?
        private(set) var presentCount: Int = 0
        private(set) var dismissCount: Int = 0

        override var presentedViewController: UIViewController? {
            activePresented
        }

        override func present(
            _ viewControllerToPresent: UIViewController,
            animated flag: Bool,
            completion: (() -> Void)? = nil
        ) {
            presentCount += 1
            activePresented = viewControllerToPresent
            viewControllerToPresent.loadViewIfNeeded()
            viewControllerToPresent.view.frame = view.bounds
            view.addSubview(viewControllerToPresent.view)
            viewControllerToPresent.view.layoutIfNeeded()
            completion?()
        }

        override func dismiss(animated flag: Bool, completion: (() -> Void)? = nil) {
            guard let current = activePresented else {
                completion?()
                return
            }
            dismissCount += 1
            activePresented = nil
            current.view.removeFromSuperview()
            completion?()
        }

        func simulateInteractiveUserDismiss(for sheet: PerigeeSheetView) {
            guard let current = activePresented,
                  let sheetController = current.sheetPresentationController
            else {
                return
            }
            if current.isModalInPresentation {
                sheet.presentationControllerDidAttemptToDismiss(sheetController)
                return
            }
            guard sheet.presentationControllerShouldDismiss(sheetController) else {
                return
            }
            activePresented = nil
            current.view.removeFromSuperview()
            sheet.presentationControllerDidDismiss(sheetController)
        }
    }

    private func makeHostedWindow(
        rootView: UIView,
        frame: CGRect = CGRect(x: 0, y: 0, width: 390, height: 844)
    ) -> (UIWindow, SheetHostViewController) {
        let window = UIWindow(frame: frame)
        let vc = SheetHostViewController()
        vc.view.frame = frame
        rootView.frame = vc.view.bounds
        vc.view.addSubview(rootView)
        window.rootViewController = vc
        window.makeKeyAndVisible()
        window.layoutIfNeeded()
        return (window, vc)
    }

    private func makeStockHostedWindow(
        rootView: UIView,
        frame: CGRect = CGRect(x: 0, y: 0, width: 390, height: 844)
    ) -> (UIWindow, UIViewController) {
        let window = UIWindow(frame: frame)
        let vc = UIViewController()
        vc.view.frame = frame
        rootView.frame = vc.view.bounds
        vc.view.addSubview(rootView)
        window.rootViewController = vc
        window.makeKeyAndVisible()
        window.layoutIfNeeded()
        return (window, vc)
    }

    private func pumpRunLoop(seconds: TimeInterval = 0.02) {
        CATransaction.flush()
        RunLoop.main.run(until: Date().addingTimeInterval(seconds))
        CATransaction.flush()
    }

    private func sentEvents(in engine: FakeEngine) -> [Event] {
        engine.sent.compactMap { msg in
            if case let .event(ev) = msg { return ev }
            return nil
        }
    }

    // MARK: - 1. Real Stack Selection

    func testStackSelectsActiveScreenByRouteIdAndKeepsInactiveScreensHiddenAcrossUpdates() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let stackBinding = Binding(generation: 1, events: eventMask(StackEvents.onBackBlocked, StackEvents.onTransition))
        let screenBinding = Binding(generation: 1, events: eventMask(ScreenEvents.onBackBlocked))

        // Stack (id 1) with 3 child screens: home (2), detail (3), settings (4); activeId = "detail".
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 5, parent: nil,
                    props: [1: .string("detail"), 2: .bool(true)],
                    binding: stackBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 6, parent: 1,
                    props: [1: .string("Home"), 3: .bool(true), 4: .string("home")],
                    binding: screenBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 6, parent: 1,
                    props: [1: .string("Detail"), 3: .bool(true), 4: .string("detail")],
                    binding: screenBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 4, kind: 6, parent: 1,
                    props: [1: .string("Settings"), 3: .bool(true), 4: .string("settings")],
                    binding: screenBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
            ]
        )))

        let stack = try XCTUnwrap(replay.node(1)?.view as? PerigeeStackView)
        let home = try XCTUnwrap(replay.node(2)?.view as? PerigeeScreenView)
        let detail = try XCTUnwrap(replay.node(3)?.view as? PerigeeScreenView)
        let settings = try XCTUnwrap(replay.node(4)?.view as? PerigeeScreenView)

        XCTAssertTrue(stack.activeChildView === detail)
        XCTAssertTrue(home.isHidden)
        XCTAssertTrue(home.accessibilityElementsHidden)
        XCTAssertFalse(detail.isHidden)
        XCTAssertFalse(detail.accessibilityElementsHidden)
        XCTAssertTrue(settings.isHidden)
        XCTAssertTrue(settings.accessibilityElementsHidden)

        // Updating an inactive screen's props must NOT un-hide it!
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [
                .set(id: 2, props: [1: .string("Home Updated")]),
            ]
        )))
        XCTAssertTrue(home.isHidden, "updating inactive screen must not un-hide it")
        XCTAssertFalse(detail.isHidden)
        XCTAssertTrue(settings.isHidden)

        // Switching activeId to "settings" shows settings and hides detail.
        replay.deliver(.batch(Batch(
            target: target,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [
                .set(id: 1, props: [1: .string("settings")]),
            ]
        )))
        XCTAssertTrue(stack.activeChildView === settings)
        XCTAssertTrue(home.isHidden)
        XCTAssertTrue(detail.isHidden)
        XCTAssertFalse(settings.isHidden)

        // Resetting activeId falls back to the top (last) child.
        replay.deliver(.batch(Batch(
            target: target,
            base: 3,
            revision: 4,
            environment: 1,
            ops: [
                .reset(id: 1, prop: 1),
            ]
        )))
        XCTAssertTrue(stack.activeChildView === settings)
    }

    // MARK: - 2. Swipe-Back Tokens, UI Back Controls & Lifecycle

    func testStackUIBackControlsAndBlockedDismissal() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let stackBinding = Binding(generation: 1, events: eventMask(StackEvents.onBackBlocked, StackEvents.onTransition))
        let screenBinding = Binding(generation: 1, events: eventMask(ScreenEvents.onBackBlocked))

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 5, parent: nil,
                    props: [1: .string("detail"), 2: .bool(true)],
                    binding: stackBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 6, parent: 1,
                    props: [1: .string("Home"), 3: .bool(true), 4: .string("home")],
                    binding: screenBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 6, parent: 1,
                    props: [1: .string("Detail"), 3: .bool(true), 4: .string("detail")],
                    binding: screenBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
            ]
        )))

        let home = try XCTUnwrap(replay.node(2)?.view as? PerigeeScreenView)
        let detail = try XCTUnwrap(replay.node(3)?.view as? PerigeeScreenView)

        // Root screen has NO back button; pushed detail screen HAS a real UIBarButtonItem back control.
        XCTAssertFalse(home.showsBackButton)
        XCTAssertNil(home.backButtonItem)
        XCTAssertTrue(detail.showsBackButton)
        let backItem = try XCTUnwrap(detail.backButtonItem)
        XCTAssertTrue(detail.navigationBar.topItem?.leftBarButtonItem === backItem)

        // Tapping the UI back button emits balanced begin + commit on the stack.
        engine.sent.removeAll()
        XCTAssertTrue(detail.triggerBack())
        let backEvents = sentEvents(in: engine)
        XCTAssertEqual(backEvents.count, 2)
        XCTAssertEqual(backEvents[0].node, 1)
        XCTAssertEqual(backEvents[0].event, StackEvents.onTransition)
        XCTAssertEqual(backEvents[0].payload[1], .whole(1))
        XCTAssertEqual(backEvents[0].payload[2], .choice(StackOnTransitionPhase.begin.rawValue))
        XCTAssertEqual(backEvents[1].node, 1)
        XCTAssertEqual(backEvents[1].event, StackEvents.onTransition)
        XCTAssertEqual(backEvents[1].payload[1], .whole(1))
        XCTAssertEqual(backEvents[1].payload[2], .choice(StackOnTransitionPhase.commit.rawValue))

        // Block dismissal on the active Screen (while Stack.canDismiss remains true):
        // UI back emits BOTH Screen.onBackBlocked and Stack.onBackBlocked, with NO transition token.
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [
                .set(id: 3, props: [3: .bool(false)]),
            ]
        )))
        engine.sent.removeAll()
        XCTAssertFalse(detail.triggerBack())
        let blockedEvents = sentEvents(in: engine)
        XCTAssertEqual(blockedEvents.count, 2)
        XCTAssertEqual(blockedEvents[0].node, 3)
        XCTAssertEqual(blockedEvents[0].event, ScreenEvents.onBackBlocked)
        XCTAssertEqual(blockedEvents[1].node, 1)
        XCTAssertEqual(blockedEvents[1].event, StackEvents.onBackBlocked)
    }

    func testSwipeBackGestureBeginCommitCancelBlockedAndRTL() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0, rtl: false))

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let stackBinding = Binding(generation: 1, events: eventMask(StackEvents.onBackBlocked, StackEvents.onTransition))
        let screenBinding = Binding(generation: 1, events: eventMask(ScreenEvents.onBackBlocked))

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 5, parent: nil,
                    props: [1: .string("detail"), 2: .bool(true)],
                    binding: stackBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 6, parent: 1,
                    props: [1: .string("Home"), 3: .bool(true), 4: .string("home")],
                    binding: screenBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 6, parent: 1,
                    props: [1: .string("Detail"), 3: .bool(true), 4: .string("detail")],
                    binding: screenBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
            ]
        )))

        let stack = try XCTUnwrap(replay.node(1)?.view as? PerigeeStackView)
        let home = try XCTUnwrap(replay.node(2)?.view as? PerigeeScreenView)
        let detail = try XCTUnwrap(replay.node(3)?.view as? PerigeeScreenView)
        XCTAssertEqual(stack.swipeBackGestureRecognizer.edges, .left)
        XCTAssertTrue(stack.swipeBackGestureRecognizer.isEnabled)

        // 1. Interactive swipe past threshold commits token 1.
        engine.sent.removeAll()
        stack.handleSwipeBack(state: .began, translationX: 0, velocityX: 0)
        XCTAssertFalse(home.isHidden, "previous screen should be revealed underneath during swipe-back")
        stack.handleSwipeBack(state: .changed, translationX: 200, velocityX: 120)
        XCTAssertGreaterThan(detail.transform.tx, 0)
        stack.handleSwipeBack(state: .ended, translationX: 220, velocityX: 100)
        XCTAssertEqual(detail.transform, .identity)

        let commitEvents = sentEvents(in: engine)
        XCTAssertEqual(commitEvents.map(\.event), [StackEvents.onTransition, StackEvents.onTransition])
        XCTAssertEqual(commitEvents[0].payload[1], .whole(1))
        XCTAssertEqual(commitEvents[0].payload[2], .choice(StackOnTransitionPhase.begin.rawValue))
        XCTAssertEqual(commitEvents[1].payload[1], .whole(1))
        XCTAssertEqual(commitEvents[1].payload[2], .choice(StackOnTransitionPhase.commit.rawValue))

        // 2. Interactive swipe below threshold cancels token 2 and re-hides previous screen.
        engine.sent.removeAll()
        stack.handleSwipeBack(state: .began, translationX: 0, velocityX: 0)
        stack.handleSwipeBack(state: .changed, translationX: 40, velocityX: 20)
        stack.handleSwipeBack(state: .ended, translationX: 40, velocityX: 10)
        XCTAssertEqual(detail.transform, .identity)
        XCTAssertTrue(home.isHidden)

        let cancelEvents = sentEvents(in: engine)
        XCTAssertEqual(cancelEvents.map(\.event), [StackEvents.onTransition, StackEvents.onTransition])
        XCTAssertEqual(cancelEvents[0].payload[1], .whole(2))
        XCTAssertEqual(cancelEvents[0].payload[2], .choice(StackOnTransitionPhase.begin.rawValue))
        XCTAssertEqual(cancelEvents[1].payload[1], .whole(2))
        XCTAssertEqual(cancelEvents[1].payload[2], .choice(StackOnTransitionPhase.cancel.rawValue))

        // 3. RTL flips swipe edge to .right and negative translation commits token 3.
        replay.offer(environment: makeEnvironment(width: 390, height: 844, density: 1.0, rtl: true))
        replay.deliver(.batch(Batch(target: target, base: 1, revision: 2, environment: 2, ops: [])))
        XCTAssertEqual(stack.swipeBackGestureRecognizer.edges, .right)

        engine.sent.removeAll()
        stack.handleSwipeBack(state: .began, translationX: 0, velocityX: 0)
        stack.handleSwipeBack(state: .changed, translationX: -200, velocityX: -100)
        XCTAssertLessThan(detail.transform.tx, 0)
        stack.handleSwipeBack(state: .ended, translationX: -220, velocityX: -120)
        let rtlEvents = sentEvents(in: engine)
        XCTAssertEqual(rtlEvents[0].payload[1], .whole(3))
        XCTAssertEqual(rtlEvents[0].payload[2], .choice(StackOnTransitionPhase.begin.rawValue))
        XCTAssertEqual(rtlEvents[1].payload[1], .whole(3))
        XCTAssertEqual(rtlEvents[1].payload[2], .choice(StackOnTransitionPhase.commit.rawValue))

        // 4. Blocking stack emits onBackBlocked on swipe begin without moving screen.
        replay.deliver(.batch(Batch(
            target: target,
            base: 2,
            revision: 3,
            environment: 2,
            ops: [.set(id: 1, props: [2: .bool(false)])]
        )))
        engine.sent.removeAll()
        stack.handleSwipeBack(state: .began, translationX: 0, velocityX: 0)
        stack.handleSwipeBack(state: .changed, translationX: -150, velocityX: -100)
        XCTAssertEqual(detail.transform, .identity)
        let blocked = sentEvents(in: engine)
        XCTAssertEqual(blocked.map(\.event), [StackEvents.onBackBlocked])
    }

    func testStackTokenCancellationOnRouteChangeRebindDetachReconnectAndRemove() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))

        let target1 = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let stackBinding1 = Binding(generation: 1, events: eventMask(StackEvents.onBackBlocked, StackEvents.onTransition))
        let screenBinding1 = Binding(generation: 1, events: eventMask(ScreenEvents.onBackBlocked))

        replay.deliver(.snapshot(Snapshot(
            target: target1,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 5, parent: nil,
                    props: [1: .string("detail"), 2: .bool(true)],
                    binding: stackBinding1,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 6, parent: 1,
                    props: [1: .string("Home"), 3: .bool(true), 4: .string("home")],
                    binding: screenBinding1,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 6, parent: 1,
                    props: [1: .string("Detail"), 3: .bool(true), 4: .string("detail")],
                    binding: screenBinding1,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
            ]
        )))

        let stack = try XCTUnwrap(replay.node(1)?.view as? PerigeeStackView)

        // 1. Route change while token 1 is active cancels token 1.
        engine.sent.removeAll()
        XCTAssertEqual(stack.beginBackTransition(), 1)
        replay.deliver(.batch(Batch(
            target: target1,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [.set(id: 1, props: [1: .string("home")])]
        )))
        let routeCancelEvents = sentEvents(in: engine)
        XCTAssertEqual(routeCancelEvents.count, 2)
        XCTAssertEqual(routeCancelEvents[1].payload[1], .whole(1))
        XCTAssertEqual(routeCancelEvents[1].payload[2], .choice(StackOnTransitionPhase.cancel.rawValue))

        // Switch back to "detail" and test Op.Bind (reset) cancels token 2 using new generation 2.
        replay.deliver(.batch(Batch(
            target: target1,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [.set(id: 1, props: [1: .string("detail")])]
        )))
        engine.sent.removeAll()
        XCTAssertEqual(stack.beginBackTransition(), 2)
        let stackBinding2 = Binding(generation: 2, events: eventMask(StackEvents.onBackBlocked, StackEvents.onTransition))
        replay.deliver(.batch(Batch(
            target: target1,
            base: 3,
            revision: 4,
            environment: 1,
            ops: [.bind(id: 1, binding: stackBinding2)]
        )))
        let rebindEvents = sentEvents(in: engine)
        XCTAssertEqual(rebindEvents.count, 2)
        XCTAssertEqual(rebindEvents[1].bindingGeneration, 2)
        XCTAssertEqual(rebindEvents[1].payload[1], .whole(2))
        XCTAssertEqual(rebindEvents[1].payload[2], .choice(StackOnTransitionPhase.cancel.rawValue))

        // 3. Detach while token 3 is active emits cancel BEFORE Control.detach.
        engine.sent.removeAll()
        XCTAssertEqual(stack.beginBackTransition(), 3)
        replay.detach()
        let cancelIdx = engine.sent.lastIndex { msg in
            if case let .event(ev) = msg {
                return ev.event == StackEvents.onTransition
                    && ev.payload[1] == .whole(3)
                    && ev.payload[2] == .choice(StackOnTransitionPhase.cancel.rawValue)
            }
            return false
        }
        let detachIdx = engine.sent.lastIndex { msg in
            if case let .control(c) = msg { return c.kind == .detach }
            return false
        }
        XCTAssertNotNil(cancelIdx)
        XCTAssertNotNil(detachIdx)
        if let cancelIdx, let detachIdx {
            XCTAssertLessThan(cancelIdx, detachIdx)
        }

        // 4. Reconnect with orphaned pendingToken = 7 emits cancel(7) and advances nextToken to 8.
        engine.sent.removeAll()
        let replay2 = try SurfaceReplay(engine: engine, registry: registry)
        replay2.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))
        let target2 = Target(surface: 1, mountGeneration: 1, attachment: 2)
        replay2.deliver(.snapshot(Snapshot(
            target: target2,
            revision: 5,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 5, parent: nil,
                    props: [1: .string("detail"), 2: .bool(true), 3: .whole(7)],
                    binding: stackBinding2,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 6, parent: 1,
                    props: [1: .string("Home"), 3: .bool(true), 4: .string("home")],
                    binding: screenBinding1,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 6, parent: 1,
                    props: [1: .string("Detail"), 3: .bool(true), 4: .string("detail")],
                    binding: screenBinding1,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
            ]
        )))
        let reconnectEvents = sentEvents(in: engine)
        XCTAssertEqual(reconnectEvents.count, 1)
        XCTAssertEqual(reconnectEvents[0].payload[1], .whole(7))
        XCTAssertEqual(reconnectEvents[0].payload[2], .choice(StackOnTransitionPhase.cancel.rawValue))

        // Next gesture allocates token 8, and Op.Remove cancels it cleanly.
        let stack2 = try XCTUnwrap(replay2.node(1)?.view as? PerigeeStackView)
        engine.sent.removeAll()
        XCTAssertEqual(stack2.beginBackTransition(), 8)
        replay2.deliver(.batch(Batch(
            target: target2,
            base: 5,
            revision: 6,
            environment: 1,
            ops: [.remove(id: 1)]
        )))
        let removeEvents = sentEvents(in: engine)
        XCTAssertEqual(removeEvents.count, 2)
        XCTAssertEqual(removeEvents[1].payload[1], .whole(8))
        XCTAssertEqual(removeEvents[1].payload[2], .choice(StackOnTransitionPhase.cancel.rawValue))
        replay2.detach()
    }

    // MARK: - 3. Real Modal Sheets: Detents, Dismissal Blocking & Lifecycle

    func testRealModalSheetPresentationDetentsBlockingAndLifecycle() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let rootView = UIView()
        let (window, hostVC) = makeHostedWindow(rootView: rootView)
        defer { window.isHidden = true }

        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: rootView)
        replay.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let sheetBinding = Binding(generation: 1, events: eventMask(SheetEvents.onDismiss, SheetEvents.onBackBlocked))

        // Start closed (open = false).
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 8, parent: nil,
                    props: [1: .bool(false), 2: .choice(SheetDetent.medium.rawValue), 3: .bool(true)],
                    binding: sheetBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 320), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 3, parent: 1,
                    props: [1: .string("Confirm")],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(x: 20, y: 20, width: 350, height: 220), content: nil
                ),
            ]
        )))
        pumpRunLoop()

        let sheet = try XCTUnwrap(replay.node(1)?.view as? PerigeeSheetView)
        let childBtn = try XCTUnwrap(replay.node(2)?.view as? PerigeeButtonView)
        XCTAssertNil(hostVC.presentedViewController)
        XCTAssertFalse(sheet.isPresented)

        // Open sheet at .medium detent -> real UIViewController presented with UISheetPresentationController!
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [.set(id: 1, props: [1: .bool(true)])]
        )))
        pumpRunLoop()

        let presentedVC = try XCTUnwrap(hostVC.presentedViewController)
        let sheetController = try XCTUnwrap(presentedVC.sheetPresentationController)
        XCTAssertTrue(sheet.isPresented)
        XCTAssertTrue(presentedVC === sheet.presentedController)
        XCTAssertEqual(sheetController.selectedDetentIdentifier, .medium)
        XCTAssertFalse(presentedVC.isModalInPresentation)
        XCTAssertTrue(childBtn.isDescendant(of: presentedVC.view), "Sheet child views must be hosted inside the presented modal VC")

        // Live detent update: .large, then .fit (measured from child maxY = 240).
        replay.deliver(.batch(Batch(
            target: target,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [.set(id: 1, props: [2: .choice(SheetDetent.large.rawValue)])]
        )))
        XCTAssertEqual(sheetController.selectedDetentIdentifier, .large)

        replay.deliver(.batch(Batch(
            target: target,
            base: 3,
            revision: 4,
            environment: 1,
            ops: [.set(id: 1, props: [2: .choice(SheetDetent.fit.rawValue)])]
        )))
        XCTAssertEqual(sheetController.selectedDetentIdentifier, PerigeeSheetView.fitDetentIdentifier)
        XCTAssertEqual(sheet.measuredFitHeight(maximumDetentValue: 700), 240, accuracy: 0.5)

        // Block dismissal: sets isModalInPresentation = true, blocks interactive attempts and emits onBackBlocked.
        replay.deliver(.batch(Batch(
            target: target,
            base: 4,
            revision: 5,
            environment: 1,
            ops: [.set(id: 1, props: [3: .bool(false)])]
        )))
        XCTAssertTrue(presentedVC.isModalInPresentation)

        engine.sent.removeAll()
        sheet.presentationControllerDidAttemptToDismiss(sheetController)
        XCTAssertEqual(sentEvents(in: engine).map(\.event), [SheetEvents.onBackBlocked])
        XCTAssertFalse(sheet.presentationControllerShouldDismiss(sheetController))
        XCTAssertEqual(sentEvents(in: engine).map(\.event), [SheetEvents.onBackBlocked, SheetEvents.onBackBlocked])
        XCTAssertFalse(sheet.attemptDismiss())
        XCTAssertTrue(sheet.isPresented)
        XCTAssertNotNil(hostVC.presentedViewController)

        // Unblock dismissal and simulate user swipe-down dismissal -> emits onDismiss once.
        replay.deliver(.batch(Batch(
            target: target,
            base: 5,
            revision: 6,
            environment: 1,
            ops: [.set(id: 1, props: [3: .bool(true)])]
        )))
        XCTAssertFalse(presentedVC.isModalInPresentation)
        XCTAssertTrue(sheet.presentationControllerShouldDismiss(sheetController))

        engine.sent.removeAll()
        hostVC.simulateInteractiveUserDismiss(for: sheet)
        XCTAssertEqual(sentEvents(in: engine).map(\.event), [SheetEvents.onDismiss])
        XCTAssertFalse(sheet.isPresented)
        XCTAssertNil(hostVC.presentedViewController)

        // Unrelated batch while engine hasn't yet flipped open=false must NOT re-present the sheet!
        replay.deliver(.batch(Batch(
            target: target,
            base: 6,
            revision: 7,
            environment: 1,
            ops: [.set(id: 2, props: [1: .string("Confirm Again")])]
        )))
        pumpRunLoop()
        XCTAssertNil(hostVC.presentedViewController)

        // Engine closes (open = false), then re-opens (open = true).
        replay.deliver(.batch(Batch(
            target: target,
            base: 7,
            revision: 8,
            environment: 1,
            ops: [.set(id: 1, props: [1: .bool(false)])]
        )))
        replay.deliver(.batch(Batch(
            target: target,
            base: 8,
            revision: 9,
            environment: 1,
            ops: [.set(id: 1, props: [1: .bool(true)])]
        )))
        pumpRunLoop()
        XCTAssertNotNil(hostVC.presentedViewController)
        XCTAssertTrue(sheet.isPresented)

        // Programmatic close (open = false) dismisses modal WITHOUT emitting a spurious onDismiss!
        engine.sent.removeAll()
        replay.deliver(.batch(Batch(
            target: target,
            base: 9,
            revision: 10,
            environment: 1,
            ops: [.set(id: 1, props: [1: .bool(false)])]
        )))
        pumpRunLoop()
        XCTAssertNil(hostVC.presentedViewController)
        XCTAssertFalse(sheet.isPresented)
        XCTAssertTrue(sentEvents(in: engine).isEmpty)

        // Re-open, then detach surface -> cleans up modal with no spurious onDismiss!
        replay.deliver(.batch(Batch(
            target: target,
            base: 10,
            revision: 11,
            environment: 1,
            ops: [.set(id: 1, props: [1: .bool(true)])]
        )))
        pumpRunLoop()
        XCTAssertNotNil(hostVC.presentedViewController)
        engine.sent.removeAll()
        replay.detach()
        pumpRunLoop()
        XCTAssertNil(hostVC.presentedViewController)
        XCTAssertTrue(sentEvents(in: engine).isEmpty)
    }

    func testSheetDefersPresentationUntilAttachedToWindow() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let rootView = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: rootView)
        replay.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 8, parent: nil,
                    props: [1: .bool(true), 2: .choice(SheetDetent.medium.rawValue), 3: .bool(true)],
                    binding: Binding(generation: 1, events: eventMask(SheetEvents.onDismiss, SheetEvents.onBackBlocked)),
                    rect: PxRect(x: 0, y: 0, width: 390, height: 320), content: nil
                ),
            ]
        )))

        let sheet = try XCTUnwrap(replay.node(1)?.view as? PerigeeSheetView)
        XCTAssertFalse(sheet.isPresented)

        // Attaching rootView to a live UIWindow triggers didMoveToWindow and presents the modal sheet!
        let (window, hostVC) = makeHostedWindow(rootView: rootView)
        defer { window.isHidden = true }
        pumpRunLoop()

        XCTAssertTrue(sheet.isPresented)
        XCTAssertNotNil(hostVC.presentedViewController)
        replay.detach()
        pumpRunLoop()
        XCTAssertNil(hostVC.presentedViewController)
    }

    // MARK: - 4. Tabs Selection

    func testTabsSelectionDelimiterParsingAndChildVisibility() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let tabsBinding = Binding(generation: 1, events: eventMask(TabsEvents.onSelect))

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 7, parent: nil,
                    props: [1: .string("Search"), 2: .string("Home, Feed|Search|Profile")],
                    binding: tabsBinding,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 6, parent: 1,
                    props: [1: .string("Home"), 4: .string("Home, Feed")],
                    binding: .none,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 795), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 6, parent: 1,
                    props: [1: .string("Search"), 4: .string("Search")],
                    binding: .none,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 795), content: nil
                ),
                NodeRecord(
                    id: 4, kind: 6, parent: 1,
                    props: [1: .string("Profile"), 4: .string("Profile")],
                    binding: .none,
                    rect: PxRect(x: 0, y: 0, width: 390, height: 795), content: nil
                ),
            ]
        )))

        let tabs = try XCTUnwrap(replay.node(1)?.view as? PerigeeTabsView)
        let tab0 = try XCTUnwrap(replay.node(2)?.view as? PerigeeScreenView)
        let tab1 = try XCTUnwrap(replay.node(3)?.view as? PerigeeScreenView)
        let tab2 = try XCTUnwrap(replay.node(4)?.view as? PerigeeScreenView)

        // Pipe delimiter preserves comma inside "Home, Feed".
        XCTAssertEqual(tabs.tabBar.items?.map(\.title), ["Home, Feed", "Search", "Profile"])
        XCTAssertEqual(tabs.tabBar.selectedItem?.title, "Search")
        XCTAssertTrue(tab0.isHidden)
        XCTAssertFalse(tab1.isHidden)
        XCTAssertTrue(tab2.isHidden)

        // Selection-only update reuses existing UITabBarItem instances and switches visible child.
        let originalItems = try XCTUnwrap(tabs.tabBar.items)
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [.set(id: 1, props: [1: .string("Profile")])]
        )))
        XCTAssertEqual(tabs.tabBar.selectedItem?.title, "Profile")
        XCTAssertTrue(tabs.tabBar.items?[0] === originalItems[0], "selection-only update should reuse UITabBarItem instances")
        XCTAssertTrue(tab0.isHidden)
        XCTAssertTrue(tab1.isHidden)
        XCTAssertFalse(tab2.isHidden)

        // Tapping a tab item via UITabBarDelegate emits onSelect with the exact tab key.
        engine.sent.removeAll()
        tabs.tabBar(tabs.tabBar, didSelect: originalItems[0])
        let events = sentEvents(in: engine)
        XCTAssertEqual(events.count, 1)
        XCTAssertEqual(events[0].event, TabsEvents.onSelect)
        XCTAssertEqual(events[0].payload[1], .string("Home, Feed"))
    }

    // MARK: - 5. RTL Once & Retained View Refresh (Scale / Font / RTL / Parent Size)

    func testRTLMirrorsOnceAcrossNestedContainersAndRefreshesOnToggle() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(width: 800, height: 1600, density: 2.0, rtl: true))

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                // Root container: 0, 0, 800x1600
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [:], binding: .none,
                    rect: PxRect(x: 0, y: 0, width: 800, height: 1600), content: nil
                ),
                // Child container inside root: start=40, top=100, 200x120
                // RTL x = 800 - 40 - 200 = 560 px -> 280 pt
                NodeRecord(
                    id: 2, kind: 1, parent: 1,
                    props: [:], binding: .none,
                    rect: PxRect(x: 40, y: 100, width: 200, height: 120), content: nil
                ),
                // Grandchild button inside child container: start=16, top=20, 60x88
                // RTL x inside parent (200px) = 200 - 16 - 60 = 124 px -> 62 pt
                NodeRecord(
                    id: 3, kind: 3, parent: 2,
                    props: [1: .string("Go")], binding: Binding(generation: 1, events: 1),
                    rect: PxRect(x: 16, y: 20, width: 60, height: 88), content: nil
                ),
            ]
        )))

        let rootBox = try XCTUnwrap(replay.node(1)?.view)
        let childBox = try XCTUnwrap(replay.node(2)?.view)
        let grandchildBtn = try XCTUnwrap(replay.node(3)?.view)

        XCTAssertEqual(rootBox.frame, CGRect(x: 0, y: 0, width: 400, height: 800))
        XCTAssertEqual(childBox.frame, CGRect(x: 280, y: 50, width: 100, height: 60))
        XCTAssertEqual(grandchildBtn.frame, CGRect(x: 62, y: 10, width: 30, height: 44))

        // Flip RTL -> LTR with empty batch (0 ops): frames immediately un-mirror!
        replay.offer(environment: makeEnvironment(width: 800, height: 1600, density: 2.0, rtl: false))
        replay.deliver(.batch(Batch(target: target, base: 1, revision: 2, environment: 2, ops: [])))

        XCTAssertEqual(childBox.frame, CGRect(x: 20, y: 50, width: 100, height: 60))
        XCTAssertEqual(grandchildBtn.frame, CGRect(x: 8, y: 10, width: 30, height: 44))

        // Flip LTR -> RTL with empty batch (0 ops): frames mirror cleanly again!
        replay.offer(environment: makeEnvironment(width: 800, height: 1600, density: 2.0, rtl: true))
        replay.deliver(.batch(Batch(target: target, base: 2, revision: 3, environment: 3, ops: [])))

        XCTAssertEqual(childBox.frame, CGRect(x: 280, y: 50, width: 100, height: 60))
        XCTAssertEqual(grandchildBtn.frame, CGRect(x: 62, y: 10, width: 30, height: 44))
    }

    func testRetainedViewsRefreshOnScaleFontAndParentSizeChanges() throws {
        let port = TextKit2Port()
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let replay = try SurfaceReplay(engine: engine, registry: registry)

        let env1 = makeEnvironment(width: 800, height: 1600, density: 2.0, fontScale: 1.0, fontRevision: 1, rtl: true)
        replay.attach(environment: env1, palette: .defaultLight, textPort: port)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                // Narrower root node (width 600 inside env width 800) at start=40 -> RTL x = 800 - 40 - 600 = 160px (80pt)
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [:], binding: .none,
                    rect: PxRect(x: 40, y: 0, width: 600, height: 400), content: nil
                ),
                // Text child inside parent 1: start=20, width=200 -> RTL x = 600 - 20 - 200 = 380px (190pt)
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("Hello World")], binding: .none,
                    rect: PxRect(x: 20, y: 20, width: 200, height: 60), content: nil
                ),
                // Scroll child with content size 600x1200 -> 300x600pt at 2x
                NodeRecord(
                    id: 3, kind: 4, parent: 1,
                    props: [:], binding: .none,
                    rect: PxRect(x: 0, y: 100, width: 600, height: 300),
                    content: PxSize(width: 600, height: 1200)
                ),
            ]
        )))

        let rootNodeView = try XCTUnwrap(replay.node(1)?.view)
        let textView = try XCTUnwrap(replay.node(2)?.view as? PerigeeTextView)
        let scrollView = try XCTUnwrap(replay.node(3)?.view as? UIScrollView)

        XCTAssertEqual(rootNodeView.frame, CGRect(x: 80, y: 0, width: 300, height: 200))
        XCTAssertEqual(textView.frame, CGRect(x: 190, y: 10, width: 100, height: 30))
        XCTAssertEqual(scrollView.contentSize, CGSize(width: 300, height: 600))

        // 1. Scale change (2.0 -> 4.0) with empty batch refreshes frames & scroll contentSize!
        let env2 = makeEnvironment(width: 800, height: 1600, density: 4.0, fontScale: 1.0, fontRevision: 1, rtl: true)
        replay.offer(environment: env2, palette: .defaultLight, textPort: port)
        replay.deliver(.batch(Batch(target: target, base: 1, revision: 2, environment: 2, ops: [])))

        XCTAssertEqual(rootNodeView.frame, CGRect(x: 40, y: 0, width: 150, height: 100))
        XCTAssertEqual(textView.frame, CGRect(x: 95, y: 5, width: 50, height: 15))
        XCTAssertEqual(scrollView.contentSize, CGSize(width: 150, height: 300))

        // 2. Font scale change (1.0 -> 1.5) with empty batch refreshes retained PerigeeTextView!
        textView.resetDiagnostics()
        let env3 = makeEnvironment(width: 800, height: 1600, density: 4.0, fontScale: 1.5, fontRevision: 2, rtl: true)
        replay.offer(environment: env3, palette: .defaultLight, textPort: port)
        replay.deliver(.batch(Batch(target: target, base: 2, revision: 3, environment: 3, ops: [])))
        XCTAssertEqual(textView.displayInvalidateCount, 1, "font change must refresh retained text view")

        // 3. Root environment width change (800 -> 1000) with empty batch updates root node's RTL x!
        // RTL x = 1000 - 40 - 600 = 360px / 4.0 = 90pt
        let env4 = makeEnvironment(width: 1000, height: 1600, density: 4.0, fontScale: 1.5, fontRevision: 2, rtl: true)
        replay.offer(environment: env4, palette: .defaultLight, textPort: port)
        replay.deliver(.batch(Batch(target: target, base: 3, revision: 4, environment: 4, ops: [])))
        XCTAssertEqual(rootNodeView.frame, CGRect(x: 90, y: 0, width: 150, height: 100))

        // 4. Non-root parent node resizes (width 600 -> 800) while child #2 receives NO Op:
        // Child #2's RTL x must update from (600 - 20 - 200)/4 = 95pt to (800 - 20 - 200)/4 = 145pt!
        replay.deliver(.batch(Batch(
            target: target,
            base: 4,
            revision: 5,
            environment: 4,
            ops: [
                .place(id: 1, rect: PxRect(x: 40, y: 0, width: 800, height: 400), content: nil, measureRev: nil),
            ]
        )))
        XCTAssertEqual(textView.frame, CGRect(x: 145, y: 5, width: 50, height: 15))
    }

    // MARK: - 6. Respect Root Auto Layout

    func testNodeStoreAndSurfaceRendererRespectRootViewAutoLayout() throws {
        let hostContainer = UIView(frame: CGRect(x: 0, y: 0, width: 400, height: 800))
        let rootView = UIView()
        rootView.translatesAutoresizingMaskIntoConstraints = false
        hostContainer.addSubview(rootView)
        NSLayoutConstraint.activate([
            rootView.leadingAnchor.constraint(equalTo: hostContainer.leadingAnchor, constant: 12),
            rootView.trailingAnchor.constraint(equalTo: hostContainer.trailingAnchor, constant: -12),
            rootView.topAnchor.constraint(equalTo: hostContainer.topAnchor, constant: 20),
            rootView.bottomAnchor.constraint(equalTo: hostContainer.bottomAnchor, constant: -20),
        ])

        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: rootView)

        XCTAssertFalse(rootView.translatesAutoresizingMaskIntoConstraints, "UIKitNodeStore.init must not overwrite rootView.translatesAutoresizingMaskIntoConstraints")

        replay.attach(environment: makeEnvironment(width: 376, height: 760, density: 1.0))
        XCTAssertFalse(rootView.translatesAutoresizingMaskIntoConstraints, "SurfaceRenderer.start must preserve rootView Auto Layout")

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [:], binding: .none,
                    rect: PxRect(x: 0, y: 0, width: 376, height: 760), content: nil
                ),
            ]
        )))

        hostContainer.setNeedsLayout()
        hostContainer.layoutIfNeeded()

        XCTAssertFalse(rootView.translatesAutoresizingMaskIntoConstraints)
        XCTAssertEqual(rootView.frame, CGRect(x: 12, y: 20, width: 376, height: 760))
        let child = try XCTUnwrap(replay.node(1)?.view)
        XCTAssertTrue(child.translatesAutoresizingMaskIntoConstraints, "Perigee-managed child views still use direct Taffy frames")
        XCTAssertEqual(child.frame, CGRect(x: 0, y: 0, width: 376, height: 760))
    }

    // MARK: - 7. Isolation, Op.Remove Sheet Teardown & Palette-Only Zero-Relayout

    func testTwoStacksWithSameNodeIdKeepIsolatedBackControllers() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engineA = FakeEngine(components: allNavChoices())
        let engineB = FakeEngine(components: allNavChoices())
        let replayA = try SurfaceReplay(engine: engineA, registry: registry)
        let replayB = try SurfaceReplay(engine: engineB, registry: registry)
        replayA.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))
        replayB.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0))

        let stackBinding = Binding(generation: 1, events: eventMask(StackEvents.onBackBlocked, StackEvents.onTransition))
        let nodes = [
            NodeRecord(
                id: 1, kind: 5, parent: nil,
                props: [1: .string("detail"), 2: .bool(true)],
                binding: stackBinding,
                rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
            ),
            NodeRecord(
                id: 2, kind: 6, parent: 1,
                props: [1: .string("Home"), 4: .string("home")],
                binding: .none,
                rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
            ),
            NodeRecord(
                id: 3, kind: 6, parent: 1,
                props: [1: .string("Detail"), 4: .string("detail")],
                binding: .none,
                rect: PxRect(x: 0, y: 0, width: 390, height: 844), content: nil
            ),
        ]
        replayA.deliver(.snapshot(Snapshot(
            target: Target(surface: 1, mountGeneration: 1, attachment: 1),
            revision: 1, environment: 1, nodes: nodes
        )))
        replayB.deliver(.snapshot(Snapshot(
            target: Target(surface: 1, mountGeneration: 1, attachment: 1),
            revision: 1, environment: 1, nodes: nodes
        )))

        let stackA = try XCTUnwrap(replayA.node(1)?.view as? PerigeeStackView)
        let stackB = try XCTUnwrap(replayB.node(1)?.view as? PerigeeStackView)

        engineA.sent.removeAll()
        engineB.sent.removeAll()

        XCTAssertEqual(stackA.beginBackTransition(), 1)
        XCTAssertEqual(stackA.backController.activeToken, 1)
        XCTAssertNil(stackB.backController.activeToken)

        XCTAssertEqual(stackB.beginBackTransition(), 1)
        XCTAssertEqual(stackB.backController.activeToken, 1)

        // Detaching A cancels only A; B stays active!
        replayA.detach()
        XCTAssertNil(stackA.backController.activeToken)
        XCTAssertEqual(stackB.backController.activeToken, 1)
        XCTAssertEqual(sentEvents(in: engineA).count, 2)
        XCTAssertEqual(sentEvents(in: engineB).count, 1)

        replayB.detach()
        XCTAssertNil(stackB.backController.activeToken)
    }

    func testSheetOpRemoveAndPaletteOnlySwitch() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let rootView = UIView()
        let (window, hostVC) = makeHostedWindow(rootView: rootView)
        defer { window.isHidden = true }

        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: rootView)
        let lightEnv = makeEnvironment(width: 390, height: 844, density: 1.0, themeRevision: 1)
        replay.attach(environment: lightEnv, palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 8, parent: nil,
                    props: [1: .bool(true), 2: .choice(SheetDetent.medium.rawValue), 3: .bool(true)],
                    binding: Binding(generation: 1, events: eventMask(SheetEvents.onDismiss, SheetEvents.onBackBlocked)),
                    rect: PxRect(x: 0, y: 0, width: 390, height: 320), content: nil
                ),
            ]
        )))
        pumpRunLoop()

        let presentedVC = try XCTUnwrap(hostVC.presentedViewController)
        XCTAssertEqual(presentedVC.view.backgroundColor, UIKitPalette.defaultLight.surface)

        // Palette-only switch updates open modal sheet background with ZERO layout passes!
        replay.renderer.store.resetDiagnostics()
        let darkEnv = makeEnvironment(width: 390, height: 844, density: 1.0, themeRevision: 2)
        replay.offer(environment: darkEnv, palette: .defaultDark)
        replay.deliver(.batch(Batch(target: target, base: 1, revision: 2, environment: 2, ops: [])))
        XCTAssertEqual(replay.renderer.store.layoutApplyCount, 0)
        XCTAssertEqual(replay.renderer.store.appearanceOnlyCount, 1)
        XCTAssertEqual(presentedVC.view.backgroundColor, UIKitPalette.defaultDark.surface)

        // Op.Remove tears down open sheet cleanly without spurious onDismiss.
        engine.sent.removeAll()
        replay.deliver(.batch(Batch(target: target, base: 2, revision: 3, environment: 2, ops: [.remove(id: 1)])))
        pumpRunLoop()
        XCTAssertNil(hostVC.presentedViewController)
        XCTAssertTrue(sentEvents(in: engine).isEmpty)
    }

    func testSheetPresentsRealUIKitSheetPresentationControllerOnStockUIWindow() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: allNavChoices())
        let rootView = UIView()
        let (window, stockVC) = makeStockHostedWindow(rootView: rootView)
        defer { window.isHidden = true }

        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: rootView)
        replay.attach(environment: makeEnvironment(width: 390, height: 844, density: 1.0), palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 8, parent: nil,
                    props: [1: .bool(true), 2: .choice(SheetDetent.medium.rawValue), 3: .bool(false)],
                    binding: Binding(generation: 1, events: eventMask(SheetEvents.onDismiss, SheetEvents.onBackBlocked)),
                    rect: PxRect(x: 0, y: 0, width: 390, height: 320), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 3, parent: 1,
                    props: [1: .string("Save")],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(x: 20, y: 20, width: 350, height: 180), content: nil
                ),
            ]
        )))
        pumpRunLoop()

        // Verifies stock UIViewController.present creates a real UISheetPresentationController
        // with configured detents, modal blocking, and live hosted children.
        let presentedVC = try XCTUnwrap(stockVC.presentedViewController)
        let sheetController = try XCTUnwrap(presentedVC.sheetPresentationController)
        let childBtn = try XCTUnwrap(replay.node(2)?.view)
        XCTAssertEqual(sheetController.selectedDetentIdentifier, .medium)
        XCTAssertTrue(presentedVC.isModalInPresentation)
        XCTAssertTrue(childBtn.isDescendant(of: presentedVC.view))
        XCTAssertEqual(presentedVC.view.backgroundColor, UIKitPalette.defaultLight.surface)
    }
}
#endif
