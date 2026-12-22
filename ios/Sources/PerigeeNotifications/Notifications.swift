import Foundation
import PerigeeAPI
import UserNotifications

private let prefix = "dev.perigee.notifications."

final class TapLedger {
    private static let lock = NSLock()
    private let store: UserDefaults
    init(_ store: UserDefaults) { self.store = store }

    private func update(_ body: (inout [String: String]) -> Bool) -> Bool {
        Self.lock.withLock {
            var tokens = store.dictionary(forKey: prefix) as? [String: String] ?? [:]
            guard body(&tokens) else { return false }
            store.set(tokens, forKey: prefix)
            return true
        }
    }

    @discardableResult
    func set(_ id: String, token: String?) -> Bool {
        update {
            $0[id] = token
            return $0.count <= 48
        }
    }

    func take(_ id: String, token: String) -> Bool {
        update {
            guard $0[id] == token else { return false }
            $0[id] = nil
            return true
        }
    }
}

private enum NotificationError: Error { case unavailable }

/// Platform calls wait on a Perigee worker only. Delegate callbacks never wait for that worker.
public final class LocalNotifications: @unchecked Sendable {
    private let center = UNUserNotificationCenter.current()
    private let ledger = TapLedger(.standard)
    private let writes = NSLock()
    public init() {}

    private final class Answer<T>: @unchecked Sendable {
        var result: T?
        let ready = DispatchSemaphore(value: 0)
    }

    private func wait<T>(_ work: (@escaping @Sendable (T) -> Void) -> Void) throws -> T {
        guard !Thread.isMainThread else { throw NotificationError.unavailable }
        let answer = Answer<T>()
        work {
            answer.result = $0
            answer.ready.signal()
        }
        guard answer.ready.wait(timeout: .now() + 15) == .success,
              let result = answer.result else { throw NotificationError.unavailable }
        return result
    }

    public func permission(prompt: Bool) throws -> String {
        if prompt {
            let success: Bool = try wait { done in
                center.requestAuthorization(options: [.alert, .sound]) { _, error in done(error == nil) }
            }
            guard success else { throw NotificationError.unavailable }
        }
        return try wait { done in
            center.getNotificationSettings { settings in
                switch settings.authorizationStatus {
                case .authorized, .provisional, .ephemeral: done("granted")
                case .notDetermined: done("undetermined")
                default: done("denied")
                }
            }
        }
    }

    public func post(id: String, title: String, body: String, atMs: Int64,
                     route: String, params: [String: String]) throws -> Bool {
        guard try permission(prompt: false) == "granted" else { return false }
        return try writes.withLock {
            let token = UUID().uuidString
            guard ledger.set(id, token: token) else { return false }
            let content = UNMutableNotificationContent()
            content.title = title
            content.body = body
            content.sound = .default
            content.userInfo = ["token": token, "route": route, "params": params]
            let delay = Double(atMs) / 1000 - Date().timeIntervalSince1970
            let trigger = delay > 0 ? UNTimeIntervalNotificationTrigger(timeInterval: max(1, delay), repeats: false) : nil
            let request = UNNotificationRequest(identifier: prefix + id, content: content, trigger: trigger)
            center.removeDeliveredNotifications(withIdentifiers: [request.identifier])
            let posted: Bool = try wait { done in center.add(request) { done($0 == nil) } }
            if !posted { ledger.set(id, token: nil) }
            return posted
        }
    }

    public func cancel(id: String) -> Bool {
        writes.withLock {
            center.removePendingNotificationRequests(withIdentifiers: [prefix + id])
            center.removeDeliveredNotifications(withIdentifiers: [prefix + id])
            return ledger.set(id, token: nil)
        }
    }

    @discardableResult
    public func tap(_ response: UNNotificationResponse, enqueue: (String, [String: String]) -> Void) -> Bool {
        let request = response.notification.request
        let info = request.content.userInfo
        guard response.actionIdentifier == UNNotificationDefaultActionIdentifier,
              request.identifier.hasPrefix(prefix),
              let route = info["route"] as? String, !route.isEmpty,
              let params = info["params"] as? [String: String],
              let token = info["token"] as? String,
              ledger.take(String(request.identifier.dropFirst(prefix.count)), token: token)
        else { return false }
        enqueue(route, params)
        return true
    }
}

public extension LocalNotifications {
    /// The host buffers a cold tap until its deep-link consumer attaches.
    @discardableResult
    func tap(_ response: UNNotificationResponse, host: NativeIntegrationHost) -> EventDispatchResult? {
        var result: EventDispatchResult?
        tap(response) { route, params in
            result = host.dispatchEvent(NativeEvent(
                channel: "@perigee/notifications/tap",
                payload: .record(["route": .string(route), "params": .record(params.mapValues(NativeValue.string))]),
                expiresAtMs: Int64(Date().timeIntervalSince1970 * 1000) + 300_000
            ))
        }
        return result
    }
}
