package dev.perigee.api

import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.net.URI
import java.security.MessageDigest
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.concurrent.atomic.AtomicLong

/**
 * Loads `https` images for `ui.Image`, with a disk cache that follows `Cache-Control` and `ETag`.
 * [hosts] lists the servers, `example.com` or `*.example.com` for a name and everything below it.
 * [http] needs an instance of its own. [load] blocks, so call it from a worker thread.
 */
class RemoteImages(
    hosts: Collection<String>,
    private val folder: File,
    private val http: PlatformHttp = AndroidPlatformHttpClient(),
    private val maxDownloadBytes: Int = 8 * 1024 * 1024,
    private val maxDiskBytes: Long = 100L * 1024 * 1024,
    /** Allows `http://localhost`, for a development server. Pass the app's debug flag. */
    private val allowHttpLocalhost: Boolean = false,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    private val hosts = hosts.map { it.trim().lowercase() }.toSet()

    init {
        require(maxDownloadBytes > 0 && maxDiskBytes > 0)
    }

    /** Image bytes. [version] changes with them. If [reuse] is false, the server forbids keeping them. */
    class Copy(val bytes: ByteArray, val version: String, val reuse: Boolean, val checkFirst: Boolean)

    enum class Failure { NOT_ALLOWED, NETWORK, REFUSED, TOO_LARGE, CANCELLED }

    /** One [load]. [cancel] can race it. */
    class Call {
        @Volatile var cancelled = false
            private set
        private var stop: (() -> Unit)? = null

        fun cancel() {
            cancelled = true
            synchronized(this) { stop }?.invoke()
        }

        internal fun onCancel(stop: (() -> Unit)?) = synchronized(this) { this.stop = stop }
    }

    private class Entry(
        val file: File,
        val finalUrl: String,
        val etag: String,
        val lastModified: String,
        val checkedAt: Long,
        val freshUntil: Long,
        val checkFirst: Boolean,
        val bytes: ByteArray,
    )

    /** How long a response stays fresh. [store] is false for `no-store`. */
    internal class Freshness(val until: Long, val checkFirst: Boolean, val store: Boolean)

    private class Answer(
        val status: Int,
        val headers: List<Pair<String, String>>,
        val url: String,
        val bytes: ByteArray,
        val freshness: Freshness,
    )

    private class Refused(val failure: Failure) : Exception()

    private val lock = Any()
    private var generation = 0L

    /** Whether [url] is `https` on a listed host. */
    fun allows(url: String): Boolean {
        val uri = runCatching { URI(url) }.getOrNull() ?: return false
        val host = uri.host?.lowercase() ?: return false
        if (url.length > MAX_URL_LENGTH || uri.rawUserInfo != null) return false
        return when (uri.scheme?.lowercase()) {
            "https" -> host in hosts || hosts.any { it.startsWith("*.") && (".$host").endsWith(it.drop(1)) }
            "http" -> allowHttpLocalhost && host in LOCALHOSTS
            else -> false
        }
    }

    /**
     * Calls [show] with the image, unless [shown] already names its version, and returns null once it
     * is up to date. A stored copy past its time is shown first and again if the server has a new one.
     * With `no-cache` or `must-revalidate` the server is asked before. [show] returns false for bytes
     * that are no usable image, which are then not kept.
     */
    fun load(url: String, shown: String?, call: Call, show: (Copy) -> Boolean): Failure? {
        if (!allows(url)) return Failure.NOT_ALLOWED
        val started = synchronized(lock) { generation }
        val file = File(folder, digest(url.toByteArray()) + SUFFIX)
        var entry = read(file, url)
        var last = shown
        fun give(bytes: ByteArray, reuse: Boolean, checkFirst: Boolean): Boolean {
            val version = digest(bytes)
            if (version != last && !show(Copy(bytes, version, reuse, checkFirst))) return false
            last = version
            return true
        }
        if (entry != null) {
            // A clock that moved back makes the copy old.
            val fresh = clock() in entry.checkedAt until entry.freshUntil
            if ((fresh || !entry.checkFirst) && !give(entry.bytes, reuse = true, entry.checkFirst)) {
                file.delete()
                entry = null
            } else {
                file.setLastModified(clock())
                if (fresh) return null
            }
        }
        return try {
            val answer = request(url, entry, call)
            val fresh = answer.freshness
            when (answer.status) {
                200 -> {
                    val usable = give(answer.bytes, fresh.store, fresh.checkFirst)
                    if (usable && fresh.store) store(file, url, answer, started) else file.delete()
                    if (usable) null else Failure.REFUSED
                }
                304 -> {
                    val old = entry ?: return Failure.REFUSED
                    val usable = give(old.bytes, fresh.store, fresh.checkFirst)
                    if (usable && fresh.store) touch(old, fresh) else file.delete()
                    if (usable) null else Failure.REFUSED
                }
                else -> {
                    if (answer.status == 404 || answer.status == 410) file.delete()
                    Failure.REFUSED
                }
            }
        } catch (refused: Refused) {
            if (call.cancelled) Failure.CANCELLED else refused.failure
        } catch (_: Exception) {
            if (call.cancelled) Failure.CANCELLED else Failure.NETWORK
        }
    }

    /** Deletes all stored images, for example at logout. A running [load] stores nothing any more. */
    fun clear(): Unit = synchronized(lock) {
        generation += 1
        folder.listFiles()?.forEach { it.delete() }
    }

    /** Follows redirects to allowed hosts. An answer is as fresh as the least fresh hop. */
    private fun request(first: String, entry: Entry?, call: Call): Answer {
        var url = first
        var until = Long.MAX_VALUE
        var checkFirst = false
        var store = true
        val deadline = clock() + TOTAL_MS
        repeat(MAX_REDIRECTS + 1) {
            if (!allows(url)) throw Refused(Failure.NOT_ALLOWED)
            val answer = hop(url, entry?.takeIf { it.finalUrl == url }, call, deadline)
            until = minOf(until, answer.freshness.until)
            checkFirst = checkFirst || answer.freshness.checkFirst
            store = store && answer.freshness.store
            if (answer.status !in REDIRECTS) {
                return Answer(answer.status, answer.headers, url, answer.bytes, Freshness(until, checkFirst, store))
            }
            val target = answer.headers.value("location") ?: throw Refused(Failure.REFUSED)
            url = URI(url).resolve(target).toString().substringBefore('#')
        }
        throw Refused(Failure.REFUSED)
    }

    private fun hop(url: String, entry: Entry?, call: Call, deadline: Long): Answer {
        val headers = mutableListOf("Accept" to "image/*")
        // Only the server that gave a validator knows what it means.
        if (entry != null) when {
            entry.etag.isNotEmpty() -> headers += "If-None-Match" to entry.etag
            entry.lastModified.isNotEmpty() -> headers += "If-Modified-Since" to entry.lastModified
        }
        val id = ids.decrementAndGet()
        try {
            http.prepare(PlatformHttpCall(id, "GET", url, headers, byteArrayOf(), HOP_MS, maxDownloadBytes))
            call.onCancel { http.cancel(id) }
            if (call.cancelled) throw Refused(Failure.CANCELLED)
            val head = http.open(id).orThrow()
            val freshness = freshness(head.status, head.headers, clock())
            if (head.status != 200) return Answer(head.status, head.headers, url, byteArrayOf(), freshness)
            val length = head.headers.value("content-length")?.toLongOrNull() ?: 0
            if (length > maxDownloadBytes) throw Refused(Failure.TOO_LARGE)
            val body = ByteArrayOutputStream(length.toInt().coerceAtLeast(8 * 1024))
            while (true) {
                val part = http.read(id).orThrow().bytes
                if (part.isEmpty()) break
                if (body.size() + part.size > maxDownloadBytes) throw Refused(Failure.TOO_LARGE)
                body.write(part)
                if (clock() > deadline) throw Refused(Failure.NETWORK)
            }
            // Some HTTP stacks end a cut-off body without an error.
            if (body.size() == 0 || body.size() < length) throw Refused(Failure.NETWORK)
            return Answer(200, head.headers, url, body.toByteArray(), freshness)
        } finally {
            call.onCancel(null)
            http.close(id)
        }
    }

    private fun AndroidHttpResult.orThrow(): AndroidHttpResult = when (errorKind) {
        "" -> this
        "too_large" -> throw Refused(Failure.TOO_LARGE)
        else -> throw Refused(Failure.NETWORK)
    }

    private fun store(file: File, url: String, answer: Answer, started: Long) {
        val temp = try {
            folder.mkdirs()
            File.createTempFile("image", TEMP_SUFFIX, folder)
        } catch (_: IOException) {
            return
        }
        try {
            DataOutputStream(temp.outputStream().buffered()).use { out ->
                out.writeInt(MAGIC)
                out.writeLong(clock())
                out.writeLong(answer.freshness.until)
                out.writeBoolean(answer.freshness.checkFirst)
                out.writeUTF(url)
                out.writeUTF(answer.url)
                out.writeUTF(answer.headers.value("etag").orEmpty().take(MAX_VALIDATOR))
                out.writeUTF(answer.headers.value("last-modified").orEmpty().take(MAX_VALIDATOR))
                out.writeInt(answer.bytes.size)
                out.write(answer.bytes)
            }
            synchronized(lock) {
                if (generation != started) return
                temp.setLastModified(clock())
                if (temp.renameTo(file)) evict(keep = file)
            }
        } catch (_: IOException) {
            // A full disk costs the copy, not the image.
        } finally {
            temp.delete()
        }
    }

    /** Records a check of an unchanged image in place. */
    private fun touch(entry: Entry, freshness: Freshness) = synchronized(lock) {
        if (!entry.file.isFile) return@synchronized
        runCatching {
            RandomAccessFile(entry.file, "rw").use {
                it.seek(CHECKED_AT_OFFSET)
                it.writeLong(clock())
                it.writeLong(freshness.until)
                it.writeBoolean(freshness.checkFirst)
            }
        }
        entry.file.setLastModified(clock())
    }

    private fun read(file: File, url: String): Entry? {
        if (!file.isFile) return null
        return runCatching {
            DataInputStream(file.inputStream().buffered()).use { input ->
                check(input.readInt() == MAGIC)
                val checkedAt = input.readLong()
                val until = input.readLong().coerceAtMost(checkedAt + YEAR_MS)
                val checkFirst = input.readBoolean()
                check(input.readUTF() == url)
                val finalUrl = input.readUTF()
                val etag = input.readUTF()
                val lastModified = input.readUTF()
                val size = input.readInt()
                check(size in 1..maxDownloadBytes && size <= file.length())
                val bytes = ByteArray(size).also(input::readFully)
                Entry(file, finalUrl, etag, lastModified, checkedAt, until, checkFirst, bytes)
            }
        }.getOrElse {
            file.delete()
            null
        }
    }

    private fun evict(keep: File) {
        val files = folder.listFiles().orEmpty().toMutableList()
        for (old in files.filter { it.name.endsWith(TEMP_SUFFIX) && clock() - it.lastModified() > TOTAL_MS * 10 }) {
            old.delete()
            files.remove(old)
        }
        var total = files.sumOf { it.length() }
        if (total <= maxDiskBytes) return
        for ((_, file) in files.map { it.lastModified() to it }.sortedBy { it.first }) {
            if (total <= maxDiskBytes) return
            if (file == keep) continue
            total -= file.length()
            file.delete()
        }
        if (total > maxDiskBytes) keep.delete()
    }

    internal companion object {
        private const val MAGIC = 0x50494D31 // "PIM1"
        private const val CHECKED_AT_OFFSET = 4L
        private const val SUFFIX = ".image"
        private const val TEMP_SUFFIX = ".tmp"
        private const val MAX_URL_LENGTH = 8 * 1024
        private const val MAX_VALIDATOR = 1024
        private const val MAX_REDIRECTS = 5
        private const val HOP_MS = 15_000
        private const val TOTAL_MS = 60_000L
        private const val YEAR_MS = 365L * 24 * 60 * 60 * 1000
        private const val DAY_MS = 24L * 60 * 60 * 1000
        private val REDIRECTS = setOf(301, 302, 303, 307, 308)
        private val LOCALHOSTS = setOf("localhost", "127.0.0.1", "[::1]")

        /** Below zero, since the engine counts its own requests up. */
        private val ids = AtomicLong(0)

        private fun digest(bytes: ByteArray): String =
            MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

        private fun List<Pair<String, String>>.value(name: String): String? =
            firstOrNull { it.first.equals(name, ignoreCase = true) }?.second?.trim()

        private fun date(text: String?): Long? = text?.let {
            runCatching { ZonedDateTime.parse(it, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant().toEpochMilli() }.getOrNull()
        }

        /** RFC 9111 for a cache that serves one user, so `s-maxage` and `private` don't matter. */
        internal fun freshness(status: Int, headers: List<Pair<String, String>>, now: Long): Freshness {
            val rules = headers.filter { it.first.equals("cache-control", ignoreCase = true) }
                .flatMap { it.second.lowercase().split(',') }.map { it.trim() }
            val noCache = rules.any { it == "no-cache" || it.startsWith("no-cache=") } ||
                headers.any { it.first.equals("vary", ignoreCase = true) && it.second.trim() == "*" }
            val served = date(headers.value("date")) ?: now
            val maxAge = rules.firstOrNull { it.startsWith("max-age=") }?.substringAfter('=')?.trim('"')
            val changed = date(headers.value("last-modified"))
            val life = when {
                noCache -> 0
                // An unreadable number or date counts as expired.
                maxAge != null -> (maxAge.toLongOrNull() ?: 0).coerceIn(0, YEAR_MS / 1000) * 1000
                headers.value("expires") != null -> (date(headers.value("expires")) ?: 0) - served
                status == 301 || status == 308 -> YEAR_MS
                status in REDIRECTS -> 0
                // The server says nothing: a tenth of the image's age, as browsers do.
                changed != null -> ((served - changed) / 10).coerceAtMost(DAY_MS)
                else -> 0
            }.coerceIn(0, YEAR_MS)
            val age = (headers.value("age")?.toLongOrNull() ?: 0).coerceIn(0, YEAR_MS / 1000) * 1000
            return Freshness(
                until = now + (life - age).coerceAtLeast(0),
                checkFirst = noCache || "must-revalidate" in rules,
                store = "no-store" !in rules,
            )
        }
    }
}
