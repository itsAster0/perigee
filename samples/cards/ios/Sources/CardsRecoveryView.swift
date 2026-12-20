import PerigeeUIKit
import UIKit

/// Plain UIKit failure screen independent of the Perigee engine, plugins, and theme.
final class CardsRecoveryView: UIView {
    let headingLabel = UILabel()
    let codeLabel = UILabel()
    let retryButton: UIButton?
    let closeButton = UIButton(type: .system)

    private let onRetry: (() -> Void)?
    private let onClose: () -> Void

    var primaryFocusTarget: UIView { retryButton ?? closeButton }

    init(problem: SurfaceProblem, onRetry: (() -> Void)?, onClose: @escaping () -> Void) {
        self.onRetry = onRetry
        self.onClose = onClose
        self.retryButton = onRetry != nil ? UIButton(type: .system) : nil
        super.init(frame: .zero)
        configure(problem: problem)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private func configure(problem: SurfaceProblem) {
        backgroundColor = .systemBackground
        accessibilityViewIsModal = true
        focusGroupIdentifier = "dev.perigee.cards.recovery"

        let stack = UIStackView()
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 16
        stack.translatesAutoresizingMaskIntoConstraints = false

        headingLabel.text = "This screen can't be shown right now."
        headingLabel.font = .preferredFont(forTextStyle: .headline)
        headingLabel.adjustsFontForContentSizeCategory = true
        headingLabel.textColor = .label
        headingLabel.textAlignment = .center
        headingLabel.numberOfLines = 0
        headingLabel.isAccessibilityElement = true
        headingLabel.accessibilityTraits = [.header]
        headingLabel.accessibilityIdentifier = "perigee.recovery.heading"
        stack.addArrangedSubview(headingLabel)

        codeLabel.text = "Code: \(problem.code)"
        codeLabel.font = .preferredFont(forTextStyle: .subheadline)
        codeLabel.adjustsFontForContentSizeCategory = true
        codeLabel.textColor = .secondaryLabel
        codeLabel.textAlignment = .center
        codeLabel.numberOfLines = 0
        codeLabel.isAccessibilityElement = true
        codeLabel.accessibilityIdentifier = "perigee.recovery.code"
        stack.addArrangedSubview(codeLabel)

        let actions = UIStackView()
        actions.axis = .horizontal
        actions.alignment = .center
        actions.spacing = 12

        if let retryButton {
            var config = UIButton.Configuration.filled()
            config.title = "Try again"
            retryButton.configuration = config
            retryButton.accessibilityLabel = "Try again"
            retryButton.accessibilityIdentifier = "perigee.recovery.retry"
            retryButton.addTarget(self, action: #selector(handleRetry), for: .touchUpInside)
            actions.addArrangedSubview(retryButton)
        }

        var closeConfig = retryButton == nil ? UIButton.Configuration.filled() : UIButton.Configuration.bordered()
        closeConfig.title = "Close"
        closeButton.configuration = closeConfig
        closeButton.accessibilityLabel = "Close"
        closeButton.accessibilityIdentifier = "perigee.recovery.close"
        closeButton.addTarget(self, action: #selector(handleClose), for: .touchUpInside)
        actions.addArrangedSubview(closeButton)

        stack.addArrangedSubview(actions)
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: safeAreaLayoutGuide.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: safeAreaLayoutGuide.centerYAnchor),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: safeAreaLayoutGuide.leadingAnchor, constant: 24),
            stack.trailingAnchor.constraint(lessThanOrEqualTo: safeAreaLayoutGuide.trailingAnchor, constant: -24),
        ])
    }

    @objc private func handleRetry() { onRetry?() }
    @objc private func handleClose() { onClose() }
}

/// Plain UIKit destination shown after exiting the root Cards screen on single-scene devices.
final class CardsExitedViewController: UIViewController {
    let headingLabel = UILabel()
    let reopenButton = UIButton(type: .system)
    private let onReopen: () -> Void

    override var preferredFocusEnvironments: [UIFocusEnvironment] { [reopenButton] }

    init(onReopen: @escaping () -> Void) {
        self.onReopen = onReopen
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func viewDidLoad() {
        super.viewDidLoad()
        title = "Perigee Cards"
        view.backgroundColor = .systemBackground

        let stack = UIStackView()
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 16
        stack.translatesAutoresizingMaskIntoConstraints = false

        headingLabel.text = "Perigee Cards closed."
        headingLabel.font = .preferredFont(forTextStyle: .headline)
        headingLabel.adjustsFontForContentSizeCategory = true
        headingLabel.textColor = .label
        headingLabel.textAlignment = .center
        headingLabel.numberOfLines = 0
        headingLabel.isAccessibilityElement = true
        headingLabel.accessibilityTraits = [.header]
        headingLabel.accessibilityIdentifier = "perigee.exit.heading"
        stack.addArrangedSubview(headingLabel)

        var config = UIButton.Configuration.filled()
        config.title = "Open Cards"
        reopenButton.configuration = config
        reopenButton.accessibilityLabel = "Open Cards"
        reopenButton.accessibilityIdentifier = "perigee.exit.reopen"
        reopenButton.addTarget(self, action: #selector(handleReopen), for: .touchUpInside)
        stack.addArrangedSubview(reopenButton)

        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerYAnchor),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 24),
            stack.trailingAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -24),
        ])
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        setNeedsFocusUpdate()
        UIAccessibility.post(notification: .screenChanged, argument: headingLabel)
    }

    @objc private func handleReopen() { onReopen() }
}
