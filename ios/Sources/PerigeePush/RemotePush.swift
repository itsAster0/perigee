import Foundation
import PerigeeAPI
import PerigeeNotifications
import UserNotifications
#if os(iOS)
import UIKit
#endif

public enum PushError: Error {
    case unavailable
}

/// Push messages over APNs. Without the push entitlement there is no token and no message, and nothing
/// fails. Create one during launch and forward the four app delegate calls to it.
public final class RemotePush: @unchecked Sendable {
    /// Runs the app's push job and calls back with whether it succeeded.
    public typealias Wake = @Sendable (_ done: @escaping @Sendable (Bool) -> Void) -> Void

    private enum Registration {
        case token(String)
        case off
        case failed
    }

    private let register: @Sendable () -> Void
    private let wake: Wake
    private let messages: MessageLog
    private let taps: PushTaps
    private let state = NSCondition()
    private var registration: Registration?
    private var listener: (@Sendable (String) -> Void)?

    init(register: @escaping @Sendable () -> Void, folder: URL, store: UserDefaults, wake: @escaping Wake) {
        self.register = register
        self.wake = wake
        messages = MessageLog(folder.appendingPathComponent("messages.json"))
        taps = PushTaps(store: store)
    }

    /// Waits for APNs, so it must not run on the main thread. Nil without the push entitlement.
    public func token(timeout: TimeInterval = 15) throws -> String? {
        guard !Thread.isMainThread else { throw PushError.unavailable }
        state.lock()
        defer { state.unlock() }
        if case let .token(token) = registration { return token }
        registration = nil
        register()
        let end = Date(timeIntervalSinceNow: timeout)
        while registration == nil, state.wait(until: end) {}
        switch registration {
        case let .token(token): return token
        case .off: return nil
        case .failed, nil: throw PushError.unavailable
        }
    }

    /// Replaces the listener of this process. It gets the token soon and again when it changes.
    public func watchToken(_ listener: @escaping @Sendable (String) -> Void) {
        DispatchQueue.global().async { [self] in
            state.withLock {
                self.listener = listener
                if case let .token(token) = registration { listener(token) }
            }
            register()
        }
    }

    /// Forward `didRegisterForRemoteNotificationsWithDeviceToken`.
    public func registered(_ deviceToken: Data) {
        let token = deviceToken.map { String(format: "%02x", $0) }.joined()
        state.withLock {
            if case .token(token) = registration { return }
            registration = .token(token)
            listener?(token)
            state.broadcast()
        }
    }

    /// Forward `didFailToRegisterForRemoteNotificationsWithError`.
    public func failed(_ error: any Error) {
        let error = error as NSError
        // No entitlement, or a simulator without push.
        let off = error.domain == NSCocoaErrorDomain && [3000, 3010].contains(error.code)
        state.withLock {
            // A known token stays valid while a renewal fails.
            if case .token = registration { return }
            registration = off ? .off : .failed
            state.broadcast()
        }
    }

    /// Takes the stored messages. Each one is returned at most once.
    public func drainMessages() throws -> [PushMessage] { try messages.drain() }

    /// Replaces the listener of this process. It gets the stored count if some wait, and after each
    /// new message while the app is visible, and returns whether anyone heard it. It must only queue
    /// work: calling `drainMessages` inside it deadlocks.
    public func watchMessages(_ listener: @escaping @Sendable (Int) -> Bool) {
        DispatchQueue.global().async { self.messages.watch(listener) }
    }

    /// Stores a message. If no visible app listens, it starts the job.
    func received(_ info: [AnyHashable: Any], visible: Bool, done: @escaping @Sendable (Bool) -> Void) {
        let message = PushMessage(info, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
        DispatchQueue.global(qos: .userInitiated).async { [self] in
            guard let heard = try? messages.add(message, visible: visible) else { return done(false) }
            if heard { done(true) } else { wake(done) }
        }
    }

    func opening(id: String, sentAt: Date, info: [AnyHashable: Any]) -> Opening? {
        func ms(_ date: Date) -> Int64 { Int64(date.timeIntervalSince1970 * 1000) }
        return taps.opening(id: id, sentAtMs: ms(sentAt), info: info, nowMs: ms(Date()))
    }

    /// Forward every notification response, from launch on, next to `LocalNotifications.tap`. It
    /// covers taps on notifications that a push showed. A `route` in the data reaches the app's link
    /// handler. A repeated or local response does nothing.
    @discardableResult
    public func tap(_ response: UNNotificationResponse, notifications: LocalNotifications,
                    host: NativeIntegrationHost) -> EventDispatchResult? {
        let request = response.notification.request
        guard request.trigger is UNPushNotificationTrigger,
              response.actionIdentifier == UNNotificationDefaultActionIdentifier,
              let opening = opening(id: request.identifier, sentAt: response.notification.date,
                                    info: request.content.userInfo) else { return nil }
        notifications.opened(opening)
        return opening.route.map { host.openRoute($0, params: opening.params) }
    }

    #if os(iOS)
    public convenience init(wake: @escaping Wake) {
        let folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        self.init(register: {
            DispatchQueue.main.async { UIApplication.shared.registerForRemoteNotifications() }
        }, folder: folder.appendingPathComponent("dev.perigee.push"), store: .standard, wake: wake)
    }

    /// Forward `application(_:didReceiveRemoteNotification:fetchCompletionHandler:)`.
    @MainActor
    public func received(_ info: [AnyHashable: Any],
                         completion: @escaping @MainActor @Sendable (UIBackgroundFetchResult) -> Void) {
        received(info, visible: UIApplication.shared.applicationState != .background) { success in
            DispatchQueue.main.async { completion(success ? .newData : .failed) }
        }
    }
    #endif
}
