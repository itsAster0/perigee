import Foundation

/// Thrown by a `TextPort` when the requested font/metrics generation is no longer active.
public struct TextUnavailableError: Error, Equatable, CustomStringConvertible, Sendable {
    public let message: String

    public init(_ message: String) {
        self.message = message
    }

    public var description: String { message }
}

/// Semantic typography role measured by the host.
public enum TextRole: UInt8, CaseIterable, Equatable, Hashable, Sendable {
    case body = 1
    case title = 2
    case label = 3
    case display = 4
    case headline = 5
}

/// Base writing direction for text measurement and drawing.
public enum TextDirection: UInt8, CaseIterable, Equatable, Hashable, Sendable {
    case content = 0
    case ltr = 1
    case rtl = 2
}

/// Width constraint passed to `TextPort.measure`.
public enum TextWidth: Equatable, Hashable, Sendable {
    /// Lines wrap at exactly this many physical pixels.
    case definite(Int32)
    /// Narrowest width that breaks no word.
    case min
    /// Unconstrained single-line / natural max width.
    case max
}

/// Everything that decides text layout apart from paint color. Shared by measurement and drawing.
public struct TextStyle: Equatable, Hashable, Sendable {
    public let role: TextRole
    /// Native control that owns the text, e.g. `button.filled`.
    public let control: String?
    public let size: Double?
    public let weight: UInt16?
    public let tracking: Double?
    public let leading: Double?
    public let direction: TextDirection
    public let tabularNums: Bool
    public let emphasized: Bool

    public init(
        role: TextRole,
        control: String? = nil,
        size: Double? = nil,
        weight: UInt16? = nil,
        tracking: Double? = nil,
        leading: Double? = nil,
        direction: TextDirection = .content,
        tabularNums: Bool = false,
        emphasized: Bool = false
    ) {
        self.role = role
        self.control = control
        self.size = size
        self.weight = weight
        self.tracking = tracking
        self.leading = leading
        self.direction = direction
        self.tabularNums = tabularNums
        self.emphasized = emphasized
    }
}

/// One color-free text span used as measurement input.
public struct MetricSpan: Equatable, Hashable, Sendable {
    public let text: String
    public let size: Double?
    public let weight: UInt16?
    public let italic: Bool

    public init(text: String, size: Double? = nil, weight: UInt16? = nil, italic: Bool = false) {
        self.text = text
        self.size = size
        self.weight = weight
        self.italic = italic
    }
}

/// Convenience wrapper for spans passed to text measurement.
public struct TextContent: Equatable, Hashable, Sendable {
    public let spans: [MetricSpan]

    public init(spans: [MetricSpan]) {
        self.spans = spans
    }

    public init(_ text: String) {
        self.spans = [MetricSpan(text: text)]
    }

    public var plain: String {
        spans.map(\.text).joined()
    }
}

/// Complete text measurement request arriving on the engine thread.
public struct TextRequest: Equatable, Hashable, Sendable {
    public let spans: [MetricSpan]
    public let style: TextStyle
    public let ellipsis: Bool
    public let maxLines: Int32?
    public let density: Double
    public let fontScale: Double
    public let fontRevision: Int32
    public let generation: Int32
    public let locale: String
    public let rtl: Bool
    public let width: TextWidth
    public let selection: UInt64

    public var content: TextContent {
        TextContent(spans: spans)
    }

    public init(
        spans: [MetricSpan],
        style: TextStyle,
        ellipsis: Bool,
        maxLines: Int32?,
        density: Double,
        fontScale: Double,
        fontRevision: Int32,
        generation: Int32,
        locale: String,
        rtl: Bool,
        width: TextWidth,
        selection: UInt64 = 0
    ) {
        self.spans = spans
        self.style = style
        self.ellipsis = ellipsis
        self.maxLines = maxLines
        self.density = density
        self.fontScale = fontScale
        self.fontRevision = fontRevision
        self.generation = generation
        self.locale = locale
        self.rtl = rtl
        self.width = width
        self.selection = selection
    }
}

/// Result returned from `TextPort.measure` in physical pixels.
public struct TextMetrics: Equatable, Hashable, Sendable {
    public let width: Int32
    public let height: Int32
    /// Baseline offset from top in physical pixels, one per line.
    public let baselines: [Float]
    /// End offset in UTF-16 code units of the full text, one per line.
    public let lineEnds: [Int32]
    public let lines: Int32
    public let overflow: Bool

    public init(
        width: Int32,
        height: Int32,
        baselines: [Float],
        lineEnds: [Int32],
        lines: Int32,
        overflow: Bool
    ) {
        self.width = width
        self.height = height
        self.baselines = baselines
        self.lineEnds = lineEnds
        self.lines = lines
        self.overflow = overflow
    }
}

/// Measures text on the engine thread without blocking on the main thread.
public protocol TextPort: Sendable {
    /// Throws `TextUnavailableError` if the request's generation is no longer valid.
    func measure(_ request: TextRequest) throws -> TextMetrics
    func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics]
}

public extension TextPort {
    func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics] {
        try requests.map { try measure($0) }
    }
}
