package dev.perigee.view

import java.io.Closeable
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.IOException
import java.io.InputStream
import java.io.RandomAccessFile
import java.net.CookieHandler
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executor
import java.util.concurrent.Future
import java.util.concurrent.FutureTask
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit

/** One `asset_cache` entry of `ui.Web`. */
internal data class WebAssetCacheRule(
    val prefix: String,
    val recheckMs: Long = 60_000L,
    val checkScriptsFirst: Boolean = false,
)

/** Reads the `asset_cache` prop. Entries without a usable prefix or interval are left out. */
internal fun parseWebAssetCacheRules(raw: String): List<WebAssetCacheRule> {
    if (raw.isBlank()) return emptyList()
    return parseJsonCookieObjects(raw.trim()).orEmpty().mapNotNull { entry ->
        val prefix = (entry["prefix"] as? String)?.takeIf { it.startsWith("/") } ?: return@mapNotNull null
        val recheck = entry["recheck_ms"] ?: 60_000.0
        if (recheck !is Double || !recheck.isFinite() || recheck < 0) return@mapNotNull null
        WebAssetCacheRule(prefix, recheck.toLong(), entry["check_scripts_first"] == true)
    }
}

/** The rule with the longest matching prefix, or null when the WebView must load the request itself. */
internal fun findWebAssetRule(
    rules: List<WebAssetCacheRule>,
    pageOrigin: String?,
    url: String,
    method: String,
    isMainFrame: Boolean,
    headers: Map<String, String>,
): WebAssetCacheRule? {
    if (rules.isEmpty() || pageOrigin == null || isMainFrame || !method.equals("GET", ignoreCase = true)) return null
    // A part of a file, or a file for one user, must not come from a shared copy of the whole.
    if (headers.keys.any { it.equals("Range", ignoreCase = true) || it.equals("Authorization", ignoreCase = true) }) {
        return null
    }
    val uri = runCatching { URI(url) }.getOrNull() ?: return null
    if (!uri.rawQuery.isNullOrEmpty() || normalizeWebOrigin(url) != pageOrigin) return null
    val path = uri.rawPath.orEmpty()
    return rules.filter { path.startsWith(it.prefix) }.maxByOrNull { it.prefix.length }
}

/** A cached file, ready to serve. The reader closes [body]. */
internal class WebAsset(val mimeType: String, val charset: String?, val body: InputStream)

/** The parts of a response that the cache reads. [contentLength] is -1 when unknown. */
internal class WebAssetResponse(
    val status: Int,
    val contentType: String?,
    val lastModified: String?,
    val contentLength: Long,
    val body: InputStream,
) : Closeable {
    override fun close() = body.close()
}

internal fun interface WebAssetFetcher {
    @Throws(IOException::class)
    fun fetch(url: String, headers: Map<String, String>): WebAssetResponse
}

/** Fetches without cookies, credentials, redirects or the platform's own HTTP cache. */
internal class HttpWebAssetFetcher(private val timeoutMs: Int = WEB_ASSET_TIMEOUT_MS) : WebAssetFetcher {
    override fun fetch(url: String, headers: Map<String, String>): WebAssetResponse {
        // A process-wide handler would add cookies to every connection, with no way to opt out.
        if (CookieHandler.getDefault() != null) throw IOException("The app's CookieHandler would send cookies")
        val connection = URL(url).openConnection() as HttpURLConnection
        connection.connectTimeout = timeoutMs
        connection.readTimeout = timeoutMs
        connection.instanceFollowRedirects = false
        connection.useCaches = false
        for ((name, value) in headers) connection.setRequestProperty(name, value)
        val status = connection.responseCode
        val encoding = connection.contentEncoding.orEmpty()
        val body = (if (status >= 400) connection.errorStream else connection.inputStream) ?: ByteArray(0).inputStream()
        if (status == 200 && encoding.isNotEmpty() && !encoding.equals("identity", ignoreCase = true)) {
            body.close()
            throw IOException("Unexpected content encoding")
        }
        return WebAssetResponse(
            status = status,
            contentType = connection.contentType,
            lastModified = connection.getHeaderField("Last-Modified"),
            contentLength = connection.contentLengthLong,
            body = body,
        )
    }
}

internal const val WEB_ASSET_TIMEOUT_MS: Int = 10_000
internal const val WEB_ASSET_CACHE_BYTES: Long = 20L * 1024L * 1024L
internal const val WEB_ASSET_ENTRY_BYTES: Long = 5L * 1024L * 1024L

/**
 * Disk cache for the static files that `asset_cache` rules name. Safe to call from any thread.
 *
 * Each entry is one file: a header, then the body. A finished download replaces it by renaming, so
 * the header and the body always belong together. Every failure returns null and the WebView then
 * loads the file itself.
 */
internal class WebAssetCache(
    private val dir: File,
    private val fetcher: WebAssetFetcher = HttpWebAssetFetcher(),
    private val clock: () -> Long = System::currentTimeMillis,
    private val background: Executor = daemonPool("perigee-web-assets"),
    private val scripts: Executor = daemonPool("perigee-web-scripts"),
    private val maxBytes: Long = WEB_ASSET_CACHE_BYTES,
    private val maxEntryBytes: Long = WEB_ASSET_ENTRY_BYTES,
    private val scriptWaitMs: Long = WEB_ASSET_TIMEOUT_MS.toLong(),
) {
    private class Entry(
        val url: String,
        val contentType: String,
        val charset: String?,
        val lastModified: String?,
        val bodyOffset: Long,
        val fileBytes: Long,
        var checkedAtMs: Long,
        var lastServedAtMs: Long,
    )

    private val lock = Any()
    private var index: HashMap<String, Entry>? = null
    private val refreshing = ConcurrentHashMap<String, Future<*>>()

    fun load(url: String, headers: Map<String, String>, rule: WebAssetCacheRule): WebAsset? = try {
        loadOrThrow(url.substringBefore('#'), headers, rule)
    } catch (_: InterruptedException) {
        Thread.currentThread().interrupt()
        null
    } catch (_: Exception) {
        null
    }

    private fun loadOrThrow(url: String, headers: Map<String, String>, rule: WebAssetCacheRule): WebAsset? {
        val key = keyOf(url)
        val checkedAt = synchronized(lock) { entries()[key]?.checkedAtMs }
        if (checkedAt != null) {
            // A clock that moved back gives a negative age, which counts as old.
            val fresh = clock() - checkedAt in 0 until rule.recheckMs
            if (!fresh && rule.checkScriptsFirst && URI(url).path.orEmpty().endsWith(".js", ignoreCase = true)) {
                awaitRefresh(url, headers)
                return open(key)
            }
            open(key)?.let { asset ->
                if (!fresh) refresh(url, headers, background)
                return asset
            }
        }
        download(url, headers)
        return open(key)
    }

    private fun awaitRefresh(url: String, headers: Map<String, String>) {
        try {
            refresh(url, headers, scripts)?.get(scriptWaitMs, TimeUnit.MILLISECONDS)
        } catch (e: InterruptedException) {
            throw e
        } catch (_: Exception) {
            // Too slow or failed. The old copy is still good enough to serve.
        }
    }

    /** Asks the server about an old entry. Callers for the same URL share one request. */
    private fun refresh(url: String, headers: Map<String, String>, executor: Executor): Future<*>? {
        val task = FutureTask {
            try {
                download(url, headers)
            } finally {
                refreshing.remove(url)
            }
        }
        refreshing.putIfAbsent(url, task)?.let { return it }
        return try {
            executor.execute(task)
            task
        } catch (_: RejectedExecutionException) {
            refreshing.remove(url)
            null
        }
    }

    /** Fetches [url], conditionally when there is a copy, and stores the result. Throws on failure. */
    private fun download(url: String, headers: Map<String, String>) {
        val key = keyOf(url)
        val old = synchronized(lock) { entries()[key] }
        val request = HashMap<String, String>()
        for ((name, value) in headers) {
            if (FORWARDED_HEADERS.any { it.equals(name, ignoreCase = true) }) request[name] = value
        }
        old?.lastModified?.let { request["If-Modified-Since"] = it }

        fetcher.fetch(url, request).use { response ->
            when (response.status) {
                200 -> store(key, url, response)
                304 -> if (old != null) markChecked(key, old)
                404, 410 -> synchronized(lock) { remove(key) }
                else -> throw IOException("HTTP ${response.status}")
            }
        }
    }

    private fun store(key: String, url: String, response: WebAssetResponse) {
        val parts = response.contentType.orEmpty().split(';').map { it.trim() }
        val mime = parts[0].lowercase()
        if (mime.isEmpty()) throw IOException("No content type")
        val path = URI(url).path.orEmpty().lowercase()
        // Without cookies, a file behind a login often comes back as the login page.
        if (mime == "text/html" && !path.endsWith(".html") && !path.endsWith(".htm")) throw IOException("Unexpected page")
        if (response.contentLength > maxEntryBytes) throw IOException("Too large")
        val charset = parts.drop(1).firstOrNull { it.startsWith("charset=", ignoreCase = true) }
            ?.substring("charset=".length)?.trim('"', '\'', ' ')?.takeIf { it.isNotEmpty() }

        dir.mkdirs()
        val temp = File.createTempFile("asset", TEMP_SUFFIX, dir)
        try {
            val now = clock()
            var bodyOffset = 0L
            var bodyBytes = 0L
            DataOutputStream(temp.outputStream().buffered()).use { out ->
                out.writeInt(MAGIC)
                out.writeLong(now)
                out.writeLong(now)
                out.writeLong(0L) // The file size, once known.
                out.writeUTF(url)
                out.writeUTF(mime)
                out.writeUTF(charset.orEmpty())
                out.writeUTF(response.lastModified.orEmpty())
                bodyOffset = out.size().toLong()
                val buffer = ByteArray(16 * 1024)
                while (true) {
                    val count = response.body.read(buffer)
                    if (count < 0) break
                    bodyBytes += count
                    if (bodyBytes > maxEntryBytes) throw IOException("Too large")
                    out.write(buffer, 0, count)
                }
            }
            // Some HTTP stacks end a cut-off body without an error.
            if (response.contentLength >= 0 && bodyBytes != response.contentLength) throw IOException("Truncated")
            val fileBytes = bodyOffset + bodyBytes
            if (fileBytes > maxBytes) throw IOException("Too large")
            writeLong(temp, FILE_BYTES_OFFSET, fileBytes)

            synchronized(lock) {
                val all = entries()
                // A refresh is not a use, so it keeps the entry's place in the eviction order.
                val servedAt = all[key]?.lastServedAtMs ?: now
                writeLong(temp, SERVED_AT_OFFSET, servedAt)
                if (!temp.renameTo(fileOf(key))) throw IOException("Could not store the file")
                all[key] = Entry(url, mime, charset, response.lastModified, bodyOffset, fileBytes, now, servedAt)
                evict(all, keep = key)
            }
        } finally {
            temp.delete()
        }
    }

    private fun markChecked(key: String, checked: Entry) = synchronized(lock) {
        val entry = entries()[key]
        if (entry !== checked) return@synchronized
        entry.checkedAtMs = clock()
        writeLong(fileOf(key), CHECKED_AT_OFFSET, entry.checkedAtMs)
    }

    /** Opens an entry and records the use. An open file stays readable if it is replaced or evicted. */
    private fun open(key: String): WebAsset? = synchronized(lock) {
        val entry = entries()[key] ?: return null
        val file = fileOf(key)
        // Android may clear the cache directory at any time.
        if (file.length() != entry.fileBytes) {
            remove(key)
            return null
        }
        entry.lastServedAtMs = clock()
        writeLong(file, SERVED_AT_OFFSET, entry.lastServedAtMs)
        val body = FileInputStream(file)
        body.channel.position(entry.bodyOffset)
        WebAsset(entry.contentType, entry.charset, body.buffered())
    }

    private fun evict(all: HashMap<String, Entry>, keep: String) {
        var total = all.values.sumOf { it.fileBytes }
        if (total <= maxBytes) return
        for ((key, entry) in all.toList().sortedBy { it.second.lastServedAtMs }) {
            if (total <= maxBytes) return
            if (key == keep) continue
            remove(key)
            total -= entry.fileBytes
        }
    }

    private fun remove(key: String) {
        entries().remove(key)
        fileOf(key).delete()
    }

    private fun entries(): HashMap<String, Entry> = index ?: HashMap<String, Entry>().also { all ->
        for (file in dir.listFiles().orEmpty()) {
            val entry = if (file.name.endsWith(ENTRY_SUFFIX)) runCatching { readEntry(file) }.getOrNull() else null
            val key = file.name.removeSuffix(ENTRY_SUFFIX)
            if (entry != null && keyOf(entry.url) == key) all[key] = entry else file.delete()
        }
        index = all
    }

    private fun readEntry(file: File): Entry? = file.inputStream().use { stream ->
        // No buffer, so that the stream's position after the header is where the body starts.
        val input = DataInputStream(stream)
        if (input.readInt() != MAGIC) return null
        val checkedAt = input.readLong()
        val servedAt = input.readLong()
        val fileBytes = input.readLong()
        if (fileBytes != file.length()) return null
        val fields = List(4) { input.readUTF() }
        Entry(
            url = fields[0],
            contentType = fields[1],
            charset = fields[2].ifEmpty { null },
            lastModified = fields[3].ifEmpty { null },
            bodyOffset = stream.channel.position(),
            fileBytes = fileBytes,
            checkedAtMs = checkedAt,
            lastServedAtMs = servedAt,
        )
    }

    private fun writeLong(file: File, offset: Long, value: Long) = RandomAccessFile(file, "rw").use {
        it.seek(offset)
        it.writeLong(value)
    }

    private fun fileOf(key: String) = File(dir, key + ENTRY_SUFFIX)

    companion object {
        private const val MAGIC = 0x50574131 // "PWA1"
        private const val CHECKED_AT_OFFSET = 4L
        private const val SERVED_AT_OFFSET = 12L
        private const val FILE_BYTES_OFFSET = 20L
        private const val ENTRY_SUFFIX = ".asset"
        private const val TEMP_SUFFIX = ".tmp"
        private val FORWARDED_HEADERS = listOf("User-Agent", "Accept")

        private var shared: WebAssetCache? = null

        /** The process's only cache for [cacheDir], so that all web views share one budget. */
        @Synchronized
        fun shared(cacheDir: File): WebAssetCache =
            shared ?: WebAssetCache(File(cacheDir, "perigee-web-assets")).also { shared = it }

        private fun keyOf(url: String): String =
            MessageDigest.getInstance("SHA-256").digest(url.toByteArray()).joinToString("") { "%02x".format(it) }

        private fun daemonPool(name: String): Executor =
            ThreadPoolExecutor(3, 3, 30L, TimeUnit.SECONDS, LinkedBlockingQueue(128)) { task ->
                Thread(task, name).apply { isDaemon = true }
            }.apply { allowCoreThreadTimeOut(true) }
    }
}
