import Foundation
import PerigeeAPI
import PerigeeBridge

final class HostSockets: PlatformSockets, Sendable {
    private let sockets = PerigeeSockets()

    func prepare(id: Int64, host: String, port: Int32, tls: Bool, writeTimeoutMs: Int32) throws {
        try sockets.prepare(id: id, host: host, port: port, tls: tls, writeTimeoutMs: writeTimeoutMs)
    }

    func connect(id: Int64) -> String { sockets.connect(id: id) }

    func read(id: Int64) -> PlatformSocketBytes {
        let answer = sockets.read(id: id)
        return PlatformSocketBytes(bytes: answer.bytes, errorKind: answer.errorKind)
    }

    func write(id: Int64, bytes: Data) -> String { sockets.write(id: id, bytes: bytes) }
    func close(id: Int64) { sockets.close(id: id) }
}
