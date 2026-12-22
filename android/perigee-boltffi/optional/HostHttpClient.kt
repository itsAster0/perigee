package dev.perigee.boltffi

import dev.perigee.api.AndroidHttpResult
import dev.perigee.api.AndroidPlatformHttpClient
import dev.perigee.api.PlatformHttp
import dev.perigee.api.PlatformHttpCall
import dev.perigee.boltffi.generated.PlatformHttpClient
import dev.perigee.boltffi.generated.PlatformHttpHeader
import dev.perigee.boltffi.generated.PlatformHttpRequest
import dev.perigee.boltffi.generated.PlatformHttpResult
import java.util.concurrent.ConcurrentHashMap

/** Pass `HttpEngineClient.create(context)` as [httpEngine] to offer Android's HttpEngine. */
class HostHttpClient(private val httpEngine: PlatformHttp? = null) : PlatformHttpClient {
    private val platform = AndroidPlatformHttpClient()
    private val onEngine: MutableSet<Long> = ConcurrentHashMap.newKeySet()

    private fun client(id: Long): PlatformHttp = if (id in onEngine) checkNotNull(httpEngine) else platform

    override fun hasHttpEngine(): Boolean = httpEngine != null

    override fun prepare(request: PlatformHttpRequest) = with(request) {
        val client = if (this.httpEngine) checkNotNull(this@HostHttpClient.httpEngine) else platform
        client.prepare(
            PlatformHttpCall(
                requestId, method, url, headers.map { it.name to it.value },
                body, timeoutMs, maxResponseBytes, extraCaPems, inspect,
            ),
        )
        if (this.httpEngine) onEngine += requestId
    }

    override fun responseHead(requestId: Long) = client(requestId).open(requestId).wire()
    override fun read(requestId: Long) = client(requestId).read(requestId).wire()
    override fun cancel(requestId: Long) = client(requestId).cancel(requestId)

    override fun close(requestId: Long) {
        client(requestId).close(requestId)
        onEngine -= requestId
    }

    private fun AndroidHttpResult.wire() = PlatformHttpResult(
        status, headers.map { PlatformHttpHeader(it.first, it.second) }, bytes, errorKind, limit,
    )
}
