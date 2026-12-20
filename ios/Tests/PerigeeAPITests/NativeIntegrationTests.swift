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

    func testStalledDispatcherBoundsDeferredDeliveriesByCountAndBytes() throws {
        let nowMs = LockedBox<Int64>(100)
        let queuedBlocks = LockedBox<[@Sendable () -> Void]>([])
        let dispatcher = ClosureEventDispatcher { block in queuedBlocks.withLock { $0.append(block) } }
        let receiverSeen = LockedBox<[NativeEvent]>([])

        let rxPlugin = SimplePlugin(id: "@app/rx", platforms: ["ios"]) { reg in
            try reg.receiver(channel: "app.rx") { ev in
                receiverSeen.withLock { $0.append(ev) }
            }
        }

        let host = try NativeIntegrationHost.create(
            platform: "ios",
            plugins: [rxPlugin],
            dispatcher: dispatcher,
            clockMs: { nowMs.value },
            maxQueuedEvents: 2,
            maxQueuedBytes: 1024
        )

        let consumerSeen = LockedBox<[NativeEvent]>([])
        host.setEventConsumer { ev in
            consumerSeen.withLock { $0.append(ev) }
            return true
        }

        let c1 = NativeEvent(channel: "headless.ch", payload: .string("one"), expiresAtMs: 150)
        let c2 = NativeEvent(channel: "headless.ch", payload: .string("two"), expiresAtMs: 300)
        let c3 = NativeEvent(channel: "headless.ch", payload: .string("three"), expiresAtMs: 300)
        let r1 = NativeEvent(channel: "app.rx", payload: .string("rx"), expiresAtMs: 300)

        XCTAssertEqual(host.dispatchEvent(c1), .dispatched)
        XCTAssertEqual(host.dispatchEvent(c2), .dispatched)
        XCTAssertEqual(host.dispatchEvent(c3), .queueFull)
        XCTAssertEqual(host.dispatchEvent(r1), .queueFull)
        XCTAssertEqual(host.queuedEventCount, 2)
        XCTAssertGreaterThan(host.queuedBytes, 0)
        XCTAssertEqual(queuedBlocks.value.count, 1)

        // Expiry frees slot and bytes in stalled queue.
        nowMs.value = 150
        XCTAssertEqual(host.dispatchEvent(r1), .dispatched)
        XCTAssertEqual(host.queuedEventCount, 2)

        while true {
            var next: (@Sendable () -> Void)?
            queuedBlocks.withLock { if !$0.isEmpty { next = $0.removeFirst() } }
            guard let block = next else { break }
            block()
        }

        XCTAssertEqual(consumerSeen.value, [c2])
        XCTAssertEqual(receiverSeen.value, [r1])
        XCTAssertEqual(host.queuedEventCount, 0)
        XCTAssertEqual(host.queuedBytes, 0)
        let stats = host.eventStats()
        XCTAssertEqual(stats.delivered, 2)
        XCTAssertEqual(stats.expired, 1)
        XCTAssertEqual(stats.droppedFull, 2)
        XCTAssertEqual(stats.queued, 0)
        XCTAssertEqual(stats.queuedBytes, 0)

        // Byte cap bounds waiting, consumer, and receiver events alike.
        let byteBlocks = LockedBox<[@Sendable () -> Void]>([])
        let byteRxSeen = LockedBox<[NativeEvent]>([])
        let byteHost = try NativeIntegrationHost.create(
            platform: "ios",
            plugins: [SimplePlugin(id: "@app/byte-rx", platforms: ["ios"]) { reg in
                try reg.receiver(channel: "app.rx") { ev in byteRxSeen.withLock { $0.append(ev) } }
            }],
            dispatcher: ClosureEventDispatcher { block in byteBlocks.withLock { $0.append(block) } },
            clockMs: { nowMs.value },
            maxQueuedEvents: 16,
            maxQueuedBytes: 160
        )

        let medium = NativeEvent(channel: "headless.ch", payload: .string(String(repeating: "a", count: 80)))
        let huge = NativeEvent(channel: "headless.ch", payload: .string(String(repeating: "b", count: 200)))
        let mediumRx = NativeEvent(channel: "app.rx", payload: .string(String(repeating: "r", count: 80)))

        XCTAssertEqual(byteHost.dispatchEvent(medium), .queued)
        XCTAssertEqual(byteHost.dispatchEvent(medium), .queueFull)
        XCTAssertEqual(byteHost.dispatchEvent(huge), .queueFull)
        XCTAssertEqual(byteHost.dispatchEvent(mediumRx), .queueFull)
        XCTAssertEqual(byteHost.queuedEventCount, 1)
        XCTAssertGreaterThan(byteHost.queuedBytes, 0)
        XCTAssertLessThanOrEqual(byteHost.queuedBytes, 160)

        let byteConsumerSeen = LockedBox<[NativeEvent]>([])
        byteHost.setEventConsumer { ev in
            byteConsumerSeen.withLock { $0.append(ev) }
            return true
        }
        XCTAssertEqual(byteHost.dispatchEvent(medium), .queueFull)

        while true {
            var next: (@Sendable () -> Void)?
            byteBlocks.withLock { if !$0.isEmpty { next = $0.removeFirst() } }
            guard let block = next else { break }
            block()
        }
        XCTAssertEqual(byteConsumerSeen.value, [medium])
        XCTAssertEqual(byteHost.queuedEventCount, 0)
        XCTAssertEqual(byteHost.queuedBytes, 0)

        XCTAssertEqual(byteHost.dispatchEvent(mediumRx), .dispatched)
        XCTAssertEqual(byteHost.dispatchEvent(medium), .queueFull)
        while true {
            var next: (@Sendable () -> Void)?
            byteBlocks.withLock { if !$0.isEmpty { next = $0.removeFirst() } }
            guard let block = next else { break }
            block()
        }
        XCTAssertEqual(byteRxSeen.value, [mediumRx])
        XCTAssertEqual(byteHost.queuedBytes, 0)

        XCTAssertThrowsError(
            try NativeIntegrationHost.create(
                platform: "ios",
                dispatcher: ClosureEventDispatcher { $0() },
                maxQueuedBytes: -1
            )
        ) { err in
            XCTAssertEqual((err as? NativeIntegrationException)?.error, .invalidConfiguration)
        }
    }

    func testReplacingConsumerPreservesOnlyOfflineEvents() throws {
        let queuedBlocks = LockedBox<[@Sendable () -> Void]>([])
        let dispatcher = ClosureEventDispatcher { block in queuedBlocks.withLock { $0.append(block) } }
        let host = try NativeIntegrationHost.create(
            platform: "ios",
            dispatcher: dispatcher,
            maxQueuedEvents: 8
        )

        let e1 = NativeEvent(channel: "headless.sync", payload: .string("buffered-1"))
        let e2 = NativeEvent(channel: "headless.sync", payload: .string("buffered-2"))
        let e3 = NativeEvent(channel: "headless.sync", payload: .string("deferred-3"))

        XCTAssertEqual(host.dispatchEvent(e1), .queued)
        XCTAssertEqual(host.dispatchEvent(e2), .queued)

        let firstSeen = LockedBox<[NativeEvent]>([])
        let secondSeen = LockedBox<[NativeEvent]>([])
        host.setEventConsumer { ev in
            firstSeen.withLock { $0.append(ev) }
            return true
        }
        XCTAssertEqual(host.dispatchEvent(e3), .dispatched)

        // Replace consumer before stalled dispatcher drains.
        host.setEventConsumer { ev in
            secondSeen.withLock { $0.append(ev) }
            return true
        }
        while true {
            var next: (@Sendable () -> Void)?
            queuedBlocks.withLock { if !$0.isEmpty { next = $0.removeFirst() } }
            guard let block = next else { break }
            block()
        }

        XCTAssertTrue(firstSeen.value.isEmpty)
        XCTAssertEqual(secondSeen.value, [e1, e2])
        XCTAssertEqual(host.queuedEventCount, 0)
        XCTAssertEqual(host.queuedBytes, 0)
        XCTAssertEqual(host.eventStats().delivered, 2)

        // Detaching consumer cancels consumer-targeted deferred deliveries while keeping offline-buffered events.
        let e4 = NativeEvent(channel: "headless.sync", payload: .string("buffered-4"))
        let e5 = NativeEvent(channel: "headless.sync", payload: .string("deferred-5"))
        host.setEventConsumer(nil)
        XCTAssertEqual(host.dispatchEvent(e4), .queued)
        let thirdSeen = LockedBox<[NativeEvent]>([])
        host.setEventConsumer { ev in
            thirdSeen.withLock { $0.append(ev) }
            return true
        }
        XCTAssertEqual(host.dispatchEvent(e5), .dispatched)
        host.setEventConsumer(nil)
        while true {
            var next: (@Sendable () -> Void)?
            queuedBlocks.withLock { if !$0.isEmpty { next = $0.removeFirst() } }
            guard let block = next else { break }
            block()
        }
        XCTAssertTrue(thirdSeen.value.isEmpty)
        XCTAssertEqual(host.queuedEventCount, 1)

        let fourthSeen = LockedBox<[NativeEvent]>([])
        host.setEventConsumer { ev in
            fourthSeen.withLock { $0.append(ev) }
            return true
        }
        while true {
            var next: (@Sendable () -> Void)?
            queuedBlocks.withLock { if !$0.isEmpty { next = $0.removeFirst() } }
            guard let block = next else { break }
            block()
        }
        XCTAssertEqual(fourthSeen.value, [e4])
        XCTAssertEqual(host.queuedEventCount, 0)
        XCTAssertEqual(host.queuedBytes, 0)
    }
}
