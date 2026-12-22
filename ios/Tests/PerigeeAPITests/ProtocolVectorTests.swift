import Foundation
import XCTest
@testable import PerigeeAPI

final class ProtocolVectorTests: XCTestCase {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PerigeeAPITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // perigee
    }

    private func loadVectors(_ name: String) throws -> [[String: Any]] {
        let url = Self.repoRoot.appendingPathComponent("tests/vectors/\(name)")
        let data = try Data(contentsOf: url)
        let json = try JSONSerialization.jsonObject(with: data, options: [])
        return try XCTUnwrap(json as? [[String: Any]])
    }

    private func dataFromHex(_ hex: String) -> Data {
        var bytes: [UInt8] = []
        bytes.reserveCapacity(hex.count / 2)
        var idx = hex.startIndex
        while idx < hex.endIndex {
            let next = hex.index(idx, offsetBy: 2)
            let byte = UInt8(hex[idx..<next], radix: 16)!
            bytes.append(byte)
            idx = next
        }
        return Data(bytes)
    }

    private func hexString(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    private let referenceEnvironment = Environment(
        width: 1080,
        height: 2400,
        insets: Edges(start: 1, top: 63, end: 2, bottom: 126),
        density: 2.625,
        fontScale: 1.3,
        locale: "te-IN",
        rtl: true,
        contrast: .high,
        reducedMotion: true,
        reducedTransparency: false,
        differentiateWithoutColor: true,
        fontRevision: 2,
        themeRevision: 3,
        metrics: Metrics(
            generation: 4,
            controls: [
                "button.filled": ControlMetrics(
                    inset: Edges(start: 24, top: 8, end: 24, bottom: 8),
                    minWidth: 58,
                    minHeight: 40
                ),
            ]
        ),
        appState: .background,
        is24Hour: true
    )

    func testToRendererVectorsDecodeToExactValues() throws {
        let all = try loadVectors("messages.json")
        let vectors = all.filter { ($0["type"] as? String) == "to_renderer" && $0["value"] != nil }
        XCTAssertEqual(vectors.count, 4)
        for vector in vectors {
            let name = try XCTUnwrap(vector["name"] as? String)
            let hex = try XCTUnwrap(vector["bytes"] as? String)
            let expected = try XCTUnwrap(vector["value"] as? [String: Any])
            let decoded = try PerigeeProtocol.decode(dataFromHex(hex))
            let actual = describe(toRenderer: decoded)
            XCTAssertTrue(
                jsonEqual(expected, actual),
                "Mismatch for to_renderer vector '\(name)'"
            )
        }
    }

    func testBadVectorsRefusedWithExactMalformedReason() throws {
        let all = try loadVectors("messages.json")
        let bad = all.filter { $0["error"] != nil }
        XCTAssertGreaterThanOrEqual(bad.count, 10)
        for vector in bad {
            let name = try XCTUnwrap(vector["name"] as? String)
            let type = try XCTUnwrap(vector["type"] as? String)
            let hex = try XCTUnwrap(vector["bytes"] as? String)
            let expectedError = try XCTUnwrap(vector["error"] as? String)
            let raw = dataFromHex(hex)
            do {
                switch type {
                case "to_renderer":
                    _ = try PerigeeProtocol.decode(raw)
                case "to_engine":
                    _ = try PerigeeProtocol.decodeToEngine(raw)
                case "value":
                    _ = try PerigeeProtocol.decodeData(raw)
                default:
                    XCTFail("Unexpected vector type \(type)")
                }
                XCTFail("Expected error '\(expectedError)' for vector '\(name)'")
            } catch let error as ProtocolError {
                XCTAssertEqual(error.reason.rawValue, expectedError, "Vector '\(name)'")
            }
        }
    }

    func testToEngineAndEnvironmentVectorsEncodeByteForByteAndRoundTrip() throws {
        let all = try loadVectors("messages.json")
        let target = Target(surface: 7, mountGeneration: 3, attachment: 0x0102_0304_0506_0708)

        let firstRenderer = try XCTUnwrap(all.first { ($0["type"] as? String) == "to_renderer" && $0["value"] != nil })
        let decodedBatch = try PerigeeProtocol.decode(dataFromHex(firstRenderer["bytes"] as! String))
        guard case let .batch(batch) = decodedBatch else {
            return XCTFail("Expected batch")
        }
        var everyProp: PropSet = [:]
        for op in batch.ops {
            if case let .set(_, props) = op {
                everyProp = props
                break
            }
        }
        let eventProps = everyProp.filter { _, v in
            if case .handle = v { return false }
            return true
        }

        let messages: [String: ToEngine] = [
            "an event with a payload": .event(Event(
                target: target, node: 2, bindingGeneration: 4, observed: 42, event: 1, sequence: 8, payload: eventProps
            )),
            "an ack": .ack(Ack(target: target, revision: 42)),
            "attach": .control(Control(target: target, kind: .attach, seen: 41)),
            "detach": .control(Control(target: target, kind: .detach, seen: 41)),
            "resync": .control(Control(target: target, kind: .resync, seen: 41)),
            "healthy": .control(Control(target: target, kind: .confirmHealthy, seen: 41)),
            "an environment": .surroundings(EnvUpdate(target: target, revision: 6, environment: referenceEnvironment)),
            "island_report": .islandReport(IslandReport(
                target: target, node: 2, environment: 6, measureRev: 5, sequence: 9, widthPx: 320, heightPx: 180
            )),
        ]

        let toEngineVectors = all.filter { ($0["type"] as? String) == "to_engine" && $0["value"] != nil }
        XCTAssertEqual(Set(messages.keys), Set(toEngineVectors.compactMap { $0["name"] as? String }))
        for vector in toEngineVectors {
            let name = vector["name"] as! String
            let expectedHex = vector["bytes"] as! String
            let message = try XCTUnwrap(messages[name])
            let encoded = try PerigeeProtocol.encode(message)
            XCTAssertEqual(hexString(encoded), expectedHex, "Encoding mismatch for '\(name)'")
            let roundTripped = try PerigeeProtocol.decodeToEngine(encoded)
            XCTAssertEqual(roundTripped, message, "Round-trip mismatch for '\(name)'")
        }

        let envVector = try XCTUnwrap(all.first { ($0["type"] as? String) == "env" && $0["value"] != nil })
        let encodedEnv = try PerigeeProtocol.encode(referenceEnvironment)
        XCTAssertEqual(hexString(encodedEnv), envVector["bytes"] as? String)
        XCTAssertEqual(try PerigeeProtocol.decodeEnvironment(encodedEnv), referenceEnvironment)
    }

    func testTextRequestAndMetricsVectorsMatch() throws {
        let all = try loadVectors("messages.json")
        let reqVectors = all.filter { ($0["type"] as? String) == "text_request" && $0["value"] != nil }
        XCTAssertEqual(reqVectors.count, 3)
        for vector in reqVectors {
            let name = vector["name"] as! String
            let hex = vector["bytes"] as! String
            let expected = vector["value"] as! [String: Any]
            let request = try PerigeeProtocol.decodeTextRequest(dataFromHex(hex))
            let actual = describe(textRequest: request)
            XCTAssertTrue(jsonEqual(expected, actual), "Mismatch for text_request '\(name)'")
        }

        let metricsVector = try XCTUnwrap(all.first { ($0["type"] as? String) == "text_metrics" && $0["value"] != nil })
        let metrics = TextMetrics(
            width: 310,
            height: 88,
            baselines: [30.25, 74.25],
            lineEnds: [3, 6],
            lines: 2,
            overflow: true
        )
        let encoded = try PerigeeProtocol.encode(metrics)
        XCTAssertEqual(hexString(encoded), metricsVector["bytes"] as? String)
        XCTAssertEqual(try PerigeeProtocol.decodeTextMetrics(encoded), metrics)
    }

    func testTextBatchDecodeAndEncodeRoundTrip() throws {
        let all = try loadVectors("messages.json")
        let reqVectors = all.filter { ($0["type"] as? String) == "text_request" && $0["value"] != nil }
        XCTAssertEqual(reqVectors.count, 3)

        // Assemble exact wire format: u16 version + u32 count + encoded item bodies.
        var batchBytes = Data()
        var version = PerigeeProtocol.version.littleEndian
        withUnsafeBytes(of: &version) { batchBytes.append(contentsOf: $0) }
        var count = UInt32(reqVectors.count).littleEndian
        withUnsafeBytes(of: &count) { batchBytes.append(contentsOf: $0) }

        var expectedRequests: [TextRequest] = []
        for vector in reqVectors {
            let raw = dataFromHex(vector["bytes"] as! String)
            expectedRequests.append(try PerigeeProtocol.decodeTextRequest(raw))
            batchBytes.append(raw.dropFirst(2)) // strip single-message u16 version prefix
        }

        let decodedRequests = try PerigeeProtocol.decodeTextRequests(batchBytes)
        XCTAssertEqual(decodedRequests, expectedRequests)

        // Empty batch round-trip.
        var emptyBytes = Data()
        var emptyVer = PerigeeProtocol.version.littleEndian
        var emptyCount = UInt32(0).littleEndian
        withUnsafeBytes(of: &emptyVer) { emptyBytes.append(contentsOf: $0) }
        withUnsafeBytes(of: &emptyCount) { emptyBytes.append(contentsOf: $0) }
        XCTAssertEqual(try PerigeeProtocol.decodeTextRequests(emptyBytes), [])
        let encodedEmptyMetrics = try PerigeeProtocol.encodeTextMetricsBatch([])
        XCTAssertEqual(encodedEmptyMetrics, emptyBytes)
        XCTAssertEqual(try PerigeeProtocol.decodeTextMetricsBatch(encodedEmptyMetrics), [])

        // Non-empty TextMetrics batch matches single-item vector bodies byte-for-byte.
        let metricsVector = try XCTUnwrap(all.first { ($0["type"] as? String) == "text_metrics" && $0["value"] != nil })
        let singleRaw = dataFromHex(metricsVector["bytes"] as! String)
        let singleBody = singleRaw.dropFirst(2)
        let m1 = TextMetrics(width: 310, height: 88, baselines: [30.25, 74.25], lineEnds: [3, 6], lines: 2, overflow: true)
        let m2 = TextMetrics(width: 120, height: 24, baselines: [18.0], lineEnds: [5], lines: 1, overflow: false)

        let encodedBatch = try PerigeeProtocol.encodeTextMetricsBatch([m1, m2])
        // Verify prefix (version + count=2) and exact m1 body match.
        XCTAssertEqual(encodedBatch.prefix(2), singleRaw.prefix(2))
        XCTAssertEqual(Array(encodedBatch[2..<6]), [2, 0, 0, 0])
        XCTAssertEqual(encodedBatch[6..<(6 + singleBody.count)], singleBody)
        XCTAssertEqual(try PerigeeProtocol.decodeTextMetricsBatch(encodedBatch), [m1, m2])

        // Rejects oversized count > 4096.
        var hugeBatch = Data()
        var hugeVer = PerigeeProtocol.version.littleEndian
        var hugeCount = UInt32(4097).littleEndian
        withUnsafeBytes(of: &hugeVer) { hugeBatch.append(contentsOf: $0) }
        withUnsafeBytes(of: &hugeCount) { hugeBatch.append(contentsOf: $0) }
        XCTAssertThrowsError(try PerigeeProtocol.decodeTextRequests(hugeBatch)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
    }

    func testHostDataVectorAndUTF8Sorting() throws {
        let all = try loadVectors("messages.json")
        let valueVector = try XCTUnwrap(all.first { ($0["type"] as? String) == "value" && $0["value"] != nil })
        let dataValue: PerigeeData = .object([
            "flag": .bool(true),
            "list": .array([.number(1.5), .null]),
            "name": .string("Ada"),
            "nested": .object(["x": .number(-1.0)]),
        ])
        let encoded = try PerigeeProtocol.encodeData(dataValue)
        XCTAssertEqual(hexString(encoded), valueVector["bytes"] as? String)
        XCTAssertEqual(try PerigeeProtocol.decodeData(encoded), dataValue)

        // Emoji (U+1F44B: f0 9f 91 8b) must sort after U+FB01 (ef ac 81) in UTF-8 byte order.
        let sortedHex = hexString(try PerigeeProtocol.encodeData(.object([
            "\u{1F44B}": .null,
            "\u{FB01}": .null,
        ])))
        let idxLigature = try XCTUnwrap(sortedHex.range(of: "efac81")?.lowerBound)
        let idxEmoji = try XCTUnwrap(sortedHex.range(of: "f09f918b")?.lowerBound)
        XCTAssertLessThan(idxLigature, idxEmoji)

        XCTAssertThrowsError(try PerigeeProtocol.encodeData(.number(.nan))) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .notFinite)
        }
    }

    func testWriterValidationMatchesReaderLimitsAndReasons() throws {
        // Depth parity: 32 nested containers holding a scalar (at depth 32) round-trips,
        // while a 33rd container (at depth 32) is rejected by encodeData and encodeAnyData with .tooLarge.
        var maxValidData: PerigeeData = .number(1.0)
        for _ in 0..<32 {
            maxValidData = .array([maxValidData])
        }
        let encodedMaxValid = try PerigeeProtocol.encodeData(maxValidData)
        XCTAssertEqual(try PerigeeProtocol.decodeData(encodedMaxValid), maxValidData)

        var tooDeepArray: PerigeeData = .array([])
        for _ in 0..<32 {
            tooDeepArray = .array([tooDeepArray])
        }
        XCTAssertThrowsError(try PerigeeProtocol.encodeData(tooDeepArray)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }

        var tooDeepObject: PerigeeData = .object([:])
        for _ in 0..<32 {
            tooDeepObject = .object(["k": tooDeepObject])
        }
        XCTAssertThrowsError(try PerigeeProtocol.encodeData(tooDeepObject)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }

        var tooDeepAny: Any = [Any?]()
        for _ in 0..<32 {
            tooDeepAny = [tooDeepAny] as [Any?]
        }
        XCTAssertThrowsError(try PerigeeProtocol.encodeAnyData(tooDeepAny)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }

        // Data entry count (10_000) and total byte (2 MiB) budgets match decoder limits.
        let atEntryLimit: PerigeeData = .array(Array(repeating: .null, count: 9_999))
        XCTAssertEqual(try PerigeeProtocol.decodeData(try PerigeeProtocol.encodeData(atEntryLimit)), atEntryLimit)
        let overEntryLimit: PerigeeData = .array(Array(repeating: .null, count: 10_000))
        XCTAssertThrowsError(try PerigeeProtocol.encodeData(overEntryLimit)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
        let overEntryAny: [Any?] = Array(repeating: nil, count: 10_000)
        XCTAssertThrowsError(try PerigeeProtocol.encodeAnyData(overEntryAny)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }

        let chunk64k = String(repeating: "a", count: 64 * 1024)
        let atByteLimit: PerigeeData = .array(Array(repeating: .string(chunk64k), count: 32))
        XCTAssertEqual(try PerigeeProtocol.decodeData(try PerigeeProtocol.encodeData(atByteLimit)), atByteLimit)
        let overByteLimit: PerigeeData = .array(Array(repeating: .string(chunk64k), count: 32) + [.string("x")])
        XCTAssertThrowsError(try PerigeeProtocol.encodeData(overByteLimit)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
        XCTAssertThrowsError(try PerigeeProtocol.encodeData(.string(String(repeating: "a", count: 64 * 1024 + 1)))) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }

        // Collection limits in writers match decoders and Rust wire limits.
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        let tooManySpans = Array(repeating: SpanValue(text: "a"), count: 257)
        XCTAssertThrowsError(
            try PerigeeProtocol.encode(.event(Event(
                target: target, node: 1, bindingGeneration: 1, observed: 1, event: 1, sequence: 1,
                payload: [1: .spans(tooManySpans)]
            )))
        ) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
        let tooManyScopes = Array(repeating: ScopeMap(), count: 17)
        XCTAssertThrowsError(
            try PerigeeProtocol.encode(.event(Event(
                target: target, node: 1, bindingGeneration: 1, observed: 1, event: 1, sequence: 1,
                payload: [1: .scopes(tooManyScopes)]
            )))
        ) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
        var tooManyProps: PropSet = [:]
        for i: UInt16 in 1...1025 {
            tooManyProps[i] = .bool(true)
        }
        XCTAssertThrowsError(
            try PerigeeProtocol.encode(.event(Event(
                target: target, node: 1, bindingGeneration: 1, observed: 1, event: 1, sequence: 1,
                payload: tooManyProps
            )))
        ) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
        var tooManyControls: [String: ControlMetrics] = [:]
        for i in 1...1025 {
            tooManyControls["c\(i)"] = ControlMetrics(
                inset: Edges(start: 0, top: 0, end: 0, bottom: 0),
                minWidth: 1,
                minHeight: 1
            )
        }
        let badEnv = Environment(
            width: 100, height: 100, insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: 1, fontScale: 1, locale: "en-US", rtl: false, contrast: .standard,
            reducedMotion: false, reducedTransparency: false, differentiateWithoutColor: false,
            fontRevision: 1, themeRevision: 1, metrics: Metrics(generation: 1, controls: tooManyControls)
        )
        XCTAssertThrowsError(try PerigeeProtocol.encode(badEnv)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
        XCTAssertThrowsError(
            try PerigeeProtocol.encode(TextMetrics(
                width: 0, height: 0, baselines: Array(repeating: 0, count: 65_537),
                lineEnds: [], lines: 0, overflow: false
            ))
        ) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
        XCTAssertThrowsError(
            try PerigeeProtocol.encode(TextMetrics(
                width: 0, height: 0, baselines: [],
                lineEnds: Array(repeating: 0, count: 65_537), lines: 0, overflow: false
            ))
        ) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }

        // Forged op/node counts over MAX_MESSAGE (8 MiB) fail with .tooLarge (matching Rust).
        let header = Data([UInt8(PerigeeProtocol.version), 0])
        var forgedBatch = header
        forgedBatch.append(1) // batch tag
        forgedBatch.append(Data(repeating: 0, count: 16 + 24)) // target + base/rev/env
        forgedBatch.append(contentsOf: [0x01, 0x00, 0x80, 0x00]) // 8 MiB + 1
        XCTAssertThrowsError(try PerigeeProtocol.decode(forgedBatch)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
        var forgedSnapshot = header
        forgedSnapshot.append(2) // snapshot tag
        forgedSnapshot.append(Data(repeating: 0, count: 16 + 16)) // target + rev/env
        forgedSnapshot.append(contentsOf: [0x01, 0x00, 0x80, 0x00]) // 8 MiB + 1
        XCTAssertThrowsError(try PerigeeProtocol.decode(forgedSnapshot)) { err in
            XCTAssertEqual((err as? ProtocolError)?.reason, .tooLarge)
        }
    }

    func testHandleKindHashParityAndHandleRejectionAtWireBoundaries() throws {
        let kindHash = handleKindHash("@test/media", "player")
        XCTAssertEqual(kindHash, 5_609_796_509_140_257_751)
        XCTAssertNotEqual(kindHash, handleKindHash("@test/media", "audio"))
        XCTAssertNotEqual(kindHash, handleKindHash("@other/media", "player"))

        let lease = HandleLease(
            leaseId: 7,
            attachment: 0x0102_0304_0506_0708,
            kindHash: kindHash,
            generation: 3
        )
        let prop = PropValue.handle(lease)
        XCTAssertEqual(try prop.handleValue(), lease)
        XCTAssertThrowsError(try PropValue.string("nope").handleValue())

        // EventPayload rejects handles.
        XCTAssertThrowsError(try EventPayload(event: 1, fields: [1: prop]))

        // Encoding ToEngine.event with a handle fails with .handleNotAllowed.
        let target = Target(surface: 7, mountGeneration: 3, attachment: 0x0102_0304_0506_0708)
        XCTAssertThrowsError(
            try PerigeeProtocol.encode(.event(Event(
                target: target, node: 2, bindingGeneration: 4, observed: 42, event: 1, sequence: 9, payload: [1: prop]
            )))
        ) { error in
            XCTAssertEqual((error as? ProtocolError)?.reason, .handleNotAllowed)
        }

        // Encoding plain host data with a handle fails with .handleNotAllowed.
        let badValues: [Any] = [lease, prop, [lease], ["h": prop]]
        for bad in badValues {
            XCTAssertThrowsError(try PerigeeProtocol.encodeAnyData(bad)) { error in
                XCTAssertEqual((error as? ProtocolError)?.reason, .handleNotAllowed)
            }
        }

        // Decoding tag 6 in host data fails with .handleNotAllowed.
        let rawTag6 = Data([UInt8(PerigeeProtocol.version), 0, 6])
        XCTAssertThrowsError(try PerigeeProtocol.decodeData(rawTag6)) { error in
            XCTAssertEqual((error as? ProtocolError)?.reason, .handleNotAllowed)
        }
    }

    func testSharedVectorsMatchSharedProps() throws {
        let fields = try loadVectors("shared.json")
        let samples: [String: PropValue] = [
            "one of its choices": .choice(1),
            "boolean": .bool(true),
            "length": .length(.fixed(1.0)),
            "number": .number(0.5),
            "string": .string("x"),
        ]
        var known: Set<UInt16> = []
        for field in fields {
            let id = UInt16(try XCTUnwrap(field["id"] as? Int))
            let kind = try XCTUnwrap(field["kind"] as? String)
            let group = try XCTUnwrap(field["group"] as? String)
            let name = try XCTUnwrap(field["name"] as? String)
            known.insert(id)

            let value: PropValue
            if let sample = samples[kind] {
                value = sample
            } else if group == "theme" {
                value = .scopes([[:]])
            } else {
                value = .color(.role(.accent, .ink))
            }

            let changed = try SharedProps().setting(id, to: value)
            let drawn = (group != "container" && group != "item")
            XCTAssertEqual(changed != SharedProps(), drawn, "Shared field '\(name)'")
            XCTAssertEqual(try changed.resetting(id), SharedProps(), "Reset shared field '\(name)'")
        }

        for rawId in UInt32(SharedProps.first)...UInt32(UInt16.max) {
            let id = UInt16(rawId)
            if known.contains(id) { continue }
            XCTAssertThrowsError(try SharedProps().resetting(id)) { err in
                XCTAssertEqual(err as? SchemaError, .unknownProp(component: "every component", id: id))
            }
        }
    }

    // MARK: - Vector Description Helpers

    private func describe(target: Target) -> [String: Any] {
        [
            "surface": Int(target.surface),
            "mount_gen": Int(target.mountGeneration),
            "attachment": String(target.attachment),
        ]
    }

    private func describe(role: ColorRole) -> String {
        switch role {
        case .surface: return "surface"
        case .accent: return "accent"
        case .critical: return "critical"
        case .secondary: return "secondary"
        case .tertiary: return "tertiary"
        case .surfaceLowest: return "surface_lowest"
        case .surfaceLow: return "surface_low"
        case .surfaceContainer: return "surface_container"
        case .surfaceHigh: return "surface_high"
        case .surfaceHighest: return "surface_highest"
        case .outline: return "outline"
        case .accentContainer: return "accent_container"
        case .secondaryContainer: return "secondary_container"
        case .tertiaryContainer: return "tertiary_container"
        case .surfaceVariant: return "surface_variant"
        case .outlineVariant: return "outline_variant"
        }
    }

    private func describe(color: ColorValue) -> [String: Any] {
        switch color {
        case let .role(role, part):
            let roleName = describe(role: role)
            let partName: String = (part == .fill) ? "fill" : "ink"
            return ["role": roleName, "part": partName]
        case let .literal(light, dark, lightContrast, darkContrast):
            return [
                "light": String(format: "%08x", light),
                "dark": String(format: "%08x", dark),
                "light_contrast": String(format: "%08x", lightContrast),
                "dark_contrast": String(format: "%08x", darkContrast),
            ]
        }
    }

    private func describe(propValue: PropValue) -> [String: Any] {
        switch propValue {
        case let .bool(v): return ["bool": v]
        case let .whole(v): return ["int": Int(v)]
        case let .number(v): return ["number": v]
        case let .string(v): return ["str": v]
        case let .choice(v): return ["choice": Int(v)]
        case let .color(v): return ["color": describe(color: v)]
        case let .length(v):
            switch v {
            case .auto: return ["length": "auto"]
            case let .fixed(x): return ["length": ["fixed": x]]
            case let .percent(x): return ["length": ["percent": x]]
            case let .named(s):
                let name: String = switch s {
                case .xs: "xs"
                case .sm: "sm"
                case .md: "md"
                case .lg: "lg"
                case .xl: "xl"
                }
                return ["length": ["space": name]]
            }
        case let .spans(spans):
            return ["spans": spans.map { span -> [String: Any] in
                [
                    "text": span.text,
                    "size": span.size as Any? ?? NSNull(),
                    "weight": span.weight.map { Int($0) } as Any? ?? NSNull(),
                    "italic": span.italic,
                    "color": span.color.map(describe(color:)) as Any? ?? NSNull(),
                ]
            }]
        case let .scopes(scopes):
            return ["scopes": scopes.map { scope -> [String: Any] in
                var dict: [String: Any] = [:]
                for (role, pair) in scope {
                    let key = describe(role: role)
                    dict[key] = ["fill": describe(color: pair.fill), "ink": describe(color: pair.ink)]
                }
                return dict
            }]
        case let .handle(lease):
            return ["handle": [
                "lease_id": String(lease.leaseId),
                "attachment": String(lease.attachment),
                "kind_hash": String(lease.kindHash),
                "generation": String(lease.generation),
            ]]
        }
    }

    private func describe(props: PropSet) -> [String: Any] {
        var out: [String: Any] = [:]
        for (id, val) in props {
            out[String(id)] = describe(propValue: val)
        }
        return out
    }

    private func describe(op: Op) -> [String: Any] {
        switch op {
        case let .create(id, kind):
            return ["create": Int(id), "kind": Int(kind)]
        case let .set(id, props):
            return ["set": Int(id), "props": describe(props: props)]
        case let .reset(id, prop):
            return ["reset": Int(id), "prop": Int(prop)]
        case let .insert(id, parent, index):
            return ["insert": Int(id), "parent": Int(parent), "index": Int(index)]
        case let .move(id, parent, index):
            return ["move": Int(id), "parent": Int(parent), "index": Int(index)]
        case let .remove(id):
            return ["remove": Int(id)]
        case let .bind(id, binding):
            return ["bind": Int(id), "binding_gen": Int(binding.generation), "events": Int(binding.events)]
        case let .place(id, rect, content, measureRev):
            return [
                "place": Int(id),
                "rect": [Int(rect.x), Int(rect.y), Int(rect.width), Int(rect.height)],
                "content": content.map { [Int($0.width), Int($0.height)] } as Any? ?? NSNull(),
                "measure_rev": measureRev.map { Int($0) } as Any? ?? NSNull(),
            ]
        case let .shiftChildren(parent, start, count, dx, dy):
            return [
                "shift_children": Int(parent),
                "start": Int(start),
                "count": Int(count),
                "dx": Int(dx),
                "dy": Int(dy),
            ]
        case let .setText(id, prop, text):
            return [
                "set_text": Int(id),
                "prop": Int(prop),
                "text": text,
            ]
        }
    }

    private func describe(toRenderer: ToRenderer) -> [String: Any] {
        switch toRenderer {
        case let .batch(b):
            return [
                "message": "batch",
                "target": describe(target: b.target),
                "base_rev": Int(b.base),
                "rev": Int(b.revision),
                "env_rev": Int(b.environment),
                "ops": b.ops.map(describe(op:)),
            ]
        case let .snapshot(s):
            return [
                "message": "snapshot",
                "target": describe(target: s.target),
                "rev": Int(s.revision),
                "env_rev": Int(s.environment),
                "nodes": s.nodes.map { n -> [String: Any] in
                    [
                        "id": Int(n.id),
                        "kind": Int(n.kind),
                        "parent": n.parent.map { Int($0) } as Any? ?? NSNull(),
                        "props": describe(props: n.props),
                        "binding_gen": Int(n.binding.generation),
                        "events": Int(n.binding.events),
                        "rect": [Int(n.rect.x), Int(n.rect.y), Int(n.rect.width), Int(n.rect.height)],
                        "content": n.content.map { [Int($0.width), Int($0.height)] } as Any? ?? NSNull(),
                        "measure_rev": n.measureRev.map { Int($0) } as Any? ?? NSNull(),
                    ]
                },
            ]
        }
    }

    private func describe(textRequest r: TextRequest) -> [String: Any] {
        let roleName: String = switch r.style.role {
        case .body: "body"
        case .title: "title"
        case .label: "label"
        case .display: "display"
        case .headline: "headline"
        }
        let dirName: String = switch r.style.direction {
        case .content: "content"
        case .ltr: "ltr"
        case .rtl: "rtl"
        }
        let widthVal: Any = switch r.width {
        case let .definite(px): Int(px)
        case .min: "min"
        case .max: "max"
        }
        return [
            "spans": r.spans.map { s -> [String: Any] in
                [
                    "text": s.text,
                    "size": s.size as Any? ?? NSNull(),
                    "weight": s.weight.map { Int($0) } as Any? ?? NSNull(),
                    "italic": s.italic,
                ]
            },
            "role": roleName,
            "control": r.style.control as Any? ?? NSNull(),
            "size": r.style.size as Any? ?? NSNull(),
            "weight": r.style.weight.map { Int($0) } as Any? ?? NSNull(),
            "tracking": r.style.tracking as Any? ?? NSNull(),
            "leading": r.style.leading as Any? ?? NSNull(),
            "direction": dirName,
            "ellipsis": r.ellipsis,
            "tabular_nums": r.style.tabularNums,
            "emphasized": r.style.emphasized,
            "max_lines": r.maxLines.map { Int($0) } as Any? ?? NSNull(),
            "density": r.density,
            "font_scale": r.fontScale,
            "font_rev": Int(r.fontRevision),
            "generation": Int(r.generation),
            "locale": r.locale,
            "rtl": r.rtl,
            "selection": String(r.selection),
            "width": widthVal,
        ]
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
