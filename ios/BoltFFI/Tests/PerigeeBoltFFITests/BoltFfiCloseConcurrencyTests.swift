#if canImport(UIKit)
import Foundation
import PerigeeAPI
@testable import PerigeeBoltFFI
import PerigeeUIKit
import UIKit
import XCTest

/// Deterministic handle-lifetime unit tests and real-adapter close-concurrency tests.
final class BoltFfiCloseConcurrencyTests: XCTestCase {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeBoltFFITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // BoltFFI
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
    }

    private func loadCardsBundle() throws -> Data {
        let url = Self.repoRoot.appendingPathComponent("samples/cards/android/assets/cards.bundle")
        return try Data(contentsOf: url)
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

    private func makeMinimalCardsInput() -> PerigeeData {
        .object([
            "cards": .array([
                .object([
                    "id": .number(1),
                    "title": .string("Title 1"),
                    "body": .string("Body 1"),
                ]),
            ]),
        ])
    }

    private final class StubTextPort: TextPort, @unchecked Sendable {
        func measure(_ request: TextRequest) throws -> TextMetrics {
            TextMetrics(width: 40, height: 20, baselines: [15], lineEnds: [1], lines: 1, overflow: false)
        }

        func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics] {
            requests.map { _ in
                TextMetrics(width: 40, height: 20, baselines: [15], lineEnds: [1], lines: 1, overflow: false)
            }
        }
    }

    private final class FakeNativeHandle: NativeEngineHandle, @unchecked Sendable {
        private let lock = NSLock()
        private let onComponents: () throws -> [NativeComponent]
        private let onLoadBundle: ([NativeEntry]) throws -> String
        private let onPrepareDesign: (NativeMount, String?, [NativeEntry]) throws -> Void
        private let onReloadCandidate: (Data) throws -> String
        private let onInspect: (UInt32) throws -> String
        private let onStop: () throws -> Void
        private let onJoin: () throws -> Void
        private let onDeinit: () -> Void

        var stopCount = 0
        var joinCount = 0
        var preparedCalls: [(NativeMount, String?, [NativeEntry])] = []

        init(
            onComponents: @escaping () throws -> [NativeComponent] = { [] },
            onLoadBundle: @escaping ([NativeEntry]) throws -> String = { _ in String(repeating: "a", count: 64) },
            onPrepareDesign: @escaping (NativeMount, String?, [NativeEntry]) throws -> Void = { _, _, _ in },
            onReloadCandidate: @escaping (Data) throws -> String = { _ in String(repeating: "b", count: 64) },
            onInspect: @escaping (UInt32) throws -> String = { surface in "{\"surface\":\(surface)}" },
            onStop: @escaping () throws -> Void = {},
            onJoin: @escaping () throws -> Void = {},
            onDeinit: @escaping () -> Void = {}
        ) {
            self.onComponents = onComponents
            self.onLoadBundle = onLoadBundle
            self.onPrepareDesign = onPrepareDesign
            self.onReloadCandidate = onReloadCandidate
            self.onInspect = onInspect
            self.onStop = onStop
            self.onJoin = onJoin
            self.onDeinit = onDeinit
        }

        deinit {
            onDeinit()
        }

        func loadBundle(targeting: [NativeEntry]) throws -> String {
            try onLoadBundle(targeting)
        }

        func components() throws -> [NativeComponent] {
            try onComponents()
        }

        func mount(surface: UInt32, headless: Bool, environment: Data, input: Data?, grants: [String]) throws -> NativeMount {
            NativeMount(surface: surface, mountGen: 1)
        }

        func startHeadless(environment: Data, input: Data?, channels: [String], grants: [String], deadlineMs: UInt64) throws -> UInt64 { 1 }
        func sendHostEvent(channel: String, payload: Data, ttlMs: UInt64) throws {}
        func cancelHeadless(context: UInt64) throws {}
        func receive(message: Data) throws {}

        func prepareDesign(mount: NativeMount, design: String?, overrides: [NativeEntry]) throws {
            lock.lock()
            preparedCalls.append((mount, design, overrides))
            lock.unlock()
            try onPrepareDesign(mount, design, overrides)
        }

        func updateInput(mount: NativeMount, value: Data) throws {}
        func dispose(mount: NativeMount) throws {}
        func setSurfaceGrants(surface: UInt32, grants: [String]) throws {}
        func revokeGrant(grant: String) throws {}
        func retireSession(session: UInt64) throws {}
        func memoryPressure(level: UInt8) throws {}

        func usage() throws -> NativeUsage {
            NativeUsage(heapBytes: 0, uiContexts: 0, headlessContexts: 0, queuedBytes: 0, queuedPeak: 0, wireBytes: 0, wirePeak: 0)
        }

        func reloadCandidate(candidate: Data) throws -> String {
            try onReloadCandidate(candidate)
        }

        func inspect(surface: UInt32) throws -> String {
            try onInspect(surface)
        }

        func stop() throws {
            lock.lock()
            stopCount += 1
            lock.unlock()
            try onStop()
        }

        func join() throws {
            lock.lock()
            joinCount += 1
            lock.unlock()
            try onJoin()
        }
    }

    /// TextPort that blocks on the first measurement call until released by the test.
    private final class BlockingTextPort: TextPort, @unchecked Sendable {
        private let lock = NSLock()
        private var blockedOnce = false
        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let exited = DispatchSemaphore(value: 0)

        private func blockIfFirst() {
            lock.lock()
            let shouldBlock = !blockedOnce
            blockedOnce = true
            lock.unlock()
            if shouldBlock {
                entered.signal()
                _ = release.wait(timeout: .now() + 10)
                exited.signal()
            }
        }

        func measure(_ request: TextRequest) throws -> TextMetrics {
            blockIfFirst()
            return TextMetrics(width: 40, height: 20, baselines: [15], lineEnds: [1], lines: 1, overflow: false)
        }

        func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics] {
            blockIfFirst()
            return requests.map { _ in
                TextMetrics(width: 40, height: 20, baselines: [15], lineEnds: [1], lines: 1, overflow: false)
            }
        }
    }

    // MARK: - Deterministic Handle Lifetime & Parity Unit Tests

    func testGeneratedErrorAndEventEnumsMatchAPIOneToOne() {
        let mappedErrors = Set(NativeErrorCode.allCases.map { $0.toAPI() })
        let expectedErrors: Set<ErrorCode> = [
            .stopped, .noMount, .retired, .full, .invalid,
            .protocol, .malformed, .incompatible, .unavailable, .panicked,
        ]
        XCTAssertEqual(NativeErrorCode.allCases.count, expectedErrors.count)
        XCTAssertEqual(mappedErrors, expectedErrors)

        let mappedEvents = Set(NativeEventKind.allCases.map { $0.toAPI() })
        let expectedEvents: Set<MountEventKind> = [
            .started, .firstFrameApplied, .healthy, .blockedKeepFrame,
            .blockedFallback, .resumed, .rendererLost, .contained,
            .warning, .reportsDropped, .failed, .disposed,
        ]
        XCTAssertEqual(NativeEventKind.allCases.count, expectedEvents.count)
        XCTAssertEqual(mappedEvents, expectedEvents)
    }

    func testInitFailureDuringComponentsStopsJoinsAndReleasesHandle() {
        let deinited = DispatchSemaphore(value: 0)
        let stopped = DispatchSemaphore(value: 0)
        let joined = DispatchSemaphore(value: 0)

        XCTAssertThrowsError(try BoltFfiEngine(
            text: StubTextPort(),
            controls: [],
            openHandle: { _, _, _, _ in
                FakeNativeHandle(
                    onComponents: { throw NativeError(code: .invalid, reason: "bad controls") },
                    onStop: { stopped.signal() },
                    onJoin: { joined.signal() },
                    onDeinit: { deinited.signal() }
                )
            },
            spawnClose: { $0() }
        )) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .invalid)
        }

        XCTAssertEqual(stopped.wait(timeout: .now() + 2), .success, "stop() must run when components() fails")
        XCTAssertEqual(joined.wait(timeout: .now() + 2), .success, "join() must run when components() fails")
        XCTAssertEqual(deinited.wait(timeout: .now() + 2), .success, "native handle must be released when init fails")
    }

    func testCloseStillJoinsAndReleasesHandleWhenStopThrows() throws {
        let joined = DispatchSemaphore(value: 0)
        let deinited = DispatchSemaphore(value: 0)

        let engine = try BoltFfiEngine(
            text: StubTextPort(),
            controls: [],
            openHandle: { _, _, _, _ in
                FakeNativeHandle(
                    onStop: { throw NativeError(code: .stopped, reason: "already stopped") },
                    onJoin: { joined.signal() },
                    onDeinit: { deinited.signal() }
                )
            },
            spawnClose: { $0() }
        )

        engine.closeAndWait()
        XCTAssertEqual(joined.wait(timeout: .now() + 2), .success)
        XCTAssertEqual(deinited.wait(timeout: .now() + 2), .success)
        XCTAssertThrowsError(try engine.loadBundle()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
    }

    /// Barrier proof: even after `join()` completes during `close()`, the FFI handle MUST NOT
    /// be released (`deinit`) while an in-flight call still holds `rwLock.read`.
    func testNativeHandleIsNeverReleasedWhileInFlightCallExecutes() throws {
        let callEntered = DispatchSemaphore(value: 0)
        let releaseCall = DispatchSemaphore(value: 0)
        let callFinished = DispatchSemaphore(value: 0)
        let joinFinished = DispatchSemaphore(value: 0)
        let handleDeinited = DispatchSemaphore(value: 0)

        let engine = try BoltFfiEngine(
            text: StubTextPort(),
            controls: [],
            openHandle: { _, _, _, _ in
                FakeNativeHandle(
                    onLoadBundle: { _ in
                        callEntered.signal()
                        _ = releaseCall.wait(timeout: .now() + 5)
                        return String(repeating: "c", count: 64)
                    },
                    onJoin: {
                        joinFinished.signal()
                    },
                    onDeinit: {
                        handleDeinited.signal()
                    }
                )
            }
        )

        var callResult: Result<String, Error>?
        DispatchQueue.global(qos: .default).async {
            callResult = Result { try engine.loadBundle() }
            callFinished.signal()
        }

        XCTAssertEqual(callEntered.wait(timeout: .now() + 2), .success)

        // Trigger close while `loadBundle` is blocked inside the FFI call.
        engine.close()
        XCTAssertEqual(joinFinished.wait(timeout: .now() + 2), .success, "join() should complete while call is in flight")

        // New calls must immediately fail with .stopped.
        XCTAssertThrowsError(try engine.usage()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }

        // Native handle MUST STILL BE ALIVE while the in-flight call holds rwLock.read!
        XCTAssertEqual(
            handleDeinited.wait(timeout: .now() + 0.1),
            .timedOut,
            "FFI handle was freed while an in-flight call was still executing!"
        )

        // Also verify closeAndWait() waits until the in-flight call finishes and handle is released.
        let closeWaited = DispatchSemaphore(value: 0)
        DispatchQueue.global(qos: .userInitiated).async {
            engine.closeAndWait()
            closeWaited.signal()
        }
        XCTAssertEqual(closeWaited.wait(timeout: .now() + 0.08), .timedOut)

        // Release the in-flight call: it succeeds, then rwLock.write releases the handle, then closeAndWait unblocks.
        releaseCall.signal()
        XCTAssertEqual(callFinished.wait(timeout: .now() + 2), .success)
        XCTAssertEqual(try callResult?.get(), String(repeating: "c", count: 64))
        XCTAssertEqual(handleDeinited.wait(timeout: .now() + 2), .success, "FFI handle was not released after in-flight call exited")
        XCTAssertEqual(closeWaited.wait(timeout: .now() + 2), .success)
    }

    func testDeinitWithoutExplicitCloseStopsJoinsAndReleasesFakeHandle() throws {
        let stopped = DispatchSemaphore(value: 0)
        let joined = DispatchSemaphore(value: 0)
        let deinited = DispatchSemaphore(value: 0)

        do {
            let engine = try BoltFfiEngine(
                text: StubTextPort(),
                controls: [],
                openHandle: { _, _, _, _ in
                    FakeNativeHandle(
                        onStop: { stopped.signal() },
                        onJoin: { joined.signal() },
                        onDeinit: { deinited.signal() }
                    )
                }
            )
            _ = engine.components
        }

        XCTAssertEqual(stopped.wait(timeout: .now() + 2), .success)
        XCTAssertEqual(joined.wait(timeout: .now() + 2), .success)
        XCTAssertEqual(deinited.wait(timeout: .now() + 2), .success)
    }

    func testPrepareDesignSortsOverridesAndReloadInspectDelegateAndRejectAfterClose() throws {
        var fake: FakeNativeHandle?
        let engine = try BoltFfiEngine(
            text: StubTextPort(),
            controls: [],
            openHandle: { _, _, _, _ in
                let handle = FakeNativeHandle(
                    onPrepareDesign: { mount, design, _ in
                        if design == "broken" { throw NativeError(code: .invalid, reason: "unknown design") }
                        if mount.surface == 99 { throw NativeError(code: .noMount, reason: "missing") }
                    },
                    onReloadCandidate: { data in
                        if data.isEmpty { throw NativeError(code: .malformed, reason: "empty") }
                        return String(repeating: "d", count: 64)
                    },
                    onInspect: { surface in
                        if surface == 99 { throw NativeError(code: .noMount, reason: "missing") }
                        return "{\"surface\":\(surface)}"
                    }
                )
                fake = handle
                return handle
            },
            spawnClose: { $0() }
        )

        try engine.prepareDesign(
            mount: MountId(surface: 2, generation: 5),
            design: "@perigee/uikit",
            overrides: [
                "@perigee/text": "@custom/text",
                "@perigee/button": "@perigee/retro-button",
                "@perigee/slider": "@custom/slider",
            ]
        )
        try engine.prepareDesign(mount: MountId(surface: 2, generation: 5), design: nil, overrides: [:])

        let calls = try XCTUnwrap(fake?.preparedCalls)
        XCTAssertEqual(calls.count, 2)
        XCTAssertEqual(calls[0].0, NativeMount(surface: 2, mountGen: 5))
        XCTAssertEqual(calls[0].1, "@perigee/uikit")
        XCTAssertEqual(calls[0].2, [
            NativeEntry(key: "@perigee/button", value: "@perigee/retro-button"),
            NativeEntry(key: "@perigee/slider", value: "@custom/slider"),
            NativeEntry(key: "@perigee/text", value: "@custom/text"),
        ])
        XCTAssertNil(calls[1].1)
        XCTAssertTrue(calls[1].2.isEmpty)

        XCTAssertThrowsError(try engine.prepareDesign(mount: MountId(surface: 2, generation: 5), design: "broken", overrides: [:])) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .invalid)
        }
        XCTAssertThrowsError(try engine.prepareDesign(mount: MountId(surface: 99, generation: 1), design: nil, overrides: [:])) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .noMount)
        }

        XCTAssertEqual(try engine.reloadCandidate(Data([1, 2, 3])), String(repeating: "d", count: 64))
        XCTAssertThrowsError(try engine.reloadCandidate(Data())) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .malformed)
        }
        XCTAssertEqual(try engine.inspect(surface: 1), "{\"surface\":1}")
        XCTAssertThrowsError(try engine.inspect(surface: 99)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .noMount)
        }

        fake = nil
        engine.closeAndWait()

        XCTAssertThrowsError(try engine.prepareDesign(mount: MountId(surface: 2, generation: 5), design: nil, overrides: [:])) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.reloadCandidate(Data([1]))) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.inspect(surface: 1)) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
    }

    func testAnsweredMapsTextUnavailableAndRedactsArbitraryErrors() {
        XCTAssertThrowsError(try answered { throw TextUnavailableError("gone") }) { error in
            XCTAssertEqual(error as? NativeHostError, .unavailable)
        }
        struct SecretError: Error, CustomStringConvertible {
            var description: String { "/Users/alice/secret_token_999" }
        }
        XCTAssertThrowsError(try answered { throw SecretError() }) { error in
            XCTAssertEqual(error as? NativeHostError, .failed(reason: "host callback failed"))
        }
    }

    // MARK: - Real-Adapter Close Concurrency Tests

    /// `close()` must immediately reject new calls with `.stopped`, and a subsequent
    /// `closeAndWait()` must block until background `join()` and native handle release finish.
    func testCloseRejectsSubsequentCallsImmediatelyAndCloseAndWaitWaitsForJoin() throws {
        let bundle = try loadCardsBundle()
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let textPort = BlockingTextPort()
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: textPort,
            controls: registry.controls,
            design: registry.design
        )
        defer {
            textPort.release.signal()
            engine.closeAndWait()
        }

        _ = try engine.loadBundle()
        let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeMinimalCardsInput(), headless: false)
        let attachment = try engine.attach(mount: mount) { _ in }
        try attachment.environment(revision: 1, environment: makeEnvironment())

        XCTAssertEqual(textPort.entered.wait(timeout: .now() + 5), .success, "Engine thread did not enter TextPort")

        // Signal async close while the Rust engine thread is still running inside TextPort.
        engine.close()

        // Calls made immediately after close() must fail with .stopped, never racing with shutdown.
        XCTAssertThrowsError(try engine.loadBundle()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }
        XCTAssertThrowsError(try engine.usage()) { error in
            XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
        }

        // closeAndWait() after close() must wait until join() actually finishes.
        let waitedDone = DispatchSemaphore(value: 0)
        DispatchQueue.global(qos: .userInitiated).async {
            engine.closeAndWait()
            waitedDone.signal()
        }

        XCTAssertEqual(
            waitedDone.wait(timeout: .now() + 0.1),
            .timedOut,
            "closeAndWait() returned before the engine thread finished joining"
        )

        textPort.release.signal()
        XCTAssertEqual(textPort.exited.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(waitedDone.wait(timeout: .now() + 5), .success, "closeAndWait() did not finish after engine exited")
    }

    /// Concurrent `closeAndWait()` callers must all block until the single teardown finishes.
    func testConcurrentCloseAndWaitCallersAllBlockUntilJoinCompletes() throws {
        let bundle = try loadCardsBundle()
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let textPort = BlockingTextPort()
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: textPort,
            controls: registry.controls,
            design: registry.design
        )
        defer {
            textPort.release.signal()
            engine.closeAndWait()
        }

        _ = try engine.loadBundle()
        let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeMinimalCardsInput(), headless: false)
        let attachment = try engine.attach(mount: mount) { _ in }
        try attachment.environment(revision: 1, environment: makeEnvironment())

        XCTAssertEqual(textPort.entered.wait(timeout: .now() + 5), .success, "Engine thread did not enter TextPort")

        let firstDone = DispatchSemaphore(value: 0)
        let secondDone = DispatchSemaphore(value: 0)

        DispatchQueue.global(qos: .userInitiated).async {
            engine.closeAndWait()
            firstDone.signal()
        }
        Thread.sleep(forTimeInterval: 0.03)
        DispatchQueue.global(qos: .userInitiated).async {
            engine.closeAndWait()
            secondDone.signal()
        }

        XCTAssertEqual(firstDone.wait(timeout: .now() + 0.08), .timedOut, "First closeAndWait() returned before join")
        XCTAssertEqual(secondDone.wait(timeout: .now() + 0.08), .timedOut, "Second concurrent closeAndWait() returned before join")

        textPort.release.signal()
        XCTAssertEqual(firstDone.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(secondDone.wait(timeout: .now() + 5), .success)
    }

    /// Calling `closeAndWait()` from inside a `TextPort`, `MessageListener`, or `MountListener`
    /// callback on the real Rust engine thread must never deadlock and must complete off-thread.
    func testCloseAndWaitFromEngineCallbackThreadsDoesNotDeadlock() throws {
        final class ClosingTextPort: TextPort, @unchecked Sendable {
            weak var engine: BoltFfiEngine?
            let invoked = DispatchSemaphore(value: 0)
            let returned = DispatchSemaphore(value: 0)
            private let lock = NSLock()
            private var fired = false

            private func triggerOnce() {
                lock.lock()
                let first = !fired
                fired = true
                lock.unlock()
                if first {
                    invoked.signal()
                    engine?.closeAndWait()
                    returned.signal()
                }
            }

            func measure(_ request: TextRequest) throws -> TextMetrics {
                triggerOnce()
                return TextMetrics(width: 40, height: 20, baselines: [15], lineEnds: [1], lines: 1, overflow: false)
            }

            func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics] {
                triggerOnce()
                return requests.map { _ in
                    TextMetrics(width: 40, height: 20, baselines: [15], lineEnds: [1], lines: 1, overflow: false)
                }
            }
        }

        let bundle = try loadCardsBundle()
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)

        // 1. Inside TextPort callback.
        do {
            let textPort = ClosingTextPort()
            let engine = try BoltFfiEngine(
                bundle: bundle,
                debug: false,
                text: textPort,
                controls: registry.controls,
                design: registry.design
            )
            textPort.engine = engine
            defer { engine.closeAndWait() }

            _ = try engine.loadBundle()
            let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeMinimalCardsInput(), headless: false)
            let attachment = try engine.attach(mount: mount) { _ in }
            try attachment.environment(revision: 1, environment: makeEnvironment())

            XCTAssertEqual(textPort.invoked.wait(timeout: .now() + 5), .success)
            XCTAssertEqual(textPort.returned.wait(timeout: .now() + 5), .success, "closeAndWait() deadlocked in TextPort callback")
            engine.closeAndWait()
            XCTAssertThrowsError(try engine.usage()) { error in
                XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
            }
        }

        // 2. Inside MessageListener (deliver) callback.
        do {
            let engine = try BoltFfiEngine(
                bundle: bundle,
                debug: false,
                text: StubTextPort(),
                controls: registry.controls,
                design: registry.design
            )
            defer { engine.closeAndWait() }
            _ = try engine.loadBundle()
            let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeMinimalCardsInput(), headless: false)
            let deliveredAndClosed = DispatchSemaphore(value: 0)
            let attachment = try engine.attach(mount: mount) { _ in
                engine.closeAndWait()
                deliveredAndClosed.signal()
            }
            try attachment.environment(revision: 1, environment: makeEnvironment())
            XCTAssertEqual(deliveredAndClosed.wait(timeout: .now() + 5), .success, "closeAndWait() deadlocked in deliver callback")
            engine.closeAndWait()
            XCTAssertThrowsError(try engine.usage()) { error in
                XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
            }
        }

        // 3. Inside MountListener (notify) callback.
        do {
            let engine = try BoltFfiEngine(
                bundle: bundle,
                debug: false,
                text: StubTextPort(),
                controls: registry.controls,
                design: registry.design
            )
            defer { engine.closeAndWait() }
            _ = try engine.loadBundle()
            let notifiedAndClosed = DispatchSemaphore(value: 0)
            _ = engine.addListener { event in
                if event.kind == .started {
                    engine.closeAndWait()
                    notifiedAndClosed.signal()
                }
            }
            _ = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeMinimalCardsInput(), headless: false)
            XCTAssertEqual(notifiedAndClosed.wait(timeout: .now() + 5), .success, "closeAndWait() deadlocked in notify callback")
            engine.closeAndWait()
            XCTAssertThrowsError(try engine.usage()) { error in
                XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
            }
        }
    }

    /// Dropping the last strong reference without calling `close()` must cleanly stop, join, and release.
    func testDeinitWithoutExplicitCloseReleasesRealEngineCleanly() throws {
        let bundle = try loadCardsBundle()
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let textPort = TextKit2Port()
        let firstFrame = DispatchSemaphore(value: 0)

        do {
            let engine = try BoltFfiEngine(
                bundle: bundle,
                debug: false,
                text: textPort,
                controls: registry.controls,
                design: registry.design
            )
            _ = try engine.loadBundle()
            let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeMinimalCardsInput(), headless: false)
            let attachment = try engine.attach(mount: mount) { _ in
                firstFrame.signal()
            }
            try attachment.environment(revision: 1, environment: makeEnvironment())
            XCTAssertEqual(firstFrame.wait(timeout: .now() + 5), .success)
            _ = attachment
        }
        Thread.sleep(forTimeInterval: 0.1)
    }

    /// Stress concurrent API calls racing against `close()` and `closeAndWait()` on the real engine.
    func testConcurrentApiCallsRacingWithCloseAndWaitNeverCrash() throws {
        let bundle = try loadCardsBundle()
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)

        for _ in 0..<8 {
            let textPort = TextKit2Port()
            let engine = try BoltFfiEngine(
                bundle: bundle,
                debug: false,
                text: textPort,
                controls: registry.controls,
                design: registry.design
            )
            _ = try engine.loadBundle()
            let mount = try engine.mount(surface: 1, environment: makeEnvironment(), input: makeMinimalCardsInput(), headless: false)
            let attachment = try engine.attach(mount: mount) { _ in }
            try attachment.environment(revision: 1, environment: makeEnvironment())

            let group = DispatchGroup()
            for worker in 0..<6 {
                group.enter()
                DispatchQueue.global(qos: .userInitiated).async {
                    defer { group.leave() }
                    for step in 0..<25 {
                        switch (worker + step) % 5 {
                        case 0:
                            _ = try? engine.usage()
                        case 1:
                            _ = try? engine.loadBundle()
                        case 2:
                            _ = try? engine.updateInput(mount: mount, value: self.makeMinimalCardsInput())
                        case 3:
                            try? engine.memoryPressure(.moderate)
                        default:
                            _ = try? attachment.environment(revision: UInt64(step + 2), environment: self.makeEnvironment(themeRevision: Int32(step + 2)))
                        }
                    }
                }
            }

            group.enter()
            DispatchQueue.global(qos: .userInitiated).async {
                defer { group.leave() }
                Thread.sleep(forTimeInterval: 0.002)
                engine.close()
            }

            group.enter()
            DispatchQueue.global(qos: .userInitiated).async {
                defer { group.leave() }
                Thread.sleep(forTimeInterval: 0.003)
                engine.closeAndWait()
            }

            XCTAssertEqual(group.wait(timeout: .now() + 10), .success)
            engine.closeAndWait()
            XCTAssertThrowsError(try engine.usage()) { error in
                XCTAssertEqual((error as? PerigeeAPI.PerigeeError)?.code, .stopped)
            }
        }
    }

    func testMakeNativeHostConfigSortsEntries() {
        let native = makeNativeHostConfig(HostConfig(
            dataDir: "/var/mobile/ApplicationSupport",
            cacheDir: "/var/mobile/Caches",
            entries: ["z": "last", "a": "first"]
        ))
        XCTAssertEqual(native.dataDir, "/var/mobile/ApplicationSupport")
        XCTAssertEqual(native.cacheDir, "/var/mobile/Caches")
        let keys = native.entries.map(\.key)
        XCTAssertEqual(keys, keys.sorted())
        let map = Dictionary(uniqueKeysWithValues: native.entries.map { ($0.key, $0.value) })
        XCTAssertEqual(map["a"], "first")
        XCTAssertEqual(map["z"], "last")
        XCTAssertNotNil(map[hostUtcOffsetMinutesKey].flatMap(Int.init))
        XCTAssertFalse((map[hostTimezoneIdKey] ?? "").isEmpty)

        let overridden = makeNativeHostConfig(HostConfig(
            entries: [hostUtcOffsetMinutesKey: "330", hostTimezoneIdKey: "Asia/Kolkata"]
        ))
        let overMap = Dictionary(uniqueKeysWithValues: overridden.entries.map { ($0.key, $0.value) })
        XCTAssertEqual(overMap[hostUtcOffsetMinutesKey], "330")
        XCTAssertEqual(overMap[hostTimezoneIdKey], "Asia/Kolkata")
    }
}
#endif
