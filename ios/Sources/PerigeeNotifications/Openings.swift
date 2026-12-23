import Foundation

/// What the user opened the app with: the body or a route button of a notification.
public struct Opening: Equatable, Sendable {
    /// The ID it was posted with, or the request ID of a push.
    public let id: String
    public let push: Bool
    public let action: String?
    public let route: String?
    public let params: [String: String]
    public let atMs: Int64

    public init(id: String, push: Bool, action: String?, route: String?, params: [String: String], atMs: Int64) {
        self.id = id
        self.push = push
        self.action = action
        self.route = route
        self.params = params
        self.atMs = atMs
    }
}

/// Keeps the latest tap until a listener takes it. The listener must only queue.
final class Openings: @unchecked Sendable {
    static let shared = Openings()
    private let lock = NSLock()
    private var waiting: Opening?
    private var listener: (@Sendable (Opening) -> Bool)?

    func add(_ opening: Opening) {
        lock.withLock { waiting = listener?(opening) == true ? nil : opening }
    }

    func watch(_ listener: @escaping @Sendable (Opening) -> Bool) {
        lock.withLock {
            self.listener = listener
            if let opening = waiting, listener(opening) { waiting = nil }
        }
    }
}
