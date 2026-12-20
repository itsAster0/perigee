import Foundation
import XCTest
@testable import PerigeeAPI

final class NativeIntegrationTests: XCTestCase {
    private struct SimplePlugin: NativeIntegrationPlugin {
        let id: String
        let platforms: Set<String>
        let requiresPlugins: Set<String>
        let onRegister: (NativeRegistrar) throws -> Void

        init(
            id: String,
            platforms: Set<String>,
            requiresPlugins: Set<String> = [],
            onRegister: @escaping (NativeRegistrar) throws -> Void = { _ in }
        ) {
            self.id = id
            self.platforms = platforms
            self.requiresPlugins = requiresPlugins
            self.onRegister = onRegister
        }

        func register(registrar: NativeRegistrar) throws {
            try onRegister(registrar)
        }
    }

    private final class RecordingSceneListener: SceneLifecycleListener {
        var events: [String] = []
        func onAttach(sceneToken: SceneToken) { events.append("attach:\(sceneToken.id)") }
        func onDetach(sceneToken: SceneToken) { events.append("detach:\(sceneToken.id)") }
    }

    func testIOSEntitlementsUsageDescriptionsAndAndroidOnlyFallback() throws {
        let cameraReq = NativeRequirement(
            kind: .usageDescription,
            name: "NSCameraUsageDescription",
            value: "Scan receipts"
        )
        let keychainReq = NativeRequirement(
            kind: .entitlement,
            name: "keychain-access-groups",
            value: "$(AppIdentifierPrefix)dev.perigee.app"
        )

        let iosCamera = SimplePlugin(id: "@app/ios-camera", platforms: ["ios"]) { reg in
            try reg.requirement(cameraReq)
            try reg.requirement(keychainReq)
        }
        let androidNfc = SimplePlugin(id: "@app/android-nfc", platforms: ["android"]) { reg in
            try reg.requirement(NativeRequirement(kind: .permission, name: "android.permission.NFC"))
        }

        let inlineDispatcher = ClosureEventDispatcher { $0() }

        // Unaccepted iOS usageDescription fails cleanly.
        XCTAssertThrowsError(
            try NativeIntegrationHost.create(
                platform: "ios",
                plugins: [iosCamera, androidNfc],
                acceptedRequirements: [keychainReq],
                dispatcher: inlineDispatcher
            )
        ) { err in
            XCTAssertEqual((err as? NativeIntegrationException)?.error, .unacceptedRequirement)
        }

        // Accepting both iOS requirements succeeds; Android-only plugin is skipped cleanly.
        let host = try NativeIntegrationHost.create(
            platform: "ios",
            plugins: [iosCamera, androidNfc],
            acceptedRequirements: [cameraReq, keychainReq],
            dispatcher: inlineDispatcher
        )

        XCTAssertTrue(host.hasPlugin("@app/ios-camera"))
        XCTAssertFalse(host.hasPlugin("@app/android-nfc"))

        let report = try host.checkAvailability(
            required: ["@app/ios-camera"],
            optional: ["@app/android-nfc"]
        )
        XCTAssertEqual(report.platform, "ios")
        XCTAssertTrue(report.availableOptional.isEmpty)
        XCTAssertEqual(report.missingOptional, ["@app/android-nfc"])

        // Requiring an Android-only plugin on iOS fails with .requiredPluginMissing.
        XCTAssertThrowsError(try host.requirePlugin("@app/android-nfc")) { err in
            XCTAssertEqual((err as? NativeIntegrationException)?.error, .requiredPluginMissing)
        }
    }

    func testPermissionDenialMidFlightRevocationAndCompletion() throws {
        let host = try NativeIntegrationHost.create(
            platform: "ios",
            dispatcher: ClosureEventDispatcher { $0() }
        )

        // Default checker denies all permissions.
        let deniedResult = host.startPermissionJob(permission: "ios.camera") {}
        if case let .failure(err) = deniedResult {
            XCTAssertEqual(err.error, .permissionDenied)
        } else {
            XCTFail("Expected permissionDenied")
        }

        // Grant permission and start two jobs; finish one before revocation.
        host.setPermissionChecker(ClosurePermissionChecker { $0 == "ios.camera" })
        var revocationsA = 0
        var revocationsB = 0
        let jobA = try host.startPermissionJob(permission: "ios.camera") { revocationsA += 1 }.get()
        let jobB = try host.startPermissionJob(permission: "ios.camera") { revocationsB += 1 }.get()
        XCTAssertEqual(host.activePermissionJobCount, 2)

        XCTAssertTrue(host.finishPermissionJob(jobA))
        XCTAssertEqual(host.activePermissionJobCount, 1)

        // Mid-flight OS revocation cancels only the active jobB, exactly once.
        let cancelled = host.onPermissionRevoked("ios.camera")
        XCTAssertEqual(cancelled, 1)
        XCTAssertEqual(revocationsA, 0)
        XCTAssertEqual(revocationsB, 1)
        XCTAssertEqual(host.activePermissionJobCount, 0)

        // Repeated revocation does not invoke callback again.
        XCTAssertEqual(host.onPermissionRevoked("ios.camera"), 0)
        XCTAssertEqual(revocationsB, 1)
        _ = jobB
    }

    private final class LockedBox<T>: @unchecked Sendable {
        private let lock = NSLock()
        private var storage: T
        init(_ value: T) { self.storage = value }
        var value: T {
            get { lock.lock(); defer { lock.unlock() }; return storage }
            set { lock.lock(); defer { lock.unlock() }; storage = newValue }
        }
        func withLock(_ body: (inout T) -> Void) {
            lock.lock(); defer { lock.unlock() }
            body(&storage)
        }
    }

    func testLifecycleSceneFanOutAndBoundedExpiringEventQueue() throws {
        let nowMs = LockedBox<Int64>(1_000)
        let lifecycleEvents = LockedBox<[HostLifecycleEvent]>([])
        let sceneListener = RecordingSceneListener()

        let plugin = SimplePlugin(id: "@app/lifecycle", platforms: ["ios"]) { reg in
            reg.appListener { event in lifecycleEvents.withLock { $0.append(event) } }
            reg.sceneListener { sceneListener }
        }

        let queuedBlocks = LockedBox<[@Sendable () -> Void]>([])
        let dispatcher = ClosureEventDispatcher { block in queuedBlocks.withLock { $0.append(block) } }

        let host = try NativeIntegrationHost.create(
            platform: "ios",
            plugins: [plugin],
            dispatcher: dispatcher,
            clockMs: { nowMs.value },
            maxQueuedEvents: 2
        )

        host.onStartup()
        host.onStartup() // idempotent
        host.onForeground()
        let token = SceneToken(id: 1, name: "MainScene")
        host.attachScene(token)
        XCTAssertEqual(host.attachedSceneCount, 1)

        // Queue events before consumer connects.
        let e1 = NativeEvent(channel: "push", payload: .string("ok"), expiresAtMs: 5_000)
        let eExpired = NativeEvent(channel: "push", payload: .string("old"), expiresAtMs: 900)
        let e2 = NativeEvent(channel: "push", payload: .string("second"), expiresAtMs: 5_000)
        let e3 = NativeEvent(channel: "push", payload: .string("overflow"), expiresAtMs: 5_000)

        XCTAssertEqual(host.dispatchEvent(eExpired), .expired)
        XCTAssertEqual(host.dispatchEvent(e1), .queued)
        XCTAssertEqual(host.dispatchEvent(e2), .queued)
        XCTAssertEqual(host.dispatchEvent(e3), .queueFull)

        let received = LockedBox<[String]>([])
        host.setEventConsumer { ev in
            if case let .string(s) = ev.payload { received.withLock { $0.append(s) } }
            return true
        }
        while true {
            var next: (@Sendable () -> Void)?
            queuedBlocks.withLock { if !$0.isEmpty { next = $0.removeFirst() } }
            guard let block = next else { break }
            block()
        }
        XCTAssertEqual(received.value, ["ok", "second"])
        let stats = host.eventStats()
        XCTAssertEqual(stats.delivered, 2)
        XCTAssertEqual(stats.expired, 1)
        XCTAssertEqual(stats.droppedFull, 1)

        host.onBackground()
        host.onTeardown()
        XCTAssertEqual(lifecycleEvents.value, [.startup, .foreground, .background, .teardown])
        XCTAssertEqual(sceneListener.events, ["attach:1", "detach:1"])
        XCTAssertTrue(host.isTornDown)
        nowMs.value += 100
    }
}
