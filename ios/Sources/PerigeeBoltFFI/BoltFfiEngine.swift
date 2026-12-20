import Foundation
import PerigeeAPI
#if PERIGEE_TRACKER_BRIDGE
import PerigeeTrackerBridge
private typealias NativeEngine = PerigeeTrackerBridge.PerigeeEngine
private typealias NativeError = PerigeeTrackerBridge.PerigeeError
private typealias NativeErrorCode = PerigeeTrackerBridge.PerigeeErrorCode
private typealias NativeEvent = PerigeeTrackerBridge.PerigeeEvent
private typealias NativeEventKind = PerigeeTrackerBridge.PerigeeEventKind
private typealias NativeHostError = PerigeeTrackerBridge.PerigeeHostError
private typealias NativeMount = PerigeeTrackerBridge.PerigeeMount
private typealias NativeTarget = PerigeeTrackerBridge.PerigeeTarget
private typealias NativeRenderer = PerigeeTrackerBridge.PerigeeRenderer
private typealias NativeControl = PerigeeTrackerBridge.PerigeeControl
private typealias NativeEntry = PerigeeTrackerBridge.PerigeeEntry
private typealias NativeTextPort = PerigeeTrackerBridge.PerigeeTextPort
private typealias NativeSink = PerigeeTrackerBridge.PerigeeSink
private typealias NativeHost = PerigeeTrackerBridge.PerigeeHost
private typealias NativeFfiError = PerigeeTrackerBridge.FfiError
private typealias NativeUsage = PerigeeTrackerBridge.PerigeeUsage
private func startNativeBridge(
    renderer: NativeRenderer,
    bundle: Data,
    debug: Bool,
    text: NativeTextPort,
    sink: NativeSink,
    host: NativeHost
) throws -> NativeEngine {
    try PerigeeTrackerBridge.perigeeEngine(
        renderer: renderer,
        bundle: bundle,
        debug: debug,
        text: text,
        sink: sink,
        host: host
    )
}
#else
import PerigeeBridge
private typealias NativeEngine = PerigeeBridge.PerigeeEngine
private typealias NativeError = PerigeeBridge.PerigeeError
private typealias NativeErrorCode = PerigeeBridge.PerigeeErrorCode
private typealias NativeEvent = PerigeeBridge.PerigeeEvent
private typealias NativeEventKind = PerigeeBridge.PerigeeEventKind
private typealias NativeHostError = PerigeeBridge.PerigeeHostError
private typealias NativeMount = PerigeeBridge.PerigeeMount
private typealias NativeTarget = PerigeeBridge.PerigeeTarget
private typealias NativeRenderer = PerigeeBridge.PerigeeRenderer
private typealias NativeControl = PerigeeBridge.PerigeeControl
private typealias NativeEntry = PerigeeBridge.PerigeeEntry
private typealias NativeTextPort = PerigeeBridge.PerigeeTextPort
private typealias NativeSink = PerigeeBridge.PerigeeSink
private typealias NativeHost = PerigeeBridge.PerigeeHost
private typealias NativeFfiError = PerigeeBridge.FfiError
private typealias NativeUsage = PerigeeBridge.PerigeeUsage
private func startNativeBridge(
    renderer: NativeRenderer,
    bundle: Data,
    debug: Bool,
    text: NativeTextPort,
    sink: NativeSink,
    host: NativeHost
) throws -> NativeEngine {
    try PerigeeBridge.perigeeEngine(
        renderer: renderer,
        bundle: bundle,
        debug: debug,
        text: text,
        sink: sink,
        host: host
    )
}
#endif

/// Snapshot of engine resource accounting returned by `BoltFfiEngine.usage()`.
public struct EngineUsage: Equatable, Hashable, Sendable {
    public let heapBytes: UInt64
    public let uiContexts: UInt64
    public let headlessContexts: UInt64
    public let queuedBytes: UInt64
    public let queuedPeak: UInt64
    public let wireBytes: UInt64
    public let wirePeak: UInt64
}

/// POSIX read-write lock protecting native FFI handle liveness during concurrent calls and `close()`.
private final class ReadWriteLock: @unchecked Sendable {
    private var rwlock = pthread_rwlock_t()

    init() {
        let rc = pthread_rwlock_init(&rwlock, nil)
        precondition(rc == 0, "pthread_rwlock_init failed: \(rc)")
    }

    deinit {
        pthread_rwlock_destroy(&rwlock)
    }

    func read<T>(_ body: () throws -> T) rethrows -> T {
        pthread_rwlock_rdlock(&rwlock)
        defer { pthread_rwlock_unlock(&rwlock) }
        return try body()
    }

    func write<T>(_ body: () throws -> T) rethrows -> T {
        pthread_rwlock_wrlock(&rwlock)
        defer { pthread_rwlock_unlock(&rwlock) }
        return try body()
    }
}

/// Decoupled callback target passed across BoltFFI so Rust callbacks never retain `BoltFfiEngine`
/// or `NativeEngine`, eliminating retain cycles and redacting host callback errors.
private final class CallbackRouter: NativeTextPort, NativeSink, NativeHost, @unchecked Sendable {
    private let text: TextPort
    private let lock = NSLock()
    private var routes: [Target: MessageListener] = [:]
    private var listeners: [(ListenerToken, MountListener)] = []
    private var nextListenerId: UInt64 = 0

    init(text: TextPort) {
        self.text = text
    }

    func registerRoute(_ target: Target, listener: @escaping MessageListener) {
        lock.lock()
        routes[target] = listener
        lock.unlock()
    }

    func removeRoute(_ target: Target) {
        lock.lock()
        routes.removeValue(forKey: target)
        lock.unlock()
    }

    func pruneOlderRoutes(mount: MountId, keepingNewerThan attachment: UInt64) {
        lock.lock()
        routes = routes.filter { key, _ in
            !(key.mount == mount && key.attachment < attachment)
        }
        lock.unlock()
    }

    func addListener(_ listener: @escaping MountListener) -> ListenerToken {
        lock.lock()
        nextListenerId += 1
        let token = ListenerToken(id: nextListenerId)
        listeners.append((token, listener))
        lock.unlock()
        return token
    }

    func removeListener(_ token: ListenerToken) {
        lock.lock()
        listeners.removeAll { $0.0 == token }
        lock.unlock()
    }

    func clear() {
        lock.lock()
        routes.removeAll()
        listeners.removeAll()
        lock.unlock()
    }

    // MARK: - NativeTextPort (invoked on Rust engine thread)

    func measure(request: Data) throws -> Data {
        try answered {
            let decoded = try PerigeeProtocol.decodeTextRequest(request)
            let measured = try text.measure(decoded)
            return try PerigeeProtocol.encode(measured)
        }
    }

    func measureBatch(requests: Data) throws -> Data {
        try answered {
            let decoded = try PerigeeProtocol.decodeTextRequests(requests)
            let measured = try text.measureBatch(decoded)
            return try PerigeeProtocol.encodeTextMetricsBatch(measured)
        }
    }

    // MARK: - NativeSink (invoked on Rust engine thread)

    func deliver(target: NativeTarget, message: Data) throws {
        try answered {
            let apiTarget = target.toAPI()
            lock.lock()
            let listener = routes[apiTarget]
            lock.unlock()
            // Without a route, the attachment was just detached and the engine will hear of it shortly.
            listener?(message)
        }
    }

    // MARK: - NativeHost (invoked on Rust engine thread)

    func notify(event: NativeEvent) throws {
        try answered {
            let heard = event.toAPI()
            lock.lock()
            if heard.kind == .failed || heard.kind == .disposed {
                routes = routes.filter { $0.key.mount != heard.mount }
            }
            let snapshot = listeners.map(\.1)
            lock.unlock()
            for listener in snapshot {
                listener(heard)
            }
        }
    }
}

/// Thin `PerigeeAPI.PerigeeEngine` adapter over BoltFFI generated bindings.
///
/// Confines every generated BoltFFI type inside this module (Rules 33-36), guards native handle
/// liveness with a read-write lock so `close()` never frees a handle under an in-flight call,
/// redacts unexpected host callback errors, and releases all callbacks/threads cleanly on `close()`.
public final class BoltFfiEngine: PerigeeAPI.PerigeeEngine, @unchecked Sendable {
    private let router: CallbackRouter
    private let rwLock = ReadWriteLock()
    private let stateLock = NSLock()
    private var native: NativeEngine?
    private var released = false
    private var closing = false
    private var nextAttachmentId: UInt64 = 0

    public let components: [ComponentChoice]

    public init(
        bundle: Data,
        debug: Bool = false,
        text: TextPort,
        controls: [ControlSpec],
        design: String? = nil,
        overrides: [String: String] = [:]
    ) throws {
        let router = CallbackRouter(text: text)
        self.router = router
        let rendererSpec = makeNativeRenderer(controls: controls, design: design, overrides: overrides)
        let started = try translate {
            try startNativeBridge(
                renderer: rendererSpec,
                bundle: bundle,
                debug: debug,
                text: router,
                sink: router,
                host: router
            )
        }
        self.native = started
        do {
            let nativeComponents = try translate { try started.components() }
            self.components = nativeComponents.map { ComponentChoice(name: $0.name, control: $0.control) }
        } catch {
            try? started.stop()
            try? started.join()
            self.native = nil
            self.released = true
            throw error
        }
    }

    deinit {
        close()
    }

    private func call<T>(_ work: (NativeEngine) throws -> T) throws -> T {
        try rwLock.read {
            guard !released, let engine = native else {
                throw PerigeeAPI.PerigeeError(code: .stopped, reason: "the engine is closed")
            }
            return try translate { try work(engine) }
        }
    }

    public func loadBundle(targeting: [String: String]) throws -> String {
        try call { try $0.loadBundle(targeting: makeEntries(targeting)) }
    }

    public func mount(
        surface: Int32,
        environment: Environment,
        input: PerigeeData?,
        headless: Bool
    ) throws -> MountId {
        let envBytes = try encodeProtocol { try PerigeeProtocol.encode(environment) }
        let inputBytes = try input.map { value in
            try encodeProtocol { try PerigeeProtocol.encodeData(value) }
        }
        let nativeMount = try call {
            try $0.mount(
                surface: UInt32(bitPattern: surface),
                headless: headless,
                environment: envBytes,
                input: inputBytes
            )
        }
        return nativeMount.toAPI()
    }

    public func prepareDesign(mount: MountId, design: String?, overrides: [String: String]) throws {
        try call {
            try $0.prepareDesign(mount: mount.toNative(), design: design, overrides: makeEntries(overrides))
        }
    }

    public func updateInput(mount: MountId, value: PerigeeData?) throws {
        let dataBytes = try encodeProtocol { try PerigeeProtocol.encodeData(value ?? .null) }
        try call { try $0.updateInput(mount: mount.toNative(), value: dataBytes) }
    }

    public func dispose(mount: MountId) {
        _ = try? call { try $0.dispose(mount: mount.toNative()) }
    }

    public func setSurfaceGrants(surface: Int32, grants: [String]) {
        _ = try? call { try $0.setSurfaceGrants(surface: UInt32(bitPattern: surface), grants: grants) }
    }

    public func revokeGrant(_ grant: String) {
        _ = try? call { try $0.revokeGrant(grant: grant) }
    }

    public func retireSession(_ session: UInt64) {
        _ = try? call { try $0.retireSession(session: session) }
    }

    public func memoryPressure(_ level: MemoryPressure) {
        _ = try? call { try $0.memoryPressure(level: level.rawValue) }
    }

    /// Debug-only hot reload of an encoded candidate bundle. Returns the accepted bundle hash.
    public func reloadCandidate(_ candidate: Data) throws -> String {
        try call { try $0.reloadCandidate(candidate: candidate) }
    }

    /// Debug-only structural inspection of a live surface encoded as safe JSON.
    public func inspect(surface: Int32 = 1) throws -> String {
        try call { try $0.inspect(surface: UInt32(bitPattern: surface)) }
    }

    /// Returns current engine heap/context/queue resource accounting.
    public func usage() throws -> EngineUsage {
        let u: NativeUsage = try call { try $0.usage() }
        return EngineUsage(
            heapBytes: u.heapBytes,
            uiContexts: u.uiContexts,
            headlessContexts: u.headlessContexts,
            queuedBytes: u.queuedBytes,
            queuedPeak: u.queuedPeak,
            wireBytes: u.wireBytes,
            wirePeak: u.wirePeak
        )
    }

    fileprivate func send(_ message: ToEngine) throws {
        let bytes = try encodeProtocol { try PerigeeProtocol.encode(message) }
        try call { try $0.receive(message: bytes) }
    }

    public func attach(mount: MountId, listener: @escaping MessageListener) throws -> Attachment {
        stateLock.lock()
        nextAttachmentId += 1
        let attachmentId = nextAttachmentId
        stateLock.unlock()

        let target = Target(surface: mount.surface, mountGeneration: mount.generation, attachment: attachmentId)
        // Snapshot may arrive on the engine thread before `receive` returns.
        router.registerRoute(target, listener: listener)
        do {
            try send(.control(Control(target: target, kind: .attach, seen: 0)))
        } catch {
            router.removeRoute(target)
            throw error
        }
        router.pruneOlderRoutes(mount: mount, keepingNewerThan: attachmentId)
        return BoltFfiAttachment(engine: self, router: router, target: target)
    }

    @discardableResult
    public func addListener(_ listener: @escaping MountListener) -> ListenerToken {
        router.addListener(listener)
    }

    public func removeListener(_ token: ListenerToken) {
        router.removeListener(token)
    }

    /// Signals the engine to stop immediately and joins/releases the native handle on a background queue.
    public func close() {
        guard beginClose() else { return }
        _ = try? call { try $0.stop() }
        let handleToJoin: NativeEngine? = rwLock.read { released ? nil : native }
        let rwLock = self.rwLock
        let router = self.router
        DispatchQueue.global(qos: .utility).async { [weak self] in
            if let handleToJoin {
                _ = try? handleToJoin.join()
            }
            rwLock.write {
                self?.released = true
                self?.native = nil
            }
            router.clear()
        }
    }

    /// Stops and synchronously joins the engine thread before releasing the native handle.
    /// Never call from the engine thread or inside a synchronous host callback.
    public func closeAndWait() {
        guard beginClose() else { return }
        _ = try? call { try $0.stop() }
        let handleToJoin: NativeEngine? = rwLock.read { released ? nil : native }
        if let handleToJoin {
            _ = try? handleToJoin.join()
        }
        rwLock.write {
            released = true
            native = nil
        }
        router.clear()
    }

    private func beginClose() -> Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        if closing { return false }
        closing = true
        return true
    }
}

private final class BoltFfiAttachment: Attachment, @unchecked Sendable {
    private let engine: BoltFfiEngine
    private let router: CallbackRouter
    let target: Target

    init(engine: BoltFfiEngine, router: CallbackRouter, target: Target) {
        self.engine = engine
        self.router = router
        self.target = target
    }

    func environment(revision: UInt64, environment: Environment) throws {
        try engine.send(.surroundings(EnvUpdate(target: target, revision: revision, environment: environment)))
    }

    func event(
        node: UInt64,
        bindingGeneration: Int32,
        observed: UInt64,
        sequence: UInt64,
        payload: EventPayload
    ) throws {
        try engine.send(.event(Event(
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
        try engine.send(.islandReport(IslandReport(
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
        try engine.send(.ack(Ack(target: target, revision: revision)))
    }

    func resync(seen: UInt64) throws {
        try engine.send(.control(Control(target: target, kind: .resync, seen: seen)))
    }

    func confirmHealthy(seen: UInt64) throws {
        try engine.send(.control(Control(target: target, kind: .confirmHealthy, seen: seen)))
    }

    func detach() {
        router.removeRoute(target)
        _ = try? engine.send(.control(Control(target: target, kind: .detach, seen: 0)))
    }
}

// MARK: - Error & Type Translations

private func translate<T>(_ work: () throws -> T) throws -> T {
    do {
        return try work()
    } catch let error as NativeError {
        throw PerigeeAPI.PerigeeError(code: error.code.toAPI(), reason: error.reason)
    } catch let error as NativeFfiError {
        throw PerigeeAPI.PerigeeError(code: .panicked, reason: error.message)
    }
}

private func encodeProtocol<T>(_ work: () throws -> T) throws -> T {
    do {
        return try work()
    } catch let error as ProtocolError {
        throw PerigeeAPI.PerigeeError(code: .malformed, reason: error.description)
    }
}

private func answered<T>(_ work: () throws -> T) throws -> T {
    do {
        return try work()
    } catch is TextUnavailableError {
        throw NativeHostError.unavailable
    } catch {
        // Redact internal Swift error descriptions before crossing back into Rust.
        throw NativeHostError.failed(reason: "host callback failed")
    }
}

private func makeNativeRenderer(
    controls: [ControlSpec],
    design: String?,
    overrides: [String: String]
) -> NativeRenderer {
    NativeRenderer(
        controls: controls.map {
            NativeControl(
                id: $0.id,
                design: $0.design,
                component: $0.component,
                fingerprint: $0.fingerprint,
                behaviors: $0.behaviors,
                variants: $0.variants
            )
        },
        design: design,
        overrides: makeEntries(overrides)
    )
}

private func makeEntries(_ map: [String: String]) -> [NativeEntry] {
    map.keys.sorted().map { NativeEntry(key: $0, value: map[$0]!) }
}

private extension NativeErrorCode {
    func toAPI() -> ErrorCode {
        switch self {
        case .stopped: return .stopped
        case .noMount: return .noMount
        case .retired: return .retired
        case .full: return .full
        case .invalid: return .invalid
        case .protocol: return .protocol
        case .malformed: return .malformed
        case .incompatible: return .incompatible
        case .unavailable: return .unavailable
        case .panicked: return .panicked
        }
    }
}

private extension NativeEventKind {
    func toAPI() -> MountEventKind {
        switch self {
        case .started: return .started
        case .firstFrameApplied: return .firstFrameApplied
        case .healthy: return .healthy
        case .blockedKeepFrame: return .blockedKeepFrame
        case .blockedFallback: return .blockedFallback
        case .resumed: return .resumed
        case .rendererLost: return .rendererLost
        case .contained: return .contained
        case .warning: return .warning
        case .reportsDropped: return .reportsDropped
        case .failed: return .failed
        case .disposed: return .disposed
        }
    }
}

private extension MountId {
    func toNative() -> NativeMount {
        NativeMount(surface: UInt32(bitPattern: surface), mountGen: UInt32(bitPattern: generation))
    }
}

private extension NativeMount {
    func toAPI() -> MountId {
        MountId(surface: Int32(bitPattern: surface), generation: Int32(bitPattern: mountGen))
    }
}

private extension NativeTarget {
    func toAPI() -> Target {
        Target(
            surface: Int32(bitPattern: mount.surface),
            mountGeneration: Int32(bitPattern: mount.mountGen),
            attachment: attachment
        )
    }
}

private extension NativeEvent {
    func toAPI() -> MountEvent {
        MountEvent(
            mount: mount.toAPI(),
            kind: kind.toAPI(),
            code: code,
            phase: phase,
            incident: incident,
            message: message,
            count: Int32(bitPattern: count)
        )
    }
}
