import Foundation

struct CardItem: Identifiable, Equatable, Decodable, Sendable {
    let id: Int
    let title: String
    var body: String
}

enum BenchUpdateKind: String, Sendable {
    case edit
    case reorder
    case bulk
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

/// Shared workload semantics matching docs/benchmarks.md and samples/cards-reference.
struct CardsWorkloadEngine {
    let original: [CardItem]
    private(set) var tick: Int = 0

    init(original: [CardItem]) {
        self.original = original
    }

    mutating func apply(_ kind: BenchUpdateKind, to cards: inout [CardItem]) -> (affectedIndices: [Int], movedFromTo: (Int, Int)?) {
        tick += 1
        switch kind {
        case .edit:
            let id = (tick * 37) % original.count + 1
            guard let index = cards.firstIndex(where: { $0.id == id }) else {
                return ([], nil)
            }
            cards[index].body = "\(original[id - 1].body) Update \(tick)."
            return ([index], nil)
        case .reorder:
            guard cards.count >= 2 else { return ([], nil) }
            let lastIndex = cards.count - 1
            let moved = cards.remove(at: lastIndex)
            cards.insert(moved, at: 0)
            return ([0], (lastIndex, 0))
        case .bulk:
            for i in cards.indices {
                let id = cards[i].id
                cards[i].body = "\(original[id - 1].body) Update \(tick)."
            }
            return (Array(cards.indices), nil)
        }
    }
}
