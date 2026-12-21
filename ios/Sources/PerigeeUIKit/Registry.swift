#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Native UIKit plugin registering one or more component bindings.
public protocol UIKitPerigeePlugin {
    var id: String { get }
    func register(registrar: UIKitPlatformRegistrar)
}

/// Registrar handed to `UIKitPerigeePlugin.register`.
public protocol UIKitPlatformRegistrar: AnyObject {
    func component<B: UIKitComponentBinding>(_ binding: B)
}

/// One UIKit control implementation for a component descriptor.
/// Built-ins and external plugins use this exact same public contract.
public protocol UIKitComponentBinding: AnyObject {
    associatedtype Codec: ComponentCodec
    typealias Props = Codec.Props

    var codec: Codec { get }
    /// Unique control ID, e.g. `@perigee/uikit-button`.
    var id: String { get }
    /// Design set name, e.g. `@perigee/uikit` or `retro`.
    var design: String { get }
    var behaviors: [String] { get }
    var variants: [String] { get }
    var metrics: [String: ControlMetrics] { get }

    /// Creates the single retained `UIView` owned by this node.
    func makeView(scope: UIKitNodeScope<Props>) -> UIView

    /// Updates props, shared decoration, accessibility, and geometry-dependent state on the retained view.
    func updateView(_ view: UIView, scope: UIKitNodeScope<Props>)

    /// Paint-only appearance update for palette/theme switches. Must NOT trigger layout.
    func updateAppearance(_ view: UIView, scope: UIKitNodeScope<Props>)

    /// Returns the subview that hosts child `UIView`s (defaults to `view`).
    func childContainer(for view: UIView) -> UIView

    /// How many detached views of this control the renderer may keep for reuse. 0 turns reuse off.
    var recycleLimit: Int { get }

    /// Clears a detached `view` so another node of this control can reuse it.
    /// Return false to discard it instead.
    func recycleView(_ view: UIView) -> Bool

    /// Applies a change to the node's handlers alone, without a full `updateView`.
    /// Return false to fall back to `updateView`.
    func updateEmitter(_ view: UIView, scope: UIKitNodeScope<Props>) -> Bool

    func connect(scope: UIKitNodeScope<Props>)
    func reset(scope: UIKitNodeScope<Props>)
    func disconnect(scope: UIKitNodeScope<Props>)
}

public extension UIKitComponentBinding {
    var variants: [String] { [] }
    var metrics: [String: ControlMetrics] { [:] }

    func updateAppearance(_ view: UIView, scope: UIKitNodeScope<Props>) {
        updateView(view, scope: scope)
    }

    func childContainer(for view: UIView) -> UIView { view }
    var recycleLimit: Int { 0 }
    func recycleView(_ view: UIView) -> Bool { false }
    func updateEmitter(_ view: UIView, scope: UIKitNodeScope<Props>) -> Bool { false }
    func connect(scope: UIKitNodeScope<Props>) {}
    func reset(scope: UIKitNodeScope<Props>) {}
    func disconnect(scope: UIKitNodeScope<Props>) {}
}

/// Type-erased wrapper around a `UIKitComponentBinding` used by `UIKitPlatformRegistry` and `NodeStore`.
public final class AnyUIKitComponentBinding {
    public let id: String
    public let design: String
    public let componentName: String
    public let componentVersion: String
    public let fingerprint: UInt64
    public let behaviors: [String]
    public let variants: [String]
    public let metrics: [String: ControlMetrics]
    public let initialProps: Any
    public let recycleLimit: Int

    private let _setProp: (Any, UInt16, PropValue) throws -> Any
    private let _resetProp: (Any, UInt16) throws -> Any
    private let _propsEqual: (Any, Any) -> Bool
    private let _makeView: (UIKitNode) -> UIView
    private let _updateView: (UIView, UIKitNode) -> Void
    private let _updateAppearance: (UIView, UIKitNode) -> Void
    private let _childContainer: (UIView) -> UIView
    private let _recycleView: (UIView) -> Bool
    private let _updateEmitter: (UIView, UIKitNode) -> Bool
    private let _connect: (UIKitNode) -> Void
    private let _reset: (UIKitNode) -> Void
    private let _disconnect: (UIKitNode) -> Void

    public init<B: UIKitComponentBinding>(_ binding: B) {
        self.id = binding.id
        self.design = binding.design
        self.componentName = binding.codec.name
        self.componentVersion = binding.codec.version
        self.fingerprint = binding.codec.fingerprint
        self.behaviors = binding.behaviors
        self.variants = binding.variants
        self.metrics = binding.metrics
        self.initialProps = binding.codec.initial
        self.recycleLimit = binding.recycleLimit

        self._setProp = { props, id, value in
            let typed = props as! B.Props
            return try binding.codec.set(typed, id: id, value: value)
        }
        self._resetProp = { props, id in
            let typed = props as! B.Props
            return try binding.codec.reset(typed, id: id)
        }
        self._propsEqual = { lhs, rhs in
            guard let a = lhs as? B.Props, let b = rhs as? B.Props else { return false }
            return a == b
        }
        self._makeView = { node in
            binding.makeView(scope: UIKitNodeScope<B.Props>(node: node))
        }
        self._updateView = { view, node in
            binding.updateView(view, scope: UIKitNodeScope<B.Props>(node: node))
        }
        self._updateAppearance = { view, node in
            binding.updateAppearance(view, scope: UIKitNodeScope<B.Props>(node: node))
        }
        self._childContainer = { view in
            binding.childContainer(for: view)
        }
        self._recycleView = { view in
            binding.recycleView(view)
        }
        self._updateEmitter = { view, node in
            binding.updateEmitter(view, scope: UIKitNodeScope<B.Props>(node: node))
        }
        self._connect = { node in
            binding.connect(scope: UIKitNodeScope<B.Props>(node: node))
        }
        self._reset = { node in
            binding.reset(scope: UIKitNodeScope<B.Props>(node: node))
        }
        self._disconnect = { node in
            binding.disconnect(scope: UIKitNodeScope<B.Props>(node: node))
        }
    }

    func setProp(_ props: Any, id: UInt16, value: PropValue) throws -> Any {
        try _setProp(props, id, value)
    }

    func resetProp(_ props: Any, id: UInt16) throws -> Any {
        try _resetProp(props, id)
    }

    func propsEqual(_ lhs: Any, _ rhs: Any) -> Bool {
        _propsEqual(lhs, rhs)
    }

    func makeView(for node: UIKitNode) -> UIView {
        _makeView(node)
    }

    func updateView(_ view: UIView, for node: UIKitNode) {
        _updateView(view, node)
    }

    func updateAppearance(_ view: UIView, for node: UIKitNode) {
        _updateAppearance(view, node)
    }

    func childContainer(for view: UIView) -> UIView {
        _childContainer(view)
    }

    func recycleView(_ view: UIView) -> Bool {
        _recycleView(view)
    }

    func updateEmitter(_ view: UIView, for node: UIKitNode) -> Bool {
        _updateEmitter(view, node)
    }

    func connect(node: UIKitNode) {
        _connect(node)
    }

    func reset(node: UIKitNode) {
        _reset(node)
    }

    func disconnect(node: UIKitNode) {
        _disconnect(node)
    }
}

/// Errors thrown during registry validation or live design resolution.
public enum RegistryError: Error, Equatable, CustomStringConvertible, Sendable {
    case duplicateControl(controlId: String, firstPlugin: String, secondPlugin: String)
    case missingControl(component: String, controlId: String?)
    case ambiguousControl(component: String, candidates: [String])
    case incompatibleControl(component: String, controlId: String, reasons: [String])

    public var description: String {
        switch self {
        case let .duplicateControl(controlId, firstPlugin, secondPlugin):
            return "\(secondPlugin) and \(firstPlugin) both register \(controlId)"
        case let .missingControl(component, controlId):
            if let controlId {
                return "\(component): no control is called \(controlId)"
            }
            return "\(component): nothing draws it"
        case let .ambiguousControl(component, candidates):
            return "\(component): choose between \(candidates.sorted().joined(separator: " and "))"
        case let .incompatibleControl(component, controlId, reasons):
            return "\(component): \(controlId) \(reasons.joined(separator: ", "))"
        }
    }
}

/// Retained catalog of all UIKit controls registered by plugins, supporting live `selectDesign` validation.
public final class UIKitPlatformRegistry {
    public let design: String?
    public let overrides: [String: String]

    private var orderedIds: [String] = []
    private var bindings: [String: AnyUIKitComponentBinding] = [:]

    public init(
        plugins: [UIKitPerigeePlugin],
        design: String? = nil,
        overrides: [String: String] = [:]
    ) throws {
        self.design = design
        self.overrides = overrides

        var owners: [String: String] = [:]
        final class RegistrarImpl: UIKitPlatformRegistrar {
            var currentPluginId = ""
            var error: RegistryError?
            var owners: [String: String] = [:]
            var orderedIds: [String] = []
            var bindings: [String: AnyUIKitComponentBinding] = [:]

            func component<B: UIKitComponentBinding>(_ binding: B) {
                guard error == nil else { return }
                let erased = AnyUIKitComponentBinding(binding)
                if let existing = owners[erased.id] {
                    error = .duplicateControl(controlId: erased.id, firstPlugin: existing, secondPlugin: currentPluginId)
                    return
                }
                owners[erased.id] = currentPluginId
                orderedIds.append(erased.id)
                bindings[erased.id] = erased
            }
        }

        let collector = RegistrarImpl()
        for plugin in plugins {
            collector.currentPluginId = plugin.id
            plugin.register(registrar: collector)
            if let err = collector.error {
                throw err
            }
        }
        owners = collector.owners
        _ = owners
        self.orderedIds = collector.orderedIds
        self.bindings = collector.bindings
    }

    /// Control descriptors sent to the engine for verification and selection.
    public var controls: [ControlSpec] {
        orderedIds.compactMap { id in
            guard let b = bindings[id] else { return nil }
            return ControlSpec(
                id: b.id,
                design: b.design,
                component: b.componentName,
                fingerprint: b.fingerprint,
                behaviors: b.behaviors,
                variants: b.variants
            )
        }
    }

    public func binding(for id: String) -> AnyUIKitComponentBinding? {
        bindings[id]
    }

    /// Merges the control metrics declared by a set of active component bindings.
    public static func controlMetrics(for components: [AnyUIKitComponentBinding]) -> [String: ControlMetrics] {
        var result: [String: ControlMetrics] = [:]
        for component in components {
            for (key, value) in component.metrics {
                result[key] = value
            }
        }
        return result
    }

    /// Maps engine component choices (1-based on wire) into retained bindings.
    public func select(_ components: [ComponentChoice]) throws -> [AnyUIKitComponentBinding] {
        try components.map { choice in
            guard let controlId = choice.control else {
                throw RegistryError.missingControl(component: choice.name, controlId: nil)
            }
            guard let binding = bindings[controlId] else {
                throw RegistryError.missingControl(component: choice.name, controlId: controlId)
            }
            return binding
        }
    }

    /// Resolves and validates a complete compatible set of bindings for a live design switch
    /// before touching any live surface.
    public func resolve(
        components: [ComponentChoice],
        design: String? = nil,
        overrides: [String: String] = [:]
    ) throws -> [AnyUIKitComponentBinding] {
        let knownComponents = Set(components.map(\.name))
        for (component, provider) in overrides where !knownComponents.contains(component) {
            throw RegistryError.missingControl(component: component, controlId: provider)
        }
        let baseline = try select(components)
        return try zip(components, baseline).map { choice, base in
            let candidate = try resolveOne(component: choice.name, design: design, overrides: overrides)
            try validateCompatibility(component: choice.name, baseline: base, candidate: candidate)
            return candidate
        }
    }

    private func resolveOne(
        component: String,
        design: String?,
        overrides: [String: String]
    ) throws -> AnyUIKitComponentBinding {
        if let overrideId = overrides[component] {
            guard let binding = bindings[overrideId] else {
                throw RegistryError.missingControl(component: component, controlId: overrideId)
            }
            return binding
        }
        let all = orderedIds.compactMap { bindings[$0] }.filter { $0.componentName == component }
        let preferred = design.map { d in all.filter { $0.design == d } } ?? []
        if preferred.count == 1 {
            return preferred[0]
        }
        if preferred.isEmpty, let requested = design, let fallbackDesign = self.design, fallbackDesign != requested {
            let fallback = all.filter { $0.design == fallbackDesign }
            if fallback.count == 1 {
                return fallback[0]
            }
        }
        if preferred.isEmpty && all.count == 1 {
            return all[0]
        }
        if all.isEmpty {
            throw RegistryError.missingControl(component: component, controlId: nil)
        }
        throw RegistryError.ambiguousControl(component: component, candidates: all.map(\.id))
    }

    private func validateCompatibility(
        component: String,
        baseline: AnyUIKitComponentBinding,
        candidate: AnyUIKitComponentBinding
    ) throws {
        var gaps: [String] = []
        if candidate.componentName != component {
            gaps.append("draws a different component (\(candidate.componentName))")
        } else {
            if candidate.fingerprint != baseline.fingerprint {
                gaps.append("was built from a different descriptor")
            }
            let candidateBehaviors = Set(candidate.behaviors)
            for behavior in baseline.behaviors where !candidateBehaviors.contains(behavior) {
                gaps.append("lacks the behavior `\(behavior)`")
            }
            let candidateVariants = Set(candidate.variants)
            for variant in baseline.variants where !candidateVariants.contains(variant) {
                gaps.append("lacks the variant `\(variant)`")
            }
            for metricKey in baseline.metrics.keys where candidate.metrics[metricKey] == nil {
                gaps.append("is missing required metric `\(metricKey)`")
            }
        }
        if !gaps.isEmpty {
            throw RegistryError.incompatibleControl(component: component, controlId: candidate.id, reasons: gaps)
        }
    }
}
#endif
