import PerigeeBridge
import PerigeeNotifications

final class HostNotifications: PlatformNotifications, Sendable {
    let host = LocalNotifications()
    func permission(prompt: Bool) throws -> String { try host.permission(prompt: prompt) }
    func channel(id: String, name: String) -> Bool { true }
    func post(notice: LocalNotification) throws -> Bool {
        try host.post(id: notice.id, title: notice.title, body: notice.body, atMs: notice.atMs,
                      route: notice.route, params: Dictionary(uniqueKeysWithValues: zip(notice.keys, notice.values)))
    }
    func cancel(id: String) -> Bool { host.cancel(id: id) }
}
