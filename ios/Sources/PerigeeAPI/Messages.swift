import Foundation

/// Which events have a handler on a node, and which handler generation owns them.
public struct Binding: Equatable, Hashable, Sendable {
    public let generation: Int32
    public let events: UInt32

    public static let none = Binding(generation: 0, events: 0)

    public init(generation: Int32, events: UInt32) {
        self.generation = generation
        self.events = events
    }

    public func has(_ event: UInt8) -> Bool {
        guard event >= 1 && event <= 32 else { return false }
        return (events & (UInt32(1) << UInt32(event - 1))) != 0
    }
}

/// Tree mutation operations sent from the engine to the renderer inside a `Batch`.
public enum Op: Equatable, Sendable {
    case create(id: UInt64, kind: UInt16)
    case set(id: UInt64, props: PropSet)
    case reset(id: UInt64, prop: UInt16)
    case insert(id: UInt64, parent: UInt64, index: Int32)
    /// Index counts after the node has left its previous parent/slot.
    case move(id: UInt64, parent: UInt64, index: Int32)
    /// Removes the node and its subtree.
    case remove(id: UInt64)
    case bind(id: UInt64, binding: Binding)
    case place(id: UInt64, rect: PxRect, content: PxSize?, measureRev: UInt64?)
    case shiftChildren(parent: UInt64, start: UInt32, count: UInt32, dx: Int32, dy: Int32)
    case setText(id: UInt64, prop: UInt16, text: String)

    public var id: UInt64 {
        switch self {
        case let .create(id, _),
             let .set(id, _),
             let .reset(id, _),
             let .insert(id, _, _),
             let .move(id, _, _),
             let .remove(id),
             let .bind(id, _),
             let .place(id, _, _, _),
             let .setText(id, _, _):
            return id
        case let .shiftChildren(parent, _, _, _, _):
            return parent
        }
    }
}

/// Incremental revision batch sent from engine to renderer.
public struct Batch: Equatable, Sendable {
    public let target: Target
    /// The revision this batch builds upon.
    public let base: UInt64
    public let revision: UInt64
    public let environment: UInt64
    public let ops: [Op]

    public init(target: Target, base: UInt64, revision: UInt64, environment: UInt64, ops: [Op]) {
        self.target = target
        self.base = base
        self.revision = revision
        self.environment = environment
        self.ops = ops
    }
}

/// Full node description inside a `Snapshot`.
public struct NodeRecord: Equatable, Sendable {
    public let id: UInt64
    public let kind: UInt16
    public let parent: UInt64?
    public let props: PropSet
    public let binding: Binding
    public let rect: PxRect
    public let content: PxSize?
    public let measureRev: UInt64?

    public init(
        id: UInt64,
        kind: UInt16,
        parent: UInt64?,
        props: PropSet,
        binding: Binding,
        rect: PxRect,
        content: PxSize?,
        measureRev: UInt64? = nil
    ) {
        self.id = id
        self.kind = kind
        self.parent = parent
        self.props = props
        self.binding = binding
        self.rect = rect
        self.content = content
        self.measureRev = measureRev
    }
}

/// Full tree snapshot sent on initial attachment or resync repair.
public struct Snapshot: Equatable, Sendable {
    public let target: Target
    public let revision: UInt64
    public let environment: UInt64
    /// Parents before children, siblings in order.
    public let nodes: [NodeRecord]

    public init(target: Target, revision: UInt64, environment: UInt64, nodes: [NodeRecord]) {
        self.target = target
        self.revision = revision
        self.environment = environment
        self.nodes = nodes
    }
}

/// Messages sent from the engine to a renderer.
public enum ToRenderer: Equatable, Sendable {
    case batch(Batch)
    case snapshot(Snapshot)

    public var target: Target {
        switch self {
        case let .batch(b): return b.target
        case let .snapshot(s): return s.target
        }
    }

    public var revision: UInt64 {
        switch self {
        case let .batch(b): return b.revision
        case let .snapshot(s): return s.revision
        }
    }

    public var environment: UInt64 {
        switch self {
        case let .batch(b): return b.environment
        case let .snapshot(s): return s.environment
        }
    }
}

/// User/control event sent from renderer to engine.
public struct Event: Equatable, Sendable {
    public let target: Target
    public let node: UInt64
    public let bindingGeneration: Int32
    /// The revision visible on screen when the event occurred.
    public let observed: UInt64
    public let event: UInt8
    public let sequence: UInt64
    public let payload: PropSet

    public init(
        target: Target,
        node: UInt64,
        bindingGeneration: Int32,
        observed: UInt64,
        event: UInt8,
        sequence: UInt64,
        payload: PropSet
    ) {
        self.target = target
        self.node = node
        self.bindingGeneration = bindingGeneration
        self.observed = observed
        self.event = event
        self.sequence = sequence
        self.payload = payload
    }
}

/// Acknowledgment of a published revision.
public struct Ack: Equatable, Sendable {
    public let target: Target
    public let revision: UInt64

    public init(target: Target, revision: UInt64) {
        self.target = target
        self.revision = revision
    }
}

/// Attachment lifecycle control messages.
public enum ControlKind: UInt8, CaseIterable, Equatable, Hashable, Sendable {
    case attach = 1
    case detach = 2
    case resync = 3
    case confirmHealthy = 4
}

/// Control frame sent from renderer to engine.
public struct Control: Equatable, Sendable {
    public let target: Target
    public let kind: ControlKind
    /// The newest revision that arrived, published or not.
    public let seen: UInt64

    public init(target: Target, kind: ControlKind, seen: UInt64) {
        self.target = target
        self.kind = kind
        self.seen = seen
    }
}

/// Surroundings update sent from renderer to engine.
public struct EnvUpdate: Equatable, Sendable {
    public let target: Target
    public let revision: UInt64
    public let environment: Environment

    public init(target: Target, revision: UInt64, environment: Environment) {
        self.target = target
        self.revision = revision
        self.environment = environment
    }
}

/// Island intrinsic size report sent from renderer to engine.
public struct IslandReport: Equatable, Sendable {
    public let target: Target
    public let node: UInt64
    public let environment: UInt64
    public let measureRev: UInt64
    public let sequence: UInt64
    public let widthPx: Int32
    public let heightPx: Int32

    public init(
        target: Target,
        node: UInt64,
        environment: UInt64,
        measureRev: UInt64,
        sequence: UInt64,
        widthPx: Int32,
        heightPx: Int32
    ) {
        self.target = target
        self.node = node
        self.environment = environment
        self.measureRev = measureRev
        self.sequence = sequence
        self.widthPx = widthPx
        self.heightPx = heightPx
    }
}

/// Messages sent from a renderer to the engine.
public enum ToEngine: Equatable, Sendable {
    case event(Event)
    case ack(Ack)
    case control(Control)
    case surroundings(EnvUpdate)
    case islandReport(IslandReport)

    public var target: Target {
        switch self {
        case let .event(m): return m.target
        case let .ack(m): return m.target
        case let .control(m): return m.target
        case let .surroundings(m): return m.target
        case let .islandReport(m): return m.target
        }
    }
}
