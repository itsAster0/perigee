#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Reason a surface must fall back to the host's own screen.
public struct SurfaceProblem: Equatable, Sendable {
    public let code: String
    public let message: String

    public init(code: String, message: String) {
        self.code = code
        self.message = message
    }
}

/// One-shot repair allowance kept across detach/reattach for a single mount.
public final class RepairAllowance {
    public private(set) var spent: Bool = false

    public init() {}

    public func spend() -> Bool {
        if spent { return false }
        spent = true
        return true
    }

    public func reset() {
        spent = false
    }
}

/// Receives one mount's Protocol v3 messages, stages/commits them onto `UIKitNodeStore`,
/// handles gap repair via `RepairAllowance`, and supports live `selectDesign` takeover/rollback.
public final class SurfaceRenderer {
    private static let maxStagedEnvironments = 64

    private let engine: PerigeeEngine
    private let mount: MountId
    private let components: [AnyUIKitComponentBinding]
    private let post: (@escaping () -> Void) -> Void
    private let usableRoot: ((UIView) -> Bool)?
    private let onProblem: (SurfaceProblem) -> Void
    private let onEffectiveDarkChanged: ((Bool) -> Void)?
    private let allowance: RepairAllowance
    private var onTakeoverFailed: ((String) -> Void)?
    private var lastEffectiveDark: Bool?

    public private(set) var store: UIKitNodeStore
    public private(set) var presented: UInt64 = 0

    private var connection: Connection?
    private var nextEnvironment: UInt64 = 0
    private var newest: UIKitSurroundings?

    public init(
        engine: PerigeeEngine,
        mount: MountId,
        components: [AnyUIKitComponentBinding],
        rootView: UIView = UIView(),
        usableRoot: ((UIView) -> Bool)? = nil,
        post: @escaping (@escaping () -> Void) -> Void = { block in
            if Thread.isMainThread { block() } else { DispatchQueue.main.async(execute: block) }
        },
        onProblem: @escaping (SurfaceProblem) -> Void,
        onEffectiveDarkChanged: ((Bool) -> Void)? = nil,
        allowance: RepairAllowance = RepairAllowance(),
        onTakeoverFailed: ((String) -> Void)? = nil
    ) {
        self.engine = engine
        self.mount = mount
        self.components = components
        self.store = UIKitNodeStore(components: components, rootView: rootView)
        self.usableRoot = usableRoot
        self.post = post
        self.onProblem = onProblem
        self.onEffectiveDarkChanged = onEffectiveDarkChanged
        self.allowance = allowance
        self.onTakeoverFailed = onTakeoverFailed
    }

    private func notifyEffectiveRootTheme() {
        let fallback = store.surroundings?.palette.dark ?? false
        let dark = Self.resolveEffectiveRootDark(roots: store.roots, fallbackDark: fallback)
        if lastEffectiveDark == dark { return }
        lastEffectiveDark = dark
        onEffectiveDarkChanged?(dark)
    }

    public static func resolveEffectiveRootDark(roots: [UIKitNode], fallbackDark: Bool) -> Bool {
        var current = roots.first
        var depth = 0
        while let node = current, depth < 4 {
            if node.theme.overrides(.surface) {
                return node.theme.isEffectiveDark
            }
            current = node.children.count == 1 ? node.children[0] : nil
            depth += 1
        }
        return roots.first?.theme.isEffectiveDark ?? fallbackDark
    }

    private final class Connection: SurfaceLink {
        unowned let owner: SurfaceRenderer
        var attachment: Attachment?
        var attachmentId: UInt64 { attachment?.target.attachment ?? 0 }
        let store: UIKitNodeStore
        var stagedOrder: [UInt64] = []
        var staged: [UInt64: UIKitSurroundings] = [:]
        var live = true
        var ending = false
        var paused = false
        var confirmed = false
        var publishing = false
        var repairing = false
        var seen: UInt64 = 0
        var good: UInt64 = 0
        var noted: UInt64 = 0
        var sequence: UInt64 = 0
        var deferred: [() -> Void] = []

        init(owner: SurfaceRenderer, store: UIKitNodeStore) {
            self.owner = owner
            self.store = store
        }

        func send(node: UInt64, generation: Int32, payload: EventPayload) {
            guard live && !paused else { return }
            if ending && good == 0 { return }
            let observed = ending ? good : store.revision
            let action: () -> Void = { [weak self] in
                guard let self, self.live, let attachment = self.attachment else { return }
                self.sequence += 1
                self.tell {
                    try attachment.event(
                        node: node,
                        bindingGeneration: generation,
                        observed: observed,
                        sequence: self.sequence,
                        payload: payload
                    )
                }
            }
            if publishing {
                deferred.append(action)
            } else {
                action()
            }
        }

        func reportIsland(
            node: UInt64,
            envRev: UInt64,
            measureRev: UInt64,
            sequence: UInt64,
            widthPx: Int32,
            heightPx: Int32
        ) {
            guard live && !paused else { return }
            guard widthPx >= 0 && widthPx <= perigeeMaxIslandPx && heightPx >= 0 && heightPx <= perigeeMaxIslandPx else {
                return
            }
            let action: () -> Void = { [weak self] in
                guard let self, self.live, let attachment = self.attachment else { return }
                self.tell {
                    try attachment.islandReport(
                        node: node,
                        environment: envRev,
                        measureRev: measureRev,
                        sequence: sequence,
                        widthPx: widthPx,
                        heightPx: heightPx
                    )
                }
            }
            if publishing {
                deferred.append(action)
            } else {
                action()
            }
        }

        func drainAccepted() {
            guard live else { return }
            let items = deferred
            deferred.removeAll()
            items.forEach { $0() }
        }

        func repaint(_ paint: UIKitSurroundings) {
            // In-flight revisions still own their geometry, but must use the latest paint.
            staged = staged.mapValues { $0.replacing(paint: paint) }
            guard let current = store.surroundings else { return }
            store.repaint(current.replacing(paint: paint))
            owner.notifyEffectiveRootTheme()
        }

        func offer(_ surroundings: UIKitSurroundings) {
            guard let attachment else { return }
            owner.nextEnvironment += 1
            let revision = owner.nextEnvironment
            stagedOrder.append(revision)
            staged[revision] = surroundings
            while stagedOrder.count > SurfaceRenderer.maxStagedEnvironments {
                let oldest = stagedOrder.removeFirst()
                staged.removeValue(forKey: oldest)
            }
            do {
                try attachment.environment(revision: revision, environment: surroundings.environment)
            } catch let error as PerigeeError {
                let ended = error.code == .retired || error.code == .noMount
                if ended && owner.onTakeoverFailed == nil { return }
                owner.fail(code: error.code.rawValue.lowercased(), message: error.reason)
            } catch {
                owner.fail(code: "invalid", message: "\(error)")
            }
        }

        func receive(_ message: ToRenderer) {
            guard live, let attachment, message.target == attachment.target else { return }
            seen = max(seen, message.revision)
            if case .batch = message {
                if repairing { return }
                if message.revision <= store.revision {
                    if message.revision == store.revision {
                        tell { try attachment.ack(revision: message.revision) }
                    }
                    return
                }
            }
            guard let surroundings = staged[message.environment] else {
                repair()
                return
            }
            let prepared: UIKitNodeStore.Staged
            do {
                prepared = try store.stage(message)
            } catch let refusal as Refusal {
                if case .gap = refusal, case .batch = message {
                    repair()
                } else {
                    owner.fail(code: "incompatible", message: refusal.description)
                }
                return
            } catch {
                owner.fail(code: "incompatible", message: "\(error)")
                return
            }
            publish(message: message, prepared: prepared, surroundings: surroundings)
        }

        private func publish(
            message: ToRenderer,
            prepared: UIKitNodeStore.Staged,
            surroundings: UIKitSurroundings
        ) {
            // Acknowledging a batch does not establish that UIKit presented it.
            let revision = message.revision
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            CATransaction.setCompletionBlock { [weak self] in
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.live, self.store.rootView.window != nil,
                          self.store.revision >= revision else { return }
                    self.owner.drawn(revision)
                    if !self.confirmed, let usable = self.owner.usableRoot, usable(self.store.rootView) {
                        self.owner.confirmHealthy()
                    }
                }
            }
            publishing = true
            let changes = store.commit(
                prepared,
                revision: message.revision,
                envRev: message.environment,
                surroundings: surroundings,
                link: self
            )
            for node in changes.disconnected {
                node.disconnect()
            }
            for node in changes.reset {
                node.reset()
            }
            for node in changes.connected {
                node.connect()
            }
            publishing = false
            CATransaction.commit()
            owner.notifyEffectiveRootTheme()

            owner.onTakeoverFailed = nil
            good = message.revision
            if staged.count > 1 {
                stagedOrder.removeAll { $0 < message.environment }
                for key in staged.keys where key < message.environment {
                    staged.removeValue(forKey: key)
                }
            }
            repairing = false
            if let attachment {
                tell { try attachment.ack(revision: message.revision) }
            }
            if !deferred.isEmpty {
                drainAccepted()
            }
        }

        private func repair() {
            repairing = true
            if let attachment {
                tell { try attachment.resync(seen: seen) }
            }
        }

        func end(gone: [UIKitNode]) {
            guard live && !ending else { return }
            ending = true
            paused = false
            publishing = false
            deferred.removeAll()
            for node in gone + store.clear() {
                node.disconnect()
            }
            live = false
            attachment?.detach()
        }

        private func tell(_ call: () throws -> Void) {
            do {
                try call()
            } catch is PerigeeError {
                // Mount ended or another renderer took over; engine reports via MountEvent.
            } catch {
                // Non-engine error ignored during teardown.
            }
        }
    }

    @discardableResult
    public func start() -> Bool {
        precondition(connection == nil, "already started")
        let rootView = store.rootView
        for sub in rootView.subviews where sub.tag == perigeeManagedViewTag {
            sub.removeFromSuperview()
        }
        store = UIKitNodeStore(components: components, rootView: rootView)
        presented = 0
        let next = Connection(owner: self, store: store)
        connection = next
        do {
            next.attachment = try engine.attach(mount: mount) { [weak self, weak next] bytes in
                // Decode on the engine thread so the main thread only stages/commits.
                let decoded: Result<ToRenderer, Error>
                do {
                    decoded = .success(try PerigeeProtocol.decode(bytes))
                } catch {
                    decoded = .failure(error)
                }
                self?.post {
                    guard let self, let next, next.live else { return }
                    switch decoded {
                    case let .success(message):
                        next.receive(message)
                    case let .failure(error):
                        let code = (error as? ProtocolError)?.reason.rawValue ?? "malformed"
                        self.fail(code: code, message: "\(error)")
                    }
                }
            }
        } catch let error as PerigeeError {
            connection = nil
            if let rollback = onTakeoverFailed {
                onTakeoverFailed = nil
                rollback(error.reason)
                return false
            }
            onProblem(SurfaceProblem(code: error.code.rawValue.lowercased(), message: error.reason))
            return false
        } catch {
            connection = nil
            if let rollback = onTakeoverFailed {
                onTakeoverFailed = nil
                rollback("\(error)")
                return false
            }
            onProblem(SurfaceProblem(code: "invalid", message: "\(error)"))
            return false
        }
        if let newest {
            next.offer(newest)
        }
        return next.live
    }

    public func pauseInput() {
        connection?.paused = true
    }

    public func resumeInput() {
        connection?.paused = false
    }

    public func drainAccepted() {
        connection?.drainAccepted()
    }

    public func deliverDecoded(_ message: ToRenderer) {
        connection?.receive(message)
    }

    public func offer(_ surroundings: UIKitSurroundings) {
        surroundings.textPort?.setBaseDensity(Double(surroundings.environment.density))
        if surroundings == newest { return }
        let previous = newest
        newest = surroundings
        if let previous, previous.replacing(paint: surroundings).environment == surroundings.environment,
           previous.textPort === surroundings.textPort,
           previous.traitCollection.preferredContentSizeCategory == surroundings.traitCollection.preferredContentSizeCategory {
            connection?.repaint(surroundings)
        }
        connection?.offer(surroundings)
    }

    public func drawn(_ revision: UInt64) {
        if revision > presented {
            presented = revision
        }
    }

    public func confirmHealthy() {
        guard let active = connection, active.live, presented > 0, let attachment = active.attachment else { return }
        do {
            try attachment.confirmHealthy(seen: presented)
            active.confirmed = true
            allowance.reset()
        } catch {
            // Another renderer took over.
        }
    }

    public func stop(gone: [UIKitNode] = []) {
        connection?.end(gone: gone)
        connection = nil
    }

    public func recover(reason: String, gone: [UIKitNode] = []) {
        guard connection != nil else { return }
        stop(gone: gone)
        guard allowance.spend() else {
            fail(code: "renderer", message: reason)
            return
        }
        start()
    }

    private func fail(code: String, message: String) {
        let rollback = onTakeoverFailed
        onTakeoverFailed = nil
        stop()
        if let rollback {
            rollback(message)
            return
        }
        onProblem(SurfaceProblem(code: code, message: message))
    }
}
#endif
