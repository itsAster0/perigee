import Foundation
import os
import PerigeeAPI
import PerigeeBoltFFI
import PerigeeUIKit
import UIKit

#if DEBUG
enum DebugAutomationCommand: Equatable {
    case theme(dark: Bool)
    case design(retro: Bool)
    case tap(target: String)
    case scroll(y: CGFloat)

    static func parse(url: URL) -> DebugAutomationCommand? {
        guard url.scheme == "perigeecards" else { return nil }
        let comps = URLComponents(url: url, resolvingAgainstBaseURL: false)
        let action = (url.host ?? "").lowercased()
        let pathToken = url.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased()
        switch action {
        case "scroll":
            let y = CGFloat(Double(comps?.queryItems?.first(where: { $0.name == "y" })?.value ?? "0") ?? 0)
            return .scroll(y: y)
        case "tap":
            return (pathToken == "add" || pathToken == "clear") ? .tap(target: pathToken) : nil
        case "design":
            return ["retro", "uikit", "default"].contains(pathToken) ? .design(retro: pathToken == "retro") : nil
        case "theme":
            return (pathToken == "dark" || pathToken == "light") ? .theme(dark: pathToken == "dark") : nil
        default:
            return nil
        }
    }

    static func parse(arguments: [String]) -> [DebugAutomationCommand] {
        func argValue(_ flag: String) -> String? {
            guard let idx = arguments.firstIndex(of: flag), idx + 1 < arguments.count else { return nil }
            return arguments[idx + 1]
        }

        var commands: [DebugAutomationCommand] = []
        if let theme = argValue("--theme")?.lowercased(), theme == "dark" || theme == "light" {
            commands.append(.theme(dark: theme == "dark"))
        }
        if let design = argValue("--design")?.lowercased(), ["retro", "uikit", "default"].contains(design) {
            commands.append(.design(retro: design == "retro"))
        }
        if let taps = argValue("--taps").flatMap(Int.init), taps > 0 {
            commands.append(contentsOf: repeatElement(.tap(target: "add"), count: taps))
        }
        if let y = argValue("--scroll").flatMap(Double.init) {
            commands.append(.scroll(y: CGFloat(y)))
        }
        return commands
    }
}
#endif

struct CardsEngineStartContext: @unchecked Sendable {
    let traits: UITraitCollection
    let design: String
}

struct CardsStartedEngine: @unchecked Sendable {
    let engine: PerigeeEngine
    let textPort: TextKit2Port
    let registry: UIKitPlatformRegistry
    let input: PerigeeData?
}

private struct UncheckedBox<Value>: @unchecked Sendable {
    let value: Value
}

/// Nonisolated cleanup owner so `CardsViewController` releases observers, host, and engine without actor warnings.
private final class CardsResourceBox: @unchecked Sendable {
    private let lock = NSLock()
    private var host: SurfaceHost?
    private var engine: PerigeeEngine?
    private weak var nativeHost: UIKitNativeHost?
    private var observers: [NSObjectProtocol] = []
    #if DEBUG
    private var drainWorkItem: DispatchWorkItem?
    #endif

    func setNativeHost(_ nativeHost: UIKitNativeHost?) {
        lock.lock()
        self.nativeHost = nativeHost
        lock.unlock()
    }

    func setActive(host: SurfaceHost?, engine: PerigeeEngine?) {
        lock.lock()
        self.host = host
        self.engine = engine
        lock.unlock()
    }

    func addObserver(_ observer: NSObjectProtocol) {
        lock.lock()
        observers.append(observer)
        lock.unlock()
    }

    #if DEBUG
    func setDrainWorkItem(_ item: DispatchWorkItem?) {
        lock.lock()
        let prev = drainWorkItem
        drainWorkItem = item
        lock.unlock()
        prev?.cancel()
    }
    #endif

    deinit {
        lock.lock()
        let obs = observers
        observers.removeAll()
        let h = host
        host = nil
        let e = engine
        engine = nil
        let nh = nativeHost
        #if DEBUG
        let item = drainWorkItem
        drainWorkItem = nil
        #endif
        lock.unlock()

        for observer in obs {
            NotificationCenter.default.removeObserver(observer)
        }
        #if DEBUG
        item?.cancel()
        #endif
        if h != nil || e != nil {
            let boxedHost = h.map(UncheckedBox.init)
            let boxedEngine = e.map(UncheckedBox.init)
            let boxedNative = nh
            let release: @Sendable () -> Void = {
                boxedHost?.value.dispose()
                if let engine = boxedEngine?.value {
                    boxedNative?.detachEngine(engine)
                    engine.close()
                }
            }
            if Thread.isMainThread {
                release()
            } else {
                DispatchQueue.main.async(execute: release)
            }
        }
    }
}

final class CardsViewController: UIViewController {
    typealias EngineFactory = @Sendable (CardsEngineStartContext) throws -> CardsStartedEngine

    private static let logger = Logger(subsystem: "dev.perigee.cards.ios", category: "CardsViewController")
    private static let nonRetryableCodes: Set<String> = ["incompatible", "malformed", "missing_resources"]

    let surfaceContainer = UIView()
    private let statusLabel = UILabel()
    private let resourceBox = CardsResourceBox()

    private(set) var recoveryView: CardsRecoveryView?
    private(set) var activeProblem: SurfaceProblem?
    private(set) var engine: PerigeeEngine?
    private(set) var host: SurfaceHost?
    private(set) var textPort: TextKit2Port?
    private(set) var registry: UIKitPlatformRegistry?

    private weak var nativeHost: UIKitNativeHost?
    private let onExit: (() -> Void)?
    private let engineFactory: EngineFactory
    private let startQueue: DispatchQueue?
    private let autoStart: Bool

    private var darkOverride: Bool?
    private var preferredDesign = BuiltinsUIKitPlugin.design
    private static let activityType = "dev.perigee.cards.scene"

    // Persist presentation preferences only. Never restore commands or VM state.
    func sceneActivity() -> NSUserActivity {
        let activity = NSUserActivity(activityType: Self.activityType)
        var info: [String: Any] = ["design": host?.activeDesign ?? preferredDesign]
        if let darkOverride { info["dark"] = darkOverride }
        activity.userInfo = info
        activity.isEligibleForHandoff = false
        return activity
    }

    func restoreSceneActivity(_ activity: NSUserActivity) {
        guard !isViewLoaded, activity.activityType == Self.activityType else { return }
        if activity.userInfo?["design"] as? String == RetroUIKitPlugin.design {
            preferredDesign = RetroUIKitPlugin.design
        }
        darkOverride = activity.userInfo?["dark"] as? Bool
    }
    private(set) var themeRevision: Int32 = 1
    private(set) var metricsGeneration: Int32 = 1
    private var pendingLocalMetricsBump = false
    private var startupGeneration: UInt64 = 0
    private var lastRetriedProblemCode: String?
    private var lastFocusedActionLabel: String?
    private var needsFocusRestoreAfterDesignSwitch = false

    private(set) var designButton: UIBarButtonItem!
    private(set) var themeButton: UIBarButtonItem!

    #if DEBUG
    private(set) var pendingDebugCommands: [DebugAutomationCommand] = []
    private var enqueuedLaunchArguments = false
    private var debugReadinessAttempts = 0
    private var waitingForDesignTakeover = false
    var debugCommandStepDelay: TimeInterval = 0.12
    var debugReadinessPollInterval: TimeInterval = 0.05
    #endif

    override var preferredFocusEnvironments: [UIFocusEnvironment] {
        if let recoveryView { return [recoveryView.primaryFocusTarget] }
        if let preferred = preferredSurfaceFocusTarget() { return [preferred] }
        return [surfaceContainer]
    }

    init(
        nativeHost: UIKitNativeHost? = nil,
        onExit: (() -> Void)? = nil,
        engineFactory: EngineFactory? = nil,
        startQueue: DispatchQueue? = DispatchQueue.global(qos: .userInitiated),
        autoStart: Bool = true
    ) {
        self.nativeHost = nativeHost
        self.onExit = onExit
        self.engineFactory = engineFactory ?? { try Self.makeDefaultEngine(context: $0) }
        self.startQueue = startQueue
        self.autoStart = autoStart
        super.init(nibName: nil, bundle: nil)
        resourceBox.setNativeHost(nativeHost)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func viewDidLoad() {
        super.viewDidLoad()
        title = "Perigee Cards"
        view.backgroundColor = .systemBackground

        designButton = UIBarButtonItem(title: "Retro", style: .plain, target: self, action: #selector(toggleDesign))
        themeButton = UIBarButtonItem(title: "Dark", style: .plain, target: self, action: #selector(toggleTheme))
        navigationItem.rightBarButtonItems = [designButton, themeButton]
        syncDesignButton()
        syncThemeButton()

        surfaceContainer.translatesAutoresizingMaskIntoConstraints = false
        surfaceContainer.focusGroupIdentifier = "dev.perigee.cards.surface"
        view.addSubview(surfaceContainer)
        NSLayoutConstraint.activate([
            surfaceContainer.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            surfaceContainer.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
            surfaceContainer.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            surfaceContainer.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])

        statusLabel.text = "Starting Perigee engine…"
        statusLabel.textAlignment = .center
        statusLabel.numberOfLines = 0
        statusLabel.font = .preferredFont(forTextStyle: .body)
        statusLabel.adjustsFontForContentSizeCategory = true
        statusLabel.textColor = .secondaryLabel
        statusLabel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(statusLabel)
        NSLayoutConstraint.activate([
            statusLabel.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            statusLabel.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            statusLabel.leadingAnchor.constraint(greaterThanOrEqualTo: view.leadingAnchor, constant: 24),
            statusLabel.trailingAnchor.constraint(lessThanOrEqualTo: view.trailingAnchor, constant: -24),
        ])

        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: Self, _) in
            self.handleUserInterfaceStyleTraitChange()
        }
        registerForTraitChanges([UITraitAccessibilityContrast.self]) { (self: Self, _) in
            self.handleAccessibilityContrastTraitChange()
        }
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: Self, _) in
            self.handleContentSizeCategoryTraitChange()
        }
        registerForTraitChanges([UITraitLayoutDirection.self]) { (self: Self, _) in
            self.offerSurroundings()
        }
        registerAccessibilityObservers()

        #if DEBUG
        enqueueLaunchArgumentsIfNeeded(ProcessInfo.processInfo.arguments)
        #endif
        if autoStart { startEngine() }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        offerSurroundings()
    }

    override func didUpdateFocus(in context: UIFocusUpdateContext, with coordinator: UIFocusAnimationCoordinator) {
        super.didUpdateFocus(in: context, with: coordinator)
        if let nextView = context.nextFocusedView,
           nextView.isDescendant(of: surfaceContainer),
           let label = nextView.accessibilityLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
           !label.isEmpty
        {
            lastFocusedActionLabel = label
        }
    }

    override func didReceiveMemoryWarning() {
        super.didReceiveMemoryWarning()
        handleMemoryWarning(forwardCriticalToEngine: nativeHost == nil)
    }

    // MARK: - Scene Lifecycle & Memory Pressure

    func handleSceneDidBecomeActive() {
        if activeProblem == nil { offerSurroundings() }
        requestFocusUpdate()
    }

    func handleSceneWillResignActive() {
        captureFocusedActionLabel()
        view.endEditing(true)
    }

    func handleSceneWillEnterForeground() {
        if activeProblem == nil { offerSurroundings() }
    }

    func handleSceneDidEnterBackground() {
        captureFocusedActionLabel()
        view.endEditing(true)
        textPort?.trimCache()
        try? engine?.memoryPressure(.moderate)
    }

    func handleSceneDidDisconnect() {
        #if DEBUG
        resourceBox.setDrainWorkItem(nil)
        #endif
        teardownEngineAndHost()
    }

    func handleMemoryWarning(forwardCriticalToEngine: Bool = true) {
        textPort?.trimCache()
        if forwardCriticalToEngine {
            try? engine?.memoryPressure(.critical)
        }
    }

    // MARK: - Engine Startup & Teardown

    func startEngine() {
        teardownEngineAndHost()
        clearRecoveryUI()
        statusLabel.text = "Starting Perigee engine…"
        statusLabel.isHidden = false

        startupGeneration &+= 1
        let generation = startupGeneration
        let context = CardsEngineStartContext(traits: effectiveTraitCollection(), design: preferredDesign)
        let factory = engineFactory

        guard let startQueue else {
            finishStartEngine(Result { try factory(context) })
            return
        }
        startQueue.async { [weak self] in
            let result = Result { try factory(context) }
            Task { @MainActor [weak self] in
                guard let self, self.startupGeneration == generation else {
                    if case let .success(started) = result { started.engine.close() }
                    return
                }
                self.finishStartEngine(result)
            }
        }
    }

    private func finishStartEngine(_ result: Result<CardsStartedEngine, Error>) {
        switch result {
        case let .failure(error):
            showRecovery(Self.startupProblem(for: error))
        case let .success(started):
            do {
                self.textPort = started.textPort
                self.registry = started.registry
                self.engine = started.engine
                self.nativeHost?.attachEngine(started.engine)
                let host = try SurfaceHost(
                    engine: started.engine,
                    textPort: started.textPort,
                    registry: started.registry,
                    surface: 1,
                    input: started.input,
                    rootView: self.surfaceContainer,
                    onProblem: { [weak self] problem in
                        MainActor.assumeIsolated { self?.showRecovery(problem) }
                    },
                    usableRoot: { root in
                        MainActor.assumeIsolated { Self.hasUsableAction(in: root) }
                    },
                    onEvent: { [weak self] event in
                        MainActor.assumeIsolated { self?.handleMountEvent(event) }
                    }
                )
                self.host = host
                self.resourceBox.setActive(host: host, engine: started.engine)
                self.statusLabel.isHidden = true
                self.syncHostDesignAndMetrics()
                self.offerSurroundings()
                #if DEBUG
                self.drainDebugCommandsIfReady()
                #endif
            } catch {
                self.nativeHost?.detachEngine(started.engine)
                started.engine.close()
                self.engine = nil
                self.textPort = nil
                self.registry = nil
                self.resourceBox.setActive(host: nil, engine: nil)
                showRecovery(Self.startupProblem(for: error))
            }
        }
    }

    private func teardownEngineAndHost() {
        startupGeneration &+= 1
        host?.dispose()
        host = nil
        if let currentEngine = engine {
            nativeHost?.detachEngine(currentEngine)
            currentEngine.close()
            engine = nil
        }
        textPort = nil
        registry = nil
        resourceBox.setActive(host: nil, engine: nil)
    }

    // MARK: - Traits & Surroundings

    func handleUserInterfaceStyleTraitChange() {
        guard darkOverride == nil else { return }
        themeRevision &+= 1
        syncThemeButton()
        offerSurroundings()
    }

    func handleAccessibilityContrastTraitChange() {
        themeRevision &+= 1
        offerSurroundings()
    }

    func handleContentSizeCategoryTraitChange() {
        metricsGeneration &+= 1
        pendingLocalMetricsBump = true
        offerSurroundings()
    }

    private func effectiveTraitCollection() -> UITraitCollection {
        guard let darkOverride else { return traitCollection }
        let targetStyle: UIUserInterfaceStyle = darkOverride ? .dark : .light
        if traitCollection.userInterfaceStyle == targetStyle { return traitCollection }
        return traitCollection.modifyingTraits { $0.userInterfaceStyle = targetStyle }
    }

    private func activePalette(for traits: UITraitCollection) -> UIKitPalette {
        if let darkOverride { return darkOverride ? .defaultDark : .defaultLight }
        return .from(traitCollection: traits)
    }

    func offerSurroundings() {
        guard let host, let textPort, activeProblem == nil else { return }
        let bounds = surfaceContainer.bounds
        guard bounds.width > 0 && bounds.height > 0 else { return }

        if !pendingLocalMetricsBump, let hostGeneration = host.currentMetricsGeneration {
            metricsGeneration = hostGeneration
        }
        syncDesignButton()

        let scale = max(1.0, view.window?.screen.scale ?? traitCollection.displayScale)
        let effectiveTraits = effectiveTraitCollection()
        let palette = activePalette(for: effectiveTraits)
        view.backgroundColor = palette.surface
        navigationController?.view.backgroundColor = palette.surface
        view.window?.backgroundColor = palette.surface
        let navAppearance = UINavigationBarAppearance()
        navAppearance.configureWithOpaqueBackground()
        navAppearance.backgroundColor = palette.surface
        navAppearance.shadowColor = .clear
        navAppearance.titleTextAttributes = [.foregroundColor: palette.surfaceInk]
        navigationItem.standardAppearance = navAppearance
        navigationItem.scrollEdgeAppearance = navAppearance
        navigationItem.compactAppearance = navAppearance
        let style: UIUserInterfaceStyle = darkOverride.map { $0 ? .dark : .light } ?? .unspecified
        if overrideUserInterfaceStyle != style { overrideUserInterfaceStyle = style }
        if navigationController?.overrideUserInterfaceStyle != style {
            navigationController?.overrideUserInterfaceStyle = style
        }
        if let window = view.window, window.overrideUserInterfaceStyle != style {
            window.overrideUserInterfaceStyle = style
        }

        textPort.update(traitCollection: effectiveTraits, generation: metricsGeneration)

        var controls: [String: ControlMetrics] = [:]
        for binding in host.activeComponents {
            for (key, value) in binding.metrics { controls[key] = value }
        }

        let env = Environment(
            width: Int32((bounds.width * scale).rounded()),
            height: Int32((bounds.height * scale).rounded()),
            insets: Edges(start: 0, top: 0, end: 0, bottom: Int32((view.safeAreaInsets.bottom * scale).rounded())),
            density: Float(scale),
            fontScale: Float(UIFontMetrics.default.scaledValue(for: 17.0, compatibleWith: effectiveTraits) / 17.0),
            locale: Locale.current.identifier,
            rtl: view.effectiveUserInterfaceLayoutDirection == .rightToLeft,
            contrast: effectiveTraits.accessibilityContrast == .high ? .high : .standard,
            reducedMotion: UIAccessibility.isReduceMotionEnabled,
            reducedTransparency: UIAccessibility.isReduceTransparencyEnabled,
            differentiateWithoutColor: UIAccessibility.shouldDifferentiateWithoutColor,
            fontRevision: 1,
            themeRevision: themeRevision,
            metrics: Metrics(generation: metricsGeneration, controls: controls)
        )
        host.offer(UIKitSurroundings(
            environment: env,
            palette: palette,
            traitCollection: effectiveTraits,
            textPort: textPort
        ))
        pendingLocalMetricsBump = false
    }

    // MARK: - Design & Theme Switching

    @objc func toggleDesign() {
        let isRetro = (host?.activeDesign ?? BuiltinsUIKitPlugin.design) == RetroUIKitPlugin.design
        switchDesign(to: isRetro ? BuiltinsUIKitPlugin.design : RetroUIKitPlugin.design)
    }

    @discardableResult
    func switchDesign(to nextDesign: String) -> Bool {
        guard let host, activeProblem == nil else { return false }
        let previousDesign = host.activeDesign
        captureFocusedActionLabel()
        needsFocusRestoreAfterDesignSwitch = true
        var threw = false
        do {
            try host.selectDesign(design: nextDesign)
        } catch {
            threw = true
            needsFocusRestoreAfterDesignSwitch = false
            Self.logger.error(
                "Design switch to \(nextDesign, privacy: .public) failed: \(String(describing: error), privacy: .public)"
            )
        }
        syncHostDesignAndMetrics()
        if host.currentMetricsGeneration == nil { offerSurroundings() }
        let changed = !threw && host.activeDesign != previousDesign
        if changed { preferredDesign = nextDesign } else { needsFocusRestoreAfterDesignSwitch = false }
        return changed
    }

    @objc func toggleTheme() {
        let isDarkNow = darkOverride ?? (traitCollection.userInterfaceStyle == .dark)
        setDarkMode(!isDarkNow)
    }

    func setDarkMode(_ wantDark: Bool) {
        let isDarkNow = darkOverride ?? (traitCollection.userInterfaceStyle == .dark)
        guard darkOverride == nil || wantDark != isDarkNow else { return }
        darkOverride = wantDark
        themeRevision &+= 1
        syncThemeButton()
        offerSurroundings()
    }

    private func syncHostDesignAndMetrics() {
        if let host, !pendingLocalMetricsBump, let hostGeneration = host.currentMetricsGeneration {
            metricsGeneration = hostGeneration
        }
        syncDesignButton()
    }

    private func syncDesignButton() {
        guard designButton != nil else { return }
        let isRetro = (host?.activeDesign ?? BuiltinsUIKitPlugin.design) == RetroUIKitPlugin.design
        designButton.title = isRetro ? "UIKit" : "Retro"
        designButton.accessibilityLabel = isRetro ? "Switch to UIKit design" : "Switch to Retro design"
    }

    private func syncThemeButton() {
        guard themeButton != nil else { return }
        let isDarkNow = darkOverride ?? (traitCollection.userInterfaceStyle == .dark)
        themeButton.title = isDarkNow ? "Light" : "Dark"
        themeButton.accessibilityLabel = isDarkNow ? "Switch to light theme" : "Switch to dark theme"
    }

    // MARK: - Mount Events, Presentation Health & Recovery UI

    private func handleMountEvent(_ event: MountEvent) {
        syncHostDesignAndMetrics()
        switch event.kind {
        case .resumed:
            if activeProblem != nil, host?.problem == nil {
                clearRecoveryUI()
                restoreFocus(screenChanged: true)
            }
            #if DEBUG
            waitingForDesignTakeover = false
            drainDebugCommandsIfReady()
            #endif
        case .firstFrameApplied:
            if needsFocusRestoreAfterDesignSwitch { restoreFocus(screenChanged: false) }
            #if DEBUG
            waitingForDesignTakeover = false
            drainDebugCommandsIfReady()
            #endif
        case .healthy:
            lastRetriedProblemCode = nil
            if needsFocusRestoreAfterDesignSwitch { restoreFocus(screenChanged: false) }
            #if DEBUG
            waitingForDesignTakeover = false
            drainDebugCommandsIfReady()
            #endif
        default:
            break
        }
    }

    func canRetry(_ problem: SurfaceProblem) -> Bool {
        !Self.nonRetryableCodes.contains(problem.code) && lastRetriedProblemCode != problem.code
    }

    func showRecovery(_ problem: SurfaceProblem) {
        Self.logger.error(
            "Surface problem [\(problem.code, privacy: .public)]: \(problem.message, privacy: .public)"
        )
        activeProblem = problem
        #if DEBUG
        resourceBox.setDrainWorkItem(nil)
        #endif

        statusLabel.isHidden = true
        surfaceContainer.endEditing(true)
        surfaceContainer.isHidden = true
        surfaceContainer.isUserInteractionEnabled = false
        surfaceContainer.accessibilityElementsHidden = true
        designButton?.isEnabled = false
        themeButton?.isEnabled = false

        recoveryView?.removeFromSuperview()
        let retry: (() -> Void)? = canRetry(problem) ? { [weak self] in self?.retryFromRecovery() } : nil
        let recovery = CardsRecoveryView(problem: problem, onRetry: retry) { [weak self] in
            self?.exitFromRecovery()
        }
        recovery.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(recovery)
        NSLayoutConstraint.activate([
            recovery.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            recovery.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            recovery.topAnchor.constraint(equalTo: view.topAnchor),
            recovery.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        recoveryView = recovery
        restoreFocus(screenChanged: true)
    }

    private func clearRecoveryUI() {
        activeProblem = nil
        recoveryView?.removeFromSuperview()
        recoveryView = nil
        surfaceContainer.isHidden = false
        surfaceContainer.isUserInteractionEnabled = true
        surfaceContainer.accessibilityElementsHidden = false
        designButton?.isEnabled = true
        themeButton?.isEnabled = true
    }

    func retryFromRecovery() {
        lastRetriedProblemCode = activeProblem?.code
        startEngine()
    }

    func exitFromRecovery() {
        #if DEBUG
        resourceBox.setDrainWorkItem(nil)
        pendingDebugCommands.removeAll()
        #endif
        teardownEngineAndHost()
        if let onExit {
            onExit()
        } else if presentingViewController != nil {
            dismiss(animated: true)
        } else if let nav = navigationController, nav.viewControllers.count > 1 {
            nav.popViewController(animated: true)
        } else if let nav = navigationController {
            nav.setViewControllers([CardsExitedViewController { [weak self] in self?.startEngine() }], animated: false)
        }
    }

    static func hasUsableAction(in root: UIView) -> Bool {
        guard !root.isHidden, root.alpha > 0.01, !root.accessibilityElementsHidden else { return false }
        return firstAccessibleEnabledAction(in: root.subviews, matchingLabel: nil) != nil
    }

    static func isAccessibleEnabledAction(_ view: UIView) -> Bool {
        guard !view.isHidden,
              view.alpha > 0.01,
              !view.accessibilityElementsHidden,
              view.isUserInteractionEnabled,
              view.bounds.width > 0,
              view.bounds.height > 0,
              view.isAccessibilityElement,
              !view.accessibilityTraits.contains(.notEnabled)
        else { return false }
        if let control = view as? UIControl, !control.isEnabled { return false }
        let hasLabel = !(view.accessibilityLabel?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        let isAction = view.accessibilityTraits.contains(.button)
            || view.accessibilityTraits.contains(.link)
            || view is UIControl
        return hasLabel && isAction
    }

    private static func firstAccessibleEnabledAction(in views: [UIView], matchingLabel target: String?) -> UIView? {
        for view in views {
            guard !view.isHidden, view.alpha > 0.01, !view.accessibilityElementsHidden else { continue }
            if isAccessibleEnabledAction(view) {
                if let target {
                    if view.accessibilityLabel?.trimmingCharacters(in: .whitespacesAndNewlines) == target {
                        return view
                    }
                } else {
                    return view
                }
            }
            if let found = firstAccessibleEnabledAction(in: view.subviews, matchingLabel: target) { return found }
        }
        return nil
    }

    // MARK: - Focus & Accessibility

    private func preferredSurfaceFocusTarget() -> UIView? {
        guard !surfaceContainer.isHidden, !surfaceContainer.accessibilityElementsHidden else { return nil }
        if let label = lastFocusedActionLabel,
           let matched = Self.firstAccessibleEnabledAction(in: surfaceContainer.subviews, matchingLabel: label)
        {
            return matched
        }
        return Self.firstAccessibleEnabledAction(in: surfaceContainer.subviews, matchingLabel: nil)
    }

    private func captureFocusedActionLabel() {
        let candidate = (UIFocusSystem.focusSystem(for: view)?.focusedItem as? UIView)
            ?? (UIAccessibility.focusedElement(using: .notificationVoiceOver) as? UIView)
        if let candidate,
           candidate.isDescendant(of: surfaceContainer),
           let label = candidate.accessibilityLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
           !label.isEmpty
        {
            lastFocusedActionLabel = label
        }
    }

    private func requestFocusUpdate() {
        setNeedsFocusUpdate()
        updateFocusIfNeeded()
    }

    private func restoreFocus(screenChanged: Bool) {
        needsFocusRestoreAfterDesignSwitch = false
        requestFocusUpdate()
        if let recoveryView {
            UIAccessibility.post(notification: .screenChanged, argument: recoveryView.headingLabel)
            return
        }
        let target = preferredSurfaceFocusTarget() ?? surfaceContainer
        UIAccessibility.post(notification: screenChanged ? .screenChanged : .layoutChanged, argument: target)
    }

    private func registerAccessibilityObservers() {
        let names: [Notification.Name] = [
            UIAccessibility.reduceMotionStatusDidChangeNotification,
            UIAccessibility.reduceTransparencyStatusDidChangeNotification,
            UIAccessibility.differentiateWithoutColorDidChangeNotification,
        ]
        for name in names {
            let token = NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.offerSurroundings()
                }
            }
            resourceBox.addObserver(token)
        }
    }

    // MARK: - Default Engine Factory

    private enum StartupError: Error { case missingResources }

    private static func startupProblem(for error: Error) -> SurfaceProblem {
        if let perigeeError = error as? PerigeeError {
            return SurfaceProblem(code: perigeeError.code.rawValue.lowercased(), message: perigeeError.reason)
        }
        if error is StartupError {
            return SurfaceProblem(code: "missing_resources", message: "Missing cards.bundle or cards.json.")
        }
        return SurfaceProblem(code: "start", message: "\(error)")
    }

    nonisolated private static func makeDefaultEngine(context: CardsEngineStartContext) throws -> CardsStartedEngine {
        guard
            let bundleURL = Bundle.main.url(forResource: "cards", withExtension: "bundle"),
            let dataURL = Bundle.main.url(forResource: "cards", withExtension: "json")
        else { throw StartupError.missingResources }
        var bundle = try Data(contentsOf: bundleURL)
        var cardsInput: PerigeeData? = try loadCardsInput(from: dataURL)
        #if DEBUG
        // UI tests mount their own pack on the same engine and renderer.
        if let encoded = ProcessInfo.processInfo.environment["PERIGEE_UITEST_BUNDLE"] {
            guard let fixture = Data(base64Encoded: encoded) else { throw StartupError.missingResources }
            bundle = fixture
            cardsInput = nil
        }
        #endif
        let port = TextKit2Port(traitCollection: context.traits, cacheCapacity: 1024)
        port.update(traitCollection: context.traits, generation: 1)
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
            design: context.design
        )
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: false,
            text: port,
            controls: registry.controls,
            design: registry.design,
            hostConfig: HostConfig(
                cacheDir: FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?.path)
        )
        do {
            _ = try engine.loadBundle()
        } catch {
            engine.close()
            throw error
        }
        return CardsStartedEngine(engine: engine, textPort: port, registry: registry, input: cardsInput)
    }

    nonisolated private static func loadCardsInput(from url: URL) throws -> PerigeeData {
        let data = try Data(contentsOf: url)
        guard let items = try JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
            return .object(["cards": .array([])])
        }
        return .object(["cards": .array(items.map { item in
            .object([
                "id": .number((item["id"] as? NSNumber)?.doubleValue ?? 0),
                "title": .string(item["title"] as? String ?? ""),
                "body": .string(item["body"] as? String ?? ""),
            ])
        })])
    }
}

#if DEBUG
extension CardsViewController {
    var isReadyForDebugCommands: Bool {
        guard activeProblem == nil, let host, host.problem == nil else { return false }
        let committed = host.presented > 0 || (host.renderer?.store.revision ?? 0) > 0
        return committed && Self.hasUsableAction(in: surfaceContainer)
    }

    func handleCommandURL(_ url: URL) {
        guard let command = DebugAutomationCommand.parse(url: url) else { return }
        pendingDebugCommands.append(command)
        debugReadinessAttempts = 0
        drainDebugCommandsIfReady()
    }

    func enqueueLaunchArgumentsIfNeeded(_ arguments: [String]) {
        guard !enqueuedLaunchArguments else { return }
        enqueuedLaunchArguments = true
        let parsed = DebugAutomationCommand.parse(arguments: arguments)
        guard !parsed.isEmpty else { return }
        pendingDebugCommands.append(contentsOf: parsed)
        debugReadinessAttempts = 0
        drainDebugCommandsIfReady()
    }

    func drainDebugCommandsIfReady() {
        resourceBox.setDrainWorkItem(nil)
        guard !pendingDebugCommands.isEmpty, activeProblem == nil else { return }

        guard isReadyForDebugCommands, !waitingForDesignTakeover else {
            guard debugReadinessAttempts < 120 else { return }
            debugReadinessAttempts += 1
            scheduleDebugDrain(after: debugReadinessPollInterval)
            return
        }

        debugReadinessAttempts = 0
        while !pendingDebugCommands.isEmpty {
            let command = pendingDebugCommands.removeFirst()
            switch command {
            case let .theme(dark):
                setDarkMode(dark)
            case let .design(retro):
                let target = retro ? RetroUIKitPlugin.design : BuiltinsUIKitPlugin.design
                if switchDesign(to: target), !pendingDebugCommands.isEmpty {
                    waitingForDesignTakeover = true
                    if debugCommandStepDelay > 0 { scheduleDebugDrain(after: debugCommandStepDelay) }
                    return
                }
            case let .tap(target):
                if let button = findButton(titled: target == "clear" ? "Clear" : "Add", in: surfaceContainer) {
                    if let perigeeButton = button as? PerigeeButtonView {
                        perigeeButton.triggerPress()
                    } else {
                        button.sendActions(for: .touchUpInside)
                    }
                }
                if !pendingDebugCommands.isEmpty && debugCommandStepDelay > 0 {
                    scheduleDebugDrain(after: debugCommandStepDelay)
                    return
                }
            case let .scroll(y):
                scrollTo(y: y)
            }
        }
    }

    private func scheduleDebugDrain(after delay: TimeInterval) {
        let item = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.waitingForDesignTakeover = false
                self.drainDebugCommandsIfReady()
            }
        }
        resourceBox.setDrainWorkItem(item)
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: item)
    }

    private func scrollTo(y: CGFloat) {
        if let scroll = firstScrollView(in: surfaceContainer) {
            let maxY = max(0, scroll.contentSize.height - scroll.bounds.height)
            scroll.setContentOffset(CGPoint(x: 0, y: min(max(0, y), maxY)), animated: false)
        }
    }

    private func firstScrollView(in root: UIView) -> UIScrollView? {
        if let scroll = root as? UIScrollView { return scroll }
        return root.subviews.lazy.compactMap { self.firstScrollView(in: $0) }.first
    }

    private func findButton(titled title: String, in root: UIView) -> UIButton? {
        if let button = root as? UIButton,
           button.configuration?.title == title || button.accessibilityLabel == title
        { return button }
        return root.subviews.lazy.compactMap { self.findButton(titled: title, in: $0) }.first
    }
}
#endif
