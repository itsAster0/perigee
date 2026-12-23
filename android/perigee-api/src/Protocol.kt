package dev.perigee.api

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.CharBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CharsetDecoder
import java.nio.charset.CharsetEncoder
import java.nio.charset.CodingErrorAction

public enum class Malformed {
    /** The other side was built for another version. Nothing can work until one is rebuilt. */
    Protocol, Truncated, TrailingBytes, TooLarge, NotUtf8, NotFinite, UnorderedKeys, HandleNotAllowed, UnknownTag,
}

public class ProtocolException(public val reason: Malformed, message: String) : Exception(message)

/**
 * Primitive-array container for trailing `Op.Place` entries in a decoded batch, avoiding per-node
 * `Op.Place`, `PxRect`, `PxSize`, and boxed `Long` allocations on large reorders and edits.
 */
public class PackedPlaces(
    public val count: Int,
    public val ids: LongArray,
    public val xs: IntArray,
    public val ys: IntArray,
    public val ws: IntArray,
    public val hs: IntArray,
    public val hasContent: BooleanArray,
    public val contentWs: IntArray,
    public val contentHs: IntArray,
    public val hasMeasureRev: BooleanArray,
    public val measureRevs: LongArray,
)

/** Compact decoded renderer message keeping trailing `Op.Place` ops in primitive arrays. */
public sealed interface CompactMessage {
    public val target: Target
    public val revision: Long
    public val environment: Long

    public class Batch(
        override val target: Target,
        public val base: Long,
        override val revision: Long,
        override val environment: Long,
        public val ops: List<Op>,
        public val places: PackedPlaces?,
    ) : CompactMessage

    public class Snapshot(
        public val snapshot: ToRenderer.Snapshot,
    ) : CompactMessage {
        override val target: Target get() = snapshot.target
        override val revision: Long get() = snapshot.revision
        override val environment: Long get() = snapshot.environment
    }
}

/**
 * Perigee's own bytes, the same over every transport. `perigee-types` defines them and
 * `tests/vectors` pins them.
 */
public object Protocol {
    public const val VERSION: Int = 5

    public fun decode(bytes: ByteArray): ToRenderer = read(bytes) { toRenderer() }
    public fun decodeCompact(bytes: ByteArray): CompactMessage = read(bytes) { toRendererCompact() }
    public fun decodeToEngine(bytes: ByteArray): ToEngine = read(bytes) { toEngine() }
    public fun encode(message: ToEngine): ByteArray = write(64) { message(message) }
    public fun encode(environment: Environment): ByteArray = write(256) { environment(environment) }
    public fun decodeTextRequest(bytes: ByteArray): TextRequest = read(bytes) { textRequest() }
    public fun decodeTextRequests(bytes: ByteArray): List<TextRequest> =
        read(bytes) { list(52, MAX_TEXT_BATCH) { textRequest() } }
    public fun encode(metrics: TextMetrics): ByteArray = write(64) { metrics(metrics) }
    public fun encodeTextMetricsBatch(metrics: List<TextMetrics>): ByteArray =
        write(minOf(MAX_MESSAGE, metrics.size * 48 + 16)) {
            if (metrics.size > MAX_TEXT_BATCH) fail(Malformed.TooLarge, "text batch over its limit")
            i32(metrics.size)
            for (i in metrics.indices) metrics(metrics[i])
        }

    /** `null`, booleans, numbers, strings, lists, and maps with string keys. */
    public fun encodeData(value: Any?): ByteArray = write(256) { data(value, 0, DataBudget()) }
    public fun decodeData(bytes: ByteArray): Any? = read(bytes) { data(0, DataBudget()) }

    private inline fun <T> read(bytes: ByteArray, body: Reader.() -> T): T {
        if (bytes.size > MAX_MESSAGE) fail(Malformed.TooLarge, "message over its limit")
        val reader = Reader(ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN))
        val found = reader.u16()
        if (found != VERSION) fail(Malformed.Protocol, "version $found, but this side speaks $VERSION")
        val message = reader.body()
        if (reader.input.hasRemaining()) fail(Malformed.TrailingBytes, "bytes after the end")
        return message
    }

    private inline fun write(initialCapacity: Int = 256, body: Writer.() -> Unit): ByteArray {
        val writer = Writer(initialCapacity)
        writer.u16(VERSION)
        writer.body()
        return writer.finish()
    }
}

private fun fail(reason: Malformed, message: String): Nothing = throw ProtocolException(reason, message)

private const val MAX_MESSAGE = 8 * 1024 * 1024
private const val MAX_TEXT = 64 * 1024
private const val MAX_TEXT_BATCH = 4096
private const val MAX_SPANS = 256
private const val MAX_SCOPES = 16
private const val MAX_MAP_ENTRIES = 1024
private const val MAX_DATA_DEPTH = 32
private const val MAX_DATA_ENTRIES = 10_000
private const val MAX_DATA_BYTES = 2 * 1024 * 1024

private val UTF8_DECODER: ThreadLocal<CharsetDecoder> = ThreadLocal.withInitial {
    Charsets.UTF_8.newDecoder()
        .onMalformedInput(CodingErrorAction.REPORT)
        .onUnmappableCharacter(CodingErrorAction.REPORT)
}

private val UTF8_ENCODER: ThreadLocal<CharsetEncoder> = ThreadLocal.withInitial {
    Charsets.UTF_8.newEncoder()
        .onMalformedInput(CodingErrorAction.REPORT)
        .onUnmappableCharacter(CodingErrorAction.REPORT)
}

/** UTF-8 sorts by code point. Kotlin's strings sort by UTF-16 unit, which differs for emoji. */
private val UTF8_BYTE_ORDER = Comparator<String> { a, b ->
    var i = 0
    while (i < a.length && i < b.length && a[i] == b[i]) i++
    when {
        i == a.length || i == b.length -> a.length - b.length
        a[i].isSurrogate() != b[i].isSurrogate() -> if (a[i].isSurrogate()) 1 else -1
        else -> a[i].compareTo(b[i])
    }
}

private class DataBudget {
    var entries: Int = 0
    var bytes: Int = 0

    fun chargeEntry() {
        if (entries >= MAX_DATA_ENTRIES) fail(Malformed.TooLarge, "data has too many entries")
        entries++
    }

    fun chargeBytes(length: Int) {
        if (length > MAX_DATA_BYTES - bytes) fail(Malformed.TooLarge, "data is too large")
        bytes += length
    }

    fun remainingEntries(): Int = MAX_DATA_ENTRIES - entries
    fun remainingBytes(): Int = MAX_DATA_BYTES - bytes
}

private class Reader(val input: ByteBuffer) {
    private fun need(count: Int) {
        if (input.remaining() < count) fail(Malformed.Truncated, "message ends too early")
    }

    fun u8(): Int { need(1); return input.get().toInt() and 0xff }
    fun u16(): Int { need(2); return input.short.toInt() and 0xffff }
    fun i32(): Int { need(4); return input.int }
    fun i64(): Long { need(8); return input.long }
    fun f32(): Float {
        need(4)
        return input.float.also { if (!it.isFinite()) fail(Malformed.NotFinite, "number is not finite") }
    }
    fun f64(): Double {
        need(8)
        return input.double.also { if (!it.isFinite()) fail(Malformed.NotFinite, "number is not finite") }
    }

    /** A count of things that take at least [smallest] bytes, so a lie can't reserve memory. */
    fun count(smallest: Int, limit: Int): Int {
        val count = i32()
        if (count < 0 || count > limit) fail(Malformed.TooLarge, "$count entries")
        if (count > input.remaining() / smallest) fail(Malformed.Truncated, "$count entries promised")
        return count
    }

    fun tag(what: String): Nothing = fail(Malformed.UnknownTag, "unknown $what")

    fun <T> entry(entries: List<T>, what: String, first: Int = 1): T = entries.getOrNull(u8() - first) ?: tag(what)

    fun bool(): Boolean = when (u8()) { 0 -> false; 1 -> true; else -> tag("boolean") }

    inline fun <T : Any> optional(read: () -> T): T? = if (bool()) read() else null

    fun string(limit: Int = MAX_TEXT): String {
        val length = count(1, limit)
        if (length == 0) return ""
        val position = input.position()
        if (input.hasArray()) {
            val array = input.array()
            val offset = input.arrayOffset() + position
            val end = offset + length
            var ascii = true
            var i = offset
            while (i < end) {
                if (array[i] < 0) {
                    ascii = false
                    break
                }
                i++
            }
            if (ascii) {
                input.position(position + length)
                return String(array, offset, length, Charsets.ISO_8859_1)
            }
            val bytes = ByteBuffer.wrap(array, offset, length)
            val text = try {
                UTF8_DECODER.get().reset().decode(bytes).toString()
            } catch (_: CharacterCodingException) {
                fail(Malformed.NotUtf8, "text is not UTF-8")
            }
            input.position(position + length)
            return text
        }
        val bytes = input.slice().limit(length) as ByteBuffer
        val text = try {
            UTF8_DECODER.get().reset().decode(bytes).toString()
        } catch (_: CharacterCodingException) {
            fail(Malformed.NotUtf8, "text is not UTF-8")
        }
        input.position(position + length)
        return text
    }

    inline fun <T> list(smallest: Int, limit: Int, read: () -> T): List<T> {
        val count = count(smallest, limit)
        if (count == 0) return emptyList()
        return ArrayList<T>(count).also { list -> repeat(count) { list += read() } }
    }

    inline fun <K, V> map(comparator: Comparator<K>, readKey: () -> K, readValue: () -> V): Map<K, V> {
        val count = count(2, MAX_MAP_ENTRIES)
        if (count == 0) return emptyMap()
        val map = LinkedHashMap<K, V>((count * 4) / 3 + 1)
        var last: K? = null
        repeat(count) {
            val key = readKey()
            if (last != null && comparator.compare(last, key) >= 0) {
                fail(Malformed.UnorderedKeys, "keys out of order")
            }
            last = key
            map[key] = readValue()
        }
        return map
    }

    inline fun <K : Comparable<K>, V> map(readKey: () -> K, readValue: () -> V): Map<K, V> =
        map(naturalOrder(), readKey, readValue)

    fun target() = Target(i32(), i32(), i64())
    fun handleLease() = HandleLease(i64(), i64(), i64(), i64())
    fun rect() = PxRect(i32(), i32(), i32(), i32())
    fun size() = PxSize(i32(), i32())
    fun binding() = Binding(i32(), i32())

    fun color(): ColorValue = when (u8()) {
        1 -> ColorValue.Role(entry(ColorRole.entries, "color role"), entry(ColorPart.entries, "color part"))
        2 -> ColorValue.Literal(i32(), i32(), i32(), i32())
        else -> tag("color")
    }

    fun span() = TextSpan(string(), optional { f64() }, optional { u16() }, bool(), optional { color() })

    fun length(): LengthValue = when (u8()) {
        0 -> LengthValue.Auto
        1 -> LengthValue.Fixed(f64())
        2 -> LengthValue.Percent(f64())
        3 -> LengthValue.Named(entry(Space.entries, "space"))
        else -> tag("length")
    }

    fun scope(): ColorScope = map({ entry(ColorRole.entries, "color role") }) { ColorPair(color(), color()) }

    fun value(): PropValue = when (u8()) {
        1 -> PropValue.Bool(bool())
        2 -> PropValue.Whole(i32())
        3 -> PropValue.Number(f64())
        4 -> PropValue.Str(string())
        5 -> PropValue.Choice(u16())
        6 -> PropValue.Color(color())
        7 -> PropValue.Length(length())
        8 -> PropValue.Spans(list(8, MAX_SPANS) { span() })
        9 -> PropValue.Scopes(list(4, MAX_SCOPES) { scope() })
        10 -> PropValue.Handle(handleLease())
        else -> tag("value")
    }

    fun props(): Map<Int, PropValue> = map({ u16() }) { value() }

    fun op(): Op = when (u8()) {
        1 -> Op.Create(i64(), u16())
        2 -> Op.Set(i64(), props())
        3 -> Op.Reset(i64(), u16())
        4 -> { val parent = i64(); Op.Insert(i64(), parent, i32()) }
        5 -> { val parent = i64(); Op.Move(i64(), parent, i32()) }
        6 -> Op.Remove(i64())
        7 -> Op.Bind(i64(), binding())
        8 -> Op.Place(i64(), rect(), optional { size() }, optional { i64() })
        9 -> Op.ShiftChildren(i64(), i32(), i32(), i32(), i32())
        10 -> Op.SetText(i64(), u16(), string())
        else -> tag("operation")
    }

    fun node() = NodeRecord(
        i64(), u16(), optional { i64() }, props(), binding(), rect(), optional { size() }, optional { i64() },
    )

    fun toRenderer(): ToRenderer = when (u8()) {
        1 -> ToRenderer.Batch(target(), i64(), i64(), i64(), list(9, MAX_MESSAGE) { op() })
        2 -> ToRenderer.Snapshot(target(), i64(), i64(), list(41, MAX_MESSAGE) { node() })
        else -> tag("message")
    }

    fun toRendererCompact(): CompactMessage = when (u8()) {
        1 -> {
            val target = target()
            val base = i64()
            val revision = i64()
            val environment = i64()
            val opCount = count(9, MAX_MESSAGE)
            if (opCount == 0) {
                CompactMessage.Batch(target, base, revision, environment, emptyList(), null)
            } else {
                var ops: ArrayList<Op>? = null
                var pCount = 0
                var ids: LongArray? = null
                var xs: IntArray? = null
                var ys: IntArray? = null
                var ws: IntArray? = null
                var hs: IntArray? = null
                var hasContent: BooleanArray? = null
                var contentWs: IntArray? = null
                var contentHs: IntArray? = null
                var hasMeasureRev: BooleanArray? = null
                var measureRevs: LongArray? = null
                for (i in 0 until opCount) {
                    val tagByte = u8()
                    if (tagByte == 8) {
                        val rem = opCount - i
                        if (ids == null) {
                            val cap = rem.coerceAtLeast(4)
                            ids = LongArray(cap)
                            xs = IntArray(cap)
                            ys = IntArray(cap)
                            ws = IntArray(cap)
                            hs = IntArray(cap)
                            hasContent = BooleanArray(cap)
                            contentWs = IntArray(cap)
                            contentHs = IntArray(cap)
                            hasMeasureRev = BooleanArray(cap)
                            measureRevs = LongArray(cap)
                        } else if (pCount == ids.size) {
                            val next = ids.size * 2
                            ids = ids.copyOf(next)
                            xs = xs!!.copyOf(next)
                            ys = ys!!.copyOf(next)
                            ws = ws!!.copyOf(next)
                            hs = hs!!.copyOf(next)
                            hasContent = hasContent!!.copyOf(next)
                            contentWs = contentWs!!.copyOf(next)
                            contentHs = contentHs!!.copyOf(next)
                            hasMeasureRev = hasMeasureRev!!.copyOf(next)
                            measureRevs = measureRevs!!.copyOf(next)
                        }
                        ids[pCount] = i64()
                        xs!![pCount] = i32()
                        ys!![pCount] = i32()
                        ws!![pCount] = i32()
                        hs!![pCount] = i32()
                        val hc = bool()
                        hasContent!![pCount] = hc
                        if (hc) {
                            contentWs!![pCount] = i32()
                            contentHs!![pCount] = i32()
                        }
                        val hm = bool()
                        hasMeasureRev!![pCount] = hm
                        if (hm) {
                            measureRevs!![pCount] = i64()
                        }
                        pCount++
                    } else {
                        val list = ops ?: ArrayList<Op>().also { ops = it }
                        // Preserve exact ordering if a non-Place op appears after Place ops.
                        if (pCount > 0) {
                            for (p in 0 until pCount) {
                                list += Op.Place(
                                    id = ids!![p],
                                    rect = PxRect(xs!![p], ys!![p], ws!![p], hs!![p]),
                                    content = if (hasContent!![p]) PxSize(contentWs!![p], contentHs!![p]) else null,
                                    measureRev = if (hasMeasureRev!![p]) measureRevs!![p] else null,
                                )
                            }
                            pCount = 0
                        }
                        list += when (tagByte) {
                            1 -> Op.Create(i64(), u16())
                            2 -> Op.Set(i64(), props())
                            3 -> Op.Reset(i64(), u16())
                            4 -> { val parent = i64(); Op.Insert(i64(), parent, i32()) }
                            5 -> { val parent = i64(); Op.Move(i64(), parent, i32()) }
                            6 -> Op.Remove(i64())
                            7 -> Op.Bind(i64(), binding())
                            9 -> Op.ShiftChildren(i64(), i32(), i32(), i32(), i32())
                            10 -> Op.SetText(i64(), u16(), string())
                            else -> tag("operation")
                        }
                    }
                }
                val packed = if (pCount > 0) {
                    PackedPlaces(
                        count = pCount,
                        ids = ids!!,
                        xs = xs!!,
                        ys = ys!!,
                        ws = ws!!,
                        hs = hs!!,
                        hasContent = hasContent!!,
                        contentWs = contentWs!!,
                        contentHs = contentHs!!,
                        hasMeasureRev = hasMeasureRev!!,
                        measureRevs = measureRevs!!,
                    )
                } else {
                    null
                }
                CompactMessage.Batch(target, base, revision, environment, ops ?: emptyList(), packed)
            }
        }
        2 -> CompactMessage.Snapshot(
            ToRenderer.Snapshot(target(), i64(), i64(), list(41, MAX_MESSAGE) { node() }),
        )
        else -> tag("message")
    }

    fun environment(): Environment {
        val width = i32()
        val height = i32()
        val insets = Edges(i32(), i32(), i32(), i32())
        val density = f32()
        val fontScale = f32()
        val locale = string()
        val rtl = bool()
        val contrast = entry(Contrast.entries, "contrast", first = 0)
        val reducedMotion = bool()
        val reducedTransparency = bool()
        val differentiateWithoutColor = bool()
        val fontRevision = i32()
        val themeRevision = i32()
        val generation = i32()
        val controls = map(UTF8_BYTE_ORDER, { string() }) {
            ControlMetrics(Edges(f32(), f32(), f32(), f32()), f32(), f32())
        }
        val dark = bool()
        val appVersionName = string()
        val appVersionBuild = string()
        val appState = entry(AppState.entries, "app state", first = 0)
        val is24Hour = bool()
        return Environment(
            width, height, insets, density, fontScale, locale, rtl, contrast,
            reducedMotion, reducedTransparency, differentiateWithoutColor,
            fontRevision, themeRevision, Metrics(generation, controls),
            dark, appVersionName, appVersionBuild, appState, is24Hour,
        )
    }

    fun toEngine(): ToEngine = when (u8()) {
        1 -> {
            val target = target()
            val node = i64()
            val bindingGeneration = i32()
            val observed = i64()
            val event = u8()
            val sequence = i64()
            val payload = props()
            if (payload.values.any { it is PropValue.Handle }) {
                fail(Malformed.HandleNotAllowed, "handles cannot cross this wire boundary")
            }
            ToEngine.Event(target, node, bindingGeneration, observed, event, sequence, payload)
        }
        2 -> ToEngine.Ack(target(), i64())
        3 -> ToEngine.Control(target(), entry(ControlKind.entries, "control"), i64())
        4 -> ToEngine.Surroundings(target(), i64(), environment())
        5 -> ToEngine.IslandReport(target(), i64(), i64(), i64(), i64(), i32(), i32())
        else -> tag("message")
    }

    private fun dataString(budget: DataBudget): String {
        val limit = minOf(MAX_TEXT, budget.remainingBytes())
        val start = input.position()
        val text = string(limit)
        budget.chargeBytes(input.position() - start - 4)
        return text
    }

    fun data(depth: Int, budget: DataBudget): Any? {
        budget.chargeEntry()
        return when (u8()) {
            0 -> null
            1 -> bool()
            2 -> f64()
            3 -> dataString(budget)
            4 -> {
                if (depth >= MAX_DATA_DEPTH) fail(Malformed.TooLarge, "data nested too deep")
                val count = count(1, budget.remainingEntries())
                ArrayList<Any?>(minOf(count, 64)).also { list ->
                    repeat(count) { list += data(depth + 1, budget) }
                }
            }
            5 -> {
                if (depth >= MAX_DATA_DEPTH) fail(Malformed.TooLarge, "data nested too deep")
                val count = count(5, budget.remainingEntries())
                val map = LinkedHashMap<String, Any?>(minOf(count, 64) * 2)
                var last: String? = null
                repeat(count) {
                    val key = dataString(budget)
                    if (last != null && UTF8_BYTE_ORDER.compare(last, key) >= 0) {
                        fail(Malformed.UnorderedKeys, "keys out of order")
                    }
                    last = key
                    map[key] = data(depth + 1, budget)
                }
                map
            }
            6 -> fail(Malformed.HandleNotAllowed, "handles cannot cross this wire boundary")
            else -> tag("data")
        }
    }

    fun textRequest(): TextRequest {
        val spans = list(7, MAX_SPANS) { TextSpan(string(), optional { f64() }, optional { u16() }, bool()) }
        val role = entry(TypeRole.entries, "text role")
        val control = optional { string() }
        val size = optional { f64() }
        val weight = optional { u16() }
        val tracking = optional { f64() }
        val leading = optional { f64() }
        val direction = entry(Flow.entries, "direction", first = 0)
        val ellipsis = bool()
        val tabularNums = bool()
        val emphasized = bool()
        val maxLines = optional { i32() }
        val density = f64()
        val fontScale = f64()
        val fontRevision = i32()
        val generation = i32()
        val locale = string()
        val rtl = bool()
        val selection = i64()
        val width = when (u8()) {
            0 -> TextWidth.Definite(i32())
            1 -> TextWidth.Min
            2 -> TextWidth.Max
            else -> tag("width")
        }
        return TextRequest(
            spans, TextRecipe(role, control, size, weight, tracking, leading, direction, tabularNums, emphasized), ellipsis, maxLines,
            density = density, fontScale = fontScale, fontRevision = fontRevision, generation = generation,
            locale = locale, rtl = rtl, width = width, selection = selection,
        )
    }
}

private class Writer(initialCapacity: Int = 1024) {
    // Sibling records can reuse these arrays. A nested record needs its own while sorting.
    private class Fields(size: Int) {
        val keys = Array(size) { "" }
        val values = arrayOfNulls<Any>(size)
    }
    private var spareFields: Fields? = null
    private var out = ByteBuffer.allocate(initialCapacity).order(ByteOrder.LITTLE_ENDIAN)

    private fun room(count: Int): ByteBuffer {
        if (count > MAX_MESSAGE - out.position()) {
            fail(Malformed.TooLarge, "message over its limit")
        }
        if (out.remaining() < count) {
            val needed = out.position() + count
            val grown = minOf(MAX_MESSAGE.toLong(), maxOf(out.capacity().toLong() * 2L, needed.toLong())).toInt()
            val larger = ByteBuffer.allocate(grown)
            out.flip()
            out = larger.order(ByteOrder.LITTLE_ENDIAN).put(out)
        }
        return out
    }

    fun finish(): ByteArray = out.array().copyOf(out.position())

    fun u8(value: Int) {
        if (value !in 0..0xff) fail(Malformed.TooLarge, "u8 out of range: $value")
        room(1).put(value.toByte())
    }

    fun u16(value: Int) {
        if (value !in 0..0xffff) fail(Malformed.TooLarge, "u16 out of range: $value")
        room(2).putShort(value.toShort())
    }

    fun i32(value: Int) { room(4).putInt(value) }
    fun i64(value: Long) { room(8).putLong(value) }
    fun bool(value: Boolean) { u8(if (value) 1 else 0) }
    fun f32(value: Float) {
        if (!value.isFinite()) fail(Malformed.NotFinite, "number is not finite")
        room(4).putFloat(value)
    }
    fun f64(value: Double) {
        if (!value.isFinite()) fail(Malformed.NotFinite, "number is not finite")
        room(8).putDouble(value)
    }

    fun string(text: String, budget: DataBudget? = null) {
        val len = text.length
        var ascii = true
        for (i in 0 until len) {
            if (text[i].code >= 0x80) {
                ascii = false
                break
            }
        }
        if (ascii) {
            if (len > MAX_TEXT) fail(Malformed.TooLarge, "text over its limit")
            budget?.chargeBytes(len)
            i32(len)
            if (len > 0) {
                val buf = room(len)
                val array = buf.array()
                val start = buf.arrayOffset() + buf.position()
                for (i in 0 until len) {
                    array[start + i] = text[i].code.toByte()
                }
                buf.position(buf.position() + len)
            }
            return
        }
        val bytes = try {
            UTF8_ENCODER.get().reset().encode(CharBuffer.wrap(text))
        } catch (_: CharacterCodingException) {
            fail(Malformed.NotUtf8, "text is not UTF-8")
        }
        val byteLen = bytes.remaining()
        if (byteLen > MAX_TEXT) fail(Malformed.TooLarge, "text over its limit")
        budget?.chargeBytes(byteLen)
        i32(byteLen)
        room(byteLen).put(bytes)
    }

    inline fun <T : Any> optional(value: T?, write: (T) -> Unit) {
        bool(value != null)
        value?.let(write)
    }

    fun target(target: Target) { i32(target.surface); i32(target.mountGeneration); i64(target.attachment) }
    fun handleLease(lease: HandleLease) {
        i64(lease.leaseId); i64(lease.attachment); i64(lease.kindHash); i64(lease.generation)
    }

    fun color(color: ColorValue) = when (color) {
        is ColorValue.Role -> { u8(1); u8(color.role.ordinal + 1); u8(color.part.ordinal + 1) }
        is ColorValue.Literal -> {
            u8(2); i32(color.light); i32(color.dark); i32(color.lightContrast); i32(color.darkContrast)
        }
    }

    fun length(length: LengthValue) = when (length) {
        LengthValue.Auto -> u8(0)
        is LengthValue.Fixed -> { u8(1); f64(length.value) }
        is LengthValue.Percent -> { u8(2); f64(length.value) }
        is LengthValue.Named -> { u8(3); u8(length.space.ordinal + 1) }
    }

    fun span(span: TextSpan) {
        string(span.text)
        optional(span.size) { f64(it) }
        optional(span.weight) { u16(it) }
        bool(span.italic)
        optional(span.color) { color(it) }
    }

    fun value(value: PropValue) {
        when (value) {
            is PropValue.Bool -> { u8(1); bool(value.value) }
            is PropValue.Whole -> { u8(2); i32(value.value) }
            is PropValue.Number -> { u8(3); f64(value.value) }
            is PropValue.Str -> { u8(4); string(value.value) }
            is PropValue.Choice -> { u8(5); u16(value.index) }
            is PropValue.Color -> { u8(6); color(value.value) }
            is PropValue.Length -> { u8(7); length(value.value) }
            is PropValue.Spans -> {
                if (value.value.size > MAX_SPANS) fail(Malformed.TooLarge, "too many spans")
                u8(8); i32(value.value.size); value.value.forEach(::span)
            }
            is PropValue.Scopes -> {
                if (value.value.size > MAX_SCOPES) fail(Malformed.TooLarge, "too many scopes")
                u8(9)
                i32(value.value.size)
                for (scope in value.value) {
                    if (scope.size > MAX_MAP_ENTRIES) fail(Malformed.TooLarge, "too many scope entries")
                    i32(scope.size)
                    for ((role, pair) in scope.toSortedMap()) { u8(role.ordinal + 1); color(pair.fill); color(pair.ink) }
                }
            }
            is PropValue.Handle -> { u8(10); handleLease(value.lease) }
        }
    }

    fun props(props: Map<Int, PropValue>) {
        val size = props.size
        if (size > MAX_MAP_ENTRIES) fail(Malformed.TooLarge, "too many props")
        i32(size)
        if (size == 0) return
        if (size == 1) {
            val entry = props.entries.first()
            u16(entry.key)
            value(entry.value)
            return
        }
        var sorted = true
        var prev = Int.MIN_VALUE
        for (id in props.keys) {
            if (id <= prev) {
                sorted = false
                break
            }
            prev = id
        }
        if (sorted) {
            for ((id, value) in props) {
                u16(id)
                value(value)
            }
        } else {
            for ((id, value) in props.toSortedMap()) {
                u16(id)
                value(value)
            }
        }
    }

    fun message(message: ToEngine) {
        when (message) {
            is ToEngine.Event -> {
                if (message.payload.values.any { it is PropValue.Handle }) {
                    fail(Malformed.HandleNotAllowed, "handles cannot cross this wire boundary")
                }
                u8(1); target(message.target)
                i64(message.node); i32(message.bindingGeneration); i64(message.observed); u8(message.event)
                i64(message.sequence); props(message.payload)
            }
            is ToEngine.Ack -> { u8(2); target(message.target); i64(message.revision) }
            is ToEngine.Control -> {
                u8(3); target(message.target); u8(message.kind.ordinal + 1); i64(message.seen)
            }
            is ToEngine.Surroundings -> {
                u8(4); target(message.target); i64(message.revision); environment(message.environment)
            }
            is ToEngine.IslandReport -> {
                u8(5); target(message.target)
                i64(message.node); i64(message.environment); i64(message.measureRev)
                i64(message.sequence); i32(message.widthPx); i32(message.heightPx)
            }
        }
    }

    fun environment(env: Environment) {
        i32(env.width); i32(env.height)
        with(env.insets) { i32(start); i32(top); i32(end); i32(bottom) }
        f32(env.density); f32(env.fontScale); string(env.locale); bool(env.rtl); u8(env.contrast.ordinal)
        bool(env.reducedMotion); bool(env.reducedTransparency); bool(env.differentiateWithoutColor)
        i32(env.fontRevision); i32(env.themeRevision)
        i32(env.metrics.generation)
        if (env.metrics.controls.size > MAX_MAP_ENTRIES) fail(Malformed.TooLarge, "too many controls")
        i32(env.metrics.controls.size)
        for ((name, control) in env.metrics.controls.toSortedMap(UTF8_BYTE_ORDER)) {
            string(name)
            with(control.inset) { f32(start); f32(top); f32(end); f32(bottom) }
            f32(control.minWidth); f32(control.minHeight)
        }
        bool(env.dark)
        string(env.appVersionName)
        string(env.appVersionBuild)
        u8(env.appState.ordinal)
        bool(env.is24Hour)
    }

    fun metrics(metrics: TextMetrics) {
        if (metrics.baselines.size > MAX_TEXT) fail(Malformed.TooLarge, "too many baselines")
        if (metrics.lineEnds.size > MAX_TEXT) fail(Malformed.TooLarge, "too many line ends")
        i32(metrics.width); i32(metrics.height)
        i32(metrics.baselines.size); metrics.baselines.forEach(::f32)
        i32(metrics.lineEnds.size); metrics.lineEnds.forEach(::i32)
        i32(metrics.lines); bool(metrics.overflow)
    }

    fun data(value: Any?, depth: Int, budget: DataBudget) {
        budget.chargeEntry()
        when (value) {
            null -> u8(0)
            is Boolean -> { u8(1); bool(value) }
            is Number -> { u8(2); f64(value.toDouble()) }
            is String -> { u8(3); string(value, budget) }
            is HandleLease, is PropValue.Handle ->
                fail(Malformed.HandleNotAllowed, "handles cannot cross this wire boundary")
            is Collection<*> -> {
                if (depth >= MAX_DATA_DEPTH) fail(Malformed.TooLarge, "data nested too deep")
                if (value.size > budget.remainingEntries()) fail(Malformed.TooLarge, "data has too many entries")
                u8(4)
                i32(value.size)
                val start = out.position()
                var seen = 0
                for (item in value) {
                    data(item, depth + 1, budget)
                    if (++seen == 8 && value.size >= 32) {
                        // Sample the first few elements. A size hint must never reject valid data.
                        val average = (out.position() - start + 7) / 8
                        val estimate = average.toLong() * (value.size - seen) * 9 / 8
                        room(minOf(estimate, 256L * 1024, (MAX_MESSAGE - out.position()).toLong()).toInt())
                    }
                }
            }
            is Map<*, *> -> {
                if (depth >= MAX_DATA_DEPTH) fail(Malformed.TooLarge, "data nested too deep")
                val size = value.size
                if (size > budget.remainingEntries()) fail(Malformed.TooLarge, "data has too many entries")
                u8(5)
                i32(size)
                if (size == 0) return
                if (size == 1) {
                    val entry = value.entries.first()
                    val key = entry.key as? String ?: fail(Malformed.UnknownTag, "keys must be strings")
                    string(key, budget)
                    data(entry.value, depth + 1, budget)
                    return
                }
                var sorted = true
                var prevKey: String? = null
                for (rawKey in value.keys) {
                    val key = rawKey as? String ?: fail(Malformed.UnknownTag, "keys must be strings")
                    if (prevKey != null && UTF8_BYTE_ORDER.compare(prevKey, key) >= 0) {
                        sorted = false
                        break
                    }
                    prevKey = key
                }
                if (sorted) {
                    for ((rawKey, field) in value) {
                        string(rawKey as String, budget)
                        data(field, depth + 1, budget)
                    }
                } else {
                    val fields = spareFields?.takeIf { it.keys.size >= size } ?: Fields(size)
                    spareFields = null
                    val keys = fields.keys
                    val vals = fields.values
                    var idx = 0
                    for ((rawKey, field) in value) {
                        val key = rawKey as? String ?: fail(Malformed.UnknownTag, "keys must be strings")
                        keys[idx] = key
                        vals[idx] = field
                        idx++
                    }
                    // Insertion sort (tiny maps: cards have 3 keys, ops have 3-4 keys) — zero TreeMap/Node allocs.
                    for (i in 1 until size) {
                        val k = keys[i]
                        val v = vals[i]
                        var j = i - 1
                        while (j >= 0 && UTF8_BYTE_ORDER.compare(keys[j], k) > 0) {
                            keys[j + 1] = keys[j]
                            vals[j + 1] = vals[j]
                            j--
                        }
                        keys[j + 1] = k
                        vals[j + 1] = v
                    }
                    for (i in 0 until size) {
                        string(keys[i], budget)
                        data(vals[i], depth + 1, budget)
                        vals[i] = null
                        keys[i] = ""
                    }
                    if (size <= 16) spareFields = fields
                }
            }
            else -> fail(Malformed.UnknownTag, "${value::class} can't cross to the scripts")
        }
    }
}
