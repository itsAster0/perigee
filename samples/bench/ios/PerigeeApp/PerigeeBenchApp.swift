import PerigeeAPI
import PerigeeUIKit
import QuartzCore
import UIKit

/// Hosts the real `CardsViewController` from samples/cards/ios, pinned to the safe area like the
/// native references. The benchmark drives it only through its public host and the mounted views.
final class PerigeeBenchViewController: UIViewController, BenchHostAdapter {
    private struct Row {
        let view: UIView
        let body: UIView
    }

    private enum HostError: Error { case notMounted }

    private let original = CardsDataLoader.loadFromBundle()
    private let cardsVC: CardsViewController
    private var rows: [Int: Row] = [:]
    private weak var scrollView: UIScrollView?
    private weak var countView: UIView?
    private var driver: BenchDriver?

    init(nativeHost: UIKitNativeHost?, entryMono: CFTimeInterval, entryEpoch: Double) {
        cardsVC = CardsViewController(nativeHost: nativeHost)
        super.init(nibName: nil, bundle: nil)
        driver = BenchDriver(host: self, cards: original, entryMono: entryMono, entryEpoch: entryEpoch)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        addChild(cardsVC)
        cardsVC.view.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(cardsVC.view)
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            cardsVC.view.topAnchor.constraint(equalTo: safe.topAnchor),
            cardsVC.view.leadingAnchor.constraint(equalTo: safe.leadingAnchor),
            cardsVC.view.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
            cardsVC.view.bottomAnchor.constraint(equalTo: safe.bottomAnchor),
        ])
        cardsVC.didMove(toParent: self)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        driver?.startIfNeeded()
    }

    // MARK: - BenchHostAdapter

    var targetName: String { "perigee" }
    var problem: String? { cardsVC.activeProblem.map { "\($0.code): \($0.message)" } }

    var isReady: Bool {
        if rows.count == original.count { return true }
        guard let scroll = findScrollView(), scroll.bounds.height > 100,
              scroll.contentSize.height > scroll.bounds.height * 2
        else { return false }
        indexRows(in: scroll)
        return rows.count == original.count
    }

    var renderedCount: Int {
        if countView?.window == nil {
            countView = Self.first(in: cardsVC.surfaceContainer) { $0.accessibilityLabel?.hasPrefix("Count: ") == true }
        }
        return countView?.accessibilityLabel.flatMap { Int($0.dropFirst("Count: ".count)) } ?? -1
    }

    func renderedBody(_ id: Int) -> String? {
        guard let body = rows[id]?.body, body.window != nil else { return nil }
        return body.accessibilityLabel
    }

    func isRowAtTop(_ id: Int) -> Bool {
        guard let row = rows[id]?.view, row.window != nil else { return false }
        return row.frame.minY < 0.5
    }

    func findScrollView() -> UIScrollView? {
        if scrollView?.window == nil {
            scrollView = Self.first(in: cardsVC.surfaceContainer) { $0 is UIScrollView } as? UIScrollView
        }
        return scrollView
    }

    func triggerAddAction() {
        let add = Self.first(in: cardsVC.surfaceContainer) { ($0 as? PerigeeButtonView)?.titleText == "Add" }
        (add as? UIControl)?.sendActions(for: .touchUpInside)
    }

    /// Sends the payloads of samples/cards/android/src/Feed.kt: deltas for `edit` and `reorder`, the list for `bulk`.
    func apply(_ update: CardsUpdate) throws {
        let input: PerigeeData
        switch update.kind {
        case .edit:
            input = .object([
                "op": .string("edit"), "seq": .number(Double(update.tick)), "card": Self.data(update.card),
            ])
        case .reorder:
            input = .object([
                "op": .string("reorder"), "seq": .number(Double(update.tick)),
                "from": .number(Double(update.cards.count)), "to": .number(1),
            ])
        case .bulk:
            input = .object(["cards": .array(update.cards.map(Self.data))])
        }
        guard let host = cardsVC.host, host.problem == nil, host.mount != nil else { throw HostError.notMounted }
        try host.updateInput(input)
    }

    private static func data(_ card: CardItem) -> PerigeeData {
        .object(["id": .number(Double(card.id)), "title": .string(card.title), "body": .string(card.body)])
    }

    private func indexRows(in scroll: UIScrollView) {
        let ids = Dictionary(uniqueKeysWithValues: original.map { ($0.title, $0.id) })
        func visit(_ view: UIView) {
            let texts = view.subviews.filter { $0 is PerigeeTextView }
            if texts.count == 2, let id = texts[0].accessibilityLabel.flatMap({ ids[$0] }) {
                rows[id] = Row(view: view, body: texts[1])
            } else {
                view.subviews.forEach(visit)
            }
        }
        visit(scroll)
    }

    private static func first(in view: UIView, where matches: (UIView) -> Bool) -> UIView? {
        if matches(view) { return view }
        for child in view.subviews {
            if let found = first(in: child, where: matches) { return found }
        }
        return nil
    }
}

final class BenchSceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let windowScene = scene as? UIWindowScene,
              let app = UIApplication.shared.delegate as? BenchAppDelegate
        else { return }
        let window = UIWindow(windowScene: windowScene)
        window.rootViewController = PerigeeBenchViewController(
            nativeHost: app.nativeHost, entryMono: app.entryMono, entryEpoch: app.entryEpoch
        )
        window.makeKeyAndVisible()
        self.window = window
    }
}

/// Sets up the native host as samples/cards/ios/Sources/AppDelegate.swift does.
@main
final class BenchAppDelegate: UIResponder, UIApplicationDelegate {
    let entryMono: CFTimeInterval = CACurrentMediaTime()
    let entryEpoch: Double = ProcessClock.realtimeSeconds()
    private let eventDispatcher = BackgroundEventDispatcher(label: "dev.perigee.bench.native-events")
    private(set) var nativeHost: UIKitNativeHost?

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        if let integration = try? NativeIntegrationHost.create(platform: "ios", dispatcher: eventDispatcher) {
            nativeHost = UIKitNativeHost(host: integration)
            nativeHost?.applicationDidFinishLaunching()
        }
        return true
    }

    func application(
        _ application: UIApplication,
        configurationForConnecting connectingSceneSession: UISceneSession,
        options: UIScene.ConnectionOptions
    ) -> UISceneConfiguration {
        let config = UISceneConfiguration(name: "Default", sessionRole: connectingSceneSession.role)
        config.delegateClass = BenchSceneDelegate.self
        return config
    }
}
