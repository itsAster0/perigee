package dev.perigee.spike.measure

import android.content.Context
import android.os.Trace
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import org.json.JSONArray

data class Sample(val id: String, val script: String, val text: String)

fun loadSamples(context: Context): List<Sample> {
    val json = JSONArray(context.assets.open("text-strings.json").bufferedReader().readText())
    return List(json.length()) { i ->
        json.getJSONObject(i).let { Sample(it.getString("id"), it.getString("script"), it.getString("text")) }
    }
}

/** Everything the engine thread holds. All of it is captured once in composition. */
class Env(
    val fonts: FontFamily.Resolver,
    val density: Density,
    /** Material's `LocalTextStyle`. `Text(style = ...)` ignores it, so only the negative control uses it. */
    val ambient: TextStyle,
)

data class Spec(
    val id: String,
    val text: String,
    val style: TextStyle,
    val width: Int,
    val dir: LayoutDirection = LayoutDirection.Ltr,
    val maxLines: Int = Int.MAX_VALUE,
) {
    val overflow get() = if (maxLines == Int.MAX_VALUE) TextOverflow.Clip else TextOverflow.Ellipsis
}

fun fixedWidth(w: Int) = Constraints(minWidth = w, maxWidth = w)

/** One per thread: `TextMeasurer` itself is not thread-safe. */
fun Env.measurer(cacheSize: Int = 0) = TextMeasurer(fonts, density, LayoutDirection.Ltr, cacheSize)

fun TextMeasurer.run(spec: Spec, env: Env, mergeAmbient: Boolean = false): TextLayoutResult =
    measure(
        text = AnnotatedString(spec.text),
        style = if (mergeAmbient) env.ambient.merge(spec.style) else spec.style,
        overflow = spec.overflow,
        maxLines = spec.maxLines,
        constraints = fixedWidth(spec.width),
        layoutDirection = spec.dir,
        density = env.density,
        fontFamilyResolver = env.fonts,
    )

/** What must agree between the measured layout and the drawn one. */
data class Lines(
    val width: Int,
    val height: Int,
    val ends: List<Int>,
    val visibleEnds: List<Int>,
    val baselines: List<Float>,
    val lefts: List<Float>,
    val rights: List<Float>,
    val overflow: Boolean,
)

fun TextLayoutResult.lines() = Lines(
    size.width,
    size.height,
    List(lineCount) { getLineEnd(it) },
    List(lineCount) { getLineEnd(it, visibleEnd = true) },
    List(lineCount) { getLineBaseline(it) },
    List(lineCount) { getLineLeft(it) },
    List(lineCount) { getLineRight(it) },
    hasVisualOverflow,
)

fun diff(a: Lines, b: Lines): String? = when {
    a == b -> null
    a.ends != b.ends -> "ends ${a.ends} vs ${b.ends}"
    a.visibleEnds != b.visibleEnds -> "visibleEnds ${a.visibleEnds} vs ${b.visibleEnds}"
    a.baselines != b.baselines -> "baselines ${a.baselines} vs ${b.baselines}"
    a.width != b.width || a.height != b.height -> "size ${a.width}x${a.height} vs ${b.width}x${b.height}"
    a.overflow != b.overflow -> "overflow ${a.overflow} vs ${b.overflow}"
    else -> "line x positions differ"
}

inline fun <T> traced(name: String, block: () -> T): T {
    Trace.beginSection(name)
    try {
        return block()
    } finally {
        Trace.endSection()
    }
}

inline fun millis(block: () -> Unit): Double {
    val start = System.nanoTime()
    block()
    return (System.nanoTime() - start) / 1e6
}
