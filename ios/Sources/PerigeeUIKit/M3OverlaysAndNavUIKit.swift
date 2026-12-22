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

public struct DropdownMenuPlacement: Equatable {
    public let frame: CGRect
    public let opensAbove: Bool
    public let scrolls: Bool
    public let pivotXFraction: CGFloat
    public let pivotYFraction: CGFloat
}

internal func parseMenuGroups(_ entries: [String]) -> [[Int]] {
    var groups: [[Int]] = []
    var current: [Int] = []
    for (idx, entry) in entries.enumerated() {
        if entry == "-" {
            if !current.isEmpty { groups.append(current) }
            current = []
        } else {
            current.append(idx)
        }
    }
    if !current.isEmpty { groups.append(current) }
    return groups
}

internal func computeDropdownMenuPlacement(
    anchorFrame: CGRect,
    windowFrame: CGRect,
    contentSize: CGSize,
    margin: CGFloat = 8,
    rtl: Bool = false
) -> DropdownMenuPlacement {
    let maxWindowW = max(windowFrame.width - 2 * margin, 1)
    let menuW = max(min(contentSize.width, maxWindowW), 1)
    let minX = windowFrame.minX + margin
    let maxX = max(windowFrame.maxX - margin - menuW, minX)
    let preferredX = rtl ? (anchorFrame.maxX - menuW) : anchorFrame.minX
    let x = min(max(preferredX, minX), maxX)

    let minY = windowFrame.minY + margin
    let maxBottom = windowFrame.maxY - margin
    let maxWindowH = max(maxBottom - minY, 1)
    let spaceBelow = max(maxBottom - anchorFrame.maxY, 0)
    let spaceAbove = max(anchorFrame.minY - minY, 0)

    let opensAbove: Bool
    let menuH: CGFloat
    let rawY: CGFloat
    if contentSize.height <= spaceBelow {
        opensAbove = false
        menuH = min(contentSize.height, maxWindowH)
        rawY = anchorFrame.maxY
    } else if contentSize.height <= spaceAbove {
        opensAbove = true
        menuH = min(contentSize.height, maxWindowH)
        rawY = anchorFrame.minY - menuH
    } else if spaceBelow >= spaceAbove && spaceBelow > 0 {
        opensAbove = false
        menuH = min(min(spaceBelow, contentSize.height), maxWindowH)
        rawY = anchorFrame.maxY
    } else if spaceAbove > 0 {
        opensAbove = true
        menuH = min(min(spaceAbove, contentSize.height), maxWindowH)
        rawY = anchorFrame.minY - menuH
    } else {
        opensAbove = false
        menuH = min(contentSize.height, maxWindowH)
        rawY = minY
    }
    let maxY = max(maxBottom - menuH, minY)
    let y = min(max(rawY, minY), maxY)
    let scrolls = contentSize.height > menuH + 0.5

    let menuRect = CGRect(x: x, y: y, width: menuW, height: menuH)
    let pivotX: CGFloat
    if menuRect.minX >= anchorFrame.maxX {
        pivotX = 0
    } else if menuRect.maxX <= anchorFrame.minX {
        pivotX = 1
    } else if menuW <= 0 {
        pivotX = rtl ? 1 : 0
    } else {
        let mid = (max(anchorFrame.minX, menuRect.minX) + min(anchorFrame.maxX, menuRect.maxX)) * 0.5
        pivotX = min(max((mid - menuRect.minX) / menuW, 0), 1)
    }

    let pivotY: CGFloat
    if menuRect.minY >= anchorFrame.maxY {
        pivotY = 0
    } else if menuRect.maxY <= anchorFrame.minY {
        pivotY = 1
    } else if menuH <= 0 {
        pivotY = 0
    } else {
        let mid = (max(anchorFrame.minY, menuRect.minY) + min(anchorFrame.maxY, menuRect.maxY)) * 0.5
        pivotY = min(max((mid - menuRect.minY) / menuH, 0), 1)
    }

    return DropdownMenuPlacement(
        frame: menuRect,
        opensAbove: opensAbove,
        scrolls: scrolls,
        pivotXFraction: pivotX,
        pivotYFraction: pivotY
    )
}

private final class PerigeeMenuOverlayView: UIView {
    var onEscape: (() -> Void)?

    override var canBecomeFirstResponder: Bool { true }

    override var keyCommands: [UIKeyCommand]? {
        [UIKeyCommand(input: UIKeyCommand.inputEscape, modifierFlags: [], action: #selector(handleEscape))]
    }

    @objc private func handleEscape() {
        onEscape?()
    }
}

public final class PerigeeMenuView: UIView {
    public let scrimButton = UIButton(type: .custom)
    public let cardView = UIView()
    private let scrollView = UIScrollView()
    private let overlayView = PerigeeMenuOverlayView()
    private var dividerViews: [UIView] = []
    public private(set) var rowButtons: [UIButton] = []
    private var currentProps: MenuProps = MenuCodec.shared.initial
    private var currentTheme: UIKitTheme = UIKitTheme(palette: .defaultLight)
    private var currentShared: SharedProps = SharedProps()
    private var currentFont: UIFont = UIFont.systemFont(ofSize: 14, weight: .medium)
    private var items: [String] = []
    private var icons: [String] = []
    private var groups: [[Int]] = []
    private var destructiveSet: Set<String> = []
    private var dismissHandler: (() -> Void)?
    private var selectHandler: ((String, Int32) -> Void)?
    private var pendingOpenAnimation: Bool = false

    private static let minWidthPt: CGFloat = 112
    private static let maxWidthPt: CGFloat = 280
    private static let itemHeightPt: CGFloat = 48
    private static let verticalPaddingPt: CGFloat = 8
    private static let horizontalPaddingPt: CGFloat = 12
    private static let iconSizePt: CGFloat = 24
    private static let iconGapPt: CGFloat = 12
    private static let dividerMarginPt: CGFloat = 8
    private static let dividerHeightPt: CGFloat = 1
    private static let windowMarginPt: CGFloat = 8
    private static let defaultCornerPt: CGFloat = 4

    public override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = .clear
        isAccessibilityElement = false

        scrimButton.backgroundColor = .clear
        scrimButton.accessibilityLabel = "Dismiss menu"
        scrimButton.addAction(UIAction { [weak self] _ in self?.dismissHandler?() }, for: .touchUpInside)
        overlayView.backgroundColor = .clear
        overlayView.onEscape = { [weak self] in self?.dismissHandler?() }
        overlayView.addSubview(scrimButton)

        cardView.layer.cornerRadius = Self.defaultCornerPt
        cardView.layer.shadowColor = UIColor.black.cgColor
        cardView.layer.shadowOpacity = 0.14
        cardView.layer.shadowRadius = 4
        cardView.layer.shadowOffset = CGSize(width: 0, height: 2)
        cardView.accessibilityViewIsModal = true
        cardView.accessibilityContainerType = .list

        scrollView.clipsToBounds = true
        scrollView.layer.cornerRadius = Self.defaultCornerPt
        scrollView.showsVerticalScrollIndicator = true
        scrollView.showsHorizontalScrollIndicator = false
        scrollView.alwaysBounceVertical = false
        cardView.addSubview(scrollView)
        overlayView.addSubview(cardView)
    }

    required init?(coder: NSCoder) { nil }

    deinit {
        overlayView.removeFromSuperview()
    }

    public override func willMove(toWindow newWindow: UIWindow?) {
        super.willMove(toWindow: newWindow)
        if newWindow == nil {
            detachOverlay()
        }
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil && currentProps.open && !groups.isEmpty {
            syncOverlayPresentation(animateOpen: pendingOpenAnimation)
        }
    }

    func configure(
        props: MenuProps,
        theme: UIKitTheme,
        emitter: UIKitEmitter,
        shared: SharedProps,
        node: UIKitNode,
        surroundings: UIKitSurroundings? = nil
    ) {
        let wasShown = currentProps.open && !groups.isEmpty
        currentProps = props
        currentTheme = theme
        currentShared = shared
        items = parseDelimitedItems(props.items)
        icons = parseDelimitedPreserveEmpty(props.icons)
        groups = parseMenuGroups(items)
        destructiveSet = Set(parseDelimitedItems(props.destructive))
        let fontScale = Double(surroundings?.environment.fontScale ?? 1.0)
            * Double(surroundings?.displayScale ?? 1.0)
        currentFont = surroundings?.textPort?.resolvedControlFont(
            role: .label,
            size: 14,
            weight: 500,
            fontScale: fontScale
        ) ?? UIFont.systemFont(ofSize: max(1, CGFloat(14.0 * max(0.1, fontScale))), weight: .medium)
        dismissHandler = { emitter.emit(MenuCodec.onDismiss()) }
        selectHandler = { value, idx in emitter.emit(MenuCodec.onSelect(value: value, index: idx)) }

        let corner = shared.radius > 0 ? CGFloat(shared.radius) : Self.defaultCornerPt
        cardView.layer.cornerRadius = corner
        scrollView.layer.cornerRadius = corner

        rebuildRows(theme: theme)
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(to: cardView, shared: shared, node: node, defaultLabel: "Menu", defaultTraits: [])
        cardView.accessibilityViewIsModal = true
        cardView.accessibilityContainerType = .list

        let shouldShow = props.open && !groups.isEmpty
        isHidden = !shouldShow
        if shouldShow {
            syncOverlayPresentation(animateOpen: !wasShown)
        } else {
            pendingOpenAnimation = false
            detachOverlay()
        }
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        currentTheme = theme
        applyTheme(theme)
    }

    private func detachOverlay() {
        overlayView.removeFromSuperview()
    }

    private func rebuildRows(theme: UIKitTheme) {
        for btn in rowButtons { btn.removeFromSuperview() }
        rowButtons.removeAll()
        for div in dividerViews { div.removeFromSuperview() }
        dividerViews.removeAll()

        let hasSelection = !currentProps.selected.isEmpty
        for (gIdx, group) in groups.enumerated() {
            if gIdx > 0 {
                let divider = UIView()
                divider.isUserInteractionEnabled = false
                divider.isAccessibilityElement = false
                scrollView.addSubview(divider)
                dividerViews.append(divider)
            }
            for entryIndex in group {
                let label = items[entryIndex]
                let btn = UIButton(type: .custom)
                btn.contentHorizontalAlignment = .leading
                let isSelected = hasSelection && label == currentProps.selected
                var config = UIButton.Configuration.plain()
                var titleAttr = AttributedString(label)
                titleAttr.font = currentFont
                config.attributedTitle = titleAttr
                config.titleLineBreakMode = .byTruncatingTail
                config.imagePadding = Self.iconGapPt
                config.contentInsets = NSDirectionalEdgeInsets(
                    top: 0,
                    leading: Self.horizontalPaddingPt,
                    bottom: 0,
                    trailing: Self.horizontalPaddingPt
                )
                if entryIndex < icons.count && !icons[entryIndex].isEmpty {
                    config.image = PerigeeIcons.uiImage(
                        named: icons[entryIndex],
                        filled: isSelected,
                        pointSize: Self.iconSizePt
                    )?.withRenderingMode(.alwaysTemplate)
                }
                btn.configuration = config
                btn.tag = entryIndex
                btn.accessibilityLabel = label
                btn.accessibilityTraits = isSelected ? [.button, .selected] : [.button]
                btn.addAction(UIAction { [weak self] _ in
                    self?.selectHandler?(label, Int32(entryIndex))
                }, for: .touchUpInside)
                scrollView.addSubview(btn)
                rowButtons.append(btn)
            }
        }
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let containerBg = currentProps.vibrant
            ? theme.resolve(.tertiaryContainer, .fill)
            : theme.resolve(.surfaceContainer, .fill)
        let normalInk = currentProps.vibrant
            ? theme.resolve(.tertiaryContainer, .ink)
            : theme.resolve(.surface, .ink)
        let selFill = currentProps.vibrant
            ? theme.resolve(.tertiary, .fill)
            : theme.resolve(.secondaryContainer, .fill)
        let selInk = currentProps.vibrant
            ? theme.resolve(.tertiary, .ink)
            : theme.resolve(.secondaryContainer, .ink)
        let errorInk = theme.resolve(.critical, .fill)
        let dividerColor = theme.resolve(.outlineVariant, .fill)

        cardView.backgroundColor = containerBg
        for div in dividerViews {
            div.backgroundColor = dividerColor
        }
        let hasSelection = !currentProps.selected.isEmpty
        for btn in rowButtons {
            let entryIndex = btn.tag
            guard entryIndex >= 0 && entryIndex < items.count else { continue }
            let label = items[entryIndex]
            let isSelected = hasSelection && label == currentProps.selected
            let isDestructive = destructiveSet.contains(label)
            let fg = isDestructive ? errorInk : (isSelected ? selInk : normalInk)
            let baseBg = isSelected ? selFill : .clear
            let highlightBg = (isDestructive ? errorInk : normalInk).withAlphaComponent(0.12)
            btn.tintColor = fg
            btn.configuration?.baseForegroundColor = fg
            btn.backgroundColor = baseBg
            btn.configurationUpdateHandler = { button in
                button.backgroundColor = button.isHighlighted ? highlightBg : baseBg
            }
        }
    }

    private func measureContentSize() -> CGSize {
        var maxRowW = Self.minWidthPt
        var totalH = Self.verticalPaddingPt * 2
        let attrs: [NSAttributedString.Key: Any] = [.font: currentFont]
        for (gIdx, group) in groups.enumerated() {
            if gIdx > 0 {
                totalH += Self.dividerMarginPt * 2 + Self.dividerHeightPt
            }
            for entryIndex in group {
                let label = items[entryIndex]
                let hasIcon = entryIndex < icons.count && !icons[entryIndex].isEmpty
                let iconBlock = hasIcon ? (Self.iconSizePt + Self.iconGapPt) : 0
                let textW = ceil((label as NSString).size(withAttributes: attrs).width)
                maxRowW = max(maxRowW, Self.horizontalPaddingPt * 2 + iconBlock + textW)
                totalH += Self.itemHeightPt
            }
        }
        return CGSize(width: min(max(maxRowW, Self.minWidthPt), Self.maxWidthPt), height: totalH)
    }

    private func layoutScrollContents(width: CGFloat) {
        var y = Self.verticalPaddingPt
        var btnCursor = 0
        var divCursor = 0
        for (gIdx, group) in groups.enumerated() {
            if gIdx > 0, divCursor < dividerViews.count {
                y += Self.dividerMarginPt
                dividerViews[divCursor].frame = CGRect(x: 0, y: y, width: width, height: Self.dividerHeightPt)
                divCursor += 1
                y += Self.dividerHeightPt + Self.dividerMarginPt
            }
            for _ in group {
                guard btnCursor < rowButtons.count else { break }
                rowButtons[btnCursor].frame = CGRect(x: 0, y: y, width: width, height: Self.itemHeightPt)
                btnCursor += 1
                y += Self.itemHeightPt
            }
        }
        scrollView.contentSize = CGSize(width: width, height: y + Self.verticalPaddingPt)
    }

    private func syncOverlayPresentation(animateOpen: Bool) {
        guard let hostWindow = window else {
            pendingOpenAnimation = animateOpen
            return
        }
        pendingOpenAnimation = false
        if overlayView.superview !== hostWindow {
            hostWindow.addSubview(overlayView)
        }
        hostWindow.bringSubviewToFront(overlayView)
        overlayView.frame = hostWindow.bounds
        scrimButton.frame = overlayView.bounds

        let anchorView = superview ?? self
        let anchorFrame = anchorView.convert(anchorView.bounds, to: hostWindow)
        let safeInsets = hostWindow.safeAreaInsets
        let windowFrame = hostWindow.bounds.inset(by: safeInsets)
        let effectiveWindowFrame = (windowFrame.width > 1 && windowFrame.height > 1) ? windowFrame : hostWindow.bounds
        let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
        let contentSize = measureContentSize()
        let placement = computeDropdownMenuPlacement(
            anchorFrame: anchorFrame,
            windowFrame: effectiveWindowFrame,
            contentSize: contentSize,
            margin: Self.windowMarginPt,
            rtl: rtl
        )

        cardView.layer.anchorPoint = CGPoint(x: 0.5, y: 0.5)
        cardView.transform = .identity
        cardView.frame = placement.frame
        scrollView.frame = cardView.bounds
        scrollView.isScrollEnabled = placement.scrolls
        layoutScrollContents(width: placement.frame.width)
        let corner = cardView.layer.cornerRadius
        cardView.layer.shadowPath = UIBezierPath(roundedRect: cardView.bounds, cornerRadius: corner).cgPath

        if animateOpen {
            overlayView.becomeFirstResponder()
            if !UIAccessibility.isReduceMotionEnabled {
                let anchorPt = CGPoint(x: placement.pivotXFraction, y: placement.pivotYFraction)
                cardView.layer.anchorPoint = anchorPt
                cardView.layer.position = CGPoint(
                    x: placement.frame.minX + placement.frame.width * anchorPt.x,
                    y: placement.frame.minY + placement.frame.height * anchorPt.y
                )
                cardView.alpha = 0
                cardView.transform = CGAffineTransform(scaleX: 0.8, y: 0.8)
                UIView.animate(withDuration: 0.03, delay: 0, options: [.curveLinear, .allowUserInteraction]) {
                    self.cardView.alpha = 1
                }
                UIView.animate(withDuration: 0.12, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) {
                    self.cardView.transform = .identity
                }
            }
            if let firstFocus = rowButtons.first(where: { $0.accessibilityTraits.contains(.selected) }) ?? rowButtons.first {
                UIAccessibility.post(notification: .screenChanged, argument: firstFocus)
            }
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if currentProps.open && !groups.isEmpty && window != nil {
            syncOverlayPresentation(animateOpen: false)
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
        (view as? PerigeeMenuView)?.configure(
            props: scope.props,
            theme: scope.theme,
            emitter: scope.emitter,
            shared: scope.shared,
            node: scope.node,
            surroundings: scope.surroundings
        )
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
