import Foundation

/// Host memory pressure level forwarded to the engine to trim reconstructible caches.
public enum MemoryPressure: UInt8, Equatable, Hashable, Sendable {
    case moderate = 1
    case critical = 2
}

/// Engine error codes shared across every transport backend.
public enum ErrorCode: String, Equatable, Hashable, Sendable {
    case stopped
    case noMount
    case retired
    case full
    case invalid
    case `protocol`
    case malformed
    case incompatible
    case unavailable
    case panicked
}

/// Structured error returned by a `PerigeeEngine` or `Attachment`.
public struct PerigeeError: Error, Equatable, CustomStringConvertible, Sendable {
    public let code: ErrorCode
    public let reason: String

    public init(code: ErrorCode, reason: String) {
        self.code = code
        self.reason = reason
    }

    public var description: String {
        "\(code.rawValue): \(reason)"
    }
}

/// Host-supplied startup paths and key-value configuration forwarded to an app's native bridge.
public struct HostConfig: Equatable, Hashable, Sendable {
    public var dataDir: String?
    public var cacheDir: String?
    public var entries: [String: String]

    public init(
        dataDir: String? = nil,
        cacheDir: String? = nil,
        entries: [String: String] = [:]
    ) {
        self.dataDir = dataDir
        self.cacheDir = cacheDir
        self.entries = entries
    }
}

/// Component entry in engine numbering order (1-based on the wire) and its selected control ID.
public struct ComponentChoice: Equatable, Hashable, Sendable {
    public let name: String
    public let control: String?

    public init(name: String, control: String?) {
        self.name = name
        self.control = control
    }
}

/// Native control descriptor passed to the engine for compatibility verification and selection.
public struct ControlSpec: Equatable, Hashable, Sendable {
    public let id: String
    public let design: String
    public let component: String
    public let fingerprint: UInt64
    public let behaviors: [String]
    public let variants: [String]

    public init(
        id: String,
        design: String,
        component: String,
        fingerprint: UInt64,
        behaviors: [String],
        variants: [String] = []
    ) {
        self.id = id
        self.design = design
        self.component = component
        self.fingerprint = fingerprint
        self.behaviors = behaviors
        self.variants = variants
    }
}

/// Lifecycle and recovery signals emitted for a mount.
public enum MountEventKind: String, Equatable, Hashable, Sendable {
    case started
    case firstFrameApplied
    case healthy
    /// Layout blocked; the last good frame stays visible.
    case blockedKeepFrame
    /// Layout blocked; the host should display its fallback screen.
    case blockedFallback
    case resumed
    case rendererLost
    case contained
    case warning
    case reportsDropped
    case failed
    case disposed
}

/// One mount lifecycle notification emitted on the engine thread.
public struct MountEvent: Equatable, Hashable, Sendable {
    public let mount: MountId
    public let kind: MountEventKind
    public let code: String
    public let phase: String
    public let incident: UInt64
    /// Diagnostic message for logs only; never show directly to end users.
    public let message: String
    public let count: Int32

    public init(
        mount: MountId,
        kind: MountEventKind,
        code: String = "",
        phase: String = "",
        incident: UInt64 = 0,
        message: String = "",
        count: Int32 = 0
    ) {
        self.mount = mount
        self.kind = kind
        self.code = code
        self.phase = phase
        self.incident = incident
        self.message = message
        self.count = count
    }
}

public typealias MountListener = @Sendable (MountEvent) -> Void
public typealias MessageListener = @Sendable (Data) -> Void

/// Opaque token returned when registering a mount listener so it can be removed later.
public struct ListenerToken: Equatable, Hashable, Sendable {
    public let id: UInt64
    public init(id: UInt64) { self.id = id }
}

/// Transport-independent engine contract. Zero BoltFFI dependency.
public protocol PerigeeEngine: AnyObject {
    /// Selected components in wire kind order (1-based).
    var components: [ComponentChoice] { get }

    /// Loads the bundle off the main thread and returns its content hash.
    func loadBundle(targeting: [String: String]) throws -> String

    /// Mounts a surface with initial surroundings and optional plain host data.
    func mount(surface: Int32, environment: Environment, input: PerigeeData?, headless: Bool) throws -> MountId
    func mount(surface: Int32, environment: Environment, input: PerigeeData?, headless: Bool, grants: [String]) throws -> MountId

    /// Prepares a live design/control override switch to take effect on the next attachment.
    func prepareDesign(mount: MountId, design: String?, overrides: [String: String]) throws

    /// Replaces the latest input value not yet observed by scripts.
    func updateInput(mount: MountId, value: PerigeeData?) throws

    /// Attaches a renderer to `mount`, retiring any prior attachment. First message is a snapshot.
    func attach(mount: MountId, listener: @escaping MessageListener) throws -> Attachment

    /// Disposes `mount`; `.disposed` follows once resources are released.
    func dispose(mount: MountId)

    /// Replaces user grants for the active mount on `surface`.
    func setSurfaceGrants(surface: Int32, grants: [String]) throws

    /// Revokes `grant` across all active/pending mounts and headless contexts.
    func revokeGrant(_ grant: String) throws

    /// Retires `session`, cancelling work, releasing leases, and unmounting its surfaces.
    func retireSession(_ session: UInt64) throws

    /// Signals host memory pressure so the engine trims reconstructible caches.
    func memoryPressure(_ level: MemoryPressure) throws

    @discardableResult
    func addListener(_ listener: @escaping MountListener) -> ListenerToken
    func removeListener(_ token: ListenerToken)

    /// Ends every mount and releases engine resources.
    func close()
}

public extension PerigeeEngine {
    func mount(surface: Int32, environment: Environment, input: PerigeeData?, headless: Bool, grants: [String]) throws -> MountId {
        guard grants.isEmpty else {
            throw PerigeeError(code: .unavailable, reason: "Initial grants unsupported")
        }
        return try mount(surface: surface, environment: environment, input: input, headless: headless)
    }

    func loadBundle() throws -> String {
        try loadBundle(targeting: [:])
    }

    func mount(surface: Int32, environment: Environment, input: PerigeeData? = nil) throws -> MountId {
        try mount(surface: surface, environment: environment, input: input, headless: false)
    }

    func setSurfaceGrants(surface: Int32, grants: [String]) throws {}
    func revokeGrant(_ grant: String) throws {}
    func retireSession(_ session: UInt64) throws {}
    func memoryPressure(_ level: MemoryPressure) throws {}
}

/// One renderer connection to a mount. Retired automatically on `detach()` or takeover.
public protocol Attachment: AnyObject {
    var target: Target { get }

    func environment(revision: UInt64, environment: Environment) throws
    func event(node: UInt64, bindingGeneration: Int32, observed: UInt64, sequence: UInt64, payload: EventPayload) throws
    func islandReport(
        node: UInt64,
        environment: UInt64,
        measureRev: UInt64,
        sequence: UInt64,
        widthPx: Int32,
        heightPx: Int32
    ) throws
    func ack(revision: UInt64) throws
    func resync(seen: UInt64) throws
    func confirmHealthy(seen: UInt64) throws
    func detach()
}

/// Renderer-free work. Deadlines and event lifetimes are durations in milliseconds.
public protocol HeadlessEngine: AnyObject {
    func startHeadless(environment: Environment, input: PerigeeData?, channels: [String], grants: [String], deadlineMs: UInt64) throws -> UInt64
    func sendHostEvent(channel: String, payload: PerigeeData, ttlMs: UInt64) throws
    func cancelHeadless(context: UInt64) throws
}
