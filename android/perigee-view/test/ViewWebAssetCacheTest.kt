package dev.perigee.view

import java.io.ByteArrayInputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.CookieHandler
import java.net.CookieManager
import java.net.ServerSocket
import java.nio.file.Files
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import kotlin.concurrent.thread
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class ViewWebAssetCacheTest {
    private val dir: File = Files.createTempDirectory("web-assets").toFile()
    private var now = 1_000_000L
    private val requests = mutableListOf<Pair<String, Map<String, String>>>()
    private var respond: (String) -> WebAssetResponse = { ok("body of $it") }
    private val queued = ArrayDeque<Runnable>()
    private val rule = WebAssetCacheRule("/static/", recheckMs = 1_000)
    private val scriptRule = rule.copy(checkScriptsFirst = true)

    @AfterTest
    fun cleanUp() {
        dir.deleteRecursively()
    }

    private fun ok(
        body: String,
        type: String? = "text/css; charset=UTF-8",
        modified: String? = "Mon, 21 Dec 2026 10:00:00 GMT",
        length: Long = body.length.toLong(),
    ) = WebAssetResponse(200, type, modified, length, body.byteInputStream())

    private fun status(code: Int) = WebAssetResponse(code, null, null, 0, ByteArray(0).inputStream())

    private fun cache(
        background: Executor = Executor { queued.add(it) },
        scripts: Executor = Executor { it.run() },
        maxBytes: Long = WEB_ASSET_CACHE_BYTES,
        maxEntryBytes: Long = WEB_ASSET_ENTRY_BYTES,
        scriptWaitMs: Long = 5_000,
    ) = WebAssetCache(
        dir = dir,
        fetcher = { url, headers ->
            synchronized(requests) { requests += url to headers }
            respond(url)
        },
        clock = { now },
        background = background,
        scripts = scripts,
        maxBytes = maxBytes,
        maxEntryBytes = maxEntryBytes,
        scriptWaitMs = scriptWaitMs,
    )

    private fun WebAssetCache.text(
        url: String,
        rule: WebAssetCacheRule = this@ViewWebAssetCacheTest.rule,
        headers: Map<String, String> = emptyMap(),
    ): String? = load(url, headers, rule)?.body?.use { it.readBytes().decodeToString() }

    private fun files(): List<String> = dir.list().orEmpty().toList()

    // --- Which requests the cache takes ---

    @Test
    fun rulesParseWithDefaultsAndSkipBadEntries() {
        assertEquals(
            listOf(WebAssetCacheRule("/a/", 60_000, false), WebAssetCacheRule("/b/", 5, true)),
            parseWebAssetCacheRules(
                """[{"prefix":"/a/"},{"prefix":"/b/","recheck_ms":5,"check_scripts_first":true},
                {"prefix":""},{"prefix":"c/"},{"prefix":"/d/","recheck_ms":-1},{"recheck_ms":1}]""",
            ),
        )
        assertEquals(emptyList(), parseWebAssetCacheRules(""))
        assertEquals(emptyList(), parseWebAssetCacheRules("not json"))
    }

    @Test
    fun onlySameOriginStaticGetSubresourcesMatchAndTheLongestPrefixWins() {
        val short = WebAssetCacheRule("/static/")
        val long = WebAssetCacheRule("/static/js/")
        fun find(
            url: String,
            method: String = "GET",
            main: Boolean = false,
            origin: String? = "https://a.test",
            headers: Map<String, String> = emptyMap(),
            rules: List<WebAssetCacheRule> = listOf(short, long),
        ) = findWebAssetRule(rules, origin, url, method, main, headers)

        assertEquals(short, find("https://a.test/static/x.css"))
        assertEquals(long, find("https://a.test/static/js/x.js"))
        assertEquals(long, find("https://a.test/static/js/x.js", rules = listOf(long, short)))
        assertEquals(short, find("https://a.test:443/static/x.css", method = "get"))
        assertNull(find("https://a.test/other/x.css"))
        assertNull(find("https://a.test/static/x.css", main = true))
        assertNull(find("https://a.test/static/x.css", method = "POST"))
        assertNull(find("https://a.test/static/x.css?v=1"))
        assertNull(find("https://b.test/static/x.css"))
        assertNull(find("http://a.test/static/x.css"))
        assertNull(find("https://a.test:8443/static/x.css"))
        assertNull(find("data:text/css,a", origin = null))
        assertNull(find("https://a.test/static/x.css", origin = null))
        assertNull(find("https://a.test/static/x.css", rules = emptyList()))
        assertNull(find("https://a.test/static/x.mp4", headers = mapOf("range" to "bytes=0-")))
        assertNull(find("https://a.test/static/x.css", headers = mapOf("Authorization" to "Basic eA==")))
    }

    // --- Serving and checking again ---

    @Test
    fun aFreshCopyIsServedFromDiskAlsoByTheNextProcess() {
        val asset = assertNotNull(cache().load(CSS, emptyMap(), rule))
        assertEquals("text/css", asset.mimeType)
        assertEquals("UTF-8", asset.charset)
        assertEquals("body of $CSS", asset.body.use { it.readBytes().decodeToString() })

        now += 999
        val reopened = assertNotNull(cache().load(CSS, emptyMap(), rule))
        assertEquals("text/css", reopened.mimeType)
        assertEquals("UTF-8", reopened.charset)
        assertEquals("body of $CSS", reopened.body.use { it.readBytes().decodeToString() })
        assertEquals(1, requests.size)
        assertTrue(queued.isEmpty())
    }

    @Test
    fun anOldCopyIsServedAtOnceAndCheckedOnceInTheBackground() {
        val cache = cache()
        cache.text(CSS)
        now += 1_000
        respond = { status(304) }
        assertEquals("body of $CSS", cache.text(CSS))
        assertEquals("body of $CSS", cache.text(CSS))
        assertEquals(1, requests.size, "the check waits for the background thread")
        assertEquals(1, queued.size, "loads of one URL share a check")

        queued.removeFirst().run()
        assertEquals("Mon, 21 Dec 2026 10:00:00 GMT", requests.last().second["If-Modified-Since"])
        // 304 makes the copy fresh again, also for the next process.
        now += 999
        assertEquals("body of $CSS", cache.text(CSS))
        assertEquals("body of $CSS", cache().text(CSS))
        assertTrue(queued.isEmpty())

        now += 1
        respond = { ok("new") }
        assertEquals("body of $CSS", cache.text(CSS))
        queued.removeFirst().run()
        assertEquals("new", cache.text(CSS))
        assertTrue(queued.isEmpty())
        assertEquals(1, files().size)
    }

    @Test
    fun aClockThatMovedBackMakesACopyOld() {
        val cache = cache()
        cache.text(CSS)
        now -= 500_000
        assertEquals("body of $CSS", cache.text(CSS))
        assertEquals(1, queued.size)
    }

    @Test
    fun aRejectedBackgroundCheckIsTriedAgainLater() {
        var full = true
        val cache = cache(background = { if (full) throw RejectedExecutionException() else queued.add(it) })
        cache.text(CSS)
        now += 1_000
        assertEquals("body of $CSS", cache.text(CSS))
        full = false
        assertEquals("body of $CSS", cache.text(CSS))
        assertEquals(1, queued.size)
    }

    @Test
    fun oldScriptsAreCheckedBeforeTheyAreServed() {
        val cache = cache()
        cache.text(JS, scriptRule)
        now += 1_000
        respond = { status(304) }
        assertEquals("body of $JS", cache.text(JS, scriptRule))
        assertEquals(2, requests.size)
        assertNotNull(requests.last().second["If-Modified-Since"])
        assertEquals("body of $JS", cache.text(JS, scriptRule))
        assertEquals(2, requests.size, "304 made it fresh")

        now += 1_000
        respond = { ok("new", "text/javascript") }
        assertEquals("new", cache.text(JS, scriptRule))

        now += 1_000
        respond = { throw IOException("offline") }
        assertEquals("new", cache.text(JS, scriptRule), "a failed check serves the old copy")

        respond = { status(404) }
        assertNull(cache.text(JS, scriptRule), "a deleted script is left to the web view")
        assertTrue(files().isEmpty())
        assertTrue(queued.isEmpty())

        // Other files under the same rule do not wait.
        respond = { ok("css") }
        cache.text(CSS, scriptRule)
        now += 1_000
        assertEquals("css", cache.text(CSS, scriptRule))
        assertEquals(1, queued.size)
    }

    @Test
    fun aSlowScriptCheckServesTheOldCopyAfterTheTimeLimit() {
        val release = CountDownLatch(1)
        val pool = Executors.newSingleThreadExecutor()
        try {
            val cache = cache(scripts = pool, scriptWaitMs = 50)
            cache.text(JS, scriptRule)
            now += 1_000
            respond = {
                release.await()
                status(304)
            }
            assertEquals("body of $JS", cache.text(JS, scriptRule))
        } finally {
            release.countDown()
            pool.shutdown()
        }
    }

    // --- Failures ---

    @Test
    fun failuresAndUnsuitableResponsesReturnNullAndLeaveNoFile() {
        val cutOff = object : InputStream() {
            private var left = 5
            override fun read(): Int = if (left-- > 0) 'x'.code else throw IOException("reset")
        }
        val bad: List<() -> WebAssetResponse> = listOf(
            { throw IOException("offline") },
            { throw IllegalStateException("bug") },
            { status(500) },
            { status(404) },
            { status(302) },
            { status(304) },
            { WebAssetResponse(200, "text/css", null, 10, cutOff) },
            { ok("short", length = 10) },
            { ok("untyped", type = null) },
            { ok("<form>login</form>", type = "text/html") },
            { ok("x".repeat(101)) },
            { ok("x".repeat(101), length = -1) },
        )
        val cache = cache(maxEntryBytes = 100)
        for ((i, response) in bad.withIndex()) {
            respond = { response() }
            assertNull(cache.load(CSS, emptyMap(), rule), "case $i")
            assertEquals(emptyList(), files(), "case $i")
        }
        respond = { ok("fine", length = -1) }
        assertEquals("fine", cache.text(CSS))
    }

    @Test
    fun aFailedCheckKeepsTheWholeOldCopy() {
        val cache = cache()
        cache.text(CSS)
        now += 1_000
        respond = { ok("half", length = 100) }
        cache.text(CSS)
        queued.removeFirst().run()
        assertEquals("body of $CSS", cache.text(CSS))
        assertEquals(1, files().size)
    }

    @Test
    fun damagedLeftoverAndDeletedFilesAreDroppedAndFetchedAgain() {
        cache().text(CSS)
        val file = File(dir, files().single())
        file.writeBytes(file.readBytes().dropLast(1).toByteArray())
        File(dir, "asset1.tmp").writeText("half")
        val cache = cache()
        assertEquals("body of $CSS", cache.text(CSS))
        assertEquals(2, requests.size)
        assertEquals(listOf(file.name), files())

        // Android can empty the cache directory while the app runs.
        dir.deleteRecursively()
        assertEquals("body of $CSS", cache.text(CSS))
        assertEquals(3, requests.size)
    }

    // --- Disk budget ---

    @Test
    fun theLeastRecentlyServedFileIsEvictedFirst() {
        respond = { ok("x".repeat(1_000)) }
        val cache = cache(maxBytes = 3_600)
        fun url(name: String) = "https://a.test/static/$name.css"
        fun has(name: String): Boolean {
            val before = requests.size
            val key = files().size
            // Looks without serving, so that the check does not change the order.
            return dir.listFiles().orEmpty().any { it.readBytes().decodeToString().contains(url(name)) }
                .also { assertEquals(before to key, requests.size to files().size) }
        }
        for (name in listOf("a", "b", "c")) {
            cache.text(url(name))
            now += 1
        }
        cache.text(url("a"))
        now += 1
        cache.text(url("d"))
        assertTrue(has("a"))
        assertFalse(has("b"))
        assertTrue(has("c"))
        assertTrue(has("d"))

        // The order survives a restart, and a background check does not count as a use.
        val next = cache(maxBytes = 3_600)
        now += 1_000
        for (name in listOf("c", "a", "d")) {
            next.text(url(name))
            now += 1
        }
        queued.removeFirst().run()
        now += 1
        next.text(url("e"))
        assertFalse(has("c"))
        assertTrue(has("a"))
        assertTrue(dir.listFiles().orEmpty().sumOf { it.length() } <= 3_600)
    }

    @Test
    fun theDefaultBudgetIs20Megabytes() {
        assertEquals(20L * 1024 * 1024, WEB_ASSET_CACHE_BYTES)
        val body = ByteArray(4 * 1024 * 1024)
        respond = { WebAssetResponse(200, "font/woff2", null, body.size.toLong(), ByteArrayInputStream(body)) }
        val cache = cache()
        for (i in 1..6) {
            assertNotNull(cache.load("https://a.test/static/$i.woff2", emptyMap(), rule)).body.close()
            now += 1
        }
        assertEquals(4, files().size)
        assertTrue(dir.listFiles().orEmpty().sumOf { it.length() } <= WEB_ASSET_CACHE_BYTES)
    }

    // --- HTTP ---

    /** Answers every connection with [response] and returns the requests it read. */
    private fun withServer(response: String, test: (String) -> Unit): List<String> {
        val seen = mutableListOf<String>()
        ServerSocket(0, 50, java.net.InetAddress.getLoopbackAddress()).use { server ->
            val worker = thread(isDaemon = true) {
                runCatching {
                    while (true) server.accept().use { socket ->
                        val reader = socket.getInputStream().bufferedReader()
                        val head = generateSequence { reader.readLine()?.takeIf { it.isNotEmpty() } }.joinToString("\n")
                        synchronized(seen) { seen += head }
                        socket.getOutputStream().write(response.replace("\n", "\r\n").toByteArray())
                    }
                }
            }
            test("http://127.0.0.1:${server.localPort}")
            server.close()
            worker.join(1_000)
        }
        return synchronized(seen) { seen.toList() }
    }

    private fun httpCache() = WebAssetCache(dir, clock = { now }, background = { it.run() }, scripts = { it.run() })

    @Test
    fun httpFetchesSendNoCookiesAndForwardOnlyTheBrowserIdentity() {
        val seen = withServer(
            "HTTP/1.1 200 OK\nContent-Type: text/css\nContent-Length: 2\nSet-Cookie: sid=1\nConnection: close\n\nok",
        ) { origin ->
            val headers = mapOf("User-Agent" to "Perigee", "Accept" to "text/css", "Cookie" to "sid=9", "X-Token" to "t")
            assertEquals("ok", httpCache().text("$origin/static/a.css", headers = headers))
            assertEquals("ok", httpCache().text("$origin/static/b.css", headers = headers))
        }
        assertEquals(2, seen.size)
        for (request in seen) {
            assertTrue("User-Agent: Perigee" in request)
            assertTrue("Accept: text/css" in request)
            assertFalse(request.contains("cookie", ignoreCase = true))
            assertFalse(request.contains("X-Token", ignoreCase = true))
        }
    }

    @Test
    fun aProcessWideCookieHandlerStopsTheFetch() {
        val before = CookieHandler.getDefault()
        CookieHandler.setDefault(CookieManager())
        try {
            val seen = withServer("HTTP/1.1 200 OK\nContent-Type: text/css\nContent-Length: 2\nConnection: close\n\nok") {
                assertNull(httpCache().text("$it/static/a.css"))
            }
            assertEquals(emptyList(), seen)
        } finally {
            CookieHandler.setDefault(before)
        }
    }

    @Test
    fun redirectsEncodedAndCutOffHttpBodiesAreNotKept() {
        for (response in listOf(
            "HTTP/1.1 302 Found\nLocation: /static/b.css\nContent-Length: 0\nConnection: close\n\n",
            "HTTP/1.1 200 OK\nContent-Type: text/css\nContent-Encoding: br\nContent-Length: 2\nConnection: close\n\nok",
            "HTTP/1.1 200 OK\nContent-Type: text/css\nContent-Length: 50\nConnection: close\n\nok",
        )) {
            val seen = withServer(response) { assertNull(httpCache().text("$it/static/a.css")) }
            assertEquals(1, seen.size)
            assertEquals(emptyList(), files())
        }
    }

    @Test
    fun aSilentServerTimesOut() {
        assertEquals(10_000, WEB_ASSET_TIMEOUT_MS)
        ServerSocket(0, 50, java.net.InetAddress.getLoopbackAddress()).use { server ->
            assertFailsWith<IOException> {
                HttpWebAssetFetcher(timeoutMs = 50).fetch("http://127.0.0.1:${server.localPort}/a.css", emptyMap())
            }
        }
    }

    private companion object {
        const val CSS = "https://a.test/static/a.css"
        const val JS = "https://a.test/static/app.JS"
    }
}
