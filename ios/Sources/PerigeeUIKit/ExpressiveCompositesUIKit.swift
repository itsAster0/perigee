#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

private func pipeList(_ raw: String) -> [String] {
    raw.trimmingCharacters(in: .whitespaces).isEmpty
        ? []
        : raw.split(separator: "|", omittingEmptySubsequences: false).map { $0.trimmingCharacters(in: .whitespaces) }
}

// MARK: - AppBar

/// Frames around the measured title of the small, medium and large bars, with and without a
/// subtitle line. Heights follow `AppBarSmallTokens` and the flexible bar tokens.
let appBarMetrics: [String: ControlMetrics] = {
    // (size, height, subtitle height, title line, subtitle line, space under the text)
    let specs: [(String, Float, Float, Float, Float, Float?)] = [
        ("small", 64, 64, 28, 16, nil),
        ("medium", 112, 136, 36, 20, 24),
        ("large", 120, 152, 44, 24, 28),
    ]
    var out: [String: ControlMetrics] = [:]
    for (size, height, subtitleHeight, line, subLine, bottom) in specs {
        for withSubtitle in [false, true] {
            let h = withSubtitle ? subtitleHeight : height
            let sub = withSubtitle ? subLine : 0
            let top: Float
            let below: Float
            if let bottom {
                top = h - bottom - sub - line
                below = bottom + sub
            } else {
                top = (h - line - sub) / 2
                below = top + sub
            }
            let key = "app_bar.\(size)" + (withSubtitle ? ".subtitle" : "")
            out[key] = ControlMetrics(inset: Edges(start: 16, top: top, end: 16, bottom: below), minWidth: 0, minHeight: h)
        }
    }
    return out
}()

public final class PerigeeAppBarView: UIView {
    private let titleLabel = UILabel()
    private let subtitleLabel = UILabel()
    private let navigationButton = UIButton(type: .system)
    private var actionButtons: [UIButton] = []
    private var currentProps = AppBarCodec.shared.initial
    private var emitter: UIKitEmitter?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        titleLabel.adjustsFontForContentSizeCategory = true
        titleLabel.accessibilityTraits = .header
        addSubview(titleLabel)
        addSubview(subtitleLabel)
        navigationButton.addTarget(self, action: #selector(navigate), for: .touchUpInside)
        addSubview(navigationButton)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    @objc private func navigate() {
        emitter?.emit(AppBarCodec.onNavigate())
    }

    @objc private func act(_ sender: UIButton) {
        emitter?.emit(AppBarCodec.onAction(index: Int32(sender.tag)))
    }

    func configure(props: AppBarProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        self.emitter = emitter
        titleLabel.text = props.title
        titleLabel.numberOfLines = Int(max(1, min(3, props.titleLines)))
        titleLabel.textAlignment = props.centered ? .center : .natural
        subtitleLabel.text = props.subtitle
        subtitleLabel.isHidden = props.subtitle.trimmingCharacters(in: .whitespaces).isEmpty
        subtitleLabel.textAlignment = titleLabel.textAlignment
        let expanded: CGFloat
        switch props.size {
        case .small: expanded = 22
        case .medium: expanded = 28
        case .large: expanded = 36
        }
        let collapse = CGFloat(max(0.0, min(1.0, props.collapseProgress)))
        let effective = expanded + (22.0 - expanded) * collapse
        titleLabel.font = UIFontMetrics(forTextStyle: .title2).scaledFont(for: .systemFont(ofSize: effective))
        subtitleLabel.font = UIFont.preferredFont(forTextStyle: .footnote)

        navigationButton.isHidden = props.navigation.trimmingCharacters(in: .whitespaces).isEmpty
        navigationButton.setImage(PerigeeIcons.uiImage(named: props.navigation, pointSize: 20), for: .normal)
        navigationButton.accessibilityLabel = props.navigationLabel.isEmpty ? props.navigation : props.navigationLabel

        let icons = pipeList(props.actions).filter { !$0.isEmpty }
        let labels = pipeList(props.actionLabels)
        while actionButtons.count > icons.count {
            actionButtons.removeLast().removeFromSuperview()
        }
        while actionButtons.count < icons.count {
            let button = UIButton(type: .system)
            button.addTarget(self, action: #selector(act(_:)), for: .touchUpInside)
            addSubview(button)
            actionButtons.append(button)
        }
        for (index, icon) in icons.enumerated() {
            let button = actionButtons[index]
            button.tag = index
            button.setImage(PerigeeIcons.uiImage(named: icon, pointSize: 20), for: .normal)
            button.accessibilityLabel = index < labels.count && !labels[index].isEmpty ? labels[index] : icon
        }
        alpha = CGFloat(max(0, min(1, shared.opacity)))
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, isContainer: true)
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let raised = currentProps.scrolled || currentProps.collapseProgress > 0.05
        backgroundColor = currentProps.containerColor.map { theme.resolve($0) }
            ?? (raised ? theme.resolve(.surfaceContainer, .fill) : theme.resolve(.surface, .fill))
        let ink = currentProps.titleColor.map { theme.resolve($0) } ?? theme.resolve(.surface, .ink)
        titleLabel.textColor = ink
        subtitleLabel.textColor = ink.withAlphaComponent(0.72)
        navigationButton.tintColor = ink
        for button in actionButtons {
            button.tintColor = ink.withAlphaComponent(0.8)
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
        let w = bounds.width
        func x(_ leading: CGFloat, _ width: CGFloat) -> CGFloat { rtl ? w - leading - width : leading }
        navigationButton.frame = CGRect(x: x(4, 48), y: 8, width: 48, height: 48)
        for (index, button) in actionButtons.enumerated() {
            let fromEnd = CGFloat(actionButtons.count - index) * 48 + 4
            button.frame = CGRect(x: x(w - fromEnd, 48), y: 8, width: 48, height: 48)
        }
        let small = currentProps.size == .small
        let hasSubtitle = !subtitleLabel.isHidden
        let leading: CGFloat = small && !navigationButton.isHidden ? 52 : 16
        let trailing: CGFloat = small && !actionButtons.isEmpty ? CGFloat(actionButtons.count) * 48 + 4 : 16
        let boxWidth = max(0, w - leading - trailing)
        let titleHeight = titleLabel.sizeThatFits(CGSize(width: boxWidth, height: .greatestFiniteMagnitude)).height
        let subHeight = hasSubtitle ? subtitleLabel.sizeThatFits(CGSize(width: boxWidth, height: .greatestFiniteMagnitude)).height : 0
        let top: CGFloat
        switch currentProps.size {
        case .small: top = (bounds.height - titleHeight - subHeight) / 2
        case .medium: top = bounds.height - 24 - subHeight - titleHeight
        case .large: top = bounds.height - 28 - subHeight - titleHeight
        }
        titleLabel.frame = CGRect(x: x(leading, boxWidth), y: top, width: boxWidth, height: titleHeight)
        subtitleLabel.frame = CGRect(x: x(leading, boxWidth), y: top + titleHeight, width: boxWidth, height: subHeight)
    }
}

public final class AppBarUIKitBinding: UIKitComponentBinding {
    public let codec = AppBarCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "toolbar"]
    public let metrics: [String: ControlMetrics] = appBarMetrics

    public init(id: String = "@perigee/uikit-app-bar", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<AppBarProps>) -> UIView {
        PerigeeAppBarView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<AppBarProps>) {
        guard let bar = view as? PerigeeAppBarView else { return }
        bar.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<AppBarProps>) {
        (view as? PerigeeAppBarView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - ButtonGroup

/// A row of buttons placed by the engine. With overflow, the buttons that don't fit are hidden
/// behind a trailing menu button that reports the first hidden one.
public final class PerigeeButtonGroupView: UIView {
    public let contentContainer = UIView()
    private let overflowButton = UIButton(type: .system)
    private var currentProps = ButtonGroupCodec.shared.initial
    private var emitter: UIKitEmitter?
    public private(set) var firstHidden: Int = .max

    public override init(frame: CGRect) {
        super.init(frame: frame)
        contentContainer.clipsToBounds = true
        addSubview(contentContainer)
        overflowButton.setImage(PerigeeIcons.uiImage(named: "more-vertical", pointSize: 20), for: .normal)
        overflowButton.layer.cornerRadius = 20
        overflowButton.isHidden = true
        overflowButton.addTarget(self, action: #selector(overflow), for: .touchUpInside)
        addSubview(overflowButton)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    @objc private func overflow() {
        emitter?.emit(ButtonGroupCodec.onOverflow(first: Int32(firstHidden)))
    }

    func configure(props: ButtonGroupProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        self.emitter = emitter
        overflowButton.accessibilityLabel = props.overflowLabel.isEmpty ? "More" : props.overflowLabel
        alpha = CGFloat(max(0, min(1, shared.opacity)))
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, isContainer: true)
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
    }

    private func applyTheme(_ theme: UIKitTheme) {
        overflowButton.backgroundColor = theme.palette.tonal
        overflowButton.tintColor = theme.palette.tonalInk
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        contentContainer.frame = bounds
        let children = contentContainer.subviews
        let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
        let w = bounds.width
        func reach(_ view: UIView) -> CGFloat { rtl ? w - view.frame.minX : view.frame.maxX }
        firstHidden = .max
        overflowButton.isHidden = true
        if currentProps.overflow, children.contains(where: { reach($0) > w + 0.5 }) {
            let gap: CGFloat = children.count > 1
                ? max(0, rtl ? children[0].frame.minX - children[1].frame.maxX : children[1].frame.minX - children[0].frame.maxX)
                : 0
            var shown = 0
            while shown < children.count, reach(children[shown]) + gap + 48 <= w { shown += 1 }
            firstHidden = shown
            let start = shown == 0 ? 0 : reach(children[shown - 1]) + gap
            let size = min(40, bounds.height)
            let leading = start + (48 - size) / 2
            overflowButton.frame = CGRect(x: rtl ? w - leading - size : leading, y: (bounds.height - size) / 2, width: size, height: size)
            overflowButton.layer.cornerRadius = size / 2
            overflowButton.isHidden = false
        }
        for (index, child) in children.enumerated() {
            let hidden = index >= firstHidden
            child.alpha = hidden ? 0 : 1
            child.isUserInteractionEnabled = !hidden
            child.accessibilityElementsHidden = hidden
        }
    }
}

public final class ButtonGroupUIKitBinding: UIKitComponentBinding {
    public let codec = ButtonGroupCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "toolbar"]

    public init(id: String = "@perigee/uikit-button-group", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ButtonGroupProps>) -> UIView {
        PerigeeButtonGroupView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ButtonGroupProps>) {
        guard let group = view as? PerigeeButtonGroupView else { return }
        group.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ButtonGroupProps>) {
        (view as? PerigeeButtonGroupView)?.updateAppearanceOnly(theme: scope.theme)
    }

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeButtonGroupView)?.contentContainer ?? view
    }
}

// MARK: - FabMenu

/// A 56pt toggle that turns into a circle with a close icon, and a column of pill items shown
/// in the window above it while open (`FabMenuBaselineTokens`).
public final class PerigeeFabMenuView: UIButton {
    private var currentProps = FabMenuCodec.shared.initial
    private var emitter: UIKitEmitter?
    private var theme: UIKitTheme?
    private let itemsStack = UIStackView()

    public override init(frame: CGRect) {
        super.init(frame: frame)
        layer.shadowColor = UIColor.black.cgColor
        layer.shadowOpacity = 0.18
        layer.shadowRadius = 6
        layer.shadowOffset = CGSize(width: 0, height: 3)
        addTarget(self, action: #selector(toggle), for: .touchUpInside)
        itemsStack.axis = .vertical
        itemsStack.alignment = .trailing
        itemsStack.spacing = 4
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    @objc private func toggle() {
        emitter?.emit(FabMenuCodec.onToggle(open: !currentProps.open))
    }

    @objc private func selectItem(_ sender: UIButton) {
        let items = pipeList(currentProps.items).filter { !$0.isEmpty }
        guard sender.tag < items.count else { return }
        emitter?.emit(FabMenuCodec.onSelect(value: items[sender.tag], index: Int32(sender.tag)))
    }

    func configure(props: FabMenuProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        self.emitter = emitter
        self.theme = theme
        setImage(PerigeeIcons.uiImage(named: props.open ? "close" : props.icon, pointSize: props.open ? 20 : 24), for: .normal)
        alpha = CGFloat(max(0, min(1, shared.opacity)))
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label.isEmpty ? (props.open ? "close" : props.icon) : props.label,
            defaultTraits: .button
        )
        applyTheme(theme)
        syncItems()
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        self.theme = theme
        applyTheme(theme)
        syncItems()
    }

    private func colors(_ theme: UIKitTheme) -> (item: UIColor, onItem: UIColor, open: UIColor, onOpen: UIColor) {
        let role: ColorRole
        switch currentProps.variant {
        case .primary: role = .accent
        case .secondary: role = .secondary
        case .tertiary: role = .tertiary
        }
        return (theme.palette.tonal, theme.palette.tonalInk, theme.resolve(role, .fill), theme.resolve(role, .ink))
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let c = colors(theme)
        backgroundColor = currentProps.open ? c.open : c.item
        tintColor = currentProps.open ? c.onOpen : c.onItem
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let size = min(bounds.width, bounds.height)
        layer.cornerRadius = currentProps.open ? size / 2 : min(16, size / 2)
        placeItems()
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        syncItems()
    }

    public override func removeFromSuperview() {
        itemsStack.removeFromSuperview()
        super.removeFromSuperview()
    }

    private func syncItems() {
        let items = pipeList(currentProps.items).filter { !$0.isEmpty }
        guard currentProps.open, !items.isEmpty, let window, let theme else {
            itemsStack.removeFromSuperview()
            return
        }
        let icons = pipeList(currentProps.icons)
        let c = colors(theme)
        itemsStack.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (index, label) in items.enumerated() {
            let button = UIButton(type: .system)
            button.tag = index
            button.setTitle(label, for: .normal)
            button.titleLabel?.font = UIFontMetrics(forTextStyle: .headline).scaledFont(for: .systemFont(ofSize: 16, weight: .medium))
            if index < icons.count, !icons[index].isEmpty {
                button.setImage(PerigeeIcons.uiImage(named: icons[index], pointSize: 20), for: .normal)
            }
            button.backgroundColor = c.item
            button.tintColor = c.onItem
            button.setTitleColor(c.onItem, for: .normal)
            button.contentEdgeInsets = UIEdgeInsets(top: 0, left: 24, bottom: 0, right: 24)
            button.imageEdgeInsets = UIEdgeInsets(top: 0, left: -4, bottom: 0, right: 4)
            button.heightAnchor.constraint(equalToConstant: 56).isActive = true
            button.layer.cornerRadius = 28
            button.addTarget(self, action: #selector(selectItem(_:)), for: .touchUpInside)
            itemsStack.addArrangedSubview(button)
        }
        if itemsStack.superview !== window {
            window.addSubview(itemsStack)
        }
        placeItems()
    }

    private func placeItems() {
        guard let window, itemsStack.superview === window else { return }
        let fitting = itemsStack.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize)
        let anchor = convert(bounds, to: window)
        let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
        let x = rtl ? anchor.minX : anchor.maxX - fitting.width
        itemsStack.frame = CGRect(x: x, y: anchor.minY - 8 - fitting.height, width: fitting.width, height: fitting.height)
    }
}

public final class FabMenuUIKitBinding: UIKitComponentBinding {
    public let codec = FabMenuCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "menu", "press", "toggle"]
    public let metrics: [String: ControlMetrics] = [
        "fab_menu": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 56, minHeight: 56),
    ]

    public init(id: String = "@perigee/uikit-fab-menu", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<FabMenuProps>) -> UIView {
        PerigeeFabMenuView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<FabMenuProps>) {
        guard let menu = view as? PerigeeFabMenuView else { return }
        menu.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<FabMenuProps>) {
        (view as? PerigeeFabMenuView)?.updateAppearanceOnly(theme: scope.theme)
    }
}
#endif
