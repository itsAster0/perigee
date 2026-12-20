#if canImport(UIKit)
import Foundation
import PerigeeAPI
import PerigeeTrackerBoltFFI
import PerigeeUIKit
import UIKit
import XCTest

/// Real-adapter Tracker transport contract tests covering deny-by-default grants,
/// selective read vs write grants, runtime revocation & re-granting, session retirement
/// with account isolation, stale attachments, and clean shutdown over `PerigeeTrackerBridge`.
final class TrackerBoltFFITransportTests: XCTestCase {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeTrackerBoltFFITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // BoltFFI-Tracker
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
    }

    private func loadTrackerBundle() throws -> Data {
        try Data(contentsOf: Self.repoRoot.appendingPathComponent("samples/tracker/tracker-android/assets/tracker.bundle"))
    }

    private func makeSurroundings(
        textPort: TextKit2Port,
        controls: [String: ControlMetrics],
        themeRevision: Int32 = 1
    ) -> UIKitSurroundings {
        let env = Environment(
            width: 1179,
            height: 2556,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: 3.0,
            fontScale: 1.0,
            locale: "en-US",
            rtl: false,
            contrast: .standard,
            reducedMotion: false,
            reducedTransparency: false,
            differentiateWithoutColor: false,
            fontRevision: 1,
            themeRevision: themeRevision,
            metrics: Metrics(generation: 1, controls: controls)
        )
        return UIKitSurroundings(environment: env, palette: .defaultLight, textPort: textPort)
    }

    @discardableResult
    private func waitUntil(timeout: TimeInterval = 10.0, _ condition: () -> Bool) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if condition() { return true }
            RunLoop.main.run(until: Date().addingTimeInterval(0.01))
        }
        return condition()
    }

    private func allViews(in root: UIView) -> [UIView] {
        var result: [UIView] = [root]
        for sub in root.subviews {
            result.append(contentsOf: allViews(in: sub))
        }
        return result
    }

    private func allTextStrings(in root: UIView) -> [String] {
        allViews(in: root).compactMap { ($0 as? PerigeeTextView)?.accessibilityLabel }
    }

    private final class MessageBox: @unchecked Sendable {
        private let lock = NSLock()
        private let semaphore = DispatchSemaphore(value: 0)
        private var queue: [ToRenderer] = []

        func push(_ data: Data) {
            do {
                let decoded = try PerigeeProtocol.decode(data)
                lock.lock()
                queue.append(decoded)
                lock.unlock()
                semaphore.signal()
            } catch {
                XCTFail("Tracker engine sent malformed ToRenderer frame: \(error)")
            }
        }

        func next(timeout: TimeInterval = 5.0) -> ToRenderer? {
            guard semaphore.wait(timeout: .now() + timeout) == .success else { return nil }
            lock.lock()
            defer { lock.unlock() }
            return queue.isEmpty ? nil : queue.removeFirst()
        }

        var count: Int {
            lock.lock()
            defer { lock.unlock() }
            return queue.count
        }
    }

    private final class EventBox: @unchecked Sendable {
        private let condition = NSCondition()
        private var events: [MountEvent] = []

        func record(_ event: MountEvent) {
            condition.lock()
            events.append(event)
            condition.broadcast()
            condition.unlock()
        }

        func wait(for kind: MountEventKind, mount: MountId? = nil, timeout: TimeInterval = 5.0) -> MountEvent? {
            let deadline = Date().addingTimeInterval(timeout)
            condition.lock()
            defer { condition.unlock() }
            while true {
                if let match = events.first(where: { $0.kind == kind && (mount == nil || $0.mount == mount) }) {
                    return match
                }
                if Date() >= deadline { return nil }
                condition.wait(until: deadline)
            }
        }
    }

    // MARK: - Deny-by-Default, Selective Grants, Revocation & Re-grant Recovery

    func testTrackerDenyByDefaultGranularGrantsRevocationAndRegrantRecovery() throws {
        let bundle = try loadTrackerBundle()
        let textPort = TextKit2Port(traitCollection: UITraitCollection(preferredContentSizeCategory: .large), cacheCapacity: 512)
        textPort.update(traitCollection: UITraitCollection(preferredContentSizeCategory: .large), generation: 1)
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)

        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: textPort,
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }
        _ = try engine.loadBundle()

        let rootView = UIView(frame: CGRect(x: 0, y: 0, width: 393, height: 852))
        let host = try SurfaceHost(
            engine: engine,
            textPort: textPort,
            registry: registry,
            surface: 1,
            input: .object([
                "account": .string("student-a"),
                "offline": .bool(false),
                "grant_rev": .number(0),
            ]),
            rootView: rootView
        )
        defer { host.dispose() }
        host.offer(makeSurroundings(textPort: textPort, controls: UIKitPlatformRegistry.controlMetrics(for: host.activeComponents)))

        // 1. Deny-by-default: without grants, Tracker shows the revoked/unavailable state and zero course counts.
        XCTAssertTrue(
            waitUntil {
                let texts = self.allTextStrings(in: rootView)
                return texts.contains("[Revoked] Attendance access unavailable")
            },
            "Deny-by-default must show revoked state before any grants are issued; texts=\(allTextStrings(in: rootView))"
        )
        XCTAssertFalse(allTextStrings(in: rootView).contains { $0.contains("8 courses") })

        // 2. Invalid grant name is safely rejected and does not grant access.
        XCTAssertThrowsError(try engine.setSurfaceGrants(surface: 1, grants: ["bad grant!"]))
        try host.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(1),
        ]))
        RunLoop.main.run(until: Date().addingTimeInterval(0.08))
        XCTAssertTrue(allTextStrings(in: rootView).contains("[Revoked] Attendance access unavailable"))

        // 3. Grant ONLY tracker.read (no tracker.write): courses appear while write remains denied.
        try engine.setSurfaceGrants(surface: 1, grants: ["tracker.read"])
        try host.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(2),
        ]))
        XCTAssertTrue(
            waitUntil {
                let texts = self.allTextStrings(in: rootView)
                return texts.contains { $0.contains("8 courses") }
                    && !texts.contains("[Revoked] Attendance access unavailable")
            },
            "tracker.read alone must load student-a's 8 courses; texts=\(allTextStrings(in: rootView))"
        )

        // 4. Clearing surface grants via setSurfaceGrants(grants: []) immediately revokes access.
        try engine.setSurfaceGrants(surface: 1, grants: [])
        try host.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(3),
        ]))
        XCTAssertTrue(
            waitUntil {
                self.allTextStrings(in: rootView).contains("[Revoked] Attendance access unavailable")
            },
            "Clearing grants via setSurfaceGrants([]) must revoke course visibility"
        )

        // 5. Re-grant tracker.read + tracker.write, then revokeGrant("tracker.read"), then re-grant again.
        try engine.setSurfaceGrants(surface: 1, grants: ["tracker.read", "tracker.write"])
        try host.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(4),
        ]))
        XCTAssertTrue(
            waitUntil { self.allTextStrings(in: rootView).contains { $0.contains("8 courses") } },
            "Re-granting tracker.read/write must restore courses"
        )

        try engine.revokeGrant("tracker.read")
        try host.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(5),
        ]))
        XCTAssertTrue(
            waitUntil { self.allTextStrings(in: rootView).contains("[Revoked] Attendance access unavailable") },
            "revokeGrant('tracker.read') must hide courses"
        )

        try engine.setSurfaceGrants(surface: 1, grants: ["tracker.read", "tracker.write"])
        try host.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(6),
        ]))
        XCTAssertTrue(
            waitUntil { self.allTextStrings(in: rootView).contains { $0.contains("8 courses") } },
            "Re-granting after revokeGrant must restore courses cleanly on the same mount"
        )

        // Release-lean Tracker bridge must exclude dev-tools.
        XCTAssertThrowsError(try engine.inspect(surface: 1)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .unavailable)
        }
        XCTAssertThrowsError(try engine.reloadCandidate(bundle)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .unavailable)
        }
    }

    // MARK: - Session Retirement & Account Isolation (student-a -> student-b)

    func testTrackerSessionRetirementDisposesOldMountAndIsolatesNextAccount() throws {
        let bundle = try loadTrackerBundle()
        let textPort = TextKit2Port(traitCollection: UITraitCollection(preferredContentSizeCategory: .large), cacheCapacity: 512)
        textPort.update(traitCollection: UITraitCollection(preferredContentSizeCategory: .large), generation: 1)
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)

        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: textPort,
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }
        _ = try engine.loadBundle()

        let events = EventBox()
        let token = engine.addListener { events.record($0) }
        defer { engine.removeListener(token) }

        // 1. Mount student-a (8 courses) on session 0.
        let rootA = UIView(frame: CGRect(x: 0, y: 0, width: 393, height: 852))
        let hostA = try SurfaceHost(
            engine: engine,
            textPort: textPort,
            registry: registry,
            surface: 1,
            input: .object([
                "account": .string("student-a"),
                "offline": .bool(false),
                "grant_rev": .number(0),
            ]),
            rootView: rootA
        )
        hostA.offer(makeSurroundings(textPort: textPort, controls: UIKitPlatformRegistry.controlMetrics(for: hostA.activeComponents)))
        XCTAssertTrue(waitUntil { hostA.mount != nil && (hostA.renderer?.store.revision ?? 0) > 0 })
        let mountA = try XCTUnwrap(hostA.mount)

        try engine.setSurfaceGrants(surface: 1, grants: ["tracker.read", "tracker.write"])
        try hostA.updateInput(.object([
            "account": .string("student-a"),
            "offline": .bool(false),
            "grant_rev": .number(1),
        ]))
        XCTAssertTrue(
            waitUntil { self.allTextStrings(in: rootA).contains { $0.contains("8 courses") } },
            "student-a must see 8 courses"
        )

        // 2. Retire session 0: mountA must dispose and UI context count returns to 0.
        try engine.retireSession(0)
        XCTAssertNotNil(events.wait(for: .disposed, mount: mountA), "retireSession(0) must dispose student-a mount")
        XCTAssertEqual(try engine.usage().uiContexts, 0)
        hostA.dispose()

        // 3. Mount student-b (6 isolated courses) on the new session generation.
        let rootB = UIView(frame: CGRect(x: 0, y: 0, width: 393, height: 852))
        let hostB = try SurfaceHost(
            engine: engine,
            textPort: textPort,
            registry: registry,
            surface: 1,
            input: .object([
                "account": .string("student-b"),
                "offline": .bool(false),
                "grant_rev": .number(0),
            ]),
            rootView: rootB
        )
        defer { hostB.dispose() }
        hostB.offer(makeSurroundings(textPort: textPort, controls: UIKitPlatformRegistry.controlMetrics(for: hostB.activeComponents)))
        XCTAssertTrue(waitUntil { hostB.mount != nil && (hostB.renderer?.store.revision ?? 0) > 0 })

        try engine.setSurfaceGrants(surface: 1, grants: ["tracker.read", "tracker.write"])
        try hostB.updateInput(.object([
            "account": .string("student-b"),
            "offline": .bool(false),
            "grant_rev": .number(1),
        ]))
        XCTAssertTrue(
            waitUntil {
                let texts = self.allTextStrings(in: rootB)
                return texts.contains { $0.contains("6 courses") }
                    && !texts.contains { $0.contains("8 courses") }
            },
            "student-b must see 6 isolated courses; texts=\(allTextStrings(in: rootB))"
        )
    }

    // MARK: - Stale Attachments & Shutdown on Tracker Bridge

    func testTrackerStaleAttachmentTakeoverAndPostCloseStoppedContract() throws {
        let bundle = try loadTrackerBundle()
        let textPort = TextKit2Port()
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)

        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: textPort,
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }
        _ = try engine.loadBundle()

        let controls = UIKitPlatformRegistry.controlMetrics(for: try registry.select(engine.components))
        let env = makeSurroundings(textPort: textPort, controls: controls).environment
        let mount = try engine.mount(
            surface: 1,
            environment: env,
            input: .object(["account": .string("student-a"), "offline": .bool(false), "grant_rev": .number(0)]),
            headless: false
        )

        let box1 = MessageBox()
        let att1 = try engine.attach(mount: mount) { box1.push($0) }
        try att1.environment(revision: 1, environment: env)
        let snap1 = try XCTUnwrap(box1.next())
        try att1.ack(revision: snap1.revision)

        // Takeover with att2 retires att1.
        let box2 = MessageBox()
        let att2 = try engine.attach(mount: mount) { box2.push($0) }
        try att2.environment(revision: 2, environment: makeSurroundings(textPort: textPort, controls: controls, themeRevision: 2).environment)
        let snap2 = try XCTUnwrap(box2.next())
        XCTAssertEqual(snap2.target, att2.target)
        try att2.ack(revision: snap2.revision)

        XCTAssertThrowsError(try att1.ack(revision: snap1.revision)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired)
        }
        XCTAssertThrowsError(try att1.resync(seen: snap1.revision)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired)
        }
        XCTAssertThrowsError(try att1.environment(revision: 9, environment: env)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired)
        }

        // Granting + updating input flows only to att2, never att1.
        try engine.setSurfaceGrants(surface: 1, grants: ["tracker.read", "tracker.write"])
        try engine.updateInput(
            mount: mount,
            value: .object(["account": .string("student-a"), "offline": .bool(false), "grant_rev": .number(1)])
        )
        let update2 = try XCTUnwrap(box2.next())
        XCTAssertEqual(update2.target, att2.target)
        XCTAssertEqual(box1.count, 0)

        // Close immediately rejects calls with .stopped, and closeAndWait completes cleanly.
        engine.close()
        XCTAssertThrowsError(try engine.loadBundle()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try att2.ack(revision: update2.revision)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        engine.closeAndWait()
        XCTAssertThrowsError(try engine.usage()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
    }
}
#endif
