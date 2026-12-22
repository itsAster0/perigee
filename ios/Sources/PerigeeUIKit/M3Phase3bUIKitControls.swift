#if canImport(UIKit)
import CoreGraphics
import Foundation
import PerigeeAPI
import UIKit

internal func formatUIKitBadgeText(text: String, count: Int32?, maxCount: Int32) -> String? {
    if !text.isEmpty { return text }
    guard let count else { return nil }
    return count > maxCount ? "\(maxCount)+" : "\(count)"
}

private func splitUIKitPipes(_ raw: String) -> [String] {
    let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return [] }
    return trimmed.split(separator: "|").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
}

// MARK: - 39. Card (@perigee/card)

public final class PerigeeCardView: UIView {
    private var props = CardProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private var emitter: UIKitEmitter?
    private var tapRecognizer: UITapGestureRecognizer?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        layer.cornerRadius = 12
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: CardProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.props = props
        self.currentTheme = theme
        self.emitter = emitter
        let interactive = emitter.handles(CardEvents.onPress) && !props.disabled
        isUserInteractionEnabled = !props.disabled
        if interactive && tapRecognizer == nil {
            let tap = UITapGestureRecognizer(target: self, action: #selector(handleTap))
            addGestureRecognizer(tap)
            tapRecognizer = tap
        } else if !interactive, let tap = tapRecognizer {
            removeGestureRecognizer(tap)
            tapRecognizer = nil
        }
        applyCardStyle(shared: shared)
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultTraits: interactive ? [.button] : [],
            isContainer: true
        )
    }

    func updateAppearance(theme: UIKitTheme, shared: SharedProps) {
        self.currentTheme = theme
        applyCardStyle(shared: shared)
    }

    private func applyCardStyle(shared: SharedProps) {
        if shared.background == nil {
            let fill: UIColor
            if let custom = props.containerColor {
                fill = currentTheme.resolve(custom)
            } else {
                switch props.variant {
                case .elevated: fill = currentTheme.resolve(.surfaceLow, .fill)
                case .filled: fill = currentTheme.resolve(.surfaceHighest, .fill)
                case .outlined: fill = currentTheme.resolve(.surface, .fill)
                }
            }
            backgroundColor = props.disabled ? fill.withAlphaComponent(0.5) : fill
        }
        if shared.radius <= 0 && shared.shape == .rect {
            layer.cornerRadius = 12
        }
        if props.variant == .outlined && shared.borderWidth <= 0 {
            layer.borderWidth = 1
            layer.borderColor = currentTheme.palette.outline.withAlphaComponent(0.45).cgColor
        } else if shared.borderWidth <= 0 {
            layer.borderWidth = 0
            layer.borderColor = nil
        }
        if props.variant == .elevated && shared.elevation <= 0 {
            layer.shadowColor = UIColor.black.cgColor
            layer.shadowOpacity = currentTheme.isEffectiveDark ? 0.32 : 0.12
            layer.shadowRadius = 4
            layer.shadowOffset = CGSize(width: 0, height: 2)
        }
    }

    @objc private func handleTap() {
        guard !props.disabled else { return }
        emitter?.emit(CardCodec.onPress())
    }
}

public final class CardUIKitBinding: UIKitComponentBinding {
    public let codec = CardCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "press"]
    public let variants = ["filled", "elevated", "outlined"]

    public init(id: String = "@perigee/uikit-card", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<CardProps>) -> UIView { PerigeeCardView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<CardProps>) {
        (view as? PerigeeCardView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<CardProps>) {
        (view as? PerigeeCardView)?.updateAppearance(theme: scope.theme, shared: scope.shared)
    }
}

// MARK: - 40. Badge (@perigee/badge)

public final class PerigeeBadgeView: UIView {
    private var props = BadgeProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private let pillView = UIView()
    private let label = UILabel()

    public override init(frame: CGRect) {
        super.init(frame: frame)
        label.font = .systemFont(ofSize: 11, weight: .semibold)
        label.textAlignment = .center
        pillView.addSubview(label)
        addSubview(pillView)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: BadgeProps, theme: UIKitTheme, shared: SharedProps, node: UIKitNode) {
        self.props = props
        self.currentTheme = theme
        let formatted = formatUIKitBadgeText(text: props.text, count: props.count, maxCount: props.maxCount)
        label.text = formatted
        label.isHidden = formatted == nil
        applyTheme()
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, defaultLabel: formatted ?? "notification")
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        self.currentTheme = theme
        applyTheme()
    }

    private func applyTheme() {
        pillView.backgroundColor = props.containerColor.map { currentTheme.resolve($0) } ?? currentTheme.resolve(.critical, .fill)
        label.textColor = props.contentColor.map { currentTheme.resolve($0) } ?? currentTheme.resolve(.critical, .ink)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if let text = label.text, !text.isEmpty {
            let h = min(bounds.height, max(16, bounds.height))
            let textSize = label.sizeThatFits(CGSize(width: bounds.width, height: h))
            let w = max(h, min(bounds.width, textSize.width + 8))
            pillView.frame = CGRect(x: (bounds.width - w) * 0.5, y: (bounds.height - h) * 0.5, width: w, height: h)
            pillView.layer.cornerRadius = h * 0.5
            label.frame = pillView.bounds
        } else {
            let d = min(6, min(bounds.width, bounds.height))
            pillView.frame = CGRect(x: (bounds.width - d) * 0.5, y: (bounds.height - d) * 0.5, width: d, height: d)
            pillView.layer.cornerRadius = d * 0.5
        }
    }
}

public final class BadgeUIKitBinding: UIKitComponentBinding {
    public let codec = BadgeCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name"]
    public let metrics: [String: ControlMetrics] = [
        "badge": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 16, minHeight: 16),
    ]

    public init(id: String = "@perigee/uikit-badge", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<BadgeProps>) -> UIView { PerigeeBadgeView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<BadgeProps>) {
        (view as? PerigeeBadgeView)?.configure(props: scope.props, theme: scope.theme, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<BadgeProps>) {
        (view as? PerigeeBadgeView)?.updateAppearance(theme: scope.theme)
    }
}

// MARK: - 41. Divider (@perigee/divider)

public final class PerigeeDividerView: UIView {
    private var props = DividerProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private let lineView = UIView()

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addSubview(lineView)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: DividerProps, theme: UIKitTheme) {
        self.props = props
        self.currentTheme = theme
        lineView.backgroundColor = props.color.map { theme.resolve($0) } ?? theme.palette.outline.withAlphaComponent(0.35)
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        self.currentTheme = theme
        lineView.backgroundColor = props.color.map { theme.resolve($0) } ?? theme.palette.outline.withAlphaComponent(0.35)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let t = max(0.5, CGFloat(props.thickness))
        let start = CGFloat(props.insetStart)
        let end = CGFloat(props.insetEnd)
        if props.orientation == .vertical {
            lineView.frame = CGRect(x: (bounds.width - t) * 0.5, y: start, width: t, height: max(0, bounds.height - start - end))
        } else {
            let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
            let left = rtl ? end : start
            let right = rtl ? start : end
            lineView.frame = CGRect(x: left, y: (bounds.height - t) * 0.5, width: max(0, bounds.width - left - right), height: t)
        }
    }
}

public final class DividerUIKitBinding: UIKitComponentBinding {
    public let codec = DividerCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["divider"]
    public let metrics: [String: ControlMetrics] = [
        "divider.horizontal": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 0, minHeight: 1),
        "divider.vertical": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 1, minHeight: 0),
    ]

    public init(id: String = "@perigee/uikit-divider", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<DividerProps>) -> UIView { PerigeeDividerView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<DividerProps>) {
        (view as? PerigeeDividerView)?.configure(props: scope.props, theme: scope.theme)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<DividerProps>) {
        (view as? PerigeeDividerView)?.updateAppearance(theme: scope.theme)
    }
}

// MARK: - 42. ListItem (@perigee/list-item)

public final class PerigeeListItemView: UIControl {
    private var props = ListItemProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private var emitter: UIKitEmitter?
    private let leadingImage = UIImageView()
    private let trailingImage = UIImageView()
    private let overlineLabel = UILabel()
    private let headlineLabel = UILabel()
    private let supportingLabel = UILabel()
    private let trailingLabel = UILabel()

    public override init(frame: CGRect) {
        super.init(frame: frame)
        leadingImage.contentMode = .scaleAspectFit
        trailingImage.contentMode = .scaleAspectFit
        overlineLabel.font = .systemFont(ofSize: 12, weight: .medium)
        headlineLabel.font = .systemFont(ofSize: 16, weight: .regular)
        supportingLabel.font = .systemFont(ofSize: 14, weight: .regular)
        trailingLabel.font = .systemFont(ofSize: 12, weight: .medium)
        for v in [leadingImage, trailingImage, overlineLabel, headlineLabel, supportingLabel, trailingLabel] {
            addSubview(v)
        }
        addTarget(self, action: #selector(handlePress), for: .touchUpInside)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: ListItemProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.props = props
        self.currentTheme = theme
        self.emitter = emitter
        isEnabled = !props.disabled
        overlineLabel.text = props.overline
        overlineLabel.isHidden = props.overline.isEmpty
        headlineLabel.text = props.headline
        supportingLabel.text = props.supporting
        supportingLabel.isHidden = props.supporting.isEmpty
        trailingLabel.text = props.trailingText
        trailingLabel.isHidden = props.trailingText.isEmpty
        leadingImage.image = props.leadingIcon.isEmpty ? nil : PerigeeIcons.uiImage(named: props.leadingIcon, filled: props.selected, pointSize: 24)
        leadingImage.isHidden = leadingImage.image == nil
        trailingImage.image = props.trailingIcon.isEmpty ? nil : PerigeeIcons.uiImage(named: props.trailingIcon, filled: false, pointSize: 24)
        trailingImage.isHidden = trailingImage.image == nil
        applyTheme()
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.headline,
            defaultTraits: emitter.handles(ListItemEvents.onPress) ? [.button] : []
        )
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        self.currentTheme = theme
        applyTheme()
    }

    private func applyTheme() {
        let fade: CGFloat = props.disabled ? 0.38 : 1.0
        let ink = currentTheme.resolve(.surface, .ink)
        backgroundColor = props.selected ? currentTheme.resolve(.secondaryContainer, .fill) : .clear
        layer.cornerRadius = props.selected ? 12 : 0
        headlineLabel.textColor = (props.selected ? currentTheme.resolve(.secondaryContainer, .ink) : ink).withAlphaComponent(fade)
        supportingLabel.textColor = ink.withAlphaComponent(0.7 * fade)
        overlineLabel.textColor = ink.withAlphaComponent(0.7 * fade)
        trailingLabel.textColor = ink.withAlphaComponent(0.7 * fade)
        leadingImage.tintColor = (props.selected ? currentTheme.resolve(.secondaryContainer, .ink) : ink.withAlphaComponent(0.75)).withAlphaComponent(fade)
        trailingImage.tintColor = ink.withAlphaComponent(0.7 * fade)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let w = bounds.width
        let h = bounds.height
        let pad: CGFloat = 16
        var left = pad
        var right = w - pad
        if !leadingImage.isHidden {
            leadingImage.frame = CGRect(x: left, y: (h - 24) * 0.5, width: 24, height: 24)
            left += 40
        }
        if !trailingImage.isHidden {
            trailingImage.frame = CGRect(x: right - 24, y: (h - 24) * 0.5, width: 24, height: 24)
            right -= 36
        }
        if !trailingLabel.isHidden {
            let tw = trailingLabel.sizeThatFits(CGSize(width: 120, height: h)).width
            trailingLabel.frame = CGRect(x: right - tw, y: (h - 18) * 0.5, width: tw, height: 18)
            right -= tw + 12
        }
        let textW = max(0, right - left)
        let lines = [overlineLabel, headlineLabel, supportingLabel].filter { !$0.isHidden }
        let lineHeights = lines.map { $0 === headlineLabel ? CGFloat(22) : CGFloat(18) }
        let totalH = lineHeights.reduce(0, +)
        var y = (h - totalH) * 0.5
        for (idx, lbl) in lines.enumerated() {
            lbl.frame = CGRect(x: left, y: y, width: textW, height: lineHeights[idx])
            y += lineHeights[idx]
        }
    }

    @objc private func handlePress() {
        guard !props.disabled else { return }
        emitter?.emit(ListItemCodec.onPress())
    }
}

public final class ListItemUIKitBinding: UIKitComponentBinding {
    public let codec = ListItemCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "press"]
    public let metrics: [String: ControlMetrics] = [
        "list_item": ControlMetrics(inset: Edges(start: 16, top: 16, end: 16, bottom: 16), minWidth: 0, minHeight: 56),
        "list_item.supporting": ControlMetrics(inset: Edges(start: 16, top: 12, end: 16, bottom: 28), minWidth: 0, minHeight: 72),
    ]

    public init(id: String = "@perigee/uikit-list-item", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ListItemProps>) -> UIView { PerigeeListItemView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<ListItemProps>) {
        (view as? PerigeeListItemView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ListItemProps>) {
        (view as? PerigeeListItemView)?.updateAppearance(theme: scope.theme)
    }
}

// MARK: - 43. Tooltip (@perigee/tooltip)

public final class PerigeeTooltipView: UIView {
    private var props = TooltipProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private var emitter: UIKitEmitter?
    private let card = UIView()
    private let titleLabel = UILabel()
    private let bodyLabel = UILabel()
    private let actionButton = UIButton(type: .system)

    public override init(frame: CGRect) {
        super.init(frame: frame)
        let tap = UITapGestureRecognizer(target: self, action: #selector(handleBackdropTap(_:)))
        addGestureRecognizer(tap)
        card.layer.cornerRadius = 10
        titleLabel.font = .systemFont(ofSize: 14, weight: .semibold)
        bodyLabel.font = .systemFont(ofSize: 13)
        bodyLabel.numberOfLines = 3
        actionButton.addTarget(self, action: #selector(handleAction), for: .touchUpInside)
        for v in [titleLabel, bodyLabel, actionButton] { card.addSubview(v) }
        addSubview(card)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: TooltipProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.props = props
        self.currentTheme = theme
        self.emitter = emitter
        isHidden = !props.open
        isUserInteractionEnabled = props.open
        titleLabel.text = props.richTitle
        titleLabel.isHidden = props.richTitle.isEmpty
        bodyLabel.text = props.text
        actionButton.setTitle(props.actionLabel, for: .normal)
        actionButton.isHidden = props.actionLabel.isEmpty
        applyTheme()
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, defaultLabel: props.text.isEmpty ? props.richTitle : props.text)
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        self.currentTheme = theme
        applyTheme()
    }

    private func applyTheme() {
        let isRich = !props.richTitle.isEmpty || !props.actionLabel.isEmpty
        card.backgroundColor = isRich ? currentTheme.resolve(.surfaceContainer, .fill) : currentTheme.resolve(.surface, .ink)
        let fg = isRich ? currentTheme.resolve(.surface, .ink) : currentTheme.resolve(.surface, .fill)
        titleLabel.textColor = fg
        bodyLabel.textColor = fg
        actionButton.setTitleColor(currentTheme.resolve(.accent, .fill), for: .normal)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        guard props.open else { return }
        let maxW = min(bounds.width - 24, 280)
        let bodySize = bodyLabel.sizeThatFits(CGSize(width: maxW - 24, height: 100))
        let cardW = max(96, min(maxW, bodySize.width + 24))
        var h: CGFloat = 16 + bodySize.height
        if !titleLabel.isHidden { h += 22 }
        if !actionButton.isHidden { h += 30 }
        let ax = props.anchorX > 0 ? CGFloat(props.anchorX) : bounds.midX
        let ay = props.anchorY > 0 ? CGFloat(props.anchorY) : bounds.height * 0.35
        let x = max(12, min(ax - cardW * 0.5, max(12, bounds.width - cardW - 12)))
        let y = max(12, min(ay - h - 8, max(12, bounds.height - h - 12)))
        card.frame = CGRect(x: x, y: y, width: cardW, height: h)
        var cy: CGFloat = 8
        if !titleLabel.isHidden {
            titleLabel.frame = CGRect(x: 12, y: cy, width: cardW - 24, height: 20)
            cy += 22
        }
        bodyLabel.frame = CGRect(x: 12, y: cy, width: cardW - 24, height: bodySize.height)
        cy += bodySize.height + 4
        if !actionButton.isHidden {
            actionButton.frame = CGRect(x: 12, y: cy, width: cardW - 24, height: 26)
        }
    }

    @objc private func handleBackdropTap(_ g: UITapGestureRecognizer) {
        if !card.frame.contains(g.location(in: self)) {
            emitter?.emit(TooltipCodec.onDismiss())
        }
    }

    @objc private func handleAction() {
        emitter?.emit(TooltipCodec.onAction())
    }
}

public final class TooltipUIKitBinding: UIKitComponentBinding {
    public let codec = TooltipCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["overlay", "tooltip"]

    public init(id: String = "@perigee/uikit-tooltip", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<TooltipProps>) -> UIView { PerigeeTooltipView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<TooltipProps>) {
        (view as? PerigeeTooltipView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<TooltipProps>) {
        (view as? PerigeeTooltipView)?.updateAppearance(theme: scope.theme)
    }
}

// MARK: - 44. NavigationDrawer (@perigee/navigation-drawer)

public final class PerigeeNavigationDrawerView: UIView {
    private var props = NavigationDrawerProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private var emitter: UIKitEmitter?
    private let scrimView = UIView()
    private let sheetView = UIView()
    private let headerLabel = UILabel()
    private var itemButtons: [UIButton] = []
    private var items: [String] = []

    public override init(frame: CGRect) {
        super.init(frame: frame)
        scrimView.backgroundColor = UIColor.black.withAlphaComponent(0.4)
        scrimView.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(handleScrimTap)))
        sheetView.layer.cornerRadius = 16
        headerLabel.font = .systemFont(ofSize: 14, weight: .semibold)
        sheetView.addSubview(headerLabel)
        addSubview(scrimView)
        addSubview(sheetView)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: NavigationDrawerProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.props = props
        self.currentTheme = theme
        self.emitter = emitter
        isHidden = !props.open
        isUserInteractionEnabled = props.open
        scrimView.isHidden = !props.scrim
        headerLabel.text = props.header
        headerLabel.isHidden = props.header.isEmpty
        items = splitUIKitPipes(props.items).filter { !$0.isEmpty }
        let icons = splitUIKitPipes(props.icons)
        while itemButtons.count > items.count { itemButtons.removeLast().removeFromSuperview() }
        while itemButtons.count < items.count {
            let b = UIButton(type: .system)
            b.contentHorizontalAlignment = .leading
            b.layer.cornerRadius = 24
            b.addTarget(self, action: #selector(handleItemTap(_:)), for: .touchUpInside)
            sheetView.addSubview(b)
            itemButtons.append(b)
        }
        for (idx, label) in items.enumerated() {
            let b = itemButtons[idx]
            b.tag = idx
            b.setTitle("  \(label)", for: .normal)
            if idx < icons.count, !icons[idx].isEmpty {
                b.setImage(PerigeeIcons.uiImage(named: icons[idx], filled: label == props.selected, pointSize: 22), for: .normal)
            } else {
                b.setImage(nil, for: .normal)
            }
        }
        applyTheme()
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, isContainer: true)
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        self.currentTheme = theme
        applyTheme()
    }

    private func applyTheme() {
        sheetView.backgroundColor = currentTheme.resolve(.surfaceLow, .fill)
        let ink = currentTheme.resolve(.surface, .ink)
        headerLabel.textColor = ink.withAlphaComponent(0.75)
        for (idx, b) in itemButtons.enumerated() {
            let selected = idx < items.count && items[idx] == props.selected
            b.backgroundColor = selected ? currentTheme.resolve(.secondaryContainer, .fill) : .clear
            let fg = selected ? currentTheme.resolve(.secondaryContainer, .ink) : ink.withAlphaComponent(0.85)
            b.setTitleColor(fg, for: .normal)
            b.tintColor = fg
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        scrimView.frame = bounds
        let dw = min(bounds.width * 0.82, 320)
        let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
        sheetView.frame = CGRect(x: rtl ? bounds.width - dw : 0, y: 0, width: dw, height: bounds.height)
        var y: CGFloat = max(24, safeAreaInsets.top + 12)
        if !headerLabel.isHidden {
            headerLabel.frame = CGRect(x: 24, y: y, width: dw - 48, height: 32)
            y += 40
        }
        for b in itemButtons {
            b.frame = CGRect(x: 12, y: y, width: dw - 24, height: 48)
            y += 52
        }
    }

    @objc private func handleScrimTap() { emitter?.emit(NavigationDrawerCodec.onDismiss()) }
    @objc private func handleItemTap(_ sender: UIButton) {
        guard sender.tag >= 0, sender.tag < items.count else { return }
        emitter?.emit(NavigationDrawerCodec.onSelect(item: items[sender.tag]))
    }
}

public final class NavigationDrawerUIKitBinding: UIKitComponentBinding {
    public let codec = NavigationDrawerCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["modal", "navigation"]

    public init(id: String = "@perigee/uikit-navigation-drawer", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<NavigationDrawerProps>) -> UIView { PerigeeNavigationDrawerView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<NavigationDrawerProps>) {
        (view as? PerigeeNavigationDrawerView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<NavigationDrawerProps>) {
        (view as? PerigeeNavigationDrawerView)?.updateAppearance(theme: scope.theme)
    }
}

// MARK: - 45. BottomAppBar (@perigee/bottom-app-bar)

public final class PerigeeBottomAppBarView: UIView {
    private var props = BottomAppBarProps()
    private var currentTheme = UIKitTheme(palette: .defaultLight)
    private var emitter: UIKitEmitter?
    private var actionButtons: [UIButton] = []
    private let fabButton = UIButton(type: .system)

    public override init(frame: CGRect) {
        super.init(frame: frame)
        fabButton.layer.cornerRadius = 16
        fabButton.addTarget(self, action: #selector(handleFab), for: .touchUpInside)
        addSubview(fabButton)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: BottomAppBarProps, theme: UIKitTheme, emitter: UIKitEmitter) {
        self.props = props
        self.currentTheme = theme
        self.emitter = emitter
        let icons = splitUIKitPipes(props.actionIcons).filter { !$0.isEmpty }
        let labels = splitUIKitPipes(props.actions)
        while actionButtons.count > icons.count { actionButtons.removeLast().removeFromSuperview() }
        while actionButtons.count < icons.count {
            let b = UIButton(type: .system)
            b.addTarget(self, action: #selector(handleAction(_:)), for: .touchUpInside)
            addSubview(b)
            actionButtons.append(b)
        }
        for (idx, icon) in icons.enumerated() {
            let b = actionButtons[idx]
            b.tag = idx
            b.setImage(PerigeeIcons.uiImage(named: icon, filled: false, pointSize: 24), for: .normal)
            b.accessibilityLabel = idx < labels.count && !labels[idx].isEmpty ? labels[idx] : icon
        }
        fabButton.isHidden = props.fabIcon.isEmpty
        if !props.fabIcon.isEmpty {
            fabButton.setImage(PerigeeIcons.uiImage(named: props.fabIcon, filled: false, pointSize: 24), for: .normal)
            fabButton.accessibilityLabel = props.fabLabel.isEmpty ? props.fabIcon : props.fabLabel
        }
        applyTheme()
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        self.currentTheme = theme
        applyTheme()
    }

    private func applyTheme() {
        backgroundColor = props.containerColor.map { currentTheme.resolve($0) } ?? currentTheme.resolve(.surfaceContainer, .fill)
        let ink = currentTheme.resolve(.surface, .ink)
        for b in actionButtons { b.tintColor = ink.withAlphaComponent(0.8) }
        fabButton.backgroundColor = currentTheme.resolve(.accentContainer, .fill)
        fabButton.tintColor = currentTheme.resolve(.accentContainer, .ink)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let h = bounds.height
        for (idx, b) in actionButtons.enumerated() {
            b.frame = CGRect(x: 12 + CGFloat(idx) * 48, y: (h - 48) * 0.5, width: 48, height: 48)
        }
        if !fabButton.isHidden {
            fabButton.frame = CGRect(x: bounds.width - 72, y: (h - 56) * 0.5, width: 56, height: 56)
        }
    }

    @objc private func handleAction(_ sender: UIButton) { emitter?.emit(BottomAppBarCodec.onAction(index: Int32(sender.tag))) }
    @objc private func handleFab() { emitter?.emit(BottomAppBarCodec.onFabPress()) }
}

public final class BottomAppBarUIKitBinding: UIKitComponentBinding {
    public let codec = BottomAppBarCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["toolbar"]
    public let metrics: [String: ControlMetrics] = [
        "bottom_app_bar": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 0, minHeight: 80),
    ]

    public init(id: String = "@perigee/uikit-bottom-app-bar", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<BottomAppBarProps>) -> UIView { PerigeeBottomAppBarView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<BottomAppBarProps>) {
        (view as? PerigeeBottomAppBarView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<BottomAppBarProps>) {
        (view as? PerigeeBottomAppBarView)?.updateAppearance(theme: scope.theme)
    }
}

// MARK: - 46. Carousel (@perigee/carousel)

public final class PerigeeCarouselView: UIScrollView, UIScrollViewDelegate {
    private var props = CarouselProps()
    private var emitter: UIKitEmitter?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        delegate = self
        showsHorizontalScrollIndicator = false
        showsVerticalScrollIndicator = false
        decelerationRate = .fast
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: CarouselProps, emitter: UIKitEmitter) {
        let prev = self.props.selectedIndex
        self.props = props
        self.emitter = emitter
        setNeedsLayout()
        if prev != props.selectedIndex {
            let stride = max(1, CGFloat(props.itemWidth + props.itemSpacing))
            setContentOffset(CGPoint(x: CGFloat(max(0, props.selectedIndex)) * stride, y: 0), animated: window != nil)
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let itemW = max(1, CGFloat(props.itemWidth))
        let spacing = max(0, CGFloat(props.itemSpacing))
        var x: CGFloat = 0
        for sub in subviews {
            let cw = sub.bounds.width > 0 ? sub.bounds.width : itemW
            let ch = sub.bounds.height > 0 ? sub.bounds.height : bounds.height
            sub.frame = CGRect(x: x, y: 0, width: cw, height: ch)
            x += cw + spacing
        }
        contentSize = CGSize(width: max(bounds.width, x), height: bounds.height)
    }

    public func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        reportSettled()
    }

    public func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate { reportSettled() }
    }

    private func reportSettled() {
        let stride = max(1, CGFloat(props.itemWidth + props.itemSpacing))
        let idx = max(0, min(max(0, subviews.count - 1), Int((contentOffset.x / stride).rounded())))
        emitter?.emit(CarouselCodec.onSelect(index: Int32(idx)))
    }
}

public final class CarouselUIKitBinding: UIKitComponentBinding {
    public let codec = CarouselCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["carousel", "scroll"]

    public init(id: String = "@perigee/uikit-carousel", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<CarouselProps>) -> UIView { PerigeeCarouselView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<CarouselProps>) {
        (view as? PerigeeCarouselView)?.configure(props: scope.props, emitter: scope.emitter)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<CarouselProps>) {
        view.setNeedsDisplay()
    }
}
#endif
