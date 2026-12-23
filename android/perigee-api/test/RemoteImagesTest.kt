package dev.perigee.api

import java.io.File
import java.nio.file.Files
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val URL = "https://img.example.com/a.png"

class RemoteImagesTest {
    private class Reply(val status: Int, val body: String = "", vararg val headers: Pair<String, String>)

    /** Answers from [replies] by URL. A missing one is a dead network. */
    private class FakeHttp : PlatformHttp {
        val replies = HashMap<String, Reply>()
        val calls = ArrayList<PlatformHttpCall>()
        val open = HashMap<Long, PlatformHttpCall>()
        var onRead: () -> Unit = {}
        private val sent = HashSet<Long>()
        private val cancelled = HashSet<Long>()

        override fun prepare(call: PlatformHttpCall) {
            calls += call
            open[call.id] = call
        }
        private fun reply(id: Long) = replies[open.getValue(id).url]
        override fun open(id: Long) = reply(id)
            ?.let { AndroidHttpResult(it.status, it.headers.toList()) } ?: AndroidHttpResult(errorKind = "network")
        override fun read(id: Long): AndroidHttpResult {
            onRead()
            if (id in cancelled) return AndroidHttpResult(errorKind = "cancelled")
            return AndroidHttpResult(bytes = if (sent.add(id)) reply(id)!!.body.toByteArray() else byteArrayOf())
        }
        override fun cancel(id: Long) { cancelled += id }
        override fun close(id: Long) { open -= id }
        fun sentHeader(name: String) = calls.last().headers.toMap()[name]
    }

    private val folder: File = Files.createTempDirectory("perigee-images").toFile()
    private val http = FakeHttp()
    private var now = 1_000_000_000_000L
    private fun images(download: Int = 1000, disk: Long = 100_000, localhost: Boolean = false) = RemoteImages(
        listOf("img.example.com", "*.cdn.example"), folder, http, download, disk, localhost, { now },
    )
    private var images = images()
    private var shown = ArrayList<String>()

    private fun load(url: String = URL, version: String? = null): RemoteImages.Failure? {
        shown = ArrayList()
        return images.load(url, version, RemoteImages.Call()) { shown.add(String(it.bytes)) }
            .also { assertTrue(http.open.isEmpty(), "every request is closed") }
    }

    @AfterTest fun clean() { folder.deleteRecursively() }

    @Test fun a_fresh_copy_needs_no_request_and_survives_a_restart() {
        http.replies[URL] = Reply(200, "one", "Cache-Control" to "public, max-age=60")
        assertNull(load())
        assertEquals(listOf("one"), shown)
        images = images()
        now += 59_999
        assertNull(load())
        assertEquals(listOf("one"), shown)
        assertEquals(1, http.calls.size)
        now += 1
        load()
        assertEquals(2, http.calls.size)
    }

    @Test fun an_old_copy_shows_at_once_and_is_checked_by_etag() {
        http.replies[URL] = Reply(200, "one", "ETag" to "\"1\"", "Cache-Control" to "max-age=60")
        load()
        now += 60_000
        http.replies[URL] = Reply(304, "", "Cache-Control" to "max-age=60")
        assertNull(load())
        assertEquals(listOf("one"), shown)
        assertEquals("\"1\"", http.sentHeader("If-None-Match"))
        load()
        assertEquals(2, http.calls.size, "the check made it fresh again")

        now += 60_000
        http.replies[URL] = Reply(200, "two", "ETag" to "\"2\"")
        load()
        assertEquals(listOf("one", "two"), shown)
        load()
        assertEquals("\"2\"", http.sentHeader("If-None-Match"))
    }

    @Test fun last_modified_is_the_second_choice() {
        val date = "Tue, 01 Sep 2026 10:00:00 GMT"
        http.replies[URL] = Reply(200, "one", "Last-Modified" to date, "Cache-Control" to "max-age=0")
        load()
        load()
        assertEquals(date, http.sentHeader("If-Modified-Since"))
        assertNull(http.sentHeader("If-None-Match"))
    }

    @Test fun an_image_on_screen_is_not_shown_again() {
        http.replies[URL] = Reply(200, "one")
        var version = ""
        images.load(URL, null, RemoteImages.Call()) { version = it.version; true }
        assertNull(load(version = version))
        assertEquals(emptyList(), shown)
        http.replies[URL] = Reply(200, "two")
        load(version = version)
        assertEquals(listOf("two"), shown)
    }

    @Test fun without_a_network_only_an_unrestricted_copy_shows() {
        http.replies[URL] = Reply(200, "one", "Cache-Control" to "max-age=1")
        load()
        now += 5000
        http.replies.clear()
        assertEquals(RemoteImages.Failure.NETWORK, load())
        assertEquals(listOf("one"), shown)
        for (rule in listOf("no-cache", "max-age=1, must-revalidate")) {
            http.replies[URL] = Reply(200, "two", "Cache-Control" to rule)
            load()
            now += 5000
            http.replies.clear()
            assertEquals(RemoteImages.Failure.NETWORK, load(), rule)
            assertEquals(emptyList(), shown, rule)
        }
    }

    @Test fun no_store_leaves_nothing_behind() {
        http.replies[URL] = Reply(200, "one")
        load()
        http.replies[URL] = Reply(200, "two", "Cache-Control" to "private, no-store")
        var reuse = true
        images.load(URL, null, RemoteImages.Call()) { reuse = it.reuse; true }
        assertFalse(reuse)
        assertEquals(0, folder.list()!!.size)
    }

    @Test fun only_https_and_listed_hosts_are_asked() {
        for (url in listOf(
            "http://img.example.com/a.png", "https://example.com/a.png", "https://img.example.com.evil.org/a.png",
            "https://evilcdn.example/a.png", "https://user@img.example.com/a.png", "https://", "ftp://img.example.com/a",
            "http://localhost/a.png", "https://img.example.com/" + "a".repeat(9000),
        )) assertEquals(RemoteImages.Failure.NOT_ALLOWED, load(url), url)
        assertEquals(0, http.calls.size)
        assertTrue(images.allows("https://IMG.example.com:8443/a.png?x=1"))
        assertTrue(images.allows("https://a.b.cdn.example/a") && images.allows("https://cdn.example/a"))
        images = images(localhost = true)
        assertTrue(images.allows("http://localhost:8000/a.png"))
        assertFalse(images.allows("http://img.example.com/a.png"))
    }

    @Test fun redirects_stay_on_allowed_hosts_and_shorten_the_life() {
        val target = "https://eu.cdn.example/b.png"
        http.replies[URL] = Reply(302, "", "Location" to target)
        http.replies[target] = Reply(200, "one", "ETag" to "\"1\"", "Cache-Control" to "max-age=600")
        assertNull(load())
        assertEquals(listOf("one"), shown)
        load()
        assertEquals(4, http.calls.size, "a temporary redirect is followed again")
        assertNull(http.calls[2].headers.toMap()["If-None-Match"], "the first server gave no validator")
        assertEquals("\"1\"", http.calls[3].headers.toMap()["If-None-Match"])

        http.replies[URL] = Reply(301, "", "Location" to "//eu.cdn.example/b.png")
        load()
        val before = http.calls.size
        load()
        assertEquals(before, http.calls.size)

        val loop = "https://img.example.com/loop"
        http.replies[loop] = Reply(302, "", "Location" to "/loop")
        assertEquals(RemoteImages.Failure.REFUSED, load(loop))
        for (bad in listOf("https://evil.org/x.png", "http://img.example.com/a.png", "file:///etc/hosts")) {
            http.replies[loop] = Reply(302, "", "Location" to bad)
            assertEquals(RemoteImages.Failure.NOT_ALLOWED, load(loop), bad)
        }
    }

    @Test fun a_large_or_cut_off_image_is_dropped() {
        images = images(download = 10)
        http.replies[URL] = Reply(200, "x", "Content-Length" to "11")
        assertEquals(RemoteImages.Failure.TOO_LARGE, load())
        http.replies[URL] = Reply(200, "x".repeat(11))
        assertEquals(RemoteImages.Failure.TOO_LARGE, load())
        http.replies[URL] = Reply(200, "x".repeat(4), "Content-Length" to "5")
        assertEquals(RemoteImages.Failure.NETWORK, load())
        http.replies[URL] = Reply(200, "")
        assertEquals(RemoteImages.Failure.NETWORK, load())
        assertEquals(emptyList(), shown)
        assertEquals(0, folder.listFiles()!!.size)
    }

    @Test fun the_disk_keeps_the_images_used_last() {
        images = images(disk = 1000)
        val urls = (1..3).map { "https://img.example.com/$it" }
        for (url in urls) http.replies[url] = Reply(200, "x".repeat(300), "Cache-Control" to "max-age=600")
        for (url in urls.take(2)) {
            load(url)
            now += 2000
        }
        load(urls[0])
        now += 2000
        load(urls[2])
        assertTrue(folder.listFiles()!!.sumOf { it.length() } <= 1000)
        val before = http.calls.size
        load(urls[0])
        load(urls[2])
        assertEquals(before, http.calls.size)
        load(urls[1])
        assertEquals(before + 1, http.calls.size, "the oldest one left")
    }

    @Test fun a_gone_or_broken_copy_is_removed() {
        http.replies[URL] = Reply(200, "one")
        load()
        folder.listFiles()!!.single().writeText("junk")
        load()
        assertEquals(listOf("one"), shown)
        http.replies[URL] = Reply(500)
        assertEquals(RemoteImages.Failure.REFUSED, load())
        assertEquals(listOf("one"), shown, "a server error keeps the copy")
        http.replies[URL] = Reply(404)
        load()
        assertEquals(0, folder.list()!!.size)
    }

    @Test fun bytes_that_are_no_image_are_not_kept() {
        http.replies[URL] = Reply(200, "<html>", "Cache-Control" to "max-age=60")
        assertEquals(RemoteImages.Failure.REFUSED, images.load(URL, null, RemoteImages.Call()) { false })
        assertEquals(0, folder.list()!!.size)
        load()
        // A decoder that changed its mind gets the bytes from the server once more.
        assertEquals(RemoteImages.Failure.REFUSED, images.load(URL, null, RemoteImages.Call()) { false })
        assertEquals(3, http.calls.size)
        assertEquals(0, folder.list()!!.size)
    }

    @Test fun clear_and_cancel_reach_a_running_load() {
        http.replies[URL] = Reply(200, "one", "Cache-Control" to "max-age=60")
        http.onRead = { images.clear() }
        assertNull(load())
        assertEquals(listOf("one"), shown)
        assertEquals(0, folder.list()!!.size)

        val call = RemoteImages.Call()
        http.onRead = { call.cancel() }
        assertEquals(RemoteImages.Failure.CANCELLED, images.load(URL, null, call) { error("shown") })
        assertTrue(http.open.isEmpty())
        val before = http.calls.size
        assertEquals(RemoteImages.Failure.CANCELLED, images.load(URL, null, call) { error("shown") })
        assertTrue(http.calls.size <= before + 1)
    }

    @Test fun freshness_follows_the_headers() {
        fun life(vararg headers: Pair<String, String>, status: Int = 200) =
            (RemoteImages.freshness(status, headers.toList(), now).until - now) / 1000
        val date = "Date" to "Tue, 01 Sep 2026 10:00:00 GMT"
        assertEquals(60, life("cache-control" to "Public, Max-Age=60"))
        assertEquals(40, life("Cache-Control" to "max-age=60", "Age" to "20"))
        assertEquals(60, life("Cache-Control" to "max-age=60", "Expires" to "0"))
        assertEquals(0, life("Cache-Control" to "max-age=60, no-cache"))
        assertEquals(0, life("Cache-Control" to "max-age=soon"))
        assertEquals(0, life("Cache-Control" to "max-age=60", "Vary" to "*"))
        assertEquals(3600, life(date, "Expires" to "Tue, 01 Sep 2026 11:00:00 GMT"))
        assertEquals(0, life(date, "Expires" to "-1"))
        assertEquals(360, life(date, "Last-Modified" to "Tue, 01 Sep 2026 09:00:00 GMT"))
        assertEquals(86_400, life(date, "Last-Modified" to "Tue, 01 Sep 2020 09:00:00 GMT"))
        assertEquals(0, life())
        assertEquals(365L * 86_400, life("Cache-Control" to "max-age=99999999999"))
        assertEquals(0, life(status = 302))
        assertEquals(365L * 86_400, life(status = 308))
        assertFalse(RemoteImages.freshness(200, listOf("Cache-Control" to "no-store"), now).store)
        assertTrue(RemoteImages.freshness(200, listOf("Cache-Control" to "must-revalidate, max-age=5"), now).checkFirst)
    }
}
