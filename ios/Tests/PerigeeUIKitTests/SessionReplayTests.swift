#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit
import XCTest
@testable import PerigeeUIKit

// MARK: - Test Fakes shared across PerigeeUIKitTests

struct PadProps: Equatable, Sendable {
    var fields: PropSet = [:]
}

struct PadCodec: ComponentCodec {
    static let shared = PadCodec()
    let name = "@test/pad"
    let version = "1.0"
    let fingerprint: UInt64 = 1
    let initial = PadProps()

    func set(_ props: PadProps, id: UInt16, value: PropValue) throws -> PadProps {
        if id == 99 { throw SchemaError.unknownProp(component: name, id: id) }
        var copy = props
        copy.fields[id] = value
        return copy
    }

    func reset(_ props: PadProps, id: UInt16) throws -> PadProps {
        var copy = props
        copy.fields.removeValue(forKey: id)
        return copy
    }
}

final class PadUIKitBinding: UIKitComponentBinding {
    let codec = PadCodec.shared
    let id: String
    let design: String
    let behaviors: [String] = []
    var journal: [String] = []
    var onConnect: ((UIKitNodeScope<PadProps>) -> Void)?
    var onDisconnect: ((UIKitNodeScope<PadProps>) -> Void)?

    init(id: String = "@test/pad-control", design: String = "@test/design") {
        self.id = id
        self.design = design
    }

    func makeView(scope: UIKitNodeScope<PadProps>) -> UIView { UIView() }
    func updateView(_ view: UIView, scope: UIKitNodeScope<PadProps>) {}
    func connect(scope: UIKitNodeScope<PadProps>) {
        onConnect?(scope)
        journal.append("connect \(scope.id)")
    }
    func reset(scope: UIKitNodeScope<PadProps>) {
        journal.append("reset \(scope.id)")
    }
    func disconnect(scope: UIKitNodeScope<PadProps>) {
        onDisconnect?(scope)
        journal.append("disconnect \(scope.id)")
    }
}

final class SinglePlugin: UIKitPerigeePlugin {
    let id: String
    private let registerBlock: (UIKitPlatformRegistrar) -> Void

    init(id: String = "@test/plugin", _ registerBlock: @escaping (UIKitPlatformRegistrar) -> Void) {
        self.id = id
        self.registerBlock = registerBlock
    }

    func register(registrar: UIKitPlatformRegistrar) {
        registerBlock(registrar)
    }
}

final class FakeEngine: PerigeeEngine {
    let components: [ComponentChoice]
    var sent: [ToEngine] = []
    var listeners: [(Target, MessageListener)] = []
    var nextAttachment: UInt64 = 1
    var preparedDesigns: [(String?, [String: String])] = []
    var prepareError: PerigeeError?
    var attachErrorOnAttempt: Int?
    private var attachAttempts = 0
    var revokedGrants: [String] = []
    var memoryPressures: [MemoryPressure] = []
    private var mountListeners: [UInt64: MountListener] = [:]
    private var nextListenerId: UInt64 = 0

    init(components: [ComponentChoice] = []) {
        self.components = components
    }

    private final class FakeAttachment: Attachment {
        let target: Target
        unowned let engine: FakeEngine
        var live = true

        init(target: Target, engine: FakeEngine) {
            self.target = target
            self.engine = engine
        }

        private func send(_ msg: ToEngine) throws {
            guard live else { throw PerigeeError(code: .retired, reason: "detached") }
            engine.sent.append(msg)
        }

        func environment(revision: UInt64, environment: Environment) throws {
            try send(.surroundings(EnvUpdate(target: target, revision: revision, environment: environment)))
        }

        func event(
            node: UInt64,
            bindingGeneration: Int32,
            observed: UInt64,
            sequence: UInt64,
            payload: EventPayload
        ) throws {
            try send(.event(Event(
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
            try send(.islandReport(IslandReport(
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
            try send(.ack(Ack(target: target, revision: revision)))
        }

        func resync(seen: UInt64) throws {
            try send(.control(Control(target: target, kind: .resync, seen: seen)))
        }

        func confirmHealthy(seen: UInt64) throws {
            try send(.control(Control(target: target, kind: .confirmHealthy, seen: seen)))
        }

        func detach() {
            try? send(.control(Control(target: target, kind: .detach, seen: 0)))
            live = false
        }
    }

    func loadBundle(targeting: [String: String]) throws -> String { "fake-hash" }

    func mount(surface: Int32, environment: Environment, input: PerigeeData?, headless: Bool) throws -> MountId {
        MountId(surface: surface, generation: 1)
    }

    func prepareDesign(mount: MountId, design: String?, overrides: [String: String]) throws {
        if let err = prepareError { throw err }
        preparedDesigns.append((design, overrides))
    }

    func updateInput(mount: MountId, value: PerigeeData?) throws {}

    func attach(mount: MountId, listener: @escaping MessageListener) throws -> Attachment {
        attachAttempts += 1
        if attachErrorOnAttempt == attachAttempts {
            throw PerigeeError(code: .incompatible, reason: "simulated takeover failure")
        }
        let target = Target(surface: mount.surface, mountGeneration: mount.generation, attachment: nextAttachment)
        nextAttachment += 1
        listeners.append((target, listener))
        sent.append(.control(Control(target: target, kind: .attach, seen: 0)))
        return FakeAttachment(target: target, engine: self)
    }

    func dispose(mount: MountId) {}

    func revokeGrant(_ grant: String) {
        revokedGrants.append(grant)
    }

    func memoryPressure(_ level: MemoryPressure) {
        memoryPressures.append(level)
    }

    func addListener(_ listener: @escaping MountListener) -> ListenerToken {
        nextListenerId += 1
        mountListeners[nextListenerId] = listener
        return ListenerToken(id: nextListenerId)
    }

    func removeListener(_ token: ListenerToken) {
        mountListeners.removeValue(forKey: token.id)
    }

    func close() {}

    func deliver(_ bytes: Data, attachmentIndex: Int? = nil) {
        let idx = attachmentIndex ?? (listeners.count - 1)
        listeners[idx].1(bytes)
    }
}

// MARK: - Session Vector Replay Tests

final class SessionReplayTests: XCTestCase {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeUIKitTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
    }

    private func dataFromHex(_ hex: String) -> Data {
        var bytes: [UInt8] = []
        bytes.reserveCapacity(hex.count / 2)
        var idx = hex.startIndex
        while idx < hex.endIndex {
            let next = hex.index(idx, offsetBy: 2)
            bytes.append(UInt8(hex[idx..<next], radix: 16)!)
            idx = next
        }
        return Data(bytes)
    }

    private func hexString(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    private func sessionEnvironment(width: Int32 = 400, height: Int32 = 800, theme: Int32 = 0) -> Environment {
        let buttonControls: [String: ControlMetrics] = [
            "button.filled": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 58, minHeight: 40),
            "button.outlined": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 58, minHeight: 40),
            "button.plain": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 58, minHeight: 40),
            "button.tonal": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 58, minHeight: 40),
        ]
        return Environment(
            width: width,
            height: height,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: 1.0,
            fontScale: 1.0,
            locale: "en",
            rtl: false,
            contrast: .standard,
            reducedMotion: false,
            reducedTransparency: false,
            differentiateWithoutColor: false,
            fontRevision: 0,
            themeRevision: theme,
            metrics: Metrics(generation: 1, controls: buttonControls)
        )
    }

    func testAllSessionsJsonVectorsReplayThroughRealPerigeeUIKitSurfaceRenderer() throws {
        let url = Self.repoRoot.appendingPathComponent("tests/vectors/sessions.json")
        let data = try Data(contentsOf: url)
        let sessions = try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        XCTAssertGreaterThanOrEqual(sessions.count, 1)

        for session in sessions {
            try replaySession(session)
        }
    }

    private func replaySession(_ session: [String: Any]) throws {
        let sessionName = try XCTUnwrap(session["name"] as? String)
        let steps = try XCTUnwrap(session["steps"] as? [[String: Any]])

        let pad = PadUIKitBinding()
        let registry = try UIKitPlatformRegistry(plugins: [
            BuiltinsUIKitPlugin(),
            SinglePlugin { $0.component(pad) },
        ])
        let componentOrder: [ComponentChoice] = [
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
            ComponentChoice(name: "@perigee/scroll", control: "@perigee/uikit-scroll"),
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@test/pad", control: pad.id),
        ]
        let controlIdToKind: [String: Int] = Dictionary(
            uniqueKeysWithValues: componentOrder.enumerated().map { ($1.control!, $0 + 1) }
        )

        let engine = FakeEngine(components: componentOrder)
        let replay = try SurfaceReplay(engine: engine, registry: registry)

        for (stepIndex, step) in steps.enumerated() {
            guard let (kind, value) = step.first else { continue }
            let whereStr = "\(sessionName), step \(stepIndex): \(kind)"

            switch kind {
            case "attach":
                if replay.revision > 0 {
                    replay.detach()
                    engine.sent.removeAll()
                    replay.attach(environment: sessionEnvironment(width: 800, height: 400), palette: .defaultLight)
                } else {
                    replay.attach(environment: sessionEnvironment(), palette: .defaultLight)
                }
            case "engine":
                let hex = try XCTUnwrap(value as? String, whereStr)
                engine.deliver(dataFromHex(hex))
                replay.drain()
                continue
            case "environment":
                replay.offer(environment: sessionEnvironment(theme: 1), palette: .defaultDark)
            case "press":
                replay.emit(nodeId: 3, payload: ButtonCodec.onPress())
            case "tap":
                let payload = try EventPayload(event: 1, fields: [1: .number(5.0), 2: .number(5.0)])
                replay.emit(nodeId: 4, payload: payload)
            case "healthy":
                replay.confirmHealthy()
            case "nodes":
                let expectedNodes = try XCTUnwrap(value as? [[String: Any]], whereStr)
                let actualNodes = replay.nodes().map { node -> [String: Any] in
                    let textStr: String?
                    if let t = node.props as? TextProps {
                        textStr = t.text.plain
                    } else if let b = node.props as? ButtonProps {
                        textStr = b.label
                    } else {
                        textStr = nil
                    }
                    let propsDict: [String: Any] = textStr.map { ["1": ["str": $0]] } ?? [:]
                    return [
                        "id": Int(node.id),
                        "kind": controlIdToKind[node.controlId] ?? 0,
                        "parent": node.parent.map { Int($0) } as Any? ?? NSNull(),
                        "props": propsDict,
                        "binding_gen": Int(node.binding.generation),
                        "events": Int(node.binding.events),
                        "rect": [Int(node.rect.x), Int(node.rect.y), Int(node.rect.width), Int(node.rect.height)],
                        "content": node.content.map { [Int($0.width), Int($0.height)] } as Any? ?? NSNull(),
                        "measure_rev": node.measureRev.map { Int($0) } as Any? ?? NSNull(),
                    ]
                }
                XCTAssertTrue(jsonArrayEqual(expectedNodes, actualNodes), whereStr)
                // Also verify every retained UIView has exact Taffy frame at density 1.0!
                for node in replay.nodes() {
                    let view = try XCTUnwrap(node.view, "Missing retained UIView for node \(node.id) at \(whereStr)")
                    let expectedFrame = CGRect(
                        x: CGFloat(node.rect.left),
                        y: CGFloat(node.rect.top),
                        width: CGFloat(node.rect.width),
                        height: CGFloat(node.rect.height)
                    )
                    XCTAssertEqual(view.frame, expectedFrame, "Frame mismatch on node \(node.id) at \(whereStr)")
                }
                continue
            case "ack", "resync":
                break
            case "lost", "tell":
                continue
            default:
                XCTFail("Unknown step kind \(kind) at \(whereStr)")
            }

            let expectedHexes: [String]
            if let arr = value as? [String] {
                expectedHexes = arr
            } else if let single = value as? String {
                expectedHexes = [single]
            } else {
                XCTFail("Unexpected step payload at \(whereStr)")
                continue
            }

            let actualHexes = try engine.sent.map { hexString(try PerigeeProtocol.encode($0)) }
            XCTAssertEqual(actualHexes, expectedHexes, whereStr)
            engine.sent.removeAll()
        }

        XCTAssertTrue(engine.sent.isEmpty, "Unconsumed outgoing messages in \(sessionName)")
        XCTAssertTrue(replay.problems.isEmpty, "Unexpected surface problems in \(sessionName): \(replay.problems)")
    }

    private func jsonArrayEqual(_ a: [[String: Any]], _ b: [[String: Any]]) -> Bool {
        guard a.count == b.count else { return false }
        return zip(a, b).allSatisfy(jsonEqual)
    }

    private func jsonEqual(_ a: Any, _ b: Any) -> Bool {
        if a is NSNull && b is NSNull { return true }
        if let sa = a as? String, let sb = b as? String { return sa == sb }
        if let na = a as? NSNumber, let nb = b as? NSNumber {
            let aIsBool = CFGetTypeID(na) == CFBooleanGetTypeID()
            let bIsBool = CFGetTypeID(nb) == CFBooleanGetTypeID()
            if aIsBool != bIsBool { return false }
            return na.doubleValue == nb.doubleValue
        }
        if let aa = a as? [Any], let ab = b as? [Any] {
            guard aa.count == ab.count else { return false }
            return zip(aa, ab).allSatisfy(jsonEqual)
        }
        if let da = a as? [String: Any], let db = b as? [String: Any] {
            guard da.count == db.count else { return false }
            for (k, va) in da {
                guard let vb = db[k], jsonEqual(va, vb) else { return false }
            }
            return true
        }
        return false
    }
}
#endif
