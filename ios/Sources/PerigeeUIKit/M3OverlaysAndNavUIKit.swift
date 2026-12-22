#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

private func parseDelimitedItems(_ raw: String) -> [String] {
    let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    if trimmed.isEmpty { return [] }
    let sep: Character = trimmed.contains("|") ? "|" : ","
    return trimmed
        .split(separator: sep, omittingEmptySubsequences: true)
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
}

private func parseDelimitedPreserveEmpty(_ raw: String) -> [String] {
    if raw.isEmpty { return [] }
    let sep: Character = raw.contains("|") ? "|" : ","
    return raw
        .split(separator: sep, omittingEmptySubsequences: false)
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
}

// MARK: - 25. Dialog

public final class PerigeeDialogView: UIView {
    public let scrimButton = UIButton(type: .custom)
    public let cardView = UIView()
    private let cardBackdrop = UIVisualEffectView(effect: nil)
    public let titleLabel = UILabel()
    public let contentContainer = UIView()
    private var currentProps: DialogProps = DialogCodec.shared.initial
    private var dismissHandler: (() -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        scrimButton.backgroundColor = UIColor.black.withAlphaComponent(0.45)
        scrimButton.addAction(UIAction { [weak self] _ in self?.dismissHandler?() }, for: .touchUpInside)
        addSubview(scrimButton)

        cardView.layer.cornerRadius = 28
        cardView.layer.masksToBounds = false
        cardView.layer.shadowColor = UIColor.black.cgColor
        cardView.layer.shadowOpacity = 0.22
        cardView.layer.shadowRadius = 16
        cardView.layer.shadowOffset = CGSize(width: 0, height: 8)
        cardBackdrop.isUserInteractionEnabled = false
        cardView.addSubview(cardBackdrop)
        addSubview(cardView)

        titleLabel.font = UIFont.systemFont(ofSize: 22, weight: .semibold)
        titleLabel.numberOfLines = 2
        contentContainer.clipsToBounds = true
        cardView.addSubview(titleLabel)
        cardView.addSubview(contentContainer)
    }

    /// Computes the dialog content width in physical pixels (`cardW - 48pt`, capped at `512pt`),
    /// matching Rust layout (`dialog_content_width_px`) and Android `PerigeeDialogView`.
    internal static func contentWidthPx(viewportWidthPx: Int32, scale: CGFloat) -> Int32 {
        guard viewportWidthPx > 0, scale.isFinite, scale > 0 else { return 0 }
        let wPt = CGFloat(viewportWidthPx) / scale
        let maxW = min(max(wPt - 48, 240), 560)
        let cardW = min(maxW, max(wPt - 32, 0))
        let contentPt = min(max(cardW - 48, 0), 512)
        return min(max(Int32((contentPt * scale).rounded()), 0), viewportWidthPx)
    }

    required init?(coder: NSCoder) { nil }

    func configure(props: DialogProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        let wasOpen = currentProps.open
        currentProps = props
        isHidden = !props.open
        titleLabel.text = props.title
        titleLabel.isHidden = props.title.isEmpty
        dismissHandler = {
            if props.canDismiss {
                emitter.emit(DialogCodec.onDismiss())
            } else {
                emitter.emit(DialogCodec.onBackBlocked())
            }
        }
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.title.isEmpty ? nil : props.title,
            defaultTraits: []
        )
        setNeedsLayout()
        if props.open && !wasOpen && window != nil && !UIAccessibility.isReduceMotionEnabled {
            cardView.alpha = 0
            cardView.transform = CGAffineTransform(scaleX: 0.92, y: 0.92)
            UIView.animate(
                withDuration: 0.24,
                delay: 0,
                usingSpringWithDamping: 0.86,
                initialSpringVelocity: 0.4,
                options: [.allowUserInteraction]
            ) {
                self.cardView.alpha = 1
                self.cardView.transform = .identity
            }
        }
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
    }

    private func applyTheme(_ theme: UIKitTheme) {
        if PerigeeGlass.isLiquidGlassAvailable {
            cardBackdrop.isHidden = false
            PerigeeGlass.applyBackdrop(
                to: cardBackdrop,
                style: .regular,
                interactive: false,
                tintColor: theme.resolve(.surfaceHigh, .fill).withAlphaComponent(0.75),
                cornerRadius: 28
            )
            cardView.backgroundColor = .clear
        } else {
            cardBackdrop.isHidden = true
            cardView.backgroundColor = theme.resolve(.surfaceHigh, .fill)
        }
        titleLabel.textColor = theme.resolve(.surface, .ink)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        scrimButton.frame = bounds
        let maxW = min(max(bounds.width - 48, 240), 560)
        let cardW = min(maxW, max(bounds.width - 32, 0))
        let pad: CGFloat = 24
        let titleH: CGFloat = currentProps.title.isEmpty ? 0 : 34
        let titleGap: CGFloat = currentProps.title.isEmpty ? 0 : 12
        var maxChildBottom: CGFloat = 0
        for sub in contentContainer.subviews {
            maxChildBottom = max(maxChildBottom, sub.frame.maxY)
        }
        let desiredH = min(max(titleH + titleGap + maxChildBottom + pad * 2, 120), max(bounds.height - 64, 120))
        cardView.frame = CGRect(
            x: (bounds.width - cardW) * 0.5,
            y: (bounds.height - desiredH) * 0.5,
            width: cardW,
            height: desiredH
        )
        cardBackdrop.frame = cardView.bounds
        cardView.layer.shadowPath = UIBezierPath(roundedRect: cardView.bounds, cornerRadius: 28).cgPath
        titleLabel.frame = CGRect(x: pad, y: pad, width: max(cardW - pad * 2, 0), height: titleH)
        let contentTop = pad + titleH + titleGap
        contentContainer.frame = CGRect(
            x: pad,
            y: contentTop,
            width: max(cardW - pad * 2, 0),
            height: max(desiredH - contentTop - pad, 0)
        )
    }
}

public final class DialogUIKitBinding: UIKitComponentBinding {
    public let codec = DialogCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["dialog", "modal"]

    public init(id: String = "@perigee/uikit-dialog", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<DialogProps>) -> UIView { PerigeeDialogView() }
    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeDialogView)?.contentContainer ?? view
    }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<DialogProps>) {
        (view as? PerigeeDialogView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<DialogProps>) {
        (view as? PerigeeDialogView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 26. Snackbar

public final class PerigeeSnackbarView: UIView {
    public let barView = UIView()
    public let messageLabel = UILabel()
    public let actionButton = UIButton(type: .system)
    private var currentProps: SnackbarProps = SnackbarCodec.shared.initial
    private var actionHandler: (() -> Void)?
    private var dismissHandler: (() -> Void)?
    private var dismissWork: DispatchWorkItem?
    private var motion = MotionScheme()
    private var swipedAway = false
    private lazy var arrival = SpringAnimation(0, threshold: 0.004) { [weak self] value in
        guard let self else { return }
        if value <= 0 && !self.currentProps.open { self.isHidden = true }
        self.placeBar()
    }
    private lazy var swipe = SpringAnimation(0, threshold: 0.5) { [weak self] _ in self?.placeBar() }

    public override init(frame: CGRect) {
        super.init(frame: frame)
        barView.layer.cornerRadius = 12
        barView.layer.shadowColor = UIColor.black.cgColor
        barView.layer.shadowOpacity = 0.2
        barView.layer.shadowRadius = 10
        barView.layer.shadowOffset = CGSize(width: 0, height: 4)
        addSubview(barView)

        messageLabel.font = UIFont.systemFont(ofSize: 14, weight: .regular)
        messageLabel.numberOfLines = 2
        barView.addSubview(messageLabel)

        actionButton.titleLabel?.font = UIFont.systemFont(ofSize: 14, weight: .semibold)
        actionButton.addAction(UIAction { [weak self] _ in
            self?.cancelTimer()
            self?.actionHandler?()
        }, for: .touchUpInside)
        barView.addSubview(actionButton)
        barView.addGestureRecognizer(UIPanGestureRecognizer(target: self, action: #selector(handleSwipe(_:))))
    }

    /// Slides, scales and fades the bar with its way in and out and with the finger.
    private func placeBar() {
        let arrived = arrival.value
        let width = max(1, Double(bounds.width))
        let swiped = min(1, abs(swipe.value) / width)
        barView.alpha = CGFloat(min(1, max(0, arrived)) * (1 - swiped))
        let scale = 0.9 + 0.1 * arrived
        barView.transform = .style(x: swipe.value, y: (1 - arrived) * 32, degrees: 0, scaleX: scale, scaleY: scale)
    }

    @objc private func handleSwipe(_ pan: UIPanGestureRecognizer) {
        guard currentProps.open, !swipedAway else { return }
        switch pan.state {
        case .began, .changed:
            // The message must not time out under the finger.
            cancelTimer()
            swipe.snap(to: Double(pan.translation(in: self).x))
        case .ended, .cancelled, .failed:
            let leaves = pan.state == .ended && swipeDismisses(
                offset: swipe.value,
                speed: Double(pan.velocity(in: self).x),
                width: Double(barView.bounds.width)
            )
            if leaves {
                swipedAway = true
                swipe.animate(to: swipe.value < 0 ? -Double(bounds.width) : Double(bounds.width), motion.defaultEffects, in: motion)
                dismissHandler?()
            } else {
                swipe.animate(to: 0, motion.fastSpatial, in: motion)
                scheduleTimer(durationMs: currentProps.durationMs)
            }
        default: break
        }
    }

    private func syncArrival(wasOpen: Bool, messageChanged: Bool) {
        if currentProps.open {
            isHidden = false
            if !wasOpen || messageChanged {
                swipedAway = false
                swipe.snap(to: 0)
            }
            arrival.animate(to: 1, motion.fastSpatial, in: motion)
        } else if wasOpen && window != nil && !swipedAway {
            arrival.animate(to: 0, motion.fastEffects, in: motion)
        } else if wasOpen || !arrival.isRunning {
            arrival.snap(to: 0)
            isHidden = true
        }
        placeBar()
    }

    required init?(coder: NSCoder) { nil }

    func configure(props: SnackbarProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        let wasOpen = currentProps.open
        let messageChanged = currentProps.message != props.message
        let changed = messageChanged || currentProps.durationMs != props.durationMs
        currentProps = props
        motion = theme.motion
        if props.open || !wasOpen {
            // It keeps its last words on the way out.
            messageLabel.text = props.message
            actionButton.setTitle(props.actionLabel, for: .normal)
            actionButton.isHidden = props.actionLabel.isEmpty
        }
        syncArrival(wasOpen: wasOpen, messageChanged: messageChanged)
        actionHandler = { emitter.emit(SnackbarCodec.onAction()) }
        dismissHandler = { emitter.emit(SnackbarCodec.onDismiss()) }
        applyTheme(theme)
        if !props.open {
            cancelTimer()
        } else if !wasOpen || changed {
            scheduleTimer(durationMs: props.durationMs)
        }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.message.isEmpty ? nil : props.message,
            defaultTraits: []
        )
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let inverseSurface = theme.resolve(.surface, .ink)
        let inverseOnSurface = theme.resolve(.surface, .fill)
        let primary = theme.resolve(.accent, .fill)
        barView.backgroundColor = inverseSurface
        messageLabel.textColor = inverseOnSurface
        actionButton.setTitleColor(Self.deriveInversePrimary(primary: primary, inverseSurface: inverseSurface), for: .normal)
    }

    /// Derives a readable M3 `inversePrimary` against `inverseSurface` (matching Android
    /// `Material3ColorTokens.deriveInversePrimary`), so monochrome `#000000` light accents remain
    /// legible on dark snackbars.
    internal static func deriveInversePrimary(primary: UIColor, inverseSurface: UIColor) -> UIColor {
        func rgba(_ c: UIColor) -> (CGFloat, CGFloat, CGFloat, CGFloat) {
            var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 1
            if c.getRed(&r, green: &g, blue: &b, alpha: &a) {
                return (r, g, b, a)
            }
            var w: CGFloat = 0
            if c.getWhite(&w, alpha: &a) {
                return (w, w, w, a)
            }
            return (0, 0, 0, 1)
        }
        func lum(_ rgb: (CGFloat, CGFloat, CGFloat, CGFloat)) -> CGFloat {
            0.2126 * rgb.0 + 0.7152 * rgb.1 + 0.0722 * rgb.2
        }
        func blend(_ a: (CGFloat, CGFloat, CGFloat, CGFloat), _ target: CGFloat, _ t: CGFloat) -> (CGFloat, CGFloat, CGFloat, CGFloat) {
            (a.0 + (target - a.0) * t, a.1 + (target - a.1) * t, a.2 + (target - a.2) * t, 1.0)
        }
        let p = rgba(primary)
        let inv = rgba(inverseSurface)
        let invLum = lum(inv)
        let invDark = invLum < 0.45
        let target: CGFloat = invDark ? 1.0 : 0.0
        var cand = blend(p, target, invDark ? 0.55 : 0.45)
        if abs(lum(cand) - invLum) < 0.42 {
            cand = blend(p, target, invDark ? 0.78 : 0.72)
        }
        return UIColor(red: cand.0, green: cand.1, blue: cand.2, alpha: 1.0)
    }

    private func cancelTimer() {
        dismissWork?.cancel()
        dismissWork = nil
    }

    private func scheduleTimer(durationMs: Int32) {
        cancelTimer()
        guard durationMs > 0 else { return }
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.currentProps.open, !self.swipedAway else { return }
            self.dismissHandler?()
        }
        dismissWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(Int(durationMs)), execute: work)
    }

    public override func willMove(toWindow newWindow: UIWindow?) {
        super.willMove(toWindow: newWindow)
        if newWindow == nil {
            cancelTimer()
            arrival.finish()
            swipe.finish()
        }
    }

    public override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard !isHidden, currentProps.open, !swipedAway else { return nil }
        let barPoint = convert(point, to: barView)
        if barView.bounds.contains(barPoint) {
            return super.hitTest(point, with: event)
        }
        return nil
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let marginX: CGFloat = 16
        let barW = min(max(bounds.width - marginX * 2, 0), 520)
        let barH: CGFloat = 48
        let bottomInset = safeAreaInsets.bottom
        let left = (bounds.width - barW) * 0.5
        let bottom = max(bounds.height - bottomInset - 16, barH)
        // Not the frame: the bar may be on its way with a transform.
        barView.bounds = CGRect(x: 0, y: 0, width: barW, height: barH)
        barView.center = CGPoint(x: left + barW / 2, y: bottom - barH / 2)

        let padX: CGFloat = 16
        var actionW: CGFloat = 0
        if !actionButton.isHidden {
            actionW = max(actionButton.sizeThatFits(CGSize(width: barW * 0.45, height: barH)).width + 8, 44)
            actionButton.frame = CGRect(x: barW - padX - actionW, y: 0, width: actionW, height: barH)
        }
        let msgW = max(barW - padX * 2 - (actionW > 0 ? actionW + 12 : 0), 0)
        messageLabel.frame = CGRect(x: padX, y: 0, width: msgW, height: barH)
    }
}

public final class SnackbarUIKitBinding: UIKitComponentBinding {
    public let codec = SnackbarCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["overlay", "snackbar"]

    public init(id: String = "@perigee/uikit-snackbar", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<SnackbarProps>) -> UIView { PerigeeSnackbarView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<SnackbarProps>) {
        (view as? PerigeeSnackbarView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<SnackbarProps>) {
        (view as? PerigeeSnackbarView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 27. SearchBar

public final class PerigeeSearchBarView: UIView, UISearchBarDelegate {
    public let searchBar = UISearchBar()
    private var currentProps: SearchBarProps = SearchBarCodec.shared.initial
    private var emitter: UIKitEmitter?
    private var localSeq: Int32 = 0
    private var suppressing = false

    public override init(frame: CGRect) {
        super.init(frame: frame)
        searchBar.searchBarStyle = .minimal
        searchBar.delegate = self
        addSubview(searchBar)
    }

    required init?(coder: NSCoder) { nil }

    func configure(props: SearchBarProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        self.emitter = emitter
        searchBar.placeholder = props.placeholder
        searchBar.isUserInteractionEnabled = !props.disabled
        alpha = props.disabled ? 0.5 : CGFloat(max(0, min(1, shared.opacity)))
        if props.editSeq >= localSeq {
            localSeq = props.editSeq
            if (searchBar.text ?? "") != props.value {
                suppressing = true
                searchBar.text = props.value
                suppressing = false
            }
        }
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.placeholder.isEmpty ? "Search" : props.placeholder,
            defaultTraits: props.disabled ? [.notEnabled] : []
        )
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
    }

    private func applyTheme(_ theme: UIKitTheme) {
        searchBar.tintColor = theme.resolve(.accent, .fill)
        searchBar.searchTextField.textColor = theme.resolve(.surface, .ink)
        searchBar.searchTextField.backgroundColor = theme.resolve(.surfaceHigh, .fill)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        searchBar.frame = bounds
    }

    public func searchBar(_ searchBar: UISearchBar, textDidChange searchText: String) {
        if suppressing { return }
        localSeq += 1
        emitter?.emit(SearchBarCodec.onEdit(text: searchText, seq: localSeq))
        if searchText.isEmpty {
            emitter?.emit(SearchBarCodec.onClear())
        }
    }

    public func searchBarSearchButtonClicked(_ searchBar: UISearchBar) {
        emitter?.emit(SearchBarCodec.onSubmit(text: searchBar.text ?? ""))
    }
}

public final class SearchBarUIKitBinding: UIKitComponentBinding {
    public let codec = SearchBarCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "editable", "focus", "ime", "keyboard"]
    public let metrics: [String: ControlMetrics] = [
        "search_bar": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 200, minHeight: 56),
    ]

    public init(id: String = "@perigee/uikit-search-bar", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<SearchBarProps>) -> UIView { PerigeeSearchBarView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<SearchBarProps>) {
        (view as? PerigeeSearchBarView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<SearchBarProps>) {
        (view as? PerigeeSearchBarView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 28. Menu

public final class PerigeeMenuView: UIView {
    public let scrimButton = UIButton(type: .custom)
    public let cardView = UIView()
    private let cardBackdrop = UIVisualEffectView(effect: nil)
    public private(set) var rowButtons: [UIButton] = []
    private var currentProps: MenuProps = MenuCodec.shared.initial
    private var items: [String] = []
    private var icons: [String] = []
    private var dismissHandler: (() -> Void)?
    private var selectHandler: ((String, Int32) -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        scrimButton.backgroundColor = UIColor.black.withAlphaComponent(0.32)
        scrimButton.addAction(UIAction { [weak self] _ in self?.dismissHandler?() }, for: .touchUpInside)
        addSubview(scrimButton)

        cardView.layer.cornerRadius = 16
        cardView.layer.shadowColor = UIColor.black.cgColor
        cardView.layer.shadowOpacity = 0.18
        cardView.layer.shadowRadius = 12
        cardView.layer.shadowOffset = CGSize(width: 0, height: 6)
        cardBackdrop.isUserInteractionEnabled = false
        cardView.addSubview(cardBackdrop)
        addSubview(cardView)
    }

    required init?(coder: NSCoder) { nil }

    func configure(props: MenuProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        let wasOpen = currentProps.open
        currentProps = props
        items = parseDelimitedItems(props.items)
        icons = parseDelimitedPreserveEmpty(props.icons)
        isHidden = !props.open || items.isEmpty
        dismissHandler = { emitter.emit(MenuCodec.onDismiss()) }
        selectHandler = { value, idx in emitter.emit(MenuCodec.onSelect(value: value, index: idx)) }
        rebuildRows(theme: theme)
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, defaultLabel: nil, defaultTraits: [])
        setNeedsLayout()
        if props.open && !wasOpen && !items.isEmpty && window != nil && !UIAccessibility.isReduceMotionEnabled {
            cardView.alpha = 0
            cardView.transform = CGAffineTransform(scaleX: 0.94, y: 0.94)
            UIView.animate(
                withDuration: 0.2,
                delay: 0,
                usingSpringWithDamping: 0.86,
                initialSpringVelocity: 0.4,
                options: [.allowUserInteraction]
            ) {
                self.cardView.alpha = 1
                self.cardView.transform = .identity
            }
        }
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
    }

    private func rebuildRows(theme: UIKitTheme) {
        for btn in rowButtons { btn.removeFromSuperview() }
        rowButtons.removeAll()
        for (idx, label) in items.enumerated() {
            let btn = UIButton(type: .system)
            btn.contentHorizontalAlignment = .leading
            btn.titleLabel?.font = UIFont.systemFont(ofSize: 15, weight: .regular)
            btn.layer.cornerRadius = 10
            var config = UIButton.Configuration.plain()
            config.title = label
            config.imagePadding = 10
            config.contentInsets = NSDirectionalEdgeInsets(top: 10, leading: 14, bottom: 10, trailing: 14)
            let isSelected = !currentProps.selected.isEmpty && label == currentProps.selected
            if idx < icons.count && !icons[idx].isEmpty {
                config.image = PerigeeIcons.uiImage(named: icons[idx], filled: isSelected, pointSize: 20)
            }
            btn.configuration = config
            btn.addAction(UIAction { [weak self] _ in
                self?.selectHandler?(label, Int32(idx))
            }, for: .touchUpInside)
            cardView.addSubview(btn)
            rowButtons.append(btn)
        }
    }

    private func applyTheme(_ theme: UIKitTheme) {
        if PerigeeGlass.isLiquidGlassAvailable {
            cardBackdrop.isHidden = false
            PerigeeGlass.applyBackdrop(
                to: cardBackdrop,
                style: .regular,
                interactive: true,
                tintColor: theme.resolve(.surfaceContainer, .fill).withAlphaComponent(0.72),
                cornerRadius: 16
            )
            cardView.backgroundColor = .clear
        } else {
            cardBackdrop.isHidden = true
            cardView.backgroundColor = theme.resolve(.surfaceContainer, .fill)
        }
        let normalInk = theme.resolve(.surface, .ink)
        let selFill = theme.overrides(.accent) ? theme.resolve(.accent, .fill) : theme.resolve(.secondary, .fill)
        let selInk = theme.overrides(.accent) ? theme.resolve(.accent, .ink) : theme.resolve(.secondary, .ink)
        for (idx, btn) in rowButtons.enumerated() {
            let isSelected = idx < items.count && !currentProps.selected.isEmpty && items[idx] == currentProps.selected
            btn.backgroundColor = isSelected ? selFill : .clear
            btn.tintColor = isSelected ? selInk : normalInk
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        scrimButton.frame = bounds
        let rowH: CGFloat = 46
        let vPad: CGFloat = 8
        let cardW = min(max(bounds.width - 48, 180), 280)
        let cardH = min(CGFloat(rowButtons.count) * rowH + vPad * 2, max(bounds.height - 64, rowH))
        cardView.frame = CGRect(
            x: (bounds.width - cardW) * 0.5,
            y: (bounds.height - cardH) * 0.5,
            width: cardW,
            height: cardH
        )
        cardBackdrop.frame = cardView.bounds
        cardView.layer.shadowPath = UIBezierPath(roundedRect: cardView.bounds, cornerRadius: 16).cgPath
        for (idx, btn) in rowButtons.enumerated() {
            btn.frame = CGRect(x: 8, y: vPad + CGFloat(idx) * rowH, width: max(cardW - 16, 0), height: rowH - 2)
        }
    }
}

public final class MenuUIKitBinding: UIKitComponentBinding {
    public let codec = MenuCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["menu", "modal"]

    public init(id: String = "@perigee/uikit-menu", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<MenuProps>) -> UIView { PerigeeMenuView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<MenuProps>) {
        (view as? PerigeeMenuView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<MenuProps>) {
        (view as? PerigeeMenuView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 29. Picker

public final class PerigeePickerView: UIView {
    public let labelView = UILabel()
    public let datePicker = UIDatePicker()
    private var currentProps: PickerProps = PickerCodec.shared.initial
    private var changeHandler: ((String) -> Void)?
    private var suppressing = false

    private static let dateFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd"
        return f
    }()

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "HH:mm"
        return f
    }()

    public override init(frame: CGRect) {
        super.init(frame: frame)
        labelView.font = UIFont.systemFont(ofSize: 14, weight: .medium)
        addSubview(labelView)

        datePicker.preferredDatePickerStyle = .compact
        datePicker.addAction(UIAction { [weak self] _ in
            guard let self, !self.suppressing else { return }
            let formatted: String
            if self.currentProps.mode == .date {
                formatted = Self.dateFormatter.string(from: self.datePicker.date)
            } else {
                formatted = Self.timeFormatter.string(from: self.datePicker.date)
            }
            self.changeHandler?(formatted)
        }, for: .valueChanged)
        addSubview(datePicker)
    }

    required init?(coder: NSCoder) { nil }

    func configure(props: PickerProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        changeHandler = { value in emitter.emit(PickerCodec.onChange(value: value)) }
        labelView.text = props.label
        labelView.isHidden = props.label.isEmpty
        datePicker.isEnabled = !props.disabled
        alpha = props.disabled ? 0.5 : CGFloat(max(0, min(1, shared.opacity)))
        datePicker.datePickerMode = props.mode == .date ? .date : .time

        let formatter = props.mode == .date ? Self.dateFormatter : Self.timeFormatter
        suppressing = true
        if !props.value.isEmpty, let date = formatter.date(from: props.value) {
            datePicker.date = date
        }
        datePicker.minimumDate = props.min.isEmpty ? nil : formatter.date(from: props.min)
        datePicker.maximumDate = props.max.isEmpty ? nil : formatter.date(from: props.max)
        suppressing = false

        applyTheme(theme)
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label.isEmpty ? (props.mode == .date ? "Date" : "Time") : props.label,
            defaultTraits: props.disabled ? [.button, .notEnabled] : [.button]
        )
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
    }

    private func applyTheme(_ theme: UIKitTheme) {
        labelView.textColor = theme.resolve(.surface, .ink)
        datePicker.tintColor = theme.resolve(.accent, .fill)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let pickerSize = datePicker.sizeThatFits(bounds.size)
        if currentProps.label.isEmpty {
            datePicker.frame = CGRect(
                x: 0,
                y: (bounds.height - pickerSize.height) * 0.5,
                width: min(bounds.width, max(pickerSize.width, 120)),
                height: min(bounds.height, max(pickerSize.height, 36))
            )
        } else {
            let pw = min(bounds.width * 0.6, max(pickerSize.width, 110))
            let lw = max(bounds.width - pw - 8, 0)
            labelView.frame = CGRect(x: 0, y: 0, width: lw, height: bounds.height)
            datePicker.frame = CGRect(
                x: bounds.width - pw,
                y: (bounds.height - min(bounds.height, max(pickerSize.height, 36))) * 0.5,
                width: pw,
                height: min(bounds.height, max(pickerSize.height, 36))
            )
        }
    }
}

public final class PickerUIKitBinding: UIKitComponentBinding {
    public let codec = PickerCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "picker"]
    public let metrics: [String: ControlMetrics] = [
        "picker": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 180, minHeight: 48),
    ]

    public init(id: String = "@perigee/uikit-picker", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<PickerProps>) -> UIView { PerigeePickerView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<PickerProps>) {
        (view as? PerigeePickerView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<PickerProps>) {
        (view as? PerigeePickerView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 30. NavRail

public final class PerigeeNavRailView: UIView {
    public let contentContainer = UIView()
    public let railContainer = UIView()
    private let railBackdrop = UIVisualEffectView(effect: nil)
    private let railDivider = UIView()
    public private(set) var itemButtons: [UIButton] = []
    public private(set) var badgeLabels: [UILabel] = []
    private var currentProps: NavRailProps = NavRailCodec.shared.initial
    private var labels: [String] = []
    private var icons: [String] = []
    private var badges: [String] = []
    private var selectHandler: ((String) -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        addSubview(contentContainer)
        railBackdrop.isUserInteractionEnabled = false
        railContainer.addSubview(railBackdrop)
        railContainer.addSubview(railDivider)
        addSubview(railContainer)
    }

    required init?(coder: NSCoder) { nil }

    func configure(props: NavRailProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        labels = parseDelimitedItems(props.labels)
        icons = parseDelimitedPreserveEmpty(props.icons)
        badges = parseDelimitedPreserveEmpty(props.badges)
        selectHandler = { tab in emitter.emit(NavRailCodec.onSelect(tab: tab)) }
        rebuildItems()
        applyTheme(theme)
        updateChildVisibility()
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, defaultLabel: nil, defaultTraits: [])
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
    }

    private func selectedIndex() -> Int {
        if let idx = labels.firstIndex(of: currentProps.selected) { return idx }
        return 0
    }

    private func updateChildVisibility() {
        let idx = selectedIndex()
        for (i, sub) in contentContainer.subviews.enumerated() {
            sub.isHidden = (i != idx)
        }
    }

    private func rebuildItems() {
        for btn in itemButtons { btn.removeFromSuperview() }
        for b in badgeLabels { b.removeFromSuperview() }
        itemButtons.removeAll()
        badgeLabels.removeAll()
        let activeIdx = selectedIndex()
        for (idx, label) in labels.enumerated() {
            let btn = UIButton(type: .system)
            let isSelected = idx == activeIdx
            var config = UIButton.Configuration.plain()
            config.title = label
            config.imagePlacement = currentProps.expanded ? .leading : .top
            config.imagePadding = currentProps.expanded ? 10 : 4
            if idx < icons.count && !icons[idx].isEmpty {
                config.image = PerigeeIcons.uiImage(named: icons[idx], filled: isSelected, pointSize: 24)
            }
            config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { incoming in
                var out = incoming
                out.font = UIFont.systemFont(ofSize: self.currentProps.expanded ? 14 : 11, weight: isSelected ? .semibold : .regular)
                return out
            }
            btn.configuration = config
            btn.contentHorizontalAlignment = currentProps.expanded ? .leading : .center
            btn.layer.cornerRadius = 16
            btn.addAction(UIAction { [weak self] _ in
                self?.selectHandler?(label)
            }, for: .touchUpInside)
            railContainer.addSubview(btn)
            itemButtons.append(btn)

            let badgeText = idx < badges.count ? badges[idx] : ""
            if !badgeText.isEmpty {
                let badgeLabel = UILabel()
                badgeLabel.tag = idx
                badgeLabel.text = (badgeText == "•" || badgeText == ".") ? "" : badgeText
                badgeLabel.font = UIFont.systemFont(ofSize: 10, weight: .bold)
                badgeLabel.textAlignment = .center
                badgeLabel.clipsToBounds = true
                badgeLabel.isUserInteractionEnabled = false
                railContainer.addSubview(badgeLabel)
                badgeLabels.append(badgeLabel)
            }
        }
    }

    private func applyTheme(_ theme: UIKitTheme) {
        if PerigeeGlass.isLiquidGlassAvailable {
            railBackdrop.isHidden = false
            PerigeeGlass.applyBackdrop(
                to: railBackdrop,
                style: .regular,
                interactive: false,
                tintColor: theme.resolve(.surfaceContainer, .fill).withAlphaComponent(0.65),
                cornerRadius: 0
            )
            railContainer.backgroundColor = .clear
        } else {
            railBackdrop.isHidden = true
            railContainer.backgroundColor = theme.resolve(.surfaceContainer, .fill)
        }
        railDivider.backgroundColor = theme.palette.outline.withAlphaComponent(0.25)
        let accentFill = theme.resolve(.accent, .fill)
        let accentInk = theme.resolve(.accent, .ink)
        let surfaceInk = theme.resolve(.surface, .ink)
        let criticalFill = theme.resolve(.critical, .fill)
        let criticalInk = theme.resolve(.critical, .ink)
        let activeIdx = selectedIndex()
        for (idx, btn) in itemButtons.enumerated() {
            let isSelected = idx == activeIdx
            btn.backgroundColor = isSelected ? accentFill : .clear
            btn.tintColor = isSelected ? accentInk : surfaceInk
        }
        for badgeLabel in badgeLabels {
            badgeLabel.backgroundColor = criticalFill
            badgeLabel.textColor = criticalInk
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        updateChildVisibility()
        let railW: CGFloat = labels.isEmpty ? 0 : (currentProps.expanded ? 220 : 80)
        railContainer.frame = CGRect(x: 0, y: 0, width: railW, height: bounds.height)
        railBackdrop.frame = railContainer.bounds
        railDivider.frame = CGRect(x: max(0, railW - 0.5), y: 0, width: railW > 0 ? 0.5 : 0, height: bounds.height)
        contentContainer.frame = bounds
        let rowH: CGFloat = currentProps.expanded ? 48 : 58
        var y: CGFloat = safeAreaInsets.top + 16
        for btn in itemButtons {
            btn.frame = CGRect(x: 8, y: y, width: max(railW - 16, 0), height: rowH)
            y += rowH + 6
        }
        for badgeLabel in badgeLabels {
            let idx = badgeLabel.tag
            guard idx >= 0 && idx < itemButtons.count else { continue }
            let btnFrame = itemButtons[idx].frame
            if (badgeLabel.text ?? "").isEmpty {
                let dot: CGFloat = 8
                badgeLabel.frame = CGRect(x: btnFrame.maxX - dot - 8, y: btnFrame.minY + 6, width: dot, height: dot)
                badgeLabel.layer.cornerRadius = dot * 0.5
            } else {
                let textW = badgeLabel.sizeThatFits(CGSize(width: 60, height: 16)).width
                let bw = max(16, ceil(textW) + 8)
                let bh: CGFloat = 16
                let bx = currentProps.expanded ? (btnFrame.maxX - bw - 10) : (btnFrame.maxX - bw - 4)
                let by = currentProps.expanded ? (btnFrame.midY - bh * 0.5) : (btnFrame.minY + 4)
                badgeLabel.frame = CGRect(x: bx, y: by, width: bw, height: bh)
                badgeLabel.layer.cornerRadius = bh * 0.5
            }
        }
    }
}

public final class NavRailUIKitBinding: UIKitComponentBinding {
    public let codec = NavRailCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["nav_rail", "navigation"]
    public let metrics: [String: ControlMetrics] = [
        "nav_rail.bar": ControlMetrics(inset: Edges(start: 80, top: 0, end: 0, bottom: 0), minWidth: 80, minHeight: 0),
        "nav_rail.bar.expanded": ControlMetrics(inset: Edges(start: 220, top: 0, end: 0, bottom: 0), minWidth: 220, minHeight: 0),
    ]

    public init(id: String = "@perigee/uikit-nav-rail", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<NavRailProps>) -> UIView { PerigeeNavRailView() }
    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeNavRailView)?.contentContainer ?? view
    }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<NavRailProps>) {
        (view as? PerigeeNavRailView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<NavRailProps>) {
        (view as? PerigeeNavRailView)?.updateAppearanceOnly(theme: scope.theme)
    }
}
#endif
