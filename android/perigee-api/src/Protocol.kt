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
 * Perigee's own bytes, the same over every transport. `perigee-types` defines them and
 * `tests/vectors` pins them.
 */
public object Protocol {
    public const val VERSION: Int = 3
    private const val MAX_MESSAGE = 8 * 1024 * 1024

    public fun decode(bytes: ByteArray): ToRenderer = read(bytes) { toRenderer() }
    public fun decodeToEngine(bytes: ByteArray): ToEngine = read(bytes) { toEngine() }
    public fun encode(message: ToEngine): ByteArray = write { message(message) }
    public fun encode(environment: Environment): ByteArray = write { environment(environment) }
    public fun decodeTextRequest(bytes: ByteArray): TextRequest = read(bytes) { textRequest() }
    public fun decodeTextRequests(bytes: ByteArray): List<TextRequest> =
        read(bytes) { list(51, MAX_TEXT_BATCH) { textRequest() } }
    public fun encode(metrics: TextMetrics): ByteArray = write { metrics(metrics) }
    public fun encodeTextMetricsBatch(metrics: List<TextMetrics>): ByteArray = write {
        require(metrics.size <= MAX_TEXT_BATCH) { "text batch over its limit" }
        i32(metrics.size)
        metrics.forEach(::metrics)
    }

    /** `null`, booleans, numbers, strings, lists, and maps with string keys. */
    public fun encodeData(value: Any?): ByteArray = write { data(value, 0) }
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

    private inline fun write(body: Writer.() -> Unit): ByteArray {
        val writer = Writer()
        writer.u16(VERSION)
        writer.body()
        return writer.finish()
    }
}

private fun fail(reason: Malformed, message: String): Nothing = throw ProtocolException(reason, message)

private const val MAX_TEXT = 64 * 1024
private const val MAX_TEXT_BATCH = 4096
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
        return ArrayList<T>(count).also { list -> repeat(count) { list += read() } }
    }

    inline fun <K, V> map(comparator: Comparator<K>, readKey: () -> K, readValue: () -> V): Map<K, V> {
        val count = count(2, 1024)
        val map = LinkedHashMap<K, V>(count * 2)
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
        8 -> PropValue.Spans(list(8, 256) { span() })
        9 -> PropValue.Scopes(list(4, 16) { scope() })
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
        else -> tag("operation")
    }

    fun node() = NodeRecord(
        i64(), u16(), optional { i64() }, props(), binding(), rect(), optional { size() }, optional { i64() },
    )

    fun toRenderer(): ToRenderer = when (u8()) {
        1 -> ToRenderer.Batch(target(), i64(), i64(), i64(), list(9, Int.MAX_VALUE) { op() })
        2 -> ToRenderer.Snapshot(target(), i64(), i64(), list(41, Int.MAX_VALUE) { node() })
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
        return Environment(
            width, height, insets, density, fontScale, locale, rtl, contrast,
            reducedMotion, reducedTransparency, differentiateWithoutColor,
            fontRevision, themeRevision, Metrics(generation, controls),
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
        val spans = list(7, 256) { TextSpan(string(), optional { f64() }, optional { u16() }, bool()) }
        val role = entry(TypeRole.entries, "text role")
        val control = optional { string() }
        val size = optional { f64() }
        val weight = optional { u16() }
        val tracking = optional { f64() }
        val leading = optional { f64() }
        val direction = entry(Flow.entries, "direction", first = 0)
        val ellipsis = bool()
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
            spans, TextRecipe(role, control, size, weight, tracking, leading, direction), ellipsis, maxLines,
            density = density, fontScale = fontScale, fontRevision = fontRevision, generation = generation,
            locale = locale, rtl = rtl, width = width, selection = selection,
        )
    }
}

private class Writer {
    private var out = ByteBuffer.allocate(256).order(ByteOrder.LITTLE_ENDIAN)

    private fun room(count: Int): ByteBuffer {
        if (out.remaining() < count) {
            val larger = ByteBuffer.allocate(maxOf(out.capacity() * 2, out.position() + count))
            out.flip()
            out = larger.order(ByteOrder.LITTLE_ENDIAN).put(out)
        }
        return out
    }

    fun finish(): ByteArray = out.array().copyOf(out.position())

    fun u8(value: Int) {
        require(value in 0..0xff) { "u8 out of range: $value" }
        room(1).put(value.toByte())
    }

    fun u16(value: Int) {
        require(value in 0..0xffff) { "u16 out of range: $value" }
        room(2).putShort(value.toShort())
    }

    fun i32(value: Int) { room(4).putInt(value) }
    fun i64(value: Long) { room(8).putLong(value) }
    fun bool(value: Boolean) { u8(if (value) 1 else 0) }
    fun f32(value: Float) { require(value.isFinite()); room(4).putFloat(value) }
    fun f64(value: Double) { require(value.isFinite()); room(8).putDouble(value) }

    fun string(text: String) {
        val len = text.length
        var ascii = true
        for (i in 0 until len) {
            if (text[i].code >= 0x80) {
                ascii = false
                break
            }
        }
        if (ascii) {
            require(len <= MAX_TEXT) { "text over its limit" }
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
            throw IllegalArgumentException("text contains invalid Unicode")
        }
        require(bytes.remaining() <= MAX_TEXT) { "text over its limit" }
        i32(bytes.remaining())
        room(bytes.remaining()).put(bytes)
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
            is PropValue.Spans -> { u8(8); i32(value.value.size); value.value.forEach(::span) }
            is PropValue.Scopes -> {
                u8(9)
                i32(value.value.size)
                for (scope in value.value) {
                    i32(scope.size)
                    for ((role, pair) in scope.toSortedMap()) { u8(role.ordinal + 1); color(pair.fill); color(pair.ink) }
                }
            }
            is PropValue.Handle -> { u8(10); handleLease(value.lease) }
        }
    }

    fun props(props: Map<Int, PropValue>) {
        i32(props.size)
        for ((id, value) in props.toSortedMap()) { u16(id); value(value) }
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
        i32(env.metrics.controls.size)
        for ((name, control) in env.metrics.controls.toSortedMap(UTF8_BYTE_ORDER)) {
            string(name)
            with(control.inset) { f32(start); f32(top); f32(end); f32(bottom) }
            f32(control.minWidth); f32(control.minHeight)
        }
    }

    fun metrics(metrics: TextMetrics) {
        i32(metrics.width); i32(metrics.height)
        i32(metrics.baselines.size); metrics.baselines.forEach(::f32)
        i32(metrics.lineEnds.size); metrics.lineEnds.forEach(::i32)
        i32(metrics.lines); bool(metrics.overflow)
    }

    fun data(value: Any?, depth: Int) {
        require(depth <= 32) { "data nested too deep" }
        when (value) {
            null -> u8(0)
            is Boolean -> { u8(1); bool(value) }
            is Number -> { u8(2); f64(value.toDouble()) }
            is String -> { u8(3); string(value) }
            is HandleLease, is PropValue.Handle ->
                fail(Malformed.HandleNotAllowed, "handles cannot cross this wire boundary")
            is Collection<*> -> { u8(4); i32(value.size); value.forEach { data(it, depth + 1) } }
            is Map<*, *> -> {
                u8(5)
                i32(value.size)
                val fields = value.entries.associate { (name, field) ->
                    (name as? String ?: throw IllegalArgumentException("keys must be strings")) to field
                }
                for ((name, field) in fields.toSortedMap(UTF8_BYTE_ORDER)) { string(name); data(field, depth + 1) }
            }
            else -> throw IllegalArgumentException("${value::class} can't cross to the scripts")
        }
    }
}
