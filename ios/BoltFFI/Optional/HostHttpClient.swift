import PerigeeAPI
import PerigeeBridge

final class HostHttpClient: PlatformHttpClient, Sendable {
    private let client = PerigeeURLSessionHttpClient()

    func hasHttpEngine() -> Bool { false }

    /// `inspect` needs nothing here: iOS trusts a root once the user turned it on in Settings.
    func prepare(request: PlatformHttpRequest) throws {
        try client.prepare(requestId: request.requestId, method: request.method, url: request.url,
                           headers: request.headers.map { ($0.name, $0.value) }, body: request.body,
                           timeoutMs: request.timeoutMs, maxResponseBytes: request.maxResponseBytes,
                           extraCaPems: request.extraCaPems)
    }

    func responseHead(requestId: Int64) -> PlatformHttpResult { wire(client.open(requestId: requestId)) }
    func read(requestId: Int64) -> PlatformHttpResult { wire(client.read(requestId: requestId)) }
    func cancel(requestId: Int64) { client.cancel(requestId: requestId) }
    func close(requestId: Int64) { client.close(requestId: requestId) }

    private func wire(_ value: PerigeeHttpResult) -> PlatformHttpResult {
        PlatformHttpResult(status: value.status, headers: value.headers.map { PlatformHttpHeader(name: $0.0, value: $0.1) },
                           bytes: value.bytes, errorKind: value.errorKind, limit: value.limit)
    }
}
