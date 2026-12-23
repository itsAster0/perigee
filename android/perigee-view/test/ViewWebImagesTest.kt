package dev.perigee.view

import dev.perigee.api.AndroidHttpResult
import dev.perigee.api.PlatformHttp
import dev.perigee.api.PlatformHttpCall
import dev.perigee.api.RemoteImages
import java.nio.file.Files
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val URL = "https://img.example.com/a.png"

class ViewWebImagesTest {
    private class FakeHttp : PlatformHttp {
        var body: String? = "one"
        var headers = listOf("Cache-Control" to "max-age=1")
        var requests = 0
        private val sent = HashSet<Long>()
        override fun prepare(call: PlatformHttpCall) { requests += 1 }
        override fun open(id: Long) =
            if (body == null) AndroidHttpResult(errorKind = "network") else AndroidHttpResult(200, headers)
        override fun read(id: Long) =
            AndroidHttpResult(bytes = if (sent.add(id)) body!!.toByteArray() else byteArrayOf())
        override fun cancel(id: Long) = Unit
        override fun close(id: Long) = Unit
    }

    private val folder = Files.createTempDirectory("perigee-web").toFile()
    private val http = FakeHttp()
    private var now = 1_000_000L
    private val pool = ArrayDeque<Runnable>()
    private val main = ArrayDeque<Runnable>()
    private val memory = HashMap<String, String>()
    private val failures = ArrayList<RemoteImages.Failure>()
    private val images = WebImages(
        { now }, pool::add, main::add,
        { bytes -> String(bytes).also { check(it != "broken") } },
        memory::get, { url, image -> memory[url] = image }, { _, failure -> failures += failure },
    ).apply { source = RemoteImages(listOf("img.example.com"), folder, http, clock = { now }) }
    private val seen = ArrayList<String?>()

    private fun settle() {
        while (pool.isNotEmpty() || main.isNotEmpty()) (pool.removeFirstOrNull() ?: main.removeFirst()).run()
    }
    private fun bind(): List<String?> {
        seen.clear()
        images.request(URL) { seen += it }
        settle()
        return seen.toList()
    }

    @AfterTest fun clean() { folder.deleteRecursively() }

    @Test fun without_a_loader_the_placeholder_stays() {
        images.source = null
        assertEquals(listOf(null), bind())
        assertTrue(isWebImageSource(" HTTPS://a") && isWebImageSource("http://a"))
        assertFalse(isWebImageSource("hero") || isWebImageSource("file:///a") || isWebImageSource("perigee-file://f"))
    }

    @Test fun a_decoded_image_serves_a_minute_and_is_then_checked() {
        assertEquals(listOf("one"), bind())
        http.body = "two"
        now += WebImages.RECHECK_MS - 1
        assertEquals(listOf("one"), bind())
        assertEquals(1, http.requests)
        now += 1
        assertEquals(listOf("one", "two"), bind())
        now += WebImages.RECHECK_MS
        assertEquals(listOf("two"), bind(), "an unchanged image isn't decoded again")
        assertEquals(3, http.requests)
    }

    @Test fun rows_of_one_image_share_the_download() {
        val rows = List(3) { ArrayList<String?>() }
        val requests = rows.map { row -> images.request(URL) { row += it } }
        requests[1].cancel()
        settle()
        assertEquals(listOf("one/", "/", "one/"), rows.map { it.joinToString("") + "/" })
        assertEquals(1, http.requests)
    }

    @Test fun a_download_that_nobody_waits_for_stops() {
        val first = images.request(URL) { error("cancelled") }
        first.cancel()
        // A new row for the same image starts again instead of joining the stopped one.
        assertEquals(listOf("one"), bind())
        first.cancel()
        images.request("$URL?2") { error("cancelled") }.cancel()
        settle()
        assertEquals(1, http.requests)
        assertEquals(emptyList(), failures)
    }

    @Test fun a_failure_rests_and_then_tries_again() {
        http.body = null
        assertEquals(listOf(null), bind())
        assertEquals(listOf(null), bind())
        assertEquals(1, http.requests)
        assertEquals(listOf(RemoteImages.Failure.NETWORK), failures)
        http.body = "one"
        now += WebImages.RETRY_MS
        assertEquals(listOf("one"), bind())
        // A failed check keeps the image.
        http.body = null
        now += WebImages.RECHECK_MS
        assertEquals(listOf("one", null), bind())
        assertEquals(listOf("one"), bind())
        assertEquals(3, http.requests)
    }

    @Test fun an_image_that_must_be_checked_waits_for_its_server() {
        http.headers = listOf("Cache-Control" to "no-cache")
        assertEquals(listOf("one"), bind())
        assertEquals(listOf("one"), bind(), "within a minute it is the same image")
        now += WebImages.RECHECK_MS
        assertEquals(listOf("one"), bind())
        assertEquals(2, http.requests)
        http.body = null
        now += WebImages.RECHECK_MS
        assertEquals(listOf(null), bind())
        assertEquals(listOf(null), bind())
    }

    @Test fun no_store_and_broken_images_leave_nothing() {
        http.headers = listOf("Cache-Control" to "no-store")
        assertEquals(listOf("one"), bind())
        assertTrue(memory.isEmpty())
        assertEquals(listOf("one"), bind())
        assertEquals(2, http.requests)
        http.headers = emptyList()
        http.body = "broken"
        assertEquals(listOf(null), bind())
        assertEquals(listOf(RemoteImages.Failure.REFUSED), failures)
        assertEquals(0, folder.list()!!.size)
    }

    @Test fun forgetting_also_covers_a_running_download() {
        images.request(URL) { seen += it }
        pool.removeFirst().run()
        images.forget()
        main.addFirst(main.removeLast())
        settle()
        assertEquals(listOf<String?>("one"), seen)
        assertTrue(memory.isEmpty())
        images.clearDisk()
        settle()
        assertEquals(0, folder.list()!!.size)
        assertEquals(listOf("one"), bind())
        assertEquals(2, http.requests)
    }
}
