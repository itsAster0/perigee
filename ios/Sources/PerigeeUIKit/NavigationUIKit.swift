import Foundation
import PerigeeAPI

/// Resolves a stack transition motion spec (`""`, token name, `"none"`, or `"spring:<d>,<s?>"`)
/// against `motion`. Returns `nil` when transitions should snap without animation.
public enum PerigeeStackTransitionSpec {
    public static func resolve(_ raw: String, motion: MotionScheme) -> MotionSpring? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return motion.defaultSpatial }
        switch trimmed {
        case "none": return nil
        case "fast_spatial": return motion.fastSpatial
        case "default_spatial": return motion.defaultSpatial
        case "slow_spatial": return motion.slowSpatial
        case "fast_effects": return motion.fastEffects
        case "default_effects": return motion.defaultEffects
        case "slow_effects": return motion.slowEffects
        default:
            guard trimmed.hasPrefix("spring:") else { return motion.defaultSpatial }
            let body = String(trimmed.dropFirst(7))
            guard let comma = body.firstIndex(of: ",") else { return motion.defaultSpatial }
            let dStr = body[..<comma].trimmingCharacters(in: .whitespacesAndNewlines)
            let sStr = body[body.index(after: comma)...].trimmingCharacters(in: .whitespacesAndNewlines)
            let base = motion.defaultSpatial
            let d = Double(dStr).map { min(4.0, max(0.1, $0)) } ?? base.damping
            let s = Double(sStr).map { min(100_000.0, max(1.0, $0)) } ?? base.stiffness
            return MotionSpring(d, s)
        }
    }
}

#if canImport(UIKit)
import UIKit

// MARK: - 10. Stack (Navigation stack with active selection, swipe-back tokens, UI back controls & lifecycle)

/// Result of handling a back action on a `PerigeeStackView`.
public enum StackBackOutcome: Equatable, Sendable {
    case blocked
    case committed(Int32)
    case ignored
}

/// Deterministic back and interactive swipe-back transition coordinator isolated per `PerigeeStackView`.
/// Emits `onBackBlocked` when dismissal is disallowed, or balanced `begin` -> `commit` / `cancel`
/// transition tokens when allowed.
public final class StackBackController {
    private var nextToken: Int32 = 1
    public private(set) var activeToken: Int32?
    private var activeEmitter: UIKitEmitter?
    private var activeRouteKey: (nodeId: UInt64?, activeId: String?)?

    public init() {}

    public func advancePast(_ token: Int32) {
        if token >= nextToken && token < Int32.max {
            nextToken = token + 1
        }
    }

    @discardableResult
    public func syncRoute(
        activeNodeId: UInt64?,
        activeId: String?,
        canPredictBack: Bool,
        emitter: UIKitEmitter
    ) -> Int32? {
        let changed: Bool
        if let prev = activeRouteKey {
            changed = prev.nodeId != activeNodeId || prev.activeId != activeId
        } else {
            changed = false
        }
        activeRouteKey = (activeNodeId, activeId)
        if !canPredictBack || changed {
            return cancelPredictiveBack(emitter: emitter)
        }
        return nil
    }

    @discardableResult
    public func beginPredictiveBack(
        canDismiss: Bool,
        emitter: UIKitEmitter,
        activeScreenEmitter: UIKitEmitter? = nil,
        activeScreenCanDismiss: Bool = true
    ) -> Int32? {
        if !canDismiss {
            cancelPredictiveBack(emitter: emitter)
            if !activeScreenCanDismiss {
                activeScreenEmitter?.emit(ScreenCodec.onBackBlocked())
            }
            emitter.emit(StackCodec.onBackBlocked())
            return nil
        }
        if activeToken != nil {
            cancelPredictiveBack(emitter: emitter)
        }
        let token = allocateToken()
        activeToken = token
        activeEmitter = emitter
        emitter.emit(StackCodec.onTransition(token: token, phase: .begin))
        return token
    }

    @discardableResult
    public func commitPredictiveBack(
        emitter: UIKitEmitter? = nil,
        matching expectedToken: Int32? = nil
    ) -> Int32? {
        guard let token = activeToken else { return nil }
        if let expectedToken, token != expectedToken { return nil }
        let target = emitter ?? activeEmitter
        activeToken = nil
        activeEmitter = nil
        target?.emit(StackCodec.onTransition(token: token, phase: .commit))
        return token
    }

    @discardableResult
    public func cancelPredictiveBack(
        emitter: UIKitEmitter? = nil,
        matching expectedToken: Int32? = nil
    ) -> Int32? {
        guard let token = activeToken else { return nil }
        if let expectedToken, token != expectedToken { return nil }
        let target = emitter ?? activeEmitter
        activeToken = nil
        activeEmitter = nil
        target?.emit(StackCodec.onTransition(token: token, phase: .cancel))
        return token
    }

    @discardableResult
    public func handleBack(
        canDismiss: Bool,
        emitter: UIKitEmitter,
        activeScreenEmitter: UIKitEmitter? = nil,
        activeScreenCanDismiss: Bool = true
    ) -> StackBackOutcome {
        if !canDismiss {
            cancelPredictiveBack(emitter: emitter)
            if !activeScreenCanDismiss {
                activeScreenEmitter?.emit(ScreenCodec.onBackBlocked())
            }
            emitter.emit(StackCodec.onBackBlocked())
            return .blocked
        }
        let token: Int32
        if let existing = activeToken {
            token = existing
        } else {
            token = allocateToken()
            emitter.emit(StackCodec.onTransition(token: token, phase: .begin))
        }
        activeToken = nil
        activeEmitter = nil
        emitter.emit(StackCodec.onTransition(token: token, phase: .commit))
        return .committed(token)
    }

    public func reset(emitter: UIKitEmitter? = nil) {
        cancelPredictiveBack(emitter: emitter)
        activeToken = nil
        activeEmitter = nil
        activeRouteKey = nil
    }

    private func allocateToken() -> Int32 {
        let token = nextToken
        if nextToken < Int32.max {
            nextToken += 1
        }
        return token
    }
}

public final class PerigeeStackView: UIView, UIGestureRecognizerDelegate, PerigeeChildSyncAware {
    public let contentContainer = UIView()
    public let backController = StackBackController()
    public let swipeBackGestureRecognizer = UIScreenEdgePanGestureRecognizer()

    public private(set) var currentProps = StackProps()
    public private(set) var childNodes: [UIKitNode] = []
    public private(set) var activeChildNode: UIKitNode?
    public var activeChildView: UIView? { activeChildNode?.view }

    private var emitter: UIKitEmitter?
    private var motion: MotionScheme = MotionScheme()
    private var isRTL: Bool = false
    private var gestureToken: Int32?
    private var gestureActiveView: UIView?
    private var gestureUnderlayView: UIView?
    private weak var lastAnimatedActiveView: UIView?
    private var lastAnimatedActiveIndex: Int = -1
    private var transitionEpoch: Int = 0

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addSubview(contentContainer)
        swipeBackGestureRecognizer.addTarget(self, action: #selector(handleEdgePan(_:)))
        swipeBackGestureRecognizer.edges = .left
        swipeBackGestureRecognizer.delegate = self
        addGestureRecognizer(swipeBackGestureRecognizer)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        contentContainer.frame = bounds
    }

    public static func resolveActiveChild(in children: [UIKitNode], activeId: String?) -> UIKitNode? {
        guard !children.isEmpty else { return nil }
        if let activeId, !activeId.isEmpty {
            if let match = children.first(where: { ($0.props as? ScreenProps)?.routeId == activeId }) {
                return match
            }
        }
        return children.last
    }

    public static func effectiveCanDismiss(stackProps: StackProps, activeChild: UIKitNode?) -> Bool {
        let screenCanDismiss = (activeChild?.props as? ScreenProps)?.canDismiss ?? true
        return stackProps.canDismiss && screenCanDismiss
    }

    func configure(props: StackProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.currentProps = props
        self.motion = theme.motion
        self.emitter = emitter
        self.isRTL = node.surroundings?.environment.rtl ?? false
        if props.pendingToken > 0 {
            backController.advancePast(props.pendingToken)
        }
        contentContainer.frame = bounds
        swipeBackGestureRecognizer.edges = isRTL ? .right : .left
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, isContainer: true)
    }

    func didSyncChildren(for node: UIKitNode) {
        contentContainer.frame = bounds
        childNodes = node.children
        let active = Self.resolveActiveChild(in: childNodes, activeId: currentProps.activeId)
        activeChildNode = active

        let canDismiss = Self.effectiveCanDismiss(stackProps: currentProps, activeChild: active)
        let handlesBack = isBackHandled(active: active)
        let canPredictBack = handlesBack && childNodes.count > 1 && canDismiss

        if let emitter {
            if backController.syncRoute(
                activeNodeId: active?.id,
                activeId: currentProps.activeId,
                canPredictBack: canPredictBack,
                emitter: emitter
            ) != nil {
                endSwipeVisuals()
            }
        }

        swipeBackGestureRecognizer.edges = isRTL ? .right : .left
        swipeBackGestureRecognizer.isEnabled = handlesBack && (childNodes.count > 1 || !canDismiss)

        reconcileChildVisibilityAndControls(active: active)
    }

    private func isBackHandled(active: UIKitNode?) -> Bool {
        (emitter?.handles(StackEvents.onBackBlocked) == true)
            || (emitter?.handles(StackEvents.onTransition) == true)
            || (active?.emitter.handles(ScreenEvents.onBackBlocked) == true)
    }

    private func previousChildNode(for active: UIKitNode?) -> UIKitNode? {
        guard childNodes.count > 1, let active else { return nil }
        guard let idx = childNodes.firstIndex(where: { $0 === active }), idx > 0 else { return nil }
        return childNodes[idx - 1]
    }

    private func reconcileChildVisibilityAndControls(active: UIKitNode?) {
        let activeView = active?.view
        for (index, child) in childNodes.enumerated() {
            guard let childView = child.view else { continue }
            let isActive = (child === active)
            let isGestureUnderlay = (gestureToken != nil && childView === gestureUnderlayView)

            if isActive {
                childView.isHidden = child.shared.hidden
                childView.isUserInteractionEnabled = !child.shared.hidden
                childView.accessibilityElementsHidden = child.shared.hidden
            } else if isGestureUnderlay {
                childView.isHidden = child.shared.hidden
                childView.isUserInteractionEnabled = false
                childView.accessibilityElementsHidden = true
            } else {
                childView.isHidden = true
                childView.isUserInteractionEnabled = false
                childView.accessibilityElementsHidden = true
            }

            if let screenView = childView as? PerigeeScreenView {
                let canGoBack = childNodes.count > 1 && index > 0
                let prevTitle = index > 0 ? ((childNodes[index - 1].props as? ScreenProps)?.title ?? "") : ""
                screenView.configureStackNavigation(
                    canGoBack: canGoBack,
                    backTitle: prevTitle
                ) { [weak self] in
                    guard let self else { return false }
                    switch self.performBackAction() {
                    case .committed:
                        return true
                    case .blocked, .ignored:
                        return false
                    }
                }
            }
        }
        if let activeView, activeView.superview === contentContainer {
            contentContainer.bringSubviewToFront(activeView)
        }
        if let activeView, activeView !== lastAnimatedActiveView {
            let previousView = lastAnimatedActiveView
            let hadPrevious = previousView != nil
            let activeIndex = active.flatMap { a in childNodes.firstIndex(where: { $0 === a }) } ?? -1
            let forward = lastAnimatedActiveIndex < 0 || activeIndex >= lastAnimatedActiveIndex
            lastAnimatedActiveView = activeView
            lastAnimatedActiveIndex = activeIndex
            if hadPrevious && gestureToken == nil && window != nil && !UIAccessibility.isReduceMotionEnabled && !motion.reduced && currentProps.transition != .none {
                let rawSpec = forward ? currentProps.pushSpec : currentProps.popSpec
                if let spring = PerigeeStackTransitionSpec.resolve(rawSpec, motion: motion) {
                    let dir: CGFloat = isRTL ? -1 : 1
                    let fullW = max(bounds.width, 320)
                    let backShift = fullW * 0.25
                    let fade = currentProps.transition == .slideFade
                    let existingOutgoing: UIView? = (previousView?.superview === contentContainer && previousView !== activeView) ? previousView : nil
                    var ephemeralSnapshot: UIView? = nil
                    let outgoing: UIView?
                    if let existingOutgoing {
                        outgoing = existingOutgoing
                    } else if !forward, let previousView, previousView.bounds.width > 0, previousView.bounds.height > 0,
                              let snap = previousView.snapshotView(afterScreenUpdates: false)
                    {
                        snap.frame = previousView.frame
                        snap.isUserInteractionEnabled = false
                        contentContainer.addSubview(snap)
                        ephemeralSnapshot = snap
                        outgoing = snap
                    } else {
                        outgoing = nil
                    }
                    if let outgoing {
                        outgoing.isHidden = false
                        if forward {
                            contentContainer.bringSubviewToFront(activeView)
                        } else {
                            contentContainer.bringSubviewToFront(outgoing)
                        }
                    }
                    if forward {
                        if fade { activeView.alpha = 0.35 }
                        activeView.transform = CGAffineTransform(translationX: fullW * dir, y: 0)
                        if fade { outgoing?.alpha = 1 }
                        outgoing?.transform = .identity
                    } else {
                        if fade { activeView.alpha = 0.85 }
                        activeView.transform = CGAffineTransform(translationX: -backShift * dir, y: 0).scaledBy(x: 0.95, y: 0.95)
                        if fade { outgoing?.alpha = 1 }
                        outgoing?.transform = .identity
                    }
                    activeView.layoutIfNeeded()
                    transitionEpoch += 1
                    let epoch = transitionEpoch
                    let omega = max(1.0, spring.stiffness).squareRoot()
                    let damping = max(0.1, min(1.0, spring.damping))
                    let duration = max(0.18, min(0.60, 4.6 / max(1.0, damping * omega)))
                    DispatchQueue.main.async { [weak self] in
                        guard let self, self.transitionEpoch == epoch else {
                            ephemeralSnapshot?.removeFromSuperview()
                            return
                        }
                        UIView.animate(
                            withDuration: duration,
                            delay: 0,
                            usingSpringWithDamping: CGFloat(damping),
                            initialSpringVelocity: 0,
                            options: [.allowUserInteraction, .beginFromCurrentState]
                        ) {
                            if fade { activeView.alpha = 1 }
                            activeView.transform = .identity
                            if let outgoing {
                                if forward {
                                    outgoing.transform = CGAffineTransform(translationX: -backShift * dir, y: 0).scaledBy(x: 0.95, y: 0.95)
                                    if fade { outgoing.alpha = 0.85 }
                                } else {
                                    outgoing.transform = CGAffineTransform(translationX: fullW * dir, y: 0)
                                    if fade { outgoing.alpha = 0.35 }
                                }
                            }
                        } completion: { _ in
                            if let snap = ephemeralSnapshot {
                                snap.removeFromSuperview()
                            } else if let outgoing {
                                if fade { outgoing.alpha = 1 }
                                outgoing.transform = .identity
                                if outgoing !== self.activeChildView {
                                    outgoing.isHidden = true
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Dispatches a discrete UI back action (e.g. tapping the navigation bar back control).
    @discardableResult
    public func performBackAction() -> StackBackOutcome {
        guard let emitter else { return .ignored }
        let active = activeChildNode
        let canDismiss = Self.effectiveCanDismiss(stackProps: currentProps, activeChild: active)
        let handlesBack = isBackHandled(active: active)
        if !handlesBack || (childNodes.count <= 1 && canDismiss) {
            return .ignored
        }
        endSwipeVisuals()
        let activeScreenCanDismiss = (active?.props as? ScreenProps)?.canDismiss ?? true
        return backController.handleBack(
            canDismiss: canDismiss,
            emitter: emitter,
            activeScreenEmitter: active?.emitter,
            activeScreenCanDismiss: activeScreenCanDismiss
        )
    }

    /// Invoked by native back/interactive pop gestures. Emits `onBackBlocked` when dismissal is blocked,
    /// otherwise emits `.begin` transition event and returns the issued transition token.
    @discardableResult
    public func beginBackTransition() -> Int32? {
        guard let emitter else { return nil }
        if currentProps.pendingToken > 0 {
            backController.advancePast(currentProps.pendingToken)
        }
        let active = activeChildNode
        let canDismiss = Self.effectiveCanDismiss(stackProps: currentProps, activeChild: active)
        let activeScreenCanDismiss = (active?.props as? ScreenProps)?.canDismiss ?? true
        return backController.beginPredictiveBack(
            canDismiss: canDismiss,
            emitter: emitter,
            activeScreenEmitter: active?.emitter,
            activeScreenCanDismiss: activeScreenCanDismiss
        )
    }

    public func commitBackTransition(token: Int32) {
        endSwipeVisuals()
        backController.commitPredictiveBack(emitter: emitter, matching: token)
    }

    public func cancelBackTransition(token: Int32) {
        endSwipeVisuals()
        backController.cancelPredictiveBack(emitter: emitter, matching: token)
    }

    /// Processes interactive edge-pan swipe-back updates (both from `UIScreenEdgePanGestureRecognizer` and tests).
    public func handleSwipeBack(
        state: UIGestureRecognizer.State,
        translationX: CGFloat,
        velocityX: CGFloat
    ) {
        let signedTranslation = isRTL ? -translationX : translationX
        let signedVelocity = isRTL ? -velocityX : velocityX

        switch state {
        case .began:
            let active = activeChildNode
            let canDismiss = Self.effectiveCanDismiss(stackProps: currentProps, activeChild: active)
            if !canDismiss {
                endSwipeVisuals()
                _ = beginBackTransition()
                return
            }
            guard childNodes.count > 1, let activeView = active?.view else { return }
            guard let token = beginBackTransition() else { return }
            gestureToken = token
            gestureActiveView = activeView
            gestureUnderlayView = previousChildNode(for: active)?.view
            if let underlay = gestureUnderlayView {
                underlay.isHidden = false
                underlay.isUserInteractionEnabled = false
                let parallax = (isRTL ? 1 : -1) * max(1, bounds.width) * 0.3
                underlay.transform = CGAffineTransform(translationX: parallax, y: 0)
            }
            contentContainer.bringSubviewToFront(activeView)

        case .changed:
            guard gestureToken != nil, let activeView = gestureActiveView else { return }
            let width = max(1, bounds.width)
            let clamped = max(0, min(width, signedTranslation))
            let progress = clamped / width
            activeView.transform = CGAffineTransform(translationX: isRTL ? -clamped : clamped, y: 0)
            if let underlay = gestureUnderlayView {
                let parallax = (isRTL ? 1 : -1) * width * 0.3 * (1 - progress)
                underlay.transform = CGAffineTransform(translationX: parallax, y: 0)
            }

        case .ended:
            guard let token = gestureToken else { return }
            let width = max(1, bounds.width)
            let progress = max(0, min(1, signedTranslation / width))
            let shouldCommit = (progress >= 0.35 && signedVelocity > -250) || signedVelocity >= 500
            endSwipeVisuals()
            if shouldCommit {
                backController.commitPredictiveBack(emitter: emitter, matching: token)
            } else {
                backController.cancelPredictiveBack(emitter: emitter, matching: token)
            }

        case .cancelled, .failed:
            guard let token = gestureToken else {
                endSwipeVisuals()
                return
            }
            endSwipeVisuals()
            backController.cancelPredictiveBack(emitter: emitter, matching: token)

        default:
            break
        }
    }

    private func endSwipeVisuals() {
        gestureActiveView?.transform = .identity
        gestureUnderlayView?.transform = .identity
        if let underlay = gestureUnderlayView, underlay !== activeChildNode?.view {
            underlay.isHidden = true
        }
        gestureToken = nil
        gestureActiveView = nil
        gestureUnderlayView = nil
    }

    func resetBackState(emitter: UIKitEmitter) {
        endSwipeVisuals()
        backController.reset(emitter: emitter)
    }

    func cancelBackOnDisconnect(emitter: UIKitEmitter) {
        endSwipeVisuals()
        backController.cancelPredictiveBack(emitter: emitter)
    }

    @objc private func handleEdgePan(_ recognizer: UIScreenEdgePanGestureRecognizer) {
        let translation = recognizer.translation(in: self)
        let velocity = recognizer.velocity(in: self)
        handleSwipeBack(state: recognizer.state, translationX: translation.x, velocityX: velocity.x)
    }

    public override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard gestureRecognizer === swipeBackGestureRecognizer else { return true }
        let canDismiss = Self.effectiveCanDismiss(stackProps: currentProps, activeChild: activeChildNode)
        return childNodes.count > 1 || !canDismiss
    }
}

public final class StackUIKitBinding: UIKitComponentBinding {
    public let codec = StackCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["navigation", "predictive_back"]

    public init(id: String = "@perigee/uikit-stack", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<StackProps>) -> UIView {
        PerigeeStackView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<StackProps>) {
        guard let stack = view as? PerigeeStackView else { return }
        stack.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<StackProps>) {
        view.setNeedsDisplay()
    }

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeStackView)?.contentContainer ?? view
    }

    public func connect(scope: UIKitNodeScope<StackProps>) {
        guard let stack = scope.node.view as? PerigeeStackView else { return }
        let pending = scope.props.pendingToken
        if pending > 0 {
            stack.backController.advancePast(pending)
            if stack.backController.activeToken == nil {
                scope.emit(StackCodec.onTransition(token: pending, phase: .cancel))
            }
        }
    }

    public func reset(scope: UIKitNodeScope<StackProps>) {
        guard let stack = scope.node.view as? PerigeeStackView else { return }
        stack.resetBackState(emitter: scope.emitter)
    }

    public func disconnect(scope: UIKitNodeScope<StackProps>) {
        guard let stack = scope.node.view as? PerigeeStackView else { return }
        stack.cancelBackOnDisconnect(emitter: scope.emitter)
    }
}

// MARK: - 11. Screen (Navigation bar + UI back controls + Liquid Glass bar chrome on iOS 26+)

public final class PerigeeScreenView: UIView {
    public let barBackdrop = UIVisualEffectView(effect: nil)
    public let navigationBar = UINavigationBar()
    public let contentContainer = UIView()
    public private(set) var showsBackButton: Bool = false
    public private(set) var backButtonItem: UIBarButtonItem?

    private let navItem = UINavigationItem()
    private weak var titleViewTitleLabel: UILabel?
    private weak var titleViewSubtitleLabel: UILabel?
    private var currentProps = ScreenProps()
    private var emitter: UIKitEmitter?
    private var stackBackHandler: (() -> Bool)?
    private var backTitle: String = ""
    private var isRTL: Bool = false
    private let retro: Bool

    public init(retro: Bool = false) {
        self.retro = retro
        super.init(frame: .zero)
        navigationBar.items = [navItem]
        addSubview(contentContainer)
        addSubview(barBackdrop)
        addSubview(navigationBar)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let barHeight: CGFloat = currentProps.title.isEmpty ? 0 : (currentProps.largeTitle ? 96 : 44)
        barBackdrop.frame = CGRect(x: 0, y: 0, width: bounds.width, height: barHeight)
        navigationBar.frame = barBackdrop.frame
        contentContainer.frame = bounds
        bringSubviewToFront(barBackdrop)
        bringSubviewToFront(navigationBar)
    }

    func configure(props: ScreenProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.currentProps = props
        self.emitter = emitter
        self.isRTL = node.surroundings?.environment.rtl ?? false

        navItem.title = props.title
        if !props.subtitle.isEmpty && !props.title.isEmpty {
            let stack = UIStackView()
            stack.axis = .vertical
            stack.alignment = .center
            stack.spacing = 1
            let tLabel = UILabel()
            tLabel.text = props.title
            tLabel.font = UIFont.systemFont(ofSize: 16, weight: .semibold)
            tLabel.textColor = theme.resolve(.surface, .ink)
            let sLabel = UILabel()
            sLabel.text = props.subtitle
            sLabel.font = UIFont.systemFont(ofSize: 12, weight: .regular)
            sLabel.textColor = theme.resolve(.surface, .ink).withAlphaComponent(0.7)
            stack.addArrangedSubview(tLabel)
            stack.addArrangedSubview(sLabel)
            titleViewTitleLabel = tLabel
            titleViewSubtitleLabel = sLabel
            navItem.titleView = stack
        } else {
            titleViewTitleLabel = nil
            titleViewSubtitleLabel = nil
            navItem.titleView = nil
        }
        navigationBar.prefersLargeTitles = props.largeTitle
        navigationBar.isHidden = props.title.isEmpty
        barBackdrop.isHidden = props.title.isEmpty

        let semantic: UISemanticContentAttribute = isRTL ? .forceRightToLeft : .forceLeftToRight
        navigationBar.semanticContentAttribute = semantic
        barBackdrop.semanticContentAttribute = semantic

        applyChromeAppearance(theme: theme)
        updateBackButtonItem()

        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.title.isEmpty ? nil : props.title,
            isContainer: true
        )
        contentContainer.frame = bounds
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        applyChromeAppearance(theme: theme)
        navigationBar.setNeedsDisplay()
        barBackdrop.setNeedsDisplay()
    }

    private func applyChromeAppearance(theme: UIKitTheme) {
        if retro {
            barBackdrop.effect = nil
            barBackdrop.backgroundColor = theme.palette.surface
            navigationBar.tintColor = theme.palette.surfaceInk
        } else {
            PerigeeGlass.applyBackdrop(
                to: barBackdrop,
                style: .regular,
                interactive: false,
                tintColor: theme.palette.surface.withAlphaComponent(0.15),
                cornerRadius: 0
            )
            navigationBar.tintColor = theme.resolve(.accent, .fill)
        }
        let ink = theme.resolve(.surface, .ink)
        navigationBar.titleTextAttributes = [.foregroundColor: ink]
        navigationBar.largeTitleTextAttributes = [.foregroundColor: ink]
        titleViewTitleLabel?.textColor = ink
        titleViewSubtitleLabel?.textColor = ink.withAlphaComponent(0.7)
    }

    internal func configureStackNavigation(
        canGoBack: Bool,
        backTitle: String,
        onBack: @escaping () -> Bool
    ) {
        self.showsBackButton = canGoBack
        self.backTitle = backTitle
        self.stackBackHandler = onBack
        updateBackButtonItem()
    }

    private func updateBackButtonItem() {
        guard showsBackButton && !currentProps.title.isEmpty else {
            backButtonItem = nil
            navItem.leftBarButtonItem = nil
            return
        }
        let item: UIBarButtonItem
        if let existing = backButtonItem {
            item = existing
        } else {
            let chevron = UIImage(systemName: "chevron.backward")
            item = UIBarButtonItem(
                image: chevron,
                style: .plain,
                target: self,
                action: #selector(handleBackButtonTap)
            )
            item.accessibilityIdentifier = "perigee.screen.back"
            backButtonItem = item
        }
        item.accessibilityLabel = backTitle.isEmpty ? "Back" : "Back to \(backTitle)"
        navItem.leftBarButtonItem = item
    }

    /// Triggers the navigation bar back control programmatically or from a button tap.
    @discardableResult
    public func triggerBack() -> Bool {
        requestBack()
    }

    @objc private func handleBackButtonTap() {
        _ = requestBack()
    }

    @discardableResult
    public func requestBack() -> Bool {
        if let stackBackHandler {
            return stackBackHandler()
        }
        if !currentProps.canDismiss {
            emitter?.emit(ScreenCodec.onBackBlocked())
            return false
        }
        return true
    }
}

public final class ScreenUIKitBinding: UIKitComponentBinding {
    public let codec = ScreenCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["navigation", "top_bar"]
    public let metrics: [String: ControlMetrics] = [
        "screen.bar": ControlMetrics(inset: Edges(start: 0, top: 44, end: 0, bottom: 0), minWidth: 0, minHeight: 44),
        "screen.bar.large_title": ControlMetrics(inset: Edges(start: 0, top: 96, end: 0, bottom: 0), minWidth: 0, minHeight: 96),
    ]
    private let retro: Bool

    public init(id: String = "@perigee/uikit-screen", design: String = BuiltinsUIKitPlugin.design, retro: Bool = false) {
        self.id = id
        self.design = design
        self.retro = retro
    }

    public func makeView(scope: UIKitNodeScope<ScreenProps>) -> UIView {
        PerigeeScreenView(retro: retro)
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<ScreenProps>) {
        guard let screen = view as? PerigeeScreenView else { return }
        screen.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ScreenProps>) {
        guard let screen = view as? PerigeeScreenView else { return }
        screen.updateAppearance(theme: scope.theme)
    }

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeScreenView)?.contentContainer ?? view
    }
}

// MARK: - 12. Tabs (UITabBar + tab selection + child reconciliation)

public final class PerigeeTabsView: UIView, UITabBarDelegate, PerigeeChildSyncAware, PagerFollower, ScrollObserver, UIGestureRecognizerDelegate {
    public let contentContainer = UIView()
    public let tabBar = UITabBar()

    public private(set) var currentProps = TabsProps()
    public private(set) var tabKeys: [String] = []
    public private(set) var activeChildNode: UIKitNode?
    public var activeChildView: UIView? { activeChildNode?.view }

    private var emitter: UIKitEmitter?
    private var isRTL: Bool = false
    private lazy var longPressRecognizer: UILongPressGestureRecognizer = {
        let rec = UILongPressGestureRecognizer(target: self, action: #selector(handleTabBarLongPress(_:)))
        rec.cancelsTouchesInView = true
        return rec
    }()

    private var isExitAlwaysBarScroll: Bool {
        currentProps.barScroll == .exitAlways && isBarShown
    }

    private var motion = MotionScheme()

    /// The selection while it follows a pager. The native bar only knows whole tabs.
    private let followPill = UIView()
    private weak var scrubbedPager: PerigeePagerView?
    private var scrubSlot = 0
    private let tick = UISelectionFeedbackGenerator()
    private lazy var scrubRecognizer = UIPanGestureRecognizer(target: self, action: #selector(scrubBar(_:)))
    private var followed: Double?
    private(set) var pagerScope: ObjectIdentifier?
    var followedPager: String { currentProps.follow }

    private lazy var covered = SpringAnimation(0, threshold: 0.002) { [weak self] _ in self?.placeBar() }

    public static var defaultBarContentHeight: CGFloat {
        PerigeeGlass.isLiquidGlassAvailable ? 62 : 49
    }

    public override init(frame: CGRect) {
        super.init(frame: frame)
        tabBar.delegate = self
        scrubRecognizer.delegate = self
        tabBar.addGestureRecognizer(scrubRecognizer)
        tabBar.addGestureRecognizer(longPressRecognizer)
        longPressRecognizer.isEnabled = false
        addSubview(contentContainer)
        addSubview(tabBar)
        followPill.isHidden = true
        followPill.isUserInteractionEnabled = false
        tabBar.addSubview(followPill)
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil {
            cancelScrub()
            covered.finish()
        }
        PagerLinks.shared.sync(self)
    }

    func pagerMoved(to position: Double?) {
        followed = position
        syncFollowedSelection()
    }

    private func syncFollowedSelection() {
        guard let items = tabBar.items, !items.isEmpty else { return }
        guard let followed, tabBar.bounds.width > 0 else {
            followPill.isHidden = true
            return
        }
        let at = min(Double(items.count - 1), max(0, followed))
        let slots = tabSlots(count: items.count)
        let from = slots[Int(at)]
        let to = slots[min(items.count - 1, Int(at) + 1)]
        let share = CGFloat(at - at.rounded(.down))
        func between(_ path: KeyPath<CGRect, CGFloat>) -> CGFloat {
            from[keyPath: path] + (to[keyPath: path] - from[keyPath: path]) * share
        }
        let slot = CGRect(x: between(\.minX), y: between(\.minY), width: between(\.width), height: between(\.height))
        followPill.isHidden = false
        followPill.transform = .identity
        if PerigeeGlass.isLiquidGlassAvailable {
            // The glass bar has a lens of its own at rest. The pill shows the way between two tabs.
            followPill.frame = slot
            followPill.alpha = CGFloat(min(1, 4 * abs(at - at.rounded())))
        } else {
            let size = CGSize(width: min(64, slot.width * 0.7), height: min(32, slot.height * 0.6))
            followPill.frame = CGRect(
                x: slot.midX - size.width / 2,
                y: max(2, slot.minY + slot.height * 0.36 - size.height / 2),
                width: size.width,
                height: size.height
            )
        }
        if scrubbedPager != nil {
            followPill.alpha = 1
            followPill.transform = CGAffineTransform(translationX: 0, y: -2).scaledBy(x: 1.12, y: 1.05)
        }
        followPill.layer.cornerRadius = followPill.bounds.height / 2
        let nearest = items[Int(at.rounded())]
        if tabBar.selectedItem !== nearest { tabBar.selectedItem = nearest }
    }

    /// Where the native bar put its buttons, first tab first, or even shares of its width.
    private func tabSlots(count: Int) -> [CGRect] {
        var queue: [UIView] = [tabBar]
        while count > 1, !queue.isEmpty {
            let view = queue.removeFirst()
            let kinds = Dictionary(grouping: view.subviews.filter { $0 !== followPill && !$0.bounds.isEmpty }) {
                ObjectIdentifier(type(of: $0))
            }
            for buttons in kinds.values where buttons.count == count {
                let slots = buttons.map { $0.convert($0.bounds, to: tabBar) }.sorted { $0.minX < $1.minX }
                let apart = zip(slots, slots.dropFirst()).allSatisfy { $1.midX - $0.midX > $0.width / 2 }
                if apart { return isRTL ? slots.reversed() : slots }
            }
            queue += view.subviews
        }
        let cell = tabBar.bounds.width / CGFloat(count)
        let height = tabBar.bounds.height - safeAreaInsets.bottom
        return (0..<count).map { index in
            CGRect(x: cell * CGFloat(isRTL ? count - 1 - index : index), y: 0, width: cell, height: height)
        }
    }

    func contentScrolled(by delta: Double, offset: Double) {
        let height = Double(tabBar.bounds.height)
        guard isExitAlwaysBarScroll, height > 0 else { return }
        covered.snap(to: barCoverage(covered.value, delta: delta / height, offset: offset))
    }

    func contentSettled(offset: Double) {
        let height = Double(tabBar.bounds.height)
        guard isExitAlwaysBarScroll, height > 0 else { return }
        covered.animate(to: barRest(covered.value, offset: offset), motion.fastSpatial, in: motion)
    }

    private func showBarAgain() {
        covered.animate(to: 0, motion.fastSpatial, in: motion)
    }

    private func placeBar() {
        let gone = CGFloat(min(1, max(0, covered.value)))
        tabBar.transform = gone == 0 ? .identity : CGAffineTransform(translationX: 0, y: tabBar.bounds.height * gone)
        tabBar.isUserInteractionEnabled = isBarShown && gone < 1
        tabBar.accessibilityElementsHidden = !tabBar.isUserInteractionEnabled
    }

    public override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard gestureRecognizer === scrubRecognizer else { return true }
        let velocity = scrubRecognizer.velocity(in: tabBar)
        return abs(velocity.x) > abs(velocity.y) && tabKeys.count > 1 && PagerLinks.shared.pager(for: self) != nil
    }

    private func cancelScrub() {
        guard let pager = scrubbedPager else { return }
        scrubbedPager = nil
        pager.finishScrub(at: nil, animated: false)
        syncFollowedSelection()
    }

    @objc private func scrubBar(_ gesture: UIPanGestureRecognizer) {
        if gesture.state == .began {
            scrubbedPager = PagerLinks.shared.pager(for: self)
            scrubSlot = Int((followed ?? 0).rounded())
            tick.prepare()
        }
        guard let pager = scrubbedPager else { return }
        guard gesture.state != .cancelled, gesture.state != .failed, tabKeys.count > 1,
              PagerLinks.shared.pager(for: self) === pager else {
            cancelScrub()
            return
        }
        let slots = tabSlots(count: tabKeys.count)
        let stride = (slots[slots.count - 1].midX - slots[0].midX) / CGFloat(slots.count - 1)
        guard abs(stride) > 0 else { return cancelScrub() }
        let x = gesture.location(in: tabBar).x
        let position = min(Double(slots.count - 1), max(0, Double((x - slots[0].midX) / stride)))
        if gesture.state == .ended {
            let velocity = Double(gesture.velocity(in: tabBar).x / stride)
            let target = scrubTarget(position: position, velocity: velocity, count: slots.count)
            scrubbedPager = nil
            pager.finishScrub(at: target, animated: motion.animates)
            selectTab(at: target)
        } else {
            let nearest = Int(position.rounded())
            if nearest != scrubSlot {
                tick.selectionChanged()
                scrubSlot = nearest
            }
            pager.scrub(to: position)
        }
    }

    @objc private func handleTabBarLongPress(_ recognizer: UILongPressGestureRecognizer) {
        guard recognizer.state == .began, !tabKeys.isEmpty, tabBar.bounds.width > 0 else { return }
        let loc = recognizer.location(in: tabBar)
        let cellW = tabBar.bounds.width / CGFloat(tabKeys.count)
        let raw = max(0, min(tabKeys.count - 1, Int(loc.x / max(1, cellW))))
        let idx = isRTL ? (tabKeys.count - 1 - raw) : raw
        emitter?.emit(TabsCodec.onLongPress(tab: tabKeys[idx]))
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func safeAreaInsetsDidChange() {
        super.safeAreaInsetsDidChange()
        setNeedsLayout()
    }

    private var isBarShown: Bool {
        !tabKeys.isEmpty && currentProps.barVisible
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let barHeight: CGFloat
        if !isBarShown {
            barHeight = 0
        } else {
            let bottomSafe = safeAreaInsets.bottom
            let minHeight = Self.defaultBarContentHeight + bottomSafe
            let fitted = tabBar.sizeThatFits(CGSize(width: bounds.width, height: bounds.height)).height
            barHeight = min(bounds.height, max(minHeight, fitted))
        }
        // Not the frame: the bar may be hidden with a transform.
        tabBar.bounds = CGRect(x: 0, y: 0, width: bounds.width, height: barHeight)
        tabBar.center = CGPoint(x: bounds.width / 2, y: max(0, bounds.height - barHeight) + barHeight / 2)
        placeBar()
        if followed != nil { syncFollowedSelection() }
        contentContainer.frame = bounds
        if isBarShown {
            bringSubviewToFront(tabBar)
        }
    }

    /// Parses tab labels using `|` when present (preserving commas inside labels), otherwise `,`.
    public static func parseLabels(_ labels: String) -> [String] {
        let trimmed = labels.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        let delimiter: Character = trimmed.contains("|") ? "|" : ","
        return trimmed
            .split(separator: delimiter)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    func configure(props: TabsProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        let selectionChanged = props.selected != currentProps.selected
        if !props.barVisible || props.follow != currentProps.follow || props.labels != currentProps.labels {
            cancelScrub()
        }
        self.currentProps = props
        self.motion = theme.motion
        self.pagerScope = node.surfaceID
        self.emitter = emitter
        self.isRTL = node.surroundings?.environment.rtl ?? false

        let parsed = Self.parseLabels(props.labels)
        let parsedIcons = props.icons.isEmpty ? [] : props.icons
            .split(separator: props.icons.contains("|") ? "|" : ",", omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        let parsedIconPaths = props.iconPaths.isEmpty ? [] : props.iconPaths
            .split(separator: "|", omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        let parsedBadges = props.badges.isEmpty ? [] : props.badges
            .split(separator: props.badges.contains("|") ? "|" : ",", omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }

        if parsed != tabKeys {
            tabKeys = parsed
            tabBar.items = parsed.enumerated().map { idx, title in
                UITabBarItem(title: title, image: nil, tag: idx)
            }
        }

        let items = tabBar.items ?? []
        for (idx, item) in items.enumerated() {
            let iconPath = idx < parsedIconPaths.count ? parsedIconPaths[idx] : ""
            let iconName = idx < parsedIcons.count ? parsedIcons[idx] : ""
            if !iconPath.isEmpty, let svgImg = PerigeeIcons.uiImage(svgPathData: iconPath, filled: false, pointSize: 24) {
                item.image = svgImg
                if PerigeeIcons.hasInlineFilledVariant(iconPath),
                   let filledImg = PerigeeIcons.uiImage(svgPathData: iconPath, filled: true, pointSize: 18)
                {
                    item.selectedImage = filledImg
                } else {
                    item.selectedImage = svgImg
                }
            } else if !iconName.isEmpty {
                item.image = PerigeeIcons.uiImage(named: iconName, filled: false, pointSize: 24)
                item.selectedImage = PerigeeIcons.uiImage(named: iconName, filled: true, pointSize: 24)
            } else {
                item.image = nil
                item.selectedImage = nil
            }
            let badge = idx < parsedBadges.count ? parsedBadges[idx] : ""
            item.badgeValue = badge.isEmpty ? nil : badge
        }
        followed = PagerLinks.shared.position(for: self)
        if followed != nil {
            // The pager says which tab is selected, until it is gone.
        } else if let selectedIndex = tabKeys.firstIndex(of: props.selected), selectedIndex < items.count {
            tabBar.selectedItem = items[selectedIndex]
        } else if props.selected.isEmpty {
            tabBar.selectedItem = items.first
        } else {
            tabBar.selectedItem = nil
        }

        tabBar.semanticContentAttribute = isRTL ? .forceRightToLeft : .forceLeftToRight
        let showBar = !items.isEmpty && props.barVisible
        longPressRecognizer.isEnabled = showBar && emitter.handles(TabsEvents.onLongPress)
        tabBar.isHidden = !showBar
        if !showBar { covered.snap(to: 0) }
        placeBar()
        applyTabAppearance(theme: theme)
        PagerLinks.shared.sync(self)
        syncFollowedSelection()
        // Another tab may be scrolled to its top, where a hidden bar could not come back.
        if selectionChanged || props.barScroll == .fixed { showBarAgain() }
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, isContainer: true)
        contentContainer.frame = bounds
        setNeedsLayout()
    }

    func updateAppearance(theme: UIKitTheme) {
        motion = theme.motion
        if !motion.animates { covered.finish() }
        applyTabAppearance(theme: theme)
        tabBar.setNeedsDisplay()
    }

    private func applyTabAppearance(theme: UIKitTheme) {
        tabBar.tintColor = theme.resolve(.accent, .fill)
        followPill.backgroundColor = theme.resolve(.accent, .fill).withAlphaComponent(0.16)
        tabBar.unselectedItemTintColor = theme.resolve(.surface, .ink).withAlphaComponent(0.65)
        tabBar.barTintColor = theme.resolve(.surface, .fill)
    }

    func didSyncChildren(for node: UIKitNode) {
        contentContainer.frame = bounds
        let children = node.children
        guard !children.isEmpty else {
            activeChildNode = nil
            return
        }
        if children.count == 1 {
            let only = children[0]
            activeChildNode = only
            if let view = only.view {
                view.isHidden = only.shared.hidden
                view.isUserInteractionEnabled = !only.shared.hidden
                view.accessibilityElementsHidden = only.shared.hidden
            }
            return
        }

        let matchedByKey = children.first { child in
            if let screenProps = child.props as? ScreenProps, let routeId = screenProps.routeId {
                return routeId == currentProps.selected
            }
            if let stackProps = child.props as? StackProps, let activeId = stackProps.activeId {
                return activeId == currentProps.selected
            }
            return false
        }
        let active: UIKitNode
        if let matchedByKey {
            active = matchedByKey
        } else if let idx = tabKeys.firstIndex(of: currentProps.selected), idx < children.count {
            active = children[idx]
        } else {
            active = children[0]
        }

        activeChildNode = active
        for child in children {
            guard let view = child.view else { continue }
            if child === active {
                view.isHidden = child.shared.hidden
                view.isUserInteractionEnabled = !child.shared.hidden
                view.accessibilityElementsHidden = child.shared.hidden
            } else {
                view.isHidden = true
                view.isUserInteractionEnabled = false
                view.accessibilityElementsHidden = true
            }
        }
        if let activeView = active.view, activeView.superview === contentContainer {
            contentContainer.bringSubviewToFront(activeView)
        }
        bringSubviewToFront(tabBar)
    }

    public func selectTab(at index: Int) {
        guard index >= 0 && index < tabKeys.count else { return }
        if followed != nil {
            // The pager moves the selection once it turns the page.
            syncFollowedSelection()
        } else if let items = tabBar.items, index < items.count {
            tabBar.selectedItem = items[index]
        }
        emitter?.emit(TabsCodec.onSelect(tab: tabKeys[index]))
    }

    public func selectTab(key: String) {
        guard let index = tabKeys.firstIndex(of: key) else { return }
        selectTab(at: index)
    }

    public func tabBar(_ tabBar: UITabBar, didSelect item: UITabBarItem) {
        selectTab(at: item.tag)
    }
}

public final class TabsUIKitBinding: UIKitComponentBinding {
    public let codec = TabsCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["navigation", "tabs"]
    public static var defaultBarHeight: Float {
        Float(PerigeeTabsView.defaultBarContentHeight)
    }

    public let metrics: [String: ControlMetrics] = [
        "tabs.bar": ControlMetrics(
            inset: Edges(start: 0, top: 0, end: 0, bottom: TabsUIKitBinding.defaultBarHeight),
            minWidth: 0,
            minHeight: TabsUIKitBinding.defaultBarHeight
        ),
    ]

    public init(id: String = "@perigee/uikit-tabs", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<TabsProps>) -> UIView {
        PerigeeTabsView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<TabsProps>) {
        guard let tabs = view as? PerigeeTabsView else { return }
        tabs.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<TabsProps>) {
        guard let tabs = view as? PerigeeTabsView else { return }
        tabs.updateAppearance(theme: scope.theme)
    }

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeTabsView)?.contentContainer ?? view
    }
}

// MARK: - 13. Sheet (Real modal UIViewController + UISheetPresentationController detents, blocking & lifecycle)

internal final class PerigeeSheetViewController: UIViewController {
    private weak var hostedContent: UIView?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.accessibilityViewIsModal = true
    }

    func attachContent(_ content: UIView) {
        loadViewIfNeeded()
        view.accessibilityViewIsModal = true
        hostedContent = content
        if content.superview !== view {
            content.removeFromSuperview()
            content.translatesAutoresizingMaskIntoConstraints = true
            view.addSubview(content)
        }
        content.isHidden = false
        content.frame = view.bounds
    }

    func applyAppearance(theme: UIKitTheme) {
        loadViewIfNeeded()
        view.backgroundColor = theme.resolve(.surface, .fill)
        overrideUserInterfaceStyle = theme.isEffectiveDark ? .dark : .light
        view.setNeedsDisplay()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if let hostedContent, hostedContent.superview === view {
            hostedContent.frame = view.bounds
        }
    }
}

public final class PerigeeSheetView: UIView, UISheetPresentationControllerDelegate, PerigeeChildSyncAware {
    public static let fitDetentIdentifier = UISheetPresentationController.Detent.Identifier("perigee.fit")

    public let contentContainer = UIView()
    public private(set) var currentProps = SheetProps()
    public private(set) var presentedController: UIViewController?

    public var isPresented: Bool {
        guard let vc = presentedController else { return false }
        return vc.presentingViewController != nil || presentingController?.presentedViewController === vc
    }

    private var emitter: UIKitEmitter?
    private var currentTheme: UIKitTheme = UIKitTheme(palette: .defaultLight)
    private var isRTL: Bool = false
    private var reducedMotion: Bool = false
    private var isSharedHidden: Bool = false
    private weak var presentingController: UIViewController?
    private weak var isolatedPresenterView: UIView?
    private var previousPresenterAccessibilityHidden: Bool = false
    private var controllersPendingDismiss: [UIViewController] = []
    private var dismissedByUserWhileOpen: Bool = false
    private var isTornDown: Bool = false
    private var lastOpenProp: Bool = false

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addSubview(contentContainer)
        isHidden = true
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if contentContainer.superview === self {
            contentContainer.frame = bounds
        }
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil {
            syncPresentation()
        } else if presentedController != nil {
            dismissProgrammatically(reSyncAfter: false)
        }
    }

    func configure(props: SheetProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        let wasOpen = lastOpenProp
        lastOpenProp = props.open
        if !props.open || (props.open && !wasOpen) {
            dismissedByUserWhileOpen = false
        }

        self.currentProps = props
        self.currentTheme = theme
        self.emitter = emitter
        self.isRTL = node.surroundings?.environment.rtl ?? false
        self.reducedMotion = node.surroundings?.environment.reducedMotion ?? false
        self.isSharedHidden = shared.hidden
        self.isTornDown = false

        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node, isContainer: true)
        syncPresentation()
    }

    func updateAppearance(theme: UIKitTheme) {
        currentTheme = theme
        if let sheetVC = presentedController as? PerigeeSheetViewController {
            sheetVC.applyAppearance(theme: theme)
        }
    }

    func didSyncChildren(for node: UIKitNode) {
        if currentProps.detent == .fit, let sheet = presentedController?.sheetPresentationController {
            sheet.invalidateDetents()
        }
        syncPresentation()
    }

    /// Computes the fitted sheet height from visible rendered children (honoring scroll intrinsic
    /// content height and falling back to the node's own bounds height).
    public func measuredFitHeight(maximumDetentValue: CGFloat) -> CGFloat {
        var maxChildY: CGFloat = 0
        for sub in contentContainer.subviews where !sub.isHidden {
            let childExtent: CGFloat
            if let scroll = sub as? UIScrollView, scroll.contentSize.height > 0 {
                childExtent = sub.frame.minY + scroll.contentSize.height
            } else {
                childExtent = sub.frame.maxY
            }
            maxChildY = max(maxChildY, childExtent)
        }
        let desired = maxChildY > 0 ? maxChildY : bounds.height
        return min(maximumDetentValue, max(160, desired))
    }

    /// Returns the UIKit sheet detents matching `SheetDetent`.
    public func resolvedDetents() -> [UISheetPresentationController.Detent] {
        switch currentProps.detent {
        case .medium:
            return currentProps.expandable ? [.medium(), .large()] : [.medium()]
        case .large:
            return [.large()]
        case .fit:
            return [.custom(identifier: Self.fitDetentIdentifier) { [weak self] context in
                guard let self else { return min(context.maximumDetentValue, 160) }
                return self.measuredFitHeight(maximumDetentValue: context.maximumDetentValue)
            }]
        }
    }

    public func resolvedSelectedDetentIdentifier() -> UISheetPresentationController.Detent.Identifier {
        switch currentProps.detent {
        case .medium: return .medium
        case .large: return .large
        case .fit: return Self.fitDetentIdentifier
        }
    }

    /// Applies sheet detents and dismissal policy to a presenting `UISheetPresentationController`.
    public func configureSheetController(_ sheet: UISheetPresentationController) {
        sheet.detents = resolvedDetents()
        sheet.selectedDetentIdentifier = resolvedSelectedDetentIdentifier()
        sheet.prefersGrabberVisible = currentProps.showDragHandle
        sheet.prefersScrollingExpandsWhenScrolledToEdge = true
        sheet.delegate = self
    }

    private func syncPresentation() {
        guard !isTornDown else { return }
        let shouldBeOpen = currentProps.open && !dismissedByUserWhileOpen

        if shouldBeOpen {
            if let sheetVC = presentedController as? PerigeeSheetViewController {
                updatePresentedSheet(sheetVC)
                isHidden = true
                isUserInteractionEnabled = false
                return
            }

            if let presenter = findPresentingViewController() {
                if let existing = presenter.presentedViewController {
                    if existing.isBeingDismissed || controllersPendingDismiss.contains(where: { $0 === existing }) {
                        existing.transitionCoordinator?.animate(alongsideTransition: nil) { [weak self] _ in
                            self?.syncPresentation()
                        }
                    }
                    return
                }
                let sheetVC = PerigeeSheetViewController()
                sheetVC.modalPresentationStyle = .pageSheet
                sheetVC.isModalInPresentation = !currentProps.canDismiss
                sheetVC.applyAppearance(theme: currentTheme)
                sheetVC.view.semanticContentAttribute = isRTL ? .forceRightToLeft : .forceLeftToRight
                sheetVC.attachContent(contentContainer)
                if let sheet = sheetVC.sheetPresentationController {
                    configureSheetController(sheet)
                }

                presentedController = sheetVC
                presentingController = presenter
                isolatePresenterAccessibility(for: presenter)
                isHidden = true
                isUserInteractionEnabled = false
                let animated = UIView.areAnimationsEnabled && !reducedMotion
                presenter.present(sheetVC, animated: animated) { [weak self, weak sheetVC, weak presenter] in
                    guard let self else { return }
                    if let sheetVC, let idx = self.controllersPendingDismiss.firstIndex(where: { $0 === sheetVC }) {
                        self.controllersPendingDismiss.remove(at: idx)
                        let host = sheetVC.presentingViewController ?? presenter
                        host?.dismiss(animated: false) { [weak self] in
                            self?.syncPresentation()
                        }
                        return
                    }
                    if self.isTornDown || !self.currentProps.open || self.dismissedByUserWhileOpen {
                        self.dismissProgrammatically(reSyncAfter: false)
                    } else if let current = self.presentedController as? PerigeeSheetViewController {
                        self.updatePresentedSheet(current)
                    }
                }
            } else {
                // Headless / unattached host: keep content container inline until moved to a window.
                reattachContentContainer()
                isHidden = isSharedHidden
                isUserInteractionEnabled = !isSharedHidden
                contentContainer.frame = bounds
            }
        } else {
            isHidden = true
            isUserInteractionEnabled = false
            if presentedController != nil {
                dismissProgrammatically(reSyncAfter: true)
            }
        }
    }

    private func updatePresentedSheet(_ sheetVC: PerigeeSheetViewController) {
        sheetVC.isModalInPresentation = !currentProps.canDismiss
        sheetVC.applyAppearance(theme: currentTheme)
        sheetVC.view.semanticContentAttribute = isRTL ? .forceRightToLeft : .forceLeftToRight
        sheetVC.attachContent(contentContainer)
        guard let sheet = sheetVC.sheetPresentationController else { return }
        let detents = resolvedDetents()
        let selected = resolvedSelectedDetentIdentifier()
        sheet.delegate = self
        if UIView.areAnimationsEnabled && !reducedMotion {
            sheet.animateChanges {
                sheet.detents = detents
                sheet.selectedDetentIdentifier = selected
            }
        } else {
            sheet.detents = detents
            sheet.selectedDetentIdentifier = selected
        }
    }

    private func reattachContentContainer() {
        if contentContainer.superview !== self {
            contentContainer.removeFromSuperview()
            contentContainer.translatesAutoresizingMaskIntoConstraints = true
            addSubview(contentContainer)
        }
        contentContainer.frame = bounds
    }

    private func isolatePresenterAccessibility(for presenter: UIViewController) {
        restorePresenterAccessibility()
        let hostView = (presenter.navigationController ?? presenter).view
        guard let hostView else { return }
        isolatedPresenterView = hostView
        previousPresenterAccessibilityHidden = hostView.accessibilityElementsHidden
        hostView.accessibilityElementsHidden = true
    }

    private func restorePresenterAccessibility() {
        guard let hostView = isolatedPresenterView else { return }
        hostView.accessibilityElementsHidden = previousPresenterAccessibilityHidden
        isolatedPresenterView = nil
        previousPresenterAccessibilityHidden = false
    }

    private func dismissProgrammatically(reSyncAfter: Bool) {
        guard let sheetVC = presentedController else {
            restorePresenterAccessibility()
            return
        }
        let presenter = sheetVC.presentingViewController ?? presentingController
        presentedController = nil
        presentingController = nil
        restorePresenterAccessibility()
        sheetVC.presentationController?.delegate = nil
        reattachContentContainer()

        if sheetVC.isBeingPresented {
            if !controllersPendingDismiss.contains(where: { $0 === sheetVC }) {
                controllersPendingDismiss.append(sheetVC)
            }
            sheetVC.transitionCoordinator?.animate(alongsideTransition: nil) { [weak self, weak sheetVC, weak presenter] _ in
                guard let self, let sheetVC else { return }
                if let idx = self.controllersPendingDismiss.firstIndex(where: { $0 === sheetVC }) {
                    self.controllersPendingDismiss.remove(at: idx)
                    let host = sheetVC.presentingViewController ?? presenter
                    host?.dismiss(animated: false) { [weak self] in
                        if reSyncAfter, let self, !self.isTornDown {
                            self.syncPresentation()
                        }
                    }
                }
            }
            return
        }

        guard let presenter,
              presenter.presentedViewController === sheetVC || sheetVC.presentingViewController != nil
        else {
            return
        }
        let animated = UIView.areAnimationsEnabled && !reducedMotion && !isTornDown
        presenter.dismiss(animated: animated) { [weak self] in
            guard let self else { return }
            if reSyncAfter && !self.isTornDown {
                self.syncPresentation()
            }
        }
    }

    func teardownModal() {
        isTornDown = true
        dismissProgrammatically(reSyncAfter: false)
    }

    private func findPresentingViewController() -> UIViewController? {
        var responder: UIResponder? = next
        var hostVC: UIViewController?
        while let current = responder {
            if let vc = current as? UIViewController {
                hostVC = vc
                break
            }
            responder = current.next
        }
        if hostVC == nil {
            hostVC = window?.rootViewController
        }
        guard var top = hostVC else { return nil }
        while let nextPresented = top.presentedViewController,
              !nextPresented.isBeingDismissed,
              nextPresented !== presentedController,
              !controllersPendingDismiss.contains(where: { $0 === nextPresented })
        {
            top = nextPresented
        }
        return top
    }

    /// Attempts user dismissal (e.g. swipe down or scrim tap). Emits `onBackBlocked` when locked.
    @discardableResult
    public func attemptDismiss() -> Bool {
        guard currentProps.canDismiss else {
            emitter?.emit(SheetCodec.onBackBlocked())
            return false
        }
        dismissedByUserWhileOpen = true
        dismissProgrammatically(reSyncAfter: false)
        emitter?.emit(SheetCodec.onDismiss())
        return true
    }

    public func presentationControllerShouldDismiss(_ presentationController: UIPresentationController) -> Bool {
        if !currentProps.canDismiss {
            emitter?.emit(SheetCodec.onBackBlocked())
            return false
        }
        return true
    }

    public func presentationControllerDidAttemptToDismiss(_ presentationController: UIPresentationController) {
        if !currentProps.canDismiss {
            emitter?.emit(SheetCodec.onBackBlocked())
        }
    }

    public func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        guard let current = presentedController,
              presentationController.presentedViewController === current
        else {
            return
        }
        presentedController = nil
        presentingController = nil
        restorePresenterAccessibility()
        reattachContentContainer()
        dismissedByUserWhileOpen = true
        emitter?.emit(SheetCodec.onDismiss())
    }
}

public final class SheetUIKitBinding: UIKitComponentBinding {
    public let codec = SheetCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["modal", "sheet"]

    public init(id: String = "@perigee/uikit-sheet", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<SheetProps>) -> UIView {
        PerigeeSheetView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<SheetProps>) {
        guard let sheet = view as? PerigeeSheetView else { return }
        sheet.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<SheetProps>) {
        guard let sheet = view as? PerigeeSheetView else { return }
        sheet.updateAppearance(theme: scope.theme)
    }

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeSheetView)?.contentContainer ?? view
    }

    public func disconnect(scope: UIKitNodeScope<SheetProps>) {
        guard let sheet = scope.node.view as? PerigeeSheetView else { return }
        sheet.teardownModal()
    }
}
#endif
