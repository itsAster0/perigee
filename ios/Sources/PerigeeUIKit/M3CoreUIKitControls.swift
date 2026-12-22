#if canImport(UIKit)
import CoreGraphics
import Foundation
import PerigeeAPI
import UIKit

/// Icon images shared across `PerigeeIconView`, `PerigeeIconButtonView`, `PerigeeChipView`,
/// `PerigeeFabView`, and `PerigeeTabsView`.
///
/// A name resolves to the app's own icon, then to a built-in Lucide glyph (the same paths the Android
/// renderer draws), then to an SF Symbol. The point size is the whole viewBox, as in Lucide, so a glyph
/// is never inset further than its own margin.
public enum PerigeeIcons {
    private struct CustomSvgIcon: Sendable {
        let pathData: String
        let filledPathData: String?
        let viewBoxSize: CGFloat
        let fillOnly: Bool
    }

    private nonisolated(unsafe) static var customIcons: [String: CustomSvgIcon] = [:]
    private static let customLock = NSLock()

    /// Registers a custom SVG path icon (supporting M/L/H/V/C/S/Q/T/A/Z) under `name`.
    public static func registerSvgPath(
        name: String,
        pathData: String,
        viewBoxSize: CGFloat = 24,
        filledPathData: String? = nil,
        fillOnly: Bool = false
    ) {
        let key = canonicalName(name)
        customLock.lock()
        customIcons[key] = CustomSvgIcon(
            pathData: pathData,
            filledPathData: filledPathData,
            viewBoxSize: max(1, viewBoxSize),
            fillOnly: fillOnly
        )
        customLock.unlock()
    }

    public static func unregisterSvgPath(name: String) {
        let key = canonicalName(name)
        customLock.lock()
        customIcons.removeValue(forKey: key)
        customLock.unlock()
    }

    public static func clearCustomIcons() {
        customLock.lock()
        customIcons.removeAll()
        customLock.unlock()
    }

    private static func normalize(_ raw: String) -> String {
        raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "_", with: "-")
    }

    /// The name an alias stands for. The Android renderer has the same table.
    internal static func canonicalName(_ raw: String) -> String {
        let name = normalize(raw)
        switch name {
        case "+", "add": return "plus"
        case "close": return "x"
        case "done": return "check"
        case "person": return "user"
        case "notifications": return "bell"
        case "back": return "arrow-left"
        case "forward": return "arrow-right"
        case "compose", "square-pen": return "edit"
        case "delete": return "trash"
        case "visibility": return "eye"
        case "visibility-off": return "eye-off"
        case "warning", "circle-alert": return "alert-circle"
        case "more", "more-horizontal": return "ellipsis"
        case "more-vertical": return "ellipsis-vertical"
        case "refresh": return "refresh-cw"
        case "flask": return "flask-conical"
        case "house": return "home"
        case "funnel": return "filter"
        default: return name
        }
    }

    /// The SF Symbol closest to a standard icon name, for native controls that take a symbol name.
    public static func sfSymbolName(for raw: String, filled: Bool) -> String? {
        let norm = normalize(raw)
        let pair: (outline: String, fill: String)? = switch norm {
        case "home": ("house", "house.fill")
        case "calendar": ("calendar", "calendar")
        case "calendar-days": ("calendar.day.timeline.left", "calendar")
        case "calendar-clock": ("calendar.badge.clock", "calendar.badge.clock")
        case "calendar-minus": ("calendar.badge.minus", "calendar.badge.minus")
        case "calendar-off": ("calendar.badge.exclamationmark", "calendar.badge.exclamationmark")
        case "clock": ("clock", "clock.fill")
        case "book-open": ("book", "book.fill")
        case "book-open-text": ("book.pages", "book.pages.fill")
        case "bar-chart", "chart-column": ("chart.bar", "chart.bar.fill")
        case "columns-3": ("rectangle.split.3x1", "rectangle.split.3x1.fill")
        case "graduation-cap": ("graduationcap", "graduationcap.fill")
        case "users": ("person.2", "person.2.fill")
        case "user", "person": ("person", "person.fill")
        case "user-check": ("person.badge.checkmark", "person.badge.checkmark")
        case "layout-grid": ("square.grid.2x2", "square.grid.2x2.fill")
        case "bell", "notifications": ("bell", "bell.fill")
        case "settings": ("gearshape", "gearshape.fill")
        case "search": ("magnifyingglass", "magnifyingglass")
        case "filter": ("line.3.horizontal.decrease.circle", "line.3.horizontal.decrease.circle.fill")
        case "sparkles": ("sparkles", "sparkles")
        case "file-text": ("doc.text", "doc.text.fill")
        case "files": ("doc.on.doc", "doc.on.doc.fill")
        case "folder": ("folder", "folder.fill")
        case "globe": ("globe", "globe")
        case "mail": ("envelope", "envelope.fill")
        case "phone": ("phone", "phone.fill")
        case "lock": ("lock", "lock.fill")
        case "eye", "visibility": ("eye", "eye.fill")
        case "eye-off", "visibility-off": ("eye.slash", "eye.slash.fill")
        case "check", "done": ("checkmark", "checkmark")
        case "x", "close": ("xmark", "xmark")
        case "+", "add", "plus": ("plus", "plus")
        case "minus": ("minus", "minus")
        case "chevron-right": ("chevron.right", "chevron.right")
        case "chevron-down": ("chevron.down", "chevron.down")
        case "chevron-left": ("chevron.left", "chevron.left")
        case "chevron-up": ("chevron.up", "chevron.up")
        case "arrow-left", "back": ("arrow.left", "arrow.left")
        case "arrow-right", "forward": ("arrow.right", "arrow.right")
        case "undo-2": ("arrow.uturn.backward", "arrow.uturn.backward")
        case "refresh": ("arrow.clockwise", "arrow.clockwise")
        case "rotate-ccw": ("arrow.counterclockwise", "arrow.counterclockwise")
        case "sun": ("sun.max", "sun.max.fill")
        case "sun-medium": ("sun.min", "sun.min.fill")
        case "moon": ("moon", "moon.fill")
        case "coffee": ("cup.and.saucer", "cup.and.saucer.fill")
        case "door-open": ("door.left.hand.open", "door.left.hand.open")
        case "fingerprint", "fingerprint-pattern": ("touchid", "touchid")
        case "utensils": ("fork.knife", "fork.knife")
        case "calculator": ("plus.forwardslash.minus", "plus.forwardslash.minus")
        case "history": ("clock.arrow.circlepath", "clock.arrow.circlepath")
        case "info": ("info.circle", "info.circle.fill")
        case "alert-circle", "warning": ("exclamationmark.circle", "exclamationmark.circle.fill")
        case "triangle-alert": ("exclamationmark.triangle", "exclamationmark.triangle.fill")
        case "shield": ("shield", "shield.fill")
        case "palette": ("paintpalette", "paintpalette.fill")
        case "sliders": ("slider.horizontal.3", "slider.horizontal.3")
        case "log-out": ("rectangle.portrait.and.arrow.right", "rectangle.portrait.and.arrow.right")
        case "external-link": ("arrow.up.right.square", "arrow.up.right.square.fill")
        case "download": ("arrow.down.circle", "arrow.down.circle.fill")
        case "upload": ("arrow.up.circle", "arrow.up.circle.fill")
        case "share": ("square.and.arrow.up", "square.and.arrow.up.fill")
        case "star": ("star", "star.fill")
        case "heart": ("heart", "heart.fill")
        case "message-square": ("message", "message.fill")
        case "plug": ("powerplug", "powerplug.fill")
        case "unplug": ("bolt.slash", "bolt.slash.fill")
        case "square-activity": ("waveform.path.ecg.rectangle", "waveform.path.ecg.rectangle.fill")
        case "edit", "compose", "pencil": ("pencil", "pencil")
        case "pen-line": ("pencil.line", "pencil.line")
        case "menu": ("line.3.horizontal", "line.3.horizontal")
        case "more", "more-vertical", "more-horizontal", "ellipsis": ("ellipsis", "ellipsis")
        case "trash", "delete": ("trash", "trash.fill")
        case "copy": ("doc.on.doc", "doc.on.doc.fill")
        case "send": ("paperplane", "paperplane.fill")
        case "bookmark": ("bookmark", "bookmark.fill")
        case "map-pin": ("mappin.and.ellipse", "mappin.and.ellipse")
        case "briefcase": ("briefcase", "briefcase.fill")
        case "flask", "flask-conical": ("flask", "flask.fill")
        case "flame": ("flame", "flame.fill")
        case "camera": ("camera", "camera.fill")
        case "list": ("list.bullet", "list.bullet")
        case "list-todo": ("checklist", "checklist")
        case "bed": ("bed.double", "bed.double.fill")
        case "party-popper": ("party.popper", "party.popper.fill")
        case "flag": ("flag", "flag.fill")
        case "cloud-off": ("icloud.slash", "icloud.slash.fill")
        case "circle-user": ("person.crop.circle", "person.crop.circle.fill")
        case "calendar-range": ("calendar", "calendar")
        case "calendar-check": ("calendar.badge.checkmark", "calendar.badge.checkmark")
        case "calendar-sync": ("calendar.badge.clock", "calendar.badge.clock")
        case "bell-ring": ("bell.and.waves.left.and.right", "bell.and.waves.left.and.right.fill")
        case "bell-off": ("bell.slash", "bell.slash.fill")
        case "wrench": ("wrench.and.screwdriver", "wrench.and.screwdriver.fill")
        case "refresh-ccw": ("arrow.counterclockwise", "arrow.counterclockwise")
        case "refresh-cw": ("arrow.clockwise", "arrow.clockwise")
        case "bug": ("ladybug", "ladybug.fill")
        case "sun-moon": ("sun.max.trianglebadge.exclamationmark", "sun.max.trianglebadge.exclamationmark")
        case "vibrate": ("iphone.radiowaves.left.and.right", "iphone.radiowaves.left.and.right")
        case "zoom-in": ("plus.magnifyingglass", "plus.magnifyingglass")
        case "sliders-horizontal": ("slider.horizontal.3", "slider.horizontal.3")
        case "radio": ("dot.radiowaves.left.and.right", "dot.radiowaves.left.and.right")
        case "hash": ("number", "number")
        case "award": ("rosette", "rosette")
        case "at-sign": ("at", "at")
        case "inbox": ("tray", "tray.fill")
        case "rotate-cw": ("arrow.clockwise", "arrow.clockwise")
        default: nil
        }
        guard let pair else { return nil }
        return filled ? pair.fill : pair.outline
    }

    public static func hasInlineFilledVariant(_ svgPathData: String) -> Bool {
        svgPathData.contains("::")
    }

    @MainActor
    public static func uiImage(
        svgPathData: String,
        filled: Bool = false,
        pointSize: CGFloat = 20,
        viewBoxSize: CGFloat = 24,
        fillOpacity: CGFloat = 0
    ) -> UIImage? {
        let trimmed = svgPathData.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let outlinePath: String
        let filledPath: String?
        let fillOnly: Bool
        if let range = trimmed.range(of: "::fill::") {
            outlinePath = String(trimmed[..<range.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
            let rhs = String(trimmed[range.upperBound...]).trimmingCharacters(in: .whitespacesAndNewlines)
            filledPath = rhs.isEmpty ? nil : rhs
            fillOnly = filled && filledPath != nil
        } else if let range = trimmed.range(of: "::") {
            outlinePath = String(trimmed[..<range.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
            let rhs = String(trimmed[range.upperBound...]).trimmingCharacters(in: .whitespacesAndNewlines)
            filledPath = rhs.isEmpty ? nil : rhs
            fillOnly = false
        } else {
            outlinePath = trimmed
            filledPath = nil
            fillOnly = false
        }
        let chosen = (filled ? filledPath : nil) ?? outlinePath
        guard !chosen.isEmpty else { return nil }
        return renderSvgIcon(
            outline: [chosen],
            viewBoxSize: viewBoxSize,
            pointSize: pointSize,
            filled: filled && !fillOnly,
            fillOnly: fillOnly,
            fillOpacity: fillOpacity
        )
    }

    @MainActor
    public static func uiImage(
        named raw: String,
        filled: Bool = false,
        pointSize: CGFloat = 20,
        fillOpacity: CGFloat = 0
    ) -> UIImage? {
        let key = canonicalName(raw)
        customLock.lock()
        let custom = customIcons[key]
        customLock.unlock()
        if let custom {
            let d = (filled ? custom.filledPathData : nil) ?? custom.pathData
            if let img = renderSvgIcon(
                outline: [d],
                viewBoxSize: custom.viewBoxSize,
                pointSize: pointSize,
                filled: filled,
                fillOnly: custom.fillOnly,
                fillOpacity: fillOpacity
            ) {
                return img
            }
        }
        if let img = builtinImage(key, filled: filled, pointSize: pointSize, fillOpacity: fillOpacity) { return img }
        let config = UIImage.SymbolConfiguration(pointSize: pointSize, weight: filled ? .semibold : .regular)
        if let mapped = sfSymbolName(for: raw, filled: filled),
           let img = UIImage(systemName: mapped, withConfiguration: config)
        {
            return img
        }
        return UIImage(systemName: raw, withConfiguration: config)
    }

    @MainActor private static let builtinImages = NSCache<NSString, UIImage>()

    @MainActor
    private static func builtinImage(
        _ key: String,
        filled: Bool,
        pointSize: CGFloat,
        fillOpacity: CGFloat = 0
    ) -> UIImage? {
        guard let outline = LucideIcons.paths[key] else { return nil }
        // An icon without filled areas keeps its outline when selected.
        let fills = filled ? LucideIcons.fills[key] ?? [] : []
        let clampedOpacity = max(0, min(1, fillOpacity))
        let opKey = Int((clampedOpacity * 1000).rounded())
        let cacheKey = "\(key)|\(!fills.isEmpty)|\(pointSize)|\(opKey)" as NSString
        if let cached = builtinImages.object(forKey: cacheKey) { return cached }
        let image = renderSvgIcon(
            outline: outline,
            fills: fills,
            viewBoxSize: 24,
            pointSize: pointSize,
            fillOpacity: clampedOpacity
        )
        if let image { builtinImages.setObject(image, forKey: cacheKey) }
        return image
    }

    /// Lucide's stroke width in its 24x24 box.
    private static let stroke: CGFloat = 2

    /// Draws `outline` over `fills`. Each string is its own SVG element, so it starts from the origin.
    @MainActor
    private static func renderSvgIcon(
        outline: [String],
        fills: [LucideFill] = [],
        viewBoxSize: CGFloat,
        pointSize: CGFloat,
        filled: Bool = false,
        fillOnly: Bool = false,
        fillOpacity: CGFloat = 0
    ) -> UIImage? {
        let side = max(8, pointSize)
        func combined(_ elements: [String], scale: CGFloat) -> CGPath {
            let path = CGMutablePath()
            for element in elements { path.addPath(SvgPath(element, scale: scale).path) }
            return path
        }
        let path = combined(outline, scale: side / max(1, viewBoxSize))
        if path.isEmpty { return nil }
        let clampedFillOpacity = max(0, min(1, fillOpacity))
        let renderer = UIGraphicsImageRenderer(size: CGSize(width: side, height: side))
        let img = renderer.image { ctx in
            let cg = ctx.cgContext
            for fill in fills {
                cg.setFillColor(UIColor.black.withAlphaComponent(CGFloat(fill.alpha)).cgColor)
                cg.addPath(combined(fill.paths, scale: side / 24))
                cg.fillPath(using: .evenOdd)
            }
            if clampedFillOpacity > 0 && !filled && !fillOnly {
                cg.setFillColor(UIColor.black.withAlphaComponent(clampedFillOpacity).cgColor)
                cg.addPath(path)
                cg.fillPath()
            }
            cg.setStrokeColor(UIColor.black.cgColor)
            cg.setFillColor(UIColor.black.cgColor)
            cg.setLineCap(.round)
            cg.setLineJoin(.round)
            cg.setLineWidth(stroke * side / 24)
            cg.addPath(path)
            if fillOnly {
                cg.fillPath()
            } else if filled {
                cg.drawPath(using: .fillStroke)
            } else {
                cg.strokePath()
            }
        }
        return img.withRenderingMode(.alwaysTemplate)
    }

    /// Returns the bounding box of an SVG `d` path string in its own coordinate space (`scale = 1`).
    public static func svgPathBoundingBox(_ data: String) -> CGRect {
        SvgPath(data).path.boundingBoxOfPath
    }
}

// MARK: - 20. Icon

public final class PerigeeIconView: UIView {
    public let imageView = UIImageView()
    private let fallbackLabel = UILabel()
    private var currentProps: IconProps = IconCodec.shared.initial
    private var displayScale: CGFloat = 1.0

    public override init(frame: CGRect) {
        super.init(frame: frame)
        imageView.contentMode = .scaleAspectFit
        addSubview(imageView)
        fallbackLabel.textAlignment = .center
        fallbackLabel.isHidden = true
        addSubview(fallbackLabel)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let side = min(CGFloat(currentProps.size) * displayScale, min(bounds.width, bounds.height))
        let f = CGRect(
            x: (bounds.width - side) * 0.5,
            y: (bounds.height - side) * 0.5,
            width: side,
            height: side
        )
        imageView.frame = f
        fallbackLabel.frame = bounds
    }

    func configure(props: IconProps, theme: UIKitTheme, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        displayScale = node.surroundings?.displayScale ?? 1.0
        alpha = CGFloat(max(0, min(1, shared.opacity)))
        let size = CGFloat(max(8, min(256, props.size))) * displayScale
        let fillOpacity = CGFloat(max(0, min(1, props.fillOpacity)))
        let inlineImage = !props.path.isEmpty
            ? PerigeeIcons.uiImage(svgPathData: props.path, filled: props.filled, pointSize: size, fillOpacity: fillOpacity)
            : nil
        if let img = inlineImage ?? PerigeeIcons.uiImage(named: props.name, filled: props.filled, pointSize: size, fillOpacity: fillOpacity) {
            imageView.image = img
            imageView.isHidden = false
            fallbackLabel.isHidden = true
        } else {
            imageView.image = nil
            imageView.isHidden = true
            fallbackLabel.isHidden = false
            fallbackLabel.text = String(props.name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(2))
            fallbackLabel.font = UIFont.systemFont(ofSize: size * 0.7, weight: props.filled ? .bold : .medium)
        }
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: [.image]
        )
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let color = currentProps.color.map(theme.resolve) ?? theme.resolve(.surface, .ink)
        imageView.tintColor = color
        fallbackLabel.textColor = color
    }
}

public final class IconUIKitBinding: UIKitComponentBinding {
    public let codec = IconCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name"]
    public let metrics: [String: ControlMetrics] = [
        "icon": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 24, minHeight: 24),
    ]

    public init(id: String = "@perigee/uikit-icon", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<IconProps>) -> UIView { PerigeeIconView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<IconProps>) {
        (view as? PerigeeIconView)?.configure(props: scope.props, theme: scope.theme, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<IconProps>) {
        (view as? PerigeeIconView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 21. IconButton

public final class PerigeeIconButtonView: UIButton {
    private var currentProps: IconButtonProps = IconButtonCodec.shared.initial
    private var pressHandler: (() -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addAction(UIAction { [weak self] _ in self?.pressHandler?() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override var isHighlighted: Bool {
        didSet {
            if isHighlighted != oldValue, !UIAccessibility.isReduceMotionEnabled, window != nil {
                let target = (isEnabled && isHighlighted) ? CGAffineTransform(scaleX: 0.94, y: 0.94) : .identity
                UIView.animate(
                    withDuration: 0.16,
                    delay: 0,
                    usingSpringWithDamping: 0.8,
                    initialSpringVelocity: 0.4,
                    options: [.allowUserInteraction, .beginFromCurrentState]
                ) {
                    self.transform = target
                }
            }
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let side = min(bounds.width, bounds.height)
        layer.cornerRadius = currentProps.selected ? min(12, side * 0.5) : side * 0.5
    }

    func configure(props: IconButtonProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        pressHandler = { emitter.emit(IconButtonCodec.onPress()) }
        if let img = PerigeeIcons.uiImage(named: props.icon, filled: props.selected, pointSize: 22) {
            setImage(img, for: .normal)
            setTitle(nil, for: .normal)
        } else {
            setImage(nil, for: .normal)
            setTitle(String(props.icon.prefix(2)), for: .normal)
        }
        applyTheme(theme)
        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        if props.selected { traits.insert(.selected) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label ?? props.icon,
            defaultTraits: traits
        )
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let accent = theme.resolve(.accent, .fill)
        let accentInk = theme.resolve(.accent, .ink)
        let surfaceInk = theme.resolve(.surface, .ink)
        let tonalFill = theme.overrides(.accent) ? accent.withAlphaComponent(0.16) : theme.palette.tonal
        let tonalInk = theme.overrides(.accent) ? accent : theme.palette.tonalInk
        let bg: UIColor
        let fg: UIColor
        let border: UIColor?
        switch currentProps.variant {
        case .standard:
            bg = currentProps.selected ? tonalFill : .clear
            fg = currentProps.selected ? tonalInk : surfaceInk
            border = nil
        case .filled:
            bg = currentProps.selected ? accent : tonalFill
            fg = currentProps.selected ? accentInk : accent
            border = nil
        case .tonal:
            bg = currentProps.selected ? accent : tonalFill
            fg = currentProps.selected ? accentInk : tonalInk
            border = nil
        case .outlined:
            bg = currentProps.selected ? surfaceInk : .clear
            fg = currentProps.selected ? theme.resolve(.surface, .fill) : surfaceInk
            border = currentProps.selected ? nil : theme.palette.outline
        }
        backgroundColor = bg
        tintColor = fg
        setTitleColor(fg, for: .normal)
        layer.borderWidth = border == nil ? 0 : 1
        layer.borderColor = border?.cgColor
    }
}

public final class IconButtonUIKitBinding: UIKitComponentBinding {
    public let codec = IconButtonCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "press"]
    public let variants = ["standard", "filled", "tonal", "outlined"]
    public let metrics: [String: ControlMetrics] = [
        "icon_button": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 44, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-icon-button", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<IconButtonProps>) -> UIView { PerigeeIconButtonView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<IconButtonProps>) {
        (view as? PerigeeIconButtonView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<IconButtonProps>) {
        (view as? PerigeeIconButtonView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 22. Checkbox

public final class PerigeeCheckboxView: UIButton {
    private var currentProps: CheckboxProps = CheckboxCodec.shared.initial
    private var changeHandler: ((CheckboxOnChangeChecked) -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addAction(
            UIAction { [weak self] _ in
                guard let self else { return }
                let next: CheckboxOnChangeChecked = self.currentProps.checked == .on ? .off : .on
                self.changeHandler?(next)
            },
            for: .touchUpInside
        )
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: CheckboxProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        changeHandler = { next in emitter.emit(CheckboxCodec.onChange(checked: next)) }

        let symbolName: String = switch props.checked {
        case .off: "square"
        case .on: "checkmark.square.fill"
        case .mixed: "minus.square.fill"
        }
        let config = UIImage.SymbolConfiguration(pointSize: 22, weight: .medium)
        setImage(UIImage(systemName: symbolName, withConfiguration: config), for: .normal)
        applyTheme(theme)

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        if props.checked == .on { traits.insert(.selected) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
        accessibilityValue = switch props.checked {
        case .off: "0"
        case .on: "1"
        case .mixed: "mixed"
        }
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        tintColor = currentProps.checked == .off ? theme.palette.outline : theme.resolve(.accent, .fill)
    }
}

public final class CheckboxUIKitBinding: UIKitComponentBinding {
    public let codec = CheckboxCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "checked", "disabled", "focus", "keyboard", "toggle"]
    public let metrics: [String: ControlMetrics] = [
        "checkbox": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 44, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-checkbox", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<CheckboxProps>) -> UIView { PerigeeCheckboxView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<CheckboxProps>) {
        (view as? PerigeeCheckboxView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<CheckboxProps>) {
        (view as? PerigeeCheckboxView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 23. Radio

public final class PerigeeRadioView: UIButton {
    private var currentProps: RadioProps = RadioCodec.shared.initial
    private var selectHandler: (() -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addAction(UIAction { [weak self] _ in self?.selectHandler?() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: RadioProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        selectHandler = { emitter.emit(RadioCodec.onSelect()) }
        let symbolName = props.selected ? "largecircle.fill.circle" : "circle"
        let config = UIImage.SymbolConfiguration(pointSize: 22, weight: .medium)
        setImage(UIImage(systemName: symbolName, withConfiguration: config), for: .normal)
        applyTheme(theme)

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        if props.selected { traits.insert(.selected) }
        SharedViewStyle.applyAccessibility(
            to: self,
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
        tintColor = currentProps.selected ? theme.resolve(.accent, .fill) : theme.palette.outline
    }
}

public final class RadioUIKitBinding: UIKitComponentBinding {
    public let codec = RadioCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "selection"]
    public let metrics: [String: ControlMetrics] = [
        "radio": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 44, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-radio", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<RadioProps>) -> UIView { PerigeeRadioView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<RadioProps>) {
        (view as? PerigeeRadioView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<RadioProps>) {
        (view as? PerigeeRadioView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 24. Chip

public final class PerigeeChipView: UIView {
    public let mainButton = UIButton(type: .system)
    public let dismissButton = UIButton(type: .system)
    private var currentProps: ChipProps = ChipCodec.shared.initial
    private var pressHandler: (() -> Void)?
    private var dismissHandler: (() -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        mainButton.titleLabel?.font = UIFont.systemFont(ofSize: 14, weight: .medium)
        mainButton.titleLabel?.lineBreakMode = .byTruncatingTail
        mainButton.addAction(UIAction { [weak self] _ in self?.pressHandler?() }, for: .touchUpInside)
        dismissButton.setImage(PerigeeIcons.uiImage(named: "x", filled: false, pointSize: 14), for: .normal)
        dismissButton.addAction(UIAction { [weak self] _ in self?.dismissHandler?() }, for: .touchUpInside)
        addSubview(mainButton)
        addSubview(dismissButton)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let visualH = min(bounds.height, 34)
        let top = (bounds.height - visualH) * 0.5
        let dismissW: CGFloat = currentProps.dismissible ? 26 : 0
        mainButton.frame = CGRect(x: 0, y: top, width: max(1, bounds.width - dismissW), height: visualH)
        dismissButton.frame = CGRect(x: max(0, bounds.width - dismissW), y: top, width: dismissW, height: visualH)
        layer.cornerRadius = currentProps.selected ? visualH * 0.5 : min(8, visualH * 0.5)
    }

    func configure(props: ChipProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        mainButton.setTitle(props.label, for: .normal)
        let leadIcon: String?
        if props.variant == .filter && props.selected {
            leadIcon = "check"
        } else {
            leadIcon = props.icon
        }
        if let icon = leadIcon, let img = PerigeeIcons.uiImage(named: icon, filled: props.selected, pointSize: 16) {
            mainButton.setImage(img, for: .normal)
        } else {
            mainButton.setImage(nil, for: .normal)
        }
        dismissButton.isHidden = !props.dismissible
        mainButton.isEnabled = !props.disabled
        dismissButton.isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        pressHandler = { emitter.emit(ChipCodec.onPress()) }
        dismissHandler = { emitter.emit(ChipCodec.onDismiss()) }
        applyTheme(theme)

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        if props.selected { traits.insert(.selected) }
        SharedViewStyle.applyAccessibility(
            to: mainButton,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let useAccent = theme.overrides(.accent)
        let selectedBg = useAccent ? theme.resolve(.accent, .fill) : theme.palette.tonal
        let selectedFg = useAccent ? theme.resolve(.accent, .ink) : theme.palette.tonalInk
        let bg = currentProps.selected ? selectedBg : theme.resolve(.surface, .fill)
        let fg = currentProps.selected ? selectedFg : theme.resolve(.surface, .ink)
        backgroundColor = bg
        mainButton.setTitleColor(fg, for: .normal)
        mainButton.tintColor = fg
        dismissButton.tintColor = fg
        layer.borderWidth = currentProps.selected ? 0 : 1
        layer.borderColor = currentProps.selected ? nil : theme.palette.outline.withAlphaComponent(0.5).cgColor
        clipsToBounds = true
    }
}

public final class ChipUIKitBinding: UIKitComponentBinding {
    public let codec = ChipCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "press"]
    public let variants = ["assist", "filter", "input", "suggestion"]
    public let metrics: [String: ControlMetrics] = [
        "chip.assist": ControlMetrics(inset: Edges(start: 16, top: 8, end: 16, bottom: 8), minWidth: 56, minHeight: 38),
        "chip.filter": ControlMetrics(inset: Edges(start: 28, top: 8, end: 16, bottom: 8), minWidth: 56, minHeight: 38),
        "chip.input": ControlMetrics(inset: Edges(start: 16, top: 8, end: 30, bottom: 8), minWidth: 56, minHeight: 38),
        "chip.suggestion": ControlMetrics(inset: Edges(start: 16, top: 8, end: 16, bottom: 8), minWidth: 56, minHeight: 38),
    ]

    public init(id: String = "@perigee/uikit-chip", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ChipProps>) -> UIView { PerigeeChipView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<ChipProps>) {
        (view as? PerigeeChipView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ChipProps>) {
        (view as? PerigeeChipView)?.updateAppearanceOnly(theme: scope.theme)
    }
}
#endif
