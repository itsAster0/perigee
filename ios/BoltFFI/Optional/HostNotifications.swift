import PerigeeBridge
import PerigeeNotifications

final class HostNotifications: PlatformNotifications, Sendable {
    let host = LocalNotifications()
    func permission(prompt: Bool) throws -> String { try host.permission(prompt: prompt) }
    func channel(id: String, name: String, description: String?, silent: Bool) -> Bool { true }
    func post(notice: LocalNotification) throws -> Bool {
        var local = Notice(id: notice.id, title: notice.title, body: notice.body)
        local.atMs = notice.atMs
        local.route = notice.route
        local.params = pairs(notice.keys, notice.values)
        local.bigText = notice.bigText
        local.lines = notice.lines
        local.subText = notice.subText
        local.onlyAlertOnce = notice.onlyAlertOnce
        local.actions = notice.actions.map {
            NoticeAction(id: $0.id, title: $0.title, route: $0.route, params: pairs($0.keys, $0.values))
        }
        return try host.post(local)
    }
    func cancel(id: String) -> Bool { host.cancel(id: id) }
    func scheduleFrames(group: String, frames: [NotificationFrame], redrawEveryMs: Int64) throws -> Bool {
        try supported { try host.scheduleFrames(group: group) }
    }
    func clearFrames(group: String) throws -> Bool { try supported { try host.clearFrames(group: group) } }
    func drainEvents() -> [NotificationPress] {
        host.drainEvents().map {
            NotificationPress(id: $0.id, action: $0.action, keys: Array($0.params.keys),
                              values: Array($0.params.values), atMs: $0.atMs)
        }
    }
    func watchEvents() { host.watchEvents { notificationPressed(pending: Int32($0)) } }
    func watchOpened() {
        host.watchOpened {
            notificationOpened(notification: OpenedNotification(
                id: $0.id, push: $0.push, action: $0.action, route: $0.route,
                keys: Array($0.params.keys), values: Array($0.params.values), atMs: $0.atMs))
        }
    }
    func promotedStatus() -> PromotedNotifications { PromotedNotifications(supported: false, allowed: false) }

    /// Scripts see this error as `unsupported`. Any other one means `unavailable`.
    private func supported<T>(_ work: () throws -> T) throws -> T {
        do { return try work() } catch NotificationError.unsupported { throw PerigeeHostError.unsupported }
    }

    private func pairs(_ keys: [String], _ values: [String]) -> [String: String] {
        Dictionary(uniqueKeysWithValues: zip(keys, values))
    }
}
