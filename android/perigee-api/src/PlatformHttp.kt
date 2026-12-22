package dev.perigee.api

class PlatformHttpCall(
    val id: Long,
    val method: String,
    val url: String,
    val headers: List<Pair<String, String>>,
    val body: ByteArray,
    val timeoutMs: Int,
    val maxResponseBytes: Int,
    val extraCaPems: List<ByteArray> = emptyList(),
    /** Also trust the CAs that the user installed. */
    val inspect: Boolean = false,
)

/**
 * Blocking, single-hop requests for worker threads. [cancel] can race any call after [prepare].
 * Call [close] even after a failure or a redirect.
 */
interface PlatformHttp {
    fun prepare(call: PlatformHttpCall)

    /** Waits for the status and the headers. A redirect comes back as it is. */
    fun open(id: Long): AndroidHttpResult

    /** The next part of the decoded body, empty at the end. */
    fun read(id: Long): AndroidHttpResult

    fun cancel(id: Long)

    fun close(id: Long)
}
