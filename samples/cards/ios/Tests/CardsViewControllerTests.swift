import Foundation
import PerigeeAPI
import PerigeeUIKit
import UIKit
import XCTest
@testable import PerigeeCards

@MainActor
final class CardsViewControllerTests: XCTestCase {
    private final class DummyScene {}

    private final class TestAttachment: Attachment {
        let target: Target
        let onSend: (ToEngine) -> Void
        let onDetach: () -> Void
        var detached = false

        init(target: Target, onSend: @escaping (ToEngine) -> Void, onDetach: @escaping () -> Void) {
            self.target = target
            self.onSend = onSend
            self.onDetach = onDetach
        }

        func environment(revision: UInt64, environment: Environment) throws {
            onSend(.surroundings(EnvUpdate(target: target, revision: revision, environment: environment)))
        }

        func event(
            node: UInt64,
            bindingGeneration: Int32,
            observed: UInt64,
            sequence: UInt64,
            payload: EventPayload
        ) throws {
            onSend(.event(Event(
                target: target,
                node: node,
                bindingGeneration: bindingGeneration,
                observed: observed,
                event: payload.event,
                sequence: sequence,
                payload: payload.fields
            )))
        }

        func islandReport(
            node: UInt64,
            environment: UInt64,
            measureRev: UInt64,
            sequence: UInt64,
            widthPx: Int32,
            heightPx: Int32
        ) throws {
            onSend(.islandReport(IslandReport(
                target: target,
                node: node,
                environment: environment,
                measureRev: measureRev,
                sequence: sequence,
                widthPx: widthPx,
                heightPx: heightPx
            )))
        }

        func ack(revision: UInt64) throws {
            onSend(.ack(Ack(target: target, revision: revision)))
        }

        func resync(seen: UInt64) throws {
            onSend(.control(Control(target: target, kind: .resync, seen: seen)))
        }

        func confirmHealthy(seen: UInt64) throws {
            onSend(.control(Control(target: target, kind: .confirmHealthy, seen: seen)))
        }

        func detach() {
            guard !detached else { return }
            detached = true
            onSend(.control(Control(target: target, kind: .detach, seen: 0)))
            onDetach()
        }
    }

    private final class FakeEngine: PerigeeEngine, @unchecked Sendable {
        let components: [ComponentChoice]
        var sent: [ToEngine] = []
        var memoryPressures: [MemoryPressure] = []
        var preparedDesigns: [(String?, [String: String])] = []
        var disposedMounts: [MountId] = []
        var closed = false
        var attachErrorOnAttempt: Int?
        var mountError: Error?

        private var nextMountGen: Int32 = 0
        private var nextAttachmentId: UInt64 = 0
        private var attachAttempts = 0
        private var listeners: [(ListenerToken, MountListener)] = []
        private var nextListenerId: UInt64 = 0
        private var activeRoute: (Target, MessageListener)?

        init(components: [ComponentChoice] = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
            ComponentChoice(name: "@perigee/scroll", control: "@perigee/uikit-scroll"),
        ]) {
            self.components = components
        }

        var currentTarget: Target? { activeRoute?.0 }

        func loadBundle(targeting: [String: String]) throws -> String {
            "fake-hash"
        }

        func mount(surface: Int32, environment: Environment, input: PerigeeData?, headless: Bool) throws -> MountId {
            if let mountError {
                throw mountError
            }
            nextMountGen += 1
            return MountId(surface: surface, generation: nextMountGen)
        }

        func prepareDesign(mount: MountId, design: String?, overrides: [String: String]) throws {
            preparedDesigns.append((design, overrides))
        }

        func updateInput(mount: MountId, value: PerigeeData?) throws {}

        func attach(mount: MountId, listener: @escaping MessageListener) throws -> Attachment {
            attachAttempts += 1
            if let failAttempt = attachErrorOnAttempt, attachAttempts == failAttempt {
                throw PerigeeError(code: .unavailable, reason: "simulated attach failure")
            }
            nextAttachmentId += 1
            let target = Target(surface: mount.surface, mountGeneration: mount.generation, attachment: nextAttachmentId)
            activeRoute = (target, listener)
            return TestAttachment(
                target: target,
                onSend: { [weak self] msg in self?.sent.append(msg) },
                onDetach: { [weak self] in
                    if self?.activeRoute?.0 == target {
                        self?.activeRoute = nil
                    }
                }
            )
        }

        func dispose(mount: MountId) {
            disposedMounts.append(mount)
        }

        func memoryPressure(_ level: MemoryPressure) {
            memoryPressures.append(level)
        }

        @discardableResult
        func addListener(_ listener: @escaping MountListener) -> ListenerToken {
            nextListenerId += 1
            let token = ListenerToken(id: nextListenerId)
            listeners.append((token, listener))
            return token
        }

        func removeListener(_ token: ListenerToken) {
            listeners.removeAll { $0.0 == token }
        }

        func close() {
            closed = true
        }

        func emit(_ event: MountEvent) {
            for (_, listener) in listeners {
                listener(event)
            }
        }
    }

    private func makeHostWindow(with viewController: UIViewController) -> UIWindow {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        let nav = UINavigationController(rootViewController: viewController)
        window.rootViewController = nav
        window.makeKeyAndVisible()
        window.layoutIfNeeded()
        viewController.view.layoutIfNeeded()
        return window
    }

    private func makeController(
        engine: FakeEngine,
        nativeHost: UIKitNativeHost? = nil,
        onExit: (() -> Void)? = nil,
        autoStart: Bool = true
    ) -> CardsViewController {
        CardsViewController(
            nativeHost: nativeHost,
            onExit: onExit,
            engineFactory: { context in
                let port = TextKit2Port(traitCollection: context.traits, cacheCapacity: 64)
                port.update(traitCollection: context.traits, generation: 1)
                let registry = try UIKitPlatformRegistry(
                    plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
                    design: context.design
                )
                return CardsStartedEngine(engine: engine, textPort: port, registry: registry, input: nil)
            },
            startQueue: nil,
            autoStart: autoStart
        )
    }

    private func deliverUsableCardsSnapshot(
        to vc: CardsViewController,
        engine: FakeEngine,
        revision: UInt64 = 1,
        environment: UInt64 = 1
    ) throws {
        let target = try XCTUnwrap(engine.currentTarget)
        let renderer = try XCTUnwrap(vc.host?.renderer)
        renderer.deliverDecoded(.snapshot(Snapshot(
            target: target,
            revision: revision,
            environment: environment,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [:], binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 780, height: 1500), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("Add"), 2: .choice(ButtonVariant.filled.rawValue)],
                    binding: Binding(generation: 1, events: 1),
                    rect: PxRect(left: 20, top: 20, width: 160, height: 88), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 4, parent: 1,
                    props: [1: .choice(ScrollAxis.vertical.rawValue)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 120, width: 780, height: 1200),
                    content: PxSize(width: 780, height: 3200)
                ),
            ]
        )))
    }

    func testUsableRootChecksAccessibleEnabledActionAndConfirmsPresentationHealth() throws {
        // 1. Direct usableRoot predicate checks
        let emptyRoot = UIView(frame: CGRect(x: 0, y: 0, width: 300, height: 300))
        XCTAssertFalse(CardsViewController.hasUsableAction(in: emptyRoot))

        let staticText = UILabel(frame: CGRect(x: 0, y: 0, width: 120, height: 24))
        staticText.text = "Hello"
        staticText.isAccessibilityElement = true
        staticText.accessibilityLabel = "Hello"
        staticText.accessibilityTraits = [.staticText]
        emptyRoot.addSubview(staticText)
        XCTAssertFalse(CardsViewController.hasUsableAction(in: emptyRoot))

        let disabledBtn = UIButton(frame: CGRect(x: 0, y: 30, width: 80, height: 44))
        disabledBtn.isEnabled = false
        disabledBtn.isAccessibilityElement = true
        disabledBtn.accessibilityLabel = "Add"
        disabledBtn.accessibilityTraits = [.button, .notEnabled]
        emptyRoot.addSubview(disabledBtn)
        XCTAssertFalse(CardsViewController.hasUsableAction(in: emptyRoot))

        let hiddenBtn = UIButton(frame: CGRect(x: 0, y: 80, width: 80, height: 44))
        hiddenBtn.isHidden = true
        hiddenBtn.isAccessibilityElement = true
        hiddenBtn.accessibilityLabel = "Add"
        hiddenBtn.accessibilityTraits = [.button]
        emptyRoot.addSubview(hiddenBtn)
        XCTAssertFalse(CardsViewController.hasUsableAction(in: emptyRoot))

        let unlabeledBtn = UIButton(frame: CGRect(x: 0, y: 130, width: 80, height: 44))
        unlabeledBtn.isAccessibilityElement = true
        unlabeledBtn.accessibilityLabel = "   "
        unlabeledBtn.accessibilityTraits = [.button]
        emptyRoot.addSubview(unlabeledBtn)
        XCTAssertFalse(CardsViewController.hasUsableAction(in: emptyRoot))

        let enabledBtn = UIButton(frame: CGRect(x: 0, y: 180, width: 80, height: 44))
        enabledBtn.isAccessibilityElement = true
        enabledBtn.accessibilityLabel = "Add"
        enabledBtn.accessibilityTraits = [.button]
        emptyRoot.addSubview(enabledBtn)
        XCTAssertTrue(CardsViewController.hasUsableAction(in: emptyRoot))

        // 2. End-to-end automatic presentation health confirmation through SurfaceHost
        let engine = FakeEngine()
        let vc = makeController(engine: engine)
        let window = makeHostWindow(with: vc)
        addTeardownBlock { window.isHidden = true }

        // Deliver text-only snapshot first: must NOT confirm health.
        let target = try XCTUnwrap(engine.currentTarget)
        let renderer = try XCTUnwrap(vc.host?.renderer)
        renderer.deliverDecoded(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 3, parent: nil,
                    props: [1: .spans([SpanValue(text: "Loading…")])],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 400, height: 80), content: nil
                ),
            ]
        )))
        let textOnlyWait = expectation(description: "wait after text-only commit")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { textOnlyWait.fulfill() }
        wait(for: [textOnlyWait], timeout: 1.0)
        let confirmedBeforeAction = engine.sent.contains {
            if case let .control(ctrl) = $0, ctrl.kind == .confirmHealthy { return true }
            return false
        }
        XCTAssertFalse(confirmedBeforeAction, "Text-only surface must not confirm health")

        // Deliver usable snapshot with an accessible enabled Add button -> must confirm health automatically.
        try deliverUsableCardsSnapshot(to: vc, engine: engine, revision: 2, environment: 1)
        let healthConfirmed = expectation(description: "automatic confirmHealthy after usable root")
        func pollConfirm(_ remaining: Int) {
            let confirmed = engine.sent.contains {
                if case let .control(ctrl) = $0, ctrl.kind == .confirmHealthy { return true }
                return false
            }
            if confirmed {
                healthConfirmed.fulfill()
            } else if remaining > 0 {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.03) {
                    pollConfirm(remaining - 1)
                }
            }
        }
        pollConfirm(40)
        wait(for: [healthConfirmed], timeout: 2.0)
        XCTAssertEqual(vc.host?.presented, 2)
    }

    func testOnProblemShowsIndependentFailureUIWithRetryLimitAndNativeExit() throws {
        let dispatcher = BackgroundEventDispatcher(label: "dev.perigee.cards.test.failure")
        defer { dispatcher.close() }
        let integration = try NativeIntegrationHost.create(platform: "ios", dispatcher: dispatcher)
        let nativeHost = UIKitNativeHost(host: integration)

        var exitCount = 0
        let engine = FakeEngine()
        let vc = makeController(engine: engine, nativeHost: nativeHost, onExit: { exitCount += 1 })
        let window = makeHostWindow(with: vc)
        addTeardownBlock { window.isHidden = true }

        let mount = try XCTUnwrap(vc.host?.mount)
        engine.emit(MountEvent(
            mount: mount,
            kind: .failed,
            code: "timeout",
            message: "internal diagnostic stack trace"
        ))

        let recovery = try XCTUnwrap(vc.recoveryView)
        XCTAssertEqual(recovery.headingLabel.text, "This screen can't be shown right now.")
        XCTAssertEqual(recovery.codeLabel.text, "Code: timeout")
        XCTAssertFalse(recovery.codeLabel.text?.contains("diagnostic") ?? true)
        XCTAssertTrue(vc.surfaceContainer.isHidden)
        XCTAssertTrue(vc.surfaceContainer.accessibilityElementsHidden)
        XCTAssertFalse(vc.designButton.isEnabled)
        XCTAssertFalse(vc.themeButton.isEnabled)
        XCTAssertNotNil(recovery.retryButton)
        XCTAssertTrue(vc.preferredFocusEnvironments.first === recovery.retryButton)

        // First retry for "timeout" is allowed.
        vc.retryFromRecovery()
        XCTAssertNil(vc.recoveryView)
        XCTAssertFalse(vc.surfaceContainer.isHidden)
        XCTAssertTrue(vc.designButton.isEnabled)

        // Same "timeout" code recurring after retry disables retry and focuses Close.
        let mount2 = try XCTUnwrap(vc.host?.mount)
        engine.emit(MountEvent(mount: mount2, kind: .failed, code: "timeout", message: "timed out again"))
        let recovery2 = try XCTUnwrap(vc.recoveryView)
        XCTAssertNil(recovery2.retryButton, "Repeated same problem code must not offer retry again")
        XCTAssertTrue(vc.preferredFocusEnvironments.first === recovery2.closeButton)

        // Incompatible error never offers retry.
        XCTAssertFalse(vc.canRetry(SurfaceProblem(code: "incompatible", message: "bad bundle")))

        // Close exits cleanly and tears down host and engine.
        vc.exitFromRecovery()
        XCTAssertEqual(exitCount, 1)
        XCTAssertNil(vc.host)
        XCTAssertNil(vc.engine)
        XCTAssertTrue(engine.closed)
    }

    func testPaletteOnlyChangesKeepMetricsGenerationAndSkipRelayout() throws {
        let engine = FakeEngine()
        let vc = makeController(engine: engine)
        let window = makeHostWindow(with: vc)
        addTeardownBlock { window.isHidden = true }

        try deliverUsableCardsSnapshot(to: vc, engine: engine, revision: 1, environment: 1)
        let store = try XCTUnwrap(vc.host?.renderer?.store)
        let layoutBefore = store.layoutApplyCount
        let appearanceBefore = store.appearanceOnlyCount
        XCTAssertEqual(vc.metricsGeneration, 1)

        // Palette-only toggle must keep metricsGeneration unchanged, repaint immediately, and skip relayout.
        vc.toggleTheme()
        XCTAssertEqual(vc.metricsGeneration, 1)
        XCTAssertEqual(vc.host?.currentMetricsGeneration, 1)
        XCTAssertEqual(store.layoutApplyCount, layoutBefore, "Palette-only toggle must not trigger layout")
        XCTAssertEqual(store.appearanceOnlyCount, appearanceBefore + 1, "Palette-only toggle must repaint immediately")
        let lastAfterToggle = engine.sent.compactMap { msg -> EnvUpdate? in
            if case let .surroundings(update) = msg { return update }
            return nil
        }.last
        XCTAssertEqual(lastAfterToggle?.environment.metrics.generation, 1)

        // System style trait change (without override) must also keep metricsGeneration unchanged.
        let engine2 = FakeEngine()
        let vc2 = makeController(engine: engine2)
        let window2 = makeHostWindow(with: vc2)
        addTeardownBlock { window2.isHidden = true }
        let beforeTrait = vc2.metricsGeneration
        let beforeThemeRev = vc2.themeRevision
        vc2.handleUserInterfaceStyleTraitChange()
        XCTAssertEqual(vc2.metricsGeneration, beforeTrait)
        XCTAssertEqual(vc2.themeRevision, beforeThemeRev &+ 1)

        // Dynamic Type content size category change MUST bump metricsGeneration and publish the new generation.
        vc.handleContentSizeCategoryTraitChange()
        XCTAssertEqual(vc.metricsGeneration, 2)
        XCTAssertEqual(vc.host?.currentMetricsGeneration, 2)
        let lastAfterDynamicType = engine.sent.compactMap { msg -> EnvUpdate? in
            if case let .surroundings(update) = msg { return update }
            return nil
        }.last
        XCTAssertEqual(lastAfterDynamicType?.environment.metrics.generation, 2)
    }

    func testDesignSwitchSyncsMetricsGenerationAndRollbackRestoresActiveDesign() throws {
        let engine = FakeEngine()
        let vc = makeController(engine: engine)
        let window = makeHostWindow(with: vc)
        addTeardownBlock { window.isHidden = true }

        XCTAssertEqual(vc.host?.activeDesign, BuiltinsUIKitPlugin.design)
        XCTAssertEqual(vc.designButton.title, "Retro")
        XCTAssertEqual(vc.metricsGeneration, 1)

        // Live switch to Retro: syncs metricsGeneration from host.currentMetricsGeneration (2) and updates button title.
        vc.toggleDesign()
        XCTAssertEqual(vc.host?.activeDesign, RetroUIKitPlugin.design)
        XCTAssertEqual(vc.designButton.title, "UIKit")
        XCTAssertEqual(vc.host?.currentMetricsGeneration, 2)
        XCTAssertEqual(vc.metricsGeneration, 2)

        let surroundingsAfterSwitch = engine.sent.compactMap { msg -> EnvUpdate? in
            if case let .surroundings(update) = msg { return update }
            return nil
        }
        XCTAssertEqual(surroundingsAfterSwitch.last?.environment.metrics.generation, 2)

        // Force takeover failure on switch back to UIKit (attempt 1 = initial, 2 = retro, 3 = switch-back fails, 4 = rollback).
        engine.attachErrorOnAttempt = 3
        vc.toggleDesign()

        // Host rolled back to Retro -> button title and metricsGeneration must stay synced with rolled-back host state.
        XCTAssertEqual(vc.host?.activeDesign, RetroUIKitPlugin.design)
        XCTAssertEqual(vc.designButton.title, "UIKit")
        XCTAssertEqual(vc.host?.currentMetricsGeneration, 2)
        XCTAssertEqual(vc.metricsGeneration, 2)
        XCTAssertNil(vc.recoveryView)

        // Subsequent palette toggle keeps the rolled-back metrics generation (2) without bumping generation.
        vc.toggleTheme()
        XCTAssertEqual(vc.metricsGeneration, 2)
        XCTAssertEqual(vc.host?.currentMetricsGeneration, 2)
        let lastAfterRollbackPalette = engine.sent.compactMap { msg -> EnvUpdate? in
            if case let .surroundings(update) = msg { return update }
            return nil
        }.last
        XCTAssertEqual(lastAfterRollbackPalette?.environment.metrics.generation, 2)
    }

    func testColdLaunchDebugCommandsQueueUntilReadyAndDrainInOrder() throws {
        #if DEBUG
        // Verify URL and launch-argument parsing.
        XCTAssertEqual(
            DebugAutomationCommand.parse(url: URL(string: "perigeecards://scroll?y=250")!),
            .scroll(y: 250)
        )
        XCTAssertEqual(
            DebugAutomationCommand.parse(url: URL(string: "perigeecards://tap/add")!),
            .tap(target: "add")
        )
        XCTAssertEqual(
            DebugAutomationCommand.parse(url: URL(string: "perigeecards://design/retro")!),
            .design(retro: true)
        )
        XCTAssertEqual(
            DebugAutomationCommand.parse(url: URL(string: "perigeecards://theme/dark")!),
            .theme(dark: true)
        )
        XCTAssertNil(DebugAutomationCommand.parse(url: URL(string: "https://example.com/tap/add")!))
        XCTAssertEqual(
            DebugAutomationCommand.parse(arguments: ["--theme", "dark", "--taps", "2", "--scroll", "180"]),
            [.theme(dark: true), .tap(target: "add"), .tap(target: "add"), .scroll(y: 180)]
        )

        let engine = FakeEngine()
        let vc = makeController(engine: engine, autoStart: false)
        vc.debugCommandStepDelay = 0
        vc.debugReadinessPollInterval = 0.05
        let window = makeHostWindow(with: vc)
        addTeardownBlock { window.isHidden = true }

        // Cold launch commands arrive BEFORE engine starts and BEFORE first frame.
        vc.handleCommandURL(URL(string: "perigeecards://theme/dark")!)
        vc.handleCommandURL(URL(string: "perigeecards://tap/add")!)
        vc.handleCommandURL(URL(string: "perigeecards://scroll?y=120")!)

        XCTAssertEqual(vc.pendingDebugCommands.count, 3)
        XCTAssertFalse(vc.isReadyForDebugCommands)

        // Start engine (mount exists, but no snapshot yet): commands must still stay queued.
        vc.startEngine()
        XCTAssertEqual(vc.pendingDebugCommands.count, 3)

        // Deliver usable snapshot + firstFrameApplied event -> queue drains in FIFO order!
        try deliverUsableCardsSnapshot(to: vc, engine: engine, revision: 1, environment: 1)
        let mount = try XCTUnwrap(vc.host?.mount)
        engine.emit(MountEvent(mount: mount, kind: .firstFrameApplied))

        XCTAssertTrue(vc.pendingDebugCommands.isEmpty)
        XCTAssertEqual(vc.themeButton.title, "Light", "Queued theme/dark command should have applied")

        let tappedAdd = engine.sent.contains {
            if case let .event(ev) = $0, ev.node == 2 { return true }
            return false
        }
        XCTAssertTrue(tappedAdd, "Queued tap/add command should have pressed node 2")

        let scroll = try XCTUnwrap(vc.surfaceContainer.subviews.first?.subviews.compactMap { $0 as? UIScrollView }.first)
        XCTAssertEqual(scroll.contentOffset.y, 120, accuracy: 0.5)
        #else
        XCTFail("Unit test target should build with DEBUG defined")
        #endif
    }

    func testSceneDisconnectKeepsOtherEngineAndRestoresOnlyPreferences() throws {
        let dispatcher = BackgroundEventDispatcher(label: "dev.perigee.cards.test.scenes")
        defer { dispatcher.close() }
        let integration = try NativeIntegrationHost.create(platform: "ios", dispatcher: dispatcher)
        let native = UIKitNativeHost(host: integration)
        native.applicationDidFinishLaunching()
        let first = FakeEngine()
        let second = FakeEngine()
        let a = makeController(engine: first, nativeHost: native)
        let b = makeController(engine: second, nativeHost: native)
        let wa = makeHostWindow(with: a)
        let wb = makeHostWindow(with: b)
        defer { wa.isHidden = true; wb.isHidden = true }
        a.toggleDesign()
        a.setDarkMode(true)
        let saved = a.sceneActivity()
        XCTAssertEqual(Set(saved.userInfo?.keys.compactMap { $0 as? String } ?? []), ["design", "dark"])
        native.applicationDidReceiveMemoryWarning()
        XCTAssertEqual(first.memoryPressures, [.critical])
        XCTAssertEqual(second.memoryPressures, [.critical])
        a.handleSceneDidDisconnect()
        native.applicationDidReceiveMemoryWarning()
        XCTAssertTrue(first.closed)
        XCTAssertFalse(second.closed)
        XCTAssertEqual(first.memoryPressures, [.critical])
        XCTAssertEqual(second.memoryPressures, [.critical, .critical])
        XCTAssertEqual(b.host?.activeDesign, BuiltinsUIKitPlugin.design)
        let restored = makeController(engine: FakeEngine(), nativeHost: native)
        restored.restoreSceneActivity(saved)
        let wc = makeHostWindow(with: restored)
        defer { wc.isHidden = true }
        XCTAssertEqual(restored.host?.activeDesign, RetroUIKitPlugin.design)
        XCTAssertEqual(restored.sceneActivity().userInfo?["dark"] as? Bool, true)
    }

    func testSceneLifecycleMemoryPressureAndFocus() throws {
        let dispatcher = BackgroundEventDispatcher(label: "dev.perigee.cards.test.lifecycle")
        defer { dispatcher.close() }
        let integration = try NativeIntegrationHost.create(platform: "ios", dispatcher: dispatcher)
        let nativeHost = UIKitNativeHost(host: integration)
        nativeHost.applicationDidFinishLaunching()

        let engine = FakeEngine()
        let vc = makeController(engine: engine, nativeHost: nativeHost)
        let window = makeHostWindow(with: vc)
        addTeardownBlock { window.isHidden = true }

        try deliverUsableCardsSnapshot(to: vc, engine: engine, revision: 1, environment: 1)

        // Focus prefers the accessible enabled action on the healthy surface.
        let preferred = vc.preferredFocusEnvironments.first as? UIView
        XCTAssertEqual(preferred?.accessibilityLabel, "Add")

        // Scene activation wires into UIKitNativeHost.
        let scene = DummyScene()
        nativeHost.sceneDidActivate(scene)
        vc.handleSceneDidBecomeActive()
        XCTAssertEqual(nativeHost.trackedSceneCount, 1)
        XCTAssertEqual(nativeHost.activeSceneCount, 1)

        // Memory warning forwards critical pressure via UIKitNativeHost.
        nativeHost.applicationDidReceiveMemoryWarning()
        vc.didReceiveMemoryWarning()
        XCTAssertEqual(engine.memoryPressures, [.critical])

        // Backgrounding forwards moderate pressure and updates UIKitNativeHost active scene count.
        nativeHost.sceneDidEnterBackground(scene)
        vc.handleSceneDidEnterBackground()
        XCTAssertEqual(nativeHost.activeSceneCount, 0)
        XCTAssertEqual(engine.memoryPressures, [.critical, .moderate])

        // Scene disconnect detaches scene and tears down host + engine.
        nativeHost.sceneDidDisconnect(scene)
        vc.handleSceneDidDisconnect()
        XCTAssertEqual(nativeHost.trackedSceneCount, 0)
        XCTAssertNil(vc.host)
        XCTAssertNil(vc.engine)
        XCTAssertTrue(engine.closed)
    }
}
