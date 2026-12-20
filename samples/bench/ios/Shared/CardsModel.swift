import Foundation

struct CardItem: Identifiable, Equatable, Codable, Sendable {
    let id: Int
    let title: String
    var body: String
}

enum BenchUpdateKind: String, Codable, Sendable {
    case edit
    case reorder
    case bulk
}

/// One planned change. The driver plans it before the clock starts; a host only has to show it.
struct CardsUpdate {
    let kind: BenchUpdateKind
    let tick: Int
    /// The card that was edited or moved. Bulk names the first card.
    let cardId: Int
    /// The whole list after the change.
    let cards: [CardItem]

    var card: CardItem { cards.first { $0.id == cardId }! }
}

enum CardsDataLoader {
    static func loadFromBundle() -> [CardItem] {
        guard let url = Bundle.main.url(forResource: "cards", withExtension: "json"),
              let data = try? Data(contentsOf: url),
              let decoded = try? JSONDecoder().decode([CardItem].self, from: data)
        else {
            fatalError("Missing or invalid bundled cards.json")
        }
        return decoded
    }
}

/// Workload semantics from docs/benchmarks.md. Every target replays the same sequence.
struct CardsWorkload {
    private let original: [CardItem]
    private var cards: [CardItem]
    private var tick = 0

    init(original: [CardItem]) {
        self.original = original
        self.cards = original
    }

    mutating func next(_ kind: BenchUpdateKind) -> CardsUpdate {
        tick += 1
        let cardId: Int
        switch kind {
        case .edit:
            cardId = (tick * 37) % original.count + 1
            let index = cards.firstIndex { $0.id == cardId }!
            cards[index].body = "\(original[cardId - 1].body) Update \(tick)."
        case .reorder:
            let moved = cards.removeLast()
            cards.insert(moved, at: 0)
            cardId = moved.id
        case .bulk:
            for index in cards.indices {
                cards[index].body = "\(original[cards[index].id - 1].body) Update \(tick)."
            }
            cardId = cards[0].id
        }
        return CardsUpdate(kind: kind, tick: tick, cardId: cardId, cards: cards)
    }
}
