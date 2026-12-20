#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit
import XCTest
@testable import PerigeeUIKit

final class UIKitNativeHostTests: XCTestCase {
    private final class DummyScene {}

    private struct LifecycleRecorderPlugin: NativeIntegrationPlugin {
        let id = "@test/recorder"
        let platforms: Set<String> = ["ios"]
        let onApp: @Sendable (HostLifecycleEvent) -> Void
        let onScene: @Sendable (String) -> Void

        final class SceneListenerImpl: SceneLifecycleListener {
            let onScene: @Sendable (String) -> Void
            init(onScene: @escaping @Sendable (String) -> Void) { self.onScene = onScene }
            func onAttach(sceneToken: SceneToken) { onScene("attach:\(sceneToken.id)") }
            func onDetach(sceneToken: SceneToken) { onScene("detach:\(sceneToken.id)") }
        }

        func register(registrar: NativeRegistrar) throws {
            registrar.appListener(onApp)
            registrar.sceneListener { SceneListenerImpl(onScene: onScene) }
        }
    }

    private final class RecordedLog: @unchecked Sendable {
        private let lock = NSLock()
        private var appEvents: [HostLifecycleEvent] = []
        private var sceneEvents: [String] = []

        func appendApp(_ ev: HostLifecycleEvent) {
            lock.lock(); appEvents.append(ev); lock.unlock()
        }

        func appendScene(_ ev: String) {
            lock.lock(); sceneEvents.append(ev); lock.unlock()
        }

        func snapshot() -> ([HostLifecycleEvent], [String]) {
            lock.lock(); defer { lock.unlock() }
            return (appEvents, sceneEvents)
        }
    }

    func testAppAndSceneDelegateForwardingMemoryWarningAndPermissionRevocation() throws {
        let log = RecordedLog()

        let plugin = LifecycleRecorderPlugin(
            onApp: { ev in log.appendApp(ev) },
            onScene: { ev in log.appendScene(ev) }
        )
        let dispatcher = BackgroundEventDispatcher()
        defer { dispatcher.close() }

        let integrationHost = try NativeIntegrationHost.create(
            platform: "ios",
            plugins: [plugin],
            dispatcher: dispatcher
        )
        integrationHost.setPermissionChecker(ClosurePermissionChecker { $0 == "ios.location" })

        let engine = FakeEngine()
        let nativeHost = UIKitNativeHost(host: integrationHost, engine: engine)

        // UIApplicationDelegate startup
        nativeHost.applicationDidFinishLaunching()
        XCTAssertTrue(integrationHost.isStarted)

        // UISceneDelegate activation attaches opaque token and triggers foreground.
        var scene1: DummyScene? = DummyScene()
        weak let weakScene1 = scene1
        let token1 = nativeHost.sceneDidActivate(scene1!)
        XCTAssertNotNil(token1)
        XCTAssertEqual(nativeHost.trackedSceneCount, 1)
        XCTAssertEqual(nativeHost.activeSceneCount, 1)

        // Memory warning forwards MemoryPressure.critical to engine.
        nativeHost.applicationDidReceiveMemoryWarning()
        XCTAssertEqual(engine.memoryPressures, [.critical])

        // Start a permission job and revoke via UIKitNativeHost -> cancels job AND revokes grant on engine!
        var jobCancelled = 0
        _ = try integrationHost.startPermissionJob(permission: "ios.location") {
            jobCancelled += 1
        }.get()
        let cancelled = try nativeHost.onPermissionRevoked("ios.location", grant: "location.read")
        XCTAssertEqual(cancelled, 1)
        XCTAssertEqual(jobCancelled, 1)
        XCTAssertEqual(engine.revokedGrants, ["location.read"])

        // Scene enters background -> app transitions to background.
        nativeHost.sceneDidEnterBackground(scene1!)
        XCTAssertEqual(nativeHost.activeSceneCount, 0)

        // Scene disconnects and is released cleanly (bridge holds no strong ref to UIScene!).
        nativeHost.sceneDidDisconnect(scene1!)
        scene1 = nil
        XCTAssertNil(weakScene1)
        XCTAssertEqual(nativeHost.trackedSceneCount, 0)

        // Termination tears down host cleanly.
        nativeHost.applicationWillTerminate()
        XCTAssertTrue(integrationHost.isTornDown)

        let (recordedApp, recordedScene) = log.snapshot()
        XCTAssertEqual(recordedApp, [.startup, .foreground, .background, .teardown])
        XCTAssertEqual(recordedScene, ["attach:1", "detach:1"])
    }
}
#endif
