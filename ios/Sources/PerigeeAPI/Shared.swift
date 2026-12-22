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
    case cookie12 = 7
    case cookie4 = 8
    case cookie6 = 9
    case clover8 = 10
    case oval = 11
    case diamond = 12
    case pentagon = 13
    case gem = 14
    case flower = 15
    case burst = 16
    case heart = 17
}

/// Border stroke style carried on shared decoration props.
public enum BorderStyle: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case solid = 0
    case dashed = 1
}

/// Declarative native transition spring/timing preset carried on shared decoration props.
public enum TransitionPreset: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case none = 0
    case fastSpatial = 1
    case defaultSpatial = 2
    case slowSpatial = 3
    case fastEffects = 4
    case defaultEffects = 5
    case slowEffects = 6
}

/// How a looping `transition` runs.
public enum TransitionRepeat: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case none = 0
    case reverse = 1
    case restart = 2
}

/// The one-shot effect that plays when `pulse_key` changes.
public enum PulseEffect: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case pop = 0
    case flash = 1
}

/// How a branch arrives or leaves.
public enum PresenceEffect: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case none = 0
    case fade = 1
    case scale = 2
    case slideX = 3
    case slideY = 4
    case expand = 5
}

/// Which way a keyed swap moves. `.none` for branches that leave the way they came.
public enum SwapDirection: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case none = 0
    case forward = 1
    case backward = 2
}

/// A theme's own spring for one motion token. A nil half keeps the outer theme's value.
public struct SpringOverride: Equatable, Hashable, Sendable {
    public var damping: Double?
    public var stiffness: Double?

    public init(damping: Double? = nil, stiffness: Double? = nil) {
        self.damping = damping
        self.stiffness = stiffness
    }
}

/// The motion half of `SharedProps`: loops, pulses, presence and a theme's own springs.
public struct MotionProps: Equatable, Hashable, Sendable {
    public var transitionRepeat: TransitionRepeat = .none
    public var layout: TransitionPreset = .none
    public var pulseKey: String?
    public var pulse: PulseEffect = .pop
    public var enter: PresenceEffect = .none
    public var exit: PresenceEffect = .none
    public var presenceSpec: TransitionPreset = .none
    public var swapDirection: SwapDirection = .none
    /// What `Theme({ motion })` replaces, by token.
    public var springs: [TransitionPreset: SpringOverride] = [:]

    public init() {}

    /// Damping and stiffness for each token, in the order of `TransitionPreset`.
    private static let springIDs: ClosedRange<UInt16> = 0xA010...0xA01B

    /// Sets one motion prop. Returns false when `id` isn't one.
    mutating func set(_ id: UInt16, to value: PropValue) throws -> Bool {
        switch id {
        case 0x8230: transitionRepeat = try value.choiceValue(TransitionRepeat.allCases)
        case 0x8231: layout = try value.choiceValue(TransitionPreset.allCases)
        case 0x8232: pulseKey = try value.stringValue()
        case 0x8233: pulse = try value.choiceValue(PulseEffect.allCases)
        case Self.springIDs: setSpring(id, to: try value.numberValue())
        case 0xA020: enter = try value.choiceValue(PresenceEffect.allCases)
        case 0xA021: exit = try value.choiceValue(PresenceEffect.allCases)
        case 0xA022: presenceSpec = try value.choiceValue(TransitionPreset.allCases)
        case 0xA023: swapDirection = try value.choiceValue(SwapDirection.allCases)
        default: return false
        }
        return true
    }

    /// Resets one motion prop. Returns false when `id` isn't one.
    mutating func reset(_ id: UInt16) -> Bool {
        switch id {
        case 0x8230: transitionRepeat = .none
        case 0x8231: layout = .none
        case 0x8232: pulseKey = nil
        case 0x8233: pulse = .pop
        case Self.springIDs: setSpring(id, to: nil)
        case 0xA020: enter = .none
        case 0xA021: exit = .none
        case 0xA022: presenceSpec = .none
        case 0xA023: swapDirection = .none
        default: return false
        }
        return true
    }

    private mutating func setSpring(_ id: UInt16, to value: Double?) {
        let at = Int(id - Self.springIDs.lowerBound)
        let token = TransitionPreset.allCases[at / 2 + 1]
        var spring = springs[token] ?? SpringOverride()
        if at % 2 == 0 { spring.damping = value } else { spring.stiffness = value }
        springs[token] = spring == SpringOverride() ? nil : spring
    }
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
    public static let translateX: UInt16 = 0x8210
    public static let translateY: UInt16 = 0x8211
    public static let scaleX: UInt16 = 0x8212
    public static let scaleY: UInt16 = 0x8213
    public static let rotation: UInt16 = 0x8214
    public static let ripple: UInt16 = 0x8215
    public static let rippleColor: UInt16 = 0x8216
    public static let transition: UInt16 = 0x8217
    public static let backdropBlur: UInt16 = 0x8218
    public static let pressedScale: UInt16 = 0x8219
    public static let pressedRadius: UInt16 = 0x821A
    public static let pressedOpacity: UInt16 = 0x821B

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
    public var translateX: Double
    public var translateY: Double
    public var scaleX: Double
    public var scaleY: Double
    public var rotation: Double
    public var ripple: Bool
    public var rippleColor: ColorValue?
    public var transition: TransitionPreset
    public var backdropBlur: Double
    public var pressedScale: Double?
    public var pressedRadius: Double?
    public var pressedOpacity: Double?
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
    public var motion: MotionProps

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
        translateX: Double = 0.0,
        translateY: Double = 0.0,
        scaleX: Double = 1.0,
        scaleY: Double = 1.0,
        rotation: Double = 0.0,
        ripple: Bool = false,
        rippleColor: ColorValue? = nil,
        transition: TransitionPreset = .none,
        backdropBlur: Double = 0.0,
        pressedScale: Double? = nil,
        pressedRadius: Double? = nil,
        pressedOpacity: Double? = nil,
        label: String? = nil,
        value: String? = nil,
        role: RoleOverride = .auto,
        selected: Bool = false,
        checked: Checked = .none,
        hidden: Bool = false,
        group: Bool = false,
        live: Live = .off,
        scopes: [ScopeMap] = [],
        displayScale: Double = 1.0,
        motion: MotionProps = MotionProps()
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
        self.translateX = translateX
        self.translateY = translateY
        self.scaleX = scaleX
        self.scaleY = scaleY
        self.rotation = rotation
        self.ripple = ripple
        self.rippleColor = rippleColor
        self.transition = transition
        self.backdropBlur = backdropBlur
        self.pressedScale = pressedScale
        self.pressedRadius = pressedRadius
        self.pressedOpacity = pressedOpacity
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
        self.motion = motion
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
        case SharedPropID.translateX:
            copy.translateX = try value.numberValue()
        case SharedPropID.translateY:
            copy.translateY = try value.numberValue()
        case SharedPropID.scaleX:
            copy.scaleX = try value.numberValue()
        case SharedPropID.scaleY:
            copy.scaleY = try value.numberValue()
        case SharedPropID.rotation:
            copy.rotation = try value.numberValue()
        case SharedPropID.ripple:
            copy.ripple = try value.boolValue()
        case SharedPropID.rippleColor:
            copy.rippleColor = try value.colorValue()
        case SharedPropID.transition:
            copy.transition = try value.choiceValue(TransitionPreset.allCases)
        case SharedPropID.backdropBlur:
            copy.backdropBlur = try value.numberValue()
        case SharedPropID.pressedScale:
            copy.pressedScale = try value.numberValue()
        case SharedPropID.pressedRadius:
            copy.pressedRadius = try value.numberValue()
        case SharedPropID.pressedOpacity:
            copy.pressedOpacity = try value.numberValue()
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
            if try copy.motion.set(id, to: value) {
                return copy
            }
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
        case SharedPropID.translateX:
            copy.translateX = 0.0
        case SharedPropID.translateY:
            copy.translateY = 0.0
        case SharedPropID.scaleX:
            copy.scaleX = 1.0
        case SharedPropID.scaleY:
            copy.scaleY = 1.0
        case SharedPropID.rotation:
            copy.rotation = 0.0
        case SharedPropID.ripple:
            copy.ripple = false
        case SharedPropID.rippleColor:
            copy.rippleColor = nil
        case SharedPropID.transition:
            copy.transition = .none
        case SharedPropID.backdropBlur:
            copy.backdropBlur = 0.0
        case SharedPropID.pressedScale:
            copy.pressedScale = nil
        case SharedPropID.pressedRadius:
            copy.pressedRadius = nil
        case SharedPropID.pressedOpacity:
            copy.pressedOpacity = nil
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
            if copy.motion.reset(id) {
                return copy
            }
            if SharedPropID.isLayout(id) {
                return self
            }
            throw SchemaError.unknownProp(component: "every component", id: id)
        }
        return copy
    }
}
