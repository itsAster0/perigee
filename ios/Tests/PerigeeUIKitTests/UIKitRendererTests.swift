#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit
import XCTest
@testable import PerigeeUIKit

final class UIKitRendererTests: XCTestCase {
    private func sampleEnvironment(density: Float = 2.0) -> Environment {
        Environment(
            width: 800,
            height: 1600,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: density,
            fontScale: 1.0,
            locale: "en",
            rtl: false,
            contrast: .standard,
            reducedMotion: false,
            reducedTransparency: false,
            differentiateWithoutColor: false,
            fontRevision: 1,
            themeRevision: 1,
            metrics: Metrics(generation: 1, controls: ButtonUIKitBinding.defaultMetrics)
        )
    }

    func testDirectUIViewFramePlacementMatchesExactTaffyRectsAtScale() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
        ])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: sampleEnvironment(density: 2.0), palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [:], binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 800, height: 1600), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("Save"), 2: .choice(ButtonVariant.tonal.rawValue)],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(left: 40, top: 100, width: 320, height: 88), content: nil
                ),
            ]
        )))

        let rootNode = try XCTUnwrap(replay.node(1))
        let btnNode = try XCTUnwrap(replay.node(2))
        XCTAssertEqual(rootNode.view?.frame, CGRect(x: 0, y: 0, width: 400, height: 800))
        XCTAssertEqual(btnNode.view?.frame, CGRect(x: 20, y: 50, width: 160, height: 44))
        XCTAssertEqual(btnNode.view?.superview, rootNode.view)
    }

    func testLiveSelectDesignRetroSwitchAndInvalidOverrideRollback() throws {
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
            design: BuiltinsUIKitPlugin.design
        )
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
        ]
        let engine = FakeEngine(components: components)
        let port = TextKit2Port()
        let host = try SurfaceHost(engine: engine, textPort: port, registry: registry)

        let surroundings = UIKitSurroundings(
            environment: sampleEnvironment(density: 2.0),
            palette: .defaultLight,
            textPort: port
        )
        host.offer(surroundings)
        XCTAssertEqual(host.activeComponents.map(\.id), [
            "@perigee/uikit-view", "@perigee/uikit-button", "@perigee/uikit-text",
        ])

        let messageCount = engine.sent.count
        host.offer(UIKitSurroundings(environment: surroundings.environment, palette: .defaultDark, textPort: port))
        XCTAssertEqual(engine.sent.count, messageCount + 1, "Publish the environment even when paint is local")

        // Invalid override is rejected BEFORE touching the live surface.
        XCTAssertThrowsError(try host.selectDesign(design: nil, overrides: ["@perigee/button": "@nonexistent/btn"])) { err in
            XCTAssertTrue(err is RegistryError)
        }
        XCTAssertEqual(host.activeComponents.map(\.id), [
            "@perigee/uikit-view", "@perigee/uikit-button", "@perigee/uikit-text",
        ])

        // Live switch to retro design succeeds and prepares the engine.
        try host.selectDesign(design: RetroUIKitPlugin.design)
        XCTAssertEqual(host.activeDesign, RetroUIKitPlugin.design)
        XCTAssertEqual(host.activeComponents.map(\.id), [
            "@perigee/retro-view", "@perigee/retro-button", "@perigee/retro-text",
        ])
        XCTAssertEqual(engine.preparedDesigns.last?.0, RetroUIKitPlugin.design)

        guard case .surroundings(let update) = engine.sent.last else { return XCTFail("missing takeover environment") }
        XCTAssertEqual(update.environment.metrics.generation, 2)
        XCTAssertEqual(update.environment.metrics.controls["button.filled"],
                       host.activeComponents[1].metrics["button.filled"])

        // Simulate takeover failure when switching back to default design -> rolls back to retro!
        engine.attachErrorOnAttempt = 3 // attempt 1 = initial, 2 = retro, 3 = switch-back fails, 4 = rollback restores retro
        try host.selectDesign(design: BuiltinsUIKitPlugin.design)
        XCTAssertEqual(host.activeDesign, RetroUIKitPlugin.design)
        XCTAssertEqual(host.activeComponents.map(\.id), [
            "@perigee/retro-view", "@perigee/retro-button", "@perigee/retro-text",
        ])
        guard case .surroundings(let restored) = engine.sent.last else { return XCTFail("missing rollback") }
        XCTAssertEqual(restored.environment.metrics, update.environment.metrics)
        XCTAssertNil(host.problem)
        host.dispose()
    }

    func testLeavingAndReturningReachesTheEngineWithoutAnotherOfferFromTheApp() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view")])
        let host = try SurfaceHost(engine: engine, textPort: TextKit2Port(), registry: registry)
        defer { host.dispose() }
        func states() -> [AppState] {
            engine.sent.compactMap { message in
                guard case let .surroundings(update) = message else { return nil }
                return update.environment.appState
            }
        }
        let center = NotificationCenter.default
        host.offer(UIKitSurroundings(environment: sampleEnvironment(), palette: .defaultLight))
        XCTAssertEqual(states(), [.active])
        center.post(name: UIApplication.willResignActiveNotification, object: nil)
        center.post(name: UIApplication.didBecomeActiveNotification, object: nil)
        XCTAssertEqual(states(), [.active], "a system panel is no trip to the background")

        center.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
        center.post(name: UIApplication.didBecomeActiveNotification, object: nil)
        XCTAssertEqual(states(), [.active, .background, .active])

        // Detached, the host neither sends nor attaches again. The next offer has the state.
        host.detach()
        center.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
        XCTAssertNil(host.renderer)
        XCTAssertEqual(states().count, 3)
        host.offer(UIKitSurroundings(environment: sampleEnvironment(), palette: .defaultLight))
        XCTAssertEqual(states().last, .background)
    }

    func testClockFollowsTheLocaleAndIsReadAgainOnReturn() {
        XCTAssertFalse(AppStatus.uses24Hour(Locale(identifier: "en_US")))
        XCTAssertTrue(AppStatus.uses24Hour(Locale(identifier: "de_DE")))
        XCTAssertTrue(AppStatus.uses24Hour(Locale(identifier: "en_US@hours=h23")), "the user's own choice")

        let center = NotificationCenter()
        var clock = false
        var changes = 0
        let status = AppStatus(appState: .active, center: center, readClock: { clock })
        status.onChange = { changes += 1 }
        center.post(name: NSLocale.currentLocaleDidChangeNotification, object: nil)
        XCTAssertEqual(changes, 0)
        for name in [NSLocale.currentLocaleDidChangeNotification, UIApplication.didBecomeActiveNotification] {
            clock.toggle()
            center.post(name: name, object: nil)
            XCTAssertEqual(status.is24Hour, clock)
        }
        XCTAssertEqual(changes, 2)
        XCTAssertEqual(status.appState, .active)
    }

    func testDesignAndFailureStayLocalToOneWindow() throws {
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()], design: BuiltinsUIKitPlugin.design
        )
        let engine = FakeEngine(components: [ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button")])
        let first = try SurfaceHost(engine: engine, textPort: TextKit2Port(), registry: registry, surface: 1)
        let second = try SurfaceHost(engine: engine, textPort: TextKit2Port(), registry: registry, surface: 2)
        defer { first.dispose(); second.dispose() }
        let original = UIKitSurroundings(environment: sampleEnvironment(), palette: .defaultLight)
        first.offer(original)
        second.offer(original)
        let other = try XCTUnwrap(second.renderer)
        try first.selectDesign(design: RetroUIKitPlugin.design)
        XCTAssertEqual(first.currentMetricsGeneration, 2)
        XCTAssertEqual(second.currentMetricsGeneration, 1)
        XCTAssertEqual(second.activeDesign, BuiltinsUIKitPlugin.design)
        try first.selectDesign(design: BuiltinsUIKitPlugin.design)
        XCTAssertEqual(first.currentMetricsGeneration, 3)
        XCTAssertEqual(first.mount?.generation, 1)
        first.detach()
        engine.attachErrorOnAttempt = 5
        first.offer(original)
        XCTAssertNotNil(first.problem)
        XCTAssertTrue(other === second.renderer)
        XCTAssertNil(second.problem)
        XCTAssertEqual(second.mount?.surface, 2)
    }

    func testRealPresentationConfirmsOnlyCurrentUsableAttachment() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view")])
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 800))
        let controller = UIViewController()
        window.rootViewController = controller
        window.isHidden = false
        defer { window.isHidden = true }
        let presented = expectation(description: "usable frame")
        let host = try SurfaceHost(engine: engine, textPort: TextKit2Port(), registry: registry,
                                   rootView: controller.view, usableRoot: { view in
            guard !view.subviews.isEmpty else { return false }
            presented.fulfill()
            return true
        })
        defer { host.dispose() }
        let surroundings = UIKitSurroundings(environment: sampleEnvironment(), palette: .defaultLight)
        for revision in UInt64(1)...2 {
            host.offer(surroundings)
            let target = try XCTUnwrap(engine.listeners.last?.0)
            host.renderer?.deliverDecoded(.snapshot(Snapshot(
                target: target, revision: revision, environment: 1,
                nodes: [NodeRecord(id: 1, kind: 1, parent: nil, props: [:], binding: .none,
                                   rect: PxRect(x: 0, y: 0, width: 200, height: 200), content: nil)]
            )))
            XCTAssertEqual(host.presented, 0)
            if revision == 1 { host.detach() }
        }
        wait(for: [presented], timeout: 3)
        XCTAssertEqual(host.presented, 2)
        let confirmations = engine.sent.compactMap { message -> UInt64? in
            guard case let .control(c) = message, c.kind == .confirmHealthy else { return nil }
            return c.target.attachment
        }
        XCTAssertEqual(confirmations, [2])
    }

    func testAttachFailureReachesHostFallback() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine()
        engine.attachErrorOnAttempt = 1
        var problems: [SurfaceProblem] = []
        let host = try SurfaceHost(engine: engine, textPort: TextKit2Port(), registry: registry,
                                   onProblem: { problems.append($0) })
        host.offer(UIKitSurroundings(environment: sampleEnvironment(), palette: .defaultLight))
        XCTAssertEqual(problems.map(\.message), ["simulated takeover failure"])
        XCTAssertNil(host.mount)
        host.dispose()
    }

    func testOutsideBindingRecyclesViewsAndTakesEmitterOnlyUpdates() throws {
        final class PooledPad: UIKitComponentBinding {
            let codec = PadCodec.shared
            let id = "@test/pooled-pad"
            let design = "@test/design"
            let behaviors: [String] = []
            var made = 0
            var recycled = 0
            var emitterOnly = 0
            var updates = 0

            var recycleLimit: Int { 1 }

            func makeView(scope: UIKitNodeScope<PadProps>) -> UIView {
                made += 1
                return UIView()
            }

            func updateView(_ view: UIView, scope: UIKitNodeScope<PadProps>) {
                updates += 1
            }

            func recycleView(_ view: UIView) -> Bool {
                recycled += 1
                return true
            }

            func updateEmitter(_ view: UIView, scope: UIKitNodeScope<PadProps>) -> Bool {
                emitterOnly += 1
                return true
            }
        }

        let pad = PooledPad()
        let registry = try UIKitPlatformRegistry(plugins: [SinglePlugin { $0.component(pad) }])
        let engine = FakeEngine(components: [ComponentChoice(name: "@test/pad", control: pad.id)])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: sampleEnvironment(), palette: .defaultLight)
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let rect = PxRect(left: 0, top: 0, width: 100, height: 100)
        replay.deliver(.snapshot(Snapshot(
            target: target, revision: 1, environment: 1,
            nodes: [
                NodeRecord(id: 10, kind: 1, parent: nil, props: [:], binding: .none, rect: rect, content: nil),
                NodeRecord(id: 11, kind: 1, parent: nil, props: [:], binding: .none, rect: rect, content: nil),
            ]
        )))
        XCTAssertEqual(pad.made, 2)
        let originals = [try XCTUnwrap(replay.node(10)?.view), try XCTUnwrap(replay.node(11)?.view)]

        // Two removals fill a pool of one; the next creation reuses the kept view.
        replay.deliver(.batch(Batch(
            target: target, base: 1, revision: 2, environment: 1,
            ops: [.remove(id: 10), .remove(id: 11)]
        )))
        XCTAssertEqual(pad.recycled, 1)
        replay.deliver(.batch(Batch(
            target: target, base: 2, revision: 3, environment: 1,
            ops: [
                .create(id: 12, kind: 1),
                .insert(id: 12, parent: 0, index: 0),
                .place(id: 12, rect: rect, content: nil, measureRev: nil),
            ]
        )))
        XCTAssertEqual(pad.made, 2, "a pooled view is reused before a new one is made")
        let reused = try XCTUnwrap(replay.node(12)?.view)
        XCTAssertTrue(originals.contains { $0 === reused })

        // A handler change alone goes through the binding's emitter hook.
        let updatesBefore = pad.updates
        replay.deliver(.batch(Batch(
            target: target, base: 3, revision: 4, environment: 1,
            ops: [.bind(id: 12, binding: Binding(generation: 2, events: 1))]
        )))
        XCTAssertEqual(pad.emitterOnly, 1)
        XCTAssertEqual(pad.updates, updatesBefore)
        replay.detach()
    }

    func testControllerLeaseBindingRotationAndCleanup() throws {
        let leases = ControllerLeaseRegistry()
        let kindHash = handleKindHash("@test/video", "surface")
        var boundControllers: [String] = []
        let pad = PadUIKitBinding()
        pad.onConnect = { scope in
            if case let .handle(lease)? = scope.props.fields[1] {
                if let name: String = leases.acquire(
                    lease: lease,
                    expectedAttachment: scope.attachment,
                    expectedNodeId: scope.id,
                    expectedKindHash: kindHash,
                    as: String.self
                ) {
                    boundControllers.append(name)
                }
            }
        }
        pad.onDisconnect = { scope in
            leases.revokeAttachment(scope.attachment)
        }

        let registry = try UIKitPlatformRegistry(plugins: [SinglePlugin { $0.component(pad) }])
        let engine = FakeEngine(components: [ComponentChoice(name: "@test/pad", control: pad.id)])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: sampleEnvironment(), palette: .defaultLight)

        let lease1 = HandleLease(leaseId: 77, attachment: 1, kindHash: kindHash, generation: 1)
        leases.authorize(lease: lease1, nodeId: 10, controller: "controller-v1")

        replay.deliver(.snapshot(Snapshot(
            target: Target(surface: 1, mountGeneration: 1, attachment: 1),
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 10, kind: 1, parent: nil,
                    props: [1: .handle(lease1)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 200, height: 200),
                    content: nil
                ),
            ]
        )))
        XCTAssertEqual(boundControllers, ["controller-v1"])
        XCTAssertEqual(leases.activeLeaseCount, 1)

        // Detach triggers disconnect and revokes old attachment's leases.
        replay.detach()
        XCTAssertEqual(leases.activeLeaseCount, 0)

        // Reattach with attachment 2: old lease1 must fail; new lease2 authorized for attachment 2 binds cleanly.
        replay.attach(environment: sampleEnvironment(), palette: .defaultLight)
        let lease2 = HandleLease(leaseId: 78, attachment: 2, kindHash: kindHash, generation: 2)
        leases.authorize(lease: lease2, nodeId: 10, controller: "controller-v2")
        replay.deliver(.snapshot(Snapshot(
            target: Target(surface: 1, mountGeneration: 1, attachment: 2),
            revision: 2,
            environment: 2,
            nodes: [
                NodeRecord(
                    id: 10, kind: 1, parent: nil,
                    props: [1: .handle(lease2)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 200, height: 200),
                    content: nil
                ),
            ]
        )))
        XCTAssertEqual(boundControllers, ["controller-v1", "controller-v2"])
        replay.detach()
        XCTAssertEqual(leases.activeLeaseCount, 0)
    }

    @MainActor
    func testVoiceOverSemanticsMinHitTargetAndLiquidGlassAvailability() throws {
        // On iOS 27.3 simulator, Liquid Glass MUST be available and create UIGlassEffect / UIGlassContainerEffect!
        XCTAssertTrue(PerigeeGlass.isLiquidGlassAvailable)
        let container = PerigeeGlass.makeContainerEffectView(spacing: 12)
        if #available(iOS 26, *) {
            XCTAssertTrue(container.effect is UIGlassContainerEffect)
        }

        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
            ComponentChoice(name: "@perigee/screen", control: "@perigee/uikit-screen"),
            ComponentChoice(name: "@perigee/stack", control: "@perigee/uikit-stack"),
            ComponentChoice(name: "@perigee/sheet", control: "@perigee/uikit-sheet"),
            ComponentChoice(name: "@perigee/text-input", control: "@perigee/uikit-text-input"),
        ])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: sampleEnvironment(density: 1.0), palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                // Small 30x30 visual button must still hit-test at 44x44pt and use Liquid Glass for tonal variant.
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [
                        1: .string("Confirm"),
                        2: .choice(ButtonVariant.tonal.rawValue),
                        SharedPropID.label: .string("Confirm Action"),
                    ],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(left: 0, top: 0, width: 30, height: 30), content: nil
                ),
                // Screen with title gets Liquid Glass bar chrome on iOS 26+.
                NodeRecord(
                    id: 2, kind: 2, parent: nil,
                    props: [1: .string("Home"), 2: .bool(true), 3: .bool(false)],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(left: 0, top: 0, width: 390, height: 844), content: nil
                ),
                // Stack with canDismiss = false blocks back gesture.
                NodeRecord(
                    id: 3, kind: 3, parent: nil,
                    props: [2: .bool(false)],
                    binding: Binding(generation: 1, events: 3),
                    rect: PxRect(left: 0, top: 0, width: 390, height: 844), content: nil
                ),
                // Sheet with fit detent and canDismiss = false emits onBackBlocked.
                NodeRecord(
                    id: 4, kind: 4, parent: nil,
                    props: [1: .bool(true), 2: .choice(SheetDetent.fit.rawValue), 3: .bool(false)],
                    binding: Binding(generation: 1, events: 3),
                    rect: PxRect(left: 0, top: 0, width: 390, height: 300), content: nil
                ),
                // TextInput island node reports size and clamps UTF-16 selection.
                NodeRecord(
                    id: 5, kind: 5, parent: nil,
                    props: [1: .string("Hello 👋"), 2: .string("Type here")],
                    binding: Binding(generation: 1, events: 3),
                    rect: PxRect(left: 0, top: 0, width: 300, height: 44), content: nil, measureRev: 9
                ),
            ]
        )))

        // 1. Button VoiceOver + 44pt hit target + Liquid Glass backdrop
        let button = try XCTUnwrap(replay.node(1)?.view as? PerigeeButtonView)
        XCTAssertTrue(button.isAccessibilityElement)
        XCTAssertEqual(button.accessibilityLabel, "Confirm Action")
        XCTAssertTrue(button.accessibilityTraits.contains(.button))
        // Visual bounds are 30x30, so point (-5, -5) is outside bounds but inside 44x44pt expanded target!
        XCTAssertTrue(button.point(inside: CGPoint(x: -5, y: -5), with: nil))
        if #available(iOS 26, *) {
            XCTAssertTrue(button.glassBackdrop.effect is UIGlassEffect)
        }

        // 2. Screen Liquid Glass bar chrome & container accessibility
        let screen = try XCTUnwrap(replay.node(2)?.view as? PerigeeScreenView)
        XCTAssertFalse(screen.isAccessibilityElement, "Screen containers must not hide child accessibility elements")
        if #available(iOS 26, *) {
            XCTAssertTrue(screen.barBackdrop.effect is UIGlassEffect)
        }
        XCTAssertFalse(screen.requestBack())

        // 3. Stack back blocked
        let stack = try XCTUnwrap(replay.node(3)?.view as? PerigeeStackView)
        XCTAssertNil(stack.beginBackTransition())

        // 4. Sheet detents & back blocked
        let sheet = try XCTUnwrap(replay.node(4)?.view as? PerigeeSheetView)
        XCTAssertEqual(sheet.resolvedDetents().count, 1)
        XCTAssertFalse(sheet.attemptDismiss())

        // 5. TextInput UTF-16 clamping & island size report
        XCTAssertEqual(PerigeeTextInputView.clampUTF16(999, in: "Hello 👋"), 8) // "Hello " (6) + surrogate pair (2)
        XCTAssertEqual(PerigeeTextInputView.clampUTF16(-4, in: "Hello 👋"), 0)
        let islandReports = engine.sent.compactMap { msg -> IslandReport? in
            if case let .islandReport(r) = msg { return r }
            return nil
        }
        XCTAssertGreaterThanOrEqual(islandReports.count, 1)
        XCTAssertEqual(islandReports.first?.node, 5)
        XCTAssertEqual(islandReports.first?.measureRev, 9)
    }

    func testPressableContainerAccessibilitySemantics() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
        ])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: sampleEnvironment(density: 1.0), palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [:],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(left: 0, top: 0, width: 320, height: 80), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("Morning shuttle 1")],
                    binding: Binding(generation: 1, events: 0),
                    rect: PxRect(left: 12, top: 12, width: 296, height: 24), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 2, parent: 1,
                    props: [1: .string("Seats are limited.")],
                    binding: Binding(generation: 1, events: 0),
                    rect: PxRect(left: 12, top: 40, width: 296, height: 24), content: nil
                ),
                NodeRecord(
                    id: 4, kind: 1, parent: nil,
                    props: [:],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(left: 0, top: 90, width: 320, height: 60), content: nil
                ),
                NodeRecord(
                    id: 5, kind: 3, parent: 4,
                    props: [1: .string("Nested")],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(left: 12, top: 8, width: 100, height: 44), content: nil
                ),
            ]
        )))

        let card = try XCTUnwrap(replay.node(1)?.view as? PerigeeContainerView)
        XCTAssertTrue(card.isAccessibilityElement)
        XCTAssertTrue(card.accessibilityTraits.contains(.button))
        XCTAssertEqual(card.accessibilityLabel, "Morning shuttle 1, Seats are limited.")
        XCTAssertTrue(card.accessibilityActivate())

        let wrapper = try XCTUnwrap(replay.node(4)?.view as? PerigeeContainerView)
        XCTAssertFalse(wrapper.isAccessibilityElement, "Pressable container with interactive child must not swallow it")
    }
}
#endif
