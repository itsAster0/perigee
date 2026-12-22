package dev.perigee.http

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.http.HttpEngine
import android.net.http.HttpException
import android.net.http.NetworkException
import android.net.http.UploadDataProvider
import android.net.http.UploadDataSink
import android.net.http.UrlRequest
import android.net.http.UrlResponseInfo
import android.os.Build
import dev.perigee.api.AndroidHttpResult
import dev.perigee.api.PlatformHttp
import dev.perigee.api.PlatformHttpCall
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * Requests over Android's own [HttpEngine], with HTTP/3 where the server offers it. It verifies
 * servers with the app's network security config only, so it takes no extra CAs and can't inspect.
 * A redirect comes back without its body.
 */
class HttpEngineClient private constructor(private val context: Context) : PlatformHttp {
    private val engine by lazy {
        HttpEngine.Builder(context)
            // The engine's own one names the app and its version.
            .setUserAgent(System.getProperty("http.agent") ?: "Android")
            .setEnableHttpCache(HttpEngine.Builder.HTTP_CACHE_DISABLED, 0)
            .build()
    }
    private val executor = Executors.newCachedThreadPool { run ->
        Thread(run, "perigee-http-engine").apply { isDaemon = true }
    }
    private val active = ConcurrentHashMap<Long, Hop>()

    override fun prepare(call: PlatformHttpCall) {
        require(call.maxResponseBytes >= 0 && call.timeoutMs > 0 && !call.inspect)
        val hop = Hop(call.timeoutMs.toLong(), call.maxResponseBytes)
        val builder = engine.newUrlRequestBuilder(call.url, executor, hop)
            .setHttpMethod(call.method)
            .setCacheDisabled(true)
        for ((name, value) in call.headers) {
            // The engine decodes the body, so it also says what it accepts.
            if (!name.equals("Accept-Encoding", true)) builder.addHeader(name, value)
        }
        if (call.body.isNotEmpty()) {
            require(call.method != "GET" && call.method != "HEAD")
            if (call.headers.none { it.first.equals("Content-Type", true) }) {
                // As HttpURLConnection does. The engine refuses a body without a type.
                builder.addHeader("Content-Type", "application/x-www-form-urlencoded")
            }
            builder.setUploadDataProvider(Upload(call.body), executor)
        }
        hop.request = builder.build()
        check(active.putIfAbsent(call.id, hop) == null)
    }

    override fun open(id: Long): AndroidHttpResult = active[id]?.open() ?: gone()

    override fun read(id: Long): AndroidHttpResult = active[id]?.read() ?: gone()

    override fun cancel(id: Long) {
        active[id]?.cancel()
    }

    override fun close(id: Long) {
        active.remove(id)?.cancel()
    }

    companion object {
        /** Null before Android 14. The app must declare `ACCESS_NETWORK_STATE`. */
        fun create(context: Context): HttpEngineClient? {
            if (Build.VERSION.SDK_INT < 34) return null
            // Without it the engine crashes the app from its own thread at the first request.
            check(
                context.checkSelfPermission(Manifest.permission.ACCESS_NETWORK_STATE) ==
                    PackageManager.PERMISSION_GRANTED
            ) { "HttpEngine needs android.permission.ACCESS_NETWORK_STATE in the app's manifest" }
            return HttpEngineClient(context.applicationContext)
        }
    }
}

private fun gone() = AndroidHttpResult(errorKind = "cancelled")

/** One request. The engine calls back on its executor while a worker waits here. */
private class Hop(private val timeoutMs: Long, private val limit: Int) : UrlRequest.Callback {
    lateinit var request: UrlRequest
    private val lock = ReentrantLock()
    private val changed = lock.newCondition()
    private val buffer = ByteBuffer.allocateDirect(32 * 1024)
    private var started = false
    private var head: AndroidHttpResult? = null
    private var chunk: AndroidHttpResult? = null

    /** What every later call gets: the end of the body or the reason for a failure. */
    private var end: AndroidHttpResult? = null
    private var received = 0

    fun open(): AndroidHttpResult {
        lock.withLock {
            end?.let { return it }
            started = true
            request.start()
        }
        return await { head }
    }

    fun read(): AndroidHttpResult {
        lock.withLock {
            end?.let { return it }
            buffer.clear()
            request.read(buffer)
        }
        return await { chunk.also { chunk = null } }
    }

    fun cancel() = finish(gone(), stop = true)

    private fun await(answer: () -> AndroidHttpResult?): AndroidHttpResult {
        var left = timeoutMs * 1_000_000
        lock.withLock {
            while (true) {
                (answer() ?: end)?.let { return it }
                if (left <= 0) break
                left = changed.awaitNanos(left)
            }
        }
        return finish(AndroidHttpResult(errorKind = "timeout"), stop = true)
    }

    /** The first reason wins. */
    private fun finish(result: AndroidHttpResult, stop: Boolean = false): AndroidHttpResult {
        val (reason, cancel) = lock.withLock {
            val first = end == null
            if (first) end = result
            changed.signalAll()
            checkNotNull(end) to (first && stop && started)
        }
        if (cancel) request.cancel()
        return reason
    }

    override fun onRedirectReceived(request: UrlRequest, info: UrlResponseInfo, newLocationUrl: String) {
        lock.withLock { head = result(info, bodyless = true) }
        finish(AndroidHttpResult(), stop = true)
    }

    override fun onResponseStarted(request: UrlRequest, info: UrlResponseInfo) = lock.withLock {
        head = result(info, bodyless = false)
        changed.signalAll()
    }

    override fun onReadCompleted(request: UrlRequest, info: UrlResponseInfo, byteBuffer: ByteBuffer) {
        byteBuffer.flip()
        val bytes = ByteArray(byteBuffer.remaining()).also(byteBuffer::get)
        lock.withLock {
            if (bytes.size <= limit - received) {
                received += bytes.size
                chunk = AndroidHttpResult(bytes = bytes)
                changed.signalAll()
                return
            }
        }
        finish(AndroidHttpResult(errorKind = "too_large", limit = limit.toLong()), stop = true)
    }

    override fun onSucceeded(request: UrlRequest, info: UrlResponseInfo) {
        finish(AndroidHttpResult())
    }

    override fun onFailed(request: UrlRequest, info: UrlResponseInfo?, error: HttpException) {
        val code = (error as? NetworkException)?.errorCode
        val late = code == NetworkException.ERROR_TIMED_OUT || code == NetworkException.ERROR_CONNECTION_TIMED_OUT
        finish(AndroidHttpResult(errorKind = if (late) "timeout" else "network"))
    }

    override fun onCanceled(request: UrlRequest, info: UrlResponseInfo?) {
        finish(gone())
    }

    /** The length and the encoding describe the body before it was decoded or dropped. */
    private fun result(info: UrlResponseInfo, bodyless: Boolean): AndroidHttpResult {
        val headers = info.headers.asList.map { it.key to it.value }
        val altered = bodyless || headers.any { it.first.equals("Content-Encoding", true) }
        val kept = if (altered) headers.filter { it.first.lowercase() !in BODY_HEADERS } else headers
        return AndroidHttpResult(info.httpStatusCode, kept)
    }

    private companion object {
        val BODY_HEADERS = setOf("content-length", "content-encoding")
    }
}

private class Upload(private val bytes: ByteArray) : UploadDataProvider() {
    private var at = 0

    override fun getLength(): Long = bytes.size.toLong()

    override fun read(sink: UploadDataSink, buffer: ByteBuffer) {
        val count = minOf(buffer.remaining(), bytes.size - at)
        buffer.put(bytes, at, count)
        at += count
        sink.onReadSucceeded(false)
    }

    override fun rewind(sink: UploadDataSink) {
        at = 0
        sink.onRewindSucceeded()
    }
}
