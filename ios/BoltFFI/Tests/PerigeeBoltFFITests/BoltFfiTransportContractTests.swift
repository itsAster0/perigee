#if canImport(UIKit)
import Foundation
import PerigeeAPI
import PerigeeBoltFFI
import PerigeeUIKit
import UIKit
import XCTest

/// Real-adapter transport conformance suite for `BoltFfiEngine` (ARCHITECTURE.md Rules 33-36):
/// mount lifecycle, stale attachments, resync, failure containment, error translation,
/// release-lean guards, headless/session/pressure controls, and shutdown contract.
final class BoltFfiTransportContractTests: XCTestCase {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeBoltFFITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // BoltFFI
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
    }

    private func loadBundle(_ relativePath: String) throws -> Data {
        try Data(contentsOf: Self.repoRoot.appendingPathComponent(relativePath))
    }

    private func makeEnvironment(themeRevision: Int32 = 1) -> Environment {
        Environment(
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
            metrics: Metrics(generation: 1, controls: ButtonUIKitBinding.defaultMetrics)
        )
    }

    private func makeCardsInput(title: String = "Card 1", body: String = "Body 1") -> PerigeeData {
        .object([
            "cards": .array([
                .object([
                    "id": .number(1),
                    "title": .string(title),
                    "body": .string(body),
                ]),
            ]),
        ])
    }

    private func makeDiagnosticsInput(command: String) -> PerigeeData {
        .object(["command": .string(command)])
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
                XCTFail("Engine sent malformed ToRenderer frame: \(error)")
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
        private let lock = NSLock()
        private let condition = NSCondition()
        private var events: [MountEvent] = []

        func record(_ event: MountEvent) {
            condition.lock()
            events.append(event)
            condition.broadcast()
            condition.unlock()
        }

        func wait(
            for kind: MountEventKind,
            mount: MountId? = nil,
            timeout: TimeInterval = 5.0
        ) -> MountEvent? {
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

        var snapshot: [MountEvent] {
            condition.lock()
            defer { condition.unlock() }
            return events
        }
    }

    // MARK: - Mount Lifecycle, Pre-load Refusal, Component Order, Usage Baseline

    func testMountLifecyclePreloadRefusalStableHashOrderedComponentsAndUsageBaseline() throws {
        let bundle = try loadBundle("samples/cards/android/assets/cards.bundle")
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
            design: BuiltinsUIKitPlugin.design
        )
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: TextKit2Port(),
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }

        // Mounting before loadBundle() must fail with .invalid.
        XCTAssertThrowsError(
            try engine.mount(surface: 1, environment: makeEnvironment(), input: makeCardsInput(), headless: false)
        ) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .invalid)
        }

        // Components must be in strictly sorted name order (wire numbering).
        let names = engine.components.map(\.name)
        XCTAssertFalse(names.isEmpty)
        XCTAssertEqual(names, names.sorted(), "Components must arrive in deterministic wire numbering order")

        // Bundle hash must be 64-char hex and stable across repeated calls.
        let hash1 = try engine.loadBundle()
        let hash2 = try engine.loadBundle()
        XCTAssertEqual(hash1.count, 64)
        XCTAssertEqual(hash1, hash2)

        let events = EventBox()
        let token = engine.addListener { events.record($0) }
        defer { engine.removeListener(token) }

        let messages = MessageBox()
        let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeCardsInput(), headless: false)
        let attachment = try engine.attach(mount: mount) { messages.push($0) }
        try attachment.environment(revision: 1, environment: makeEnvironment())

        let first = try XCTUnwrap(messages.next(), "Expected initial snapshot")
        guard case let .snapshot(snapshot) = first else {
            return XCTFail("First message to a new attachment must be a Snapshot, got \(first)")
        }
        XCTAssertEqual(snapshot.target, attachment.target)
        XCTAssertGreaterThanOrEqual(snapshot.revision, 1)

        let activeUsage = try engine.usage()
        XCTAssertEqual(activeUsage.uiContexts, 1)
        XCTAssertGreaterThan(activeUsage.wireBytes, 0)

        try attachment.ack(revision: snapshot.revision)
        XCTAssertNotNil(events.wait(for: .started, mount: mount))
        XCTAssertNotNil(events.wait(for: .firstFrameApplied, mount: mount))
        try attachment.confirmHealthy(seen: snapshot.revision)

        // Dispose mount and verify resources return to baseline.
        engine.dispose(mount: mount)
        XCTAssertNotNil(events.wait(for: .disposed, mount: mount))

        let afterDispose = try engine.usage()
        XCTAssertEqual(afterDispose.uiContexts, 0)
        XCTAssertEqual(afterDispose.heapBytes, 0)

        // Stale mount operations must fail with .noMount.
        XCTAssertThrowsError(try engine.attach(mount: mount) { _ in }) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .noMount)
        }
        XCTAssertThrowsError(try engine.updateInput(mount: mount, value: makeCardsInput())) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .noMount)
        }
        XCTAssertThrowsError(try engine.prepareDesign(mount: mount, design: RetroUIKitPlugin.design, overrides: [:])) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .noMount)
        }
    }

    // MARK: - Stale Attachments (Takeover, Detach, Reattach) & Resync

    func testStaleAttachmentsRejectedOnTakeoverAndDetachAndReattachResumes() throws {
        let bundle = try loadBundle("samples/cards/android/assets/cards.bundle")
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: TextKit2Port(),
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }
        _ = try engine.loadBundle()

        let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeCardsInput(title: "v1"), headless: false)

        // 1. Attach att1 and receive its initial snapshot.
        let box1 = MessageBox()
        let att1 = try engine.attach(mount: mount) { box1.push($0) }
        try att1.environment(revision: 1, environment: makeEnvironment())
        let msg1 = try XCTUnwrap(box1.next())
        guard case let .snapshot(snap1) = msg1 else {
            return XCTFail("Expected initial snapshot on att1")
        }
        XCTAssertEqual(snap1.target, att1.target)
        try att1.ack(revision: snap1.revision)

        // 2. Take over with att2 on the same mount: att2 receives a fresh snapshot, att1 is retired.
        let box2 = MessageBox()
        let att2 = try engine.attach(mount: mount) { box2.push($0) }
        XCTAssertNotEqual(att1.target, att2.target)
        try att2.environment(revision: 2, environment: makeEnvironment(themeRevision: 2))
        let msg2 = try XCTUnwrap(box2.next())
        guard case let .snapshot(snap2) = msg2 else {
            return XCTFail("Takeover attachment must start with a Snapshot")
        }
        XCTAssertEqual(snap2.target, att2.target)
        try att2.ack(revision: snap2.revision)

        // Every operation on superseded att1 must fail with .retired.
        assertAttachmentRetired(att1, rev: snap1.revision)

        // Updates now flow ONLY to att2, never to att1.
        try engine.updateInput(mount: mount, value: makeCardsInput(title: "v2"))
        let updateFor2 = try XCTUnwrap(box2.next(), "att2 must receive update after takeover")
        XCTAssertEqual(updateFor2.target, att2.target)
        try att2.ack(revision: updateFor2.revision)
        XCTAssertEqual(box1.count, 0, "Retired att1 must receive zero messages after takeover")

        // 3. Resync on live att2 must produce a fresh snapshot.
        try att2.resync(seen: updateFor2.revision)
        let resynced = try XCTUnwrap(box2.next(), "resync() must deliver a fresh Snapshot")
        guard case let .snapshot(resyncSnap) = resynced else {
            return XCTFail("Expected Snapshot after resync(), got \(resynced)")
        }
        XCTAssertEqual(resyncSnap.target, att2.target)
        try att2.ack(revision: resyncSnap.revision)

        // 4. Explicit detach() retires att2 and stops further deliveries.
        att2.detach()
        assertAttachmentRetired(att2, rev: resyncSnap.revision)

        // 5. Reattach att3 on the same still-live mount receives a fresh snapshot and resumes updates.
        let box3 = MessageBox()
        let att3 = try engine.attach(mount: mount) { box3.push($0) }
        try att3.environment(revision: 3, environment: makeEnvironment(themeRevision: 3))
        let msg3 = try XCTUnwrap(box3.next())
        guard case let .snapshot(snap3) = msg3 else {
            return XCTFail("Reattached att3 must receive a fresh Snapshot")
        }
        XCTAssertEqual(snap3.target, att3.target)
        try att3.ack(revision: snap3.revision)

        try engine.updateInput(mount: mount, value: makeCardsInput(title: "v3"))
        let updateFor3 = try XCTUnwrap(box3.next())
        XCTAssertEqual(updateFor3.target, att3.target)
        XCTAssertEqual(box2.count, 0, "Detached att2 must receive zero messages")
        XCTAssertEqual(box1.count, 0, "Superseded att1 must receive zero messages")
        att3.detach()
    }

    private func assertAttachmentRetired(_ attachment: Attachment, rev: UInt64, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertThrowsError(try attachment.ack(revision: rev), file: file, line: line) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired, file: file, line: line)
        }
        XCTAssertThrowsError(try attachment.environment(revision: 99, environment: makeEnvironment()), file: file, line: line) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired, file: file, line: line)
        }
        XCTAssertThrowsError(
            try attachment.event(node: 1, bindingGeneration: 1, observed: rev, sequence: 1, payload: EventPayload(event: 1, fields: [:])),
            file: file,
            line: line
        ) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired, file: file, line: line)
        }
        XCTAssertThrowsError(try attachment.resync(seen: rev), file: file, line: line) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired, file: file, line: line)
        }
        XCTAssertThrowsError(try attachment.confirmHealthy(seen: rev), file: file, line: line) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired, file: file, line: line)
        }
        XCTAssertThrowsError(
            try attachment.islandReport(node: 1, environment: 1, measureRev: 1, sequence: 1, widthPx: 100, heightPx: 50),
            file: file,
            line: line
        ) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .retired, file: file, line: line)
        }
    }

    // MARK: - Failure Modes, Error Translation, Release Guards

    func testInvalidInitCorruptBundleBadDesignOversizedInputAndReleaseDevToolsUnavailable() throws {
        let bundle = try loadBundle("samples/cards/android/assets/cards.bundle")
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
            design: BuiltinsUIKitPlugin.design
        )

        // 1. Unknown design at init fails with .invalid cleanly.
        XCTAssertThrowsError(try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: TextKit2Port(),
            controls: registry.controls,
            design: "@nonexistent/design"
        )) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .invalid)
        }

        // 2. Corrupt bundle bytes fail loadBundle cleanly without crashing.
        do {
            let badEngine = try BoltFfiEngine(
                bundle: Data([0xDE, 0xAD, 0xBE, 0xEF]),
                debug: false,
                text: TextKit2Port(),
                controls: registry.controls,
                design: registry.design
            )
            defer { badEngine.closeAndWait() }
            XCTAssertThrowsError(try badEngine.loadBundle()) { error in
                let code = (error as? PerigeeAPI.PerigeeError)?.code
                XCTAssertTrue(
                    code == .malformed || code == .protocol || code == .incompatible || code == .unavailable,
                    "Unexpected error code for corrupt bundle: \(String(describing: code))"
                )
            }
        }

        // 3. Live engine checks: bad prepareDesign, oversized input (.full), release dev-tools (.unavailable).
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: true,
            text: TextKit2Port(),
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }
        _ = try engine.loadBundle()
        let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeCardsInput(), headless: false)

        // Bad override in prepareDesign returns .invalid and leaves mount alive.
        XCTAssertThrowsError(
            try engine.prepareDesign(mount: mount, design: nil, overrides: ["@perigee/button": "@missing/control"])
        ) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .invalid)
        }

        // Single string exceeding protocol maxTextBytes (64 KiB) fails wire encoding with .malformed.
        let singleTooLong = PerigeeData.object(["blob": .string(String(repeating: "x", count: 70_000))])
        XCTAssertThrowsError(try engine.updateInput(mount: mount, value: singleTooLong)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .malformed)
        }

        // Validly encoded input exceeding surface_bytes (256 KiB) fails with .full on both mount and updateInput.
        let chunk = String(repeating: "x", count: 50_000)
        let hugeInput = PerigeeData.object(["chunks": .array(Array(repeating: .string(chunk), count: 6))])
        XCTAssertThrowsError(try engine.updateInput(mount: mount, value: hugeInput)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .full)
        }
        XCTAssertThrowsError(
            try engine.mount(surface: 2, environment: makeEnvironment(), input: hugeInput, headless: false)
        ) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .full)
        }

        // Release-lean PerigeeBridge.xcframework excludes dev-tools: reloadCandidate and inspect must return .unavailable.
        XCTAssertThrowsError(try engine.reloadCandidate(bundle)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .unavailable)
        }
        XCTAssertThrowsError(try engine.inspect(surface: 1)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .unavailable)
        }
    }

    func testTextPortUnavailableAndWrongBatchLengthSurfaceBlockedFallback() throws {
        final class UnavailableTextPort: TextPort {
            func measure(_ request: TextRequest) throws -> TextMetrics {
                throw TextUnavailableError("font cache evicted")
            }
            func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics] {
                throw TextUnavailableError("font cache evicted")
            }
        }
        final class WrongLengthBatchTextPort: TextPort {
            func measure(_ request: TextRequest) throws -> TextMetrics {
                TextMetrics(width: 10, height: 10, baselines: [8], lineEnds: [1], lines: 1, overflow: false)
            }
            func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics] {
                [] // Deliberately shorter than requested count.
            }
        }

        let bundle = try loadBundle("samples/cards/android/assets/cards.bundle")
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)

        for port in [UnavailableTextPort() as TextPort, WrongLengthBatchTextPort() as TextPort] {
            let engine = try BoltFfiEngine(
                bundle: bundle,
                debug: false,
                text: port,
                controls: registry.controls,
                design: registry.design
            )
            defer { engine.closeAndWait() }
            _ = try engine.loadBundle()

            let events = EventBox()
            _ = engine.addListener { events.record($0) }
            let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeCardsInput(), headless: false)
            let attachment = try engine.attach(mount: mount) { _ in }
            try attachment.environment(revision: 1, environment: makeEnvironment())

            let blocked = try XCTUnwrap(events.wait(for: .blockedFallback, mount: mount), "Expected blockedFallback event")
            XCTAssertEqual(blocked.code, "unavailable")
            XCTAssertEqual(blocked.phase, "layout")
            XCTAssertFalse(blocked.message.isEmpty)
        }
    }

    func testDiagnosticsScriptErrorAndBusyLoopDeadlineAreContained() throws {
        let diagBundle = try loadBundle("samples/cards/checks/assets/diagnostics.bundle")
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)

        // 1. Luau script runtime error ("fail") emits .failed(code: "script") and clears routes.
        do {
            let engine = try BoltFfiEngine(
                bundle: diagBundle,
                debug: false,
                text: TextKit2Port(),
                controls: registry.controls,
                design: registry.design
            )
            defer { engine.closeAndWait() }
            _ = try engine.loadBundle()

            let events = EventBox()
            _ = engine.addListener { events.record($0) }
            let box = MessageBox()

            let mount = try engine.mount(
                surface: 1,
                environment: makeEnvironment(),
                input: makeDiagnosticsInput(command: "none"),
                headless: false
            )
            let att = try engine.attach(mount: mount) { box.push($0) }
            try att.environment(revision: 1, environment: makeEnvironment())
            let snap = try XCTUnwrap(box.next())
            try att.ack(revision: snap.revision)

            try engine.updateInput(mount: mount, value: makeDiagnosticsInput(command: "fail"))
            let failed = try XCTUnwrap(events.wait(for: .failed, mount: mount, timeout: 5.0))
            XCTAssertEqual(failed.code, "script")
            XCTAssertGreaterThan(failed.incident, 0)

            // Engine remains usable for a fresh healthy mount after script failure containment.
            let fresh = try engine.mount(
                surface: 1,
                environment: makeEnvironment(),
                input: makeDiagnosticsInput(command: "none"),
                headless: false
            )
            let freshBox = MessageBox()
            let freshAtt = try engine.attach(mount: fresh) { freshBox.push($0) }
            try freshAtt.environment(revision: 1, environment: makeEnvironment())
            XCTAssertNotNil(freshBox.next(), "Fresh mount after contained script failure must render")
        }

        // 2. Luau infinite loop ("spin") hits turn budget, emits .failed(code: "deadline"), and stops output.
        do {
            let engine = try BoltFfiEngine(
                bundle: diagBundle,
                debug: false,
                text: TextKit2Port(),
                controls: registry.controls,
                design: registry.design
            )
            defer { engine.closeAndWait() }
            _ = try engine.loadBundle()

            let events = EventBox()
            _ = engine.addListener { events.record($0) }
            let box = MessageBox()

            let mount = try engine.mount(
                surface: 1,
                environment: makeEnvironment(),
                input: makeDiagnosticsInput(command: "none"),
                headless: false
            )
            let att = try engine.attach(mount: mount) { box.push($0) }
            try att.environment(revision: 1, environment: makeEnvironment())
            let snap = try XCTUnwrap(box.next())
            try att.ack(revision: snap.revision)

            try engine.updateInput(mount: mount, value: makeDiagnosticsInput(command: "spin"))
            let failed = try XCTUnwrap(events.wait(for: .failed, mount: mount, timeout: 10.0))
            XCTAssertEqual(failed.code, "deadline")
            XCTAssertGreaterThan(failed.incident, 0)
        }
    }

    // MARK: - Headless Mount, Session Retirement, Memory Pressure & Complete Shutdown Contract

    func testHeadlessMountSessionRetirementMemoryPressureAndPostShutdownContract() throws {
        let bundle = try loadBundle("samples/cards/android/assets/cards.bundle")
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: TextKit2Port(),
            controls: registry.controls,
            design: registry.design
        )
        defer { engine.closeAndWait() }
        _ = try engine.loadBundle()

        let events = EventBox()
        _ = engine.addListener { events.record($0) }

        // 1. Headless mount accounting & disposal.
        XCTAssertThrowsError(try engine.startHeadless(
            environment: makeEnvironment(), input: nil, channels: [""], grants: [], deadlineMs: 500
        )) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .invalid)
        }
        XCTAssertThrowsError(try engine.sendHostEvent(channel: "", payload: .null, ttlMs: 500)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .invalid)
        }
        XCTAssertThrowsError(try engine.cancelHeadless(context: 0)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .noMount)
        }
        let headlessMount = try engine.mount(surface: 10, environment: makeEnvironment(), input: makeCardsInput(), headless: true)
        XCTAssertNotNil(events.wait(for: .started, mount: headlessMount))
        XCTAssertEqual(try engine.usage().headlessContexts, 1)
        engine.dispose(mount: headlessMount)
        XCTAssertNotNil(events.wait(for: .disposed, mount: headlessMount))
        XCTAssertEqual(try engine.usage().headlessContexts, 0)

        // 2. UI mount + memory pressure preserves active mount.
        let uiMount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeCardsInput(title: "before"), headless: false)
        let box = MessageBox()
        let att = try engine.attach(mount: uiMount) { box.push($0) }
        try att.environment(revision: 1, environment: makeEnvironment())
        let snap = try XCTUnwrap(box.next())
        try att.ack(revision: snap.revision)

        try engine.memoryPressure(.moderate)
        try engine.memoryPressure(.critical)
        try engine.updateInput(mount: uiMount, value: makeCardsInput(title: "after pressure"))
        let postPressure = try XCTUnwrap(box.next(), "Mount must stay live after memory pressure")
        try att.ack(revision: postPressure.revision)

        // 3. Session retirement disposes session-0 mount and permits a fresh mount on session 1.
        try engine.retireSession(0)
        XCTAssertNotNil(events.wait(for: .disposed, mount: uiMount))
        XCTAssertEqual(try engine.usage().uiContexts, 0)

        let freshMount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeCardsInput(title: "session 1"), headless: false)
        let freshBox = MessageBox()
        let freshAtt = try engine.attach(mount: freshMount) { freshBox.push($0) }
        try freshAtt.environment(revision: 1, environment: makeEnvironment())
        XCTAssertNotNil(freshBox.next(), "Fresh mount after retireSession(0) must render")

        // 4. Shutdown contract: closeAndWait() releases everything and every throwing API returns .stopped.
        engine.closeAndWait()
        engine.close() // Idempotent
        engine.closeAndWait() // Idempotent

        XCTAssertThrowsError(try engine.loadBundle()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.mount(surface: 2, environment: makeEnvironment(), input: nil, headless: false)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.prepareDesign(mount: freshMount, design: nil, overrides: [:])) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.updateInput(mount: freshMount, value: nil)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.attach(mount: freshMount) { _ in }) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.usage()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.reloadCandidate(bundle)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.inspect(surface: 1)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try freshAtt.ack(revision: 1)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try freshAtt.environment(revision: 2, environment: makeEnvironment())) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try freshAtt.resync(seen: 1)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try freshAtt.confirmHealthy(seen: 1)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(
            try freshAtt.event(node: 1, bindingGeneration: 1, observed: 1, sequence: 1, payload: EventPayload(event: 1, fields: [:]))
        ) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(
            try freshAtt.islandReport(node: 1, environment: 1, measureRev: 1, sequence: 1, widthPx: 50, heightPx: 50)
        ) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }

        // Cleanup is idempotent. Mutations report shutdown.
        engine.dispose(mount: freshMount)
        XCTAssertThrowsError(try engine.setSurfaceGrants(surface: 1, grants: ["tracker.read"]))
        XCTAssertThrowsError(try engine.revokeGrant("tracker.read"))
        XCTAssertThrowsError(try engine.retireSession(1))
        XCTAssertThrowsError(try engine.memoryPressure(.critical))
        freshAtt.detach()
    }

    func testHostConfigStartupThroughPublicApi() throws {
        let config = HostConfig(
            dataDir: "/var/mobile/ApplicationSupport",
            cacheDir: "/var/mobile/Caches",
            entries: ["z": "last", "a": "first"]
        )
        let bundle = try loadBundle("samples/cards/android/assets/cards.bundle")
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: TextKit2Port(),
            controls: registry.controls,
            design: registry.design,
            hostConfig: config
        )
        defer { engine.closeAndWait() }
        XCTAssertFalse(try engine.loadBundle().isEmpty)
    }
}
#endif
