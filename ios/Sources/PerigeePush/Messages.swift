import Foundation
import PerigeeNotifications

public struct PushMessage: Codable, Equatable, Sendable {
    /// iOS doesn't tell an app the ID of a message, so this one is new.
    public let id: String
    public let title: String?
    public let body: String?
    public let data: [String: String]
    public let atMs: Int64

    init(id: String, title: String?, body: String?, data: [String: String], atMs: Int64) {
        self.id = id
        self.title = title
        self.body = body
        self.data = data
        self.atMs = atMs
    }

    init(_ info: [AnyHashable: Any], nowMs: Int64) {
        let alert = (info["aps"] as? [String: Any])?["alert"]
        let parts = alert as? [String: Any]
        self.init(id: UUID().uuidString, title: parts?["title"] as? String,
                  body: parts?["body"] as? String ?? alert as? String, data: Self.data(info), atMs: nowMs)
    }

    /// Everything but Apple's part. A value that is no text stays JSON.
    static func data(_ info: [AnyHashable: Any]) -> [String: String] {
        var data: [String: String] = [:]
        for case let (key as String, value) in info where key != "aps" {
            if let text = value as? String {
                data[key] = text
            } else if let json = try? JSONSerialization.data(withJSONObject: value, options: [.fragmentsAllowed, .sortedKeys]) {
                data[key] = String(decoding: json, as: UTF8.self)
            }
        }
        return data
    }
}

/// Orders arrivals, drains and wakes under one lock. The listener must only queue.
final class MessageLog: @unchecked Sendable {
    static let limit = 64
    private let lock = NSLock()
    private let file: URL
    private var listener: (@Sendable (Int) -> Bool)?

    init(_ file: URL) { self.file = file }

    private func read() -> [PushMessage] {
        guard let saved = try? Data(contentsOf: file) else { return [] }
        return (try? JSONDecoder().decode([PushMessage].self, from: saved)) ?? []
    }

    private func write(_ messages: [PushMessage]) throws {
        var folder = file.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try folder.setResourceValues(values)
        try JSONEncoder().encode(messages).write(to: file, options: .atomic)
    }

    /// When full, the oldest message makes room. Returns whether the listener of a visible app heard it.
    func add(_ message: PushMessage, visible: Bool) throws -> Bool {
        try lock.withLock {
            let all = Array((read() + [message]).suffix(Self.limit))
            try write(all)
            return visible && listener?(all.count) == true
        }
    }

    /// Clears before it returns, so no message is handed out twice.
    func drain() throws -> [PushMessage] {
        try lock.withLock {
            let all = read()
            if !all.isEmpty { try write([]) }
            return all
        }
    }

    func watch(_ listener: @escaping @Sendable (Int) -> Bool) {
        lock.withLock {
            self.listener = listener
            let waiting = read().count
            if waiting > 0 { _ = listener(waiting) }
        }
    }
}

/// Accepts a tap once. The delegate and the scene connection may both report it.
struct PushTaps {
    let store: UserDefaults
    private static let lock = NSLock()

    func opening(id: String, sentAtMs: Int64, info: [AnyHashable: Any], nowMs: Int64) -> Opening? {
        let key = "\(id) \(sentAtMs)"
        let first = Self.lock.withLock {
            let seen = store.stringArray(forKey: "dev.perigee.push.opened") ?? []
            guard !seen.contains(key) else { return false }
            store.set(Array((seen + [key]).suffix(16)), forKey: "dev.perigee.push.opened")
            return true
        }
        guard first else { return nil }
        var params = PushMessage.data(info)
        let route = params.removeValue(forKey: "route").flatMap { route in
            (1...128).contains(route.utf8.count) && !route.unicodeScalars.contains { $0.properties.generalCategory == .control }
                ? route : nil
        }
        return Opening(id: id, push: true, action: nil, route: route, params: params, atMs: nowMs)
    }
}
