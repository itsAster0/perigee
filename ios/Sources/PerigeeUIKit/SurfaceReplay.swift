#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Read-only snapshot of one rendered UIKit node, for headless/simulator contract tests.
public struct RenderedNode {
    public let id: UInt64
    public let controlId: String
    public let component: String
    public let parent: UInt64?
    public let props: Any
    public let shared: SharedProps
    public let binding: Binding
    public let rect: PxRect
    public let content: PxSize?
    public let measureRev: UInt64?
    public let view: UIView?
}

/// Public test seam driving the real `PerigeeUIKit` `SurfaceRenderer` + `UIKitNodeStore` + retained `UIView`s
/// against any `PerigeeEngine` with ZERO BoltFFI dependency.
public final class SurfaceReplay {
    private var waiting: [() -> Void] = []
    private let allowance = RepairAllowance()
    private var recordedProblems: [SurfaceProblem] = []
    public let renderer: SurfaceRenderer

    public var revision: UInt64 { renderer.store.revision }
    public var presented: UInt64 { renderer.presented }
    public var palette: UIKitPalette? { renderer.store.palette }
    public var problems: [SurfaceProblem] { recordedProblems }
    public var rootView: UIView { renderer.store.rootView }

    public init(
        engine: PerigeeEngine,
        registry: UIKitPlatformRegistry,
        mount: MountId = MountId(surface: 1, generation: 1),
        rootView: UIView = UIView()
    ) throws {
        let components = try registry.select(engine.components)
        var queueBox: (@escaping () -> Void) -> Void = { _ in }
        var problemBox: (SurfaceProblem) -> Void = { _ in }
        let renderer = SurfaceRenderer(
            engine: engine,
            mount: mount,
            components: components,
            rootView: rootView,
            post: { block in queueBox(block) },
            onProblem: { problem in problemBox(problem) },
            allowance: allowance
        )
        self.renderer = renderer
        queueBox = { [weak self] block in
            self?.waiting.append(block)
        }
        problemBox = { [weak self] problem in
            self?.recordedProblems.append(problem)
        }
    }

    public func attach(_ surroundings: UIKitSurroundings) {
        renderer.offer(surroundings)
        renderer.start()
    }

    public func attach(
        environment: Environment,
        palette: UIKitPalette = .defaultLight,
        textPort: TextKit2Port? = nil
    ) {
        attach(UIKitSurroundings(environment: environment, palette: palette, textPort: textPort))
    }

    public func offer(_ surroundings: UIKitSurroundings) {
        renderer.offer(surroundings)
    }

    public func offer(
        environment: Environment,
        palette: UIKitPalette = .defaultLight,
        textPort: TextKit2Port? = nil
    ) {
        offer(UIKitSurroundings(environment: environment, palette: palette, textPort: textPort))
    }

    public func deliver(_ message: ToRenderer) {
        renderer.deliverDecoded(message)
    }

    public func drain() {
        while !waiting.isEmpty {
            let block = waiting.removeFirst()
            block()
        }
    }

    public func emit(nodeId: UInt64, payload: EventPayload) {
        guard let node = renderer.store[nodeId] else {
            preconditionFailure("no node \(nodeId)")
        }
        node.emitter.emit(payload)
    }

    public func reportSize(nodeId: UInt64, widthPx: Int32, heightPx: Int32) {
        guard let node = renderer.store[nodeId] else {
            preconditionFailure("no node \(nodeId)")
        }
        node.reportSize(widthPx: widthPx, heightPx: heightPx)
    }

    public func confirmHealthy() {
        renderer.drawn(renderer.store.revision)
        renderer.confirmHealthy()
    }

    public func detach() {
        renderer.stop()
    }

    public func nodes() -> [RenderedNode] {
        var all: [RenderedNode] = []
        func visit(_ node: UIKitNode, parent: UInt64?) {
            all.append(snapshot(node, parent: parent))
            for child in node.children {
                visit(child, parent: node.id)
            }
        }
        for root in renderer.store.roots {
            visit(root, parent: nil)
        }
        return all
    }

    public func node(_ id: UInt64) -> RenderedNode? {
        guard let node = renderer.store[id] else { return nil }
        let parent: UInt64? = node.parent == perigeeSurfaceRootId ? nil : node.parent
        return snapshot(node, parent: parent)
    }

    private func snapshot(_ node: UIKitNode, parent: UInt64?) -> RenderedNode {
        RenderedNode(
            id: node.id,
            controlId: node.binding.id,
            component: node.binding.componentName,
            parent: parent,
            props: node.props,
            shared: node.shared,
            binding: node.handlers,
            rect: node.place.rect,
            content: node.place.content,
            measureRev: node.place.measureRev,
            view: node.view
        )
    }
}
#endif
