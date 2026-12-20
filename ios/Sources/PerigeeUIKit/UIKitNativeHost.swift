#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

/// Serial background `EventDispatcher` backed by a GCD queue so OS callbacks never invoke
/// plugin event handlers or script consumers on the main thread.
public final class BackgroundEventDispatcher: EventDispatcher, @unchecked Sendable {
    private let queue: DispatchQueue
    private let lock = NSLock()
    private var closed = false

    public var isClosed: Bool {
        lock.lock(); defer { lock.unlock() }
        return closed
    }

    public init(label: String = "dev.perigee.native-events") {
        self.queue = DispatchQueue(label: label, qos: .userInitiated)
    }

    public func dispatch(_ block: @escaping @Sendable () -> Void) {
        lock.lock()
        let isClosed = closed
        lock.unlock()
        guard !isClosed else { return }
        queue.async(execute: block)
    }

    public func close() {
        lock.lock()
        closed = true
        lock.unlock()
    }
}

/// UIKit `UIApplicationDelegate` and `UISceneDelegate` adapter for `NativeIntegrationHost`
/// and optional `PerigeeEngine`.
///
/// Tracks scenes using opaque `SceneToken`s keyed by `ObjectIdentifier` without retaining `UIScene`
/// instances, forwards memory warnings to `engine.memoryPressure(.critical)`, and forwards
/// OS permission revocations to both the host and engine.
public final class UIKitNativeHost: @unchecked Sendable {
    public let host: NativeIntegrationHost
    private let lock = NSLock()
    private let engines = NSHashTable<AnyObject>(options: [.weakMemory, .objectPointerPersonality])
    private var nextSceneTokenId: UInt64 = 0
    private var scenes: [ObjectIdentifier: SceneToken] = [:]
    private var activeScenes: Set<ObjectIdentifier> = []

    public init(host: NativeIntegrationHost, engine: PerigeeEngine? = nil) {
        self.host = host
        if let engine { engines.add(engine) }
    }

    public func attachEngine(_ engine: PerigeeEngine) {
        lock.lock()
        engines.add(engine)
        lock.unlock()
    }

    public func detachEngine(_ engine: PerigeeEngine) {
        lock.lock()
        engines.remove(engine)
        lock.unlock()
    }

    private func activeEngines() -> [PerigeeEngine] {
        lock.lock()
        defer { lock.unlock() }
        return engines.allObjects.compactMap { $0 as? PerigeeEngine }
    }

    public var trackedSceneCount: Int {
        lock.lock(); defer { lock.unlock() }
        return scenes.count
    }

    public var activeSceneCount: Int {
        lock.lock(); defer { lock.unlock() }
        return activeScenes.count
    }

    // MARK: - UIApplicationDelegate forwarding

    public func applicationDidFinishLaunching() {
        host.onStartup()
    }

    public func applicationWillEnterForeground() {
        host.onForeground()
    }

    public func applicationDidEnterBackground() {
        host.onBackground()
    }

    public func applicationWillTerminate() {
        lock.lock()
        engines.removeAllObjects()
        scenes.removeAll()
        activeScenes.removeAll()
        lock.unlock()
        host.onTeardown()
    }

    public func applicationDidReceiveMemoryWarning() {
        guard !host.isTornDown else { return }
        for engine in activeEngines() { try? engine.memoryPressure(.critical) }
    }

    // MARK: - UISceneDelegate forwarding

    @discardableResult
    public func sceneDidActivate(_ scene: AnyObject) -> SceneToken? {
        let key = ObjectIdentifier(scene)
        var newlyCreatedToken: SceneToken?
        var enteredForeground = false
        let existingToken: SceneToken?

        lock.lock()
        if host.isTornDown {
            lock.unlock()
            return nil
        }
        if let existing = scenes[key] {
            existingToken = existing
        } else {
            nextSceneTokenId += 1
            let token = SceneToken(id: nextSceneTokenId, name: String(describing: type(of: scene)))
            scenes[key] = token
            newlyCreatedToken = token
            existingToken = token
        }
        let wasEmpty = activeScenes.isEmpty
        activeScenes.insert(key)
        enteredForeground = wasEmpty
        lock.unlock()

        if let newlyCreatedToken {
            host.attachScene(newlyCreatedToken)
        }
        if enteredForeground {
            host.onForeground()
        }
        return existingToken
    }

    public func sceneDidEnterBackground(_ scene: AnyObject) {
        let key = ObjectIdentifier(scene)
        lock.lock()
        let removed = activeScenes.remove(key) != nil
        let enteredBackground = removed && activeScenes.isEmpty
        lock.unlock()

        if enteredBackground && !host.isTornDown {
            host.onBackground()
        }
    }

    public func sceneDidDisconnect(_ scene: AnyObject) {
        let key = ObjectIdentifier(scene)
        lock.lock()
        let token = scenes.removeValue(forKey: key)
        let wasActive = activeScenes.remove(key) != nil
        let enteredBackground = wasActive && activeScenes.isEmpty
        lock.unlock()

        if enteredBackground && !host.isTornDown {
            host.onBackground()
        }
        if let token {
            host.detachScene(token)
        }
    }

    // MARK: - Permissions & App-Private Events

    @discardableResult
    public func onPermissionRevoked(_ permission: String, grant: String? = nil) throws -> Int {
        let cancelled = host.onPermissionRevoked(permission)
        if let grant {
            var failure: Error?
            for engine in activeEngines() {
                do { try engine.revokeGrant(grant) }
                catch { failure = failure ?? error }
            }
            if let failure { throw failure }
        }
        return cancelled
    }

    @discardableResult
    public func deliver(
        channel: String,
        payload: NativeValue,
        expiresAtMs: Int64? = nil
    ) -> EventDispatchResult {
        host.dispatchEvent(NativeEvent(channel: channel, payload: payload, expiresAtMs: expiresAtMs))
    }
}
#endif
