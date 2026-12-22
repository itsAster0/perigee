package dev.perigee.boltffi

import dev.perigee.api.AndroidHttpResult
import dev.perigee.api.AndroidPlatformHttpClient
import dev.perigee.boltffi.generated.PlatformHttpClient
import dev.perigee.boltffi.generated.PlatformHttpHeader
import dev.perigee.boltffi.generated.PlatformHttpRequest
import dev.perigee.boltffi.generated.PlatformHttpResult

class HostHttpClient : PlatformHttpClient {
    private val client = AndroidPlatformHttpClient()

    override fun prepare(request: PlatformHttpRequest) = with(request) {
        client.prepare(requestId, method, url, headers.map { it.name to it.value },
            body, timeoutMs, maxResponseBytes, extraCaPems)
    }

    override fun responseHead(requestId: Long) = client.open(requestId).wire()
    override fun read(requestId: Long) = client.read(requestId).wire()
    override fun cancel(requestId: Long) = client.cancel(requestId)
    override fun close(requestId: Long) = client.close(requestId)

    private fun AndroidHttpResult.wire() = PlatformHttpResult(
        status, headers.map { PlatformHttpHeader(it.first, it.second) }, bytes, errorKind, limit,
    )
}
