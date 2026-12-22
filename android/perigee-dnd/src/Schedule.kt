package dev.perigee.dnd

/** A time range in Unix milliseconds. It ends just before `toMs`. */
data class DndWindow(val fromMs: Long, val toMs: Long, val label: String)

/** Windows may overlap and come in any order. */
data class DndSchedule(val name: String, val triggerDescription: String, val windows: List<DndWindow>)

internal data class Span(val fromMs: Long, val toMs: Long)

/** Joins windows that overlap or touch, so Do Not Disturb never drops out between them. */
internal fun List<DndWindow>.spans(): List<Span> {
    val spans = mutableListOf<Span>()
    for (window in filter { it.toMs > it.fromMs }.sortedBy { it.fromMs }) {
        val last = spans.lastOrNull()
        if (last == null || window.fromMs > last.toMs) spans += Span(window.fromMs, window.toMs)
        else spans[spans.lastIndex] = last.copy(toMs = maxOf(last.toMs, window.toMs))
    }
    return spans
}

/** What holds at one time, and when that changes. Without a next change nothing needs to wake up. */
internal data class Moment(val active: Boolean, val label: String?, val nextMs: Long?)

/** The label is that of the open window that started last. */
internal fun List<DndWindow>.at(nowMs: Long): Moment {
    val span = spans().firstOrNull { it.toMs > nowMs } ?: return Moment(false, null, null)
    if (span.fromMs > nowMs) return Moment(false, null, span.fromMs)
    val open = filter { nowMs in it.fromMs until it.toMs }.maxByOrNull { it.fromMs }
    return Moment(true, open?.label, span.toMs)
}

internal fun DndSchedule.encode(): String {
    val rows = windows.joinToString(",") {
        """{"from_ms":${it.fromMs},"to_ms":${it.toMs},"label":${quote(it.label)}}"""
    }
    return """{"name":${quote(name)},"trigger_description":${quote(triggerDescription)},"windows":[$rows]}"""
}

/** Null for text that another version of the app wrote in another shape. */
internal fun decodeSchedule(text: String): DndSchedule? = runCatching {
    val root = JsonText(text).root() as Map<*, *>
    val windows = (root["windows"] as List<*>).map {
        val row = it as Map<*, *>
        DndWindow(row["from_ms"] as Long, row["to_ms"] as Long, row["label"] as String)
    }
    DndSchedule(root["name"] as String, root["trigger_description"] as String, windows)
}.getOrNull()

private fun quote(text: String) = buildString {
    append('"')
    for (char in text) when {
        char == '"' || char == '\\' -> append('\\').append(char)
        char < ' ' -> append("\\u").append(char.code.toString(16).padStart(4, '0'))
        else -> append(char)
    }
    append('"')
}

/** Reads JSON with whole numbers only. Android's own reader is missing from tests on the JVM. */
private class JsonText(private val text: String) {
    private var at = 0

    fun root(): Any? = value().also { require(peek() == null) }

    private fun peek(): Char? {
        while (at < text.length && text[at] in " \t\r\n") at++
        return text.getOrNull(at)
    }

    private fun take(char: Char) { require(peek() == char); at++ }

    private fun items(open: Char, close: Char, item: () -> Unit) {
        take(open)
        if (peek() != close) {
            item()
            while (peek() == ',') { at++; item() }
        }
        take(close)
    }

    private fun value(): Any? = when (peek()) {
        '{' -> buildMap { items('{', '}') { val key = string(); take(':'); put(key, value()) } }
        '[' -> buildList { items('[', ']') { add(value()) } }
        '"' -> string()
        else -> {
            val start = at
            while (at < text.length && (text[at].isLetterOrDigit() || text[at] == '-')) at++
            when (val word = text.substring(start, at)) {
                "null" -> null
                "true" -> true
                "false" -> false
                else -> word.toLong()
            }
        }
    }

    private fun string(): String = buildString {
        take('"')
        while (text[at] != '"') {
            val char = text[at++]
            append(if (char == '\\') escaped() else char)
        }
        at++
    }

    private fun escaped(): Char = when (val char = text[at++]) {
        '"', '\\', '/' -> char
        'b' -> '\b'
        'f' -> '\u000c'
        'n' -> '\n'
        'r' -> '\r'
        't' -> '\t'
        else -> {
            require(char == 'u')
            at += 4
            text.substring(at - 4, at).toInt(16).toChar()
        }
    }
}
