#if canImport(UIKit)
import CoreGraphics
import Foundation
import PerigeeAPI
import UIKit

/// Built-in UIKit plugin providing all 13 standard controls with VoiceOver accessibility,
/// TextKit 2 layout reuse, direct Taffy framing, and Liquid Glass chrome on iOS 26+.
public final class BuiltinsUIKitPlugin: UIKitPerigeePlugin {
    public static let design: String = "@perigee/uikit"

    public let id: String = "@perigee/builtins-uikit"

    public init() {}

    public func register(registrar: UIKitPlatformRegistrar) {
        registrar.component(ViewUIKitBinding())
        registrar.component(TextUIKitBinding())
        registrar.component(ButtonUIKitBinding())
        registrar.component(ScrollUIKitBinding())
        registrar.component(ImageUIKitBinding())
        registrar.component(SwitchUIKitBinding())
        registrar.component(SliderUIKitBinding())
        registrar.component(TextInputUIKitBinding())
        registrar.component(ListUIKitBinding())
        registrar.component(StackUIKitBinding())
        registrar.component(ScreenUIKitBinding())
        registrar.component(TabsUIKitBinding())
        registrar.component(SheetUIKitBinding())
    }
}

// MARK: - 1. View

public final class PerigeeContainerView: UIView {
    private var tapRecognizer: UITapGestureRecognizer?
    var onTap: (() -> Void)? {
        didSet {
            if onTap != nil && tapRecognizer == nil {
                let recognizer = UITapGestureRecognizer(target: self, action: #selector(handleTap))
                addGestureRecognizer(recognizer)
                tapRecognizer = recognizer
            } else if onTap == nil, let recognizer = tapRecognizer {
                removeGestureRecognizer(recognizer)
                tapRecognizer = nil
            }
        }
    }

    @objc private func handleTap() {
        onTap?()
    }
}

public final class ViewUIKitBinding: UIKitComponentBinding {
    public let codec = ViewCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "press"]

    public init(id: String = "@perigee/uikit-view", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ViewProps>) -> UIView {
        PerigeeContainerView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ViewProps>) {
        guard let container = view as? PerigeeContainerView else { return }
        let emitter = scope.emitter
        let pressable = emitter.handles(ViewEvents.onPress) && !scope.props.disabled
        container.isUserInteractionEnabled = !scope.props.disabled
        container.onTap = pressable ? { emitter.emit(ViewCodec.onPress()) } : nil

        var defaultTraits: UIAccessibilityTraits = []
        if emitter.handles(ViewEvents.onPress) {
            defaultTraits.insert(.button)
        }
        if scope.props.disabled {
            defaultTraits.insert(.notEnabled)
        }
        SharedViewStyle.applyAccessibility(
            to: container,
            shared: scope.shared,
            node: scope.node,
            defaultTraits: defaultTraits
        )
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ViewProps>) {
        // SharedViewStyle.applyAppearanceOnly already updated colors without layout.
        view.setNeedsDisplay()
    }
}

// MARK: - 2. Text (TextKit 2 layout reuse, zero relayout on color-only switch)

public extension TextProps {
    var textStyle: PerigeeAPI.TextStyle {
        PerigeeAPI.TextStyle(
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

public final class PerigeeTextView: UIView {
    public private(set) var layoutPassCount: Int = 0
    public private(set) var displayInvalidateCount: Int = 0
    public private(set) var cachedLayout: CachedTextLayout?
    public private(set) var defaultColor: UIColor = .label
    public private(set) var spanColors: [UIColor?] = []

    private var lastProps: TextProps?
    private var lastSurroundings: UIKitSurroundings?
    private var lastWidthPx: Int32 = 0

    public override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        contentMode = .redraw
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        layoutPassCount += 1
    }

    public override func setNeedsLayout() {
        super.setNeedsLayout()
    }

    public func resetDiagnostics() {
        layoutPassCount = 0
        displayInvalidateCount = 0
    }

    func update(props: TextProps, theme: UIKitTheme, surroundings: UIKitSurroundings?, widthPx: Int32) {
        lastProps = props
        lastSurroundings = surroundings
        lastWidthPx = widthPx
        updateColors(props: props, theme: theme)
        resolveCachedLayout(props: props, surroundings: surroundings, widthPx: widthPx)
        displayInvalidateCount += 1
        setNeedsDisplay()
    }

    /// Paint-only update: updates colors and calls `setNeedsDisplay()` without touching layout or re-measuring.
    func updateAppearanceOnly(props: TextProps, theme: UIKitTheme) {
        updateColors(props: props, theme: theme)
        displayInvalidateCount += 1
        setNeedsDisplay()
    }

    private func updateColors(props: TextProps, theme: UIKitTheme) {
        let baseColor = props.color ?? .role(.surface, .ink)
        defaultColor = theme.resolve(baseColor)
        spanColors = props.text.spans.map { span in
            span.color.map { theme.resolve($0) }
        }
    }

    private func resolveCachedLayout(props: TextProps, surroundings: UIKitSurroundings?, widthPx: Int32) {
        guard let port = surroundings?.textPort else {
            cachedLayout = nil
            return
        }
        let env = surroundings?.environment
        let metricSpans = props.text.spans.map {
            MetricSpan(text: $0.text, size: $0.size, weight: $0.weight, italic: $0.italic)
        }
        cachedLayout = port.layoutForDrawing(
            spans: metricSpans,
            style: props.textStyle,
            ellipsis: props.ellipsis,
            maxLines: props.maxLines,
            density: Double(env?.density ?? 1.0),
            fontScale: Double(env?.fontScale ?? 1.0),
            fontRevision: env?.fontRevision ?? 0,
            locale: env?.locale ?? "en",
            rtl: env?.rtl ?? false,
            widthPx: max(1, widthPx),
            align: props.align
        )
    }

    public override func draw(_ rect: CGRect) {
        guard let context = UIGraphicsGetCurrentContext() else { return }
        if cachedLayout == nil, let props = lastProps, let surroundings = lastSurroundings {
            resolveCachedLayout(props: props, surroundings: surroundings, widthPx: lastWidthPx)
        }
        cachedLayout?.draw(in: context, defaultColor: defaultColor, spanColors: spanColors)
    }
}

public final class TextUIKitBinding: UIKitComponentBinding {
    public let codec = TextCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name"]

    public init(id: String = "@perigee/uikit-text", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<TextProps>) -> UIView {
        PerigeeTextView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<TextProps>) {
        guard let textView = view as? PerigeeTextView else { return }
        textView.update(
            props: scope.props,
            theme: scope.theme,
            surroundings: scope.surroundings,
            widthPx: scope.rect.width
        )
        var traits: UIAccessibilityTraits = [.staticText]
        if scope.props.role == .title {
            traits.insert(.header)
        }
        SharedViewStyle.applyAccessibility(
            to: textView,
            shared: scope.shared,
            node: scope.node,
            defaultLabel: scope.props.text.plain,
            defaultTraits: traits
        )
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<TextProps>) {
        guard let textView = view as? PerigeeTextView else { return }
        textView.updateAppearanceOnly(props: scope.props, theme: scope.theme)
    }
}

// MARK: - 3. Button (UIButton.Configuration + Liquid Glass on iOS 26+ + 44pt min hit target)

public final class PerigeeButtonView: UIButton {
    public static let minHitTargetPt: CGFloat = 44.0

    public let glassBackdrop: UIVisualEffectView
    private var pressHandler: (() -> Void)?
    private var isRetro: Bool

    public init(retro: Bool = false) {
        self.isRetro = retro
        self.glassBackdrop = UIVisualEffectView(effect: nil)
        super.init(frame: .zero)
        glassBackdrop.isUserInteractionEnabled = false
        insertSubview(glassBackdrop, at: 0)
        addTarget(self, action: #selector(handleTouchUpInside), for: .touchUpInside)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        glassBackdrop.frame = bounds
    }

    /// Expands hit testing to at least 44×44 pt per Apple HIG even when visual bounds are smaller.
    public override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        let dx = max(0, (Self.minHitTargetPt - bounds.width) / 2)
        let dy = max(0, (Self.minHitTargetPt - bounds.height) / 2)
        let expanded = bounds.insetBy(dx: -dx, dy: -dy)
        return expanded.contains(point)
    }

    func configure(props: ButtonProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        isEnabled = !props.disabled
        pressHandler = {
            if !props.disabled {
                emitter.emit(ButtonCodec.onPress())
            }
        }

        let role: ColorRole = props.destructive ? .critical : .accent
        let fill = theme.resolve(role, .fill)
        let ink = theme.resolve(role, .ink)

        var config: UIButton.Configuration
        if isRetro {
            config = .bordered()
            config.cornerStyle = .fixed
            config.background.cornerRadius = 2
            config.background.strokeColor = theme.palette.surfaceInk
            config.background.strokeWidth = 2
            config.baseBackgroundColor = props.variant == .plain ? .clear : fill
            config.baseForegroundColor = props.variant == .plain ? fill : ink
            glassBackdrop.isHidden = true
        } else {
            switch props.variant {
            case .filled:
                config = .filled()
                config.baseBackgroundColor = fill
                config.baseForegroundColor = ink
                glassBackdrop.isHidden = true
            case .tonal:
                config = .tinted()
                let tintBg = props.destructive ? theme.palette.criticalTonal : theme.palette.tonal
                let tintFg = props.destructive ? theme.palette.criticalTonalInk : theme.palette.tonalInk
                config.baseBackgroundColor = PerigeeGlass.isLiquidGlassAvailable ? .clear : tintBg
                config.baseForegroundColor = tintFg
                glassBackdrop.isHidden = false
                PerigeeGlass.applyBackdrop(
                    to: glassBackdrop,
                    style: .regular,
                    interactive: !props.disabled,
                    tintColor: fill.withAlphaComponent(0.22),
                    cornerRadius: 12
                )
            case .outlined:
                config = .bordered()
                config.baseBackgroundColor = .clear
                config.baseForegroundColor = fill
                config.background.strokeColor = theme.palette.outline
                config.background.strokeWidth = 1
                glassBackdrop.isHidden = true
            case .plain:
                config = .plain()
                config.baseForegroundColor = fill
                glassBackdrop.isHidden = true
            }
        }
        config.title = props.label
        configuration = config

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
    }

    /// Triggers the button's press handler directly (useful in hostless XCTest environments where `UIApp` is nil).
    public func triggerPress() {
        guard isEnabled else { return }
        handleTouchUpInside()
    }

    @objc private func handleTouchUpInside() {
        pressHandler?()
    }
}

public final class ButtonUIKitBinding: UIKitComponentBinding {
    public let codec = ButtonCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "press"]
    public let variants = ["filled", "tonal", "outlined", "plain"]
    public let metrics: [String: ControlMetrics]
    private let retro: Bool

    public static let defaultMetrics: [String: ControlMetrics] = [
        "button.filled": ControlMetrics(inset: Edges(start: 16, top: 10, end: 16, bottom: 10), minWidth: 58, minHeight: 44),
        "button.tonal": ControlMetrics(inset: Edges(start: 16, top: 10, end: 16, bottom: 10), minWidth: 58, minHeight: 44),
        "button.outlined": ControlMetrics(inset: Edges(start: 16, top: 10, end: 16, bottom: 10), minWidth: 58, minHeight: 44),
        "button.plain": ControlMetrics(inset: Edges(start: 12, top: 10, end: 12, bottom: 10), minWidth: 44, minHeight: 44),
    ]

    public init(
        id: String = "@perigee/uikit-button",
        design: String = BuiltinsUIKitPlugin.design,
        retro: Bool = false,
        metrics: [String: ControlMetrics] = ButtonUIKitBinding.defaultMetrics
    ) {
        self.id = id
        self.design = design
        self.retro = retro
        self.metrics = metrics
    }

    public func makeView(scope: UIKitNodeScope<ButtonProps>) -> UIView {
        PerigeeButtonView(retro: retro)
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ButtonProps>) {
        guard let button = view as? PerigeeButtonView else { return }
        button.configure(
            props: scope.props,
            theme: scope.theme,
            emitter: scope.emitter,
            shared: scope.shared,
            node: scope.node
        )
    }
}

// MARK: - 4. Scroll (UIScrollView with contentSize from Taffy Place.content)

public final class ScrollUIKitBinding: UIKitComponentBinding {
    public let codec = ScrollCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["scroll"]

    public init(id: String = "@perigee/uikit-scroll", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ScrollProps>) -> UIView {
        let scroll = UIScrollView()
        scroll.alwaysBounceVertical = scope.props.axis == .vertical
        scroll.alwaysBounceHorizontal = scope.props.axis == .horizontal
        return scroll
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ScrollProps>) {
        guard let scroll = view as? UIScrollView else { return }
        let scale = scope.surroundings?.scale ?? 1.0
        scroll.alwaysBounceVertical = scope.props.axis == .vertical
        scroll.alwaysBounceHorizontal = scope.props.axis == .horizontal
        if let content = scope.contentSize {
            scroll.contentSize = CGSize(
                width: CGFloat(content.width) / scale,
                height: CGFloat(content.height) / scale
            )
        } else {
            scroll.contentSize = CGSize(
                width: CGFloat(scope.rect.width) / scale,
                height: CGFloat(scope.rect.height) / scale
            )
        }
        SharedViewStyle.applyAccessibility(to: scroll, shared: scope.shared, node: scope.node)
    }
}

// MARK: - 5. Image (UIImageView with fit/tint)

public final class ImageUIKitBinding: UIKitComponentBinding {
    public let codec = ImageCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name"]
    public let metrics: [String: ControlMetrics] = [
        "image": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 24, minHeight: 24),
    ]

    public init(id: String = "@perigee/uikit-image", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ImageProps>) -> UIView {
        let iv = UIImageView()
        iv.clipsToBounds = true
        return iv
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ImageProps>) {
        guard let imageView = view as? UIImageView else { return }
        switch scope.props.fit {
        case .contain: imageView.contentMode = .scaleAspectFit
        case .cover: imageView.contentMode = .scaleAspectFill
        case .fill: imageView.contentMode = .scaleToFill
        case .none: imageView.contentMode = .center
        }
        if !scope.props.source.isEmpty {
            let loaded = UIImage(systemName: scope.props.source) ?? UIImage(named: scope.props.source)
            if scope.props.tint != nil {
                imageView.image = loaded?.withRenderingMode(.alwaysTemplate)
            } else {
                imageView.image = loaded
            }
        } else {
            imageView.image = nil
        }
        if let tint = scope.props.tint {
            imageView.tintColor = scope.theme.resolve(tint)
        } else {
            imageView.tintColor = nil
        }
        SharedViewStyle.applyAccessibility(
            to: imageView,
            shared: scope.shared,
            node: scope.node,
            defaultLabel: scope.props.alt,
            defaultTraits: [.image]
        )
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ImageProps>) {
        guard let imageView = view as? UIImageView else { return }
        if let tint = scope.props.tint {
            imageView.tintColor = scope.theme.resolve(tint)
        }
        imageView.setNeedsDisplay()
    }
}

// MARK: - 6. Switch (UISwitch)

public final class PerigeeSwitchView: UISwitch {
    private var changeHandler: ((Bool) -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addTarget(self, action: #selector(handleValueChanged), for: .valueChanged)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: SwitchProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        isEnabled = !props.disabled
        if isOn != props.checked {
            setOn(props.checked, animated: false)
        }
        onTintColor = theme.resolve(.accent, .fill)
        changeHandler = { checked in
            emitter.emit(SwitchCodec.onChange(checked: checked))
        }
        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
        accessibilityValue = props.checked ? "1" : "0"
    }

    @objc private func handleValueChanged() {
        changeHandler?(isOn)
    }
}

public final class SwitchUIKitBinding: UIKitComponentBinding {
    public let codec = SwitchCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "checked", "disabled", "focus", "keyboard", "toggle"]
    public let metrics: [String: ControlMetrics] = [
        "switch": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 51, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-switch", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<SwitchProps>) -> UIView {
        PerigeeSwitchView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<SwitchProps>) {
        guard let sw = view as? PerigeeSwitchView else { return }
        sw.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
}

// MARK: - 7. Slider (UISlider)

public final class PerigeeSliderView: UISlider {
    private var step: Double?
    private var changeHandler: ((Double) -> Void)?
    private var commitHandler: ((Double) -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addTarget(self, action: #selector(handleChanged), for: .valueChanged)
        addTarget(self, action: #selector(handleCommit), for: [.touchUpInside, .touchUpOutside, .touchCancel])
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: SliderProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        isEnabled = !props.disabled
        minimumValue = Float(props.min)
        maximumValue = Float(max(props.min, props.max))
        step = props.step
        let clamped = Float(max(props.min, min(props.max, props.value)))
        if value != clamped {
            value = clamped
        }
        minimumTrackTintColor = theme.resolve(.accent, .fill)
        changeHandler = { v in emitter.emit(SliderCodec.onChange(value: v)) }
        commitHandler = { v in emitter.emit(SliderCodec.onCommit(value: v)) }

        var traits: UIAccessibilityTraits = [.adjustable]
        if props.disabled { traits.insert(.notEnabled) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultTraits: traits
        )
    }

    private func snappedValue() -> Double {
        let raw = Double(value)
        guard let step, step > 0 else { return raw }
        let minVal = Double(minimumValue)
        let steps = ((raw - minVal) / step).rounded()
        let snapped = max(minVal, min(Double(maximumValue), minVal + steps * step))
        return snapped
    }

    @objc private func handleChanged() {
        let v = snappedValue()
        value = Float(v)
        changeHandler?(v)
    }

    @objc private func handleCommit() {
        let v = snappedValue()
        value = Float(v)
        commitHandler?(v)
    }
}

public final class SliderUIKitBinding: UIKitComponentBinding {
    public let codec = SliderCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "adjustable", "disabled", "focus", "keyboard"]
    public let metrics: [String: ControlMetrics] = [
        "slider": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 120, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-slider", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<SliderProps>) -> UIView {
        PerigeeSliderView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<SliderProps>) {
        guard let slider = view as? PerigeeSliderView else { return }
        slider.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
}

// MARK: - 8. TextInput (UITextField with markedTextRange IME deferral, editSeq guard, UTF-16 clamping, reportSize)

public final class PerigeeTextInputView: UITextField, UITextFieldDelegate {
    public private(set) var localEditSeq: Int32 = 0
    private var pendingPropValue: String?
    private var emitter: UIKitEmitter?
    private var reportSizeCallback: ((Int32, Int32) -> Void)?
    private var scale: CGFloat = 1.0
    private var lastReportedPx: (Int32, Int32) = (0, 0)

    public override init(frame: CGRect) {
        super.init(frame: frame)
        delegate = self
        borderStyle = .roundedRect
        addTarget(self, action: #selector(handleEditingChanged), for: .editingChanged)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(
        props: TextInputProps,
        theme: UIKitTheme,
        scope: UIKitNodeScope<TextInputProps>
    ) {
        self.emitter = scope.emitter
        self.scale = scope.surroundings?.scale ?? 1.0
        self.reportSizeCallback = { widthPx, heightPx in
            scope.reportSize(widthPx: widthPx, heightPx: heightPx)
        }

        isEnabled = !props.disabled
        placeholder = props.placeholder
        isSecureTextEntry = props.secure
        textColor = theme.resolve(.surface, .ink)
        tintColor = theme.resolve(.accent, .fill)

        // Guard against clobbering uncommitted local edits or active IME composition (`markedTextRange`).
        if props.editSeq >= localEditSeq {
            if markedTextRange != nil {
                pendingPropValue = props.value
            } else {
                pendingPropValue = nil
                if text != props.value {
                    text = props.value
                }
            }
        }

        var traits: UIAccessibilityTraits = []
        if props.disabled { traits.insert(.notEnabled) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: scope.shared,
            node: scope.node,
            defaultLabel: props.placeholder,
            defaultTraits: traits
        )

        reportIntrinsicSizeIfNeeded()
    }

    func resetEditState() {
        localEditSeq = 0
        pendingPropValue = nil
    }

    public func reportIntrinsicSizeIfNeeded() {
        let fitting = sizeThatFits(CGSize(width: max(bounds.width, 120), height: CGFloat.greatestFiniteMagnitude))
        let wPx = Int32(ceil(max(44, fitting.width) * scale))
        let hPx = Int32(ceil(max(44, fitting.height) * scale))
        if lastReportedPx != (wPx, hPx) {
            lastReportedPx = (wPx, hPx)
            reportSizeCallback?(wPx, hPx)
        }
    }

    /// Clamps a UTF-16 selection offset safely within `[0, text.utf16.count]`.
    public static func clampUTF16(_ offset: Int, in text: String) -> Int32 {
        Int32(max(0, min(offset, text.utf16.count)))
    }

    @objc private func handleEditingChanged() {
        // Defer emitting/applying while IME composition is active.
        guard markedTextRange == nil else { return }
        if let deferred = pendingPropValue, deferred == text {
            pendingPropValue = nil
        }
        let current = text ?? ""
        localEditSeq += 1

        let startUTF16: Int32
        let endUTF16: Int32
        if let selectedRange = selectedTextRange {
            let s = offset(from: beginningOfDocument, to: selectedRange.start)
            let e = offset(from: beginningOfDocument, to: selectedRange.end)
            startUTF16 = Self.clampUTF16(s, in: current)
            endUTF16 = Self.clampUTF16(e, in: current)
        } else {
            let end = Int32(current.utf16.count)
            startUTF16 = end
            endUTF16 = end
        }
        emitter?.emit(TextInputCodec.onEdit(
            text: current,
            seq: localEditSeq,
            selectionStart: startUTF16,
            selectionEnd: endUTF16
        ))
        reportIntrinsicSizeIfNeeded()
    }

    public func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        emitter?.emit(TextInputCodec.onSubmit(text: text ?? ""))
        return true
    }
}

public final class TextInputUIKitBinding: UIKitComponentBinding {
    public let codec = TextInputCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "editable", "focus", "ime", "keyboard"]

    public init(id: String = "@perigee/uikit-text-input", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<TextInputProps>) -> UIView {
        PerigeeTextInputView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<TextInputProps>) {
        guard let input = view as? PerigeeTextInputView else { return }
        input.configure(props: scope.props, theme: scope.theme, scope: scope)
    }

    public func reset(scope: UIKitNodeScope<TextInputProps>) {
        if let input = scope.node.view as? PerigeeTextInputView {
            input.resetEditState()
        }
    }
}

// MARK: - 9. List (Virtualized UIScrollView emitting onViewport)

public final class PerigeeListView: UIScrollView, UIScrollViewDelegate {
    private var emitter: UIKitEmitter?
    private var currentProps = ListProps()
    private var scale: CGFloat = 1.0
    private var lastOffset: CGFloat = 0
    private var lastTimestamp: TimeInterval = 0

    public override init(frame: CGRect) {
        super.init(frame: frame)
        delegate = self
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: ListProps, scope: UIKitNodeScope<ListProps>) {
        self.currentProps = props
        self.emitter = scope.emitter
        self.scale = scope.surroundings?.scale ?? 1.0
        alwaysBounceVertical = props.axis == .vertical
        alwaysBounceHorizontal = props.axis == .horizontal

        let viewportW = CGFloat(scope.rect.width) / scale
        let viewportH = CGFloat(scope.rect.height) / scale
        if let extent = props.contentExtent {
            if props.axis == .vertical {
                contentSize = CGSize(width: viewportW, height: max(viewportH, CGFloat(extent)))
            } else {
                contentSize = CGSize(width: max(viewportW, CGFloat(extent)), height: viewportH)
            }
        } else if let content = scope.contentSize {
            contentSize = CGSize(width: CGFloat(content.width) / scale, height: CGFloat(content.height) / scale)
        }
        SharedViewStyle.applyAccessibility(to: self, shared: scope.shared, node: scope.node)
    }

    public func scrollViewDidScroll(_ scrollView: UIScrollView) {
        emitViewport()
    }

    public func emitViewport() {
        let now = ProcessInfo.processInfo.systemUptime
        let mainOffset = currentProps.axis == .vertical ? contentOffset.y : contentOffset.x
        let mainExtent = currentProps.axis == .vertical ? bounds.height : bounds.width
        let crossExtent = currentProps.axis == .vertical ? bounds.width : bounds.height
        let dt = max(0.001, now - lastTimestamp)
        let velocity = lastTimestamp > 0 ? Double((mainOffset - lastOffset) / CGFloat(dt)) : 0.0
        lastOffset = mainOffset
        lastTimestamp = now

        emitter?.emit(ListCodec.onViewport(
            topPx: Int32(round(mainOffset * scale)),
            heightPx: Int32(round(mainExtent * scale)),
            velocity: velocity,
            density: Double(scale),
            overscan: currentProps.overscan,
            scrollRevision: currentProps.scrollRevision,
            crossPx: Int32(round(crossExtent * scale))
        ))
    }
}

public final class ListUIKitBinding: UIKitComponentBinding {
    public let codec = ListCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["scroll", "virtualized"]

    public init(id: String = "@perigee/uikit-list", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ListProps>) -> UIView {
        PerigeeListView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ListProps>) {
        guard let list = view as? PerigeeListView else { return }
        list.configure(props: scope.props, scope: scope)
    }
}
#endif
