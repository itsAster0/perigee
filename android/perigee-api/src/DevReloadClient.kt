package dev.perigee.api

import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.net.URI
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

/** Transport-neutral debug hot-reload and inspection target implemented by [BoltFfiEngine]. */
public interface DevReloadTarget {
    public fun reloadCandidate(candidate: ByteArray): String
    public fun inspect(surface: Int = 1): String
}

/** Latest status emitted by [DevReloadClient]. */
public sealed interface DevReloadStatus {
    public data object Connecting : DevReloadStatus
    public data object Connected : DevReloadStatus
    public data class Fresh(val hash: String, val revision: Long?) : DevReloadStatus
    public data class Stale(val phase: String, val message: String, val lastValidHash: String?) : DevReloadStatus
    public data class Disconnected(val reason: String) : DevReloadStatus
}

/**
 * Debug-only hot-reload and inspector client speaking the `perigee dev` RFC 6455 WebSocket
 * protocol (`ws://127.0.0.1:8089` / `ws://10.0.2.2:8089`).
 *
 * Instantiate only in debug builds; release builds should never construct or start this client.
 */
public class DevReloadClient(
    private val host: String,
    private val port: Int = DEFAULT_PORT,
    private val target: DevReloadTarget,
    private val surface: Int = 1,
    initialHash: String? = null,
    private val reconnect: Boolean = true,
    private val connectTimeoutMs: Int = 5_000,
    private val onStatus: (DevReloadStatus) -> Unit = {},
) : AutoCloseable {
    private val started = AtomicBoolean(false)
    private val closed = AtomicBoolean(false)
    private val pendingSocket = AtomicReference<Socket?>(null)
    private val activeConnection = AtomicReference<DevWsConnection?>(null)
    private val stopped = CountDownLatch(1)
    private val retryWakeup = CountDownLatch(1)
    private var lastAppliedHash: String? = initialHash
    private var stale: Boolean = false

    public fun start() {
        if (!started.compareAndSet(false, true)) return
        thread(name = "perigee-dev-reload", isDaemon = true) {
            try {
                runLoop()
            } finally {
                stopped.countDown()
            }
        }
    }

    private fun runLoop() {
        var backoffMs = 500L
        while (!closed.get()) {
            onStatus(DevReloadStatus.Connecting)
            val connection = try {
                DevWsConnection.connect(host, port, connectTimeoutMs) { socket ->
                    pendingSocket.set(socket)
                    if (closed.get()) {
                        pendingSocket.compareAndSet(socket, null)
                        runCatching { socket.close() }
                        throw IOException("closed")
                    }
                }
            } catch (error: Exception) {
                pendingSocket.set(null)
                val reason = if (closed.get()) "closed" else (error.message ?: error.javaClass.simpleName)
                onStatus(DevReloadStatus.Disconnected(reason))
                if (!reconnect || closed.get()) return
                if (retryWakeup.await(backoffMs, TimeUnit.MILLISECONDS)) return
                backoffMs = (backoffMs * 2L).coerceAtMost(MAX_RECONNECT_BACKOFF_MS)
                continue
            }

            pendingSocket.set(null)
            activeConnection.set(connection)
            if (closed.get()) {
                connection.closeQuietly()
                activeConnection.compareAndSet(connection, null)
                onStatus(DevReloadStatus.Disconnected("closed"))
                return
            }

            backoffMs = 500L
            onStatus(DevReloadStatus.Connected)
            try {
                connection.sendText("""{"kind":"host_hello"}""")
                while (!closed.get()) {
                    when (val frame = connection.readMessage()) {
                        is DevWsFrame.Text -> handleText(connection, frame.text)
                        is DevWsFrame.Binary -> applyCandidate(connection, frame.bytes, revision = null)
                        is DevWsFrame.Close -> {
                            runCatching { connection.sendClose(1000, "") }
                            break
                        }
                        is DevWsFrame.Ping -> connection.sendPong(frame.payload)
                        is DevWsFrame.Pong -> Unit
                    }
                }
                onStatus(DevReloadStatus.Disconnected("closed"))
            } catch (error: Exception) {
                val reason = if (closed.get()) "closed" else (error.message ?: error.javaClass.simpleName)
                onStatus(DevReloadStatus.Disconnected(reason))
            } finally {
                activeConnection.compareAndSet(connection, null)
                connection.closeQuietly()
            }

            if (!reconnect || closed.get()) return
            if (retryWakeup.await(backoffMs, TimeUnit.MILLISECONDS)) return
            backoffMs = (backoffMs * 2L).coerceAtMost(MAX_RECONNECT_BACKOFF_MS)
        }
    }

    private fun handleText(connection: DevWsConnection, text: String) {
        val parsed = try {
            DevReloadJson.parse(text)
        } catch (error: Exception) {
            onStatus(DevReloadStatus.Stale("protocol", error.message ?: "invalid JSON", null))
            return
        }
        @Suppress("UNCHECKED_CAST")
        val obj = parsed as? Map<String, Any?> ?: return
        when (obj["kind"] as? String) {
            "reload" -> {
                val encoded = obj["bundle_base64"] as? String ?: return
                val revision = (obj["revision"] as? Number)?.toLong()
                val eventHash = obj["hash"] as? String
                if (!stale && eventHash != null && eventHash == lastAppliedHash) {
                    return
                }
                val bytes = try {
                    Base64.getDecoder().decode(encoded)
                } catch (error: IllegalArgumentException) {
                    stale = true
                    onStatus(DevReloadStatus.Stale("decode", error.message ?: "invalid base64", lastAppliedHash))
                    return
                }
                applyCandidate(connection, bytes, revision)
            }
            "rejected" -> {
                stale = true
                val phase = (obj["phase"] as? String).orEmpty().ifEmpty { "rejected" }
                val message = (obj["message"] as? String).orEmpty()
                val lastValidHash = obj["last_valid_hash"] as? String
                onStatus(DevReloadStatus.Stale(phase, message, lastValidHash))
            }
            "inspect_request" -> {
                val id = (obj["id"] as? String).orEmpty()
                respondToInspect(connection, id)
            }
            "host_ack", "inspect_ack", "status", "error" -> Unit
        }
    }

    private fun applyCandidate(connection: DevWsConnection, bytes: ByteArray, revision: Long?) {
        try {
            val hash = target.reloadCandidate(bytes)
            lastAppliedHash = hash
            stale = false
            onStatus(DevReloadStatus.Fresh(hash, revision))
        } catch (error: PerigeeException) {
            stale = true
            val code = error.code.name.lowercase(Locale.ROOT)
            val msg = error.message.orEmpty()
            onStatus(DevReloadStatus.Stale(code, msg, lastAppliedHash))
            sendReloadError(connection, revision, code, msg)
        } catch (error: Exception) {
            stale = true
            val msg = error.message ?: error.javaClass.simpleName
            onStatus(DevReloadStatus.Stale("reload", msg, lastAppliedHash))
            sendReloadError(connection, revision, "reload", msg)
        }
    }

    private fun sendReloadError(connection: DevWsConnection, revision: Long?, code: String, message: String) {
        val revPart = if (revision != null) ""","revision":$revision""" else ""
        val frame = """{"kind":"reload_error"$revPart,"code":${DevReloadJson.quote(code)},"message":${DevReloadJson.quote(message)}}"""
        runCatching { connection.sendText(frame) }
    }

    private fun respondToInspect(connection: DevWsConnection, reqId: String) {
        val payloadJson = try {
            val raw = target.inspect(surface).trim()
            if (raw.startsWith("{") && raw.endsWith("}")) {
                DevReloadJson.parse(raw)
                raw
            } else {
                """{"error":${DevReloadJson.quote("invalid inspection payload")},"code":"invalid"}"""
            }
        } catch (error: PerigeeException) {
            """{"error":${DevReloadJson.quote(error.message.orEmpty())},"code":${DevReloadJson.quote(error.code.name.lowercase(Locale.ROOT))}}"""
        } catch (error: Exception) {
            val msg = error.message ?: error.javaClass.simpleName
            """{"error":${DevReloadJson.quote(msg)},"code":"error"}"""
        }
        val response = """{"kind":"inspect_response","id":${DevReloadJson.quote(reqId)},"payload":$payloadJson}"""
        connection.sendText(response)
    }

    /** Sends an asynchronous shutdown signal; safe to invoke from the UI thread. */
    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        retryWakeup.countDown()
        pendingSocket.getAndSet(null)?.let { runCatching { it.close() } }
        activeConnection.getAndSet(null)?.closeQuietly()
        if (!started.get()) stopped.countDown()
    }

    internal fun awaitStopped(timeoutMs: Long = 2_000): Boolean =
        stopped.await(timeoutMs, TimeUnit.MILLISECONDS)

    public companion object {
        public const val DEFAULT_PORT: Int = 8089
        private const val MAX_RECONNECT_BACKOFF_MS: Long = 3_000L

        /** Parses `ws://host[:port]` into `(host, port)`, returning `null` for invalid URLs. */
        public fun parseUrl(url: String): Pair<String, Int>? {
            val trimmed = url.trim()
            if (trimmed.isEmpty() || trimmed.any { it.code < 0x20 }) return null
            val uri = runCatching { URI(trimmed) }.getOrNull() ?: return null
            if (!uri.scheme.equals("ws", ignoreCase = true)) return null
            val host = uri.host?.trim().orEmpty()
            if (host.isEmpty()) return null
            val port = if (uri.port == -1) DEFAULT_PORT else uri.port
            if (port !in 1..65535) return null
            return host to port
        }

        /** Creates a [DevReloadClient] from a `ws://host[:port]` URL, or `null` if invalid. */
        public fun fromUrl(
            url: String,
            target: DevReloadTarget,
            surface: Int = 1,
            initialHash: String? = null,
            reconnect: Boolean = true,
            connectTimeoutMs: Int = 5_000,
            onStatus: (DevReloadStatus) -> Unit = {},
        ): DevReloadClient? {
            val (host, port) = parseUrl(url) ?: return null
            return DevReloadClient(
                host = host,
                port = port,
                target = target,
                surface = surface,
                initialHash = initialHash,
                reconnect = reconnect,
                connectTimeoutMs = connectTimeoutMs,
                onStatus = onStatus,
            )
        }
    }
}

private sealed interface DevWsFrame {
    data class Text(val text: String) : DevWsFrame
    data class Binary(val bytes: ByteArray) : DevWsFrame
    data class Ping(val payload: ByteArray) : DevWsFrame
    data class Pong(val payload: ByteArray) : DevWsFrame
    data class Close(val code: Int?, val reason: String) : DevWsFrame
}

private class DevWsConnection private constructor(
    private val socket: Socket,
    private val input: BufferedInputStream,
    private val output: BufferedOutputStream,
) {
    private val writeLock = Any()
    private val rng = SecureRandom()

    fun sendText(text: String) {
        writeFrame(OPCODE_TEXT, text.toByteArray(Charsets.UTF_8))
    }

    fun sendPong(payload: ByteArray) {
        writeFrame(OPCODE_PONG, payload)
    }

    fun sendClose(code: Int?, reason: String) {
        val payload = if (code == null) {
            ByteArray(0)
        } else {
            val reasonBytes = reason.toByteArray(Charsets.UTF_8)
            ByteArray(2 + reasonBytes.size).also { out ->
                out[0] = ((code ushr 8) and 0xFF).toByte()
                out[1] = (code and 0xFF).toByte()
                reasonBytes.copyInto(out, 2)
            }
        }
        writeFrame(OPCODE_CLOSE, payload)
    }

    fun readMessage(): DevWsFrame {
        var pendingOpcode = -1
        val assembled = ByteArrayOutputStream()
        while (true) {
            val raw = readRawFrame(input)
            when (raw.opcode) {
                OPCODE_CLOSE -> {
                    val close = decodeClose(raw.payload)
                    if (pendingOpcode < 0) return close
                    runCatching { sendClose(1000, "") }
                    throw IOException("closed mid-message")
                }
                OPCODE_PING -> {
                    val ping = DevWsFrame.Ping(raw.payload)
                    if (pendingOpcode < 0) return ping
                    sendPong(raw.payload)
                }
                OPCODE_PONG -> {
                    if (pendingOpcode < 0) return DevWsFrame.Pong(raw.payload)
                }
                OPCODE_TEXT, OPCODE_BINARY -> {
                    if (pendingOpcode >= 0) {
                        throw IOException("new data frame before previous fragmented message finished")
                    }
                    if (raw.fin) return finishData(raw.opcode, raw.payload)
                    pendingOpcode = raw.opcode
                    assembled.reset()
                    assembled.write(raw.payload)
                }
                OPCODE_CONT -> {
                    if (pendingOpcode < 0) throw IOException("unexpected continuation frame")
                    if (assembled.size() + raw.payload.size > MAX_WS_FRAME_BYTES) {
                        throw IOException("fragmented message exceeds limit")
                    }
                    assembled.write(raw.payload)
                    if (raw.fin) return finishData(pendingOpcode, assembled.toByteArray())
                }
                else -> throw IOException("unknown WebSocket opcode 0x${raw.opcode.toString(16)}")
            }
        }
    }

    private fun writeFrame(opcode: Int, payload: ByteArray) {
        val mask = ByteArray(4).also(rng::nextBytes)
        synchronized(writeLock) {
            writeRawFrame(output, opcode, payload, mask)
        }
    }

    fun closeQuietly() {
        runCatching { socket.close() }
    }

    companion object {
        private const val WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        private const val MAX_HTTP_HEADER_BYTES = 16 * 1024
        private const val MAX_WS_FRAME_BYTES = 16 * 1024 * 1024
        private const val MAX_CONTROL_PAYLOAD = 125

        private const val OPCODE_CONT = 0x0
        private const val OPCODE_TEXT = 0x1
        private const val OPCODE_BINARY = 0x2
        private const val OPCODE_CLOSE = 0x8
        private const val OPCODE_PING = 0x9
        private const val OPCODE_PONG = 0xA

        fun connect(
            host: String,
            port: Int,
            connectTimeoutMs: Int,
            onSocketCreated: (Socket) -> Unit = {},
        ): DevWsConnection {
            val socket = Socket()
            try {
                onSocketCreated(socket)
                socket.connect(InetSocketAddress(host, port), connectTimeoutMs)
                socket.tcpNoDelay = true
                socket.soTimeout = connectTimeoutMs
                val input = BufferedInputStream(socket.getInputStream())
                val output = BufferedOutputStream(socket.getOutputStream())

                val keyBytes = ByteArray(16).also(SecureRandom()::nextBytes)
                val key = Base64.getEncoder().encodeToString(keyBytes)
                val expectedAccept = websocketAccept(key)
                // Omit Origin header: perigee dev rejects browser Origins.
                val request = buildString {
                    append("GET / HTTP/1.1\r\n")
                    append("Host: ").append(host).append(':').append(port).append("\r\n")
                    append("Upgrade: websocket\r\n")
                    append("Connection: Upgrade\r\n")
                    append("Sec-WebSocket-Key: ").append(key).append("\r\n")
                    append("Sec-WebSocket-Version: 13\r\n\r\n")
                }
                output.write(request.toByteArray(Charsets.US_ASCII))
                output.flush()

                val lines = readHttpHeaders(input)
                val status = lines.firstOrNull().orEmpty()
                val statusParts = status.split(' ', limit = 3)
                val versionOk = statusParts.size >= 2 &&
                    statusParts[0].length == 8 &&
                    statusParts[0].startsWith("HTTP/1.") &&
                    statusParts[0][7] in '0'..'9'
                if (!versionOk || statusParts[1] != "101") {
                    throw IOException("expected HTTP 101, got `$status`")
                }
                val headers = HashMap<String, String>()
                for (i in 1 until lines.size) {
                    val colon = lines[i].indexOf(':')
                    if (colon > 0) {
                        val name = lines[i].substring(0, colon).trim().lowercase(Locale.ROOT)
                        val value = lines[i].substring(colon + 1).trim()
                        val existing = headers[name]
                        headers[name] = if (existing == null) value else "$existing, $value"
                    }
                }
                val upgradeOk = headers["upgrade"]
                    ?.split(',')
                    ?.any { it.trim().equals("websocket", ignoreCase = true) } == true
                val connectionOk = headers["connection"]
                    ?.split(',')
                    ?.any { it.trim().equals("upgrade", ignoreCase = true) } == true
                val accept = headers["sec-websocket-accept"]
                if (!upgradeOk || !connectionOk || accept != expectedAccept) {
                    throw IOException("invalid WebSocket handshake response")
                }
                socket.soTimeout = 0
                return DevWsConnection(socket, input, output)
            } catch (error: Exception) {
                runCatching { socket.close() }
                throw error
            }
        }

        fun websocketAccept(key: String): String {
            val digest = MessageDigest.getInstance("SHA-1")
                .digest((key.trim() + WS_GUID).toByteArray(Charsets.US_ASCII))
            return Base64.getEncoder().encodeToString(digest)
        }

        private fun readHttpHeaders(input: InputStream): List<String> {
            val lines = ArrayList<String>()
            val lineBuf = ByteArrayOutputStream()
            var total = 0
            while (true) {
                val b = input.read()
                if (b < 0) throw EOFException("connection closed during HTTP handshake")
                total += 1
                if (total > MAX_HTTP_HEADER_BYTES) {
                    throw IOException("HTTP handshake headers exceed limit")
                }
                if (b == '\n'.code) {
                    val raw = lineBuf.toByteArray()
                    lineBuf.reset()
                    val end = if (raw.isNotEmpty() && raw[raw.size - 1] == '\r'.code.toByte()) raw.size - 1 else raw.size
                    if (end == 0) return lines
                    lines += String(raw, 0, end, Charsets.US_ASCII)
                } else {
                    lineBuf.write(b)
                }
            }
        }

        private data class RawFrame(val fin: Boolean, val opcode: Int, val payload: ByteArray)

        private fun readRawFrame(input: InputStream): RawFrame {
            val head = ByteArray(2)
            readFully(input, head)
            val b0 = head[0].toInt() and 0xFF
            val b1 = head[1].toInt() and 0xFF
            val fin = (b0 and 0x80) != 0
            if ((b0 and 0x70) != 0) throw IOException("non-zero RSV bits in WebSocket frame")
            val opcode = b0 and 0x0F
            val masked = (b1 and 0x80) != 0
            if (masked) throw IOException("server frame must not be masked")
            val lenCode = b1 and 0x7F
            val payloadLen: Int = when (lenCode) {
                in 0..125 -> lenCode
                126 -> {
                    val ext = ByteArray(2)
                    readFully(input, ext)
                    ((ext[0].toInt() and 0xFF) shl 8) or (ext[1].toInt() and 0xFF)
                }
                127 -> {
                    val ext = ByteArray(8)
                    readFully(input, ext)
                    var len = 0L
                    for (byte in ext) {
                        len = (len shl 8) or (byte.toLong() and 0xFFL)
                    }
                    if (len < 0L || len > MAX_WS_FRAME_BYTES.toLong()) {
                        throw IOException("WebSocket frame exceeds limit")
                    }
                    len.toInt()
                }
                else -> throw IOException("invalid length code")
            }
            val isControl = (opcode and 0x08) != 0
            if (isControl && (!fin || payloadLen > MAX_CONTROL_PAYLOAD)) {
                throw IOException("invalid WebSocket control frame")
            }
            if (payloadLen > MAX_WS_FRAME_BYTES) {
                throw IOException("WebSocket frame exceeds limit")
            }
            val payload = ByteArray(payloadLen)
            readFully(input, payload)
            return RawFrame(fin, opcode, payload)
        }

        private fun writeRawFrame(output: OutputStream, opcode: Int, payload: ByteArray, mask: ByteArray) {
            val len = payload.size
            output.write(0x80 or (opcode and 0x0F))
            when {
                len <= 125 -> output.write(0x80 or len)
                len <= 0xFFFF -> {
                    output.write(0x80 or 126)
                    output.write((len ushr 8) and 0xFF)
                    output.write(len and 0xFF)
                }
                else -> {
                    output.write(0x80 or 127)
                    val wide = len.toLong()
                    for (shift in 56 downTo 0 step 8) {
                        output.write(((wide ushr shift) and 0xFFL).toInt())
                    }
                }
            }
            output.write(mask)
            val masked = ByteArray(len) { i -> (payload[i].toInt() xor mask[i and 3].toInt()).toByte() }
            output.write(masked)
            output.flush()
        }

        private fun decodeStrictUtf8(
            bytes: ByteArray,
            offset: Int = 0,
            length: Int = bytes.size - offset,
        ): String {
            val decoder = Charsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
            return try {
                decoder.decode(ByteBuffer.wrap(bytes, offset, length)).toString()
            } catch (error: CharacterCodingException) {
                throw IOException("invalid UTF-8 in WebSocket frame", error)
            }
        }

        private fun decodeClose(payload: ByteArray): DevWsFrame.Close {
            if (payload.isEmpty()) return DevWsFrame.Close(null, "")
            if (payload.size < 2) throw IOException("truncated close payload")
            val code = ((payload[0].toInt() and 0xFF) shl 8) or (payload[1].toInt() and 0xFF)
            val reason = decodeStrictUtf8(payload, 2, payload.size - 2)
            return DevWsFrame.Close(code, reason)
        }

        private fun finishData(opcode: Int, payload: ByteArray): DevWsFrame = when (opcode) {
            OPCODE_TEXT -> DevWsFrame.Text(decodeStrictUtf8(payload))
            OPCODE_BINARY -> DevWsFrame.Binary(payload)
            else -> throw IOException("unexpected data opcode $opcode")
        }

        private fun readFully(input: InputStream, dest: ByteArray) {
            var offset = 0
            while (offset < dest.size) {
                val read = input.read(dest, offset, dest.size - offset)
                if (read < 0) throw EOFException("unexpected EOF reading WebSocket frame")
                offset += read
            }
        }
    }
}

private object DevReloadJson {
    private const val MAX_DEPTH = 64

    fun parse(text: String): Any? {
        val parser = Parser(text)
        val value = parser.parseValue(0)
        parser.skipWhitespace()
        require(parser.atEnd) { "trailing JSON characters at ${parser.pos}" }
        return value
    }

    fun quote(text: String): String = buildString(text.length + 2) {
        append('"')
        for (ch in text) {
            when (ch) {
                '"' -> append("\\\"")
                '\\' -> append("\\\\")
                '\b' -> append("\\b")
                '\u000C' -> append("\\f")
                '\n' -> append("\\n")
                '\r' -> append("\\r")
                '\t' -> append("\\t")
                else -> if (ch.code < 0x20) {
                    append(String.format(Locale.ROOT, "\\u%04x", ch.code))
                } else {
                    append(ch)
                }
            }
        }
        append('"')
    }

    private class Parser(private val text: String) {
        var pos: Int = 0
            private set

        val atEnd: Boolean get() = pos >= text.length

        fun skipWhitespace() {
            while (pos < text.length && text[pos].let { it == ' ' || it == '\t' || it == '\r' || it == '\n' }) {
                pos++
            }
        }

        fun parseValue(depth: Int): Any? {
            require(depth <= MAX_DEPTH) { "JSON nesting exceeds $MAX_DEPTH" }
            skipWhitespace()
            require(!atEnd) { "unexpected end of JSON" }
            return when (text[pos]) {
                '{' -> parseObject(depth + 1)
                '[' -> parseArray(depth + 1)
                '"' -> parseString()
                't' -> parseLiteral("true", true)
                'f' -> parseLiteral("false", false)
                'n' -> parseLiteral("null", null)
                '-', in '0'..'9' -> parseNumber()
                else -> throw IllegalArgumentException("unexpected JSON token '${text[pos]}' at $pos")
            }
        }

        private fun parseObject(depth: Int): Map<String, Any?> {
            expect('{')
            val map = LinkedHashMap<String, Any?>()
            skipWhitespace()
            if (peek('}')) {
                pos++
                return map
            }
            while (true) {
                skipWhitespace()
                val key = parseString()
                skipWhitespace()
                expect(':')
                map[key] = parseValue(depth)
                skipWhitespace()
                when {
                    peek(',') -> pos++
                    peek('}') -> {
                        pos++
                        return map
                    }
                    else -> throw IllegalArgumentException("expected ',' or '}' at $pos")
                }
            }
        }

        private fun parseArray(depth: Int): List<Any?> {
            expect('[')
            val list = ArrayList<Any?>()
            skipWhitespace()
            if (peek(']')) {
                pos++
                return list
            }
            while (true) {
                list += parseValue(depth)
                skipWhitespace()
                when {
                    peek(',') -> pos++
                    peek(']') -> {
                        pos++
                        return list
                    }
                    else -> throw IllegalArgumentException("expected ',' or ']' at $pos")
                }
            }
        }

        private fun parseString(): String {
            expect('"')
            val out = StringBuilder()
            while (pos < text.length) {
                val ch = text[pos++]
                when {
                    ch == '"' -> return out.toString()
                    ch == '\\' -> {
                        require(pos < text.length) { "unterminated escape at $pos" }
                        when (val esc = text[pos++]) {
                            '"', '\\', '/' -> out.append(esc)
                            'b' -> out.append('\b')
                            'f' -> out.append('\u000C')
                            'n' -> out.append('\n')
                            'r' -> out.append('\r')
                            't' -> out.append('\t')
                            'u' -> {
                                require(pos + 4 <= text.length) { "truncated unicode escape at $pos" }
                                var codeUnit = 0
                                for (i in 0 until 4) {
                                    val hex = text[pos + i]
                                    val digit = when (hex) {
                                        in '0'..'9' -> hex - '0'
                                        in 'a'..'f' -> hex - 'a' + 10
                                        in 'A'..'F' -> hex - 'A' + 10
                                        else -> throw IllegalArgumentException("invalid hex digit")
                                    }
                                    codeUnit = (codeUnit shl 4) or digit
                                }
                                out.append(codeUnit.toChar())
                                pos += 4
                            }
                            else -> throw IllegalArgumentException("invalid escape '\\$esc' at $pos")
                        }
                    }
                    ch.code < 0x20 -> throw IllegalArgumentException("unescaped control char at $pos")
                    else -> out.append(ch)
                }
            }
            throw IllegalArgumentException("unterminated JSON string")
        }

        private fun parseLiteral(expected: String, value: Any?): Any? {
            require(text.startsWith(expected, pos)) { "expected '$expected' at $pos" }
            pos += expected.length
            return value
        }

        private fun parseNumber(): Number {
            val start = pos
            if (peek('-')) pos++
            require(pos < text.length && text[pos] in '0'..'9') { "invalid JSON number at $start" }
            if (text[pos] == '0') {
                pos++
                require(pos >= text.length || text[pos] !in '0'..'9') { "leading zero at $start" }
            } else {
                while (pos < text.length && text[pos] in '0'..'9') pos++
            }
            var isFloat = false
            if (peek('.')) {
                isFloat = true
                pos++
                val fracStart = pos
                while (pos < text.length && text[pos] in '0'..'9') pos++
                require(pos > fracStart) { "missing fraction digits at $start" }
            }
            if (peek('e') || peek('E')) {
                isFloat = true
                pos++
                if (peek('+') || peek('-')) pos++
                val expStart = pos
                while (pos < text.length && text[pos] in '0'..'9') pos++
                require(pos > expStart) { "missing exponent digits at $start" }
            }
            val raw = text.substring(start, pos)
            return if (isFloat) {
                val value = raw.toDouble()
                require(value.isFinite()) { "non-finite JSON number at $start" }
                value
            } else {
                raw.toLongOrNull() ?: raw.toBigInteger()
            }
        }

        private fun peek(ch: Char): Boolean = pos < text.length && text[pos] == ch

        private fun expect(ch: Char) {
            require(peek(ch)) { "expected '$ch' at $pos" }
            pos++
        }
    }
}
