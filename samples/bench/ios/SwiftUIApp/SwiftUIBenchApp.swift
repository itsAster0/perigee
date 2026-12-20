import Observation
import QuartzCore
import SwiftUI
import UIKit

private enum BenchSwiftUIColors {
    static let background = Color(
        uiColor: UIColor { traits in
            traits.userInterfaceStyle == .dark
                ? UIColor(red: 0x14 / 255.0, green: 0x12 / 255.0, blue: 0x18 / 255.0, alpha: 1.0)
                : UIColor.white
        }
    )

    static let cardSurface = Color(
        uiColor: UIColor { traits in
            traits.userInterfaceStyle == .dark
                ? UIColor(red: 0x2B / 255.0, green: 0x29 / 255.0, blue: 0x30 / 255.0, alpha: 1.0)
                : UIColor(red: 0xEC / 255.0, green: 0xE6 / 255.0, blue: 0xF0 / 255.0, alpha: 1.0)
        }
    )
}

@MainActor
@Observable
final class SwiftUICardsStore: BenchHostAdapter {
    var cards: [CardItem]
    var count: Int = 0
    var selectedId: Int? = nil

    @ObservationIgnored private var workload: CardsWorkloadEngine
    @ObservationIgnored private var driver: BenchDriver?
    @ObservationIgnored private weak var cachedScrollView: UIScrollView?
    @ObservationIgnored private(set) var renderedCount: Int = 0

    func markRenderedCount(_ value: Int) {
        renderedCount = value
    }

    init(entryMono: CFTimeInterval, entryEpoch: Double) {
        let initial = CardsDataLoader.loadFromBundle()
        self.cards = initial
        self.workload = CardsWorkloadEngine(original: initial)
        self.driver = BenchDriver(host: self, entryMono: entryMono, entryEpoch: entryEpoch)
    }

    func startBenchIfNeeded() {
        driver?.startIfNeeded()
    }

    func incrementCount() {
        count += 1
    }

    func clearSelection() {
        selectedId = nil
    }

    func selectCard(_ id: Int) {
        selectedId = id
    }

    // MARK: - BenchHostAdapter

    var targetName: String { "swiftui" }
    var cardCount: Int { cards.count }
    var currentCount: Int { count }

    func findScrollView() -> UIScrollView? {
        if let cached = cachedScrollView, cached.window != nil, cached.contentSize.height > cached.bounds.height {
            return cached
        }
        for scene in UIApplication.shared.connectedScenes {
            guard let windowScene = scene as? UIWindowScene else { continue }
            for window in windowScene.windows where !window.isHidden {
                if let found = Self.locateScrollView(in: window) {
                    cachedScrollView = found
                    return found
                }
            }
        }
        return nil
    }

    private static func locateScrollView(in view: UIView) -> UIScrollView? {
        if let sv = view as? UIScrollView, sv.bounds.height > 100, sv.contentSize.height > sv.bounds.height * 2.0 {
            return sv
        }
        for sub in view.subviews {
            if let found = locateScrollView(in: sub) {
                return found
            }
        }
        return nil
    }

    func triggerAddAction() {
        incrementCount()
    }

    func applyUpdate(_ kind: BenchUpdateKind) {
        var next = cards
        _ = workload.apply(kind, to: &next)
        cards = next
    }
}

private struct SwiftUICardRow: View, Equatable {
    let card: CardItem
    let onTap: () -> Void

    nonisolated static func == (lhs: SwiftUICardRow, rhs: SwiftUICardRow) -> Bool {
        lhs.card == rhs.card
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(card.title)
                .font(.system(size: 16, weight: .medium))
                .tracking(0.15)
                .foregroundStyle(Color(uiColor: .label))
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(card.body)
                .font(.system(size: 14, weight: .regular))
                .foregroundStyle(Color(uiColor: .label))
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(BenchSwiftUIColors.cardSurface)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .onTapGesture(perform: onTap)
    }
}

private struct CardsSwiftUIScreen: View {
    let store: SwiftUICardsStore

    var body: some View {
        let _ = store.markRenderedCount(store.count)
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                Text(store.selectedId.map { "Card \($0)" } ?? "Cards")
                    .font(.system(size: 22, weight: .semibold))
                    .foregroundStyle(Color(uiColor: .label))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
                Text("Count: \(store.count)")
                    .font(.system(size: 14, weight: .regular))
                    .foregroundStyle(Color(uiColor: .label))
                    .fixedSize()
                Button("Add") {
                    store.incrementCount()
                }
                .buttonStyle(.borderedProminent)
                .frame(minHeight: 44)
                Button("Clear") {
                    store.clearSelection()
                }
                .buttonStyle(.borderedProminent)
                .frame(minHeight: 44)
            }

            // Eager VStack inside ScrollView (matched to UIKit UIStackView and docs/benchmarks.md).
            ScrollView(.vertical) {
                VStack(spacing: 8) {
                    ForEach(store.cards) { card in
                        SwiftUICardRow(card: card) {
                            store.selectCard(card.id)
                        }
                        .equatable()
                    }
                }
                .frame(maxWidth: .infinity)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(BenchSwiftUIColors.background.ignoresSafeArea())
        .onAppear {
            store.startBenchIfNeeded()
        }
    }
}

@main
struct CardsBenchSwiftUIApp: App {
    @State private var store: SwiftUICardsStore

    init() {
        let entryMono = CACurrentMediaTime()
        let entryEpoch = ProcessClock.realtimeSeconds()
        let created = SwiftUICardsStore(entryMono: entryMono, entryEpoch: entryEpoch)
        _store = State(initialValue: created)
        DispatchQueue.main.async {
            created.startBenchIfNeeded()
        }
    }

    var body: some Scene {
        WindowGroup {
            CardsSwiftUIScreen(store: store)
        }
    }
}
