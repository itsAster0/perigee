#if canImport(UIKit)
import CoreGraphics
import Foundation
import ImageIO
import PerigeeAPI
import UIKit

/// Built-in UIKit plugin providing all 31 standard controls with VoiceOver accessibility,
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
        registrar.component(SegmentedUIKitBinding())
        registrar.component(ProgressUIKitBinding())
        registrar.component(LoadingIndicatorUIKitBinding())
        registrar.component(FloatingToolbarUIKitBinding())
        registrar.component(SplitButtonUIKitBinding())
        registrar.component(FabUIKitBinding())
        registrar.component(IconUIKitBinding())
        registrar.component(IconButtonUIKitBinding())
        registrar.component(CheckboxUIKitBinding())
        registrar.component(RadioUIKitBinding())
        registrar.component(ChipUIKitBinding())
        registrar.component(DialogUIKitBinding())
        registrar.component(SnackbarUIKitBinding())
        registrar.component(SearchBarUIKitBinding())
        registrar.component(MenuUIKitBinding())
        registrar.component(PickerUIKitBinding())
        registrar.component(NavRailUIKitBinding())
        registrar.component(PagerUIKitBinding())
        registrar.component(AppBarUIKitBinding())
        registrar.component(ButtonGroupUIKitBinding())
        registrar.component(FabMenuUIKitBinding())
        registrar.component(PdfUIKitBinding())
        registrar.component(WebUIKitBinding())
        registrar.component(CanvasUIKitBinding())
        registrar.component(OverlayUIKitBinding())
        registrar.component(CardUIKitBinding())
        registrar.component(BadgeUIKitBinding())
        registrar.component(DividerUIKitBinding())
        registrar.component(ListItemUIKitBinding())
        registrar.component(TooltipUIKitBinding())
        registrar.component(NavigationDrawerUIKitBinding())
        registrar.component(BottomAppBarUIKitBinding())
        registrar.component(CarouselUIKitBinding())
    }
}

// MARK: - 1. View

public final class PerigeeContainerView: UIView {
    private var tapRecognizer: UITapGestureRecognizer?
    private var longPressRecognizer: UILongPressGestureRecognizer?
    var handlesPressAccessibility: Bool = false
    var accessibilityRoleIsNone: Bool = false
    var hasExplicitAccessibilityState: Bool = false
    var currentShared: SharedProps = SharedProps()
    var currentTheme: UIKitTheme = UIKitTheme(palette: .defaultLight)
    var currentDisplayScale: CGFloat = 1.0
    var handlesPressIn: Bool = false
    var handlesPressOut: Bool = false
    var handlesPointer: Bool = false
    var handlesLayout: Bool = false
    var focusableNode: Bool = false
    private var lastReportedLayoutRect: CGRect? = nil
    private var lastReportedAttachment: UInt64 = 0
    private var isTouchPressed: Bool = false

    var pressEmitter: UIKitEmitter? {
        didSet { syncRecognizers() }
    }
    var eventEmitter: UIKitEmitter? {
        didSet { syncRecognizers() }
    }
    var onTap: (() -> Void)? {
        didSet { syncRecognizers() }
    }

    internal func resetForRecycle() {
        for sub in subviews {
            sub.removeFromSuperview()
        }
        pressEmitter = nil
        eventEmitter = nil
        onTap = nil
        handlesPressAccessibility = false
        accessibilityRoleIsNone = false
        hasExplicitAccessibilityState = false
        handlesPressIn = false
        handlesPressOut = false
        handlesPointer = false
        handlesLayout = false
        focusableNode = false
        lastReportedLayoutRect = nil
        lastReportedAttachment = 0
        isTouchPressed = false
        currentDisplayScale = 1.0
        currentShared = SharedProps()
        isUserInteractionEnabled = true
        isHidden = false
        alpha = 1.0
        transform = .identity
        backgroundColor = nil
        layer.borderWidth = 0
        layer.borderColor = nil
        layer.cornerRadius = 0
        layer.shadowOpacity = 0
        layer.shadowRadius = 0
        layer.shadowOffset = .zero
        clipsToBounds = false
        isAccessibilityElement = false
        accessibilityLabel = nil
        accessibilityValue = nil
        accessibilityTraits = []
        accessibilityElementsHidden = false
        tag = 0
    }

    /// Fast path for `Op.bind`-only updates (e.g. keyed `For` rebind on bulk item edits).
    internal func tryUpdateEmitterOnly(_ emitter: UIKitEmitter) -> Bool {
        guard pressEmitter != nil, isUserInteractionEnabled, emitter.handles(ViewEvents.onPress) else {
            return false
        }
        if emitter.handles(ViewEvents.onLongPress) != (longPressRecognizer != nil) { return false }
        if emitter.handles(ViewEvents.onPressIn) != handlesPressIn { return false }
        if emitter.handles(ViewEvents.onPressOut) != handlesPressOut { return false }
        if emitter.handles(ViewEvents.onPointer) != handlesPointer { return false }
        if emitter.handles(ViewEvents.onLayout) != handlesLayout { return false }
        pressEmitter = emitter
        eventEmitter = emitter
        return true
    }

    private func syncRecognizers() {
        let active = pressEmitter != nil || onTap != nil
        if active && tapRecognizer == nil {
            let recognizer = UITapGestureRecognizer(target: self, action: #selector(handleTap))
            recognizer.cancelsTouchesInView = false
            addGestureRecognizer(recognizer)
            tapRecognizer = recognizer
        } else if !active, let recognizer = tapRecognizer {
            removeGestureRecognizer(recognizer)
            tapRecognizer = nil
        }

        let wantLongPress = eventEmitter?.handles(ViewEvents.onLongPress) == true
        if wantLongPress && longPressRecognizer == nil {
            let lp = UILongPressGestureRecognizer(target: self, action: #selector(handleLongPress(_:)))
            addGestureRecognizer(lp)
            longPressRecognizer = lp
        } else if !wantLongPress, let lp = longPressRecognizer {
            removeGestureRecognizer(lp)
            longPressRecognizer = nil
        }
    }

    internal func emitLayoutIfChanged(rect: CGRect, emitter: UIKitEmitter?, attachment: UInt64) {
        guard handlesLayout, let emitter else { return }
        if lastReportedLayoutRect != rect || lastReportedAttachment != attachment {
            lastReportedLayoutRect = rect
            lastReportedAttachment = attachment
            emitter.emit(
                ViewCodec.onLayout(
                    x: Double(rect.origin.x),
                    y: Double(rect.origin.y),
                    width: Double(rect.size.width),
                    height: Double(rect.size.height)
                )
            )
        }
    }

    internal func clearReportedLayout() {
        lastReportedLayoutRect = nil
        lastReportedAttachment = 0
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let size = UIKitMotion.layoutSize(of: self)
        if handlesLayout && (size.width > 0 || size.height > 0 || lastReportedLayoutRect != nil) {
            emitLayoutIfChanged(
                rect: CGRect(origin: frame.origin, size: size),
                emitter: eventEmitter,
                attachment: lastReportedAttachment
            )
        }
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { UIKitMotion.wake() }
    }

    private func setPressedVisual(_ pressed: Bool) {
        guard isTouchPressed != pressed else { return }
        isTouchPressed = pressed
        let hasPressedStyle = currentShared.pressedScale != nil
            || currentShared.pressedRadius != nil
            || currentShared.pressedOpacity != nil
            || currentShared.ripple
        guard hasPressedStyle else { return }

        let targetScale: CGFloat = pressed ? CGFloat(currentShared.pressedScale ?? 1.0) : 1.0
        let defaultRippleOpacity: Double = currentShared.ripple ? 0.85 : 1.0
        let targetOpacity: CGFloat = pressed ? CGFloat(currentShared.pressedOpacity ?? defaultRippleOpacity) : 1.0
        let motion = currentTheme.motion
        UIKitMotion.press(
            self,
            shared: currentShared,
            scheme: motion,
            displayScale: Double(currentDisplayScale),
            scale: Double(targetScale),
            opacity: Double(targetOpacity)
        )
        guard let pressedRadius = currentShared.pressedRadius else { return }
        let corner = SharedViewStyle.clampedCornerRadius(
            (pressed ? pressedRadius : currentShared.radius) * Double(currentDisplayScale),
            boundsSize: bounds.size
        )
        if window != nil && motion.animates {
            UIView.animate(
                withDuration: 0.22,
                delay: 0,
                usingSpringWithDamping: 0.72,
                initialSpringVelocity: 0,
                options: [.allowUserInteraction, .beginFromCurrentState]
            ) {
                self.layer.cornerRadius = corner
            }
        } else {
            layer.cornerRadius = corner
        }
    }

    public override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesBegan(touches, with: event)
        if handlesPressIn {
            eventEmitter?.emit(ViewCodec.onPressIn())
        }
        setPressedVisual(true)
        if handlesPointer, let pt = touches.first?.location(in: self) {
            eventEmitter?.emit(ViewCodec.onPointer(phase: .down, x: Double(pt.x), y: Double(pt.y)))
        }
    }

    public override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesMoved(touches, with: event)
        if handlesPointer, let pt = touches.first?.location(in: self) {
            eventEmitter?.emit(ViewCodec.onPointer(phase: .move, x: Double(pt.x), y: Double(pt.y)))
        }
    }

    public override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesEnded(touches, with: event)
        if handlesPressOut {
            eventEmitter?.emit(ViewCodec.onPressOut())
        }
        setPressedVisual(false)
        if handlesPointer, let pt = touches.first?.location(in: self) {
            eventEmitter?.emit(ViewCodec.onPointer(phase: .up, x: Double(pt.x), y: Double(pt.y)))
        }
    }

    public override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesCancelled(touches, with: event)
        if handlesPressOut {
            eventEmitter?.emit(ViewCodec.onPressOut())
        }
        setPressedVisual(false)
        if handlesPointer, let pt = touches.first?.location(in: self) {
            eventEmitter?.emit(ViewCodec.onPointer(phase: .cancel, x: Double(pt.x), y: Double(pt.y)))
        }
    }

    public override var canBecomeFocused: Bool {
        focusableNode && isUserInteractionEnabled
    }

    public override func didUpdateFocus(in context: UIFocusUpdateContext, with coordinator: UIFocusAnimationCoordinator) {
        super.didUpdateFocus(in: context, with: coordinator)
        if context.nextFocusedView === self {
            eventEmitter?.emit(ViewCodec.onFocus(focused: true))
        } else if context.previouslyFocusedView === self {
            eventEmitter?.emit(ViewCodec.onFocus(focused: false))
        }
    }

    @objc private func handleLongPress(_ recognizer: UILongPressGestureRecognizer) {
        if recognizer.state == .began {
            eventEmitter?.emit(ViewCodec.onLongPress())
        }
    }

    public override var isAccessibilityElement: Bool {
        get {
            if accessibilityElementsHidden || isHidden || alpha <= 0.01 {
                return false
            }
            if hasExplicitAccessibilityState {
                return super.isAccessibilityElement
            }
            if handlesPressAccessibility && !accessibilityRoleIsNone {
                return !Self.hasInteractiveDescendant(in: subviews)
                    && ((super.accessibilityLabel?.isEmpty == false) || derivedAccessibilityLabel() != nil)
            }
            return super.isAccessibilityElement
        }
        set {
            super.isAccessibilityElement = newValue
        }
    }

    public override var accessibilityLabel: String? {
        get {
            if let explicit = super.accessibilityLabel, !explicit.isEmpty {
                return explicit
            }
            if handlesPressAccessibility && !accessibilityRoleIsNone {
                return derivedAccessibilityLabel()
            }
            return nil
        }
        set {
            super.accessibilityLabel = newValue
        }
    }

    public override func accessibilityActivate() -> Bool {
        guard isUserInteractionEnabled else { return false }
        if let emitter = pressEmitter {
            emitter.emit(ViewCodec.onPress())
            return true
        }
        guard let onTap else { return false }
        onTap()
        return true
    }

    private func derivedAccessibilityLabel() -> String? {
        var parts: [String] = []
        Self.collectAccessibleText(in: subviews, into: &parts)
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }

    private static func collectAccessibleText(in views: [UIView], into parts: inout [String]) {
        for sub in views {
            guard !sub.isHidden, sub.alpha > 0.01, !sub.accessibilityElementsHidden else { continue }
            if let textView = sub as? PerigeeTextView {
                if let label = textView.accessibilityLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !label.isEmpty
                {
                    parts.append(label)
                }
                continue
            }
            if sub.isAccessibilityElement {
                if let label = sub.accessibilityLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !label.isEmpty
                {
                    parts.append(label)
                }
                continue
            }
            collectAccessibleText(in: sub.subviews, into: &parts)
        }
    }

    private static func hasInteractiveDescendant(in views: [UIView]) -> Bool {
        for sub in views {
            guard !sub.isHidden, sub.alpha > 0.01, !sub.accessibilityElementsHidden else { continue }
            if sub is UIControl { return true }
            if let container = sub as? PerigeeContainerView, container.handlesPressAccessibility { return true }
            if sub.isAccessibilityElement {
                let traits = sub.accessibilityTraits
                if traits.contains(.button) || traits.contains(.link) || traits.contains(.adjustable) {
                    return true
                }
            }
            if hasInteractiveDescendant(in: sub.subviews) { return true }
        }
        return false
    }

    @objc private func handleTap() {
        if let emitter = pressEmitter {
            emitter.emit(ViewCodec.onPress())
        } else {
            onTap?()
        }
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

    public var recycleLimit: Int { 32 }

    public func recycleView(_ view: UIView) -> Bool {
        guard let container = view as? PerigeeContainerView else { return false }
        container.resetForRecycle()
        return true
    }

    public func updateEmitter(_ view: UIView, scope: UIKitNodeScope<ViewProps>) -> Bool {
        (view as? PerigeeContainerView)?.tryUpdateEmitterOnly(scope.emitter) ?? false
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ViewProps>) {
        guard let container = view as? PerigeeContainerView else { return }
        let emitter = scope.emitter
        let handlesPress = emitter.handles(ViewEvents.onPress)
        let enabled = !scope.props.disabled
        let pressable = handlesPress && enabled
        if container.isUserInteractionEnabled != enabled {
            container.isUserInteractionEnabled = enabled
        }
        container.currentShared = scope.shared
        container.currentTheme = scope.theme
        container.currentDisplayScale = scope.surroundings?.displayScale ?? 1.0
        container.handlesPressIn = enabled && emitter.handles(ViewEvents.onPressIn)
        container.handlesPressOut = enabled && emitter.handles(ViewEvents.onPressOut)
        container.handlesPointer = enabled && emitter.handles(ViewEvents.onPointer)
        let wasHandlingLayout = container.handlesLayout
        container.handlesLayout = emitter.handles(ViewEvents.onLayout)
        if !container.handlesLayout || !wasHandlingLayout {
            container.clearReportedLayout()
        }
        container.focusableNode = scope.props.focusable || emitter.handles(ViewEvents.onFocus)
        container.eventEmitter = (enabled || container.handlesLayout) ? emitter : nil
        container.pressEmitter = pressable ? emitter : nil
        if container.handlesLayout && (scope.rect.width > 0 || scope.rect.height > 0) {
            let safeScale = max(1.0, scope.surroundings?.scale ?? 1.0)
            let resolved = CGRect(
                x: CGFloat(scope.rect.left) / safeScale,
                y: CGFloat(scope.rect.top) / safeScale,
                width: CGFloat(max(0, scope.rect.width)) / safeScale,
                height: CGFloat(max(0, scope.rect.height)) / safeScale
            )
            container.emitLayoutIfChanged(
                rect: resolved,
                emitter: emitter,
                attachment: scope.attachment
            )
        }
        container.handlesPressAccessibility = handlesPress || emitter.handles(ViewEvents.onLongPress)
        container.accessibilityRoleIsNone = scope.shared.role == .none
        container.hasExplicitAccessibilityState = scope.shared.hidden
            || scope.shared.label != nil
            || scope.shared.role != .auto
        if scope.shared.label == nil, container.accessibilityLabel != nil {
            container.accessibilityLabel = nil
        }
        if !container.hasExplicitAccessibilityState, container.isAccessibilityElement {
            container.isAccessibilityElement = false
        }

        var defaultTraits: UIAccessibilityTraits = []
        if handlesPress {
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
        // SharedViewStyle.applyAppearanceOnly already updated CALayer backgroundColor/borderColor.
    }
}

// MARK: - 2. Text (TextKit 2 layout reuse, zero relayout on color-only switch)

public extension TextProps {
    var textStyle: PerigeeAPI.TextStyle {
        let mappedRole: PerigeeAPI.TextRole
        switch role {
        case .body: mappedRole = .body
        case .title: mappedRole = .title
        case .label: mappedRole = .label
        case .display: mappedRole = .display
        case .headline: mappedRole = .headline
        }
        let resolvedWeight: UInt16? = weight.map { UInt16(clamping: $0) }
        return PerigeeAPI.TextStyle(
            role: mappedRole,
            size: size,
            weight: resolvedWeight,
            tracking: tracking,
            leading: leading,
            direction: {
                switch direction {
                case .content: return .content
                case .ltr: return .ltr
                case .rtl: return .rtl
                }
            }(),
            tabularNums: tabularNums,
            emphasized: emphasized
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
    internal var needsDeferredDisplay: Bool = false
    internal var hasDeferredBackingStore: Bool = false
    private var rolling: RollPlan?
    private lazy var roll = SpringAnimation(1, threshold: 0.002) { [weak self] _ in self?.setNeedsDisplay() }
    private weak var cachedScrollView: PerigeeScrollView?
    private var resolvedScrollView: Bool = false

    public override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        contentMode = .redraw
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func didMoveToSuperview() {
        super.didMoveToSuperview()
        resolvedScrollView = false
        cachedScrollView = nil
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil && rolling != nil { stopRolling() }
        guard window != nil, needsDeferredDisplay else { return }
        if isWithinScrollPrefetchViewport() {
            needsDeferredDisplay = false
            setNeedsDisplay()
        } else {
            enclosingScrollView()?.noteDeferredTextView()
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        layoutPassCount += 1
    }

    public override func setNeedsLayout() {
        super.setNeedsLayout()
    }

    private func stopRolling() {
        rolling = nil
        roll.begin(at: 1)
        roll.finish()
    }

    private func startRolling(from old: TextProps?, to new: TextProps, motion: MotionScheme) {
        if let old, new.roll, window != nil, motion.animates, new.text.spans.count == 1,
           let plan = RollPlan(from: old.text.plain, to: new.text.plain)
        {
            rolling = plan
            roll.begin(at: 0)
            roll.animate(to: 1, motion.defaultSpatial, in: motion)
        } else if rolling != nil {
            stopRolling()
        }
    }

    /// Draws the changed characters on their way. Returns false when the text can't roll.
    private func drawRoll(_ layout: CachedTextLayout, in context: CGContext) -> Bool {
        guard let plan = rolling, roll.isRunning, let text = lastProps?.text.plain else { return false }
        let characters = Array(text)
        // One UTF-16 unit for each character, so an index means the same to the layout.
        guard characters.count == text.utf16.count, let cells = layout.lineCells(count: characters.count) else {
            return false
        }
        let color = spanColors.first.flatMap { $0 } ?? defaultColor
        let line = CGRect(x: bounds.minX, y: cells.top, width: bounds.width, height: cells.bottom - cells.top)

        context.saveGState()
        context.addRect(bounds)
        for glyph in plan.changed where glyph.index < characters.count {
            let left = cells.edges[glyph.index]
            context.addRect(CGRect(x: left, y: line.minY, width: cells.edges[glyph.index + 1] - left, height: line.height))
        }
        context.clip(using: .evenOdd)
        layout.draw(in: context, defaultColor: defaultColor, spanColors: spanColors)
        context.restoreGState()

        context.saveGState()
        context.clip(to: line)
        let progress = roll.value
        let shown = min(1, max(0, progress))
        let reach = line.height * plan.direction
        func draw(_ character: Character, centeredIn cell: ClosedRange<CGFloat>?, x: CGFloat, dy: CGFloat, alpha: Double) {
            let glyph = CTLineCreateWithAttributedString(NSAttributedString(
                string: String(character),
                attributes: [
                    .font: layout.baseFont,
                    .foregroundColor: color.withAlphaComponent(color.cgColor.alpha * alpha),
                ]
            ))
            var left = x
            if let cell {
                left = (cell.lowerBound + cell.upperBound - CTLineGetTypographicBounds(glyph, nil, nil, nil)) / 2
            }
            context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
            context.textPosition = CGPoint(x: left, y: cells.baseline + dy)
            CTLineDraw(glyph, context)
        }
        for glyph in plan.changed where glyph.index < characters.count {
            let left = cells.edges[glyph.index]
            draw(characters[glyph.index], centeredIn: nil, x: left, dy: reach * (1 - progress), alpha: shown)
            if let old = glyph.from {
                let right = max(left, cells.edges[glyph.index + 1])
                draw(old, centeredIn: left...right, x: left, dy: -reach * progress, alpha: 1 - shown)
            }
        }
        context.restoreGState()
        return true
    }

    internal func resetForRecycle() {
        stopRolling()
        cachedLayout = nil
        defaultColor = .label
        spanColors = []
        lastProps = nil
        lastSurroundings = nil
        lastWidthPx = 0
        needsDeferredDisplay = false
        hasDeferredBackingStore = false
        cachedScrollView = nil
        resolvedScrollView = false
        isHidden = false
        alpha = 1.0
        transform = .identity
        backgroundColor = nil
        layer.contents = nil
        layer.borderWidth = 0
        layer.borderColor = nil
        layer.cornerRadius = 0
        clipsToBounds = false
        isAccessibilityElement = true
        accessibilityLabel = nil
        accessibilityValue = nil
        accessibilityTraits = .staticText
        accessibilityElementsHidden = false
        tag = 0
    }

    public func resetDiagnostics() {
        layoutPassCount = 0
        displayInvalidateCount = 0
    }

    private func enclosingScrollView() -> PerigeeScrollView? {
        if resolvedScrollView {
            if let sv = cachedScrollView, isDescendant(of: sv) {
                return sv
            }
            if cachedScrollView == nil && superview == nil {
                return nil
            }
        }
        var current = superview
        while let v = current {
            if let sv = v as? PerigeeScrollView {
                cachedScrollView = sv
                resolvedScrollView = true
                return sv
            }
            current = v.superview
        }
        cachedScrollView = nil
        resolvedScrollView = (superview != nil)
        return nil
    }

    private func isWithinScrollPrefetchViewport() -> Bool {
        guard let sv = enclosingScrollView() else { return true }
        let sb = sv.bounds
        guard sb.width > 0 && sb.height > 0 else { return true }
        var origin = frame.origin
        var cur = superview
        while let v = cur, v !== sv {
            origin.x += v.frame.origin.x
            origin.y += v.frame.origin.y
            cur = v.superview
        }
        let prefetch = sb.insetBy(dx: -sb.width * 0.5, dy: -sb.height * 0.75)
        return CGRect(origin: origin, size: frame.size).intersects(prefetch)
    }

    internal func requestDisplayOrDefer(knownInViewport: Bool? = nil) {
        displayInvalidateCount += 1
        if window == nil {
            needsDeferredDisplay = true
            return
        }
        let inViewport = knownInViewport ?? isWithinScrollPrefetchViewport()
        if inViewport {
            needsDeferredDisplay = false
            setNeedsDisplay()
        } else {
            needsDeferredDisplay = true
            if layer.contents != nil {
                layer.contents = nil
            }
            enclosingScrollView()?.noteDeferredTextView()
        }
    }

    internal func flushDeferredDisplayIfNeeded() {
        guard needsDeferredDisplay else { return }
        needsDeferredDisplay = false
        if cachedLayout == nil, let props = lastProps, let surroundings = lastSurroundings {
            resolveCachedLayout(props: props, surroundings: surroundings, widthPx: lastWidthPx)
        }
        setNeedsDisplay()
    }

    internal func releaseOffscreenBackingStoreIfNeeded() {
        guard !needsDeferredDisplay, layer.contents != nil else { return }
        layer.contents = nil
        needsDeferredDisplay = true
    }

    func update(props: TextProps, theme: UIKitTheme, surroundings: UIKitSurroundings?, widthPx: Int32) {
        let prevProps = lastProps
        let prevSurroundings = lastSurroundings
        let prevWidthPx = lastWidthPx
        let envChanged: Bool = {
            guard let prev = prevSurroundings, let next = surroundings else {
                return prevSurroundings != nil || surroundings != nil
            }
            return prev.environment.density != next.environment.density
                || prev.environment.fontScale != next.environment.fontScale
                || prev.environment.fontRevision != next.environment.fontRevision
                || prev.environment.locale != next.environment.locale
                || prev.environment.rtl != next.environment.rtl
                || prev.environment.metrics.generation != next.environment.metrics.generation
                || prev.traitCollection.preferredContentSizeCategory != next.traitCollection.preferredContentSizeCategory
                || prev.textPort !== next.textPort
        }()
        let geometryChanged = cachedLayout == nil
            || prevWidthPx != widthPx
            || envChanged
            || prevProps == nil
            || prevProps!.text != props.text
            || prevProps!.role != props.role
            || prevProps!.size != props.size
            || prevProps!.weight != props.weight
            || prevProps!.tracking != props.tracking
            || prevProps!.leading != props.leading
            || prevProps!.align != props.align
            || prevProps!.direction != props.direction
            || prevProps!.maxLines != props.maxLines
            || prevProps!.ellipsis != props.ellipsis
            || prevProps!.emphasized != props.emphasized
            || prevProps!.tabularNums != props.tabularNums

        let prevColor = defaultColor
        let prevSpans = spanColors
        updateColors(props: props, theme: theme)
        let colorChanged = prevProps == nil || prevColor != defaultColor || prevSpans != spanColors

        if prevProps?.text != props.text || !props.roll {
            startRolling(from: prevProps, to: props, motion: theme.motion)
        }
        lastProps = props
        lastSurroundings = surroundings
        lastWidthPx = widthPx

        var knownInViewport: Bool? = nil
        if geometryChanged {
            // If attached to a window and currently outside the enclosing scroll viewport's
            // prefetch band, defer layout cache lookup until scroll/draw brings this view near
            // the viewport — saving main-thread key hashing & lock traffic during bulk updates.
            if window != nil {
                let inViewport = isWithinScrollPrefetchViewport()
                knownInViewport = inViewport
                if !inViewport {
                    cachedLayout = nil
                } else {
                    resolveCachedLayout(props: props, surroundings: surroundings, widthPx: widthPx)
                }
            } else {
                resolveCachedLayout(props: props, surroundings: surroundings, widthPx: widthPx)
            }
        }
        if geometryChanged || colorChanged {
            requestDisplayOrDefer(knownInViewport: knownInViewport)
        }
    }

    /// Paint-only update: updates colors and calls `setNeedsDisplay()` without touching layout or re-measuring.
    func updateAppearanceOnly(props: TextProps, theme: UIKitTheme) {
        updateColors(props: props, theme: theme)
        requestDisplayOrDefer()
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
            density: surroundings?.effectiveDensity ?? Double(env?.density ?? 1.0),
            fontScale: Double(env?.fontScale ?? 1.0),
            fontRevision: env?.fontRevision ?? 0,
            locale: env?.locale ?? "en",
            rtl: env?.rtl ?? false,
            widthPx: max(1, widthPx),
            align: props.align,
            generation: env?.metrics.generation,
            tabularNums: props.tabularNums
        )
    }

    public override func draw(_ rect: CGRect) {
        guard let context = UIGraphicsGetCurrentContext() else { return }
        if cachedLayout == nil, let props = lastProps, let surroundings = lastSurroundings {
            resolveCachedLayout(props: props, surroundings: surroundings, widthPx: lastWidthPx)
        }
        guard let layout = cachedLayout else { return }
        if !drawRoll(layout, in: context) {
            layout.draw(in: context, defaultColor: defaultColor, spanColors: spanColors)
        }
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

    public var recycleLimit: Int { 64 }

    public func recycleView(_ view: UIView) -> Bool {
        guard let textView = view as? PerigeeTextView else { return false }
        textView.resetForRecycle()
        return true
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
        if scope.props.role == .title || scope.props.role == .display || scope.props.role == .headline {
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

// MARK: - 3. Button (Paint-only palette updates + Liquid Glass on iOS 26+ + 44pt min hit target)

private final class PerigeeButtonTitleView: UIView {
    var text: String = "" {
        didSet { if text != oldValue { setNeedsDisplay() } }
    }
    var iconName: String = "" {
        didSet { if iconName != oldValue { setNeedsDisplay() } }
    }
    var iconFilled: Bool = false {
        didSet { if iconFilled != oldValue { setNeedsDisplay() } }
    }
    var fontSizePt: CGFloat? {
        didSet { if fontSizePt != oldValue { setNeedsDisplay() } }
    }
    var textColor: UIColor = .label {
        didSet { if textColor != oldValue { setNeedsDisplay() } }
    }
    private let retro: Bool

    init(retro: Bool) {
        self.retro = retro
        super.init(frame: .zero)
        isOpaque = false
        backgroundColor = .clear
        contentMode = .redraw
        isUserInteractionEnabled = false
        isAccessibilityElement = false
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func draw(_ rect: CGRect) {
        guard !text.isEmpty, bounds.width > 0, bounds.height > 0 else { return }
        let font: UIFont
        if retro {
            font = UIFontMetrics(forTextStyle: .callout).scaledFont(
                for: UIFont.monospacedSystemFont(ofSize: fontSizePt ?? 15, weight: .bold),
                compatibleWith: traitCollection
            )
        } else if let customPt = fontSizePt {
            font = UIFontMetrics(forTextStyle: .callout).scaledFont(
                for: UIFont.systemFont(ofSize: customPt, weight: .semibold),
                compatibleWith: traitCollection
            )
        } else {
            font = UIFont.preferredFont(forTextStyle: .callout, compatibleWith: traitCollection)
        }
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = .center
        paragraph.lineBreakMode = .byTruncatingTail
        let attrs: [NSAttributedString.Key: Any] = [
            .font: font,
            .foregroundColor: textColor,
            .paragraphStyle: paragraph,
        ]
        let nsText = text as NSString
        let measured = nsText.boundingRect(
            with: CGSize(width: bounds.width, height: bounds.height),
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: attrs,
            context: nil
        )
        let drawY = floor((bounds.height - measured.height) * 0.5)
        let iconSide: CGFloat = min(18, bounds.height * 0.6)
        if !iconName.isEmpty,
           let iconImg = PerigeeIcons.uiImage(named: iconName, filled: iconFilled, pointSize: iconSide)?
               .withTintColor(textColor, renderingMode: .alwaysOriginal)
        {
            let gap: CGFloat = 6
            let totalW = min(bounds.width, iconSide + gap + ceil(measured.width))
            let startX = max(0, floor((bounds.width - totalW) * 0.5))
            let iconRect = CGRect(
                x: startX,
                y: floor((bounds.height - iconSide) * 0.5),
                width: iconSide,
                height: iconSide
            )
            iconImg.draw(in: iconRect)
            let leftParagraph = NSMutableParagraphStyle()
            leftParagraph.alignment = .left
            leftParagraph.lineBreakMode = .byTruncatingTail
            var leftAttrs = attrs
            leftAttrs[.paragraphStyle] = leftParagraph
            let textRect = CGRect(
                x: startX + iconSide + gap,
                y: max(0, drawY),
                width: max(0, bounds.width - (startX + iconSide + gap)),
                height: ceil(min(bounds.height, measured.height))
            )
            nsText.draw(
                with: textRect,
                options: [.usesLineFragmentOrigin, .usesFontLeading, .truncatesLastVisibleLine],
                attributes: leftAttrs,
                context: nil
            )
            return
        }
        let drawRect = CGRect(
            x: 0,
            y: max(0, drawY),
            width: bounds.width,
            height: ceil(min(bounds.height, measured.height))
        )
        nsText.draw(
            with: drawRect,
            options: [.usesLineFragmentOrigin, .usesFontLeading, .truncatesLastVisibleLine],
            attributes: attrs,
            context: nil
        )
    }
}

public final class PerigeeButtonView: UIButton {
    public static let minHitTargetPt: CGFloat = 44.0

    public let glassBackdrop: UIVisualEffectView
    public private(set) var layoutPassCount: Int = 0
    public private(set) var displayInvalidateCount: Int = 0
    public private(set) var resolvedBackgroundColor: UIColor = .clear
    public private(set) var resolvedForegroundColor: UIColor = .label
    public private(set) var resolvedStrokeColor: UIColor?
    public var titleText: String? { buttonTitleView.text.isEmpty ? nil : buttonTitleView.text }

    private let chromeLayer = CALayer()
    private let buttonTitleView: PerigeeButtonTitleView
    private let loadingIndicator = UIActivityIndicatorView(style: .medium)
    private var pressHandler: (() -> Void)?
    private let isRetro: Bool
    private var currentProps = ButtonProps()
    private var backdropConfiguredForTonal: Bool = false
    private var backdropInteractive: Bool = true
    private var displayScale: CGFloat = 1.0

    public init(retro: Bool = false) {
        self.isRetro = retro
        self.glassBackdrop = UIVisualEffectView(effect: nil)
        self.buttonTitleView = PerigeeButtonTitleView(retro: retro)
        super.init(frame: .zero)
        layer.insertSublayer(chromeLayer, at: 0)
        glassBackdrop.isUserInteractionEnabled = false
        glassBackdrop.isHidden = true
        insertSubview(glassBackdrop, at: 0)
        addSubview(buttonTitleView)
        loadingIndicator.hidesWhenStopped = true
        loadingIndicator.isUserInteractionEnabled = false
        addSubview(loadingIndicator)
        addTarget(self, action: #selector(handleTouchUpInside), for: .touchUpInside)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override var isHighlighted: Bool {
        didSet {
            guard isHighlighted != oldValue else { return }
            applyInteractiveOpacity(disabled: currentProps.disabled)
        }
    }

    private func resolvedCornerRadius(for props: ButtonProps, boundsSize: CGSize) -> CGFloat {
        if isRetro { return 2 }
        let isSquareResting = (props.shape == .square) != props.checked
        let squareRadius: CGFloat
        switch props.size {
        case .xsmall, .small: squareRadius = 12
        case .medium: squareRadius = 16
        case .large, .xlarge: squareRadius = 28
        }
        let requested: Double = isSquareResting ? Double(squareRadius) : .infinity
        if boundsSize.width > 0 && boundsSize.height > 0 {
            return SharedViewStyle.clampedCornerRadius(requested, boundsSize: boundsSize)
        }
        return isSquareResting ? squareRadius : 20
    }

    private func resolvedFontSize(for size: ButtonSize) -> CGFloat? {
        switch size {
        case .xsmall, .small: return nil
        case .medium: return 16
        case .large: return 22
        case .xlarge: return 28
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        layoutPassCount += 1
        let cornerRadius = resolvedCornerRadius(for: currentProps, boundsSize: bounds.size)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        chromeLayer.frame = bounds
        chromeLayer.cornerRadius = cornerRadius
        CATransaction.commit()
        glassBackdrop.frame = bounds
        glassBackdrop.layer.cornerRadius = cornerRadius
        let insetX: CGFloat = min(isRetro ? 10 : 8, bounds.width / 4)
        buttonTitleView.frame = bounds.insetBy(dx: insetX, dy: 2)
        loadingIndicator.center = CGPoint(x: bounds.midX, y: bounds.midY)
    }

    public func resetDiagnostics() {
        layoutPassCount = 0
        displayInvalidateCount = 0
    }

    /// Expands hit testing to at least 44×44 pt (scaled by displayScale) per Apple HIG.
    public override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        let minTarget = Self.minHitTargetPt * displayScale
        let dx = max(0, (minTarget - bounds.width) / 2)
        let dy = max(0, (minTarget - bounds.height) / 2)
        let expanded = bounds.insetBy(dx: -dx, dy: -dy)
        return expanded.contains(point)
    }

    private struct ResolvedColors {
        let background: UIColor
        let foreground: UIColor
        let stroke: UIColor?
        let glassTint: UIColor?
    }

    private func resolveColors(props: ButtonProps, theme: UIKitTheme) -> ResolvedColors {
        let role: ColorRole = props.destructive ? .critical : .accent
        let fill = theme.resolve(role, .fill)
        let ink = theme.resolve(role, .ink)

        if isRetro {
            let bg: UIColor
            let fg: UIColor
            if props.checked && !props.destructive && props.variant != .filled {
            return ResolvedColors(background: fill, foreground: ink, stroke: nil, glassTint: nil)
        }

        switch props.variant {
            case .filled, .tonal:
                bg = fill
                fg = ink
            case .outlined:
                bg = theme.resolve(.surface, .fill)
                fg = fill
            case .plain:
                bg = .clear
                fg = fill
            }
            let stroke: UIColor? = props.variant == .plain ? nil : theme.palette.surfaceInk
            return ResolvedColors(background: bg, foreground: fg, stroke: stroke, glassTint: nil)
        }

        if props.checked && !props.destructive && props.variant != .filled {
            return ResolvedColors(background: fill, foreground: ink, stroke: nil, glassTint: nil)
        }

        switch props.variant {
        case .filled:
            return ResolvedColors(background: fill, foreground: ink, stroke: nil, glassTint: nil)
        case .tonal:
            let tintBg: UIColor
            let tintFg: UIColor
            if theme.overrides(role) {
                if PerigeeGlass.isLiquidGlassAvailable {
                    // Liquid Glass uses a clear background with a pale translucent glassTint,
                    // so `ink` (meant for opaque `fill`) would be unreadable; use `fill` instead.
                    tintBg = .clear
                    tintFg = fill
                } else {
                    tintBg = fill
                    tintFg = ink
                }
            } else {
                tintBg = props.destructive ? theme.palette.criticalTonal : theme.palette.tonal
                tintFg = props.destructive ? theme.palette.criticalTonalInk : theme.palette.tonalInk
            }
            let bg: UIColor = PerigeeGlass.isLiquidGlassAvailable ? .clear : tintBg
            return ResolvedColors(
                background: bg,
                foreground: tintFg,
                stroke: nil,
                glassTint: fill.withAlphaComponent(0.22)
            )
        case .outlined:
            return ResolvedColors(
                background: .clear,
                foreground: fill,
                stroke: theme.palette.outline,
                glassTint: nil
            )
        case .plain:
            return ResolvedColors(background: .clear, foreground: fill, stroke: nil, glassTint: nil)
        }
    }

    private func applyInteractiveOpacity(disabled: Bool) {
        let targetOpacity: Float = disabled ? 0.45 : (isHighlighted ? 0.82 : 1.0)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        chromeLayer.opacity = targetOpacity
        CATransaction.commit()
        buttonTitleView.alpha = CGFloat(targetOpacity)
        if !UIAccessibility.isReduceMotionEnabled && window != nil {
            let targetTransform = (!disabled && isHighlighted)
                ? CGAffineTransform(scaleX: 0.97, y: 0.97)
                : .identity
            UIView.animate(
                withDuration: 0.18,
                delay: 0,
                usingSpringWithDamping: 0.82,
                initialSpringVelocity: 0.4,
                options: [.allowUserInteraction, .beginFromCurrentState]
            ) {
                self.transform = targetTransform
            }
        } else {
            transform = .identity
        }
    }

    private func applyPaintColors(_ colors: ResolvedColors, props: ButtonProps) {
        resolvedBackgroundColor = colors.background
        resolvedForegroundColor = colors.foreground
        resolvedStrokeColor = colors.stroke

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        chromeLayer.backgroundColor = colors.background.cgColor
        chromeLayer.borderColor = colors.stroke?.cgColor
        CATransaction.commit()

        buttonTitleView.textColor = colors.foreground
        applyInteractiveOpacity(disabled: props.disabled)

        if !isRetro && props.variant == .tonal, let glassTint = colors.glassTint {
            if #available(iOS 26, *) {
                if let glass = glassBackdrop.effect as? UIGlassEffect {
                    glass.tintColor = glassTint
                }
            } else {
                glassBackdrop.backgroundColor = glassTint.withAlphaComponent(0.18)
            }
        }
    }

    func configure(props: ButtonProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        displayScale = node.surroundings?.displayScale ?? 1.0
        let interactive = !props.disabled && !props.loading
        isEnabled = interactive
        pressHandler = {
            if !props.disabled && !props.loading {
                emitter.emit(ButtonCodec.onPress())
            }
        }

        let baseColors = resolveColors(props: props, theme: theme)
        let colors = ResolvedColors(
            background: props.containerColor.map { theme.resolve($0) } ?? baseColors.background,
            foreground: props.contentColor.map { theme.resolve($0) } ?? baseColors.foreground,
            stroke: baseColors.stroke,
            glassTint: baseColors.glassTint
        )
        let cornerRadius = resolvedCornerRadius(for: props, boundsSize: bounds.size)
        buttonTitleView.iconName = props.icon
        buttonTitleView.iconFilled = props.checked
        buttonTitleView.isHidden = props.loading
        loadingIndicator.color = colors.foreground
        if props.loading {
            if !loadingIndicator.isAnimating { loadingIndicator.startAnimating() }
        } else if loadingIndicator.isAnimating {
            loadingIndicator.stopAnimating()
        }
        buttonTitleView.fontSizePt = resolvedFontSize(for: props.size).map { $0 * displayScale }
            ?? (displayScale == 1.0 ? nil : 15.0 * displayScale)
        let borderWidth: CGFloat = (isRetro
            ? (props.variant == .plain ? 0 : 2)
            : (props.variant == .outlined ? 1 : 0)) * displayScale

        CATransaction.begin()
        CATransaction.setDisableActions(true)
        chromeLayer.cornerRadius = cornerRadius
        chromeLayer.borderWidth = borderWidth
        CATransaction.commit()

        if !isRetro && props.variant == .tonal {
            glassBackdrop.isHidden = false
            if !backdropConfiguredForTonal || backdropInteractive != !props.disabled {
                PerigeeGlass.applyBackdrop(
                    to: glassBackdrop,
                    style: .regular,
                    interactive: !props.disabled,
                    tintColor: colors.glassTint,
                    cornerRadius: cornerRadius
                )
                backdropConfiguredForTonal = true
                backdropInteractive = !props.disabled
            }
        } else {
            glassBackdrop.isHidden = true
            backdropConfiguredForTonal = false
        }

        if buttonTitleView.text != props.label {
            buttonTitleView.text = props.label
        }
        applyPaintColors(colors, props: props)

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

    /// Paint-only update: resolves and applies button colors without triggering layout.
    func updateAppearanceOnly(props: ButtonProps, theme: UIKitTheme) {
        currentProps = props
        let colors = resolveColors(props: props, theme: theme)
        applyPaintColors(colors, props: props)
        displayInvalidateCount += 1
        setNeedsDisplay()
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

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ButtonProps>) {
        guard let button = view as? PerigeeButtonView else { return }
        button.updateAppearanceOnly(props: scope.props, theme: scope.theme)
    }
}

// MARK: - 4. Scroll (UIScrollView with contentSize from Taffy Place.content, UIRefreshControl, on_scroll & sticky_indices)

internal func parseStickyIndices(_ raw: String) -> Set<Int> {
    guard !raw.isEmpty else { return [] }
    var out = Set<Int>()
    for token in raw.split(whereSeparator: { $0 == "|" || $0 == "," }) {
        if let idx = Int(token.trimmingCharacters(in: .whitespaces)), idx >= 0 {
            out.insert(idx)
        }
    }
    return out
}

public final class PerigeeScrollView: UIScrollView, UIScrollViewDelegate, PerigeeChildSyncAware {
    var displayScale: CGFloat = 1.0
    private var refreshHandler: (() -> Void)?
    private var scrollAxis: ScrollAxis = .vertical
    private var stickyIndices: Set<Int> = []
    private var activeStickyViews: [UIView] = []
    private var onScrollHandler: ((Double, Double, Double, Double) -> Void)?
    private var lastReportedOffset: CGPoint = .zero
    private var hasDeferredTextViews: Bool = false
    private var motion = MotionScheme()
    private var reporter = ScrollReporter()
    private let requests = ScrollRequests()
    private var lastSyncedBounds: CGRect = .null

    public override init(frame: CGRect) {
        super.init(frame: frame)
        delegate = self
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configureScroll(
        axis: ScrollAxis,
        stickyRaw: String,
        onScroll: ((Double, Double, Double, Double) -> Void)?
    ) {
        scrollAxis = axis
        let nextSticky = parseStickyIndices(stickyRaw)
        let changed = nextSticky != stickyIndices
        stickyIndices = nextSticky
        onScrollHandler = onScroll
        if changed || !stickyIndices.isEmpty {
            applyStickyOffsets()
        }
    }

    internal func noteDeferredTextView() {
        hasDeferredTextViews = true
    }

    internal func didSyncChildren(for node: UIKitNode) {
        runScrollRequest()
        if hasDeferredTextViews {
            syncVisibleTextViews(force: true, evictOffscreen: false)
        }
    }

    /// Notes a new `scroll_to_seq`. It runs once the children of the same message are in place.
    func requestScroll(_ props: ScrollProps, motion: MotionScheme) {
        self.motion = motion
        requests.update(
            sequence: props.scrollToSeq,
            offset: props.scrollToY,
            index: props.scrollToIndex,
            animated: props.scrollAnimated
        )
    }

    private func runScrollRequest() {
        requests.run(
            in: self,
            horizontal: scrollAxis == .horizontal,
            displayScale: Double(displayScale),
            motion: motion,
            children: {
                let top = subviews.filter { $0.tag == perigeeManagedViewTag }
                // Sticky children look through a single wrapper the same way.
                return top.count == 1 && top[0] is PerigeeContainerView ? top[0].subviews : top
            },
            onEnd: { [weak self] in self?.reportSettled() }
        )
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if bounds != lastSyncedBounds {
            syncVisibleTextViews(force: false, evictOffscreen: true)
        }
        runScrollRequest()
        applyStickyOffsets()
    }

    private func reportSettled() {
        if scrollAxis == .vertical {
            enclosingExitAlwaysTabs()?.onNestedScrollSettled(scrollY: contentOffset.y)
            reporter.settled(self)
        }
    }

    private func syncVisibleTextViews(force: Bool, evictOffscreen: Bool) {
        let sb = bounds
        guard sb.width > 0 && sb.height > 0 else { return }
        if !force && !hasDeferredTextViews && abs(sb.origin.y - lastSyncedBounds.origin.y) < sb.height * 0.5
            && abs(sb.origin.x - lastSyncedBounds.origin.x) < sb.width * 0.5
            && sb.size == lastSyncedBounds.size
        {
            return
        }
        lastSyncedBounds = sb
        let prefetch = sb.insetBy(dx: -sb.width * 0.5, dy: -sb.height * 0.75)
        let evict = sb.insetBy(dx: -sb.width * 1.5, dy: -sb.height * 2.0)
        var anyStillDeferred = false
        Self.visitScrollSubtree(
            subviews,
            offsetX: 0,
            offsetY: 0,
            prefetch: prefetch,
            evict: evict,
            evictOffscreen: evictOffscreen,
            anyStillDeferred: &anyStillDeferred
        )
        hasDeferredTextViews = anyStillDeferred
    }

    private static func visitScrollSubtree(
        _ views: [UIView],
        offsetX: CGFloat,
        offsetY: CGFloat,
        prefetch: CGRect,
        evict: CGRect,
        evictOffscreen: Bool,
        anyStillDeferred: inout Bool
    ) {
        for v in views {
            let f = v.frame
            let rect = CGRect(x: offsetX + f.origin.x, y: offsetY + f.origin.y, width: f.size.width, height: f.size.height)
            if let tv = v as? PerigeeTextView {
                if rect.intersects(prefetch) {
                    tv.flushDeferredDisplayIfNeeded()
                } else {
                    if evictOffscreen && !rect.intersects(evict) {
                        tv.releaseOffscreenBackingStoreIfNeeded()
                    }
                    if tv.needsDeferredDisplay {
                        anyStillDeferred = true
                    }
                }
            } else if rect.intersects(prefetch) {
                if !v.subviews.isEmpty {
                    visitScrollSubtree(
                        v.subviews,
                        offsetX: rect.origin.x,
                        offsetY: rect.origin.y,
                        prefetch: prefetch,
                        evict: evict,
                        evictOffscreen: evictOffscreen,
                        anyStillDeferred: &anyStillDeferred
                    )
                }
            } else if evictOffscreen && !rect.intersects(evict) {
                // Evict distant backing stores when scrolling far past cards to keep peak footprint flat.
                if let container = v as? PerigeeContainerView, !container.subviews.isEmpty {
                    for child in container.subviews {
                        if let tv = child as? PerigeeTextView {
                            tv.releaseOffscreenBackingStoreIfNeeded()
                            if tv.needsDeferredDisplay { anyStillDeferred = true }
                        }
                    }
                }
            } else {
                // Outside prefetch (or evict skipped): preserve deferred flag if any child is still deferred.
                anyStillDeferred = true
            }
        }
    }

    func configureRefresh(enabled: Bool, refreshing: Bool, tintColor: UIColor? = nil, onRefresh: @escaping () -> Void) {
        refreshHandler = enabled ? onRefresh : nil
        if enabled || refreshing {
            if refreshControl == nil {
                let control = UIRefreshControl()
                control.addAction(UIAction { [weak self] _ in
                    self?.refreshHandler?()
                }, for: .valueChanged)
                refreshControl = control
            }
            if let tintColor {
                refreshControl?.tintColor = tintColor
            }
            if refreshing {
                if refreshControl?.isRefreshing == false {
                    refreshControl?.beginRefreshing()
                }
            } else if refreshControl?.isRefreshing == true {
                refreshControl?.endRefreshing()
            }
        } else if refreshControl != nil {
            refreshControl?.endRefreshing()
            refreshControl = nil
        }
    }

    private var lastScrollSeq: Int32 = 0

    func applyScrollCommand(_ raw: String, seq: Int32, estimatedItemExtentPt: CGFloat? = nil) {
        guard seq > 0, seq != lastScrollSeq else { return }
        lastScrollSeq = seq
        let parts = raw.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ":")
        guard parts.count >= 2, let value = Double(parts[1]), value.isFinite, value >= 0 else { return }
        let animated = parts.count < 3 || (parts[2] != "0" && parts[2].lowercased() != "false")
        let kind = parts[0].lowercased()
        let maxX = max(0, contentSize.width - bounds.width)
        let maxY = max(0, contentSize.height - bounds.height)
        var target = contentOffset
        switch kind {
        case "y":
            target.y = min(maxY, max(0, CGFloat(value)))
        case "x":
            target.x = min(maxX, max(0, CGFloat(value)))
        case "index":
            let idx = max(0, Int(value.rounded()))
            if let est = estimatedItemExtentPt, est > 0 {
                let offset = CGFloat(idx) * est
                if scrollAxis == .horizontal { target.x = min(maxX, offset) } else { target.y = min(maxY, offset) }
            } else {
                let kids = contentChildren()
                let items: [UIView] = (kids.count == 1 && kids[0] is PerigeeContainerView) ? kids[0].subviews : kids
                if !items.isEmpty {
                    let child = items[min(idx, items.count - 1)]
                    if scrollAxis == .horizontal {
                        target.x = min(maxX, max(0, child.frame.minX))
                    } else {
                        target.y = min(maxY, max(0, child.frame.minY))
                    }
                }
            }
        default:
            return
        }
        setContentOffset(target, animated: animated)
    }

    private func enclosingExitAlwaysTabs() -> PerigeeTabsView? {
        var cur = superview
        while let view = cur {
            if let tabs = view as? PerigeeTabsView, tabs.isExitAlwaysBarScroll {
                return tabs
            }
            cur = view.superview
        }
        return nil
    }

    public func scrollViewDidScroll(_ scrollView: UIScrollView) {
        applyStickyOffsets()
        if scrollAxis == .vertical { reporter.scrolled(self) }
        let current = scrollView.contentOffset
        let dx = Double(current.x - lastReportedOffset.x)
        let dy = Double(current.y - lastReportedOffset.y)
        lastReportedOffset = current
        if scrollAxis == .vertical && dy != 0 {
            enclosingExitAlwaysTabs()?.onNestedScrollDelta(CGFloat(dy), scrollY: current.y)
        }
        if dx != 0 || dy != 0 {
            let ds = max(0.5, Double(displayScale))
            onScrollHandler?(Double(current.x) / ds, Double(current.y) / ds, dx / ds, dy / ds)
        }
    }

    public func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate {
            reportSettled()
        }
    }

    public func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        reportSettled()
    }

    private func contentChildren() -> [UIView] {
        subviews.filter { view in
            if view === refreshControl { return false }
            if view is UIImageView && view.bounds.width <= 10 || view.bounds.height <= 10 {
                // Skip UIScrollView built-in scroll indicator image views.
                return view is PerigeeImageView
            }
            return true
        }
    }

    public func applyStickyOffsets() {
        if stickyIndices.isEmpty {
            for view in activeStickyViews {
                view.transform = .identity
                view.layer.zPosition = 0
            }
            activeStickyViews.removeAll()
            return
        }
        let topChildren = contentChildren()
        let useWrapper = topChildren.count == 1
            && topChildren[0] is PerigeeContainerView
            && stickyIndices.contains(where: { $0 >= 1 })
        let items: [UIView] = useWrapper ? topChildren[0].subviews : topChildren
        let wrapperOrigin: CGPoint = useWrapper ? topChildren[0].frame.origin : .zero
        let sorted = stickyIndices.filter { $0 < items.count }.sorted()
        var currentSticky: [UIView] = []
        for (pos, idx) in sorted.enumerated() {
            let child = items[idx]
            currentSticky.append(child)
            let nextChild = (pos + 1 < sorted.count) ? items[sorted[pos + 1]] : nil
            // Reset transform momentarily to read natural layout frame.
            let prevTransform = child.transform
            child.transform = .identity
            let naturalFrame = child.frame
            child.transform = prevTransform
            if scrollAxis == .vertical {
                let origin = wrapperOrigin.y + naturalFrame.minY
                let rawPin = max(0, contentOffset.y - origin)
                let pinned: CGFloat
                if let next = nextChild {
                    let saved = next.transform
                    next.transform = .identity
                    let nextOrigin = wrapperOrigin.y + next.frame.minY
                    next.transform = saved
                    pinned = min(rawPin, max(0, nextOrigin - origin - naturalFrame.height))
                } else {
                    pinned = rawPin
                }
                child.transform = pinned > 0 ? CGAffineTransform(translationX: 0, y: pinned) : .identity
                child.layer.zPosition = pinned > 0 ? 10 : 0
            } else {
                let origin = wrapperOrigin.x + naturalFrame.minX
                let rawPin = max(0, contentOffset.x - origin)
                let pinned: CGFloat
                if let next = nextChild {
                    let saved = next.transform
                    next.transform = .identity
                    let nextOrigin = wrapperOrigin.x + next.frame.minX
                    next.transform = saved
                    pinned = min(rawPin, max(0, nextOrigin - origin - naturalFrame.width))
                } else {
                    pinned = rawPin
                }
                child.transform = pinned > 0 ? CGAffineTransform(translationX: pinned, y: 0) : .identity
                child.layer.zPosition = pinned > 0 ? 10 : 0
            }
        }
        for stale in activeStickyViews where !currentSticky.contains(where: { $0 === stale }) {
            stale.transform = .identity
            stale.layer.zPosition = 0
        }
        activeStickyViews = currentSticky
    }
}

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
        let scroll = PerigeeScrollView()
        scroll.alwaysBounceVertical = scope.props.axis == .vertical
        scroll.alwaysBounceHorizontal = scope.props.axis == .horizontal
        scroll.contentInsetAdjustmentBehavior = scope.props.contentInset == .safeArea ? .always : .never
        return scroll
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ScrollProps>) {
        guard let scroll = view as? PerigeeScrollView else { return }
        let scale = scope.surroundings?.scale ?? 1.0
        scroll.displayScale = scope.surroundings?.displayScale ?? 1.0
        scroll.alwaysBounceVertical = scope.props.axis == .vertical
        scroll.alwaysBounceHorizontal = scope.props.axis == .horizontal
        scroll.contentInsetAdjustmentBehavior = scope.props.contentInset == .safeArea ? .always : .never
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
        scroll.configureScroll(
            axis: scope.props.axis,
            stickyRaw: scope.props.stickyIndices,
            onScroll: scope.emitter.handles(ScrollEvents.onScroll)
                ? { [weak scroll] x, y, dx, dy in
                    let vh = Double(scroll?.bounds.height ?? 0)
                    let ch = Double(scroll?.contentSize.height ?? 0)
                    scope.emitter.emit(ScrollCodec.onScroll(x: x, y: y, dx: dx, dy: dy, viewportHeight: vh, contentHeight: ch))
                }
                : nil
        )
        scroll.requestScroll(scope.props, motion: scope.theme.motion)
        scroll.setNeedsLayout()
        scroll.configureRefresh(
            enabled: scope.props.axis == .vertical && scope.emitter.handles(ScrollEvents.onRefresh),
            refreshing: scope.props.refreshing,
            tintColor: scope.theme.resolve(.accent, .fill),
            onRefresh: { scope.emitter.emit(ScrollCodec.onRefresh()) }
        )
        scroll.applyScrollCommand(scope.props.scrollCommand, seq: scope.props.scrollSeq)
        SharedViewStyle.applyAccessibility(to: scroll, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ScrollProps>) {
        (view as? UIScrollView)?.refreshControl?.tintColor = scope.theme.resolve(.accent, .fill)
        view.setNeedsDisplay()
    }
}

// MARK: - 4b. Pager (UIScrollView paged swipe container)

public final class PerigeePagerView: UIScrollView, UIScrollViewDelegate {
    private var props: PagerProps = PagerCodec.shared.initial
    private var activePage: Int = 0
    private var requestedPage: Int = 0
    private var pendingPageSync: Bool = false
    private var onPageHandler: ((Int32) -> Void)?
    private var onProgressHandler: ((Double) -> Void)?
    private var pagerScope: ObjectIdentifier?
    private var isProgrammaticScroll: Bool = false

    /// Where the pages are, such as 1.25 a quarter of the way from the second page.
    private var pagePosition: Double {
        guard bounds.width > 0, bounds.height > 0 else { return Double(activePage) }
        return Double((props.axis == .horizontal ? contentOffset.x : contentOffset.y) / pageStride())
    }

    private func publishPosition() {
        PagerLinks.shared.publish(self, id: props.pagerId, scope: pagerScope, position: pagePosition)
    }

    public func scrollViewDidScroll(_ scrollView: UIScrollView) {
        publishPosition()
        onProgressHandler?(pagePosition)
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        publishPosition()
    }

    public override init(frame: CGRect) {
        super.init(frame: frame)
        delegate = self
        isPagingEnabled = true
        showsHorizontalScrollIndicator = false
        showsVerticalScrollIndicator = false
        contentInsetAdjustmentBehavior = .never
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func pageViews() -> [UIView] {
        subviews.filter { view in
            if view is UIImageView && !(view is PerigeeImageView) && (view.bounds.width <= 10 || view.bounds.height <= 10) {
                return false
            }
            return true
        }
    }

    private func pageStride() -> CGFloat {
        let spacing = CGFloat(max(0, props.pageSpacing))
        let extent = props.axis == .horizontal ? bounds.width : bounds.height
        return max(1, extent + spacing)
    }

    func configure(
        props: PagerProps,
        scope: ObjectIdentifier?,
        onPage: ((Int32) -> Void)?,
        onProgress: ((Double) -> Void)?
    ) {
        let pageChanged = props.page != self.props.page
        self.props = props
        pagerScope = scope
        onPageHandler = onPage
        onProgressHandler = onProgress
        isScrollEnabled = props.userScrollEnabled
        let spacing = max(0, props.pageSpacing)
        isPagingEnabled = spacing == 0
        decelerationRate = spacing == 0 ? .normal : .fast
        alwaysBounceHorizontal = props.axis == .horizontal
        alwaysBounceVertical = props.axis == .vertical
        let pages = pageViews()
        let nextRequested = max(0, Int(props.page))
        requestedPage = nextRequested
        if pageChanged || nextRequested != activePage {
            if pages.count > nextRequested && bounds.width > 0 && bounds.height > 0 {
                pendingPageSync = false
                activePage = nextRequested
                scrollToPage(nextRequested, animated: pageChanged && !UIAccessibility.isReduceMotionEnabled)
            } else {
                // Children added in the same turn arrive right after `updateView`; defer clamping
                // until `layoutSubviews()` sees the updated subview list.
                pendingPageSync = true
                activePage = pages.isEmpty ? nextRequested : max(0, min(pages.count - 1, nextRequested))
            }
        }
        publishPosition()
        setNeedsLayout()
    }

    private func scrollToPage(_ page: Int, animated: Bool) {
        guard bounds.width > 0, bounds.height > 0 else { return }
        let offset = CGFloat(page) * pageStride()
        let target = props.axis == .horizontal
            ? CGPoint(x: offset, y: 0)
            : CGPoint(x: 0, y: offset)
        isProgrammaticScroll = true
        setContentOffset(target, animated: animated)
        if !animated {
            isProgrammaticScroll = false
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.width > 0, bounds.height > 0 else { return }
        let pages = pageViews()
        let spacing = CGFloat(max(0, props.pageSpacing))
        let stride = pageStride()
        for (index, pageView) in pages.enumerated() {
            let origin = CGFloat(index) * stride
            let targetFrame: CGRect
            if props.axis == .horizontal {
                targetFrame = CGRect(x: origin, y: 0, width: bounds.width, height: bounds.height)
            } else {
                targetFrame = CGRect(x: 0, y: origin, width: bounds.width, height: bounds.height)
            }
            if pageView.frame != targetFrame {
                pageView.frame = targetFrame
            }
        }
        let count = max(1, pages.count)
        let totalW = props.axis == .horizontal
            ? CGFloat(count) * bounds.width + CGFloat(max(0, count - 1)) * spacing
            : bounds.width
        let totalH = props.axis == .vertical
            ? CGFloat(count) * bounds.height + CGFloat(max(0, count - 1)) * spacing
            : bounds.height
        let nextSize = CGSize(width: totalW, height: totalH)
        if contentSize != nextSize {
            contentSize = nextSize
        }
        if !isDragging && !isDecelerating {
            if pendingPageSync {
                pendingPageSync = false
                isProgrammaticScroll = false
                let clamped = pages.isEmpty ? 0 : max(0, min(pages.count - 1, requestedPage))
                activePage = clamped
                let expected = props.axis == .horizontal
                    ? CGPoint(x: CGFloat(clamped) * stride, y: 0)
                    : CGPoint(x: 0, y: CGFloat(clamped) * stride)
                if abs(contentOffset.x - expected.x) > 0.5 || abs(contentOffset.y - expected.y) > 0.5 {
                    contentOffset = expected
                }
            } else if !isProgrammaticScroll {
                let clamped = pages.isEmpty ? 0 : max(0, min(pages.count - 1, activePage))
                activePage = clamped
                let expected = props.axis == .horizontal
                    ? CGPoint(x: CGFloat(clamped) * stride, y: 0)
                    : CGPoint(x: 0, y: CGFloat(clamped) * stride)
                if abs(contentOffset.x - expected.x) > 0.5 || abs(contentOffset.y - expected.y) > 0.5 {
                    contentOffset = expected
                }
            }
        }
        publishPosition()
    }

    public func scrollViewWillEndDragging(
        _ scrollView: UIScrollView,
        withVelocity velocity: CGPoint,
        targetContentOffset: UnsafeMutablePointer<CGPoint>
    ) {
        guard !isPagingEnabled else { return }
        let pages = pageViews()
        guard pages.count > 1 else { return }
        let stride = pageStride()
        let rawOffset = props.axis == .horizontal ? targetContentOffset.pointee.x : targetContentOffset.pointee.y
        let rawVel = props.axis == .horizontal ? velocity.x : velocity.y
        var targetPage: Int
        if abs(rawVel) >= 0.3 {
            targetPage = activePage + (rawVel > 0 ? 1 : -1)
        } else {
            targetPage = Int((rawOffset / stride).rounded())
        }
        targetPage = max(0, min(pages.count - 1, targetPage))
        let snapped = CGFloat(targetPage) * stride
        if props.axis == .horizontal {
            targetContentOffset.pointee.x = snapped
        } else {
            targetContentOffset.pointee.y = snapped
        }
    }

    public func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        settleCurrentPage()
    }

    public func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate {
            settleCurrentPage()
        }
    }

    public func scrollViewDidEndScrollingAnimation(_ scrollView: UIScrollView) {
        isProgrammaticScroll = false
        settleCurrentPage()
    }

    private func settleCurrentPage() {
        let pages = pageViews()
        guard !pages.isEmpty else { return }
        let stride = pageStride()
        let pos = props.axis == .horizontal ? contentOffset.x : contentOffset.y
        let settled = max(0, min(pages.count - 1, Int((pos / stride).rounded())))
        pendingPageSync = false
        requestedPage = settled
        if settled != activePage {
            activePage = settled
            onPageHandler?(Int32(settled))
        }
    }
}

public final class PagerUIKitBinding: UIKitComponentBinding {
    public let codec = PagerCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["pager"]

    public init(id: String = "@perigee/uikit-pager", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<PagerProps>) -> UIView {
        PerigeePagerView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<PagerProps>) {
        guard let pager = view as? PerigeePagerView else { return }
        pager.configure(
            props: scope.props,
            scope: scope.node.surfaceID,
            onPage: scope.emitter.handles(PagerEvents.onPage)
                ? { page in scope.emitter.emit(PagerCodec.onPage(page: page)) }
                : nil,
            onProgress: scope.emitter.handles(PagerEvents.onScrollProgress)
                ? { position in scope.emitter.emit(PagerCodec.onScrollProgress(position: position)) }
                : nil
        )
        SharedViewStyle.applyAccessibility(to: pager, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<PagerProps>) {
        view.setNeedsDisplay()
    }
}

// MARK: - 5. Image (UIImageView with fit/tint, data URI, and sandbox file:// decoding)

internal func decodeBoundedUIImage(_ data: Data) -> UIImage? {
    guard let source = CGImageSourceCreateWithData(data as CFData, nil),
          let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
          let width = properties[kCGImagePropertyPixelWidth] as? Int,
          let height = properties[kCGImagePropertyPixelHeight] as? Int,
          ImageSources.validDimensions(width: width, height: height)
    else {
        return nil
    }
    return UIImage(data: data)
}

internal func loadLocalUIImage(source: String, sandboxRoots: [URL] = ImageSources.defaultSandboxRoots()) -> UIImage? {
    switch ImageSources.resolve(source, sandboxRoots: sandboxRoots) {
    case .none:
        return nil
    case .bytes(let data):
        return decodeBoundedUIImage(data)
    case .resource(let name):
        return UIImage(systemName: name) ?? UIImage(named: name)
    }
}

internal func isHeavyImageSource(_ source: String) -> Bool {
    let lower = source.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    return lower.hasPrefix("data:") || lower.hasPrefix("file:")
}

public final class PerigeeImageView: UIImageView {
    private var loadedSource: String?
    private var loadedFile: String?
    private var loadedBaseImage: UIImage?
    private var currentTint: ColorValue?
    private var currentTheme: UIKitTheme?
    private var decodeGeneration: UInt64 = 0
    private var decodeInFlight: Bool = false

    public override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    internal func cancelPendingDecode() {
        decodeGeneration &+= 1
        decodeInFlight = false
    }

    private func applyCurrentImage() {
        if let tint = currentTint, let theme = currentTheme {
            image = loadedBaseImage?.withRenderingMode(.alwaysTemplate)
            tintColor = theme.resolve(tint)
        } else {
            image = loadedBaseImage
            tintColor = nil
        }
    }

    func bindImage(scope: UIKitNodeScope<ImageProps>) {
        currentTheme = scope.theme
        currentTint = scope.props.tint
        switch scope.props.fit {
        case .contain: contentMode = .scaleAspectFit
        case .cover: contentMode = .scaleAspectFill
        case .fill: contentMode = .scaleToFill
        case .none: contentMode = .center
        }
        let file = PerigeeImageSources.storedId(source: scope.props.source, file: scope.props.file)
        let targetChanged = loadedSource != scope.props.source || loadedFile != file
        // A stored file may be written after its ID is first shown, so a miss is tried again.
        if targetChanged || (file != nil && loadedBaseImage == nil && !decodeInFlight) {
            loadedSource = scope.props.source
            loadedFile = file
            decodeGeneration &+= 1
            let gen = decodeGeneration
            if targetChanged {
                loadedBaseImage = nil
                image = nil
            }
            if let file {
                decodeInFlight = true
                PerigeeImageSources.decodeAsync(file) { [weak self] decoded in
                    guard let self, self.decodeGeneration == gen else { return }
                    self.decodeInFlight = false
                    self.loadedBaseImage = decoded
                    self.applyCurrentImage()
                    self.setNeedsDisplay()
                }
            } else if isHeavyImageSource(scope.props.source) {
                let src = scope.props.source
                let cacheKey = "src:\(src)"
                if let cached = PerigeeImageSources.cachedImage(forKey: cacheKey) {
                    decodeInFlight = false
                    loadedBaseImage = cached
                } else {
                    decodeInFlight = true
                    let roots = ImageSources.defaultSandboxRoots()
                    PerigeeImageSources.decodeQueue.async { [weak self] in
                        let decoded = loadLocalUIImage(source: src, sandboxRoots: roots)
                        if let decoded {
                            PerigeeImageSources.cacheImage(decoded, forKey: cacheKey)
                        }
                        DispatchQueue.main.async {
                            guard let self, self.decodeGeneration == gen else { return }
                            self.decodeInFlight = false
                            self.loadedBaseImage = decoded
                            self.applyCurrentImage()
                            self.setNeedsDisplay()
                        }
                    }
                }
            } else {
                decodeInFlight = false
                loadedBaseImage = loadLocalUIImage(source: scope.props.source)
            }
        }
        applyCurrentImage()
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: scope.shared,
            node: scope.node,
            defaultLabel: scope.props.alt,
            defaultTraits: [.image]
        )
    }

    func updateAppearanceOnly(scope: UIKitNodeScope<ImageProps>) {
        currentTheme = scope.theme
        tintColor = currentTint.map { scope.theme.resolve($0) }
        setNeedsDisplay()
    }
}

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
        PerigeeImageView(frame: .zero)
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ImageProps>) {
        guard let imageView = view as? PerigeeImageView else { return }
        imageView.bindImage(scope: scope)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ImageProps>) {
        guard let imageView = view as? PerigeeImageView else { return }
        imageView.updateAppearanceOnly(scope: scope)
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

    func updateAppearanceOnly(theme: UIKitTheme) {
        onTintColor = theme.resolve(.accent, .fill)
        setNeedsDisplay()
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

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<SwitchProps>) {
        guard let sw = view as? PerigeeSwitchView else { return }
        sw.updateAppearanceOnly(theme: scope.theme)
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

    func updateAppearanceOnly(theme: UIKitTheme) {
        minimumTrackTintColor = theme.resolve(.accent, .fill)
        setNeedsDisplay()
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

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<SliderProps>) {
        guard let slider = view as? PerigeeSliderView else { return }
        slider.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 8. TextInput (UITextField with markedTextRange IME deferral, editSeq guard, UTF-16 clamping, reportSize)

public final class PerigeeTextInputView: UITextField, UITextFieldDelegate {
    public private(set) var localEditSeq: Int32 = 0
    public private(set) var lastAppliedSeq: Int32 = 0
    private var pendingReplacement: (value: String, seq: Int32)?
    private var editorText: String = ""
    private var lastProgrammaticValue: String = ""
    private var pendingUserEdits: [String] = []
    private var wasComposing: Bool = false
    private var markedTextActive: Bool = false
    private var isSyncingFromEngine: Bool = false
    private var emitter: UIKitEmitter?
    private var reportSizeCallback: ((Int32, Int32) -> Void)?
    private var scale: CGFloat = 1.0
    private var currentMeasureRev: UInt64?
    private var lastReportedMeasureRev: UInt64?
    private var lastReportedPx: (Int32, Int32) = (0, 0)

    private var isEffectivelyComposing: Bool {
        markedTextRange != nil || markedTextActive
    }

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
        self.currentMeasureRev = scope.measureRev
        self.reportSizeCallback = { widthPx, heightPx in
            scope.reportSize(widthPx: widthPx, heightPx: heightPx)
        }

        isEnabled = !props.disabled
        let effectivePlaceholder = props.placeholder ?? (props.label.isEmpty ? nil : props.label)
        let fontScale = Double(scope.surroundings?.environment.fontScale ?? 1.0)
            * Double(scope.surroundings?.displayScale ?? 1.0)
        let targetFont = scope.surroundings?.textPort?.resolvedControlFont(
            role: .body,
            size: 16,
            weight: 400,
            fontScale: fontScale
        ) ?? UIFont.systemFont(ofSize: max(1, CGFloat(16.0 * max(0.1, fontScale))), weight: .regular)
        if font?.fontName != targetFont.fontName || abs((font?.pointSize ?? 0) - targetFont.pointSize) > 0.25 {
            font = targetFont
        }
        if let ph = effectivePlaceholder {
            let phColor = theme.resolve(.surface, .ink).withAlphaComponent(0.55)
            let desired = NSAttributedString(
                string: ph,
                attributes: [.font: targetFont, .foregroundColor: phColor]
            )
            if attributedPlaceholder != desired {
                attributedPlaceholder = desired
            }
        } else if placeholder != nil || attributedPlaceholder != nil {
            attributedPlaceholder = nil
            placeholder = nil
        }
        if isSecureTextEntry != (props.secure || props.contentType == .password || props.contentType == .newPassword) {
            isSecureTextEntry = props.secure || props.contentType == .password || props.contentType == .newPassword
        }
        switch props.variant {
        case .borderless:
            borderStyle = .none
            backgroundColor = .clear
        case .filled:
            borderStyle = .none
            backgroundColor = theme.resolve(.surfaceHighest, .fill)
            layer.cornerRadius = 6
        case .outlined:
            borderStyle = .roundedRect
            backgroundColor = .clear
        }
        switch props.contentType {
        case .username: textContentType = .username
        case .password: textContentType = .password
        case .newPassword: textContentType = .newPassword
        case .oneTimeCode: textContentType = .oneTimeCode
        case .email: textContentType = .emailAddress; keyboardType = .emailAddress
        case .none: textContentType = nil; keyboardType = .default
        }
        switch props.capitalization {
        case .none: autocapitalizationType = .none
        case .characters: autocapitalizationType = .allCharacters
        case .words: autocapitalizationType = .words
        case .sentences: autocapitalizationType = .sentences
        }
        autocorrectionType = props.autocorrect ? .default : .no
        switch props.imeAction {
        case .done: returnKeyType = .done
        case .next: returnKeyType = .next
        case .search: returnKeyType = .search
        case .send: returnKeyType = .send
        case .go: returnKeyType = .go
        case .default: returnKeyType = .default
        }
        textColor = theme.resolve(.surface, .ink)
        tintColor = theme.resolve(.accent, .fill)
        if !props.leadingIcon.isEmpty, let img = PerigeeIcons.uiImage(named: props.leadingIcon, filled: false, pointSize: 18) {
            let iv = UIImageView(image: img)
            iv.contentMode = .center
            iv.tintColor = props.error.isEmpty ? theme.palette.outline : theme.resolve(.critical, .fill)
            iv.frame = CGRect(x: 0, y: 0, width: 28, height: 24)
            leftView = iv
            leftViewMode = .always
        } else {
            leftView = nil
            leftViewMode = .never
        }
        if !props.trailingIcon.isEmpty, let img = PerigeeIcons.uiImage(named: props.trailingIcon, filled: false, pointSize: 18) {
            let iv = UIImageView(image: img)
            iv.contentMode = .center
            iv.tintColor = props.error.isEmpty ? theme.palette.outline : theme.resolve(.critical, .fill)
            iv.frame = CGRect(x: 0, y: 0, width: 28, height: 24)
            rightView = iv
            rightViewMode = .always
        } else {
            rightView = nil
            rightViewMode = .never
        }
        if !props.error.isEmpty {
            layer.borderColor = theme.resolve(.critical, .fill).cgColor
            layer.borderWidth = 1.5
            layer.cornerRadius = 8
        } else {
            layer.borderWidth = 0
            layer.borderColor = nil
        }

        applyProgrammatic(value: props.value, editSeq: props.editSeq)

        var traits: UIAccessibilityTraits = []
        if props.disabled { traits.insert(.notEnabled) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: scope.shared,
            node: scope.node,
            defaultLabel: props.label.isEmpty ? props.placeholder : props.label,
            defaultTraits: traits
        )
        accessibilityHint = props.error.isEmpty ? nil : props.error

        reportIntrinsicSizeIfNeeded()
    }

    /// Paint-only update: resolves text and cursor colors without triggering layout or island reporting.
    func updateAppearanceOnly(theme: UIKitTheme) {
        textColor = theme.resolve(.surface, .ink)
        tintColor = theme.resolve(.accent, .fill)
        setNeedsDisplay()
    }

    @discardableResult
    private func applyProgrammatic(value: String, editSeq: Int32) -> Bool {
        // Untracked controlled inputs (`edit_seq == 0` when the pack only binds `value = v`):
        // ignore stale echoes of the user's own earlier keystrokes while still honoring genuine
        // external replacements (e.g. a Clear button setting `value = ""`).
        if editSeq == 0 && lastAppliedSeq == 0 && localEditSeq > 0 {
            if value == (text ?? "") {
                lastProgrammaticValue = value
                pendingUserEdits.removeAll(keepingCapacity: true)
                return false
            }
            if let idx = pendingUserEdits.firstIndex(of: value) {
                pendingUserEdits.removeFirst(idx + 1)
                lastProgrammaticValue = value
                return false
            }
            if value == lastProgrammaticValue {
                return false
            }
            if isEffectivelyComposing {
                pendingReplacement = (value, 0)
                lastProgrammaticValue = value
                return false
            }
            lastProgrammaticValue = value
            pendingUserEdits.removeAll(keepingCapacity: true)
            applyProgrammaticImmediately(value: value, editSeq: 0)
            return true
        }
        // Reject stale programmatic updates whose editSeq precedes live local edits or last applied seq.
        guard editSeq >= localEditSeq && editSeq >= lastAppliedSeq else {
            return false
        }
        if isEffectivelyComposing {
            if pendingReplacement == nil || editSeq >= pendingReplacement!.seq {
                pendingReplacement = (value, editSeq)
            }
            return false
        }
        if (text ?? "") == value && editSeq == lastAppliedSeq {
            lastProgrammaticValue = value
            pendingUserEdits.removeAll(keepingCapacity: true)
            return false
        }
        lastProgrammaticValue = value
        pendingUserEdits.removeAll(keepingCapacity: true)
        applyProgrammaticImmediately(value: value, editSeq: editSeq)
        return true
    }

    private func applyProgrammaticImmediately(value: String, editSeq: Int32) {
        isSyncingFromEngine = true
        defer { isSyncingFromEngine = false }
        if text != value {
            text = value
        }
        editorText = value
        lastProgrammaticValue = value
        pendingUserEdits.removeAll(keepingCapacity: true)
        lastAppliedSeq = max(lastAppliedSeq, editSeq)
        localEditSeq = max(localEditSeq, editSeq)
        pendingReplacement = nil
        wasComposing = false
        markedTextActive = false
    }

    func resetEditState(value: String = "", editSeq: Int32 = 0) {
        isSyncingFromEngine = true
        defer { isSyncingFromEngine = false }
        localEditSeq = editSeq
        lastAppliedSeq = editSeq
        pendingReplacement = nil
        wasComposing = false
        markedTextActive = false
        lastReportedMeasureRev = nil
        lastReportedPx = (0, 0)
        if text != value {
            text = value
        }
        editorText = value
        lastProgrammaticValue = value
        pendingUserEdits.removeAll(keepingCapacity: true)
    }

    public func reportIntrinsicSizeIfNeeded() {
        guard currentMeasureRev != nil else { return }
        let fitting = sizeThatFits(CGSize(width: max(bounds.width, 120), height: CGFloat.greatestFiniteMagnitude))
        let wPx = Int32(ceil(max(44, fitting.width) * scale))
        let hPx = Int32(ceil(max(44, fitting.height) * scale))
        if lastReportedMeasureRev != currentMeasureRev || lastReportedPx != (wPx, hPx) {
            lastReportedMeasureRev = currentMeasureRev
            lastReportedPx = (wPx, hPx)
            reportSizeCallback?(wPx, hPx)
        }
    }

    /// Clamps a UTF-16 selection offset safely within `[0, text.utf16.count]` without splitting surrogate pairs.
    public static func clampUTF16(_ offset: Int, in text: String) -> Int32 {
        let utf16 = Array(text.utf16)
        let clamped = max(0, min(offset, utf16.count))
        if clamped > 0 && clamped < utf16.count {
            let prev = utf16[clamped - 1]
            let curr = utf16[clamped]
            if (0xD800...0xDBFF).contains(prev) && (0xDC00...0xDFFF).contains(curr) {
                return Int32(clamped - 1)
            }
        }
        return Int32(clamped)
    }

    public override func setMarkedText(_ markedText: String?, selectedRange: NSRange) {
        super.setMarkedText(markedText, selectedRange: selectedRange)
        markedTextActive = (markedTextRange != nil) || (markedText != nil && !(markedText?.isEmpty ?? true))
        processUserEdit(composing: isEffectivelyComposing)
    }

    public override func unmarkText() {
        super.unmarkText()
        markedTextActive = (markedTextRange != nil)
        processUserEdit(composing: isEffectivelyComposing)
    }

    public override func insertText(_ text: String) {
        super.insertText(text)
        if markedTextRange == nil {
            markedTextActive = false
        }
        processUserEdit(composing: isEffectivelyComposing)
    }

    @objc private func handleEditingChanged() {
        if isFirstResponder && markedTextRange == nil {
            markedTextActive = false
        }
        processUserEdit(composing: isEffectivelyComposing)
    }

    private func processUserEdit(composing: Bool) {
        guard !isSyncingFromEngine else { return }
        let current = text ?? ""
        let textChanged = current != editorText
        let compositionEnded = wasComposing && !composing

        editorText = current
        wasComposing = composing

        if textChanged {
            localEditSeq += 1
            pendingUserEdits.append(current)
            if pendingUserEdits.count > 64 {
                pendingUserEdits.removeFirst()
            }
            emitCurrentEdit(text: current, seq: localEditSeq)
            reportIntrinsicSizeIfNeeded()
        }

        if compositionEnded {
            flushPendingReplacementIfValid()
        }
    }

    private func flushPendingReplacementIfValid() {
        guard !isEffectivelyComposing, let pending = pendingReplacement else { return }
        pendingReplacement = nil
        if pending.seq == 0 || (pending.seq >= localEditSeq && pending.seq >= lastAppliedSeq) {
            applyProgrammaticImmediately(value: pending.value, editSeq: pending.seq)
            reportIntrinsicSizeIfNeeded()
        }
    }

    private func emitCurrentEdit(text current: String, seq: Int32) {
        let startUTF16: Int32
        let endUTF16: Int32
        if let selectedRange = selectedTextRange {
            let s = offset(from: beginningOfDocument, to: selectedRange.start)
            let e = offset(from: beginningOfDocument, to: selectedRange.end)
            let clampedS = Self.clampUTF16(s, in: current)
            let clampedE = Self.clampUTF16(e, in: current)
            startUTF16 = min(clampedS, clampedE)
            endUTF16 = max(clampedS, clampedE)
        } else {
            let end = Int32(current.utf16.count)
            startUTF16 = end
            endUTF16 = end
        }
        emitter?.emit(TextInputCodec.onEdit(
            text: current,
            seq: seq,
            selectionStart: startUTF16,
            selectionEnd: endUTF16
        ))
    }

    public func textFieldDidEndEditing(_ textField: UITextField) {
        markedTextActive = false
        wasComposing = false
        flushPendingReplacementIfValid()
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

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<TextInputProps>) {
        guard let input = view as? PerigeeTextInputView else { return }
        input.updateAppearanceOnly(theme: scope.theme)
    }

    public func reset(scope: UIKitNodeScope<TextInputProps>) {
        if let input = scope.node.view as? PerigeeTextInputView {
            input.resetEditState(value: scope.props.value, editSeq: scope.props.editSeq)
        }
    }
}

// MARK: - 9. List (Virtualized UIScrollView with windowOffset childContainer, scrollRevision viewportTop & viewport reporting)

public final class PerigeeListView: UIScrollView, UIScrollViewDelegate {
    private static let movingThrottlePx: Int32 = 8

    /// Subview positioned at `props.windowOffset` that hosts mounted virtualized rows.
    public let contentContainer = UIView()

    private var emitter: UIKitEmitter?
    private var currentProps = ListProps()
    private var scale: CGFloat = 1.0
    private var appliedScrollRevision: Int32?
    private var isApplyingProgrammaticOffset: Bool = false
    private var lastViewportSizePt: CGSize = .zero
    private var lastReportedDimensions: (mainPx: Int32, crossPx: Int32, axis: ListAxis)?
    private var lastReportedTopPx: Int32?
    private var lastOffset: CGFloat = 0
    private var lastTimestamp: TimeInterval = 0
    private var reporter = ScrollReporter()
    private let requests = ScrollRequests()
    private var motion = MotionScheme()

    public override init(frame: CGRect) {
        super.init(frame: frame)
        delegate = self
        contentContainer.translatesAutoresizingMaskIntoConstraints = true
        addSubview(contentContainer)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override var frame: CGRect {
        didSet {
            if frame.size != oldValue.size && bounds.width > 0 && bounds.height > 0 {
                lastViewportSizePt = bounds.size
                emitViewportForCurrentSizeIfNeeded()
            }
        }
    }

    public override var bounds: CGRect {
        didSet {
            if bounds.size != oldValue.size && bounds.width > 0 && bounds.height > 0 {
                lastViewportSizePt = bounds.size
                emitViewportForCurrentSizeIfNeeded()
            }
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if bounds.width > 0 && bounds.height > 0 {
            lastViewportSizePt = bounds.size
            emitViewportForCurrentSizeIfNeeded()
        }
        // The rows of the message that asked for it are in place now.
        requests.run(
            in: self,
            horizontal: currentProps.axis == .horizontal,
            displayScale: 1,
            motion: motion,
            children: { contentContainer.subviews },
            onEnd: { [weak self] in self?.settle() }
        )
    }

    func configure(props: ListProps, scope: UIKitNodeScope<ListProps>) {
        self.currentProps = props
        self.emitter = scope.emitter
        self.scale = scope.surroundings?.scale ?? 1.0
        motion = scope.theme.motion
        requests.update(
            sequence: props.scrollToSeq,
            offset: props.scrollToY,
            index: props.scrollToIndex,
            animated: props.scrollAnimated
        )
        setNeedsLayout()
        alwaysBounceVertical = props.axis == .vertical
        alwaysBounceHorizontal = props.axis == .horizontal
        let refreshEnabled = props.axis == .vertical && (scope.emitter.handles(ListEvents.onRefresh) || props.refreshing)
        if refreshEnabled {
            if refreshControl == nil {
                let control = UIRefreshControl()
                control.addAction(UIAction { [weak self] _ in
                    self?.emitter?.emit(ListCodec.onRefresh())
                }, for: .valueChanged)
                refreshControl = control
            }
            refreshControl?.tintColor = scope.theme.resolve(.accent, .fill)
            if props.refreshing {
                if refreshControl?.isRefreshing == false { refreshControl?.beginRefreshing() }
            } else if refreshControl?.isRefreshing == true {
                refreshControl?.endRefreshing()
            }
        } else if refreshControl != nil {
            refreshControl?.endRefreshing()
            refreshControl = nil
        }

        let viewportW = CGFloat(scope.rect.width) / scale
        let viewportH = CGFloat(scope.rect.height) / scale
        lastViewportSizePt = CGSize(width: viewportW, height: viewportH)

        let nextContentSize: CGSize
        if let extent = props.contentExtent {
            let extentPt = CGFloat(extent.isFinite ? max(0, extent) : 0)
            if props.axis == .vertical {
                nextContentSize = CGSize(width: viewportW, height: max(viewportH, extentPt))
            } else {
                nextContentSize = CGSize(width: max(viewportW, extentPt), height: viewportH)
            }
        } else if let content = scope.contentSize {
            nextContentSize = CGSize(
                width: CGFloat(content.width) / scale,
                height: CGFloat(content.height) / scale
            )
        } else {
            nextContentSize = CGSize(width: viewportW, height: viewportH)
        }
        if contentSize != nextContentSize {
            contentSize = nextContentSize
        }

        // Offset mounted child rectangles by logical windowOffset via the dedicated childContainer.
        let offsetPt = CGFloat(props.windowOffset.isFinite ? max(0, props.windowOffset) : 0)
        let targetContainerFrame: CGRect
        if props.axis == .vertical {
            targetContainerFrame = CGRect(
                x: 0,
                y: offsetPt,
                width: nextContentSize.width,
                height: max(0, nextContentSize.height - offsetPt)
            )
        } else {
            targetContainerFrame = CGRect(
                x: offsetPt,
                y: 0,
                width: max(0, nextContentSize.width - offsetPt),
                height: nextContentSize.height
            )
        }
        if contentContainer.frame != targetContainerFrame {
            contentContainer.frame = targetContainerFrame
        }

        // Apply viewportTop only on mount or when scrollRevision advances so live native scrolling is preserved.
        if props.contentExtent != nil && appliedScrollRevision != props.scrollRevision {
            appliedScrollRevision = props.scrollRevision
            let targetTopPt = CGFloat(props.viewportTop.isFinite ? max(0, props.viewportTop) : 0)
            let clampedOffset: CGPoint
            let mainClamped: CGFloat
            if props.axis == .vertical {
                let maxY = max(0, nextContentSize.height - viewportH)
                mainClamped = min(targetTopPt, maxY)
                clampedOffset = CGPoint(x: 0, y: mainClamped)
            } else {
                let maxX = max(0, nextContentSize.width - viewportW)
                mainClamped = min(targetTopPt, maxX)
                clampedOffset = CGPoint(x: mainClamped, y: 0)
            }
            isApplyingProgrammaticOffset = true
            if contentOffset != clampedOffset {
                setContentOffset(clampedOffset, animated: false)
            }
            isApplyingProgrammaticOffset = false
            lastOffset = mainClamped
            lastReportedTopPx = Int32(round(mainClamped * scale))
        }

        if props.scrollSeq > 0 && props.scrollSeq != lastListScrollSeq {
            lastListScrollSeq = props.scrollSeq
            applyListScrollCommand(props.scrollCommand, estimatedRowHeight: CGFloat(props.estimatedRowHeight))
        }

        SharedViewStyle.applyAccessibility(to: self, shared: scope.shared, node: scope.node)

        // Emit initial viewport on first valid non-zero size, or whenever viewport dimensions/axis change.
        let mainPx = props.axis == .vertical ? scope.rect.height : scope.rect.width
        let crossPx = props.axis == .vertical ? scope.rect.width : scope.rect.height
        emitViewportIfDimensionsChanged(mainPx: mainPx, crossPx: crossPx)
    }

    private var lastListScrollSeq: Int32 = 0
    private var lastExitAlwaysY: CGFloat = 0

    private func applyListScrollCommand(_ raw: String, estimatedRowHeight: CGFloat) {
        let parts = raw.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: ":")
        guard parts.count >= 2, let value = Double(parts[1]), value.isFinite, value >= 0 else { return }
        let animated = parts.count < 3 || (parts[2] != "0" && parts[2].lowercased() != "false")
        let kind = parts[0].lowercased()
        let maxX = max(0, contentSize.width - bounds.width)
        let maxY = max(0, contentSize.height - bounds.height)
        var target = contentOffset
        switch kind {
        case "y":
            target.y = min(maxY, max(0, CGFloat(value)))
        case "x":
            target.x = min(maxX, max(0, CGFloat(value)))
        case "index":
            let offset = CGFloat(max(0, Int(value.rounded()))) * max(1, estimatedRowHeight)
            if currentProps.axis == .horizontal {
                target.x = min(maxX, offset)
            } else {
                target.y = min(maxY, offset)
            }
        default:
            return
        }
        setContentOffset(target, animated: animated)
    }

    private func enclosingExitAlwaysTabs() -> PerigeeTabsView? {
        var cur = superview
        while let view = cur {
            if let tabs = view as? PerigeeTabsView, tabs.isExitAlwaysBarScroll {
                return tabs
            }
            cur = view.superview
        }
        return nil
    }

    func resetListState() {
        appliedScrollRevision = nil
        lastListScrollSeq = 0
        lastExitAlwaysY = 0
        lastReportedDimensions = nil
        lastReportedTopPx = nil
        lastOffset = 0
        lastTimestamp = 0
    }

    public func scrollViewDidScroll(_ scrollView: UIScrollView) {
        guard !isApplyingProgrammaticOffset else { return }
        if currentProps.axis == .vertical {
            let dy = contentOffset.y - lastExitAlwaysY
            lastExitAlwaysY = contentOffset.y
            if dy != 0 {
                enclosingExitAlwaysTabs()?.onNestedScrollDelta(dy, scrollY: contentOffset.y)
            }
            reporter.scrolled(self)
        }
        if let emitter, emitter.handles(ListEvents.onScroll) {
            let isVert = currentProps.axis == .vertical
            let offset = Double(isVert ? contentOffset.y : contentOffset.x)
            let vh = Double(isVert ? bounds.height : bounds.width)
            let ch = Double(isVert ? contentSize.height : contentSize.width)
            emitter.emit(ListCodec.onScroll(offset: offset, viewportHeight: vh, contentHeight: ch))
        }
        emitViewport(moving: isDragging || isDecelerating || requests.isGliding)
    }

    private func settle() {
        if currentProps.axis == .vertical {
            enclosingExitAlwaysTabs()?.onNestedScrollSettled(scrollY: contentOffset.y)
        }
        emitViewport(moving: false)
        if currentProps.axis == .vertical { reporter.settled(self) }
    }


    public func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate {
            settle()
        }
    }

    public func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        settle()
    }

    private func emitViewportForCurrentSizeIfNeeded() {
        guard !isApplyingProgrammaticOffset else { return }
        let mainPt = currentProps.axis == .vertical ? bounds.height : bounds.width
        let crossPt = currentProps.axis == .vertical ? bounds.width : bounds.height
        let mainPx = Int32(round(mainPt * scale))
        let crossPx = Int32(round(crossPt * scale))
        emitViewportIfDimensionsChanged(mainPx: mainPx, crossPx: crossPx)
    }

    private func emitViewportIfDimensionsChanged(mainPx: Int32, crossPx: Int32) {
        guard mainPx > 0 && crossPx > 0 else { return }
        guard let emitter, emitter.handles(ListEvents.onViewport) else { return }
        let nextDims = (mainPx: mainPx, crossPx: crossPx, axis: currentProps.axis)
        if let prev = lastReportedDimensions,
           prev.mainPx == nextDims.mainPx && prev.crossPx == nextDims.crossPx && prev.axis == nextDims.axis {
            return
        }
        let mainOffset = max(0, currentProps.axis == .vertical ? contentOffset.y : contentOffset.x)
        let topPx = Int32(round(mainOffset * scale))
        lastReportedDimensions = nextDims
        lastReportedTopPx = topPx
        lastOffset = mainOffset
        lastTimestamp = ProcessInfo.processInfo.systemUptime
        emitter.emit(ListCodec.onViewport(
            topPx: topPx,
            heightPx: mainPx,
            velocity: 0.0,
            density: Double(scale),
            overscan: currentProps.overscan,
            scrollRevision: currentProps.scrollRevision,
            crossPx: crossPx
        ))
    }

    public func emitViewport(moving: Bool = false) {
        guard let emitter, emitter.handles(ListEvents.onViewport) else { return }
        let viewportSize = (bounds.width > 0 && bounds.height > 0) ? bounds.size : lastViewportSizePt
        let mainExtent = currentProps.axis == .vertical ? viewportSize.height : viewportSize.width
        let crossExtent = currentProps.axis == .vertical ? viewportSize.width : viewportSize.height
        let mainPx = Int32(round(mainExtent * scale))
        let crossPx = Int32(round(crossExtent * scale))
        guard mainPx > 0 && crossPx > 0 else { return }

        let now = ProcessInfo.processInfo.systemUptime
        let mainOffset = max(0, currentProps.axis == .vertical ? contentOffset.y : contentOffset.x)
        let topPx = Int32(round(mainOffset * scale))
        let nextDims = (mainPx: mainPx, crossPx: crossPx, axis: currentProps.axis)
        let dimsChanged = lastReportedDimensions.map {
            $0.mainPx != nextDims.mainPx || $0.crossPx != nextDims.crossPx || $0.axis != nextDims.axis
        } ?? true

        if !dimsChanged, let prevTop = lastReportedTopPx {
            if topPx == prevTop || (moving && abs(topPx - prevTop) < Self.movingThrottlePx) {
                return
            }
        }

        let dt = max(0.001, now - lastTimestamp)
        let velocity = lastTimestamp > 0 ? Double((mainOffset - lastOffset) * scale / CGFloat(dt)) : 0.0
        lastOffset = mainOffset
        lastTimestamp = now
        lastReportedDimensions = nextDims
        lastReportedTopPx = topPx

        emitter.emit(ListCodec.onViewport(
            topPx: topPx,
            heightPx: mainPx,
            velocity: velocity,
            density: Double(scale),
            overscan: currentProps.overscan,
            scrollRevision: currentProps.scrollRevision,
            crossPx: crossPx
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

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ListProps>) {
        view.setNeedsDisplay()
    }

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeListView)?.contentContainer ?? view
    }

    public func reset(scope: UIKitNodeScope<ListProps>) {
        if let list = scope.node.view as? PerigeeListView {
            list.resetListState()
        }
    }
}

// MARK: - 14. Segmented (UISegmentedControl)

func parseUIKitSegmentedOptions(_ raw: String) -> [String] {
    let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    if trimmed.isEmpty { return [] }
    let separator: Character = trimmed.contains("|") ? "|" : ","
    return trimmed
        .split(separator: separator, omittingEmptySubsequences: false)
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
}

private func parseUIKitDelimitedPreserveEmpty(_ raw: String) -> [String] {
    if raw.isEmpty { return [] }
    let separator: Character = raw.contains("|") ? "|" : ","
    return raw
        .split(separator: separator, omittingEmptySubsequences: false)
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
}

private func makeSegmentCompositeImage(icon: UIImage, title: String) -> UIImage {
    let font = UIFont.systemFont(ofSize: 13, weight: .medium)
    let titleSize = (title as NSString).size(withAttributes: [.font: font])
    let gap: CGFloat = title.isEmpty ? 0 : 5
    let iconSize = icon.size
    let totalW = ceil(iconSize.width + gap + titleSize.width)
    let totalH = ceil(max(iconSize.height, titleSize.height))
    let renderer = UIGraphicsImageRenderer(size: CGSize(width: max(1, totalW), height: max(1, totalH)))
    let img = renderer.image { _ in
        let iconRect = CGRect(x: 0, y: (totalH - iconSize.height) * 0.5, width: iconSize.width, height: iconSize.height)
        icon.withTintColor(.label, renderingMode: .alwaysTemplate).draw(in: iconRect)
        if !title.isEmpty {
            let textRect = CGRect(x: iconSize.width + gap, y: (totalH - titleSize.height) * 0.5, width: titleSize.width, height: titleSize.height)
            (title as NSString).draw(in: textRect, withAttributes: [.font: font, .foregroundColor: UIColor.label])
        }
    }
    return img.withRenderingMode(.alwaysTemplate)
}

public final class PerigeeSegmentedView: UIView, PagerFollower {
    public let segmentedControl = UISegmentedControl()
    /// The selection while it follows a pager. The native one only knows whole segments.
    private let followPill = UIView()
    private var followed: Double?
    private var pillColor: UIColor = .clear
    private(set) var followedPager: String = ""
    private(set) var pagerScope: ObjectIdentifier?
    private var options: [String] = []
    private var icons: [String] = []
    private var iconPaths: [String] = []
    private var changeHandler: ((String, Int32) -> Void)?
    private var isSyncing: Bool = false

    public override init(frame: CGRect) {
        super.init(frame: frame)
        segmentedControl.addAction(
            UIAction { [weak self] _ in
                self?.handleValueChanged()
            },
            for: .valueChanged
        )
        followPill.isHidden = true
        followPill.isUserInteractionEnabled = false
        followPill.layer.cornerCurve = .continuous
        addSubview(followPill)
        addSubview(segmentedControl)
    }

    func pagerMoved(to position: Double?) {
        followed = position
        syncFollowedSelection()
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        PagerLinks.shared.sync(self)
    }

    private func syncFollowedSelection() {
        let count = segmentedControl.numberOfSegments
        guard let followed, count > 0, bounds.width > 0 else {
            followPill.isHidden = true
            segmentedControl.selectedSegmentTintColor = pillColor
            return
        }
        let at = min(Double(count - 1), max(0, followed))
        followPill.isHidden = false
        followPill.backgroundColor = pillColor
        segmentedControl.selectedSegmentTintColor = .clear
        let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
        let cell = segmentedControl.frame.width / CGFloat(count)
        let x = segmentedControl.frame.minX + cell * CGFloat(rtl ? Double(count - 1) - at : at)
        followPill.frame = CGRect(x: x, y: segmentedControl.frame.minY, width: cell, height: segmentedControl.frame.height)
            .insetBy(dx: 2, dy: 2)
        followPill.layer.cornerRadius = PerigeeGlass.isLiquidGlassAvailable ? followPill.bounds.height / 2 : 7
        // The label colors change halfway, as the pill passes from one segment to the next.
        let nearest = Int(at.rounded())
        if segmentedControl.selectedSegmentIndex != nearest {
            isSyncing = true
            segmentedControl.selectedSegmentIndex = nearest
            isSyncing = false
        }
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let height = min(bounds.height, max(32, bounds.height))
        let y = (bounds.height - height) / 2
        segmentedControl.frame = CGRect(x: 0, y: y, width: bounds.width, height: height)
        if followed != nil { syncFollowedSelection() }
    }

    func configure(
        props: SegmentedProps,
        theme: UIKitTheme,
        emitter: UIKitEmitter,
        shared: SharedProps,
        node: UIKitNode
    ) {
        let nextOptions = parseUIKitSegmentedOptions(props.options)
        let nextIcons = parseUIKitDelimitedPreserveEmpty(props.icons)
        let nextIconPaths = props.iconPaths.isEmpty ? [] : props.iconPaths
            .split(separator: "|", omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        isSyncing = true
        defer { isSyncing = false }

        if nextOptions != options || nextIcons != icons || nextIconPaths != iconPaths {
            options = nextOptions
            icons = nextIcons
            iconPaths = nextIconPaths
            segmentedControl.removeAllSegments()
            for (index, option) in nextOptions.enumerated() {
                let iconPath = index < nextIconPaths.count ? nextIconPaths[index] : ""
                let iconName = index < nextIcons.count ? nextIcons[index] : ""
                let resolvedImage: UIImage?
                if !iconPath.isEmpty {
                    resolvedImage = PerigeeIcons.uiImage(svgPathData: iconPath, filled: false, pointSize: 18)
                } else if !iconName.isEmpty {
                    resolvedImage = PerigeeIcons.uiImage(named: iconName, filled: false, pointSize: 18)
                } else {
                    resolvedImage = nil
                }
                if let img = resolvedImage {
                    let composite = makeSegmentCompositeImage(icon: img, title: option)
                    segmentedControl.insertSegment(with: composite, at: index, animated: false)
                    segmentedControl.setEnabled(true, forSegmentAt: index)
                } else {
                    segmentedControl.insertSegment(withTitle: option, at: index, animated: false)
                }
            }
        }

        let targetIndex = nextOptions.firstIndex(of: props.selected) ?? UISegmentedControl.noSegment
        followedPager = props.follow
        pagerScope = node.surfaceID
        followed = PagerLinks.shared.position(for: self)
        if followed == nil, segmentedControl.selectedSegmentIndex != targetIndex {
            segmentedControl.selectedSegmentIndex = targetIndex
        }

        segmentedControl.isEnabled = !props.disabled
        isUserInteractionEnabled = !props.disabled
        alpha = props.disabled ? 0.5 : CGFloat(max(0, min(1, shared.opacity)))
        changeHandler = { value, index in
            emitter.emit(SegmentedCodec.onChange(value: value, index: index))
        }

        applyTheme(theme)
        PagerLinks.shared.sync(self)

        var traits: UIAccessibilityTraits = []
        if props.disabled { traits.insert(.notEnabled) }
        SharedViewStyle.applyAccessibility(
            to: segmentedControl,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let accent = theme.resolve(.accent, .fill)
        let accentInk = theme.resolve(.accent, .ink)
        let surfaceInk = theme.resolve(.surface, .ink)
        let useAccentPill = theme.overrides(.accent)
        pillColor = useAccentPill ? accent : theme.palette.tonal
        syncFollowedSelection()
        segmentedControl.setTitleTextAttributes(
            [.foregroundColor: surfaceInk],
            for: .normal
        )
        segmentedControl.setTitleTextAttributes(
            [.foregroundColor: useAccentPill ? accentInk : theme.palette.tonalInk],
            for: .selected
        )
        segmentedControl.tintColor = accent
    }

    func handleValueChanged() {
        guard !isSyncing else { return }
        let idx = segmentedControl.selectedSegmentIndex
        guard idx >= 0 && idx < options.count else { return }
        changeHandler?(options[idx], Int32(idx))
    }
}

public final class SegmentedUIKitBinding: UIKitComponentBinding {
    public let codec = SegmentedCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "selection"]
    public let metrics: [String: ControlMetrics] = [
        "segmented": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 140, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-segmented", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<SegmentedProps>) -> UIView {
        PerigeeSegmentedView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<SegmentedProps>) {
        guard let seg = view as? PerigeeSegmentedView else { return }
        seg.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<SegmentedProps>) {
        guard let seg = view as? PerigeeSegmentedView else { return }
        seg.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 15. Progress (UIProgressView / UIActivityIndicatorView / CAShapeLayer)

public final class PerigeeProgressView: UIView {
    public let linearProgressView = UIProgressView(progressViewStyle: .default)
    public let activityIndicator = UIActivityIndicatorView(style: .medium)
    public let thresholdLayer = CAShapeLayer()
    public let stopDotLayer = CAShapeLayer()
    private let indeterminateTrack = UIView()
    private let indeterminateBar = UIView()
    private let circularTrackLayer = CAShapeLayer()
    private let circularProgressLayer = CAShapeLayer()
    private var currentProps: ProgressProps = ProgressCodec.shared.initial
    private var currentTheme: UIKitTheme = UIKitTheme(palette: .defaultLight)
    /// The determinate fraction on screen, on its way to the real one.
    private lazy var shown = SpringAnimation(0, threshold: 0.001) { [weak self] in self?.show(fraction: $0) }

    /// The first time on screen, the fraction grows from nothing.
    private var wasShown = false

    private static func progressShapeKind(_ shape: ProgressShape) -> ShapeKind? {
        switch shape {
        case .circle: return nil
        case .pill: return .pill
        case .cookie12: return .cookie12
        case .cookie9: return .cookie9
        case .cookie7: return .cookie7
        case .cookie6: return .cookie6
        case .cookie4: return .cookie4
        case .sunny: return .sunny
        case .clover4: return .clover4
        case .clover8: return .clover8
        case .softBurst: return .softBurst
        case .oval: return .oval
        case .diamond: return .diamond
        case .pentagon: return .pentagon
        case .gem: return .gem
        case .flower: return .flower
        case .burst: return .burst
        case .heart: return .heart
        }
    }

    private func show(fraction: Double) {
        let clamped = min(1, max(0, fraction))
        linearProgressView.progress = Float(clamped)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        circularProgressLayer.strokeEnd = CGFloat(clamped)
        CATransaction.commit()
    }

    public override init(frame: CGRect) {
        super.init(frame: frame)
        circularProgressLayer.strokeEnd = 0
        addSubview(linearProgressView)
        indeterminateTrack.clipsToBounds = true
        indeterminateTrack.addSubview(indeterminateBar)
        addSubview(indeterminateTrack)
        activityIndicator.hidesWhenStopped = true
        addSubview(activityIndicator)

        circularTrackLayer.fillColor = UIColor.clear.cgColor
        circularTrackLayer.lineCap = .round
        circularProgressLayer.fillColor = UIColor.clear.cgColor
        circularProgressLayer.lineCap = .round
        layer.addSublayer(circularTrackLayer)
        layer.addSublayer(circularProgressLayer)
        layer.addSublayer(stopDotLayer)
        layer.addSublayer(thresholdLayer)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let w = bounds.width
        let h = bounds.height
        let barH: CGFloat = currentProps.strokeWidth.map { min(h, max(1, CGFloat($0))) }
            ?? min(max(4, min(h, 6)), h)
        let barY = (h - barH) / 2
        linearProgressView.frame = CGRect(x: 0, y: barY, width: w, height: barH)
        indeterminateTrack.frame = CGRect(x: 0, y: barY, width: w, height: barH)
        indeterminateTrack.layer.cornerRadius = barH / 2
        indeterminateBar.frame = CGRect(x: 0, y: 0, width: max(12, w * 0.35), height: barH)
        indeterminateBar.layer.cornerRadius = barH / 2
        activityIndicator.center = CGPoint(x: w / 2, y: h / 2)

        let minDim = min(w, h)
        let lineWidth = currentProps.strokeWidth.map { min(minDim * 0.5, max(1, CGFloat($0))) }
            ?? min(4, max(1.5, minDim / 8))
        let ringCGPath: CGPath
        if let shapeKind = Self.progressShapeKind(currentProps.shape) {
            let box = max(1, minDim - lineWidth)
            let insetRect = CGRect(
                x: (w - box) * 0.5,
                y: (h - box) * 0.5,
                width: box,
                height: box
            )
            ringCGPath = SharedViewStyle.organicShapePath(for: shapeKind, in: insetRect) ?? UIBezierPath(
                arcCenter: CGPoint(x: w / 2, y: h / 2),
                radius: max(1, (minDim - lineWidth) / 2),
                startAngle: -.pi / 2,
                endAngle: 1.5 * .pi,
                clockwise: true
            ).cgPath
        } else {
            let radius = max(1, (minDim - lineWidth) / 2)
            let center = CGPoint(x: w / 2, y: h / 2)
            ringCGPath = UIBezierPath(
                arcCenter: center,
                radius: radius,
                startAngle: -.pi / 2,
                endAngle: 1.5 * .pi,
                clockwise: true
            ).cgPath
        }
        circularTrackLayer.lineWidth = lineWidth
        circularTrackLayer.lineJoin = .round
        circularTrackLayer.path = ringCGPath
        circularProgressLayer.lineWidth = lineWidth
        circularProgressLayer.lineJoin = .round
        circularProgressLayer.path = ringCGPath

        let isLinearDeterminate = currentProps.variant == .linear && currentProps.value != nil
        if isLinearDeterminate && currentProps.showStop && w > 8 {
            let dotR = min(2.0, barH * 0.45)
            stopDotLayer.isHidden = false
            stopDotLayer.path = UIBezierPath(
                ovalIn: CGRect(x: w - dotR * 2 - 1, y: h / 2 - dotR, width: dotR * 2, height: dotR * 2)
            ).cgPath
        } else {
            stopDotLayer.isHidden = true
        }
        if currentProps.variant == .linear,
           let rawT = currentProps.threshold,
           rawT.isFinite,
           w > 4
        {
            let t = CGFloat(max(0.0, min(1.0, rawT)))
            let markerX = min(max(1, w * t), w - 1)
            let markerH = min(h, barH + 6)
            let markerY = (h - markerH) * 0.5
            thresholdLayer.isHidden = false
            thresholdLayer.path = UIBezierPath(
                roundedRect: CGRect(x: markerX - 1, y: markerY, width: 2, height: markerH),
                cornerRadius: 1
            ).cgPath
        } else {
            thresholdLayer.isHidden = true
        }
        syncAnimations()
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil {
            shown.finish()
        } else if !wasShown {
            wasShown = true
            let fraction = shown.target
            if currentProps.animate && currentProps.value != nil && currentTheme.motion.animates {
                shown.snap(to: 0)
                shown.animate(to: fraction, currentTheme.motion.slowEffects, in: currentTheme.motion)
            }
        }
        syncAnimations()
    }

    func configure(
        props: ProgressProps,
        theme: UIKitTheme,
        shared: SharedProps,
        node: UIKitNode
    ) {
        currentProps = props
        currentTheme = theme
        alpha = CGFloat(max(0, min(1, shared.opacity)))

        let isLinear = props.variant == .linear
        let isDeterminate = props.value != nil

        linearProgressView.isHidden = !(isLinear && isDeterminate)
        indeterminateTrack.isHidden = !(isLinear && !isDeterminate)
        activityIndicator.isHidden = !(!isLinear && !isDeterminate)
        circularTrackLayer.isHidden = !(!isLinear && isDeterminate)
        circularProgressLayer.isHidden = !(!isLinear && isDeterminate)

        // The next determinate value grows from nothing again.
        let fraction = props.value.map { $0.isFinite ? max(0, min(1, $0)) : 0 } ?? 0
        if props.animate && isDeterminate && window != nil {
            shown.animate(to: fraction, theme.motion.slowEffects, in: theme.motion)
        } else {
            shown.snap(to: fraction)
        }

        applyTheme(theme)
        setNeedsLayout()
        syncAnimations()

        let defaultLabel = props.value.map { v -> String in
            let pct = Int(round((v.isFinite ? max(0, min(1, v)) : 0) * 100))
            return "\(pct)%"
        } ?? "Loading"
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label ?? defaultLabel,
            defaultTraits: [.updatesFrequently]
        )
        isAccessibilityElement = true
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        currentTheme = theme
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let active: UIColor
        let defaultTrack: UIColor
        if let custom = currentProps.color {
            active = theme.resolve(custom)
            defaultTrack = active.withAlphaComponent(0.22)
        } else {
            active = theme.resolve(.accent, .fill)
            defaultTrack = theme.palette.tonal
        }
        let track = currentProps.trackColor.map { theme.resolve($0) } ?? defaultTrack
        linearProgressView.progressTintColor = active
        linearProgressView.trackTintColor = track
        indeterminateTrack.backgroundColor = track
        indeterminateBar.backgroundColor = active
        activityIndicator.color = active
        circularTrackLayer.strokeColor = track.cgColor
        circularProgressLayer.strokeColor = active.cgColor
        stopDotLayer.fillColor = active.cgColor
        thresholdLayer.fillColor = theme.resolve(.surface, .ink).withAlphaComponent(0.65).cgColor
    }

    private func syncAnimations() {
        let attached = window != nil
        let isIndeterminate = currentProps.value == nil
        if attached && isIndeterminate && currentProps.variant == .circular {
            if !activityIndicator.isAnimating {
                activityIndicator.startAnimating()
            }
        } else if activityIndicator.isAnimating {
            activityIndicator.stopAnimating()
        }

        if attached && isIndeterminate && currentProps.variant == .linear && bounds.width > 0 {
            if indeterminateBar.layer.animation(forKey: "perigee.indeterminate") == nil {
                let anim = CABasicAnimation(keyPath: "position.x")
                let barW = indeterminateBar.bounds.width
                anim.fromValue = -barW / 2
                anim.toValue = bounds.width + barW / 2
                anim.duration = 1.25
                anim.repeatCount = .infinity
                indeterminateBar.layer.add(anim, forKey: "perigee.indeterminate")
            }
        } else {
            indeterminateBar.layer.removeAnimation(forKey: "perigee.indeterminate")
        }
    }
}

public final class ProgressUIKitBinding: UIKitComponentBinding {
    public let codec = ProgressCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "progress"]
    public let variants = ProgressVariant.allCases.map { variant in
        switch variant {
        case .linear: return "linear"
        case .circular: return "circular"
        }
    }
    public let metrics: [String: ControlMetrics] = [
        "progress": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 40, minHeight: 40),
    ]

    public init(id: String = "@perigee/uikit-progress", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ProgressProps>) -> UIView {
        PerigeeProgressView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ProgressProps>) {
        guard let progress = view as? PerigeeProgressView else { return }
        progress.configure(props: scope.props, theme: scope.theme, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ProgressProps>) {
        guard let progress = view as? PerigeeProgressView else { return }
        progress.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 16. LoadingIndicator

public final class PerigeeLoadingIndicatorView: UIView {
    public let activityIndicator = UIActivityIndicatorView(style: .medium)
    private let containerBackdrop = UIVisualEffectView(effect: nil)
    private let organicLayer = CAShapeLayer()
    private var currentProps: LoadingIndicatorProps = LoadingIndicatorCodec.shared.initial

    public override init(frame: CGRect) {
        super.init(frame: frame)
        containerBackdrop.isUserInteractionEnabled = false
        addSubview(containerBackdrop)
        layer.addSublayer(organicLayer)
        activityIndicator.hidesWhenStopped = false
        addSubview(activityIndicator)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let side = min(bounds.width, bounds.height)
        containerBackdrop.frame = CGRect(
            x: (bounds.width - side) / 2,
            y: (bounds.height - side) / 2,
            width: side,
            height: side
        )
        containerBackdrop.layer.cornerRadius = side * 0.5
        containerBackdrop.clipsToBounds = true
        let glyphSide = side * (currentProps.contained ? 0.56 : 0.72)
        organicLayer.frame = CGRect(
            x: (bounds.width - glyphSide) * 0.5,
            y: (bounds.height - glyphSide) * 0.5,
            width: glyphSide,
            height: glyphSide
        )
        organicLayer.path = SharedViewStyle.organicShapePath(
            for: .cookie9,
            in: CGRect(origin: .zero, size: organicLayer.bounds.size)
        )
        activityIndicator.center = CGPoint(x: bounds.width / 2, y: bounds.height / 2)
        syncAnimation()
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        syncAnimation()
    }

    private func syncAnimation() {
        let reduced = UIAccessibility.isReduceMotionEnabled
        organicLayer.isHidden = reduced
        activityIndicator.isHidden = !reduced
        if window != nil {
            if reduced {
                organicLayer.removeAnimation(forKey: "perigee.spin")
                if !activityIndicator.isAnimating { activityIndicator.startAnimating() }
            } else {
                if activityIndicator.isAnimating { activityIndicator.stopAnimating() }
                if organicLayer.animation(forKey: "perigee.spin") == nil {
                    let rot = CABasicAnimation(keyPath: "transform.rotation.z")
                    rot.fromValue = 0
                    rot.toValue = Double.pi * 2
                    rot.duration = 2.4
                    rot.repeatCount = .infinity
                    organicLayer.add(rot, forKey: "perigee.spin")
                }
            }
        } else {
            organicLayer.removeAnimation(forKey: "perigee.spin")
            if activityIndicator.isAnimating { activityIndicator.stopAnimating() }
        }
    }

    func configure(props: LoadingIndicatorProps, theme: UIKitTheme, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        alpha = CGFloat(max(0, min(1, shared.opacity)))
        containerBackdrop.isHidden = !props.contained
        applyTheme(theme)
        setNeedsLayout()
        syncAnimation()
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label ?? "Loading",
            defaultTraits: [.updatesFrequently]
        )
        isAccessibilityElement = true
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let side = min(bounds.width, bounds.height)
        PerigeeGlass.applyBackdrop(
            to: containerBackdrop,
            style: .regular,
            interactive: false,
            tintColor: theme.overrides(.accent) ? theme.resolve(.accent, .fill).withAlphaComponent(0.18) : theme.palette.tonal,
            cornerRadius: side * 0.5
        )
        let indicatorColor: UIColor
        if let custom = currentProps.color {
            indicatorColor = theme.resolve(custom)
        } else if currentProps.contained && !theme.overrides(.accent) {
            indicatorColor = theme.palette.tonalInk
        } else {
            indicatorColor = theme.resolve(.accent, .fill)
        }
        activityIndicator.color = indicatorColor
        organicLayer.fillColor = indicatorColor.cgColor
    }
}

public final class LoadingIndicatorUIKitBinding: UIKitComponentBinding {
    public let codec = LoadingIndicatorCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "progress"]
    public let metrics: [String: ControlMetrics] = [
        "loading_indicator": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 48, minHeight: 48),
    ]

    public init(id: String = "@perigee/uikit-loading-indicator", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<LoadingIndicatorProps>) -> UIView {
        PerigeeLoadingIndicatorView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<LoadingIndicatorProps>) {
        guard let loading = view as? PerigeeLoadingIndicatorView else { return }
        loading.configure(props: scope.props, theme: scope.theme, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<LoadingIndicatorProps>) {
        guard let loading = view as? PerigeeLoadingIndicatorView else { return }
        loading.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 17. FloatingToolbar

public final class PerigeeFloatingToolbarView: UIView {
    private let backdropView = UIVisualEffectView(effect: nil)
    public let contentContainer = UIView()
    private var currentProps: FloatingToolbarProps = FloatingToolbarCodec.shared.initial

    public override init(frame: CGRect) {
        super.init(frame: frame)
        backdropView.isUserInteractionEnabled = false
        addSubview(backdropView)
        contentContainer.backgroundColor = .clear
        contentContainer.clipsToBounds = true
        addSubview(contentContainer)
        layer.shadowColor = UIColor.black.cgColor
        layer.shadowOpacity = 0.14
        layer.shadowRadius = 10
        layer.shadowOffset = CGSize(width: 0, height: 4)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let radius = min(bounds.width, bounds.height) * 0.5
        backdropView.frame = bounds
        backdropView.layer.cornerRadius = radius
        contentContainer.frame = bounds
        contentContainer.layer.cornerRadius = radius
    }

    func configure(props: FloatingToolbarProps, theme: UIKitTheme, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        alpha = CGFloat(max(0, min(1, shared.opacity)))
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, isContainer: true)
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let radius = min(bounds.width, bounds.height) * 0.5
        let tint: UIColor? = currentProps.vibrant ? theme.palette.tonal : nil
        PerigeeGlass.applyBackdrop(
            to: backdropView,
            style: .regular,
            interactive: true,
            tintColor: tint,
            cornerRadius: radius
        )
        backdropView.layer.borderWidth = 0.5
        backdropView.layer.borderColor = theme.palette.outline.withAlphaComponent(0.28).cgColor
    }
}

public final class FloatingToolbarUIKitBinding: UIKitComponentBinding {
    public let codec = FloatingToolbarCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "toolbar"]

    public init(id: String = "@perigee/uikit-floating-toolbar", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<FloatingToolbarProps>) -> UIView {
        PerigeeFloatingToolbarView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<FloatingToolbarProps>) {
        guard let toolbar = view as? PerigeeFloatingToolbarView else { return }
        toolbar.configure(props: scope.props, theme: scope.theme, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<FloatingToolbarProps>) {
        guard let toolbar = view as? PerigeeFloatingToolbarView else { return }
        toolbar.updateAppearanceOnly(theme: scope.theme)
    }

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeFloatingToolbarView)?.contentContainer ?? view
    }
}

// MARK: - 18. SplitButton

public final class PerigeeSplitButtonView: UIView {
    public let leadingButton = UIButton(type: .system)
    public let trailingButton = UIButton(type: .system)
    private var currentProps: SplitButtonProps = SplitButtonCodec.shared.initial
    private var pressHandler: (() -> Void)?
    private var toggleHandler: ((Bool) -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        leadingButton.titleLabel?.font = UIFont.preferredFont(forTextStyle: .callout)
        leadingButton.titleLabel?.lineBreakMode = .byTruncatingTail
        leadingButton.addAction(
            UIAction { [weak self] _ in
                self?.pressHandler?()
            },
            for: .touchUpInside
        )
        trailingButton.addAction(
            UIAction { [weak self] _ in
                guard let self else { return }
                self.toggleHandler?(!self.currentProps.expanded)
            },
            for: .touchUpInside
        )
        addSubview(leadingButton)
        addSubview(trailingButton)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let w = bounds.width
        let h = bounds.height
        let visualH = min(h, 40)
        let top = (h - visualH) / 2
        let gap: CGFloat = 2
        let trailingW = min(44, w * 0.42)
        let leadingW = max(1, w - trailingW - gap)
        leadingButton.frame = CGRect(x: 0, y: top, width: leadingW, height: visualH)
        trailingButton.frame = CGRect(x: leadingW + gap, y: top, width: trailingW, height: visualH)
        applyCornerShapes(visualH: visualH)
    }

    func configure(
        props: SplitButtonProps,
        theme: UIKitTheme,
        emitter: UIKitEmitter,
        shared: SharedProps,
        node: UIKitNode
    ) {
        currentProps = props
        leadingButton.setTitle(props.label, for: .normal)
        let chevronImage = UIImage(systemName: "chevron.down")
        trailingButton.setImage(chevronImage, for: .normal)
        trailingButton.imageView?.transform = props.expanded ? CGAffineTransform(rotationAngle: .pi) : .identity

        leadingButton.isEnabled = !props.disabled
        trailingButton.isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))

        pressHandler = { emitter.emit(SplitButtonCodec.onPress()) }
        toggleHandler = { next in emitter.emit(SplitButtonCodec.onToggle(expanded: next)) }

        applyTheme(theme)
        applyCornerShapes(visualH: min(bounds.height, 40))

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        SharedViewStyle.applyAccessibility(
            to: leadingButton,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
        trailingButton.isAccessibilityElement = true
        trailingButton.accessibilityLabel = props.toggleLabel ?? "More options"
        trailingButton.accessibilityTraits = traits
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyCornerShapes(visualH: CGFloat) {
        let outerR = max(0, visualH * 0.5)
        leadingButton.layer.cornerRadius = outerR
        leadingButton.layer.maskedCorners = [.layerMinXMinYCorner, .layerMinXMaxYCorner]
        trailingButton.layer.cornerRadius = outerR
        trailingButton.layer.maskedCorners = currentProps.expanded
            ? [.layerMinXMinYCorner, .layerMinXMaxYCorner, .layerMaxXMinYCorner, .layerMaxXMaxYCorner]
            : [.layerMaxXMinYCorner, .layerMaxXMaxYCorner]
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let fill = theme.resolve(.accent, .fill)
        let ink = theme.resolve(.accent, .ink)
        let bg: UIColor
        let fg: UIColor
        let border: UIColor?
        switch currentProps.variant {
        case .filled:
            bg = fill
            fg = ink
            border = nil
        case .tonal:
            if theme.overrides(.accent) {
                bg = fill.withAlphaComponent(0.16)
                fg = fill
            } else {
                bg = theme.palette.tonal
                fg = theme.palette.tonalInk
            }
            border = nil
        case .outlined:
            bg = .clear
            fg = fill
            border = theme.palette.outline
        }
        for btn in [leadingButton, trailingButton] {
            btn.backgroundColor = bg
            btn.setTitleColor(fg, for: .normal)
            btn.tintColor = fg
            btn.layer.borderWidth = border == nil ? 0 : 1
            btn.layer.borderColor = border?.cgColor
        }
    }
}

public final class SplitButtonUIKitBinding: UIKitComponentBinding {
    public let codec = SplitButtonCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "press", "toggle"]
    public let variants = ["filled", "tonal", "outlined"]
    public let metrics: [String: ControlMetrics] = [
        "split_button.filled": ControlMetrics(inset: Edges(start: 16, top: 10, end: 56, bottom: 10), minWidth: 98, minHeight: 44),
        "split_button.tonal": ControlMetrics(inset: Edges(start: 16, top: 10, end: 56, bottom: 10), minWidth: 98, minHeight: 44),
        "split_button.outlined": ControlMetrics(inset: Edges(start: 16, top: 10, end: 56, bottom: 10), minWidth: 98, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-split-button", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<SplitButtonProps>) -> UIView {
        PerigeeSplitButtonView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<SplitButtonProps>) {
        guard let split = view as? PerigeeSplitButtonView else { return }
        split.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<SplitButtonProps>) {
        guard let split = view as? PerigeeSplitButtonView else { return }
        split.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 19. Fab

public final class PerigeeFabView: UIButton {
    private let glassBackdrop = UIVisualEffectView(effect: nil)
    private var currentProps: FabProps = FabCodec.shared.initial
    private var pressHandler: (() -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        glassBackdrop.isUserInteractionEnabled = false
        glassBackdrop.isHidden = true
        insertSubview(glassBackdrop, at: 0)
        titleLabel?.font = UIFont.systemFont(ofSize: 15, weight: .semibold)
        addAction(
            UIAction { [weak self] _ in
                self?.pressHandler?()
            },
            for: .touchUpInside
        )
        layer.shadowColor = UIColor.black.cgColor
        layer.shadowOpacity = 0.18
        layer.shadowRadius = 8
        layer.shadowOffset = CGSize(width: 0, height: 4)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let requestedRadius: CGFloat
        switch currentProps.size {
        case .small: requestedRadius = 12
        case .baseline: requestedRadius = 16
        case .medium: requestedRadius = 20
        case .large: requestedRadius = 28
        }
        let cr = SharedViewStyle.clampedCornerRadius(Double(requestedRadius), boundsSize: bounds.size)
        layer.cornerRadius = cr
        glassBackdrop.frame = bounds
        glassBackdrop.layer.cornerRadius = cr
        glassBackdrop.clipsToBounds = true
        if bounds.width > 0 && bounds.height > 0 {
            layer.shadowPath = UIBezierPath(roundedRect: bounds, cornerRadius: cr).cgPath
        }
    }

    func configure(
        props: FabProps,
        theme: UIKitTheme,
        emitter: UIKitEmitter,
        shared: SharedProps,
        node: UIKitNode
    ) {
        currentProps = props
        isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        pressHandler = { emitter.emit(FabCodec.onPress()) }

        let trimmedLabel = props.label.trimmingCharacters(in: .whitespacesAndNewlines)
        let iconPt: CGFloat
        switch props.size {
        case .small: iconPt = 24
        case .baseline: iconPt = 24
        case .medium: iconPt = 28
        case .large: iconPt = 32
        }
        if let image = PerigeeIcons.uiImage(named: props.icon, filled: false, pointSize: iconPt) {
            setImage(image, for: .normal)
            setTitle(trimmedLabel.isEmpty ? nil : " \(trimmedLabel)", for: .normal)
        } else {
            setImage(nil, for: .normal)
            let fallback = props.icon.trimmingCharacters(in: .whitespacesAndNewlines)
            let title = trimmedLabel.isEmpty ? (fallback.isEmpty ? "+" : fallback) : "\(fallback) \(trimmedLabel)"
            setTitle(title, for: .normal)
        }

        applyTheme(theme)
        setNeedsLayout()

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: trimmedLabel.isEmpty ? props.icon : trimmedLabel,
            defaultTraits: traits
        )
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let bg: UIColor
        let fg: UIColor
        switch currentProps.variant {
        case .primary:
            glassBackdrop.isHidden = true
            bg = theme.overrides(.accent) ? theme.resolve(.accent, .fill) : theme.palette.tonal
            fg = theme.overrides(.accent) ? theme.resolve(.accent, .ink) : theme.palette.tonalInk
        case .secondary:
            glassBackdrop.isHidden = true
            bg = theme.resolve(.secondary, .fill)
            fg = theme.resolve(.secondary, .ink)
        case .tertiary:
            glassBackdrop.isHidden = true
            bg = theme.resolve(.tertiary, .fill)
            fg = theme.resolve(.tertiary, .ink)
        case .surface:
            if PerigeeGlass.isLiquidGlassAvailable {
                glassBackdrop.isHidden = false
                PerigeeGlass.applyBackdrop(
                    to: glassBackdrop,
                    style: .regular,
                    interactive: !currentProps.disabled,
                    tintColor: nil,
                    cornerRadius: layer.cornerRadius
                )
                bg = .clear
            } else {
                glassBackdrop.isHidden = true
                bg = theme.resolve(.surfaceHigh, .fill)
            }
            fg = theme.resolve(.accent, .fill)
        }
        backgroundColor = bg
        tintColor = fg
        setTitleColor(fg, for: .normal)
    }
}

public final class FabUIKitBinding: UIKitComponentBinding {
    public let codec = FabCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "press"]
    public let variants = ["small", "baseline", "medium", "large"]
    public let metrics: [String: ControlMetrics] = [
        "fab.small": ControlMetrics(inset: Edges(start: 16, top: 8, end: 16, bottom: 8), minWidth: 40, minHeight: 40),
        "fab.baseline": ControlMetrics(inset: Edges(start: 16, top: 12, end: 16, bottom: 12), minWidth: 56, minHeight: 56),
        "fab.medium": ControlMetrics(inset: Edges(start: 26, top: 20, end: 26, bottom: 20), minWidth: 80, minHeight: 80),
        "fab.large": ControlMetrics(inset: Edges(start: 24, top: 16, end: 24, bottom: 16), minWidth: 96, minHeight: 96),
    ]

    public init(id: String = "@perigee/uikit-fab", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<FabProps>) -> UIView {
        PerigeeFabView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<FabProps>) {
        guard let fab = view as? PerigeeFabView else { return }
        fab.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<FabProps>) {
        guard let fab = view as? PerigeeFabView else { return }
        fab.updateAppearanceOnly(theme: scope.theme)
    }
}
#endif
