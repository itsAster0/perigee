package dev.perigee.api

import java.io.File

/** Just enough JSON to read the shared vectors. Numbers become [Double]. */
class Json(private val text: String) {
    private var at = 0

    private fun skip() { while (at < text.length && text[at].isWhitespace()) at++ }
    private fun take(char: Char) { skip(); check(text[at] == char) { "$char expected at $at" }; at++ }
    private fun next(char: Char): Boolean { skip(); return (text[at] == char).also { if (it) at++ } }

    fun value(): Any? {
        skip()
        return when (text[at]) {
            '{' -> {
                take('{')
                val map = LinkedHashMap<String, Any?>()
                if (!next('}')) do { skip(); val key = string(); take(':'); map[key] = value() } while (next(',') || !next('}'))
                map
            }
            '[' -> {
                take('[')
                val list = ArrayList<Any?>()
                if (!next(']')) do list += value() while (next(',') || !next(']'))
                list
            }
            '"' -> string()
            else -> {
                val start = at
                while (at < text.length && text[at] !in ",]} \n") at++
                when (val word = text.substring(start, at)) {
                    "null" -> null
                    "true" -> true
                    "false" -> false
                    else -> word.toDouble()
                }
            }
        }
    }

    private fun string(): String {
        take('"')
        val out = StringBuilder()
        while (text[at] != '"') {
            if (text[at] != '\\') { out.append(text[at++]); continue }
            at++
            when (val char = text[at++]) {
                'n' -> out.append('\n')
                't' -> out.append('\t')
                'u' -> { out.append(text.substring(at, at + 4).toInt(16).toChar()); at += 4 }
                else -> out.append(char)
            }
        }
        at++
        return out.toString()
    }

    companion object {
        @Suppress("UNCHECKED_CAST")
        fun vectors(file: String): List<Map<String, Any?>> {
            var folder = File("").absoluteFile
            while (!File(folder, "tests/vectors").exists()) {
                folder = checkNotNull(folder.parentFile) { "tests/vectors not found" }
            }
            return Json(File(folder, "tests/vectors/$file").readText()).value() as List<Map<String, Any?>>
        }
    }
}

fun bytes(hex: String) = ByteArray(hex.length / 2) { hex.substring(it * 2, it * 2 + 2).toInt(16).toByte() }

fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it) }
