import QuartzCore
import UIKit

private enum BenchColors {
    static let background = UIColor { traits in
        traits.userInterfaceStyle == .dark
            ? UIColor(red: 0x14 / 255.0, green: 0x12 / 255.0, blue: 0x18 / 255.0, alpha: 1.0)
            : UIColor.white
    }

    static let cardSurface = UIColor { traits in
        traits.userInterfaceStyle == .dark
            ? UIColor(red: 0x2B / 255.0, green: 0x29 / 255.0, blue: 0x30 / 255.0, alpha: 1.0)
            : UIColor(red: 0xEC / 255.0, green: 0xE6 / 255.0, blue: 0xF0 / 255.0, alpha: 1.0)
    }
}

private final class CardRowView: UIControl {
    let cardId: Int
    private let titleLabel = UILabel()
    private let bodyLabel = UILabel()
    private let onTap: (Int) -> Void

    init(card: CardItem, onTap: @escaping (Int) -> Void) {
        self.cardId = card.id
        self.onTap = onTap
        super.init(frame: .zero)

        backgroundColor = BenchColors.cardSurface
        layer.cornerRadius = 12
        clipsToBounds = true
        isAccessibilityElement = true
        accessibilityTraits = .button

        titleLabel.font = UIFont.systemFont(ofSize: 16, weight: .medium)
        titleLabel.textColor = .label
        titleLabel.numberOfLines = 0
        titleLabel.setContentCompressionResistancePriority(.required, for: .vertical)

        bodyLabel.font = UIFont.systemFont(ofSize: 14, weight: .regular)
        bodyLabel.textColor = .label
        bodyLabel.numberOfLines = 0
        bodyLabel.setContentCompressionResistancePriority(.required, for: .vertical)

        let stack = UIStackView(arrangedSubviews: [titleLabel, bodyLabel])
        stack.axis = .vertical
        stack.spacing = 4
        stack.isUserInteractionEnabled = false
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)

        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: topAnchor, constant: 12),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            stack.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -12),
        ])

        addTarget(self, action: #selector(handleTap), for: .touchUpInside)
        configure(card)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private var lastTitle: String?

    func configure(_ card: CardItem) {
        if lastTitle != card.title {
            lastTitle = card.title
            titleLabel.attributedText = NSAttributedString(
                string: card.title,
                attributes: [
                    .font: UIFont.systemFont(ofSize: 16, weight: .medium),
                    .foregroundColor: UIColor.label,
                    .kern: 0.15,
                ]
            )
        }
        if bodyLabel.text != card.body {
            bodyLabel.text = card.body
        }
        accessibilityLabel = "\(card.title). \(card.body)"
    }

    @objc private func handleTap() {
        onTap(cardId)
    }
}

final class UIKitCardsViewController: UIViewController, BenchHostAdapter {
    private var cards: [CardItem]
    private var workload: CardsWorkloadEngine
    private var count: Int = 0
    private var selectedId: Int? = nil

    private let titleLabel = UILabel()
    private let countLabel = UILabel()
    private let addButton = UIButton(type: .system)
    private let clearButton = UIButton(type: .system)
    private let scrollView = UIScrollView()
    private let listStack = UIStackView()
    private var rowViews: [CardRowView] = []

    private var driver: BenchDriver?
    private let entryMono: CFTimeInterval
    private let entryEpoch: Double

    init(entryMono: CFTimeInterval, entryEpoch: Double) {
        self.entryMono = entryMono
        self.entryEpoch = entryEpoch
        let initial = CardsDataLoader.loadFromBundle()
        self.cards = initial
        self.workload = CardsWorkloadEngine(original: initial)
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = BenchColors.background

        titleLabel.text = "Cards"
        titleLabel.font = UIFont.systemFont(ofSize: 22, weight: .semibold)
        titleLabel.textColor = .label
        titleLabel.accessibilityTraits = .header
        titleLabel.setContentHuggingPriority(.defaultLow, for: .horizontal)

        countLabel.text = "Count: 0"
        countLabel.font = UIFont.systemFont(ofSize: 14, weight: .regular)
        countLabel.textColor = .label
        countLabel.setContentCompressionResistancePriority(.required, for: .horizontal)

        var addConfig = UIButton.Configuration.filled()
        addConfig.title = "Add"
        addConfig.contentInsets = NSDirectionalEdgeInsets(top: 10, leading: 14, bottom: 10, trailing: 14)
        addButton.configuration = addConfig
        addButton.addTarget(self, action: #selector(handleAdd), for: .touchUpInside)

        var clearConfig = UIButton.Configuration.filled()
        clearConfig.title = "Clear"
        clearConfig.contentInsets = NSDirectionalEdgeInsets(top: 10, leading: 14, bottom: 10, trailing: 14)
        clearButton.configuration = clearConfig
        clearButton.addTarget(self, action: #selector(handleClear), for: .touchUpInside)

        let header = UIStackView(arrangedSubviews: [titleLabel, countLabel, addButton, clearButton])
        header.axis = .horizontal
        header.alignment = .center
        header.spacing = 8
        header.translatesAutoresizingMaskIntoConstraints = false

        scrollView.translatesAutoresizingMaskIntoConstraints = false
        scrollView.alwaysBounceVertical = true

        listStack.axis = .vertical
        listStack.spacing = 8
        listStack.alignment = .fill
        listStack.translatesAutoresizingMaskIntoConstraints = false
        scrollView.addSubview(listStack)

        view.addSubview(header)
        view.addSubview(scrollView)

        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            addButton.heightAnchor.constraint(greaterThanOrEqualToConstant: 44),
            clearButton.heightAnchor.constraint(greaterThanOrEqualToConstant: 44),

            header.topAnchor.constraint(equalTo: safe.topAnchor, constant: 16),
            header.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 16),
            header.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -16),

            scrollView.topAnchor.constraint(equalTo: header.bottomAnchor, constant: 8),
            scrollView.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 16),
            scrollView.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -16),
            scrollView.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -16),

            listStack.topAnchor.constraint(equalTo: scrollView.contentLayoutGuide.topAnchor),
            listStack.leadingAnchor.constraint(equalTo: scrollView.contentLayoutGuide.leadingAnchor),
            listStack.trailingAnchor.constraint(equalTo: scrollView.contentLayoutGuide.trailingAnchor),
            listStack.bottomAnchor.constraint(equalTo: scrollView.contentLayoutGuide.bottomAnchor),
            listStack.widthAnchor.constraint(equalTo: scrollView.frameLayoutGuide.widthAnchor),
        ])

        // Eagerly materialize all 200 cards in the scroll container (matched to SwiftUI VStack).
        rowViews.reserveCapacity(cards.count)
        for card in cards {
            let row = CardRowView(card: card) { [weak self] id in
                self?.selectCard(id)
            }
            rowViews.append(row)
            listStack.addArrangedSubview(row)
        }

        driver = BenchDriver(host: self, entryMono: entryMono, entryEpoch: entryEpoch)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        driver?.startIfNeeded()
    }

    private func selectCard(_ id: Int) {
        selectedId = id
        titleLabel.text = "Card \(id)"
    }

    @objc private func handleAdd() {
        count += 1
        countLabel.text = "Count: \(count)"
    }

    @objc private func handleClear() {
        selectedId = nil
        titleLabel.text = "Cards"
    }

    // MARK: - BenchHostAdapter

    var targetName: String { "uikit" }
    var cardCount: Int { cards.count }
    var currentCount: Int { count }
    var renderedCount: Int { countLabel.text == "Count: \(count)" ? count : 0 }

    func findScrollView() -> UIScrollView? {
        scrollView
    }

    func triggerAddAction() {
        addButton.sendActions(for: .touchUpInside)
    }

    func applyUpdate(_ kind: BenchUpdateKind) {
        let (affected, moved) = workload.apply(kind, to: &cards)
        if let (fromIdx, toIdx) = moved {
            let viewToMove = rowViews.remove(at: fromIdx)
            rowViews.insert(viewToMove, at: toIdx)
            listStack.removeArrangedSubview(viewToMove)
            listStack.insertArrangedSubview(viewToMove, at: toIdx)
        } else {
            for idx in affected {
                rowViews[idx].configure(cards[idx])
            }
        }
        view.layoutIfNeeded()
    }
}

final class BenchSceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let windowScene = scene as? UIWindowScene else { return }
        let appDelegate = UIApplication.shared.delegate as? BenchAppDelegate
        let entryMono = appDelegate?.entryMono ?? CACurrentMediaTime()
        let entryEpoch = appDelegate?.entryEpoch ?? ProcessClock.realtimeSeconds()

        let win = UIWindow(windowScene: windowScene)
        win.rootViewController = UIKitCardsViewController(entryMono: entryMono, entryEpoch: entryEpoch)
        win.makeKeyAndVisible()
        self.window = win
    }
}

@main
final class BenchAppDelegate: UIResponder, UIApplicationDelegate {
    let entryMono: CFTimeInterval = CACurrentMediaTime()
    let entryEpoch: Double = ProcessClock.realtimeSeconds()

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
