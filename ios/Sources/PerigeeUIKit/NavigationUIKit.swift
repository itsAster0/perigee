#if canImport(UIKit)
import Foundation
import PerigeeAPI
import UIKit

// MARK: - 10. Stack (Navigation stack with back/gesture transition tokens & canDismiss)

public final class PerigeeStackView: UIView {
    public private(set) var currentProps = StackProps()
    private var emitter: UIKitEmitter?
    private var nextToken: Int32 = 1

    func configure(props: StackProps, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.currentProps = props
        self.emitter = emitter
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node)
    }

    /// Invoked by native back/interactive pop gestures. Emits `onBackBlocked` when `canDismiss == false`,
    /// otherwise emits `.begin` transition event and returns the issued transition token.
    @discardableResult
    public func beginBackTransition() -> Int32? {
        guard currentProps.canDismiss else {
            emitter?.emit(StackCodec.onBackBlocked())
            return nil
        }
        let token = max(nextToken, currentProps.pendingToken + 1)
        nextToken = token + 1
        emitter?.emit(StackCodec.onTransition(token: token, phase: .begin))
        return token
    }

    public func commitBackTransition(token: Int32) {
        emitter?.emit(StackCodec.onTransition(token: token, phase: .commit))
    }

    public func cancelBackTransition(token: Int32) {
        emitter?.emit(StackCodec.onTransition(token: token, phase: .cancel))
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
        stack.configure(props: scope.props, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
}

// MARK: - 11. Screen (Navigation bar + Liquid Glass bar chrome on iOS 26+)

public final class PerigeeScreenView: UIView {
    public let barBackdrop = UIVisualEffectView(effect: nil)
    public let navigationBar = UINavigationBar()
    public let contentContainer = UIView()
    private let navItem = UINavigationItem()
    private var currentProps = ScreenProps()
    private var emitter: UIKitEmitter?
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
    }

    func configure(props: ScreenProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.currentProps = props
        self.emitter = emitter
        navItem.title = props.title
        navigationBar.prefersLargeTitles = props.largeTitle
        navigationBar.isHidden = props.title.isEmpty
        barBackdrop.isHidden = props.title.isEmpty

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
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.title.isEmpty ? nil : props.title
        )
        setNeedsLayout()
    }

    public func requestBack() -> Bool {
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

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeScreenView)?.contentContainer ?? view
    }
}

// MARK: - 12. Tabs (UITabBar + tab selection)

public final class PerigeeTabsView: UIView, UITabBarDelegate {
    public let contentContainer = UIView()
    public let tabBar = UITabBar()
    private var tabKeys: [String] = []
    private var emitter: UIKitEmitter?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        tabBar.delegate = self
        addSubview(contentContainer)
        addSubview(tabBar)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let barHeight: CGFloat = tabKeys.isEmpty ? 0 : 49
        tabBar.frame = CGRect(x: 0, y: max(0, bounds.height - barHeight), width: bounds.width, height: barHeight)
        contentContainer.frame = bounds
    }

    func configure(props: TabsProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.emitter = emitter
        let parsed = props.labels
            .split { $0 == "|" || $0 == "," }
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        tabKeys = parsed
        let items = parsed.enumerated().map { idx, title in
            UITabBarItem(title: title, image: nil, tag: idx)
        }
        tabBar.items = items
        if let selectedIndex = parsed.firstIndex(of: props.selected) {
            tabBar.selectedItem = items[selectedIndex]
        } else {
            tabBar.selectedItem = items.first
        }
        tabBar.tintColor = theme.resolve(.accent, .fill)
        tabBar.isHidden = items.isEmpty
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node)
        setNeedsLayout()
    }

    public func selectTab(at index: Int) {
        guard index >= 0 && index < tabKeys.count else { return }
        if let items = tabBar.items, index < items.count {
            tabBar.selectedItem = items[index]
        }
        emitter?.emit(TabsCodec.onSelect(tab: tabKeys[index]))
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
    public let metrics: [String: ControlMetrics] = [
        "tabs.bar": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 49), minWidth: 0, minHeight: 49),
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

    public func childContainer(for view: UIView) -> UIView {
        (view as? PerigeeTabsView)?.contentContainer ?? view
    }
}

// MARK: - 13. Sheet (UISheetPresentationController detents + canDismiss / onBackBlocked / onDismiss)

public final class PerigeeSheetView: UIView, UISheetPresentationControllerDelegate {
    public private(set) var currentProps = SheetProps()
    private var emitter: UIKitEmitter?

    func configure(props: SheetProps, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.currentProps = props
        self.emitter = emitter
        isHidden = !props.open
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node)
    }

    /// Returns the UIKit sheet detents matching `SheetDetent`.
    public func resolvedDetents() -> [UISheetPresentationController.Detent] {
        switch currentProps.detent {
        case .medium:
            return [.medium()]
        case .large:
            return [.large()]
        case .fit:
            return [.custom(identifier: .init("perigee.fit")) { context in
                min(context.maximumDetentValue, max(160, self.bounds.height))
            }]
        }
    }

    /// Applies sheet detents and dismissal policy to a presenting `UISheetPresentationController`.
    public func configureSheetController(_ sheet: UISheetPresentationController) {
        sheet.detents = resolvedDetents()
        sheet.prefersGrabberVisible = true
        sheet.delegate = self
    }

    /// Attempts user dismissal (e.g. swipe down or scrim tap). Emits `onBackBlocked` when locked.
    @discardableResult
    public func attemptDismiss() -> Bool {
        guard currentProps.canDismiss else {
            emitter?.emit(SheetCodec.onBackBlocked())
            return false
        }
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

    public func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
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
        sheet.configure(props: scope.props, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
}
#endif
