package dev.perigee.cards.checks

import android.content.res.Configuration
import android.util.Log
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getAllSemanticsNodes
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import dev.perigee.api.TextMetrics
import dev.perigee.api.TextRequest
import dev.perigee.api.TextWidth
import dev.perigee.api.TypeRole
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

private val DENSITIES = listOf(420, 560)
private val SCALES = listOf(1f, 1.15f, 1.3f, 1.5f, 1.8f, 2f)
private val WIDTHS = listOf(330, 190)

private class Case(val id: String, val text: Any, val plain: String, val role: TypeRole, val lines: Int?, val width: Int)

/** Every string at its wrap points, as the engine measured it and as Compose drew it. */
internal suspend fun Checks.parity() {
    val corpus = JSONArray(activity!!.assets.open("corpus.json").use { it.readBytes().decodeToString() })
    for (dpi in DENSITIES) for (scale in SCALES) for (right in listOf(false, true)) {
        if (right && scale != 1f && scale != 2f) continue
        check("parity_${dpi}dpi_${scale}x_${if (right) "rtl" else "ltr"}") { compareTexts(corpus, dpi, scale, right) }
    }
}

private suspend fun Checks.compareTexts(corpus: JSONArray, dpi: Int, scale: Float, right: Boolean) {
    // The platform's own table for large text, which isn't linear.
    density = Density(
        activity!!.createConfigurationContext(Configuration().apply { densityDpi = dpi; fontScale = scale }),
    )
    rtl = right
    val s = ready()
    var compared = 0
    var wraps = 0
    var rewrapped = 0
    val wrong = ArrayList<String>()
    for (role in listOf(TypeRole.Body, TypeRole.Title)) for (lines in listOf(null, 2)) {
        val model = s.text.answers.keys.last { it.recipe.role == role && it.generation == s.generation() }
        val cases = withContext(Dispatchers.Default) {
            (0 until corpus.length()).flatMap { i -> s.cases(corpus.getJSONObject(i), model.copy(maxLines = lines, ellipsis = lines != null)) }
        }
        s.tell("${role.name} $lines", cases.map { it.input(density!!.density) })
        until("the texts", 15_000) { s.shows("setups 2, command ${role.name} $lines") }
        s.settled()
        val drawn = drawnTexts()
        for (case in cases) {
            val name = "${case.id} ${role.name} $lines at ${case.width}"
            val asked = s.text.answers.entries.lastOrNull { (it, _) ->
                it.generation == s.generation() && it.width == TextWidth.Definite(case.width) &&
                    it.recipe.role == role && it.maxLines == lines && plain(it) == case.plain
            }?.value
            val shown = drawn.filter {
                it.layoutInput.text.text == case.plain && it.size.width == case.width
            }
            if (asked == null || shown.isEmpty()) { wrong += "$name is missing (${asked != null}, ${shown.size})"; continue }
            shown.forEach { layout -> difference(asked, layout)?.let { wrong += "$name: $it" } }
            compared++
        }
        // One pixel less has to matter, or these aren't wrap points.
        for (group in cases.groupBy { it.id }.values) for ((less, exact) in group.chunked(3).filter { it.size == 3 }) {
            wraps++
            val (before, after) = listOf(less, exact).map { case ->
                drawn.first { it.layoutInput.text.text == case.plain && it.size.width == case.width }
            }
            if (List(before.lineCount, before::getLineEnd) != List(after.lineCount, after::getLineEnd)) rewrapped++
        }
    }
    Log.i(TAG, "compared $compared texts at $wraps wrap points, $rewrapped rewrap one pixel earlier, ${wrong.size} differ")
    wrong.take(8).forEach { Log.i(TAG, "  $it") }
    check(rewrapped > wraps * 9 / 10) { "only $rewrapped of $wraps widths were wrap points" }
    check(wrong.isEmpty()) { "${wrong.size} of $compared differ, first ${wrong.first()}" }
}

private fun plain(request: TextRequest) = request.spans.joinToString("") { it.text }

private fun Checks.Screen.generation() = text.answers.keys.maxOf { it.generation }

private fun Case.input(density: Float) = mapOf(
    "id" to "$id ${role.name} $lines $width", "text" to text, "role" to role.name.lowercase(),
    "width" to width.toDouble() / density, "lines" to lines?.toLong(),
)

/** W is the narrowest width that still breaks the lines in the same places. */
private fun Checks.Screen.cases(entry: JSONObject, model: TextRequest): List<Case> {
    val spans = entry.optJSONArray("text")?.let { list ->
        List(list.length()) { i ->
            val span = list.getJSONObject(i)
            dev.perigee.api.TextSpan(
                span.getString("text"),
                size = if (span.has("size")) span.getDouble("size") else null,
                weight = if (span.has("weight")) span.getInt("weight") else null,
                italic = span.optBoolean("italic"),
            )
        }
    } ?: listOf(dev.perigee.api.TextSpan(entry.getString("text")))
    val text: Any = if (entry.get("text") is String) spans.single().text else spans.map {
        buildMap {
            put("text", it.text)
            it.size?.let { size -> put("size", size) }
            it.weight?.let { weight -> put("weight", weight.toLong()) }
            if (it.italic) put("italic", true)
        }
    }
    val plain = spans.joinToString("") { it.text }
    fun at(width: Int) = text.let {
        port.measure(model.copy(spans = spans, width = TextWidth.Definite(width))).lineEnds
    }
    return WIDTHS.flatMap { dp ->
        val start = (dp * model.density).toInt()
        val lines = at(start)
        var bad = 8
        var good = start
        while (good - bad > 1) {
            val middle = (good + bad) / 2
            if (at(middle).contentEquals(lines)) good = middle else bad = middle
        }
        listOf(good - 1, good, good + 1)
    }.distinct().map { Case(entry.getString("id"), text, plain, model.recipe.role, model.maxLines, it) }
}

private fun Checks.drawnTexts(): List<TextLayoutResult> =
    (composeView() as RootForTest).semanticsOwner.getAllSemanticsNodes(mergingEnabled = false).mapNotNull { node ->
        val results = ArrayList<TextLayoutResult>()
        node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(results)
        results.firstOrNull()
    }

private fun difference(asked: TextMetrics, drawn: TextLayoutResult): String? {
    fun <T> differ(what: String, a: T, b: T) = if (a == b) null else "$what $a, drawn $b"
    return differ("lines", asked.lines, drawn.lineCount)
        ?: differ("line ends", asked.lineEnds.toList(), List(drawn.lineCount) { drawn.getLineEnd(it) })
        ?: differ("baselines", asked.baselines.toList(), List(drawn.lineCount) { drawn.getLineBaseline(it) })
        ?: differ("size", asked.width to asked.height, drawn.size.width to drawn.size.height)
        ?: differ("overflow", asked.overflow, drawn.hasVisualOverflow)
}
