import Foundation
import PerigeeAPI

// Built-in component codecs matching `crates/perigee-builtins/generated/kotlin/Components.kt`
// (all 13 built-in components with exact names, fingerprints, prop IDs, and event IDs).

public enum ButtonVariant: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case filled = 0
    case tonal = 1
    case outlined = 2
    case plain = 3
}

public struct ButtonProps: Equatable, Hashable, Sendable {
    public var label: String
    public var variant: ButtonVariant
    public var disabled: Bool
    public var destructive: Bool

    public init(
        label: String = "",
        variant: ButtonVariant = .filled,
        disabled: Bool = false,
        destructive: Bool = false
    ) {
        self.label = label
        self.variant = variant
        self.disabled = disabled
        self.destructive = destructive
    }
}

public struct ButtonCodec: ComponentCodec {
    public static let shared = ButtonCodec()
    public static let onPressEvent: UInt8 = 1

    public let name = "@perigee/button"
    public let version = "1.0"
    public let fingerprint: UInt64 = 3_001_077_725_552_608_299
    public let initial = ButtonProps()

    public init() {}

    public func set(_ props: ButtonProps, id: UInt16, value: PropValue) throws -> ButtonProps {
        var copy = props
        switch id {
        case 1: copy.label = try value.stringValue()
        case 2: copy.variant = try value.choiceValue(ButtonVariant.allCases)
        case 3: copy.disabled = try value.boolValue()
        case 4: copy.destructive = try value.boolValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: ButtonProps, id: UInt16) throws -> ButtonProps {
        var copy = props
        switch id {
        case 1: copy.label = initial.label
        case 2: copy.variant = initial.variant
        case 3: copy.disabled = initial.disabled
        case 4: copy.destructive = initial.destructive
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onPress() -> EventPayload {
        EventPayload.unchecked(event: onPressEvent)
    }
}

public enum ImageFit: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case contain = 0
    case cover = 1
    case fill = 2
    case none = 3
}

public struct ImageProps: Equatable, Hashable, Sendable {
    public var source: String
    public var fit: ImageFit
    public var tint: ColorValue?
    public var alt: String?

    public init(
        source: String = "",
        fit: ImageFit = .contain,
        tint: ColorValue? = nil,
        alt: String? = nil
    ) {
        self.source = source
        self.fit = fit
        self.tint = tint
        self.alt = alt
    }
}

public struct ImageCodec: ComponentCodec {
    public static let shared = ImageCodec()

    public let name = "@perigee/image"
    public let version = "1.0"
    public let fingerprint: UInt64 = 5_958_460_393_966_648_554
    public let initial = ImageProps()

    public init() {}

    public func set(_ props: ImageProps, id: UInt16, value: PropValue) throws -> ImageProps {
        var copy = props
        switch id {
        case 1: copy.source = try value.stringValue()
        case 2: copy.fit = try value.choiceValue(ImageFit.allCases)
        case 3: copy.tint = try value.colorValue()
        case 4: copy.alt = try value.stringValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: ImageProps, id: UInt16) throws -> ImageProps {
        var copy = props
        switch id {
        case 1: copy.source = initial.source
        case 2: copy.fit = initial.fit
        case 3: copy.tint = initial.tint
        case 4: copy.alt = initial.alt
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }
}

public enum ListAxis: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case vertical = 0
    case horizontal = 1
}

public struct ListProps: Equatable, Hashable, Sendable {
    public var estimatedRowHeight: Double
    public var anchorKey: String?
    public var overscan: Int32
    public var axis: ListAxis
    public var contentExtent: Double?
    public var windowOffset: Double
    public var viewportTop: Double
    public var scrollRevision: Int32

    public init(
        estimatedRowHeight: Double = 64.0,
        anchorKey: String? = nil,
        overscan: Int32 = 4,
        axis: ListAxis = .vertical,
        contentExtent: Double? = nil,
        windowOffset: Double = 0.0,
        viewportTop: Double = 0.0,
        scrollRevision: Int32 = 0
    ) {
        self.estimatedRowHeight = estimatedRowHeight
        self.anchorKey = anchorKey
        self.overscan = overscan
        self.axis = axis
        self.contentExtent = contentExtent
        self.windowOffset = windowOffset
        self.viewportTop = viewportTop
        self.scrollRevision = scrollRevision
    }
}

public struct ListCodec: ComponentCodec {
    public static let shared = ListCodec()
    public static let onViewportEvent: UInt8 = 1

    public let name = "@perigee/list"
    public let version = "1.0"
    public let fingerprint: UInt64 = 4_987_245_452_061_519_181
    public let initial = ListProps()

    public init() {}

    public func set(_ props: ListProps, id: UInt16, value: PropValue) throws -> ListProps {
        var copy = props
        switch id {
        case 1: copy.estimatedRowHeight = try value.numberValue()
        case 2: copy.anchorKey = try value.stringValue()
        case 3: copy.overscan = try value.intValue()
        case 4: copy.axis = try value.choiceValue(ListAxis.allCases)
        case 5: copy.contentExtent = try value.numberValue()
        case 6: copy.windowOffset = try value.numberValue()
        case 7: copy.viewportTop = try value.numberValue()
        case 8: copy.scrollRevision = try value.intValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: ListProps, id: UInt16) throws -> ListProps {
        var copy = props
        switch id {
        case 1: copy.estimatedRowHeight = initial.estimatedRowHeight
        case 2: copy.anchorKey = initial.anchorKey
        case 3: copy.overscan = initial.overscan
        case 4: copy.axis = initial.axis
        case 5: copy.contentExtent = initial.contentExtent
        case 6: copy.windowOffset = initial.windowOffset
        case 7: copy.viewportTop = initial.viewportTop
        case 8: copy.scrollRevision = initial.scrollRevision
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onViewport(
        topPx: Int32,
        heightPx: Int32,
        velocity: Double,
        density: Double? = nil,
        overscan: Int32? = nil,
        scrollRevision: Int32? = nil,
        crossPx: Int32? = nil
    ) -> EventPayload {
        var fields: PropSet = [
            1: .whole(topPx),
            2: .whole(heightPx),
            3: .number(velocity),
        ]
        if let density { fields[4] = .number(density) }
        if let overscan { fields[5] = .whole(overscan) }
        if let scrollRevision { fields[6] = .whole(scrollRevision) }
        if let crossPx { fields[7] = .whole(crossPx) }
        return EventPayload.unchecked(event: onViewportEvent, fields: fields)
    }
}

public struct ScreenProps: Equatable, Hashable, Sendable {
    public var title: String
    public var largeTitle: Bool
    public var canDismiss: Bool
    public var routeId: String?

    public init(
        title: String = "",
        largeTitle: Bool = false,
        canDismiss: Bool = true,
        routeId: String? = nil
    ) {
        self.title = title
        self.largeTitle = largeTitle
        self.canDismiss = canDismiss
        self.routeId = routeId
    }
}

public struct ScreenCodec: ComponentCodec {
    public static let shared = ScreenCodec()
    public static let onBackBlockedEvent: UInt8 = 1

    public let name = "@perigee/screen"
    public let version = "1.0"
    public let fingerprint: UInt64 = 6_553_543_988_372_485_173
    public let initial = ScreenProps()

    public init() {}

    public func set(_ props: ScreenProps, id: UInt16, value: PropValue) throws -> ScreenProps {
        var copy = props
        switch id {
        case 1: copy.title = try value.stringValue()
        case 2: copy.largeTitle = try value.boolValue()
        case 3: copy.canDismiss = try value.boolValue()
        case 4: copy.routeId = try value.stringValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: ScreenProps, id: UInt16) throws -> ScreenProps {
        var copy = props
        switch id {
        case 1: copy.title = initial.title
        case 2: copy.largeTitle = initial.largeTitle
        case 3: copy.canDismiss = initial.canDismiss
        case 4: copy.routeId = initial.routeId
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onBackBlocked() -> EventPayload {
        EventPayload.unchecked(event: onBackBlockedEvent)
    }
}

public enum ScrollAxis: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case vertical = 0
    case horizontal = 1
}

public struct ScrollProps: Equatable, Hashable, Sendable {
    public var axis: ScrollAxis

    public init(axis: ScrollAxis = .vertical) {
        self.axis = axis
    }
}

public struct ScrollCodec: ComponentCodec {
    public static let shared = ScrollCodec()

    public let name = "@perigee/scroll"
    public let version = "1.0"
    public let fingerprint: UInt64 = 3_072_758_187_249_471_162
    public let initial = ScrollProps()

    public init() {}

    public func set(_ props: ScrollProps, id: UInt16, value: PropValue) throws -> ScrollProps {
        var copy = props
        switch id {
        case 1: copy.axis = try value.choiceValue(ScrollAxis.allCases)
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: ScrollProps, id: UInt16) throws -> ScrollProps {
        var copy = props
        switch id {
        case 1: copy.axis = initial.axis
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }
}

public enum SheetDetent: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case medium = 0
    case large = 1
    case fit = 2
}

public struct SheetProps: Equatable, Hashable, Sendable {
    public var open: Bool
    public var detent: SheetDetent
    public var canDismiss: Bool

    public init(
        open: Bool = false,
        detent: SheetDetent = .medium,
        canDismiss: Bool = true
    ) {
        self.open = open
        self.detent = detent
        self.canDismiss = canDismiss
    }
}

public struct SheetCodec: ComponentCodec {
    public static let shared = SheetCodec()
    public static let onDismissEvent: UInt8 = 1
    public static let onBackBlockedEvent: UInt8 = 2

    public let name = "@perigee/sheet"
    public let version = "1.0"
    public let fingerprint: UInt64 = 345_819_681_270_262_473
    public let initial = SheetProps()

    public init() {}

    public func set(_ props: SheetProps, id: UInt16, value: PropValue) throws -> SheetProps {
        var copy = props
        switch id {
        case 1: copy.open = try value.boolValue()
        case 2: copy.detent = try value.choiceValue(SheetDetent.allCases)
        case 3: copy.canDismiss = try value.boolValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: SheetProps, id: UInt16) throws -> SheetProps {
        var copy = props
        switch id {
        case 1: copy.open = initial.open
        case 2: copy.detent = initial.detent
        case 3: copy.canDismiss = initial.canDismiss
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onDismiss() -> EventPayload {
        EventPayload.unchecked(event: onDismissEvent)
    }

    public static func onBackBlocked() -> EventPayload {
        EventPayload.unchecked(event: onBackBlockedEvent)
    }
}

public struct SliderProps: Equatable, Hashable, Sendable {
    public var value: Double
    public var min: Double
    public var max: Double
    public var step: Double?
    public var disabled: Bool

    public init(
        value: Double = 0.0,
        min: Double = 0.0,
        max: Double = 1.0,
        step: Double? = nil,
        disabled: Bool = false
    ) {
        self.value = value
        self.min = min
        self.max = max
        self.step = step
        self.disabled = disabled
    }
}

public struct SliderCodec: ComponentCodec {
    public static let shared = SliderCodec()
    public static let onChangeEvent: UInt8 = 1
    public static let onCommitEvent: UInt8 = 2

    public let name = "@perigee/slider"
    public let version = "1.0"
    public let fingerprint: UInt64 = 3_176_876_573_324_466_660
    public let initial = SliderProps()

    public init() {}

    public func set(_ props: SliderProps, id: UInt16, value: PropValue) throws -> SliderProps {
        var copy = props
        switch id {
        case 1: copy.value = try value.numberValue()
        case 2: copy.min = try value.numberValue()
        case 3: copy.max = try value.numberValue()
        case 4: copy.step = try value.numberValue()
        case 5: copy.disabled = try value.boolValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: SliderProps, id: UInt16) throws -> SliderProps {
        var copy = props
        switch id {
        case 1: copy.value = initial.value
        case 2: copy.min = initial.min
        case 3: copy.max = initial.max
        case 4: copy.step = initial.step
        case 5: copy.disabled = initial.disabled
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onChange(value: Double) -> EventPayload {
        EventPayload.unchecked(event: onChangeEvent, fields: [1: .number(value)])
    }

    public static func onCommit(value: Double) -> EventPayload {
        EventPayload.unchecked(event: onCommitEvent, fields: [1: .number(value)])
    }
}

public enum StackOnTransitionPhase: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case begin = 0
    case commit = 1
    case cancel = 2
}

public struct StackProps: Equatable, Hashable, Sendable {
    public var activeId: String?
    public var canDismiss: Bool
    public var pendingToken: Int32

    public init(
        activeId: String? = nil,
        canDismiss: Bool = true,
        pendingToken: Int32 = 0
    ) {
        self.activeId = activeId
        self.canDismiss = canDismiss
        self.pendingToken = pendingToken
    }
}

public struct StackCodec: ComponentCodec {
    public static let shared = StackCodec()
    public static let onBackBlockedEvent: UInt8 = 1
    public static let onTransitionEvent: UInt8 = 2

    public let name = "@perigee/stack"
    public let version = "1.0"
    public let fingerprint: UInt64 = 6_632_246_875_842_776_003
    public let initial = StackProps()

    public init() {}

    public func set(_ props: StackProps, id: UInt16, value: PropValue) throws -> StackProps {
        var copy = props
        switch id {
        case 1: copy.activeId = try value.stringValue()
        case 2: copy.canDismiss = try value.boolValue()
        case 3: copy.pendingToken = try value.intValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: StackProps, id: UInt16) throws -> StackProps {
        var copy = props
        switch id {
        case 1: copy.activeId = initial.activeId
        case 2: copy.canDismiss = initial.canDismiss
        case 3: copy.pendingToken = initial.pendingToken
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onBackBlocked() -> EventPayload {
        EventPayload.unchecked(event: onBackBlockedEvent)
    }

    public static func onTransition(token: Int32, phase: StackOnTransitionPhase) -> EventPayload {
        EventPayload.unchecked(event: onTransitionEvent, fields: [
            1: .whole(token),
            2: .choice(phase.rawValue),
        ])
    }
}

public struct SwitchProps: Equatable, Hashable, Sendable {
    public var checked: Bool
    public var disabled: Bool
    public var label: String?

    public init(
        checked: Bool = false,
        disabled: Bool = false,
        label: String? = nil
    ) {
        self.checked = checked
        self.disabled = disabled
        self.label = label
    }
}

public struct SwitchCodec: ComponentCodec {
    public static let shared = SwitchCodec()
    public static let onChangeEvent: UInt8 = 1

    public let name = "@perigee/switch"
    public let version = "1.0"
    public let fingerprint: UInt64 = 5_737_317_137_957_118_336
    public let initial = SwitchProps()

    public init() {}

    public func set(_ props: SwitchProps, id: UInt16, value: PropValue) throws -> SwitchProps {
        var copy = props
        switch id {
        case 1: copy.checked = try value.boolValue()
        case 2: copy.disabled = try value.boolValue()
        case 3: copy.label = try value.stringValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: SwitchProps, id: UInt16) throws -> SwitchProps {
        var copy = props
        switch id {
        case 1: copy.checked = initial.checked
        case 2: copy.disabled = initial.disabled
        case 3: copy.label = initial.label
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onChange(checked: Bool) -> EventPayload {
        EventPayload.unchecked(event: onChangeEvent, fields: [1: .bool(checked)])
    }
}

public struct TabsProps: Equatable, Hashable, Sendable {
    public var selected: String
    public var labels: String

    public init(selected: String = "", labels: String = "") {
        self.selected = selected
        self.labels = labels
    }
}

public struct TabsCodec: ComponentCodec {
    public static let shared = TabsCodec()
    public static let onSelectEvent: UInt8 = 1

    public let name = "@perigee/tabs"
    public let version = "1.0"
    public let fingerprint: UInt64 = 8_301_830_102_960_475_497
    public let initial = TabsProps()

    public init() {}

    public func set(_ props: TabsProps, id: UInt16, value: PropValue) throws -> TabsProps {
        var copy = props
        switch id {
        case 1: copy.selected = try value.stringValue()
        case 2: copy.labels = try value.stringValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: TabsProps, id: UInt16) throws -> TabsProps {
        var copy = props
        switch id {
        case 1: copy.selected = initial.selected
        case 2: copy.labels = initial.labels
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onSelect(tab: String) -> EventPayload {
        EventPayload.unchecked(event: onSelectEvent, fields: [1: .string(tab)])
    }
}

public enum TextComponentRole: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case body = 0
    case title = 1
}

public enum TextAlign: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case start = 0
    case center = 1
    case end = 2
    case justify = 3
}

public enum TextComponentDirection: UInt16, CaseIterable, Equatable, Hashable, Sendable {
    case content = 0
    case ltr = 1
    case rtl = 2
}

public struct TextProps: Equatable, Hashable, Sendable {
    public var text: RichText
    public var role: TextComponentRole
    public var size: Double?
    public var weight: Int32?
    public var tracking: Double?
    public var leading: Double?
    public var color: ColorValue?
    public var align: TextAlign
    public var direction: TextComponentDirection
    public var maxLines: Int32?
    public var ellipsis: Bool

    public init(
        text: RichText = RichText(""),
        role: TextComponentRole = .body,
        size: Double? = nil,
        weight: Int32? = nil,
        tracking: Double? = nil,
        leading: Double? = nil,
        color: ColorValue? = nil,
        align: TextAlign = .start,
        direction: TextComponentDirection = .content,
        maxLines: Int32? = nil,
        ellipsis: Bool = true
    ) {
        self.text = text
        self.role = role
        self.size = size
        self.weight = weight
        self.tracking = tracking
        self.leading = leading
        self.color = color
        self.align = align
        self.direction = direction
        self.maxLines = maxLines
        self.ellipsis = ellipsis
    }

    public var textStyle: TextStyle {
        TextStyle(
            role: role == .title ? .title : .body,
            size: size,
            weight: weight.map { UInt16(clamping: $0) },
            tracking: tracking,
            leading: leading,
            direction: {
                switch direction {
                case .content: return .content
                case .ltr: return .ltr
                case .rtl: return .rtl
                }
            }()
        )
    }
}

public struct TextCodec: ComponentCodec {
    public static let shared = TextCodec()

    public let name = "@perigee/text"
    public let version = "1.0"
    public let fingerprint: UInt64 = 4_942_802_951_804_326_576
    public let initial = TextProps()

    public init() {}

    public func set(_ props: TextProps, id: UInt16, value: PropValue) throws -> TextProps {
        var copy = props
        switch id {
        case 1: copy.text = try value.textValue()
        case 2: copy.role = try value.choiceValue(TextComponentRole.allCases)
        case 3: copy.size = try value.numberValue()
        case 4: copy.weight = try value.intValue()
        case 5: copy.tracking = try value.numberValue()
        case 6: copy.leading = try value.numberValue()
        case 7: copy.color = try value.colorValue()
        case 8: copy.align = try value.choiceValue(TextAlign.allCases)
        case 9: copy.direction = try value.choiceValue(TextComponentDirection.allCases)
        case 10: copy.maxLines = try value.intValue()
        case 11: copy.ellipsis = try value.boolValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: TextProps, id: UInt16) throws -> TextProps {
        var copy = props
        switch id {
        case 1: copy.text = initial.text
        case 2: copy.role = initial.role
        case 3: copy.size = initial.size
        case 4: copy.weight = initial.weight
        case 5: copy.tracking = initial.tracking
        case 6: copy.leading = initial.leading
        case 7: copy.color = initial.color
        case 8: copy.align = initial.align
        case 9: copy.direction = initial.direction
        case 10: copy.maxLines = initial.maxLines
        case 11: copy.ellipsis = initial.ellipsis
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }
}

public struct TextInputProps: Equatable, Hashable, Sendable {
    public var value: String
    public var placeholder: String?
    public var disabled: Bool
    public var multiline: Bool
    public var secure: Bool
    public var editSeq: Int32

    public init(
        value: String = "",
        placeholder: String? = nil,
        disabled: Bool = false,
        multiline: Bool = false,
        secure: Bool = false,
        editSeq: Int32 = 0
    ) {
        self.value = value
        self.placeholder = placeholder
        self.disabled = disabled
        self.multiline = multiline
        self.secure = secure
        self.editSeq = editSeq
    }
}

public struct TextInputCodec: ComponentCodec {
    public static let shared = TextInputCodec()
    public static let onEditEvent: UInt8 = 1
    public static let onSubmitEvent: UInt8 = 2

    public let name = "@perigee/text-input"
    public let version = "1.0"
    public let fingerprint: UInt64 = 619_947_498_371_286_645
    public let initial = TextInputProps()

    public init() {}

    public func set(_ props: TextInputProps, id: UInt16, value: PropValue) throws -> TextInputProps {
        var copy = props
        switch id {
        case 1: copy.value = try value.stringValue()
        case 2: copy.placeholder = try value.stringValue()
        case 3: copy.disabled = try value.boolValue()
        case 4: copy.multiline = try value.boolValue()
        case 5: copy.secure = try value.boolValue()
        case 6: copy.editSeq = try value.intValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: TextInputProps, id: UInt16) throws -> TextInputProps {
        var copy = props
        switch id {
        case 1: copy.value = initial.value
        case 2: copy.placeholder = initial.placeholder
        case 3: copy.disabled = initial.disabled
        case 4: copy.multiline = initial.multiline
        case 5: copy.secure = initial.secure
        case 6: copy.editSeq = initial.editSeq
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onEdit(
        text: String,
        seq: Int32,
        selectionStart: Int32,
        selectionEnd: Int32
    ) -> EventPayload {
        EventPayload.unchecked(event: onEditEvent, fields: [
            1: .string(text),
            2: .whole(seq),
            3: .whole(selectionStart),
            4: .whole(selectionEnd),
        ])
    }

    public static func onSubmit(text: String) -> EventPayload {
        EventPayload.unchecked(event: onSubmitEvent, fields: [1: .string(text)])
    }
}

public struct ViewProps: Equatable, Hashable, Sendable {
    public var disabled: Bool

    public init(disabled: Bool = false) {
        self.disabled = disabled
    }
}

public struct ViewCodec: ComponentCodec {
    public static let shared = ViewCodec()
    public static let onPressEvent: UInt8 = 1

    public let name = "@perigee/view"
    public let version = "1.0"
    public let fingerprint: UInt64 = 6_586_229_416_580_471_127
    public let initial = ViewProps()

    public init() {}

    public func set(_ props: ViewProps, id: UInt16, value: PropValue) throws -> ViewProps {
        var copy = props
        switch id {
        case 1: copy.disabled = try value.boolValue()
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public func reset(_ props: ViewProps, id: UInt16) throws -> ViewProps {
        var copy = props
        switch id {
        case 1: copy.disabled = initial.disabled
        default: throw SchemaError.unknownProp(component: name, id: id)
        }
        return copy
    }

    public static func onPress() -> EventPayload {
        EventPayload.unchecked(event: onPressEvent)
    }
}
