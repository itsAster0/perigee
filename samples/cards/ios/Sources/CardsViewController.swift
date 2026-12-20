import Foundation
import PerigeeAPI
import PerigeeBoltFFI
import PerigeeUIKit
import UIKit

final class CardsViewController: UIViewController {
    private let surfaceContainer = UIView()
    private let statusLabel = UILabel()
    private var engine: BoltFfiEngine?
    private var host: SurfaceHost?
    private var textPort: TextKit2Port?
    private var registry: UIKitPlatformRegistry?

    private var usingRetro = false
    private var darkOverride: Bool?
    private var themeRevision: Int32 = 1
    private var metricsGeneration: Int32 = 1
    private var designButton: UIBarButtonItem!
    private var themeButton: UIBarButtonItem!

    override func viewDidLoad() {
        super.viewDidLoad()
        title = "Perigee Cards"
        view.backgroundColor = .systemBackground

        designButton = UIBarButtonItem(
            title: "Retro",
            style: .plain,
            target: self,
            action: #selector(toggleDesign)
        )
        themeButton = UIBarButtonItem(
            title: "Dark",
            style: .plain,
            target: self,
            action: #selector(toggleTheme)
        )
        navigationItem.rightBarButtonItems = [designButton, themeButton]

        surfaceContainer.translatesAutoresizingMaskIntoConstraints = false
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
        statusLabel.textColor = .secondaryLabel
        statusLabel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(statusLabel)
        NSLayoutConstraint.activate([
            statusLabel.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            statusLabel.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            statusLabel.leadingAnchor.constraint(greaterThanOrEqualTo: view.leadingAnchor, constant: 24),
            statusLabel.trailingAnchor.constraint(lessThanOrEqualTo: view.trailingAnchor, constant: -24),
        ])

        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitPreferredContentSizeCategory.self]) { (self: Self, _) in
            self.themeRevision &+= 1
            self.metricsGeneration &+= 1
            self.offerSurroundings()
        }

        startEngine()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        offerSurroundings()
    }

    deinit {
        host?.dispose()
        engine?.close()
    }

    private func startEngine() {
        guard
            let bundleURL = Bundle.main.url(forResource: "cards", withExtension: "bundle"),
            let dataURL = Bundle.main.url(forResource: "cards", withExtension: "json")
        else {
            statusLabel.text = "Missing cards.bundle or cards.json in app resources."
            return
        }

        let initialTraits = traitCollection
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            do {
                let bundle = try Data(contentsOf: bundleURL)
                let cardsInput = try Self.loadCardsInput(from: dataURL)
                let port = TextKit2Port(traitCollection: initialTraits, cacheCapacity: 1024)
                port.update(traitCollection: initialTraits, generation: 1)
                let registry = try UIKitPlatformRegistry(
                    plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
                    design: BuiltinsUIKitPlugin.design
                )
                let engine = try BoltFfiEngine(
                    bundle: bundle,
                    debug: false,
                    text: port,
                    controls: registry.controls,
                    design: registry.design
                )
                _ = try engine.loadBundle()

                DispatchQueue.main.async {
                    guard let self else {
                        engine.close()
                        return
                    }
                    do {
                        self.textPort = port
                        self.registry = registry
                        self.engine = engine
                        let host = try SurfaceHost(
                            engine: engine,
                            textPort: port,
                            registry: registry,
                            surface: 1,
                            input: cardsInput,
                            rootView: self.surfaceContainer
                        )
                        self.host = host
                        self.statusLabel.isHidden = true
                        self.offerSurroundings()
                        self.applyLaunchArgumentsWhenReady()
                    } catch {
                        self.statusLabel.text = "Failed to mount Cards: \(error)"
                        engine.close()
                    }
                }
            } catch {
                DispatchQueue.main.async {
                    self?.statusLabel.text = "Failed to start Perigee: \(error)"
                }
            }
        }
    }

    private func activePalette() -> UIKitPalette {
        if let darkOverride {
            return darkOverride ? .defaultDark : .defaultLight
        }
        return .from(traitCollection: traitCollection)
    }

    private func offerSurroundings() {
        guard let host, let textPort else { return }
        let bounds = surfaceContainer.bounds
        guard bounds.width > 0 && bounds.height > 0 else { return }

        let scale = max(1.0, view.window?.screen.scale ?? UIScreen.main.scale)
        let palette = activePalette()
        view.backgroundColor = palette.surface
        let style: UIUserInterfaceStyle = darkOverride.map { $0 ? .dark : .light } ?? .unspecified
        overrideUserInterfaceStyle = style
        navigationController?.overrideUserInterfaceStyle = style

        textPort.update(traitCollection: traitCollection, generation: metricsGeneration)

        var controls: [String: ControlMetrics] = [:]
        for binding in host.activeComponents {
            for (key, value) in binding.metrics {
                controls[key] = value
            }
        }

        let env = Environment(
            width: Int32((bounds.width * scale).rounded()),
            height: Int32((bounds.height * scale).rounded()),
            insets: Edges(
                start: 0,
                top: 0,
                end: 0,
                bottom: Int32((view.safeAreaInsets.bottom * scale).rounded())
            ),
            density: Float(scale),
            fontScale: Float(UIFontMetrics.default.scaledValue(for: 17.0, compatibleWith: traitCollection) / 17.0),
            locale: Locale.current.identifier,
            rtl: view.effectiveUserInterfaceLayoutDirection == .rightToLeft,
            contrast: traitCollection.accessibilityContrast == .high ? .high : .standard,
            reducedMotion: UIAccessibility.isReduceMotionEnabled,
            reducedTransparency: UIAccessibility.isReduceTransparencyEnabled,
            differentiateWithoutColor: UIAccessibility.shouldDifferentiateWithoutColor,
            fontRevision: 1,
            themeRevision: themeRevision,
            metrics: Metrics(generation: metricsGeneration, controls: controls)
        )
        host.offer(UIKitSurroundings(environment: env, palette: palette, textPort: textPort))
    }

    @objc private func toggleDesign() {
        guard let host else { return }
        usingRetro.toggle()
        let nextDesign = usingRetro ? RetroUIKitPlugin.design : BuiltinsUIKitPlugin.design
        designButton.title = usingRetro ? "UIKit" : "Retro"
        do {
            try host.selectDesign(design: nextDesign)
            metricsGeneration &+= 1
            offerSurroundings()
        } catch {
            statusLabel.isHidden = false
            statusLabel.text = "Design switch failed: \(error)"
        }
    }

    @objc private func toggleTheme() {
        let isDarkNow = darkOverride ?? (traitCollection.userInterfaceStyle == .dark)
        darkOverride = !isDarkNow
        themeButton.title = (!isDarkNow) ? "Light" : "Dark"
        themeRevision &+= 1
        offerSurroundings()
    }

    func handleCommandURL(_ url: URL) {
        guard url.scheme == "perigeecards" else { return }
        let comps = URLComponents(url: url, resolvingAgainstBaseURL: false)
        let action = url.host ?? ""
        switch action {
        case "scroll":
            let y = CGFloat(Double(comps?.queryItems?.first(where: { $0.name == "y" })?.value ?? "0") ?? 0)
            scrollTo(y: y)
        case "tap":
            let target = url.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased()
            if target == "add", let button = findButton(titled: "Add", in: surfaceContainer) {
                button.sendActions(for: .touchUpInside)
            } else if target == "clear", let button = findButton(titled: "Clear", in: surfaceContainer) {
                button.sendActions(for: .touchUpInside)
            }
        case "design":
            let mode = url.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased()
            let wantRetro = (mode == "retro")
            if wantRetro != usingRetro {
                toggleDesign()
            }
        case "theme":
            let mode = url.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased()
            let wantDark = (mode == "dark")
            let isDarkNow = darkOverride ?? (traitCollection.userInterfaceStyle == .dark)
            if wantDark != isDarkNow {
                toggleTheme()
            }
        default:
            break
        }
    }

    private func scrollTo(y: CGFloat) {
        if let scroll = firstScrollView(in: surfaceContainer) {
            let maxY = max(0, scroll.contentSize.height - scroll.bounds.height)
            scroll.setContentOffset(CGPoint(x: 0, y: min(max(0, y), maxY)), animated: false)
        }
    }

    private func applyLaunchArgumentsWhenReady(attempt: Int = 0) {
        let args = ProcessInfo.processInfo.arguments
        guard args.contains("--scroll") || args.contains("--taps") || args.contains("--theme") || args.contains("--design") else {
            return
        }
        guard (host?.renderer?.store.revision ?? 0) > 0, firstScrollView(in: surfaceContainer) != nil else {
            if attempt < 60 {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
                    self?.applyLaunchArgumentsWhenReady(attempt: attempt + 1)
                }
            }
            return
        }
        func argValue(_ flag: String) -> String? {
            guard let idx = args.firstIndex(of: flag), idx + 1 < args.count else { return nil }
            return args[idx + 1]
        }
        if let theme = argValue("--theme")?.lowercased() {
            let wantDark = (theme == "dark")
            let isDarkNow = darkOverride ?? (traitCollection.userInterfaceStyle == .dark)
            if wantDark != isDarkNow { toggleTheme() }
        }
        if let design = argValue("--design")?.lowercased(), (design == "retro") != usingRetro {
            toggleDesign()
        }
        if let tapsStr = argValue("--taps"), let taps = Int(tapsStr), taps > 0 {
            for i in 0..<taps {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.15 + Double(i) * 0.12) { [weak self] in
                    guard let self, let btn = self.findButton(titled: "Add", in: self.surfaceContainer) else { return }
                    btn.sendActions(for: .touchUpInside)
                }
            }
        }
        if let scrollStr = argValue("--scroll"), let y = Double(scrollStr) {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { [weak self] in
                self?.scrollTo(y: CGFloat(y))
            }
        }
    }

    private func firstScrollView(in root: UIView) -> UIScrollView? {
        if let scroll = root as? UIScrollView { return scroll }
        for sub in root.subviews {
            if let found = firstScrollView(in: sub) { return found }
        }
        return nil
    }

    private func findButton(titled title: String, in root: UIView) -> UIButton? {
        if let button = root as? UIButton,
           button.configuration?.title == title || button.accessibilityLabel == title {
            return button
        }
        for sub in root.subviews {
            if let found = findButton(titled: title, in: sub) { return found }
        }
        return nil
    }

    private static func loadCardsInput(from url: URL) throws -> PerigeeData {
        let data = try Data(contentsOf: url)
        let raw = try JSONSerialization.jsonObject(with: data, options: [])
        guard let items = raw as? [[String: Any]] else {
            return .object(["cards": .array([])])
        }
        let cards: [PerigeeData] = items.map { item in
            .object([
                "id": .number((item["id"] as? NSNumber)?.doubleValue ?? 0),
                "title": .string(item["title"] as? String ?? ""),
                "body": .string(item["body"] as? String ?? ""),
            ])
        }
        return .object(["cards": .array(cards)])
    }
}
