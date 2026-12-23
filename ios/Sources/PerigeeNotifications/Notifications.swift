import Foundation
import PerigeeAPI
import UserNotifications

let prefix = "dev.perigee.notifications."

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

public enum NotificationError: Error {
    case unavailable
    /// iOS can't do it.
    case unsupported
}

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

    /// Adds the buttons of one notification to the categories that the app registered.
    private func register(_ category: UNNotificationCategory) throws {
        func current() throws -> Set<UNNotificationCategory> {
            try wait { done in center.getNotificationCategories { done($0) } }
        }
        let others = try current().filter { $0.identifier != category.identifier }
        center.setNotificationCategories(others.union([category]))
        // Setting them is asynchronous. This answer comes after it.
        _ = try current()
    }

    public func post(_ notice: Notice) throws -> Bool {
        guard try permission(prompt: false) == "granted" else { return false }
        return try writes.withLock {
            let name = prefix + notice.id
            let quiet = try notice.onlyAlertOnce && wait { done in
                center.getDeliveredNotifications { shown in done(shown.contains { $0.request.identifier == name }) }
            }
            if !notice.actions.isEmpty { try register(notice.category) }
            let token = UUID().uuidString
            guard ledger.set(notice.id, token: token) else { return false }
            let delay = Double(notice.atMs) / 1000 - Date().timeIntervalSince1970
            let trigger = delay > 0 ? UNTimeIntervalNotificationTrigger(timeInterval: max(1, delay), repeats: false) : nil
            let content = notice.content(token: token, quiet: quiet && trigger == nil)
            let request = UNNotificationRequest(identifier: name, content: content, trigger: trigger)
            center.removeDeliveredNotifications(withIdentifiers: [name])
            let posted: Bool = try wait { done in center.add(request) { done($0 == nil) } }
            if !posted { ledger.set(notice.id, token: nil) }
            return posted
        }
    }

    /// Takes the stored presses of event buttons. Each one is returned at most once.
    public func drainEvents() -> [ActionEvent] { EventLog.shared.drain() }

    /// Replaces the listener of this process. It gets the stored count soon and after each press.
    public func watchEvents(_ listener: @escaping @Sendable (Int) -> Void) {
        DispatchQueue.global().async { EventLog.shared.watch(listener) }
    }

    /// Replaces the listener of this process. It gets the latest tap that none has taken, and each
    /// later one, and returns whether it took it.
    public func watchOpened(_ listener: @escaping @Sendable (Opening) -> Bool) {
        DispatchQueue.global().async { Openings.shared.watch(listener) }
    }

    /// Reports the tap on a notification that this class didn't post, such as one of a push.
    public func opened(_ opening: Opening) { Openings.shared.add(opening) }

    /// iOS lets no app change a notification at a set time while it is closed.
    public func scheduleFrames(group: String) throws -> Bool { throw NotificationError.unsupported }
    public func clearFrames(group: String) throws -> Bool { throw NotificationError.unsupported }

    public func cancel(id: String) -> Bool {
        writes.withLock {
            center.removePendingNotificationRequests(withIdentifiers: [prefix + id])
            center.removeDeliveredNotifications(withIdentifiers: [prefix + id])
            return ledger.set(id, token: nil)
        }
    }

    /// Forward every response, from launch on. A tap on the body or on a route button calls `enqueue`.
    /// The press of an event button is stored instead. Returns false for a repeated or foreign response.
    @discardableResult
    public func tap(_ response: UNNotificationResponse, enqueue: (String, [String: String]) -> Void) -> Bool {
        let request = response.notification.request
        guard request.identifier.hasPrefix(prefix) else { return false }
        return Taps(ledger: ledger, events: .shared, openings: .shared).handle(
            action: response.actionIdentifier, id: String(request.identifier.dropFirst(prefix.count)),
            info: request.content.userInfo, enqueue: enqueue)
    }
}

/// Accepts each response once. The delegate and the scene connection may both report it.
struct Taps {
    let ledger: TapLedger
    let events: EventLog
    let openings: Openings

    func handle(action: String, id: String, info: [AnyHashable: Any],
                enqueue: (String, [String: String]) -> Void) -> Bool {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        guard let token = info["token"] as? String,
              let press = Press(action: action, id: id, info: info, nowMs: nowMs) else { return false }
        let current = ledger.take(id, token: token)
        switch press {
        case let .open(route, params):
            guard current else { return false }
            enqueue(route, params)
            let button = action == UNNotificationDefaultActionIdentifier ? nil : String(action.dropFirst(prefix.count))
            openings.add(Opening(id: id, push: false, action: button, route: route, params: params, atMs: nowMs))
            return true
        case let .event(event):
            // A press counts even when a newer version of the notification is on its way.
            return events.press(event, token: token)
        }
    }
}

public extension LocalNotifications {
    /// The host buffers a cold tap until its deep-link consumer attaches. Returns nil for a stored press.
    @discardableResult
    func tap(_ response: UNNotificationResponse, host: NativeIntegrationHost) -> EventDispatchResult? {
        var result: EventDispatchResult?
        tap(response) { route, params in result = host.openRoute(route, params: params) }
        return result
    }
}

public extension NativeIntegrationHost {
    /// Hands a tap to the app's link handler.
    @discardableResult
    func openRoute(_ route: String, params: [String: String]) -> EventDispatchResult {
        dispatchEvent(NativeEvent(
            channel: "@perigee/notifications/tap",
            payload: .record(["route": .string(route), "params": .record(params.mapValues(NativeValue.string))]),
            expiresAtMs: Int64(Date().timeIntervalSince1970 * 1000) + 300_000
        ))
    }
}
