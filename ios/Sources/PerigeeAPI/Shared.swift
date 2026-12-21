import Foundation

/// Accessibility role override carried on shared props.
public enum RoleOverride: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case auto = 0
    case none = 1
    case button = 2
    case heading = 3
    case image = 4
    case link = 5
    case tab = 6
    case tablist = 7
    case radio = 8
}

/// Accessibility checked state carried on shared props.
public enum Checked: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case none = 0
    case off = 1
    case on = 2
    case mixed = 3
}

/// Accessibility live region politeness carried on shared props.
public enum Live: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case off = 0
    case polite = 1
    case assertive = 2
}

/// Expressive container shape carried on shared decoration props.
public enum ShapeKind: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case rect = 0
    case pill = 1
    case cookie9 = 2
    case cookie7 = 3
    case sunny = 4
    case clover4 = 5
    case softBurst = 6
}

/// Border stroke style carried on shared decoration props.
public enum BorderStyle: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case solid = 0
    case dashed = 1
}

/// Shared prop IDs matching `tests/vectors/shared.json`.
public enum SharedPropID {
    /// Smaller IDs belong to the component itself.
    public static let first: UInt16 = 0x8000

    // Decoration
    public static let background: UInt16 = 0x8201
    public static let borderWidth: UInt16 = 0x8202
    public static let borderColor: UInt16 = 0x8203
    public static let radius: UInt16 = 0x8204
    public static let opacity: UInt16 = 0x8205
    public static let clip: UInt16 = 0x8206
    public static let elevation: UInt16 = 0x8207
    public static let shape: UInt16 = 0x8208
    public static let radiusTopStart: UInt16 = 0x8209
    public static let radiusTopEnd: UInt16 = 0x820A
    public static let radiusBottomStart: UInt16 = 0x820B
    public static let radiusBottomEnd: UInt16 = 0x820C
    public static let borderStyle: UInt16 = 0x820D
    public static let borderDash: UInt16 = 0x820E
    public static let borderGap: UInt16 = 0x820F

    // Accessibility
    public static let label: UInt16 = 0x9001
    public static let value: UInt16 = 0x9002
    public static let role: UInt16 = 0x9003
    public static let selected: UInt16 = 0x9004
    public static let checked: UInt16 = 0x9005
    public static let hidden: UInt16 = 0x9006
    public static let group: UInt16 = 0x9007
    public static let live: UInt16 = 0x9008

    // Theme
    public static let scopes: UInt16 = 0xA001
    public static let displayScale: UInt16 = 0xA002

    /// Engine-only layout props ignored on the renderer side.
    public static func isLayout(_ id: UInt16) -> Bool {
        (0x8001...0x800A).contains(id) || (0x8101...0x8114).contains(id)
    }
}

/// Properties accepted by every component alongside its own props. Layout props stay in the engine.
public struct SharedProps: Equatable, Hashable, Sendable {
    public var background: ColorValue?
    public var borderWidth: Double
    public var borderColor: ColorValue?
    public var radius: Double
    public var opacity: Double
    public var clip: Bool
    public var elevation: Double
    public var shape: ShapeKind
    public var radiusTopStart: Double?
    public var radiusTopEnd: Double?
    public var radiusBottomStart: Double?
    public var radiusBottomEnd: Double?
    public var borderStyle: BorderStyle
    public var borderDash: Double
    public var borderGap: Double
    public var label: String?
    public var value: String?
    public var role: RoleOverride
    public var selected: Bool
    public var checked: Checked
    public var hidden: Bool
    public var group: Bool
    public var live: Live
    public var scopes: [ScopeMap]
    public var displayScale: Double

    public static let first: UInt16 = SharedPropID.first

    public init(
        background: ColorValue? = nil,
        borderWidth: Double = 0.0,
        borderColor: ColorValue? = nil,
        radius: Double = 0.0,
        opacity: Double = 1.0,
        clip: Bool = false,
        elevation: Double = 0.0,
        shape: ShapeKind = .rect,
        radiusTopStart: Double? = nil,
        radiusTopEnd: Double? = nil,
        radiusBottomStart: Double? = nil,
        radiusBottomEnd: Double? = nil,
        borderStyle: BorderStyle = .solid,
        borderDash: Double = 6.0,
        borderGap: Double = 4.0,
        label: String? = nil,
        value: String? = nil,
        role: RoleOverride = .auto,
        selected: Bool = false,
        checked: Checked = .none,
        hidden: Bool = false,
        group: Bool = false,
        live: Live = .off,
        scopes: [ScopeMap] = [],
        displayScale: Double = 1.0
    ) {
        self.background = background
        self.borderWidth = borderWidth
        self.borderColor = borderColor
        self.radius = radius
        self.opacity = opacity
        self.clip = clip
        self.elevation = elevation
        self.shape = shape
        self.radiusTopStart = radiusTopStart
        self.radiusTopEnd = radiusTopEnd
        self.radiusBottomStart = radiusBottomStart
        self.radiusBottomEnd = radiusBottomEnd
        self.borderStyle = borderStyle
        self.borderDash = borderDash
        self.borderGap = borderGap
        self.label = label
        self.value = value
        self.role = role
        self.selected = selected
        self.checked = checked
        self.hidden = hidden
        self.group = group
        self.live = live
        self.scopes = scopes
        self.displayScale = displayScale
    }

    public func setting(_ id: UInt16, to value: PropValue) throws -> SharedProps {
        var copy = self
        switch id {
        case SharedPropID.background:
            copy.background = try value.colorValue()
        case SharedPropID.borderWidth:
            copy.borderWidth = try value.numberValue()
        case SharedPropID.borderColor:
            copy.borderColor = try value.colorValue()
        case SharedPropID.radius:
            copy.radius = try value.numberValue()
        case SharedPropID.opacity:
            copy.opacity = try value.numberValue()
        case SharedPropID.clip:
            copy.clip = try value.boolValue()
        case SharedPropID.elevation:
            copy.elevation = try value.numberValue()
        case SharedPropID.shape:
            copy.shape = try value.choiceValue(ShapeKind.allCases)
        case SharedPropID.radiusTopStart:
            copy.radiusTopStart = try value.numberValue()
        case SharedPropID.radiusTopEnd:
            copy.radiusTopEnd = try value.numberValue()
        case SharedPropID.radiusBottomStart:
            copy.radiusBottomStart = try value.numberValue()
        case SharedPropID.radiusBottomEnd:
            copy.radiusBottomEnd = try value.numberValue()
        case SharedPropID.borderStyle:
            copy.borderStyle = try value.choiceValue(BorderStyle.allCases)
        case SharedPropID.borderDash:
            copy.borderDash = try value.numberValue()
        case SharedPropID.borderGap:
            copy.borderGap = try value.numberValue()
        case SharedPropID.label:
            copy.label = try value.stringValue()
        case SharedPropID.value:
            copy.value = try value.stringValue()
        case SharedPropID.role:
            copy.role = try value.choiceValue(RoleOverride.allCases)
        case SharedPropID.selected:
            copy.selected = try value.boolValue()
        case SharedPropID.checked:
            copy.checked = try value.choiceValue(Checked.allCases)
        case SharedPropID.hidden:
            copy.hidden = try value.boolValue()
        case SharedPropID.group:
            copy.group = try value.boolValue()
        case SharedPropID.live:
            copy.live = try value.choiceValue(Live.allCases)
        case SharedPropID.scopes:
            copy.scopes = try value.scopesValue()
        case SharedPropID.displayScale:
            copy.displayScale = try value.numberValue()
        default:
            if SharedPropID.isLayout(id) {
                return self
            }
            throw SchemaError.unknownProp(component: "every component", id: id)
        }
        return copy
    }

    public func resetting(_ id: UInt16) throws -> SharedProps {
        var copy = self
        switch id {
        case SharedPropID.background:
            copy.background = nil
        case SharedPropID.borderWidth:
            copy.borderWidth = 0.0
        case SharedPropID.borderColor:
            copy.borderColor = nil
        case SharedPropID.radius:
            copy.radius = 0.0
        case SharedPropID.opacity:
            copy.opacity = 1.0
        case SharedPropID.clip:
            copy.clip = false
        case SharedPropID.elevation:
            copy.elevation = 0.0
        case SharedPropID.shape:
            copy.shape = .rect
        case SharedPropID.radiusTopStart:
            copy.radiusTopStart = nil
        case SharedPropID.radiusTopEnd:
            copy.radiusTopEnd = nil
        case SharedPropID.radiusBottomStart:
            copy.radiusBottomStart = nil
        case SharedPropID.radiusBottomEnd:
            copy.radiusBottomEnd = nil
        case SharedPropID.borderStyle:
            copy.borderStyle = .solid
        case SharedPropID.borderDash:
            copy.borderDash = 6.0
        case SharedPropID.borderGap:
            copy.borderGap = 4.0
        case SharedPropID.label:
            copy.label = nil
        case SharedPropID.value:
            copy.value = nil
        case SharedPropID.role:
            copy.role = .auto
        case SharedPropID.selected:
            copy.selected = false
        case SharedPropID.checked:
            copy.checked = .none
        case SharedPropID.hidden:
            copy.hidden = false
        case SharedPropID.group:
            copy.group = false
        case SharedPropID.live:
            copy.live = .off
        case SharedPropID.scopes:
            copy.scopes = []
        case SharedPropID.displayScale:
            copy.displayScale = 1.0
        default:
            if SharedPropID.isLayout(id) {
                return self
            }
            throw SchemaError.unknownProp(component: "every component", id: id)
        }
        return copy
    }
}
