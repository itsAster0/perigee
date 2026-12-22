import Foundation

/// Reasons why a wire message is rejected.
public enum Malformed: String, Equatable, Hashable, Sendable {
    /// The other side speaks another protocol version.
    case `protocol` = "protocol"
    case truncated = "truncated"
    case trailingBytes = "trailing_bytes"
    case tooLarge = "too_large"
    case notUtf8 = "not_utf8"
    case notFinite = "not_finite"
    case unorderedKeys = "unordered_keys"
    case handleNotAllowed = "handle_not_allowed"
    case unknownTag = "unknown_tag"
}

/// Wire framing or validation failure.
public struct ProtocolError: Error, Equatable, CustomStringConvertible, Sendable {
    public let reason: Malformed
    public let message: String

    public init(_ reason: Malformed, _ message: String) {
        self.reason = reason
        self.message = message
    }

    public var description: String {
        "\(reason.rawValue): \(message)"
    }
}

/// Plain host data that can cross between native code and scripts (never contains handles).
public enum PerigeeData: Equatable, Hashable, Sendable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([PerigeeData])
    case object([String: PerigeeData])
}

/// Perigee Protocol v3 binary encoder and decoder, byte-for-byte compatible with Rust and Kotlin.
public enum PerigeeProtocol {
    public static let version: UInt16 = 5

    public static func decode(_ bytes: Data) throws -> ToRenderer {
        try read(bytes) { try $0.readToRenderer() }
    }

    public static func decodeToEngine(_ bytes: Data) throws -> ToEngine {
        try read(bytes) { try $0.readToEngine() }
    }

    public static func encode(_ message: ToEngine) throws -> Data {
        try write(initialCapacity: 64) { try $0.writeToEngine(message) }
    }

    public static func encode(_ environment: Environment) throws -> Data {
        try write(initialCapacity: 256) { try $0.writeEnvironment(environment) }
    }

    public static func decodeEnvironment(_ bytes: Data) throws -> Environment {
        try read(bytes) { try $0.readEnvironment() }
    }

    public static func decodeTextRequest(_ bytes: Data) throws -> TextRequest {
        try read(bytes) { try $0.readTextRequest() }
    }

    public static func decodeTextRequests(_ bytes: Data) throws -> [TextRequest] {
        try read(bytes) { try $0.list(smallest: 52, limit: maxTextBatch) { try $0.readTextRequest() } }
    }

    public static func encode(_ metrics: TextMetrics) throws -> Data {
        try write(initialCapacity: 48) { try $0.writeTextMetrics(metrics) }
    }

    public static func encodeTextMetricsBatch(_ metrics: [TextMetrics]) throws -> Data {
        if metrics.count > maxTextBatch {
            throw ProtocolError(.tooLarge, "text batch over its limit")
        }
        return try write(initialCapacity: metrics.count * 36 + 16) { writer in
            try writer.u32(UInt32(metrics.count))
            for item in metrics {
                try writer.writeTextMetrics(item)
            }
        }
    }

    public static func decodeTextMetrics(_ bytes: Data) throws -> TextMetrics {
        try read(bytes) { try $0.readTextMetrics() }
    }

    public static func decodeTextMetricsBatch(_ bytes: Data) throws -> [TextMetrics] {
        try read(bytes) { try $0.list(smallest: 21, limit: maxTextBatch) { try $0.readTextMetrics() } }
    }

    public static func encodeData(_ value: PerigeeData) throws -> Data {
        try write {
            var budget = DataBudget()
            try $0.writeData(value, depth: 0, budget: &budget)
        }
    }

    /// Encodes untyped Foundation/Swift data, rejecting handles with `.handleNotAllowed`.
    public static func encodeAnyData(_ value: Any?) throws -> Data {
        try write {
            var budget = DataBudget()
            try $0.writeAnyData(value, depth: 0, budget: &budget)
        }
    }

    public static func decodeData(_ bytes: Data) throws -> PerigeeData {
        try read(bytes) {
            var budget = DataBudget()
            return try $0.readData(depth: 0, budget: &budget)
        }
    }

    private static func read<T>(_ bytes: Data, body: (inout Reader) throws -> T) throws -> T {
        if bytes.count > maxMessage {
            throw ProtocolError(.tooLarge, "message over its limit")
        }
        return try bytes.withUnsafeBytes { raw in
            var reader = Reader(raw)
            let found = try reader.u16()
            if found != version {
                throw ProtocolError(.protocol, "version \(found), but this side speaks \(version)")
            }
            let message = try body(&reader)
            if reader.remaining > 0 {
                throw ProtocolError(.trailingBytes, "bytes after the end")
            }
            return message
        }
    }

    private static func write(initialCapacity: Int = 256, body: (inout Writer) throws -> Void) throws -> Data {
        var writer = Writer(initialCapacity: initialCapacity)
        try writer.u16(version)
        try body(&writer)
        return writer.finish()
    }
}

private let maxMessage = 8 * 1024 * 1024
private let maxTextBytes = 64 * 1024
private let maxTextBatch = 4096
private let maxSpans = 256
private let maxScopes = 16
private let maxMapEntries = 1024
private let maxDataDepth = 32
private let maxDataEntries = 10_000
private let maxDataBytes = 2 * 1024 * 1024

/// Exact UTF-8 code-point / byte ordering, matching Rust `Ord for str` and Kotlin `UTF8_BYTE_ORDER`.
private func utf8Less(_ a: String, _ b: String) -> Bool {
    a.utf8.lexicographicallyPrecedes(b.utf8)
}

private func utf8Compare(_ a: String, _ b: String) -> Int {
    var ia = a.utf8.startIndex
    var ib = b.utf8.startIndex
    let ea = a.utf8.endIndex
    let eb = b.utf8.endIndex
    while ia < ea && ib < eb {
        let ba = a.utf8[ia]
        let bb = b.utf8[ib]
        if ba != bb {
            return ba < bb ? -1 : 1
        }
        a.utf8.formIndex(after: &ia)
        b.utf8.formIndex(after: &ib)
    }
    if ia == ea && ib == eb { return 0 }
    return ia == ea ? -1 : 1
}

private struct DataBudget {
    var entries: Int = 0
    var bytes: Int = 0

    mutating func chargeEntry() throws {
        if entries >= maxDataEntries {
            throw ProtocolError(.tooLarge, "data has too many entries")
        }
        entries += 1
    }

    mutating func chargeBytes(_ length: Int) throws {
        if length > maxDataBytes - bytes {
            throw ProtocolError(.tooLarge, "data is too large")
        }
        bytes += length
    }

    var remainingEntries: Int { maxDataEntries - entries }
    var remainingBytes: Int { maxDataBytes - bytes }
}

private struct Reader {
    private let bytes: UnsafeRawBufferPointer
    private var offset: Int = 0

    init(_ raw: UnsafeRawBufferPointer) {
        self.bytes = raw
    }

    var remaining: Int { bytes.count - offset }

    @inline(__always)
    private func need(_ count: Int) throws {
        if bytes.count - offset < count {
            throw ProtocolError(.truncated, "message ends too early")
        }
    }

    @inline(__always)
    mutating func u8() throws -> UInt8 {
        try need(1)
        let v = bytes[offset]
        offset += 1
        return v
    }

    @inline(__always)
    mutating func u16() throws -> UInt16 {
        try need(2)
        let v = bytes.loadUnaligned(fromByteOffset: offset, as: UInt16.self).littleEndian
        offset += 2
        return v
    }

    @inline(__always)
    mutating func u32() throws -> UInt32 {
        try need(4)
        let v = bytes.loadUnaligned(fromByteOffset: offset, as: UInt32.self).littleEndian
        offset += 4
        return v
    }

    @inline(__always)
    mutating func i32() throws -> Int32 {
        Int32(bitPattern: try u32())
    }

    @inline(__always)
    mutating func u64() throws -> UInt64 {
        try need(8)
        let v = bytes.loadUnaligned(fromByteOffset: offset, as: UInt64.self).littleEndian
        offset += 8
        return v
    }

    mutating func f32() throws -> Float {
        let v = Float(bitPattern: try u32())
        if !v.isFinite {
            throw ProtocolError(.notFinite, "number is not finite")
        }
        return v
    }

    mutating func f64() throws -> Double {
        let v = Double(bitPattern: try u64())
        if !v.isFinite {
            throw ProtocolError(.notFinite, "number is not finite")
        }
        return v
    }

    mutating func count(smallest: Int, limit: Int) throws -> Int {
        let raw = try i32()
        if raw < 0 || Int(raw) > limit {
            throw ProtocolError(.tooLarge, "\(raw) entries")
        }
        let n = Int(raw)
        if n > remaining / smallest {
            throw ProtocolError(.truncated, "\(n) entries promised")
        }
        return n
    }

    mutating func bool() throws -> Bool {
        switch try u8() {
        case 0: return false
        case 1: return true
        default: throw ProtocolError(.unknownTag, "unknown boolean")
        }
    }

    mutating func optional<T>(_ read: (inout Reader) throws -> T) throws -> T? {
        try bool() ? try read(&self) : nil
    }

    mutating func string(limit: Int = maxTextBytes) throws -> String {
        let length = try count(smallest: 1, limit: limit)
        if length == 0 { return "" }
        guard let base = bytes.baseAddress else {
            throw ProtocolError(.truncated, "message ends too early")
        }
        let ptr = base.advanced(by: offset).assumingMemoryBound(to: UInt8.self)
        let buf = UnsafeBufferPointer(start: ptr, count: length)
        guard let text = String(bytes: buf, encoding: .utf8) else {
            throw ProtocolError(.notUtf8, "text is not UTF-8")
        }
        offset += length
        return text
    }

    mutating func list<T>(smallest: Int, limit: Int, _ read: (inout Reader) throws -> T) throws -> [T] {
        let n = try count(smallest: smallest, limit: limit)
        if n == 0 { return [] }
        var result: [T] = []
        result.reserveCapacity(n)
        for _ in 0..<n {
            result.append(try read(&self))
        }
        return result
    }

    mutating func map<K: Hashable, V>(
        compare: (K, K) -> Int,
        readKey: (inout Reader) throws -> K,
        readValue: (inout Reader) throws -> V
    ) throws -> [K: V] {
        let n = try count(smallest: 2, limit: maxMapEntries)
        if n == 0 { return [:] }
        var result: [K: V] = [:]
        result.reserveCapacity(n)
        var last: K?
        for _ in 0..<n {
            let key = try readKey(&self)
            if let prev = last, compare(prev, key) >= 0 {
                throw ProtocolError(.unorderedKeys, "keys out of order")
            }
            last = key
            result[key] = try readValue(&self)
        }
        return result
    }

    mutating func readTarget() throws -> Target {
        let surface = try i32()
        let mountGen = try i32()
        let attachment = try u64()
        return Target(surface: surface, mountGeneration: mountGen, attachment: attachment)
    }

    mutating func readHandleLease() throws -> HandleLease {
        let leaseId = try u64()
        let attachment = try u64()
        let kindHash = try u64()
        let generation = try u64()
        return HandleLease(leaseId: leaseId, attachment: attachment, kindHash: kindHash, generation: generation)
    }

    mutating func readRect() throws -> PxRect {
        let x = try i32()
        let y = try i32()
        let w = try i32()
        let h = try i32()
        return PxRect(x: x, y: y, width: w, height: h)
    }

    mutating func readSize() throws -> PxSize {
        let w = try i32()
        let h = try i32()
        return PxSize(width: w, height: h)
    }

    mutating func readBinding() throws -> Binding {
        let generation = try i32()
        let events = try u32()
        return Binding(generation: generation, events: events)
    }

    mutating func readColorRole() throws -> ColorRole {
        let raw = try u8()
        guard let role = ColorRole(rawValue: raw) else {
            throw ProtocolError(.unknownTag, "unknown color role")
        }
        return role
    }

    mutating func readColorPart() throws -> ColorPart {
        let raw = try u8()
        guard let part = ColorPart(rawValue: raw) else {
            throw ProtocolError(.unknownTag, "unknown color part")
        }
        return part
    }

    mutating func readColor() throws -> ColorValue {
        switch try u8() {
        case 1:
            return .role(try readColorRole(), try readColorPart())
        case 2:
            let light = try u32()
            let dark = try u32()
            let lightContrast = try u32()
            let darkContrast = try u32()
            return .literal(light: light, dark: dark, lightContrast: lightContrast, darkContrast: darkContrast)
        default:
            throw ProtocolError(.unknownTag, "unknown color")
        }
    }

    mutating func readSpan() throws -> SpanValue {
        let text = try string()
        let size = try optional { try $0.f64() }
        let weight = try optional { try $0.u16() }
        let italic = try bool()
        let color = try optional { try $0.readColor() }
        return SpanValue(text: text, size: size, weight: weight, italic: italic, color: color)
    }

    mutating func readLength() throws -> LengthValue {
        switch try u8() {
        case 0:
            return .auto
        case 1:
            return .fixed(try f64())
        case 2:
            return .percent(try f64())
        case 3:
            let raw = try u8()
            guard let space = SpaceValue(rawValue: raw) else {
                throw ProtocolError(.unknownTag, "unknown space")
            }
            return .named(space)
        default:
            throw ProtocolError(.unknownTag, "unknown length")
        }
    }

    mutating func readScope() throws -> ScopeMap {
        try map(
            compare: { $0.rawValue < $1.rawValue ? -1 : ($0.rawValue > $1.rawValue ? 1 : 0) },
            readKey: { try $0.readColorRole() },
            readValue: { Palette(fill: try $0.readColor(), ink: try $0.readColor()) }
        )
    }

    mutating func readPropValue() throws -> PropValue {
        switch try u8() {
        case 1: return .bool(try bool())
        case 2: return .whole(try i32())
        case 3: return .number(try f64())
        case 4: return .string(try string())
        case 5: return .choice(try u16())
        case 6: return .color(try readColor())
        case 7: return .length(try readLength())
        case 8: return .spans(try list(smallest: 8, limit: maxSpans) { try $0.readSpan() })
        case 9: return .scopes(try list(smallest: 4, limit: maxScopes) { try $0.readScope() })
        case 10: return .handle(try readHandleLease())
        default: throw ProtocolError(.unknownTag, "unknown value")
        }
    }

    mutating func readProps() throws -> PropSet {
        try map(
            compare: { $0 < $1 ? -1 : ($0 > $1 ? 1 : 0) },
            readKey: { try $0.u16() },
            readValue: { try $0.readPropValue() }
        )
    }

    mutating func readOp() throws -> Op {
        switch try u8() {
        case 1:
            let id = try u64()
            let kind = try u16()
            return .create(id: id, kind: kind)
        case 2:
            let id = try u64()
            let props = try readProps()
            return .set(id: id, props: props)
        case 3:
            let id = try u64()
            let prop = try u16()
            return .reset(id: id, prop: prop)
        case 4:
            let parent = try u64()
            let id = try u64()
            let index = try i32()
            return .insert(id: id, parent: parent, index: index)
        case 5:
            let parent = try u64()
            let id = try u64()
            let index = try i32()
            return .move(id: id, parent: parent, index: index)
        case 6:
            return .remove(id: try u64())
        case 7:
            let id = try u64()
            let binding = try readBinding()
            return .bind(id: id, binding: binding)
        case 8:
            let id = try u64()
            let rect = try readRect()
            let content = try optional { try $0.readSize() }
            let measureRev = try optional { try $0.u64() }
            return .place(id: id, rect: rect, content: content, measureRev: measureRev)
        case 9:
            let parent = try u64()
            let start = try u32()
            let count = try u32()
            let dx = try i32()
            let dy = try i32()
            return .shiftChildren(parent: parent, start: start, count: count, dx: dx, dy: dy)
        case 10:
            let id = try u64()
            let prop = try u16()
            let text = try string()
            return .setText(id: id, prop: prop, text: text)
        default:
            throw ProtocolError(.unknownTag, "unknown operation")
        }
    }

    mutating func readNodeRecord() throws -> NodeRecord {
        let id = try u64()
        let kind = try u16()
        let parent = try optional { try $0.u64() }
        let props = try readProps()
        let binding = try readBinding()
        let rect = try readRect()
        let content = try optional { try $0.readSize() }
        let measureRev = try optional { try $0.u64() }
        return NodeRecord(
            id: id, kind: kind, parent: parent, props: props,
            binding: binding, rect: rect, content: content, measureRev: measureRev
        )
    }

    mutating func readToRenderer() throws -> ToRenderer {
        switch try u8() {
        case 1:
            let target = try readTarget()
            let base = try u64()
            let revision = try u64()
            let env = try u64()
            let ops = try list(smallest: 9, limit: maxMessage) { try $0.readOp() }
            return .batch(Batch(target: target, base: base, revision: revision, environment: env, ops: ops))
        case 2:
            let target = try readTarget()
            let revision = try u64()
            let env = try u64()
            let nodes = try list(smallest: 41, limit: maxMessage) { try $0.readNodeRecord() }
            return .snapshot(Snapshot(target: target, revision: revision, environment: env, nodes: nodes))
        default:
            throw ProtocolError(.unknownTag, "unknown message")
        }
    }

    mutating func readEnvironment() throws -> Environment {
        let width = try i32()
        let height = try i32()
        let insets = Edges(start: try i32(), top: try i32(), end: try i32(), bottom: try i32())
        let density = try f32()
        let fontScale = try f32()
        let locale = try string()
        let rtl = try bool()
        let contrastRaw = try u8()
        guard let contrast = Contrast(rawValue: contrastRaw) else {
            throw ProtocolError(.unknownTag, "unknown contrast")
        }
        let reducedMotion = try bool()
        let reducedTransparency = try bool()
        let differentiateWithoutColor = try bool()
        let fontRevision = try i32()
        let themeRevision = try i32()
        let generation = try i32()
        let controls = try map(
            compare: utf8Compare,
            readKey: { try $0.string() },
            readValue: { r in
                let inset = Edges(start: try r.f32(), top: try r.f32(), end: try r.f32(), bottom: try r.f32())
                let minWidth = try r.f32()
                let minHeight = try r.f32()
                return ControlMetrics(inset: inset, minWidth: minWidth, minHeight: minHeight)
            }
        )
        let dark = try bool()
        let appVersionName = try string()
        let appVersionBuild = try string()
        guard let appState = AppState(rawValue: try u8()) else {
            throw ProtocolError(.unknownTag, "unknown app state")
        }
        let is24Hour = try bool()
        return Environment(
            width: width,
            height: height,
            insets: insets,
            density: density,
            fontScale: fontScale,
            locale: locale,
            rtl: rtl,
            contrast: contrast,
            reducedMotion: reducedMotion,
            reducedTransparency: reducedTransparency,
            differentiateWithoutColor: differentiateWithoutColor,
            fontRevision: fontRevision,
            themeRevision: themeRevision,
            metrics: Metrics(generation: generation, controls: controls),
            dark: dark,
            appVersionName: appVersionName,
            appVersionBuild: appVersionBuild,
            appState: appState,
            is24Hour: is24Hour
        )
    }

    mutating func readToEngine() throws -> ToEngine {
        switch try u8() {
        case 1:
            let target = try readTarget()
            let node = try u64()
            let bindingGen = try i32()
            let observed = try u64()
            let event = try u8()
            let sequence = try u64()
            let payload = try readProps()
            for (_, v) in payload {
                if case .handle = v {
                    throw ProtocolError(.handleNotAllowed, "handles cannot cross this wire boundary")
                }
            }
            return .event(Event(
                target: target,
                node: node,
                bindingGeneration: bindingGen,
                observed: observed,
                event: event,
                sequence: sequence,
                payload: payload
            ))
        case 2:
            let target = try readTarget()
            let rev = try u64()
            return .ack(Ack(target: target, revision: rev))
        case 3:
            let target = try readTarget()
            let kindRaw = try u8()
            guard let kind = ControlKind(rawValue: kindRaw) else {
                throw ProtocolError(.unknownTag, "unknown control")
            }
            let seen = try u64()
            return .control(Control(target: target, kind: kind, seen: seen))
        case 4:
            let target = try readTarget()
            let rev = try u64()
            let env = try readEnvironment()
            return .surroundings(EnvUpdate(target: target, revision: rev, environment: env))
        case 5:
            let target = try readTarget()
            let node = try u64()
            let envRev = try u64()
            let measureRev = try u64()
            let seq = try u64()
            let w = try i32()
            let h = try i32()
            return .islandReport(IslandReport(
                target: target,
                node: node,
                environment: envRev,
                measureRev: measureRev,
                sequence: seq,
                widthPx: w,
                heightPx: h
            ))
        default:
            throw ProtocolError(.unknownTag, "unknown message")
        }
    }

    private mutating func readDataString(budget: inout DataBudget) throws -> String {
        let limit = min(maxTextBytes, budget.remainingBytes)
        let start = offset
        let text = try string(limit: limit)
        try budget.chargeBytes(offset - start - 4)
        return text
    }

    mutating func readData(depth: Int, budget: inout DataBudget) throws -> PerigeeData {
        try budget.chargeEntry()
        switch try u8() {
        case 0:
            return .null
        case 1:
            return .bool(try bool())
        case 2:
            return .number(try f64())
        case 3:
            return .string(try readDataString(budget: &budget))
        case 4:
            if depth >= maxDataDepth {
                throw ProtocolError(.tooLarge, "data nested too deep")
            }
            let n = try count(smallest: 1, limit: budget.remainingEntries)
            var arr: [PerigeeData] = []
            arr.reserveCapacity(min(n, 64))
            for _ in 0..<n {
                arr.append(try readData(depth: depth + 1, budget: &budget))
            }
            return .array(arr)
        case 5:
            if depth >= maxDataDepth {
                throw ProtocolError(.tooLarge, "data nested too deep")
            }
            let n = try count(smallest: 5, limit: budget.remainingEntries)
            var dict: [String: PerigeeData] = [:]
            dict.reserveCapacity(min(n, 64))
            var last: String?
            for _ in 0..<n {
                let key = try readDataString(budget: &budget)
                if let prev = last, utf8Compare(prev, key) >= 0 {
                    throw ProtocolError(.unorderedKeys, "keys out of order")
                }
                last = key
                dict[key] = try readData(depth: depth + 1, budget: &budget)
            }
            return .object(dict)
        case 6:
            throw ProtocolError(.handleNotAllowed, "handles cannot cross this wire boundary")
        default:
            throw ProtocolError(.unknownTag, "unknown data")
        }
    }

    mutating func readTextRequest() throws -> TextRequest {
        let spans = try list(smallest: 7, limit: maxSpans) { r in
            MetricSpan(
                text: try r.string(),
                size: try r.optional { try $0.f64() },
                weight: try r.optional { try $0.u16() },
                italic: try r.bool()
            )
        }
        let roleRaw = try u8()
        guard let role = TextRole(rawValue: roleRaw) else {
            throw ProtocolError(.unknownTag, "unknown text role")
        }
        let control = try optional { try $0.string() }
        let size = try optional { try $0.f64() }
        let weight = try optional { try $0.u16() }
        let tracking = try optional { try $0.f64() }
        let leading = try optional { try $0.f64() }
        let dirRaw = try u8()
        guard let direction = TextDirection(rawValue: dirRaw) else {
            throw ProtocolError(.unknownTag, "unknown direction")
        }
        let ellipsis = try bool()
        let tabularNums = try bool()
        let emphasized = try bool()
        let maxLines = try optional { try $0.i32() }
        let density = try f64()
        let fontScale = try f64()
        let fontRevision = try i32()
        let generation = try i32()
        let locale = try string()
        let rtl = try bool()
        let selection = try u64()
        let width: TextWidth
        switch try u8() {
        case 0: width = .definite(try i32())
        case 1: width = .min
        case 2: width = .max
        default: throw ProtocolError(.unknownTag, "unknown width")
        }
        return TextRequest(
            spans: spans,
            style: TextStyle(
                role: role,
                control: control,
                size: size,
                weight: weight,
                tracking: tracking,
                leading: leading,
                direction: direction,
                tabularNums: tabularNums,
                emphasized: emphasized
            ),
            ellipsis: ellipsis,
            maxLines: maxLines,
            density: density,
            fontScale: fontScale,
            fontRevision: fontRevision,
            generation: generation,
            locale: locale,
            rtl: rtl,
            width: width,
            selection: selection
        )
    }

    mutating func readTextMetrics() throws -> TextMetrics {
        let width = try i32()
        let height = try i32()
        let baselines = try list(smallest: 4, limit: maxTextBytes) { try $0.f32() }
        let lineEnds = try list(smallest: 4, limit: maxTextBytes) { try $0.i32() }
        let lines = try i32()
        let overflow = try bool()
        return TextMetrics(
            width: width,
            height: height,
            baselines: baselines,
            lineEnds: lineEnds,
            lines: lines,
            overflow: overflow
        )
    }
}

private struct Writer {
    private var buffer: [UInt8] = []

    init(initialCapacity: Int = 256) {
        buffer.reserveCapacity(initialCapacity)
    }

    func finish() -> Data {
        Data(buffer)
    }

    @inline(__always)
    private func checkRoom(_ count: Int) throws {
        if count > maxMessage - buffer.count {
            throw ProtocolError(.tooLarge, "message over its limit")
        }
    }

    @inline(__always)
    mutating func u8(_ value: UInt8) throws {
        try checkRoom(1)
        buffer.append(value)
    }

    @inline(__always)
    mutating func u16(_ value: UInt16) throws {
        try checkRoom(2)
        var le = value.littleEndian
        withUnsafeBytes(of: &le) { buffer.append(contentsOf: $0) }
    }

    @inline(__always)
    mutating func u32(_ value: UInt32) throws {
        try checkRoom(4)
        var le = value.littleEndian
        withUnsafeBytes(of: &le) { buffer.append(contentsOf: $0) }
    }

    @inline(__always)
    mutating func i32(_ value: Int32) throws {
        try u32(UInt32(bitPattern: value))
    }

    @inline(__always)
    mutating func u64(_ value: UInt64) throws {
        try checkRoom(8)
        var le = value.littleEndian
        withUnsafeBytes(of: &le) { buffer.append(contentsOf: $0) }
    }

    @inline(__always)
    mutating func bool(_ value: Bool) throws {
        try u8(value ? 1 : 0)
    }

    @inline(__always)
    mutating func f32(_ value: Float) throws {
        guard value.isFinite else {
            throw ProtocolError(.notFinite, "number is not finite")
        }
        try u32(value.bitPattern)
    }

    @inline(__always)
    mutating func f64(_ value: Double) throws {
        guard value.isFinite else {
            throw ProtocolError(.notFinite, "number is not finite")
        }
        try u64(value.bitPattern)
    }

    mutating func string(_ text: String) throws {
        let utf8 = text.utf8
        let len = utf8.count
        if len > maxTextBytes {
            throw ProtocolError(.tooLarge, "text over its limit")
        }
        try checkRoom(4 + len)
        try i32(Int32(len))
        buffer.append(contentsOf: utf8)
    }

    mutating func writeDataString(_ text: String, budget: inout DataBudget) throws {
        let utf8 = text.utf8
        let len = utf8.count
        if len > maxTextBytes {
            throw ProtocolError(.tooLarge, "text over its limit")
        }
        try budget.chargeBytes(len)
        try checkRoom(4 + len)
        try i32(Int32(len))
        buffer.append(contentsOf: utf8)
    }

    mutating func optional<T>(_ value: T?, _ write: (inout Writer, T) throws -> Void) throws {
        if let value {
            try bool(true)
            try write(&self, value)
        } else {
            try bool(false)
        }
    }

    mutating func writeTarget(_ target: Target) throws {
        try i32(target.surface)
        try i32(target.mountGeneration)
        try u64(target.attachment)
    }

    mutating func writeHandleLease(_ lease: HandleLease) throws {
        try u64(lease.leaseId)
        try u64(lease.attachment)
        try u64(lease.kindHash)
        try u64(lease.generation)
    }

    mutating func writeColor(_ color: ColorValue) throws {
        switch color {
        case let .role(role, part):
            try u8(1)
            try u8(role.rawValue)
            try u8(part.rawValue)
        case let .literal(light, dark, lightContrast, darkContrast):
            try u8(2)
            try u32(light)
            try u32(dark)
            try u32(lightContrast)
            try u32(darkContrast)
        }
    }

    mutating func writeLength(_ length: LengthValue) throws {
        switch length {
        case .auto:
            try u8(0)
        case let .fixed(v):
            try u8(1)
            try f64(v)
        case let .percent(v):
            try u8(2)
            try f64(v)
        case let .named(space):
            try u8(3)
            try u8(space.rawValue)
        }
    }

    mutating func writeSpan(_ span: SpanValue) throws {
        try string(span.text)
        try optional(span.size) { try $0.f64($1) }
        try optional(span.weight) { try $0.u16($1) }
        try bool(span.italic)
        try optional(span.color) { try $0.writeColor($1) }
    }

    mutating func writePropValue(_ value: PropValue) throws {
        switch value {
        case let .bool(v):
            try u8(1)
            try bool(v)
        case let .whole(v):
            try u8(2)
            try i32(v)
        case let .number(v):
            try u8(3)
            try f64(v)
        case let .string(v):
            try u8(4)
            try string(v)
        case let .choice(v):
            try u8(5)
            try u16(v)
        case let .color(v):
            try u8(6)
            try writeColor(v)
        case let .length(v):
            try u8(7)
            try writeLength(v)
        case let .spans(spans):
            if spans.count > maxSpans {
                throw ProtocolError(.tooLarge, "too many spans")
            }
            try u8(8)
            try i32(Int32(spans.count))
            for span in spans {
                try writeSpan(span)
            }
        case let .scopes(scopes):
            if scopes.count > maxScopes {
                throw ProtocolError(.tooLarge, "too many scopes")
            }
            try u8(9)
            try i32(Int32(scopes.count))
            for scope in scopes {
                if scope.count > maxMapEntries {
                    throw ProtocolError(.tooLarge, "too many scope entries")
                }
                try i32(Int32(scope.count))
                for role in scope.keys.sorted() {
                    let pair = scope[role]!
                    try u8(role.rawValue)
                    try writeColor(pair.fill)
                    try writeColor(pair.ink)
                }
            }
        case let .handle(lease):
            try u8(10)
            try writeHandleLease(lease)
        }
    }

    mutating func writeProps(_ props: PropSet) throws {
        if props.count > maxMapEntries {
            throw ProtocolError(.tooLarge, "too many props")
        }
        try i32(Int32(props.count))
        for id in props.keys.sorted() {
            try u16(id)
            try writePropValue(props[id]!)
        }
    }

    mutating func writeToEngine(_ message: ToEngine) throws {
        switch message {
        case let .event(e):
            for (_, v) in e.payload {
                if case .handle = v {
                    throw ProtocolError(.handleNotAllowed, "handles cannot cross this wire boundary")
                }
            }
            try u8(1)
            try writeTarget(e.target)
            try u64(e.node)
            try i32(e.bindingGeneration)
            try u64(e.observed)
            try u8(e.event)
            try u64(e.sequence)
            try writeProps(e.payload)
        case let .ack(a):
            try u8(2)
            try writeTarget(a.target)
            try u64(a.revision)
        case let .control(c):
            try u8(3)
            try writeTarget(c.target)
            try u8(c.kind.rawValue)
            try u64(c.seen)
        case let .surroundings(s):
            try u8(4)
            try writeTarget(s.target)
            try u64(s.revision)
            try writeEnvironment(s.environment)
        case let .islandReport(r):
            try u8(5)
            try writeTarget(r.target)
            try u64(r.node)
            try u64(r.environment)
            try u64(r.measureRev)
            try u64(r.sequence)
            try i32(r.widthPx)
            try i32(r.heightPx)
        }
    }

    mutating func writeEnvironment(_ env: Environment) throws {
        try i32(env.width)
        try i32(env.height)
        try i32(env.insets.start)
        try i32(env.insets.top)
        try i32(env.insets.end)
        try i32(env.insets.bottom)
        try f32(env.density)
        try f32(env.fontScale)
        try string(env.locale)
        try bool(env.rtl)
        try u8(env.contrast.rawValue)
        try bool(env.reducedMotion)
        try bool(env.reducedTransparency)
        try bool(env.differentiateWithoutColor)
        try i32(env.fontRevision)
        try i32(env.themeRevision)
        try i32(env.metrics.generation)
        if env.metrics.controls.count > maxMapEntries {
            throw ProtocolError(.tooLarge, "too many controls")
        }
        try i32(Int32(env.metrics.controls.count))
        for name in env.metrics.controls.keys.sorted(by: utf8Less) {
            let control = env.metrics.controls[name]!
            try string(name)
            try f32(control.inset.start)
            try f32(control.inset.top)
            try f32(control.inset.end)
            try f32(control.inset.bottom)
            try f32(control.minWidth)
            try f32(control.minHeight)
        }
        try bool(env.dark)
        try string(env.appVersionName)
        try string(env.appVersionBuild)
        try u8(env.appState.rawValue)
        try bool(env.is24Hour)
    }

    mutating func writeTextMetrics(_ metrics: TextMetrics) throws {
        if metrics.baselines.count > maxTextBytes {
            throw ProtocolError(.tooLarge, "too many baselines")
        }
        if metrics.lineEnds.count > maxTextBytes {
            throw ProtocolError(.tooLarge, "too many line ends")
        }
        try i32(metrics.width)
        try i32(metrics.height)
        try i32(Int32(metrics.baselines.count))
        for b in metrics.baselines {
            try f32(b)
        }
        try i32(Int32(metrics.lineEnds.count))
        for e in metrics.lineEnds {
            try i32(e)
        }
        try i32(metrics.lines)
        try bool(metrics.overflow)
    }

    mutating func writeData(_ value: PerigeeData, depth: Int, budget: inout DataBudget) throws {
        try budget.chargeEntry()
        switch value {
        case .null:
            try u8(0)
        case let .bool(v):
            try u8(1)
            try bool(v)
        case let .number(v):
            try u8(2)
            try f64(v)
        case let .string(v):
            try u8(3)
            try writeDataString(v, budget: &budget)
        case let .array(items):
            if depth >= maxDataDepth {
                throw ProtocolError(.tooLarge, "data nested too deep")
            }
            if items.count > budget.remainingEntries {
                throw ProtocolError(.tooLarge, "data has too many entries")
            }
            try u8(4)
            try i32(Int32(items.count))
            for item in items {
                try writeData(item, depth: depth + 1, budget: &budget)
            }
        case let .object(dict):
            if depth >= maxDataDepth {
                throw ProtocolError(.tooLarge, "data nested too deep")
            }
            if dict.count > budget.remainingEntries {
                throw ProtocolError(.tooLarge, "data has too many entries")
            }
            try u8(5)
            try i32(Int32(dict.count))
            for key in dict.keys.sorted(by: utf8Less) {
                try writeDataString(key, budget: &budget)
                try writeData(dict[key]!, depth: depth + 1, budget: &budget)
            }
        }
    }

    mutating func writeAnyData(_ value: Any?, depth: Int, budget: inout DataBudget) throws {
        if let data = value as? PerigeeData {
            try writeData(data, depth: depth, budget: &budget)
            return
        }
        if let nativeValue = value as? NativeValue {
            try writeData(nativeValue.toData(), depth: depth, budget: &budget)
            return
        }
        try budget.chargeEntry()
        guard let value else {
            try u8(0)
            return
        }
        switch value {
        case is NSNull:
            try u8(0)
        case is HandleLease:
            throw ProtocolError(.handleNotAllowed, "handles cannot cross this wire boundary")
        case let prop as PropValue:
            if case .handle = prop {
                throw ProtocolError(.handleNotAllowed, "handles cannot cross this wire boundary")
            }
            throw ProtocolError(.unknownTag, "unsupported value type \(type(of: value))")
        case let b as Bool:
            try u8(1)
            try bool(b)
        case let d as Double:
            try u8(2)
            try f64(d)
        case let f as Float:
            try u8(2)
            try f64(Double(f))
        case let i as Int:
            try u8(2)
            try f64(Double(i))
        case let i as Int32:
            try u8(2)
            try f64(Double(i))
        case let i as Int64:
            try u8(2)
            try f64(Double(i))
        case let s as String:
            try u8(3)
            try writeDataString(s, budget: &budget)
        case let arr as [Any?]:
            if depth >= maxDataDepth {
                throw ProtocolError(.tooLarge, "data nested too deep")
            }
            if arr.count > budget.remainingEntries {
                throw ProtocolError(.tooLarge, "data has too many entries")
            }
            try u8(4)
            try i32(Int32(arr.count))
            for item in arr {
                try writeAnyData(item, depth: depth + 1, budget: &budget)
            }
        case let dict as [String: Any?]:
            if depth >= maxDataDepth {
                throw ProtocolError(.tooLarge, "data nested too deep")
            }
            if dict.count > budget.remainingEntries {
                throw ProtocolError(.tooLarge, "data has too many entries")
            }
            try u8(5)
            try i32(Int32(dict.count))
            for key in dict.keys.sorted(by: utf8Less) {
                try writeDataString(key, budget: &budget)
                try writeAnyData(dict[key] ?? nil, depth: depth + 1, budget: &budget)
            }
        default:
            throw ProtocolError(.unknownTag, "unsupported value type \(type(of: value))")
        }
    }
}
