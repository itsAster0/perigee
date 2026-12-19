package dev.perigee.spike.counter

import java.nio.ByteBuffer
import java.nio.ByteOrder

class WireException(message: String) : Exception(message)

/** Checks every length before allocating. */
class Reader(bytes: ByteArray, from: Int = 0, length: Int = bytes.size) {
    private val b: ByteBuffer = ByteBuffer.wrap(bytes, from, length).order(ByteOrder.LITTLE_ENDIAN)
    val left get() = b.remaining()
    private fun need(n: Int) {
        if (n < 0 || n > b.remaining()) throw WireException("truncated")
    }
    fun u8(): Int { need(1); return b.get().toInt() and 0xff }
    fun u16(): Int { need(2); return b.short.toInt() and 0xffff }
    fun i32(): Int { need(4); return b.int }
    fun i64(): Long { need(8); return b.long }
    fun f32(): Float { need(4); return b.float.also { if (!it.isFinite()) throw WireException("not finite") } }
    fun bytes(): ByteArray { val n = i32(); need(n); return ByteArray(n).also { b.get(it) } }
    fun string(): String { val n = i32(); need(n); return String(b.array(), b.position(), n).also { b.position(b.position() + n) } }
    fun end() { if (b.hasRemaining()) throw WireException("trailing bytes") }
}

enum class Kind { Bool, Int, Num, Str }

/** Field order is the wire order of the schema format. */
class Schema(val kind: Int, vararg val fields: Pair<Int, Kind>)

val VIEW = Schema(1, 1 to Kind.Num, 2 to Kind.Num, 3 to Kind.Bool)
val TEXT = Schema(2, 1 to Kind.Str, 2 to Kind.Int)
val BUTTON = Schema(3, 1 to Kind.Str, 2 to Kind.Int)
val SCHEMAS = listOf(VIEW, TEXT, BUTTON).associateBy { it.kind }

private fun Reader.value(kind: Kind): Any = when (kind) {
    Kind.Bool -> when (u8()) { 0 -> false; 1 -> true; else -> throw WireException("bad bool") }
    Kind.Int -> i32()
    Kind.Num -> f32()
    Kind.Str -> string()
}

fun decodeProps(format: Int, schema: Schema, r: Reader, put: (Int, Any) -> Unit) {
    if (format == 0) {
        val count = r.u16()
        if (count > 64) throw WireException("too many props")
        repeat(count) {
            val id = r.u16(); val tag = r.u8()
            val kind = Kind.entries.getOrNull(tag - 1) ?: throw WireException("bad tag $tag")
            val field = schema.fields.firstOrNull { it.first == id } ?: throw WireException("unknown prop $id")
            if (field.second != kind) throw WireException("wrong type for $id")
            put(id, r.value(kind))
        }
    } else {
        val bits = IntArray((schema.fields.size + 7) / 8) { r.u8() }
        for (i in 0 until bits.size * 8) if (bits[i / 8] shr (i % 8) and 1 == 1) {
            val (id, kind) = schema.fields.getOrNull(i) ?: throw WireException("unknown field $i")
            put(id, r.value(kind))
        }
    }
    r.end()
}
