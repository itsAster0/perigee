import Foundation

/// A value that does not fit its property, or a property that does not exist.
public enum SchemaError: Error, Equatable, CustomStringConvertible, Sendable {
    case mismatch(expected: String, actual: String)
    case unknownProp(component: String, id: UInt16)
    case invalidEventField(String)

    public var description: String {
        switch self {
        case let .mismatch(expected, actual):
            return "expected \(expected), got \(actual)"
        case let .unknownProp(component, id):
            return "\(component) has no property #\(id)"
        case let .invalidEventField(reason):
            return reason
        }
    }
}

/// Deterministic FNV-1a 64-bit hash of `<provider>:<resource>`, matching Rust `handle_kind_hash` and Kotlin `handleKindHash`.
public func handleKindHash(_ provider: String, _ resource: String) -> UInt64 {
    var hash: UInt64 = 0xcbf2_9ce4_8422_2325
    let prime: UInt64 = 0x0000_0100_0000_01b3
    for byte in provider.utf8 {
        hash = (hash ^ UInt64(byte)) &* prime
    }
    hash = (hash ^ UInt64(UInt8(ascii: ":"))) &* prime
    for byte in resource.utf8 {
        hash = (hash ^ UInt64(byte)) &* prime
    }
    return hash
}

/// Provider-authorized native attachment lease carried on a node prop in Protocol v3.
public struct HandleLease: Equatable, Hashable, Sendable {
    public let leaseId: UInt64
    public let attachment: UInt64
    public let kindHash: UInt64
    public let generation: UInt64

    public init(leaseId: UInt64, attachment: UInt64, kindHash: UInt64, generation: UInt64) {
        self.leaseId = leaseId
        self.attachment = attachment
        self.kindHash = kindHash
        self.generation = generation
    }
}

/// Symbolic color roles resolved by the native renderer.
public enum ColorRole: UInt8, CaseIterable, Equatable, Hashable, Comparable, Sendable {
    case surface = 1
    case accent = 2
    case critical = 3
    case secondary = 4
    case tertiary = 5
    case surfaceLowest = 6
    case surfaceLow = 7
    case surfaceContainer = 8
    case surfaceHigh = 9
    case surfaceHighest = 10
    case outline = 11
    case accentContainer = 12
    case secondaryContainer = 13
    case tertiaryContainer = 14
    case surfaceVariant = 15
    case outlineVariant = 16

    public static func < (lhs: ColorRole, rhs: ColorRole) -> Bool {
        lhs.rawValue < rhs.rawValue
    }
}

/// A background fill or the readable ink drawn over it.
public enum ColorPart: UInt8, CaseIterable, Equatable, Hashable, Sendable {
    case fill = 1
    case ink = 2
}

/// Symbolic or literal ARGB color value.
public enum ColorValue: Equatable, Hashable, Sendable {
    /// Stays symbolic until the renderer resolves paint.
    case role(ColorRole, ColorPart)
    /// ARGB values for each appearance mode.
    case literal(light: UInt32, dark: UInt32, lightContrast: UInt32, darkContrast: UInt32)
}

/// Fill and ink pair for one overridden color role inside a nested theme scope.
public struct Palette: Equatable, Hashable, Sendable {
    public let fill: ColorValue
    public let ink: ColorValue

    public init(fill: ColorValue, ink: ColorValue) {
        self.fill = fill
        self.ink = ink
    }

    public subscript(part: ColorPart) -> ColorValue {
        switch part {
        case .fill: return fill
        case .ink: return ink
        }
    }
}

public typealias ColorPair = Palette

/// What one nested theme scope replaces. Roles inside it refer to the enclosing scope.
public typealias ScopeMap = [ColorRole: Palette]

/// Named spacing tokens.
public enum SpaceValue: UInt8, CaseIterable, Equatable, Hashable, Sendable {
    case xs = 1
    case sm = 2
    case md = 3
    case lg = 4
    case xl = 5
}

/// Logical length value.
public enum LengthValue: Equatable, Hashable, Sendable {
    case auto
    case fixed(Double)
    case percent(Double)
    case named(SpaceValue)
}

/// Rich text span carried in component props.
public struct SpanValue: Equatable, Hashable, Sendable {
    public let text: String
    public let size: Double?
    public let weight: UInt16?
    public let italic: Bool
    public let color: ColorValue?

    public init(
        text: String,
        size: Double? = nil,
        weight: UInt16? = nil,
        italic: Bool = false,
        color: ColorValue? = nil
    ) {
        self.text = text
        self.size = size
        self.weight = weight
        self.italic = italic
        self.color = color
    }
}

public typealias TextSpan = SpanValue

/// Rich text composed of one or more spans.
public struct RichText: Equatable, Hashable, Sendable {
    public let spans: [SpanValue]

    public init(spans: [SpanValue]) {
        self.spans = spans
    }

    public init(_ text: String) {
        self.spans = [SpanValue(text: text)]
    }

    public var plain: String {
        spans.map(\.text).joined()
    }
}

/// A checked property value as exchanged over Protocol v3 (all 10 wire tags).
public enum PropValue: Equatable, Hashable, Sendable {
    case bool(Bool)
    case whole(Int32)
    case number(Double)
    case string(String)
    /// Position in the descriptor's list of choices.
    case choice(UInt16)
    case color(ColorValue)
    case length(LengthValue)
    case spans([SpanValue])
    /// Overrides of nested themes, outermost first.
    case scopes([ScopeMap])
    /// Provider-authorized native attachment lease for a controller handle.
    case handle(HandleLease)

    public func boolValue() throws -> Bool {
        guard case let .bool(v) = self else { throw SchemaError.mismatch(expected: "a boolean", actual: "\(self)") }
        return v
    }

    public func intValue() throws -> Int32 {
        guard case let .whole(v) = self else { throw SchemaError.mismatch(expected: "a whole number", actual: "\(self)") }
        return v
    }

    public func numberValue() throws -> Double {
        guard case let .number(v) = self else { throw SchemaError.mismatch(expected: "a number", actual: "\(self)") }
        return v
    }

    public func stringValue() throws -> String {
        guard case let .string(v) = self else { throw SchemaError.mismatch(expected: "a string", actual: "\(self)") }
        return v
    }

    public func colorValue() throws -> ColorValue {
        guard case let .color(v) = self else { throw SchemaError.mismatch(expected: "a color", actual: "\(self)") }
        return v
    }

    public func lengthValue() throws -> LengthValue {
        guard case let .length(v) = self else { throw SchemaError.mismatch(expected: "a length", actual: "\(self)") }
        return v
    }

    public func scopesValue() throws -> [ScopeMap] {
        guard case let .scopes(v) = self else { throw SchemaError.mismatch(expected: "theme scopes", actual: "\(self)") }
        return v
    }

    public func handleValue() throws -> HandleLease {
        guard case let .handle(v) = self else { throw SchemaError.mismatch(expected: "a handle", actual: "\(self)") }
        return v
    }

    public func textValue() throws -> RichText {
        switch self {
        case let .string(s):
            return RichText(s)
        case let .spans(spans):
            return RichText(spans: spans)
        default:
            throw SchemaError.mismatch(expected: "text", actual: "\(self)")
        }
    }

    public func choiceValue<T>(_ entries: [T]) throws -> T {
        guard case let .choice(idx) = self else {
            throw SchemaError.mismatch(expected: "a choice", actual: "\(self)")
        }
        let i = Int(idx)
        guard i >= 0 && i < entries.count else {
            throw SchemaError.mismatch(expected: "one of \(entries.count) choices", actual: "\(idx)")
        }
        return entries[i]
    }
}

/// Property map keyed by 16-bit descriptor prop ID.
public typealias PropSet = [UInt16: PropValue]

/// An event with its typed payload fields before the renderer attaches node/binding metadata.
public struct EventPayload: Equatable, Sendable {
    public let event: UInt8
    public let fields: PropSet

    public init(event: UInt8, fields: PropSet = [:]) throws {
        for (_, value) in fields {
            if case .handle = value {
                throw SchemaError.invalidEventField("an event cannot carry a handle")
            }
        }
        self.event = event
        self.fields = fields
    }

    /// Convenience factory for non-handle event fields. Optional nil values are omitted.
    public static func of(_ event: UInt8, _ fields: [(UInt16, PropValue?)]) throws -> EventPayload {
        var present: PropSet = [:]
        present.reserveCapacity(fields.count)
        for (id, value) in fields {
            if let value {
                if case .handle = value {
                    throw SchemaError.invalidEventField("an event cannot carry a handle")
                }
                present[id] = value
            }
        }
        return try EventPayload(event: event, fields: present)
    }

    /// Non-throwing builder for generated built-in events whose fields are guaranteed handle-free.
    public static func unchecked(event: UInt8, fields: PropSet = [:]) -> EventPayload {
        EventPayload(uncheckedEvent: event, fields: fields)
    }

    private init(uncheckedEvent: UInt8, fields: PropSet) {
        self.event = uncheckedEvent
        self.fields = fields
    }
}

/// Turns the numeric prop IDs of one component descriptor into typed properties.
public protocol ComponentCodec<Props>: Sendable {
    associatedtype Props: Equatable & Sendable
    var name: String { get }
    var version: String { get }
    /// Differs whenever the descriptor differs in anything that matters to the renderer.
    var fingerprint: UInt64 { get }
    var initial: Props { get }
    func set(_ props: Props, id: UInt16, value: PropValue) throws -> Props
    func reset(_ props: Props, id: UInt16) throws -> Props
}
