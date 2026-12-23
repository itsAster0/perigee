import PerigeeBridge
import PerigeePush

final class HostPush: PlatformPush, Sendable {
    let host: RemotePush
    init(_ host: RemotePush) { self.host = host }

    func token() throws -> String? { try host.token() }
    func watchToken() { host.watchToken { pushTokenChanged(token: $0) } }
    func drainMessages() throws -> [PlatformPushMessage] {
        try host.drainMessages().map {
            PlatformPushMessage(id: $0.id, title: $0.title, body: $0.body, keys: Array($0.data.keys),
                                values: Array($0.data.values), atMs: $0.atMs)
        }
    }
    func watchMessages() { host.watchMessages { pushMessageStored(pending: Int32($0)) } }
}
