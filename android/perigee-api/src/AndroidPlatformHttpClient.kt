package dev.perigee.api

import java.io.InputStream
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URI
import java.security.KeyStore
import java.security.cert.CertificateException
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.util.concurrent.ConcurrentHashMap
import java.util.zip.GZIPInputStream
import java.util.zip.InflaterInputStream
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

class AndroidHttpResult(
    val status: Int = 0,
    val headers: List<Pair<String, String>> = emptyList(),
    val bytes: ByteArray = byteArrayOf(),
    val errorKind: String = "",
    val limit: Long = 0,
)

/** Blocking, single-hop requests. Call close even after a failure or a redirect. */
class AndroidPlatformHttpClient {
    private class Request(val connection: HttpURLConnection, val body: ByteArray, val limit: Int) {
        @Volatile var cancelled = false
        var stream: InputStream? = null
        var received = 0
        var encoding = ""
    }

    private val active = ConcurrentHashMap<Long, Request>()

    fun prepare(
        requestId: Long, method: String, url: String, headers: List<Pair<String, String>>,
        body: ByteArray, timeoutMs: Int, maxResponseBytes: Int, extraCaPems: List<ByteArray>,
    ) {
        require(maxResponseBytes >= 0 && timeoutMs > 0)
        val uri = URI(url)
        require(uri.scheme.lowercase() in listOf("http", "https") && uri.userInfo == null)
        val conn = uri.toURL().openConnection() as HttpURLConnection
        if (conn is HttpsURLConnection && extraCaPems.isNotEmpty()) {
            conn.sslSocketFactory = tls(extraCaPems).socketFactory
        }
        conn.instanceFollowRedirects = false
        conn.useCaches = false
        conn.connectTimeout = minOf(timeoutMs, 15_000)
        conn.readTimeout = timeoutMs
        conn.requestMethod = method
        for ((name, value) in headers) {
            if (!name.equals("Accept-Encoding", true)) conn.addRequestProperty(name, value)
        }
        conn.setRequestProperty("Accept-Encoding", "gzip, deflate")
        if (body.isNotEmpty() || method in listOf("POST", "PUT", "PATCH")) {
            require(method != "GET" && method != "HEAD")
            conn.doOutput = true
            conn.setFixedLengthStreamingMode(body.size)
        }
        check(active.putIfAbsent(requestId, Request(conn, body, maxResponseBytes)) == null)
    }

    private fun perform(id: Long, block: (Request) -> AndroidHttpResult): AndroidHttpResult {
        val req = active[id] ?: return AndroidHttpResult(errorKind = "cancelled")
        if (req.cancelled) return AndroidHttpResult(errorKind = "cancelled")
        val result = try {
            block(req)
        } catch (_: SocketTimeoutException) {
            AndroidHttpResult(errorKind = "timeout")
        } catch (_: Exception) {
            AndroidHttpResult(errorKind = "network")
        }
        return if (req.cancelled) AndroidHttpResult(errorKind = "cancelled") else result
    }

    fun open(requestId: Long): AndroidHttpResult = perform(requestId) { req ->
        val conn = req.connection
        if (conn.doOutput) conn.outputStream.use { it.write(req.body) }
        val status = conn.responseCode
        req.encoding = conn.contentEncoding?.trim()?.lowercase().orEmpty()
        val decoded = req.encoding in listOf("gzip", "deflate")
        val headers = mutableListOf<Pair<String, String>>()
        for ((name, values) in conn.headerFields) {
            if (name == null || (decoded && name.lowercase() in listOf("content-length", "content-encoding"))) continue
            for (value in values) headers.add(name to value)
        }
        AndroidHttpResult(status, headers)
    }

    fun read(requestId: Long): AndroidHttpResult = perform(requestId) { req ->
        val conn = req.connection
        if (req.stream == null) {
            val raw = if (conn.responseCode >= 400) conn.errorStream else conn.inputStream
            if (raw == null) return@perform AndroidHttpResult()
            req.stream = when (req.encoding) {
                "gzip" -> GZIPInputStream(raw)
                "deflate" -> InflaterInputStream(raw)
                "", "identity" -> raw
                else -> return@perform AndroidHttpResult(errorKind = "network")
            }
        }
        val buffer = ByteArray(32 * 1024)
        val count = checkNotNull(req.stream).read(buffer)
        when {
            count < 0 -> AndroidHttpResult()
            count > req.limit - req.received -> AndroidHttpResult(errorKind = "too_large", limit = req.limit.toLong())
            else -> {
                req.received += count
                AndroidHttpResult(bytes = buffer.copyOf(count))
            }
        }
    }

    fun cancel(requestId: Long) {
        val req = active[requestId] ?: return
        req.cancelled = true
        req.connection.disconnect()
    }

    fun close(requestId: Long) {
        val req = active.remove(requestId) ?: return
        try {
            req.stream?.close()
        } finally {
            req.connection.disconnect()
        }
    }

    private fun tls(pems: List<ByteArray>): SSLContext {
        fun manager(store: KeyStore?): X509TrustManager =
            TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply {
                init(store)
            }.trustManagers.filterIsInstance<X509TrustManager>().first()

        val factory = CertificateFactory.getInstance("X.509")
        val roots = KeyStore.getInstance(KeyStore.getDefaultType()).apply { load(null, null) }
        for (pem in pems) {
            val certificates = factory.generateCertificates(pem.inputStream())
            require(certificates.isNotEmpty())
            for (certificate in certificates) roots.setCertificateEntry("extra-${roots.size()}", certificate)
        }
        val system = manager(null)
        val extra = manager(roots)
        val combined = object : X509TrustManager by system {
            override fun checkServerTrusted(chain: Array<X509Certificate>, authType: String) {
                try {
                    system.checkServerTrusted(chain, authType)
                } catch (_: CertificateException) {
                    extra.checkServerTrusted(chain, authType)
                }
            }
        }
        return SSLContext.getInstance("TLS").apply { init(null, arrayOf(combined), null) }
    }
}
