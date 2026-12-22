package dev.perigee.api

import com.sun.net.httpserver.HttpServer
import java.io.ByteArrayOutputStream
import java.net.InetSocketAddress
import java.util.zip.DeflaterOutputStream
import java.util.zip.GZIPOutputStream
import javax.crypto.KeyGenerator
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFails
import kotlin.test.assertFalse

class NativeHostTest {
    @Test
    fun wrapsAndAuthenticatesMaster() {
        val key = KeyGenerator.getInstance("AES").generateKey()
        val master = ByteArray(32) { it.toByte() }
        val blob = AndroidDeviceKeyProvider.wrap(key, master)
        assertFalse(blob.contentEquals(master))
        assertContentEquals(master, AndroidDeviceKeyProvider.unwrap(key, blob))
        blob[13] = 0
        blob[14] = (blob[14].toInt() xor 1).toByte()
        assertFails { AndroidDeviceKeyProvider.unwrap(key, blob) }
        assertFails { AndroidDeviceKeyProvider.unwrap(key, byteArrayOf()) }
    }

    @Test
    fun singleHopDecodingCancellationAndLimit() {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val payload = ByteArray(2048) { 42 }
        server.createContext("/") { exchange ->
            exchange.use {
                val encoding = it.requestURI.path.drop(1)
                val buffer = ByteArrayOutputStream()
                val stream = if (encoding == "gzip") GZIPOutputStream(buffer) else DeflaterOutputStream(buffer)
                stream.use { out -> out.write(payload) }
                it.responseHeaders.add("Content-Encoding", encoding)
                it.responseHeaders.add("Location", "/other")
                it.responseHeaders.add("Set-Cookie", "a=1")
                it.responseHeaders.add("Set-Cookie", "b=2")
                it.sendResponseHeaders(302, buffer.size().toLong())
                it.responseBody.write(buffer.toByteArray())
            }
        }
        server.start()
        try {
            val client = AndroidPlatformHttpClient()
            fun prepare(encoding: String, limit: Int) {
                client.prepare(PlatformHttpCall(1, "GET", "http://127.0.0.1:${server.address.port}/$encoding",
                    emptyList(), byteArrayOf(), 5000, limit))
            }
            for (encoding in listOf("gzip", "deflate")) {
                prepare(encoding, payload.size)
                val head = client.open(1)
                assertEquals(302, head.status)
                assertEquals(2, head.headers.count { it.first.equals("set-cookie", true) })
                assertContentEquals(payload, client.read(1).bytes)
                assertEquals(0, client.read(1).bytes.size)
                client.close(1)
            }
            prepare("gzip", 1)
            client.open(1)
            assertEquals("too_large", client.read(1).errorKind)
            client.close(1)
            prepare("gzip", 10)
            client.cancel(1)
            assertEquals("cancelled", client.open(1).errorKind)
            client.close(1)
        } finally {
            server.stop(0)
        }
    }
}
