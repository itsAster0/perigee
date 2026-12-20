import Foundation

/// Plain data that can cross a native integration boundary into scripts.
public enum NativeValue: Equatable, Hashable, Sendable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case list([NativeValue])
    case record([String: NativeValue])

    public static func finiteNumber(_ value: Double) throws -> NativeValue {
        guard value.isFinite else {
            throw NativeIntegrationException(
                error: .invalidConfiguration,
                message: "number must be finite"
            )
        }
        return .number(value)
    }

    public func toData() -> PerigeeData {
        switch self {
        case .null: return .null
        case let .bool(v): return .bool(v)
        case let .number(v): return .number(v)
        case let .string(v): return .string(v)
        case let .list(items): return .array(items.map { $0.toData() })
        case let .record(fields): return .object(fields.mapValues { $0.toData() })
        }
    }
}

/// Platform build, Info.plist, entitlement, or runtime requirement declared by a `NativeIntegrationPlugin`.
public enum NativeRequirementKind: String, Equatable, Hashable, Sendable {
    case usageDescription
    case entitlement
    case permission
    case manifestEntry
    case dependency
    case receiver
    case lifecycle
}

/// One requirement that the host must explicitly accept for a target platform.
public struct NativeRequirement: Equatable, Hashable, Sendable {
    public let kind: NativeRequirementKind
    public let name: String
    public let value: String?

    public init(kind: NativeRequirementKind, name: String, value: String? = nil) {
        precondition(!name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, "requirement name must not be blank")
        self.kind = kind
        self.name = name
        self.value = value
    }
}

/// A validated OS or host event routed to a channel handler or live consumer.
public struct NativeEvent: Equatable, Hashable, Sendable {
    public let channel: String
    public let payload: NativeValue
    /// Millisecond timestamp at which this event expires (`clockMs() >= expiresAtMs`), or `nil` if none.
    public let expiresAtMs: Int64?

    public init(channel: String, payload: NativeValue, expiresAtMs: Int64? = nil) {
        precondition(!channel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, "event channel must not be blank")
        self.channel = channel
        self.payload = payload
        self.expiresAtMs = expiresAtMs
    }
}

/// Process-level lifecycle transitions owned by the host application.
public enum HostLifecycleEvent: String, Equatable, Hashable, Sendable {
    case startup
    case foreground
    case background
    case teardown
}

/// Process-wide lifecycle listener registered once per host.
public typealias AppLifecycleListener = @Sendable (HostLifecycleEvent) -> Void

/// Opaque token identifying a live scene or activity without retaining platform view controllers.
public struct SceneToken: Equatable, Hashable, Sendable {
    public let id: UInt64
    public let name: String

    public init(id: UInt64, name: String) {
        self.id = id
        self.name = name
    }
}

/// Listener scoped to a single scene or activity instance.
public protocol SceneLifecycleListener: AnyObject {
    func onAttach(sceneToken: SceneToken)
    func onDetach(sceneToken: SceneToken)
}

/// Live consumer of `NativeEvent`s, such as a headless context or subscription bridge.
public typealias NativeEventConsumer = @Sendable (NativeEvent) -> Bool

/// Schedules native event delivery off the OS callback thread.
public protocol EventDispatcher: Sendable {
    func dispatch(_ block: @escaping @Sendable () -> Void)
}

/// Closure-backed `EventDispatcher`.
public struct ClosureEventDispatcher: EventDispatcher {
    private let handler: @Sendable (@escaping @Sendable () -> Void) -> Void

    public init(_ handler: @escaping @Sendable (@escaping @Sendable () -> Void) -> Void) {
        self.handler = handler
    }

    public func dispatch(_ block: @escaping @Sendable () -> Void) {
        handler(block)
    }
}

/// Checks whether an OS runtime permission is currently granted.
public protocol PermissionChecker: Sendable {
    func isGranted(_ permission: String) -> Bool
}

/// Closure-backed `PermissionChecker`.
public struct ClosurePermissionChecker: PermissionChecker {
    private let check: @Sendable (String) -> Bool

    public init(_ check: @escaping @Sendable (String) -> Bool) {
        self.check = check
    }

    public func isGranted(_ permission: String) -> Bool {
        check(permission)
    }
}

/// Extension registrar passed to `NativeIntegrationPlugin.register`.
public protocol NativeRegistrar: AnyObject {
    func requirement(_ requirement: NativeRequirement) throws
    func appListener(_ listener: @escaping AppLifecycleListener)
    func sceneListener(_ factory: @escaping () -> SceneLifecycleListener)
    func receiver(channel: String, handler: @escaping @Sendable (NativeEvent) -> Void) throws
}

/// Platform-neutral contract implemented by native integration plugins.
public protocol NativeIntegrationPlugin {
    var id: String { get }
    var platforms: Set<String> { get }
    var requiresPlugins: Set<String> { get }
    func register(registrar: NativeRegistrar) throws
}

public extension NativeIntegrationPlugin {
    var requiresPlugins: Set<String> { [] }
}

public enum NativeIntegrationError: String, Equatable, Hashable, Sendable {
    case duplicatePlugin
    case missingDependency
    case unacceptedRequirement
    case conflictingRequirement
    case conflictingReceiver
    case requiredPluginMissing
    case permissionDenied
    case invalidConfiguration
}

public struct NativeIntegrationException: Error, Equatable, CustomStringConvertible, Sendable {
    public let error: NativeIntegrationError
    public let message: String

    public init(error: NativeIntegrationError, message: String) {
        self.error = error
        self.message = message
    }

    public var description: String {
        "\(error.rawValue): \(message)"
    }
}

/// Result of checking required and optional plugin capabilities for the active platform.
public struct CapabilityReport: Equatable, Hashable, Sendable {
    public let platform: String
    public let availableOptional: Set<String>
    public let missingOptional: Set<String>

    public init(platform: String, availableOptional: Set<String>, missingOptional: Set<String>) {
        self.platform = platform
        self.availableOptional = availableOptional
        self.missingOptional = missingOptional
    }
}

/// Outcome of submitting a `NativeEvent` to `NativeIntegrationHost.dispatchEvent`.
public enum EventDispatchResult: String, Equatable, Hashable, Sendable {
    case dispatched
    case queued
    case expired
    case queueFull
    case tornDown
}

/// Snapshot of event delivery counters owned by `NativeIntegrationHost`.
public struct EventStats: Equatable, Hashable, Sendable {
    public let delivered: Int64
    public let expired: Int64
    public let droppedFull: Int64
    public let rejected: Int64
    public let queued: Int
    public let queuedBytes: Int

    public init(
        delivered: Int64,
        expired: Int64,
        droppedFull: Int64,
        rejected: Int64,
        queued: Int,
        queuedBytes: Int = 0
    ) {
        self.delivered = delivered
        self.expired = expired
        self.droppedFull = droppedFull
        self.rejected = rejected
        self.queued = queued
        self.queuedBytes = queuedBytes
    }
}

/// Thread-safe coordinator owned by the app host.
///
/// Validates plugin composition and platform requirements at construction time, owns process and
/// scene lifecycle fan-out, tracks permission-bound jobs with revocation callbacks, and routes
/// `NativeEvent`s off the caller thread with expiry and bounded queueing.
public final class NativeIntegrationHost: @unchecked Sendable {
    public static let defaultMaxQueuedEvents: Int = 64
    public static let defaultMaxQueuedBytes: Int = 256 * 1024

    private struct PermissionJob {
        let permission: String
        let onRevoked: () -> Void
    }

    private struct QueuedEvent {
        let event: NativeEvent
        let bytes: Int
    }

    private enum DeferredDelivery {
        case receiver(event: NativeEvent, bytes: Int, handler: @Sendable (NativeEvent) -> Void)
        case consumer(event: NativeEvent, bytes: Int)

        var event: NativeEvent {
            switch self {
            case let .receiver(event, _, _): return event
            case let .consumer(event, _): return event
            }
        }

        var bytes: Int {
            switch self {
            case let .receiver(_, bytes, _): return bytes
            case let .consumer(_, bytes): return bytes
            }
        }
    }

    private enum DeliveryWork {
        case receiver(event: NativeEvent, handler: @Sendable (NativeEvent) -> Void)
        case consumer(event: NativeEvent, target: NativeEventConsumer)
    }

    public let platform: String
    public let activePlugins: Set<String>
    public let requirements: Set<NativeRequirement>

    private let skippedPluginPlatforms: [String: Set<String>]
    private let appListeners: [AppLifecycleListener]
    private let sceneListenerFactories: [() -> SceneLifecycleListener]
    private let receivers: [String: @Sendable (NativeEvent) -> Void]
    private let dispatcher: EventDispatcher
    private let clockMs: @Sendable () -> Int64
    private let maxQueuedEvents: Int
    private let maxQueuedBytes: Int

    private let lock = NSLock()
    private var started = false
    private var tornDown = false
    private var foreground: Bool?
    private var sceneOrder: [SceneToken] = []
    private var activeScenes: [SceneToken: [SceneLifecycleListener]] = [:]
    private var permissionChecker: PermissionChecker = ClosurePermissionChecker { _ in false }
    private var nextPermissionJobId: UInt64 = 0
    private var permissionJobOrder: [String] = []
    private var permissionJobs: [String: PermissionJob] = [:]
    private var consumer: NativeEventConsumer?
    private var pendingQueue: [QueuedEvent] = []
    private var pendingBytes: Int = 0
    private var deferredQueue: [DeferredDelivery] = []
    private var deferredBytes: Int = 0
    private var drainScheduled = false
    private var deliveredCount: Int64 = 0
    private var expiredCount: Int64 = 0
    private var droppedFullCount: Int64 = 0
    private var rejectedCount: Int64 = 0

    private init(
        platform: String,
        activePlugins: Set<String>,
        skippedPluginPlatforms: [String: Set<String>],
        requirements: Set<NativeRequirement>,
        appListeners: [AppLifecycleListener],
        sceneListenerFactories: [() -> SceneLifecycleListener],
        receivers: [String: @Sendable (NativeEvent) -> Void],
        dispatcher: EventDispatcher,
        clockMs: @escaping @Sendable () -> Int64,
        maxQueuedEvents: Int,
        maxQueuedBytes: Int
    ) {
        self.platform = platform
        self.activePlugins = activePlugins
        self.skippedPluginPlatforms = skippedPluginPlatforms
        self.requirements = requirements
        self.appListeners = appListeners
        self.sceneListenerFactories = sceneListenerFactories
        self.receivers = receivers
        self.dispatcher = dispatcher
        self.clockMs = clockMs
        self.maxQueuedEvents = maxQueuedEvents
        self.maxQueuedBytes = maxQueuedBytes
    }

    public var registeredChannels: Set<String> { Set(receivers.keys) }

    public var isStarted: Bool {
        lock.lock(); defer { lock.unlock() }
        return started
    }

    public var isTornDown: Bool {
        lock.lock(); defer { lock.unlock() }
        return tornDown
    }

    public var attachedSceneCount: Int {
        lock.lock(); defer { lock.unlock() }
        return activeScenes.count
    }

    public var queuedEventCount: Int {
        lock.lock(); defer { lock.unlock() }
        return pendingQueue.count + deferredQueue.count
    }

    public var queuedBytes: Int {
        lock.lock(); defer { lock.unlock() }
        return pendingBytes + deferredBytes
    }

    public var activePermissionJobCount: Int {
        lock.lock(); defer { lock.unlock() }
        return permissionJobs.count
    }

    public func setPermissionChecker(_ checker: PermissionChecker) {
        lock.lock()
        permissionChecker = checker
        lock.unlock()
    }

    /// Checks `permission` via the installed `PermissionChecker` and registers an active job whose
    /// `onRevoked` callback runs at most once if `permission` is revoked or the host tears down.
    public func startPermissionJob(
        permission: String,
        onRevoked: @escaping () -> Void
    ) -> Result<String, NativeIntegrationException> {
        if permission.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return .failure(NativeIntegrationException(
                error: .permissionDenied,
                message: "permission must not be blank"
            ))
        }
        lock.lock()
        defer { lock.unlock() }
        if tornDown {
            return .failure(NativeIntegrationException(
                error: .permissionDenied,
                message: "host is torn down; permission '\(permission)' cannot start a job"
            ))
        }
        if !permissionChecker.isGranted(permission) {
            return .failure(NativeIntegrationException(
                error: .permissionDenied,
                message: "permission '\(permission)' is denied"
            ))
        }
        nextPermissionJobId += 1
        let jobId = "perm-job-\(nextPermissionJobId)"
        permissionJobOrder.append(jobId)
        permissionJobs[jobId] = PermissionJob(permission: permission, onRevoked: onRevoked)
        return .success(jobId)
    }

    /// Marks a permission-bound job complete so later revocations will not cancel it.
    @discardableResult
    public func finishPermissionJob(_ jobId: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard permissionJobs.removeValue(forKey: jobId) != nil else { return false }
        permissionJobOrder.removeAll { $0 == jobId }
        return true
    }

    /// Cancels all active jobs bound to `permission`, invoking each `onRevoked` callback exactly once
    /// outside the lock, and returns how many jobs were cancelled.
    @discardableResult
    public func onPermissionRevoked(_ permission: String) -> Int {
        var cancelled: [() -> Void] = []
        lock.lock()
        var keptOrder: [String] = []
        for id in permissionJobOrder {
            if let job = permissionJobs[id], job.permission == permission {
                cancelled.append(job.onRevoked)
                permissionJobs.removeValue(forKey: id)
            } else if permissionJobs[id] != nil {
                keptOrder.append(id)
            }
        }
        permissionJobOrder = keptOrder
        lock.unlock()

        for callback in cancelled {
            callback()
        }
        return cancelled.count
    }

    public func hasPlugin(_ id: String) -> Bool {
        activePlugins.contains(id)
    }

    public func requirePlugin(_ id: String) throws {
        if hasPlugin(id) { return }
        if let supported = skippedPluginPlatforms[id] {
            throw NativeIntegrationException(
                error: .requiredPluginMissing,
                message: "required plugin '\(id)' is not supported on platform '\(platform)' (supports: \(supported.sorted()))"
            )
        }
        throw NativeIntegrationException(
            error: .requiredPluginMissing,
            message: "required plugin '\(id)' is not registered on platform '\(platform)'"
        )
    }

    /// Validates all `required` plugins are active and partitions `optional` plugins into available
    /// and missing sets so callers can choose declared fallbacks cleanly (e.g. Android-only plugins on iOS).
    public func checkAvailability(
        required: Set<String> = [],
        optional: Set<String> = []
    ) throws -> CapabilityReport {
        for id in required {
            try requirePlugin(id)
        }
        var available: Set<String> = []
        var missing: Set<String> = []
        for id in optional {
            if hasPlugin(id) {
                available.insert(id)
            } else {
                missing.insert(id)
            }
        }
        return CapabilityReport(
            platform: platform,
            availableOptional: available,
            missingOptional: missing
        )
    }

    public func onStartup() {
        lock.lock()
        let shouldDispatch = !started && !tornDown
        if shouldDispatch { started = true }
        lock.unlock()
        if shouldDispatch {
            dispatchLifecycle(.startup)
        }
    }

    public func onForeground() {
        lock.lock()
        let shouldDispatch = !tornDown && foreground != true
        if shouldDispatch { foreground = true }
        lock.unlock()
        if shouldDispatch {
            dispatchLifecycle(.foreground)
        }
    }

    public func onBackground() {
        lock.lock()
        let shouldDispatch = !tornDown && foreground != false
        if shouldDispatch { foreground = false }
        lock.unlock()
        if shouldDispatch {
            dispatchLifecycle(.background)
        }
    }

    public func onTeardown() {
        var remainingScenes: [(SceneToken, [SceneLifecycleListener])] = []
        var remainingJobs: [() -> Void] = []
        lock.lock()
        let shouldDispatch = !tornDown
        if shouldDispatch {
            tornDown = true
            consumer = nil
            pendingQueue.removeAll()
            pendingBytes = 0
            deferredQueue.removeAll()
            deferredBytes = 0
            drainScheduled = false
            for token in sceneOrder {
                if let listeners = activeScenes[token] {
                    remainingScenes.append((token, listeners))
                }
            }
            sceneOrder.removeAll()
            activeScenes.removeAll()
            for id in permissionJobOrder {
                if let job = permissionJobs[id] {
                    remainingJobs.append(job.onRevoked)
                }
            }
            permissionJobOrder.removeAll()
            permissionJobs.removeAll()
        }
        lock.unlock()

        guard shouldDispatch else { return }

        for callback in remainingJobs.reversed() {
            callback()
        }
        for (token, listeners) in remainingScenes.reversed() {
            for listener in listeners.reversed() {
                listener.onDetach(sceneToken: token)
            }
        }
        for listener in appListeners.reversed() {
            listener(.teardown)
        }
    }

    public func attachScene(_ token: SceneToken) {
        lock.lock()
        let shouldCreate = !tornDown && activeScenes[token] == nil
        lock.unlock()
        guard shouldCreate else { return }

        let created = sceneListenerFactories.map { $0() }
        lock.lock()
        let installed: Bool
        if tornDown || activeScenes[token] != nil {
            installed = false
        } else {
            sceneOrder.append(token)
            activeScenes[token] = []
            installed = true
        }
        lock.unlock()

        guard installed else { return }
        for listener in created {
            lock.lock()
            let stillTracked = !tornDown && activeScenes[token] != nil
            lock.unlock()
            guard stillTracked else { return }

            listener.onAttach(sceneToken: token)

            lock.lock()
            let recorded: Bool
            if !tornDown, var attached = activeScenes[token] {
                attached.append(listener)
                activeScenes[token] = attached
                recorded = true
            } else {
                recorded = false
            }
            lock.unlock()
            if !recorded {
                listener.onDetach(sceneToken: token)
                return
            }
        }
    }

    public func detachScene(_ token: SceneToken) {
        lock.lock()
        let removed = activeScenes.removeValue(forKey: token)
        if removed != nil {
            sceneOrder.removeAll { $0 == token }
        }
        lock.unlock()
        guard let removed else { return }
        for listener in removed.reversed() {
            listener.onDetach(sceneToken: token)
        }
    }

    public func setEventConsumer(_ consumer: NativeEventConsumer?) {
        var shouldSchedule = false
        lock.lock()
        if !tornDown {
            // Only offline events can cross a consumer generation.
            if self.consumer != nil {
                var kept: [DeferredDelivery] = []
                kept.reserveCapacity(deferredQueue.count)
                for entry in deferredQueue {
                    switch entry {
                    case .receiver:
                        kept.append(entry)
                    case let .consumer(_, bytes):
                        deferredBytes -= bytes
                    }
                }
                deferredQueue = kept
            }
            self.consumer = consumer
            if !drainScheduled && hasDeliverableWorkLocked() {
                drainScheduled = true
                shouldSchedule = true
            }
        }
        lock.unlock()

        if shouldSchedule {
            scheduleDrain()
        }
    }

    @discardableResult
    public func clearQueuedEvents() -> Int {
        lock.lock()
        defer { lock.unlock() }
        let removed = pendingQueue.count
        pendingQueue.removeAll()
        pendingBytes = 0
        return removed
    }

    @discardableResult
    public func dispatchEvent(_ event: NativeEvent) -> EventDispatchResult {
        let eventBytes = Self.estimateEventBytes(event)
        var shouldSchedule = false
        let result: EventDispatchResult

        lock.lock()
        if tornDown {
            result = .tornDown
        } else {
            let now = clockMs()
            if isExpired(event, nowMs: now) {
                expiredCount += 1
                result = .expired
            } else {
                pruneExpiredLocked(nowMs: now)
                let retainedCount = pendingQueue.count + deferredQueue.count
                let retainedBytes = pendingBytes + deferredBytes
                let deliveryCountLimit = maxQueuedEvents == 0 ? 1 : maxQueuedEvents

                if let receiver = receivers[event.channel] {
                    if retainedCount >= deliveryCountLimit || eventBytes > maxQueuedBytes - retainedBytes {
                        droppedFullCount += 1
                        result = .queueFull
                    } else {
                        deferredQueue.append(.receiver(event: event, bytes: eventBytes, handler: receiver))
                        deferredBytes += eventBytes
                        if !drainScheduled {
                            drainScheduled = true
                            shouldSchedule = true
                        }
                        result = .dispatched
                    }
                } else if consumer != nil {
                    if retainedCount >= deliveryCountLimit || eventBytes > maxQueuedBytes - retainedBytes {
                        droppedFullCount += 1
                        result = .queueFull
                    } else {
                        deferredQueue.append(.consumer(event: event, bytes: eventBytes))
                        deferredBytes += eventBytes
                        if !drainScheduled {
                            drainScheduled = true
                            shouldSchedule = true
                        }
                        result = .dispatched
                    }
                } else if maxQueuedEvents == 0 ||
                    retainedCount >= maxQueuedEvents ||
                    eventBytes > maxQueuedBytes - retainedBytes
                {
                    droppedFullCount += 1
                    result = .queueFull
                } else {
                    pendingQueue.append(QueuedEvent(event: event, bytes: eventBytes))
                    pendingBytes += eventBytes
                    result = .queued
                }
            }
        }
        lock.unlock()

        if shouldSchedule {
            scheduleDrain()
        }
        return result
    }

    public func eventStats() -> EventStats {
        lock.lock()
        defer { lock.unlock() }
        return EventStats(
            delivered: deliveredCount,
            expired: expiredCount,
            droppedFull: droppedFullCount,
            rejected: rejectedCount,
            queued: pendingQueue.count + deferredQueue.count,
            queuedBytes: pendingBytes + deferredBytes
        )
    }

    private func hasDeliverableWorkLocked() -> Bool {
        !deferredQueue.isEmpty || (consumer != nil && !pendingQueue.isEmpty)
    }

    private func scheduleDrain() {
        dispatcher.dispatch { [weak self] in
            self?.drainDeliveries()
        }
    }

    private func drainDeliveries() {
        while true {
            var work: DeliveryWork?
            var done = false

            lock.lock()
            if tornDown {
                drainScheduled = false
                done = true
            } else {
                pruneExpiredLocked(nowMs: clockMs())
                if let activeConsumer = consumer, !pendingQueue.isEmpty {
                    let next = pendingQueue.removeFirst()
                    pendingBytes -= next.bytes
                    work = .consumer(event: next.event, target: activeConsumer)
                } else if !deferredQueue.isEmpty {
                    let next = deferredQueue.removeFirst()
                    deferredBytes -= next.bytes
                    switch next {
                    case let .receiver(event, _, handler):
                        work = .receiver(event: event, handler: handler)
                    case let .consumer(event, _):
                        if let activeConsumer = consumer {
                            work = .consumer(event: event, target: activeConsumer)
                        }
                    }
                } else {
                    drainScheduled = false
                    done = true
                }
            }
            lock.unlock()

            if done { return }
            guard let work else { continue }

            switch work {
            case let .receiver(event, handler):
                handler(event)
                lock.lock()
                deliveredCount += 1
                lock.unlock()
            case let .consumer(event, target):
                let accepted = target(event)
                lock.lock()
                if accepted {
                    deliveredCount += 1
                } else {
                    rejectedCount += 1
                }
                lock.unlock()
            }
        }
    }

    private func pruneExpiredLocked(nowMs: Int64) {
        if !pendingQueue.isEmpty {
            var keptPending: [QueuedEvent] = []
            keptPending.reserveCapacity(pendingQueue.count)
            for entry in pendingQueue {
                if isExpired(entry.event, nowMs: nowMs) {
                    pendingBytes -= entry.bytes
                    expiredCount += 1
                } else {
                    keptPending.append(entry)
                }
            }
            pendingQueue = keptPending
        }
        if !deferredQueue.isEmpty {
            var keptDeferred: [DeferredDelivery] = []
            keptDeferred.reserveCapacity(deferredQueue.count)
            for entry in deferredQueue {
                if isExpired(entry.event, nowMs: nowMs) {
                    deferredBytes -= entry.bytes
                    expiredCount += 1
                } else {
                    keptDeferred.append(entry)
                }
            }
            deferredQueue = keptDeferred
        }
    }

    private func dispatchLifecycle(_ event: HostLifecycleEvent) {
        for listener in appListeners {
            listener(event)
        }
    }

    private func isExpired(_ event: NativeEvent, nowMs: Int64) -> Bool {
        guard let expiresAt = event.expiresAtMs else { return false }
        return nowMs >= expiresAt
    }

    private static func saturatingAdd(_ lhs: Int, _ rhs: Int) -> Int {
        let (sum, overflow) = lhs.addingReportingOverflow(rhs)
        return overflow ? Int.max : sum
    }

    private static func estimateValueBytes(_ value: NativeValue) -> Int {
        switch value {
        case .null, .bool:
            return 8
        case .number:
            return 16
        case let .string(s):
            return saturatingAdd(16, s.utf8.count)
        case let .list(items):
            var total = 24
            for item in items {
                total = saturatingAdd(total, estimateValueBytes(item))
            }
            return total
        case let .record(fields):
            var total = 32
            for (key, field) in fields {
                total = saturatingAdd(total, saturatingAdd(16, key.utf8.count))
                total = saturatingAdd(total, estimateValueBytes(field))
            }
            return total
        }
    }

    private static func estimateEventBytes(_ event: NativeEvent) -> Int {
        saturatingAdd(saturatingAdd(32, event.channel.utf8.count), estimateValueBytes(event.payload))
    }

    public static func create(
        platform: String,
        plugins: [NativeIntegrationPlugin] = [],
        acceptedRequirements: Set<NativeRequirement> = [],
        dispatcher: EventDispatcher,
        clockMs: @escaping @Sendable () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000) },
        maxQueuedEvents: Int = defaultMaxQueuedEvents,
        maxQueuedBytes: Int = defaultMaxQueuedBytes
    ) throws -> NativeIntegrationHost {
        if platform.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            throw NativeIntegrationException(error: .invalidConfiguration, message: "platform must not be blank")
        }
        if maxQueuedEvents < 0 {
            throw NativeIntegrationException(
                error: .invalidConfiguration,
                message: "maxQueuedEvents must not be negative: \(maxQueuedEvents)"
            )
        }
        if maxQueuedBytes < 0 {
            throw NativeIntegrationException(
                error: .invalidConfiguration,
                message: "maxQueuedBytes must not be negative: \(maxQueuedBytes)"
            )
        }

        var allPlugins: [String: NativeIntegrationPlugin] = [:]
        for plugin in plugins {
            if plugin.id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                throw NativeIntegrationException(error: .invalidConfiguration, message: "plugin ID must not be blank")
            }
            if plugin.platforms.isEmpty || plugin.platforms.contains(where: { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) {
                throw NativeIntegrationException(
                    error: .invalidConfiguration,
                    message: "plugin '\(plugin.id)' must declare at least one non-blank platform"
                )
            }
            if allPlugins[plugin.id] != nil {
                throw NativeIntegrationException(
                    error: .duplicatePlugin,
                    message: "duplicate plugin ID '\(plugin.id)'"
                )
            }
            allPlugins[plugin.id] = plugin
        }

        var activeList: [NativeIntegrationPlugin] = []
        var activeIds: Set<String> = []
        var skippedPlatforms: [String: Set<String>] = [:]
        for plugin in plugins {
            if plugin.platforms.contains(platform) {
                activeList.append(plugin)
                activeIds.insert(plugin.id)
            } else {
                skippedPlatforms[plugin.id] = plugin.platforms
            }
        }

        for plugin in activeList {
            for dependency in plugin.requiresPlugins {
                if !activeIds.contains(dependency) {
                    if let skipped = allPlugins[dependency] {
                        throw NativeIntegrationException(
                            error: .missingDependency,
                            message: "plugin '\(plugin.id)' requires plugin '\(dependency)', which does not support platform '\(platform)' (supports: \(skipped.platforms.sorted()))"
                        )
                    }
                    throw NativeIntegrationException(
                        error: .missingDependency,
                        message: "plugin '\(plugin.id)' requires missing plugin '\(dependency)'"
                    )
                }
            }
        }

        struct RequirementKey: Hashable {
            let kind: NativeRequirementKind
            let name: String
        }

        final class Collector: NativeRegistrar {
            var currentPluginId = ""
            var requirementsByKey: [RequirementKey: (String, NativeRequirement)] = [:]
            var declaredRequirements: [(String, NativeRequirement)] = []
            var allRequirements: Set<NativeRequirement> = []
            var appListeners: [AppLifecycleListener] = []
            var sceneFactories: [() -> SceneLifecycleListener] = []
            var receivers: [String: (String, @Sendable (NativeEvent) -> Void)] = [:]

            func requirement(_ requirement: NativeRequirement) throws {
                let key = RequirementKey(kind: requirement.kind, name: requirement.name)
                if let (otherPluginId, existing) = requirementsByKey[key] {
                    if existing.value != requirement.value {
                        throw NativeIntegrationException(
                            error: .conflictingRequirement,
                            message: "conflicting \(requirement.kind) requirement '\(requirement.name)': plugin '\(otherPluginId)' declared '\(existing.value ?? "nil")' while plugin '\(currentPluginId)' declared '\(requirement.value ?? "nil")'"
                        )
                    }
                    if requirement.kind == .receiver && otherPluginId != currentPluginId {
                        throw NativeIntegrationException(
                            error: .conflictingRequirement,
                            message: "conflicting receiver requirement '\(requirement.name)': declared by both '\(otherPluginId)' and '\(currentPluginId)'"
                        )
                    }
                } else {
                    requirementsByKey[key] = (currentPluginId, requirement)
                }
                declaredRequirements.append((currentPluginId, requirement))
                allRequirements.insert(requirement)
            }

            func appListener(_ listener: @escaping AppLifecycleListener) {
                appListeners.append(listener)
            }

            func sceneListener(_ factory: @escaping () -> SceneLifecycleListener) {
                sceneFactories.append(factory)
            }

            func receiver(channel: String, handler: @escaping @Sendable (NativeEvent) -> Void) throws {
                if channel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    throw NativeIntegrationException(
                        error: .invalidConfiguration,
                        message: "plugin '\(currentPluginId)' registered a blank receiver channel"
                    )
                }
                if let (other, _) = receivers[channel] {
                    throw NativeIntegrationException(
                        error: .conflictingReceiver,
                        message: "conflicting receiver for channel '\(channel)': registered by both '\(other)' and '\(currentPluginId)'"
                    )
                }
                receivers[channel] = (currentPluginId, handler)
            }
        }

        let collector = Collector()
        for plugin in activeList {
            collector.currentPluginId = plugin.id
            try plugin.register(registrar: collector)
        }

        for (pluginId, req) in collector.declaredRequirements {
            if !acceptedRequirements.contains(req) {
                let valueSuffix = req.value.map { "='\($0)'" } ?? ""
                throw NativeIntegrationException(
                    error: .unacceptedRequirement,
                    message: "plugin '\(pluginId)' requires unaccepted \(req.kind) '\(req.name)'\(valueSuffix) on platform '\(platform)'"
                )
            }
        }

        return NativeIntegrationHost(
            platform: platform,
            activePlugins: activeIds,
            skippedPluginPlatforms: skippedPlatforms,
            requirements: collector.allRequirements,
            appListeners: collector.appListeners,
            sceneListenerFactories: collector.sceneFactories,
            receivers: collector.receivers.mapValues(\.1),
            dispatcher: dispatcher,
            clockMs: clockMs,
            maxQueuedEvents: maxQueuedEvents,
            maxQueuedBytes: maxQueuedBytes
        )
    }
}
