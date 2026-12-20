package dev.example.chiphost

import dev.perigee.api.ErrorCode
import dev.perigee.api.PerigeeException
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class DevClientTest {
    @Test
    fun rfc6455AcceptVectorAndJsonRoundTrip() {
        assertEquals(
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=",
            WsConnection.websocketAccept("dGhlIHNhbXBsZSBub25jZQ=="),
        )
        assertEquals(java.math.BigInteger("14816135413668427887"), DevJson.parse("14816135413668427887"))
        val tricky = "line1\nline2\t\"quoted\"\\slash\u0001end"
        assertEquals(tricky, DevJson.parse(DevJson.quote(tricky)))
    }

    @Test
    fun handshakeOmitsOriginAndBridgesReloadRejectedAndInspector() {
        val statuses = LinkedBlockingQueue<DevStatus>()
        val receivedCandidates = CopyOnWriteArrayList<ByteArray>()
        var failNextReload = false
        var failNextInspect = false
        val inspectPayload =
            """{"surface":1,"mount_gen":1,"rev":3,"env_rev":2,"reload_state":"fresh","tree":[{"id":1,"component":"@perigee/view"}]}"""

        val target = object : DevTarget {
            override fun reloadCandidate(candidate: ByteArray): String {
                receivedCandidates += candidate
                if (failNextReload) {
                    failNextReload = false
                    throw PerigeeException(ErrorCode.Full, "over memory budget")
                }
                return "b".repeat(64)
            }

            override fun inspect(surface: Int): String {
                assertEquals(1, surface)
                if (failNextInspect) {
                    failNextInspect = false
                    throw PerigeeException(ErrorCode.Unavailable, "release mode")
                }
                return inspectPayload
            }
        }

        val serverErrors = CopyOnWriteArrayList<Throwable>()
        val handshakeHeaders = CopyOnWriteArrayList<String>()

        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val serverThread = thread(name = "test-dev-server") {
                try {
                    server.accept().use { socket ->
                        socket.soTimeout = 5_000
                        val input = BufferedInputStream(socket.getInputStream())
                        val output = BufferedOutputStream(socket.getOutputStream())

                        val reqLines = readHttpLines(input)
                        handshakeHeaders += reqLines
                        val key = reqLines.first { it.lowercase().startsWith("sec-websocket-key:") }
                            .substringAfter(':').trim()
                        val accept = WsConnection.websocketAccept(key)
                        val response = "HTTP/1.1 101 Switching Protocols\r\n" +
                            "Upgrade: websocket\r\n" +
                            "Connection: Upgrade\r\n" +
                            "Sec-WebSocket-Accept: $accept\r\n\r\n"
                        output.write(response.toByteArray(Charsets.US_ASCII))
                        output.flush()

                        // 1. Expect masked host_hello from Android client.
                        val hello = readMaskedClientFrame(input)
                        assertEquals(0x1, hello.opcode)
                        @Suppress("UNCHECKED_CAST")
                        val helloMap = DevJson.parse(String(hello.payload, Charsets.UTF_8)) as Map<String, Any?>
                        assertEquals("host_hello", helloMap["kind"])
                        writeServerFrame(output, fin = true, opcode = 0x1, payload = """{"kind":"host_ack"}""".toByteArray())

                        // 2. Ping -> Pong round trip.
                        val pingData = "perigee-ping".toByteArray()
                        writeServerFrame(output, fin = true, opcode = 0x9, payload = pingData)
                        val pong = readMaskedClientFrame(input)
                        assertEquals(0xA, pong.opcode)
                        assertContentEquals(pingData, pong.payload)

                        // 3. Fragmented reload event with interleaved Ping in the middle.
                        val bundleV1 = byteArrayOf(10, 20, 30, 40, 50)
                        val reloadJson =
                            """{"kind":"reload","revision":1,"hash":"${"b".repeat(64)}","stale":false,"bundle_base64":"${Base64.getEncoder().encodeToString(bundleV1)}"}"""
                        val reloadBytes = reloadJson.toByteArray(Charsets.UTF_8)
                        val split = reloadBytes.size / 2
                        writeServerFrame(output, fin = false, opcode = 0x1, payload = reloadBytes.copyOfRange(0, split))
                        writeServerFrame(output, fin = true, opcode = 0x9, payload = "mid".toByteArray())
                        val midPong = readMaskedClientFrame(input)
                        assertEquals(0xA, midPong.opcode)
                        assertContentEquals("mid".toByteArray(), midPong.payload)
                        writeServerFrame(output, fin = true, opcode = 0x0, payload = reloadBytes.copyOfRange(split, reloadBytes.size))

                        // 4. Rejected update marks client stale without touching active build.
                        val rejectedJson =
                            """{"kind":"rejected","stale":true,"phase":"syntax","message":"bad token","last_valid_hash":"${"b".repeat(64)}"}"""
                        writeServerFrame(output, fin = true, opcode = 0x1, payload = rejectedJson.toByteArray(Charsets.UTF_8))

                        // 5. Inspector request -> client calls target.inspect(1) and replies with JSON object payload.
                        val inspectReq = """{"kind":"inspect_request","id":"req-42","sections":["tree","props","rects"]}"""
                        writeServerFrame(output, fin = true, opcode = 0x1, payload = inspectReq.toByteArray(Charsets.UTF_8))
                        val inspectResp = readMaskedClientFrame(input)
                        assertEquals(0x1, inspectResp.opcode)
                        @Suppress("UNCHECKED_CAST")
                        val respMap = DevJson.parse(String(inspectResp.payload, Charsets.UTF_8)) as Map<String, Any?>
                        assertEquals("inspect_response", respMap["kind"])
                        assertEquals("req-42", respMap["id"])
                        @Suppress("UNCHECKED_CAST")
                        val payloadObj = respMap["payload"] as Map<String, Any?>
                        assertEquals(1L, payloadObj["surface"])
                        assertEquals("fresh", payloadObj["reload_state"])

                        // 6. BoltFFI reload failure keeps connection alive and reports stale.
                        failNextReload = true
                        val reloadV2 =
                            """{"kind":"reload","revision":2,"hash":"${"c".repeat(64)}","stale":false,"bundle_base64":"${Base64.getEncoder().encodeToString(byteArrayOf(1, 2))}"}"""
                        writeServerFrame(output, fin = true, opcode = 0x1, payload = reloadV2.toByteArray(Charsets.UTF_8))

                        // 7. BoltFFI inspect failure returns structured error payload instead of hanging.
                        failNextInspect = true
                        val inspectReq2 = """{"kind":"inspect_request","id":"req-43","sections":["tree"]}"""
                        writeServerFrame(output, fin = true, opcode = 0x1, payload = inspectReq2.toByteArray(Charsets.UTF_8))
                        val inspectResp2 = readMaskedClientFrame(input)
                        @Suppress("UNCHECKED_CAST")
                        val respMap2 = DevJson.parse(String(inspectResp2.payload, Charsets.UTF_8)) as Map<String, Any?>
                        assertEquals("inspect_response", respMap2["kind"])
                        assertEquals("req-43", respMap2["id"])
                        @Suppress("UNCHECKED_CAST")
                        val errPayload = respMap2["payload"] as Map<String, Any?>
                        assertEquals("unavailable", errPayload["code"])

                        // 8. Unmasked binary frame > 125 bytes (16-bit length header).
                        val largeBundle = ByteArray(300) { i -> (i % 251).toByte() }
                        writeServerFrame(output, fin = true, opcode = 0x2, payload = largeBundle)

                        // 9. Clean close handshake.
                        writeServerFrame(output, fin = true, opcode = 0x8, payload = byteArrayOf(0x03, 0xE8.toByte()))
                        val closeAck = readMaskedClientFrame(input)
                        assertEquals(0x8, closeAck.opcode)
                    }
                } catch (error: Throwable) {
                    serverErrors += error
                }
            }

            val client = DevClient(
                host = "127.0.0.1",
                port = server.localPort,
                target = target,
                surface = 1,
                onStatus = { statuses.put(it) },
            )
            client.start()
            assertTrue(client.awaitStopped(5_000), "client should exit after server Close")
            serverThread.join(5_000)
            client.close()
        }

        assertEquals(emptyList(), serverErrors, "server errors: $serverErrors")
        assertFalse(
            handshakeHeaders.any { it.lowercase().startsWith("origin:") },
            "Android dev client must not send an Origin header: $handshakeHeaders",
        )
        assertEquals(3, receivedCandidates.size)
        assertContentEquals(byteArrayOf(10, 20, 30, 40, 50), receivedCandidates[0])
        assertContentEquals(byteArrayOf(1, 2), receivedCandidates[1])
        assertEquals(300, receivedCandidates[2].size)

        val seen = ArrayList<DevStatus>()
        statuses.drainTo(seen)
        assertTrue(seen.contains(DevStatus.Connected), "seen=$seen")
        assertTrue(seen.contains(DevStatus.Fresh("b".repeat(64), 1L)), "seen=$seen")
        assertTrue(seen.contains(DevStatus.Stale("syntax", "bad token", "b".repeat(64))), "seen=$seen")
        assertTrue(seen.any { it is DevStatus.Stale && it.phase == "full" }, "seen=$seen")
        assertTrue(seen.contains(DevStatus.Fresh("b".repeat(64), null)), "seen=$seen")
        assertTrue(seen.last() is DevStatus.Disconnected, "seen=$seen")
    }

    @Test
    fun skipsRedundantInitialReloadMatchingLoadedHashAndRecoversAfterStale() {
        val initialHash = "a".repeat(64)
        val statuses = LinkedBlockingQueue<DevStatus>()
        val reloads = CopyOnWriteArrayList<ByteArray>()
        val target = object : DevTarget {
            override fun reloadCandidate(candidate: ByteArray): String {
                reloads += candidate
                return initialHash
            }

            override fun inspect(surface: Int): String = "{}"
        }

        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val serverThread = thread(name = "test-initial-hash-server") {
                server.accept().use { socket ->
                    val input = BufferedInputStream(socket.getInputStream())
                    val output = BufferedOutputStream(socket.getOutputStream())
                    val reqLines = readHttpLines(input)
                    val key = reqLines.first { it.lowercase().startsWith("sec-websocket-key:") }
                        .substringAfter(':').trim()
                    val accept = WsConnection.websocketAccept(key)
                    output.write(
                        (
                            "HTTP/1.1 101 Switching Protocols\r\n" +
                                "Upgrade: websocket\r\n" +
                                "Connection: Upgrade\r\n" +
                                "Sec-WebSocket-Accept: $accept\r\n\r\n"
                            ).toByteArray(Charsets.US_ASCII),
                    )
                    output.flush()
                    readMaskedClientFrame(input) // host_hello

                    val sameBundle = """{"kind":"reload","revision":1,"hash":"$initialHash","stale":false,"bundle_base64":"${Base64.getEncoder().encodeToString(byteArrayOf(7))}"}"""
                    writeServerFrame(output, fin = true, opcode = 0x1, payload = sameBundle.toByteArray())

                    val rejected = """{"kind":"rejected","stale":true,"phase":"syntax","message":"broken","last_valid_hash":"$initialHash"}"""
                    writeServerFrame(output, fin = true, opcode = 0x1, payload = rejected.toByteArray())

                    // Fixing back to the same hash after a rejection must recover and emit Fresh.
                    writeServerFrame(output, fin = true, opcode = 0x1, payload = sameBundle.toByteArray())
                    writeServerFrame(output, fin = true, opcode = 0x8, payload = byteArrayOf(0x03, 0xE8.toByte()))
                    readMaskedClientFrame(input) // close ack
                }
            }
            val client = DevClient(
                host = "127.0.0.1",
                port = server.localPort,
                target = target,
                surface = 1,
                initialHash = initialHash,
                onStatus = { statuses.put(it) },
            )
            client.start()
            assertTrue(client.awaitStopped(5_000))
            serverThread.join(5_000)
            client.close()
        }

        assertEquals(1, reloads.size, "initial matching hash must be skipped, recovery after stale must run")
        val seen = ArrayList<DevStatus>()
        statuses.drainTo(seen)
        val staleIdx = seen.indexOfFirst { it is DevStatus.Stale }
        val freshIdx = seen.indexOfFirst { it is DevStatus.Fresh }
        assertTrue(staleIdx >= 0 && freshIdx > staleIdx, "Fresh must only fire after Stale recovery: $seen")
    }

    @Test
    fun rejectsForbiddenAndInvalidHandshakeCleanly() {
        val responses = listOf(
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: wrong\r\n\r\n",
        )
        for (rawResponse in responses) {
            val statuses = LinkedBlockingQueue<DevStatus>()
            var touched = false
            val target = object : DevTarget {
                override fun reloadCandidate(candidate: ByteArray): String {
                    touched = true
                    return ""
                }

                override fun inspect(surface: Int): String {
                    touched = true
                    return "{}"
                }
            }
            ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
                val serverThread = thread(name = "test-reject-server") {
                    server.accept().use { socket: Socket ->
                        val input = BufferedInputStream(socket.getInputStream())
                        readHttpLines(input)
                        val output = socket.getOutputStream()
                        output.write(rawResponse.toByteArray(Charsets.US_ASCII))
                        output.flush()
                    }
                }
                val client = DevClient("127.0.0.1", server.localPort, target, onStatus = { statuses.put(it) })
                client.start()
                assertTrue(client.awaitStopped(5_000))
                serverThread.join(5_000)
                client.close()
            }
            assertFalse(touched, "target must not be invoked on failed handshake")
            val last = generateSequence { statuses.poll(100, TimeUnit.MILLISECONDS) }.last()
            assertTrue(last is DevStatus.Disconnected, "expected Disconnected, got $last")
        }
    }

    @Test
    fun closeInterruptsStalledHandshakePromptly() {
        val accepted = CountDownLatch(1)
        val releaseServer = CountDownLatch(1)
        val statuses = LinkedBlockingQueue<DevStatus>()
        var touched = false
        val target = object : DevTarget {
            override fun reloadCandidate(candidate: ByteArray): String {
                touched = true
                return ""
            }

            override fun inspect(surface: Int): String {
                touched = true
                return "{}"
            }
        }

        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val serverThread = thread(name = "test-stalled-handshake-server") {
                runCatching {
                    server.accept().use { socket ->
                        accepted.countDown()
                        // Stall during HTTP handshake without sending any response bytes.
                        releaseServer.await(5, TimeUnit.SECONDS)
                        socket.close()
                    }
                }
            }
            val client = DevClient(
                host = "127.0.0.1",
                port = server.localPort,
                target = target,
                connectTimeoutMs = 30_000,
                onStatus = { statuses.put(it) },
            )
            try {
                client.start()
                assertTrue(accepted.await(2, TimeUnit.SECONDS), "server should accept TCP socket")
                client.close()
                assertTrue(client.awaitStopped(2_000), "close() must interrupt stalled handshake promptly")
            } finally {
                releaseServer.countDown()
                serverThread.join(5_000)
                client.close()
            }
        }

        assertFalse(touched, "target must not be invoked on closed handshake")
        val seen = ArrayList<DevStatus>()
        statuses.drainTo(seen)
        assertTrue(seen.lastOrNull() is DevStatus.Disconnected, "expected Disconnected, got $seen")
    }

    @Test
    fun stalledHandshakeTimesOutCleanly() {
        val releaseServer = CountDownLatch(1)
        val statuses = LinkedBlockingQueue<DevStatus>()
        val target = object : DevTarget {
            override fun reloadCandidate(candidate: ByteArray): String = error("unexpected reload")
            override fun inspect(surface: Int): String = error("unexpected inspect")
        }

        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val serverThread = thread(name = "test-timeout-handshake-server") {
                runCatching {
                    server.accept().use { socket ->
                        releaseServer.await(5, TimeUnit.SECONDS)
                        socket.close()
                    }
                }
            }
            val client = DevClient(
                host = "127.0.0.1",
                port = server.localPort,
                target = target,
                connectTimeoutMs = 150,
                onStatus = { statuses.put(it) },
            )
            try {
                client.start()
                assertTrue(client.awaitStopped(2_000), "stalled HTTP handshake must time out cleanly")
            } finally {
                releaseServer.countDown()
                serverThread.join(5_000)
                client.close()
            }
        }

        val seen = ArrayList<DevStatus>()
        statuses.drainTo(seen)
        assertTrue(seen.lastOrNull() is DevStatus.Disconnected, "expected Disconnected, got $seen")
    }

    @Test
    fun rejectsInvalidUtf8InTextAndCloseFrames() {
        val invalidFrames = listOf(
            // Invalid UTF-8 text frame: 0xFF 0xFE
            Pair(0x1, byteArrayOf('{'.code.toByte(), 0xFF.toByte(), 0xFE.toByte(), '}'.code.toByte())),
            // Invalid UTF-8 in Close frame reason: code 1000 + 0xC3 0x28
            Pair(0x8, byteArrayOf(0x03, 0xE8.toByte(), 0xC3.toByte(), 0x28.toByte())),
        )
        for ((opcode, payload) in invalidFrames) {
            val statuses = LinkedBlockingQueue<DevStatus>()
            var touched = false
            val target = object : DevTarget {
                override fun reloadCandidate(candidate: ByteArray): String {
                    touched = true
                    return ""
                }

                override fun inspect(surface: Int): String {
                    touched = true
                    return "{}"
                }
            }

            ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
                val serverThread = thread(name = "test-invalid-utf8-server") {
                    runCatching {
                        server.accept().use { socket ->
                            socket.soTimeout = 5_000
                            val input = BufferedInputStream(socket.getInputStream())
                            val output = BufferedOutputStream(socket.getOutputStream())
                            val reqLines = readHttpLines(input)
                            val key = reqLines.first { it.lowercase().startsWith("sec-websocket-key:") }
                                .substringAfter(':').trim()
                            val accept = WsConnection.websocketAccept(key)
                            output.write(
                                (
                                    "HTTP/1.1 101 Switching Protocols\r\n" +
                                        "Upgrade: websocket\r\n" +
                                        "Connection: Upgrade\r\n" +
                                        "Sec-WebSocket-Accept: $accept\r\n\r\n"
                                    ).toByteArray(Charsets.US_ASCII),
                            )
                            output.flush()
                            readMaskedClientFrame(input) // host_hello
                            writeServerFrame(output, fin = true, opcode = opcode, payload = payload)
                        }
                    }
                }
                val client = DevClient(
                    host = "127.0.0.1",
                    port = server.localPort,
                    target = target,
                    onStatus = { statuses.put(it) },
                )
                client.start()
                assertTrue(client.awaitStopped(5_000), "client must exit on invalid UTF-8 frame (opcode=$opcode)")
                serverThread.join(5_000)
                client.close()
            }

            assertFalse(touched, "target must not be called on invalid UTF-8")
            val seen = ArrayList<DevStatus>()
            statuses.drainTo(seen)
            assertFalse(seen.any { it is DevStatus.Stale }, "invalid UTF-8 must fail framing before JSON: $seen")
            val last = seen.lastOrNull() as? DevStatus.Disconnected
            assertTrue(
                last != null && last.reason.contains("UTF-8", ignoreCase = true),
                "expected UTF-8 disconnect reason for opcode=$opcode, got $seen",
            )
        }
    }

    @Test
    fun acceptsEmptyReasonPhraseAndSplitDuplicateConnectionHeaders() {
        val statuses = LinkedBlockingQueue<DevStatus>()
        val serverErrors = CopyOnWriteArrayList<Throwable>()
        val target = object : DevTarget {
            override fun reloadCandidate(candidate: ByteArray): String = ""
            override fun inspect(surface: Int): String = "{}"
        }

        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val serverThread = thread(name = "test-http-edge-server") {
                try {
                    server.accept().use { socket ->
                        socket.soTimeout = 5_000
                        val input = BufferedInputStream(socket.getInputStream())
                        val output = BufferedOutputStream(socket.getOutputStream())
                        val reqLines = readHttpLines(input)
                        val key = reqLines.first { it.lowercase().startsWith("sec-websocket-key:") }
                            .substringAfter(':').trim()
                        val accept = WsConnection.websocketAccept(key)
                        val response = "HTTP/1.1 101\r\n" +
                            "Upgrade: websocket\r\n" +
                            "Connection: Upgrade\r\n" +
                            "Connection: keep-alive\r\n" +
                            "Sec-WebSocket-Accept: $accept\r\n\r\n"
                        output.write(response.toByteArray(Charsets.US_ASCII))
                        output.flush()

                        val hello = readMaskedClientFrame(input)
                        assertEquals(0x1, hello.opcode)
                        writeServerFrame(output, fin = true, opcode = 0x8, payload = byteArrayOf(0x03, 0xE8.toByte()))
                        val closeAck = readMaskedClientFrame(input)
                        assertEquals(0x8, closeAck.opcode)
                    }
                } catch (error: Throwable) {
                    serverErrors += error
                }
            }

            val client = DevClient(
                host = "127.0.0.1",
                port = server.localPort,
                target = target,
                onStatus = { statuses.put(it) },
            )
            client.start()
            assertTrue(client.awaitStopped(5_000), "client should complete handshake and close cleanly")
            serverThread.join(5_000)
            client.close()
        }

        assertEquals(emptyList(), serverErrors, "server errors: $serverErrors")
        val seen = ArrayList<DevStatus>()
        statuses.drainTo(seen)
        assertTrue(seen.contains(DevStatus.Connected), "expected Connected status, got $seen")
    }

    @Test
    fun rejectsMalformedUnicodeEscapesLeadingZeroesAndNonFiniteNumbers() {
        val malformed = listOf(
            "\"\\u+041\"",
            "\"\\u-041\"",
            "\"\\u004g\"",
            "01",
            "-01",
            "1e9999",
            "-1e9999",
            "1.",
            "1e+",
        )
        for (input in malformed) {
            assertFailsWith<IllegalArgumentException>("expected failure for JSON input: $input") {
                DevJson.parse(input)
            }
        }
        assertEquals(0L, DevJson.parse("0"))
        assertEquals(0L, DevJson.parse("-0"))
        assertEquals(0.5, DevJson.parse("0.5"))
        assertEquals(0.0, DevJson.parse("0e0"))
    }

    private data class ClientFrame(val opcode: Int, val payload: ByteArray)

    private fun readHttpLines(input: InputStream): List<String> {
        val lines = ArrayList<String>()
        val buf = ByteArrayOutputStream()
        while (true) {
            val b = input.read()
            if (b < 0) throw EOFException("EOF in HTTP headers")
            if (b == '\n'.code) {
                val raw = buf.toByteArray()
                buf.reset()
                val end = if (raw.isNotEmpty() && raw[raw.size - 1] == '\r'.code.toByte()) raw.size - 1 else raw.size
                if (end == 0) return lines
                lines += String(raw, 0, end, Charsets.US_ASCII)
            } else {
                buf.write(b)
            }
        }
    }

    private fun readMaskedClientFrame(input: InputStream): ClientFrame {
        val head = readBytes(input, 2)
        val b0 = head[0].toInt() and 0xFF
        val b1 = head[1].toInt() and 0xFF
        assertTrue((b1 and 0x80) != 0, "client frames must be masked")
        val opcode = b0 and 0x0F
        val lenCode = b1 and 0x7F
        val len = when (lenCode) {
            in 0..125 -> lenCode
            126 -> {
                val ext = readBytes(input, 2)
                ((ext[0].toInt() and 0xFF) shl 8) or (ext[1].toInt() and 0xFF)
            }
            else -> error("unexpected length code $lenCode")
        }
        val mask = readBytes(input, 4)
        val payload = readBytes(input, len)
        for (i in payload.indices) {
            payload[i] = (payload[i].toInt() xor mask[i and 3].toInt()).toByte()
        }
        return ClientFrame(opcode, payload)
    }

    private fun writeServerFrame(output: OutputStream, fin: Boolean, opcode: Int, payload: ByteArray) {
        output.write((if (fin) 0x80 else 0x00) or (opcode and 0x0F))
        when {
            payload.size <= 125 -> output.write(payload.size)
            payload.size <= 0xFFFF -> {
                output.write(126)
                output.write((payload.size ushr 8) and 0xFF)
                output.write(payload.size and 0xFF)
            }
            else -> error("frame too large for test helper")
        }
        output.write(payload)
        output.flush()
    }

    private fun readBytes(input: InputStream, count: Int): ByteArray {
        val out = ByteArray(count)
        var off = 0
        while (off < count) {
            val n = input.read(out, off, count - off)
            if (n < 0) throw EOFException("unexpected EOF")
            off += n
        }
        return out
    }
}
