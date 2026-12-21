import Foundation
import PerigeeAPI
#if PERIGEE_TRACKER_BRIDGE
import PerigeeTrackerBridge
internal typealias NativeEngine = PerigeeTrackerBridge.PerigeeEngine
internal typealias NativeComponent = PerigeeTrackerBridge.PerigeeComponent
internal typealias NativeError = PerigeeTrackerBridge.PerigeeError
internal typealias NativeErrorCode = PerigeeTrackerBridge.PerigeeErrorCode
internal typealias NativeEvent = PerigeeTrackerBridge.PerigeeEvent
internal typealias NativeEventKind = PerigeeTrackerBridge.PerigeeEventKind
internal typealias NativeHostError = PerigeeTrackerBridge.PerigeeHostError
internal typealias NativeMount = PerigeeTrackerBridge.PerigeeMount
internal typealias NativeTarget = PerigeeTrackerBridge.PerigeeTarget
internal typealias NativeRenderer = PerigeeTrackerBridge.PerigeeRenderer
internal typealias NativeControl = PerigeeTrackerBridge.PerigeeControl
internal typealias NativeEntry = PerigeeTrackerBridge.PerigeeEntry
internal typealias NativeTextPort = PerigeeTrackerBridge.PerigeeTextPort
internal typealias NativeSink = PerigeeTrackerBridge.PerigeeSink
internal typealias NativeHost = PerigeeTrackerBridge.PerigeeHost
internal typealias NativeHostConfig = PerigeeTrackerBridge.PerigeeHostConfig
internal typealias NativeFfiError = PerigeeTrackerBridge.FfiError
internal typealias NativeUsage = PerigeeTrackerBridge.PerigeeUsage
private func startNativeBridge(
    renderer: NativeRenderer,
    bundle: Data,
    debug: Bool,
    hostConfig: NativeHostConfig,
    text: NativeTextPort,
    sink: NativeSink,
    host: NativeHost
) throws -> NativeEngine {
    try PerigeeTrackerBridge.perigeeEngine(
        renderer: renderer,
        bundle: bundle,
        debug: debug,
        hostConfig: hostConfig,
        text: text,
        sink: sink,
        host: host
    )
}
#else
import PerigeeBridge
internal typealias NativeEngine = PerigeeBridge.PerigeeEngine
internal typealias NativeComponent = PerigeeBridge.PerigeeComponent
internal typealias NativeError = PerigeeBridge.PerigeeError
internal typealias NativeErrorCode = PerigeeBridge.PerigeeErrorCode
internal typealias NativeEvent = PerigeeBridge.PerigeeEvent
internal typealias NativeEventKind = PerigeeBridge.PerigeeEventKind
internal typealias NativeHostError = PerigeeBridge.PerigeeHostError
internal typealias NativeMount = PerigeeBridge.PerigeeMount
internal typealias NativeTarget = PerigeeBridge.PerigeeTarget
internal typealias NativeRenderer = PerigeeBridge.PerigeeRenderer
internal typealias NativeControl = PerigeeBridge.PerigeeControl
internal typealias NativeEntry = PerigeeBridge.PerigeeEntry
internal typealias NativeTextPort = PerigeeBridge.PerigeeTextPort
internal typealias NativeSink = PerigeeBridge.PerigeeSink
internal typealias NativeHost = PerigeeBridge.PerigeeHost
internal typealias NativeHostConfig = PerigeeBridge.PerigeeHostConfig
internal typealias NativeFfiError = PerigeeBridge.FfiError
internal typealias NativeUsage = PerigeeBridge.PerigeeUsage
private func startNativeBridge(
    renderer: NativeRenderer,
    bundle: Data,
    debug: Bool,
    hostConfig: NativeHostConfig,
    text: NativeTextPort,
    sink: NativeSink,
    host: NativeHost
) throws -> NativeEngine {
    try PerigeeBridge.perigeeEngine(
        renderer: renderer,
        bundle: bundle,
        debug: debug,
        hostConfig: hostConfig,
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

/// Internal seam over the generated `NativeEngine` for deterministic lifetime and concurrency tests.
internal protocol NativeEngineHandle: AnyObject, Sendable {
    func loadBundle(targeting: [NativeEntry]) throws -> String
    func components() throws -> [NativeComponent]
    func mount(surface: UInt32, headless: Bool, environment: Data, input: Data?, grants: [String]) throws -> NativeMount
    func startHeadless(environment: Data, input: Data?, channels: [String], grants: [String], deadlineMs: UInt64) throws -> UInt64
    func sendHostEvent(channel: String, payload: Data, ttlMs: UInt64) throws
    func cancelHeadless(context: UInt64) throws
    func receive(message: Data) throws
    func prepareDesign(mount: NativeMount, design: String?, overrides: [NativeEntry]) throws
    func updateInput(mount: NativeMount, value: Data) throws
    func dispose(mount: NativeMount) throws
    func setSurfaceGrants(surface: UInt32, grants: [String]) throws
    func revokeGrant(grant: String) throws
    func retireSession(session: UInt64) throws
    func memoryPressure(level: UInt8) throws
    func usage() throws -> NativeUsage
    func reloadCandidate(candidate: Data) throws -> String
    func inspect(surface: UInt32) throws -> String
    func stop() throws
    func join() throws
}

private final class GeneratedEngineHandle: NativeEngineHandle, @unchecked Sendable {
    private let native: NativeEngine

    init(_ native: NativeEngine) {
        self.native = native
    }

    func loadBundle(targeting: [NativeEntry]) throws -> String {
        try native.loadBundle(targeting: targeting)
    }

    func components() throws -> [NativeComponent] {
        try native.components()
    }

    func mount(surface: UInt32, headless: Bool, environment: Data, input: Data?, grants: [String]) throws -> NativeMount {
        try native.mountWithGrants(surface: surface, headless: headless, environment: environment, input: input, grants: grants)
    }

    func startHeadless(environment: Data, input: Data?, channels: [String], grants: [String], deadlineMs: UInt64) throws -> UInt64 {
        try native.startHeadless(environment: environment, input: input, channels: channels, grants: grants, deadlineMs: deadlineMs)
    }

    func sendHostEvent(channel: String, payload: Data, ttlMs: UInt64) throws {
        try native.sendHostEvent(channel: channel, payload: payload, ttlMs: ttlMs)
    }

    func cancelHeadless(context: UInt64) throws {
        try native.cancelHeadless(context: context)
    }

    func receive(message: Data) throws {
        try native.receive(message: message)
    }

    func prepareDesign(mount: NativeMount, design: String?, overrides: [NativeEntry]) throws {
        try native.prepareDesign(mount: mount, design: design, overrides: overrides)
    }

    func updateInput(mount: NativeMount, value: Data) throws {
        try native.updateInput(mount: mount, value: value)
    }

    func dispose(mount: NativeMount) throws {
        try native.dispose(mount: mount)
    }

    func setSurfaceGrants(surface: UInt32, grants: [String]) throws {
        try native.setSurfaceGrants(surface: surface, grants: grants)
    }

    func revokeGrant(grant: String) throws {
        try native.revokeGrant(grant: grant)
    }

    func retireSession(session: UInt64) throws {
        try native.retireSession(session: session)
    }

    func memoryPressure(level: UInt8) throws {
        try native.memoryPressure(level: level)
    }

    func usage() throws -> NativeUsage {
        try native.usage()
    }

    func reloadCandidate(candidate: Data) throws -> String {
        try native.reloadCandidate(candidate: candidate)
    }

    func inspect(surface: UInt32) throws -> String {
        try native.inspect(surface: surface)
    }

    func stop() throws {
        try native.stop()
    }

    func join() throws {
        try native.join()
    }
}

/// Heap-allocated POSIX read-write lock protecting native FFI handle liveness during concurrent
/// calls and `close()`. Heap allocation guarantees a stable C address (never copied via Swift
/// `&property` inout writeback) and checks every pthread return code.
private final class ReadWriteLock: @unchecked Sendable {
    private let rwlock: UnsafeMutablePointer<pthread_rwlock_t>

    init() {
        let ptr = UnsafeMutablePointer<pthread_rwlock_t>.allocate(capacity: 1)
        ptr.initialize(to: pthread_rwlock_t())
        let rc = pthread_rwlock_init(ptr, nil)
        precondition(rc == 0, "pthread_rwlock_init failed: \(rc)")
        self.rwlock = ptr
    }

    deinit {
        let rc = pthread_rwlock_destroy(rwlock)
        precondition(rc == 0, "pthread_rwlock_destroy failed: \(rc)")
        rwlock.deinitialize(count: 1)
        rwlock.deallocate()
    }

    func read<T>(_ body: () throws -> T) rethrows -> T {
        let rc = pthread_rwlock_rdlock(rwlock)
        precondition(rc == 0, "pthread_rwlock_rdlock failed: \(rc)")
        defer {
            let unlockRc = pthread_rwlock_unlock(rwlock)
            precondition(unlockRc == 0, "pthread_rwlock_unlock failed: \(unlockRc)")
        }
        return try body()
    }

    func write<T>(_ body: () throws -> T) rethrows -> T {
        let rc = pthread_rwlock_wrlock(rwlock)
        precondition(rc == 0, "pthread_rwlock_wrlock failed: \(rc)")
        defer {
            let unlockRc = pthread_rwlock_unlock(rwlock)
            precondition(unlockRc == 0, "pthread_rwlock_unlock failed: \(unlockRc)")
        }
        return try body()
    }
}

/// Decoupled callback target passed across BoltFFI so Rust callbacks never retain `BoltFfiEngine`
/// or `EngineLifetime`, eliminating retain cycles and redacting host callback errors.
private final class CallbackRouter: NativeTextPort, NativeSink, NativeHost, @unchecked Sendable {
    private let text: TextPort
    private let lock = NSLock()
    private var routes: [Target: MessageListener] = [:]
    private var listeners: [(ListenerToken, MountListener)] = []
    private var nextListenerId: UInt64 = 0
    private var activeCallbackThreads: [mach_port_t: Int] = [:]

    init(text: TextPort) {
        self.text = text
    }

    var isOnEngineCallbackThread: Bool {
        let tid = pthread_mach_thread_np(pthread_self())
        lock.lock()
        let active = (activeCallbackThreads[tid] ?? 0) > 0
        lock.unlock()
        return active
    }

    private func withCallbackScope<T>(_ body: () throws -> T) rethrows -> T {
        let tid = pthread_mach_thread_np(pthread_self())
        lock.lock()
        activeCallbackThreads[tid, default: 0] += 1
        lock.unlock()
        defer {
            lock.lock()
            if let count = activeCallbackThreads[tid], count > 1 {
                activeCallbackThreads[tid] = count - 1
            } else {
                activeCallbackThreads.removeValue(forKey: tid)
            }
            lock.unlock()
        }
        return try body()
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
            try withCallbackScope {
                let decoded = try PerigeeProtocol.decodeTextRequest(request)
                let measured = try text.measure(decoded)
                return try PerigeeProtocol.encode(measured)
            }
        }
    }

    func measureBatch(requests: Data) throws -> Data {
        try answered {
            try withCallbackScope {
                let decoded = try PerigeeProtocol.decodeTextRequests(requests)
                let measured = try text.measureBatch(decoded)
                return try PerigeeProtocol.encodeTextMetricsBatch(measured)
            }
        }
    }

    // MARK: - NativeSink (invoked on Rust engine thread)

    func deliver(target: NativeTarget, message: Data) throws {
        try answered {
            withCallbackScope {
                let apiTarget = target.toAPI()
                lock.lock()
                let listener = routes[apiTarget]
                lock.unlock()
                // Without a route, the attachment was just detached and the engine will hear of it shortly.
                listener?(message)
            }
        }
    }

    // MARK: - NativeHost (invoked on Rust engine thread)

    func notify(event: NativeEvent) throws {
        try answered {
            withCallbackScope {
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
}

/// Owns the native handle lifetime independently of `BoltFfiEngine` so `deinit` never forms
/// `[weak self]`, in-flight calls outlive teardown until they exit `rwLock.read`, `close()` rejects
/// subsequent calls immediately, and all `closeAndWait()` callers wait for the single teardown
/// with priority inheritance.
private final class EngineLifetime: @unchecked Sendable {
    // Lock order (never inverted): stopLock -> rwLock -> stateLock.
    private let stopLock = NSLock()
    private let rwLock = ReadWriteLock()
    private let stateLock = NSLock()
    private let closeQueue = DispatchQueue(label: "dev.perigee.boltffi.close", qos: .userInitiated)
    private let closeGroup = DispatchGroup()
    private let router: CallbackRouter
    private let customSpawnClose: (@Sendable (@escaping @Sendable () -> Void) -> Void)?
    private var native: NativeEngineHandle?
    private var closing = false
    private var stopped = false
    private var released = false

    init(
        native: NativeEngineHandle,
        router: CallbackRouter,
        spawnClose: (@Sendable (@escaping @Sendable () -> Void) -> Void)?
    ) {
        self.native = native
        self.router = router
        self.customSpawnClose = spawnClose
    }

    func call<T>(_ work: (NativeEngineHandle) throws -> T) throws -> T {
        // Reject immediately if close() has already begun so callers never block behind a
        // writer-preferring `pthread_rwlock_wrlock` waiting on an older in-flight call.
        stateLock.lock()
        let alreadyClosed = closing || released
        stateLock.unlock()
        if alreadyClosed {
            throw PerigeeAPI.PerigeeError(code: .stopped, reason: "the engine is closed")
        }

        return try rwLock.read {
            stateLock.lock()
            let closed = closing || released
            stateLock.unlock()
            guard !closed, let engine = native else {
                throw PerigeeAPI.PerigeeError(code: .stopped, reason: "the engine is closed")
            }
            return try translate { try work(engine) }
        }
    }

    /// Signals stop synchronously and completes join + native handle release off-thread.
    func closeAsync() {
        let shouldSpawn: Bool
        stateLock.lock()
        if closing {
            stateLock.unlock()
            return
        }
        closing = true
        if customSpawnClose != nil {
            closeGroup.enter()
            shouldSpawn = true
        } else {
            // Enqueue under stateLock so any concurrent `closeAndWait()` calling `closeQueue.sync {}`
            // is guaranteed to serialize behind this teardown work item.
            closeQueue.async { [self] in
                self.finishTeardown()
            }
            shouldSpawn = false
        }
        stateLock.unlock()

        stopOnce()

        if shouldSpawn, let spawn = customSpawnClose {
            spawn { [self] in
                self.finishTeardown()
            }
        }
    }

    /// Signals stop and blocks until join + native handle release complete.
    /// If invoked from inside a host callback on the engine thread, delegates to `closeAsync()`
    /// so it never deadlocks or drops the handle while the engine thread is still executing.
    func closeAndWait() {
        closeAsync()
        if router.isOnEngineCallbackThread {
            return
        }
        if customSpawnClose != nil {
            closeGroup.wait()
        } else {
            // `sync` on the serial closeQueue propagates caller QoS (priority inheritance),
            // avoiding priority inversions when the main/user-initiated thread waits.
            closeQueue.sync {}
        }
    }

    @inline(never)
    private func stopOnce() {
        stopLock.lock()
        defer { stopLock.unlock() }
        if stopped { return }
        stopped = true
        rwLock.read {
            _ = try? native?.stop()
        }
    }

    @inline(never)
    private func joinNative() throws {
        let engine: NativeEngineHandle? = rwLock.read { native }
        try engine?.join()
    }

    private func finishTeardown() {
        stopOnce()
        _ = try? joinNative()
        releaseHandleAndComplete()
    }

    private func releaseHandleAndComplete() {
        rwLock.write {
            stateLock.lock()
            released = true
            stateLock.unlock()
            // Drops the final strong reference to `NativeEngineHandle` (and `NativeEngine.deinit`)
            // only after `join()` returned and all in-flight `call()` readers exited `rwLock.read`.
            native = nil
        }
        router.clear()
        if customSpawnClose != nil {
            closeGroup.leave()
        }
    }
}

/// Thin `PerigeeAPI.PerigeeEngine` adapter over BoltFFI generated bindings.
///
/// Confines every generated BoltFFI type inside this module (Rules 33-36), guards native handle
/// liveness with a read-write lock so `close()` never frees a handle under an in-flight call,
/// redacts unexpected host callback errors, and releases all callbacks/threads cleanly on `close()`.
public final class BoltFfiEngine: PerigeeAPI.PerigeeEngine, HeadlessEngine, @unchecked Sendable {
    private let router: CallbackRouter
    private let lifetime: EngineLifetime
    private let attachLock = NSLock()
    private var nextAttachmentId: UInt64 = 0

    public let components: [ComponentChoice]

    public convenience init(
        bundle: Data,
        debug: Bool = false,
        text: TextPort,
        controls: [ControlSpec],
        design: String? = nil,
        overrides: [String: String] = [:],
        hostConfig: HostConfig = HostConfig()
    ) throws {
        let nativeHostConfig = makeNativeHostConfig(hostConfig)
        try self.init(
            text: text,
            controls: controls,
            design: design,
            overrides: overrides,
            openHandle: { renderer, textPort, sink, host in
                let started = try startNativeBridge(
                    renderer: renderer,
                    bundle: bundle,
                    debug: debug,
                    hostConfig: nativeHostConfig,
                    text: textPort,
                    sink: sink,
                    host: host
                )
                return GeneratedEngineHandle(started)
            },
            spawnClose: nil
        )
    }

    internal init(
        text: TextPort,
        controls: [ControlSpec],
        design: String? = nil,
        overrides: [String: String] = [:],
        openHandle: (NativeRenderer, NativeTextPort, NativeSink, NativeHost) throws -> NativeEngineHandle,
        spawnClose: (@Sendable (@escaping @Sendable () -> Void) -> Void)? = nil
    ) throws {
        let router = CallbackRouter(text: text)
        self.router = router
        let rendererSpec = makeNativeRenderer(controls: controls, design: design, overrides: overrides)
        let started = try translate {
            try openHandle(rendererSpec, router, router, router)
        }
        let lifetime = EngineLifetime(native: started, router: router, spawnClose: spawnClose)
        self.lifetime = lifetime
        do {
            let nativeComponents = try lifetime.call { try $0.components() }
            self.components = nativeComponents.map { ComponentChoice(name: $0.name, control: $0.control) }
        } catch {
            lifetime.closeAndWait()
            throw error
        }
    }

    deinit {
        lifetime.closeAsync()
    }

    public func loadBundle(targeting: [String: String]) throws -> String {
        try lifetime.call { try $0.loadBundle(targeting: makeEntries(targeting)) }
    }

    public func startHeadless(environment: Environment, input: PerigeeData?, channels: [String], grants: [String], deadlineMs: UInt64) throws -> UInt64 {
        let env = try encodeProtocol { try PerigeeProtocol.encode(environment) }
        let data = try input.map { value in try encodeProtocol { try PerigeeProtocol.encodeData(value) } }
        return try lifetime.call {
            try $0.startHeadless(environment: env, input: data, channels: channels, grants: grants, deadlineMs: deadlineMs)
        }
    }

    public func sendHostEvent(channel: String, payload: PerigeeData, ttlMs: UInt64) throws {
        let data = try encodeProtocol { try PerigeeProtocol.encodeData(payload) }
        try lifetime.call { try $0.sendHostEvent(channel: channel, payload: data, ttlMs: ttlMs) }
    }

    public func cancelHeadless(context: UInt64) throws {
        try lifetime.call { try $0.cancelHeadless(context: context) }
    }

    public func mount(
        surface: Int32,
        environment: Environment,
        input: PerigeeData?,
        headless: Bool
    ) throws -> MountId {
        try mount(surface: surface, environment: environment, input: input, headless: headless, grants: [])
    }

    public func mount(
        surface: Int32,
        environment: Environment,
        input: PerigeeData?,
        headless: Bool,
        grants: [String]
    ) throws -> MountId {
        let envBytes = try encodeProtocol { try PerigeeProtocol.encode(environment) }
        let inputBytes = try input.map { value in
            try encodeProtocol { try PerigeeProtocol.encodeData(value) }
        }
        let nativeMount = try lifetime.call {
            try $0.mount(
                surface: UInt32(bitPattern: surface),
                headless: headless,
                environment: envBytes,
                input: inputBytes,
                grants: grants
            )
        }
        return nativeMount.toAPI()
    }

    public func prepareDesign(mount: MountId, design: String?, overrides: [String: String]) throws {
        try lifetime.call {
            try $0.prepareDesign(mount: mount.toNative(), design: design, overrides: makeEntries(overrides))
        }
    }

    public func updateInput(mount: MountId, value: PerigeeData?) throws {
        let dataBytes = try encodeProtocol { try PerigeeProtocol.encodeData(value ?? .null) }
        try lifetime.call { try $0.updateInput(mount: mount.toNative(), value: dataBytes) }
    }

    public func dispose(mount: MountId) {
        _ = try? lifetime.call { try $0.dispose(mount: mount.toNative()) }
    }

    public func setSurfaceGrants(surface: Int32, grants: [String]) throws {
        try lifetime.call { try $0.setSurfaceGrants(surface: UInt32(bitPattern: surface), grants: grants) }
    }

    public func revokeGrant(_ grant: String) throws {
        try lifetime.call { try $0.revokeGrant(grant: grant) }
    }

    public func retireSession(_ session: UInt64) throws {
        try lifetime.call { try $0.retireSession(session: session) }
    }

    public func memoryPressure(_ level: MemoryPressure) throws {
        try lifetime.call { try $0.memoryPressure(level: level.rawValue) }
    }

    /// Debug-only hot reload of an encoded candidate bundle. Returns the accepted bundle hash.
    public func reloadCandidate(_ candidate: Data) throws -> String {
        try lifetime.call { try $0.reloadCandidate(candidate: candidate) }
    }

    /// Debug-only structural inspection of a live surface encoded as safe JSON.
    public func inspect(surface: Int32 = 1) throws -> String {
        try lifetime.call { try $0.inspect(surface: UInt32(bitPattern: surface)) }
    }

    /// Returns current engine heap/context/queue resource accounting.
    public func usage() throws -> EngineUsage {
        let u: NativeUsage = try lifetime.call { try $0.usage() }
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
        try lifetime.call { try $0.receive(message: bytes) }
    }

    public func attach(mount: MountId, listener: @escaping MessageListener) throws -> Attachment {
        attachLock.lock()
        nextAttachmentId += 1
        let attachmentId = nextAttachmentId
        attachLock.unlock()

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

    /// Signals the engine to stop immediately and joins/releases the native handle off-thread.
    /// Any calls initiated after `close()` fail immediately with `.stopped`.
    public func close() {
        lifetime.closeAsync()
    }

    /// Stops and synchronously waits until the engine thread has joined and the native handle
    /// has been released. If called from inside a host callback on the engine thread, degrades
    /// safely to `close()` without deadlocking.
    public func closeAndWait() {
        lifetime.closeAndWait()
    }
}

#if DEBUG
extension BoltFfiEngine: DevReloadTarget {}
#endif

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
    } catch is NativeFfiError {
        throw PerigeeAPI.PerigeeError(code: .panicked, reason: "Bridge operation failed")
    }
}

private func encodeProtocol<T>(_ work: () throws -> T) throws -> T {
    do {
        return try work()
    } catch let error as ProtocolError {
        throw PerigeeAPI.PerigeeError(code: .malformed, reason: error.description)
    }
}

internal func answered<T>(_ work: () throws -> T) throws -> T {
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

internal let hostUtcOffsetMinutesKey = "perigee.utc_offset_minutes"
internal let hostTimezoneIdKey = "perigee.timezone_id"

internal func makeNativeHostConfig(_ config: HostConfig) -> NativeHostConfig {
    let tz = TimeZone.current
    var merged: [String: String] = [
        hostUtcOffsetMinutesKey: String(tz.secondsFromGMT() / 60),
        hostTimezoneIdKey: tz.identifier,
    ]
    for (key, value) in config.entries {
        merged[key] = value
    }
    return NativeHostConfig(
        dataDir: config.dataDir,
        cacheDir: config.cacheDir,
        entries: makeEntries(merged)
    )
}

internal extension NativeErrorCode {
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

internal extension NativeEventKind {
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
