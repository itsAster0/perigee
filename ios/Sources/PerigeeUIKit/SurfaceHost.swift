#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Retained host owning one mounted UIKit surface across view controller presentations,
/// supporting live `selectDesign(design:overrides:)` with edit drain and rollback on takeover failure.
public final class SurfaceHost {
    private let engine: PerigeeEngine
    public let textPort: TextKit2Port
    private let registry: UIKitPlatformRegistry
    private let surface: Int32
    private let onProblem: (SurfaceProblem) -> Void
    private let usableRoot: ((UIView) -> Bool)?
    private let onEvent: (MountEvent) -> Void
    private let post: (@escaping () -> Void) -> Void

    public let rootView: UIView
    public private(set) var activeDesign: String?
    public private(set) var activeComponents: [AnyUIKitComponentBinding]
    public private(set) var mount: MountId?
    public private(set) var problem: SurfaceProblem? {
        didSet { if let problem, problem != oldValue { onProblem(problem) } }
    }
    public var currentMetricsGeneration: Int32? { lastSurroundings?.environment.metrics.generation }
    public private(set) var renderer: SurfaceRenderer?

    private var lastSurroundings: UIKitSurroundings?
    private let status = AppStatus(
        appState: UIApplication.shared.applicationState == .background ? .background : .active
    )
    private let repairAllowance = RepairAllowance()
    private let initialGrants: () -> [String]
    private var input: PerigeeData?
    private var disposed = false
    private var terminalFailure = false
    private var listenerToken: ListenerToken?

    public private(set) var effectiveDark: Bool = false
    public var onEffectiveDarkChanged: ((Bool) -> Void)?

    public var presented: UInt64 { renderer?.presented ?? 0 }

    public init(
        engine: PerigeeEngine,
        textPort: TextKit2Port,
        registry: UIKitPlatformRegistry,
        surface: Int32 = 1,
        input: PerigeeData? = nil,
        initialGrants: @escaping () -> [String] = { [] },
        rootView: UIView = UIView(),
        onProblem: @escaping (SurfaceProblem) -> Void = { _ in },
        usableRoot: ((UIView) -> Bool)? = nil,
        onEvent: @escaping (MountEvent) -> Void = { _ in },
        post: @escaping (@escaping () -> Void) -> Void = { block in
            if Thread.isMainThread { block() } else { DispatchQueue.main.async(execute: block) }
        }
    ) throws {
        self.engine = engine
        self.textPort = textPort
        self.registry = registry
        self.surface = surface
        self.initialGrants = initialGrants
        self.input = input
        self.rootView = rootView
        self.onProblem = onProblem
        self.usableRoot = usableRoot
        self.onEvent = onEvent
        self.post = post
        self.activeDesign = registry.design
        self.activeComponents = try registry.select(engine.components)

        self.listenerToken = engine.addListener { [weak self] event in
            post {
                guard let self else { return }
                if event.mount == self.mount {
                    self.heard(event)
                }
                self.onEvent(event)
            }
        }
        status.onChange = { [weak self] in
            // A detached surface hears of it with its next offer.
            guard let self, self.renderer != nil, let last = self.lastSurroundings else { return }
            self.offer(last)
        }
    }

    deinit {
        if let token = listenerToken {
            engine.removeListener(token)
        }
    }

    /// Offers updated surroundings and mounts/attaches the surface on first valid non-zero viewport.
    /// The host itself fills in `appState` and `is24Hour`, and offers again when either changes.
    public func offer(_ surroundings: UIKitSurroundings) {
        let surroundings = surroundings.replacing(status: status)
        guard surroundings.environment.width > 0 && surroundings.environment.height > 0 else { return }
        guard !disposed && !terminalFailure else { return }
        lastSurroundings = surroundings
        if let current = renderer {
            current.offer(surroundings)
            return
        }
        guard let activeMount = mount ?? startMount(surroundings) else { return }
        let made = SurfaceRenderer(
            engine: engine,
            mount: activeMount,
            components: activeComponents,
            rootView: rootView,
            usableRoot: usableRoot,
            post: post,
            onProblem: { [weak self] problem in self?.failTerminally(problem) },
            onEffectiveDarkChanged: { [weak self] dark in self?.updateEffectiveDark(dark) },
            allowance: repairAllowance
        )
        renderer = made
        made.offer(surroundings)
        made.start()
    }

    /// Switches control providers live from the retained `UIKitPlatformRegistry` catalog.
    /// Validates compatibility before touching the live surface, pauses input, drains accepted edits,
    /// prepares the design with the engine, attaches fresh controls, and rolls back on takeover failure.
    public func selectDesign(
        design: String? = nil,
        overrides: [String: String] = [:]
    ) throws {
        precondition(!disposed, "surface host is disposed")
        let nextComponents = try registry.resolve(
            components: engine.components,
            design: design,
            overrides: overrides
        )
        let sameSelection = nextComponents.count == activeComponents.count
            && zip(nextComponents, activeComponents).allSatisfy { $0.id == $1.id }
        if sameSelection { return }

        let currentMount = mount
        let prevRenderer = renderer
        let prevDesign = activeDesign
        let prevComponents = activeComponents
        let prevSurroundings = lastSurroundings

        prevRenderer?.pauseInput()
        do {
            prevRenderer?.drainAccepted()
            if let currentMount {
                try prepareDesign(mount: currentMount, design: design, bindings: nextComponents)
            }
        } catch {
            prevRenderer?.resumeInput()
            throw error
        }

        activeDesign = design
        if let previous = prevSurroundings {
            var controls = previous.environment.metrics.controls
            for binding in prevComponents {
                for key in binding.metrics.keys { controls.removeValue(forKey: key) }
            }
            for binding in nextComponents {
                controls.merge(binding.metrics) { _, new in new }
            }
            let metrics = Metrics(generation: previous.environment.metrics.generation &+ 1, controls: controls)
            textPort.update(traitCollection: previous.traitCollection, generation: metrics.generation)
            lastSurroundings = previous.replacing(metrics: metrics)
        }
        if currentMount == nil || prevRenderer == nil {
            activeComponents = nextComponents
            return
        }

        let activeMount = currentMount!
        prevRenderer?.stop()
        activeComponents = nextComponents

        let rollback: (String) -> Void = { [weak self] reason in
            guard let self, !self.disposed, self.mount == activeMount else { return }
            self.lastSurroundings = prevSurroundings
            self.activeDesign = prevDesign
            self.activeComponents = prevComponents
            do {
                try self.prepareDesign(mount: activeMount, design: prevDesign, bindings: prevComponents)
            } catch let error as PerigeeError {
                self.failTerminally(SurfaceProblem(code: error.code.rawValue.lowercased(), message: error.reason))
                return
            } catch {
                self.failTerminally(SurfaceProblem(code: "renderer", message: "\(error)"))
                return
            }
            let restored = SurfaceRenderer(
                engine: self.engine,
                mount: activeMount,
                components: prevComponents,
                rootView: self.rootView,
                usableRoot: self.usableRoot,
                post: self.post,
                onProblem: { [weak self] p in self?.failTerminally(p) },
                onEffectiveDarkChanged: { [weak self] dark in self?.updateEffectiveDark(dark) },
                allowance: self.repairAllowance
            )
            self.renderer = restored
            if let prevSurroundings {
                restored.offer(prevSurroundings)
            }
            if !restored.start() {
                self.failTerminally(SurfaceProblem(code: "renderer", message: reason))
            }
        }

        let takeover = SurfaceRenderer(
            engine: engine,
            mount: activeMount,
            components: nextComponents,
            rootView: rootView,
            usableRoot: usableRoot,
            post: post,
            onProblem: { [weak self] p in self?.failTerminally(p) },
            onEffectiveDarkChanged: { [weak self] dark in self?.updateEffectiveDark(dark) },
            allowance: repairAllowance,
            onTakeoverFailed: rollback
        )
        renderer = takeover
        if let lastSurroundings {
            takeover.offer(lastSurroundings)
        }
        takeover.start()
    }

    public func updateInput(_ value: PerigeeData?) throws {
        if let currentMount = mount {
            do {
                try engine.updateInput(mount: currentMount, value: value)
            } catch let error as PerigeeError where error.code == .noMount || error.code == .stopped {
                // Mount already ended; store latest input for any future retry.
            }
        }
        input = value
    }

    public func confirmHealthy() {
        renderer?.confirmHealthy()
    }

    public func detach() {
        renderer?.stop()
        renderer = nil
    }

    public func dispose() {
        guard !disposed else { return }
        disposed = true
        detach()
        if let currentMount = mount {
            engine.dispose(mount: currentMount)
            mount = nil
        }
        if let token = listenerToken {
            engine.removeListener(token)
            listenerToken = nil
        }
    }

    private func updateEffectiveDark(_ dark: Bool) {
        effectiveDark = dark
        rootView.overrideUserInterfaceStyle = dark ? .dark : .light
        var responder: UIResponder? = rootView.next
        while let current = responder {
            if let vc = current as? UIViewController {
                vc.setNeedsStatusBarAppearanceUpdate()
                break
            }
            responder = current.next
        }
        onEffectiveDarkChanged?(dark)
    }

    private func prepareDesign(
        mount: MountId,
        design: String?,
        bindings: [AnyUIKitComponentBinding]
    ) throws {
        var map: [String: String] = [:]
        for b in bindings {
            map[b.componentName] = b.id
        }
        try engine.prepareDesign(mount: mount, design: design, overrides: map)
    }

    private func startMount(_ surroundings: UIKitSurroundings) -> MountId? {
        do {
            repairAllowance.reset()
            let created = try engine.mount(surface: surface, environment: surroundings.environment, input: input, headless: false, grants: initialGrants())
            mount = created
            return created
        } catch let error as PerigeeError {
            terminalFailure = true
            problem = SurfaceProblem(code: error.code.rawValue.lowercased(), message: error.reason)
            return nil
        } catch {
            terminalFailure = true
            problem = SurfaceProblem(code: "invalid", message: "\(error)")
            return nil
        }
    }

    private func failTerminally(_ surfaceProblem: SurfaceProblem) {
        terminalFailure = true
        problem = surfaceProblem
        renderer?.stop()
        renderer = nil
        if let currentMount = mount {
            engine.dispose(mount: currentMount)
            mount = nil
        }
    }

    private func heard(_ event: MountEvent) {
        switch event.kind {
        case .failed, .blockedFallback:
            problem = SurfaceProblem(code: event.code, message: event.message)
            if event.kind == .failed {
                terminalFailure = true
                mount = nil
                renderer?.stop()
                renderer = nil
            }
        case .resumed:
            if !terminalFailure { problem = nil }
        case .disposed:
            mount = nil
        case .rendererLost:
            renderer?.recover(reason: event.message)
        default:
            break
        }
    }
}
#endif
