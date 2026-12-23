package dev.perigee.api

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertTrue

/** The same bytes mean the same thing here as in Rust. */
class ProtocolTest {
    @Test
    fun `repeated records preserve nested order and non ASCII keys`() {
        val rows = List(200) { i ->
            linkedMapOf("z" to i, "é" to "🙂", "a" to linkedMapOf("y" to null, "b" to i))
        }
        val ordered = rows.mapIndexed { i, _ ->
            linkedMapOf("a" to linkedMapOf("b" to i, "y" to null), "z" to i, "é" to "🙂")
        }
        assertTrue(Protocol.encodeData(ordered).contentEquals(Protocol.encodeData(rows)))
    }

    private val all = Json.vectors("messages.json")

    private fun good(type: String) = all.filter { it["type"] == type && "value" in it }

    @Test
    fun `messages to the renderer decode to the same values`() {
        val vectors = good("to_renderer")
        assertEquals(4, vectors.size)
        for (vector in vectors) {
            val message = Protocol.decode(bytes(vector["bytes"] as String))
            assertEquals(vector["value"], describe(message), vector["name"] as String)
        }
    }

    @Test
    fun `damaged messages are refused for the same reason`() {
        val bad = all.filter { "error" in it }
        assertTrue(bad.size >= 10)
        for (vector in bad) {
            val raw = bytes(vector["bytes"] as String)
            val error = assertFailsWith<ProtocolException>(vector["name"] as String) {
                when (vector["type"]) {
                    "to_renderer" -> Protocol.decode(raw)
                    "to_engine" -> Protocol.decodeToEngine(raw)
                    "value" -> Protocol.decodeData(raw)
                    else -> error("unexpected vector type ${vector["type"]}")
                }
            }
            val name = error.reason.name.replace(Regex("(?<!^)([A-Z])"), "_$1").lowercase()
            assertEquals(vector["error"], name, vector["name"] as String)
        }
    }

    @Test
    fun `messages to the engine have the same bytes`() {
        val target = Target(7, 3, 0x0102030405060708)
        val everyProp = run {
            val batch = good("to_renderer").first()["bytes"] as String
            val ops = (Protocol.decode(bytes(batch)) as ToRenderer.Batch).ops
            (ops.first { it is Op.Set } as Op.Set).props
        }
        val eventProps = everyProp.filterValues { it !is PropValue.Handle }
        val messages = mapOf(
            "an event with a payload" to ToEngine.Event(target, 2, 4, 42, 1, 8, eventProps),
            "an ack" to ToEngine.Ack(target, 42),
            "attach" to ToEngine.Control(target, ControlKind.Attach, 41),
            "detach" to ToEngine.Control(target, ControlKind.Detach, 41),
            "resync" to ToEngine.Control(target, ControlKind.Resync, 41),
            "healthy" to ToEngine.Control(target, ControlKind.ConfirmHealthy, 41),
            "an environment" to ToEngine.Surroundings(target, 6, environment),
            "island_report" to ToEngine.IslandReport(target, 2, 6, 5, 9, 320, 180),
        )
        val vectors = good("to_engine")
        assertEquals(messages.keys, vectors.map { it["name"] }.toSet())
        for (vector in vectors) {
            val message = messages.getValue(vector["name"] as String)
            val encoded = Protocol.encode(message)
            assertEquals(vector["bytes"], hex(encoded), "${vector["name"]}")
            assertEquals(message, Protocol.decodeToEngine(encoded), "roundtrip ${vector["name"]}")
        }
        assertEquals(good("env").single()["bytes"], hex(Protocol.encode(environment)))
    }

    @Test
    fun `handleKindHash matches Rust FNV-1a and handles are rejected on event and data boundaries`() {
        val kindHash = handleKindHash("@test/media", "player")
        assertEquals(5609796509140257751L, kindHash)
        assertTrue(kindHash != handleKindHash("@test/media", "audio"))
        assertTrue(kindHash != handleKindHash("@other/media", "player"))

        val lease = HandleLease(leaseId = 7L, attachment = 0x0102030405060708L, kindHash = kindHash, generation = 3L)
        val prop = PropValue.Handle(lease)
        assertEquals(lease, prop.handle())
        assertFailsWith<SchemaException> { PropValue.Str("not-a-handle").handle() }

        // EventPayload.of refuses handles.
        assertFailsWith<SchemaException> { EventPayload.of(1, 1 to lease) }
        assertFailsWith<SchemaException> { EventPayload.of(1, 1 to prop) }

        // Encoding ToEngine.Event with a handle fails with HandleNotAllowed.
        val target = Target(7, 3, 0x0102030405060708L)
        val encodeEventErr = assertFailsWith<ProtocolException> {
            Protocol.encode(ToEngine.Event(target, 2, 4, 42, 1, 9, mapOf(1 to prop)))
        }
        assertEquals(Malformed.HandleNotAllowed, encodeEventErr.reason)

        // Encoding plain host data with a handle (top-level or nested) fails with HandleNotAllowed.
        for (bad in listOf<Any>(lease, prop, listOf(lease), mapOf("h" to prop))) {
            val err = assertFailsWith<ProtocolException> { Protocol.encodeData(bad) }
            assertEquals(Malformed.HandleNotAllowed, err.reason)
        }

        // Decoding tag 6 in host data fails with HandleNotAllowed.
        val rawTag6 = byteArrayOf(Protocol.VERSION.toByte(), 0, 6)
        val decodeErr = assertFailsWith<ProtocolException> { Protocol.decodeData(rawTag6) }
        assertEquals(Malformed.HandleNotAllowed, decodeErr.reason)
    }

    @Test
    fun `text questions and answers match`() {
        val vectors = good("text_request")
        assertEquals(3, vectors.size)
        for (vector in vectors) {
            val request = Protocol.decodeTextRequest(bytes(vector["bytes"] as String))
            assertEquals(vector["value"], describe(request), vector["name"] as String)
        }
        val metrics = TextMetrics(310, 88, floatArrayOf(30.25f, 74.25f), intArrayOf(3, 6), 2, true)
        assertEquals(good("text_metrics").single()["bytes"], hex(Protocol.encode(metrics)))
    }

    @Test
    fun `text batches match wire format and reject malformed input`() {
        val vectors = good("text_request")
        assertEquals(3, vectors.size)
        val header = byteArrayOf(Protocol.VERSION.toByte(), 0)

        // Empty batch.
        assertEquals(emptyList(), Protocol.decodeTextRequests(header + byteArrayOf(0, 0, 0, 0)))
        assertEquals(
            hex(header + byteArrayOf(0, 0, 0, 0)),
            hex(Protocol.encodeTextMetricsBatch(emptyList())),
        )

        // Multi-item TextRequest batch built from the single-request vector bodies.
        val bodies = vectors.map { bytes(it["bytes"] as String).drop(2).toByteArray() }
        val countBytes = byteArrayOf(vectors.size.toByte(), 0, 0, 0)
        val batchBytes = bodies.fold(header + countBytes) { acc, body -> acc + body }
        val decoded = Protocol.decodeTextRequests(batchBytes)
        assertEquals(vectors.size, decoded.size)
        for ((vector, request) in vectors.zip(decoded)) {
            assertEquals(vector["value"], describe(request), vector["name"] as String)
        }

        // Trailing byte, truncation, and over-limit count are refused.
        assertEquals(
            Malformed.TrailingBytes,
            assertFailsWith<ProtocolException> { Protocol.decodeTextRequests(batchBytes + byteArrayOf(0)) }.reason,
        )
        assertEquals(
            Malformed.Truncated,
            assertFailsWith<ProtocolException> {
                Protocol.decodeTextRequests(batchBytes.copyOf(batchBytes.size - 1))
            }.reason,
        )
        val tooMany = header + byteArrayOf(0x01, 0x10, 0, 0) // 4097
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> { Protocol.decodeTextRequests(tooMany) }.reason,
        )

        // Multi-item TextMetrics batch matches header + count + repeated metric body.
        val metrics = TextMetrics(310, 88, floatArrayOf(30.25f, 74.25f), intArrayOf(3, 6), 2, true)
        val metricBody = bytes(good("text_metrics").single()["bytes"] as String).drop(2).toByteArray()
        val expectedBatch = header + byteArrayOf(2, 0, 0, 0) + metricBody + metricBody
        assertEquals(hex(expectedBatch), hex(Protocol.encodeTextMetricsBatch(listOf(metrics, metrics))))
    }

    @Test
    fun `string codec handles empty, ASCII, multi-byte UTF-8, and rejects invalid UTF-8 cleanly`() {
        for (sample in listOf("", "hello world 123!", "héllo — వార్త \uD83D\uDC4B")) {
            val encoded = Protocol.encodeData(sample)
            assertEquals(sample, Protocol.decodeData(encoded))
        }

        // Invalid UTF-8 sequences must throw Malformed.NotUtf8 and leave the thread-local decoder usable.
        val invalid = byteArrayOf(
            Protocol.VERSION.toByte(), 0,
            3, // Data::Str tag
            3, 0, 0, 0, // length = 3
            0x61, 0xFF.toByte(), 0x62, // "a\xffb"
        )
        val err = assertFailsWith<ProtocolException> { Protocol.decodeData(invalid) }
        assertEquals(Malformed.NotUtf8, err.reason)

        // Subsequent valid multi-byte decode on the same thread must still succeed.
        val validMultiByte = Protocol.encodeData("après \uD83D\uDE80")
        assertEquals("après \uD83D\uDE80", Protocol.decodeData(validMultiByte))
    }

    @Test
    fun `host data matches`() {
        val vector = good("value").single()
        val encoded = Protocol.encodeData(vector["value"])
        assertEquals(vector["bytes"], hex(encoded))
        assertEquals(vector["value"], Protocol.decodeData(encoded))
        // An emoji sorts after every other character in UTF-8, but not in UTF-16.
        val sorted = hex(Protocol.encodeData(mapOf("\uD83D\uDC4B" to null, "\uFB01" to null)))
        assertTrue(sorted.indexOf("efac81") < sorted.indexOf("f09f918b"))
        assertEquals(
            Malformed.UnknownTag,
            assertFailsWith<ProtocolException> { Protocol.encodeData(Any()) }.reason,
        )
        assertEquals(
            Malformed.UnknownTag,
            assertFailsWith<ProtocolException> { Protocol.encodeData(mapOf(1 to "x")) }.reason,
        )
        assertEquals(
            Malformed.NotFinite,
            assertFailsWith<ProtocolException> { Protocol.encodeData(Double.NaN) }.reason,
        )
    }

    @Test
    fun `encoder validates unsigned bounds, limits, depth, and UTF-16 surrogates with matching ProtocolException reasons`() {
        val target = Target(1, 1, 1)
        // u8 bounds (event ID)
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, -1, 1, emptyMap()))
            }.reason,
        )
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 256, 1, emptyMap()))
            }.reason,
        )
        Protocol.encode(ToEngine.Event(target, 1, 1, 1, 0, 1, emptyMap()))
        Protocol.encode(ToEngine.Event(target, 1, 1, 1, 255, 1, emptyMap()))

        // u16 bounds (prop ID, choice index, text span weight)
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(-1 to PropValue.Bool(true))))
            }.reason,
        )
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(65536 to PropValue.Bool(true))))
            }.reason,
        )
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(1 to PropValue.Choice(-1))))
            }.reason,
        )
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(1 to PropValue.Choice(65536))))
            }.reason,
        )
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(1 to PropValue.Spans(listOf(TextSpan("a", weight = 65536))))))
            }.reason,
        )
        Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(65535 to PropValue.Choice(65535))))

        // Lone or reversed UTF-16 surrogates must be rejected with NotUtf8, not silently turned into '?'.
        for (bad in listOf("\uD800", "\uDC00", "a\uD800b", "\uDC00\uD800")) {
            assertEquals(
                Malformed.NotUtf8,
                assertFailsWith<ProtocolException>("encodeData $bad") { Protocol.encodeData(bad) }.reason,
            )
            assertEquals(
                Malformed.NotUtf8,
                assertFailsWith<ProtocolException>("encode event $bad") {
                    Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(1 to PropValue.Str(bad))))
                }.reason,
            )
        }
        // Valid surrogate pair still encodes cleanly after rejected surrogates.
        assertEquals("\uD83D\uDC4B", Protocol.decodeData(Protocol.encodeData("\uD83D\uDC4B")))

        // Non-finite floats in environment and text metrics fail with NotFinite.
        assertEquals(
            Malformed.NotFinite,
            assertFailsWith<ProtocolException> {
                Protocol.encode(environment.copy(density = Float.NaN))
            }.reason,
        )
        assertEquals(
            Malformed.NotFinite,
            assertFailsWith<ProtocolException> {
                Protocol.encode(TextMetrics(10, 10, floatArrayOf(Float.POSITIVE_INFINITY), intArrayOf(1), 1, false))
            }.reason,
        )

        // Depth parity: 32 nested containers holding a scalar (at depth 32) round-trips,
        // while a 33rd container (at depth 32) is rejected by both encoder and decoder with TooLarge.
        var maxValidList: Any? = 1.0
        repeat(32) { maxValidList = listOf(maxValidList) }
        val encodedMaxValid = Protocol.encodeData(maxValidList)
        assertEquals(maxValidList, Protocol.decodeData(encodedMaxValid))

        var tooDeepList: Any? = emptyList<Any?>()
        repeat(32) { tooDeepList = listOf(tooDeepList) }
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> { Protocol.encodeData(tooDeepList) }.reason,
        )

        var tooDeepMap: Any? = emptyMap<String, Any?>()
        repeat(32) { tooDeepMap = mapOf("k" to tooDeepMap) }
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> { Protocol.encodeData(tooDeepMap) }.reason,
        )

        // Data entry count (10_000) and total byte (2 MiB) budgets match decoder limits.
        val atEntryLimit = List(9_999) { null } // 1 list + 9_999 items = 10_000 entries
        assertEquals(atEntryLimit, Protocol.decodeData(Protocol.encodeData(atEntryLimit)))
        val overEntryLimit = List(10_000) { null } // 10_001 entries
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> { Protocol.encodeData(overEntryLimit) }.reason,
        )

        val chunk64k = "a".repeat(64 * 1024)
        val atByteLimit = List(32) { chunk64k } // 32 * 64 KiB = 2 MiB exact
        assertEquals(atByteLimit, Protocol.decodeData(Protocol.encodeData(atByteLimit)))
        val overByteLimit = atByteLimit + listOf("x") // 2 MiB + 1 byte
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> { Protocol.encodeData(overByteLimit) }.reason,
        )
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> { Protocol.encodeData("a".repeat(64 * 1024 + 1)) }.reason,
        )

        // Collection size limits match decoder and Rust wire limits.
        val tooManySpans = List(257) { TextSpan("a") }
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(1 to PropValue.Spans(tooManySpans))))
            }.reason,
        )
        val tooManyScopes = List(17) { emptyMap<ColorRole, ColorPair>() }
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, mapOf(1 to PropValue.Scopes(tooManyScopes))))
            }.reason,
        )
        val tooManyProps = (1..1025).associateWith { PropValue.Bool(true) }
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(ToEngine.Event(target, 1, 1, 1, 1, 1, tooManyProps))
            }.reason,
        )
        val tooManyControls = (1..1025).associate { i ->
            "c$i" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 1f, 1f)
        }
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(environment.copy(metrics = Metrics(1, tooManyControls)))
            }.reason,
        )
        val emptyMetrics = TextMetrics(0, 0, floatArrayOf(), intArrayOf(), 0, false)
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encodeTextMetricsBatch(List(4097) { emptyMetrics })
            }.reason,
        )
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(TextMetrics(0, 0, FloatArray(65_537), intArrayOf(), 0, false))
            }.reason,
        )
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> {
                Protocol.encode(TextMetrics(0, 0, floatArrayOf(), IntArray(65_537), 0, false))
            }.reason,
        )

        // Forged op/node counts exceeding MAX_MESSAGE (8 MiB) fail with TooLarge (matching Rust).
        val header = byteArrayOf(Protocol.VERSION.toByte(), 0)
        val forgedBatchOps = header +
            byteArrayOf(1) + // Batch tag
            ByteArray(16) + // Target
            ByteArray(24) + // base, rev, env
            byteArrayOf(0x01, 0x00, 0x80.toByte(), 0x00) // count = 8 MiB + 1
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> { Protocol.decode(forgedBatchOps) }.reason,
        )
        val forgedSnapshotNodes = header +
            byteArrayOf(2) + // Snapshot tag
            ByteArray(16) + // Target
            ByteArray(16) + // rev, env
            byteArrayOf(0x01, 0x00, 0x80.toByte(), 0x00) // count = 8 MiB + 1
        assertEquals(
            Malformed.TooLarge,
            assertFailsWith<ProtocolException> { Protocol.decode(forgedSnapshotNodes) }.reason,
        )
    }

    @Test
    fun `every shared field has a value here`() {
        val fields = Json.vectors("shared.json")
        val samples = mapOf(
            "one of its choices" to PropValue.Choice(1),
            "boolean" to PropValue.Bool(true),
            "length" to PropValue.Length(LengthValue.Fixed(1.0)),
            "number" to PropValue.Number(0.5),
            "string" to PropValue.Str("x"),
        )
        for (field in fields) {
            val id = (field["id"] as Double).toInt()
            val kind = field["kind"] as String
            val value = samples[kind] ?: when (field["group"]) {
                "theme" -> PropValue.Scopes(listOf(emptyMap()))
                else -> PropValue.Color(ColorValue.Role(ColorRole.Accent, ColorPart.Ink))
            }
            val changed = SharedProps().set(id, value)
            val drawn = field["group"] !in listOf("container", "item")
            assertEquals(drawn, changed != SharedProps(), "${field["name"]}")
            assertEquals(SharedProps(), changed.reset(id), "${field["name"]}")
        }
        val known = fields.map { (it["id"] as Double).toInt() }.toSet()
        for (id in (SharedProps.FIRST..0xffff) - known) {
            assertFailsWith<UnknownPropException> { SharedProps().reset(id) }
        }
    }

    private val environment = Environment(
        width = 1080, height = 2400, insets = Edges(1, 63, 2, 126), density = 2.625f, fontScale = 1.3f,
        locale = "te-IN", rtl = true, contrast = Contrast.High, reducedMotion = true, reducedTransparency = false,
        differentiateWithoutColor = true, fontRevision = 2, themeRevision = 3,
        metrics = Metrics(4, mapOf("button.filled" to ControlMetrics(Edges(24f, 8f, 24f, 8f), 58f, 40f))),
        appState = AppState.Background, is24Hour = true,
    )
}
