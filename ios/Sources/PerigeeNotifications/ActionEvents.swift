import Foundation

/// One press of an event button.
public struct ActionEvent: Equatable, Sendable {
    public let id: String
    public let action: String
    public let params: [String: String]
    public let atMs: Int64

    public init(id: String, action: String, params: [String: String], atMs: Int64) {
        self.id = id
        self.action = action
        self.params = params
        self.atMs = atMs
    }

    fileprivate init?(_ saved: [String: Any]) {
        guard let id = saved["id"] as? String, let action = saved["action"] as? String,
              let params = saved["params"] as? [String: String], let atMs = saved["at_ms"] as? Int64
        else { return nil }
        self.init(id: id, action: action, params: params, atMs: atMs)
    }

    fileprivate var saved: [String: Any] {
        ["id": id, "action": action, "params": params, "at_ms": atMs]
    }
}

/// Orders presses, drains and wakes under one lock. The listener must only queue.
final class EventLog: @unchecked Sendable {
    static let shared = EventLog(.standard)
    static let limit = 64
    private let lock = NSLock()
    private let store: UserDefaults
    private var listener: (@Sendable (Int) -> Void)?

    init(_ store: UserDefaults) { self.store = store }

    private var events: [ActionEvent] {
        get { (store.array(forKey: prefix + "events") as? [[String: Any]] ?? []).compactMap(ActionEvent.init) }
        set { store.set(newValue.map(\.saved), forKey: prefix + "events") }
    }

    /// iOS retires a notification with its press, so a repeated token is a repeated callback.
    /// When full, the oldest press makes room.
    @discardableResult
    func press(_ event: ActionEvent, token: String) -> Bool {
        lock.withLock {
            let seen = store.stringArray(forKey: prefix + "pressed") ?? []
            guard !seen.contains(token) else { return false }
            store.set(Array((seen + [token]).suffix(Self.limit)), forKey: prefix + "pressed")
            let all = Array((events + [event]).suffix(Self.limit))
            events = all
            listener?(all.count)
            return true
        }
    }

    /// Clears before it returns, so no press is handed out twice.
    func drain() -> [ActionEvent] {
        lock.withLock {
            let all = events
            if !all.isEmpty { events = [] }
            return all
        }
    }

    func watch(_ listener: @escaping @Sendable (Int) -> Void) {
        lock.withLock {
            self.listener = listener
            listener(events.count)
        }
    }
}
