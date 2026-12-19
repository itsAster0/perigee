package dev.perigee.spike.counter

import android.app.Activity
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.ElevatedButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalFontFamilyResolver
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import kotlin.concurrent.thread
import kotlin.math.max

private val main = Handler(Looper.getMainLooper())

/** What the engine would compute: label size plus padding, then a minimum. All in dp. */
private class Recipe(val start: Dp, val end: Dp, val vertical: Dp, val minW: Dp, val minH: Dp, val extra: Dp = 0.dp)

private val LABELS = listOf("Add", "OK", "Save changes", "వార్తలు చూడండి", "إضافة عنصر", "Delete everything permanently")

@Composable
private fun Control(name: String, label: String, modifier: Modifier) = when (name) {
    "filled" -> Button({}, modifier) { Text(label) }
    "tonal" -> FilledTonalButton({}, modifier) { Text(label) }
    "elevated" -> ElevatedButton({}, modifier) { Text(label) }
    "outlined" -> OutlinedButton({}, modifier) { Text(label) }
    "text" -> TextButton({}, modifier) { Text(label) }
    "chip" -> AssistChip({}, { Text(label) }, modifier)
    else -> FilterChip(true, {}, { Text(label) }, modifier, leadingIcon = { Canvas(Modifier.size(18.dp)) { drawCircle(androidx.compose.ui.graphics.Color.Black) } })
}

private val RECIPES = mapOf(
    "filled" to Recipe(24.dp, 24.dp, 8.dp, 58.dp, 40.dp),
    "tonal" to Recipe(24.dp, 24.dp, 8.dp, 58.dp, 40.dp),
    "elevated" to Recipe(24.dp, 24.dp, 8.dp, 58.dp, 40.dp),
    "outlined" to Recipe(24.dp, 24.dp, 8.dp, 58.dp, 40.dp),
    "text" to Recipe(12.dp, 12.dp, 8.dp, 58.dp, 40.dp),
    "chip" to Recipe(16.dp, 16.dp, 0.dp, 0.dp, 32.dp),
    "icon chip" to Recipe(8.dp, 16.dp, 0.dp, 0.dp, 32.dp, 26.dp),
)

@Composable
fun Metrics(activity: Activity) {
    val base = LocalDensity.current
    val fonts = LocalFontFamilyResolver.current
    val styles = styles()
    val real = remember { HashMap<String, IntSize>() }
    val touch = remember { HashMap<String, IntSize>() }
    var phase by mutableStateOfRemember(0)
    Box(Modifier.safeDrawingPadding()) {
        if (phase == 0) for (scale in listOf(1f, 1.3f, 2f)) CompositionLocalProvider(LocalDensity provides Density(base.density, scale)) {
            for (name in RECIPES.keys) for (label in LABELS) {
                val key = "$name|$label|$scale"
                CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
                    Unbounded { Control(name, label, Modifier.onSizeChanged { real[key] = it }) }
                }
                Unbounded { Box(Modifier.onSizeChanged { touch[key] = it }) { Control(name, label, Modifier) } }
            }
        } else Hits(activity)
    }
    LaunchedEffect(Unit) {
        kotlinx.coroutines.delay(1500)
        for (scale in listOf(1f, 1.3f, 2f)) {
            val density = Density(base.density, scale)
            val measurer = TextMeasurer(fonts, density, LayoutDirection.Ltr, 0)
            for ((name, r) in RECIPES) {
                var worstW = 0; var worstH = 0; var minTouch = Int.MAX_VALUE
                for (label in LABELS) {
                    val key = "$name|$label|$scale"
                    val t = measurer.measure(label, styles.label, constraints = Constraints()).size
                    val w: Int; val h: Int
                    with(density) {
                        w = max(t.width + r.start.roundToPx() + r.end.roundToPx() + r.extra.roundToPx(), r.minW.roundToPx())
                        h = max(t.height + 2 * r.vertical.roundToPx(), r.minH.roundToPx())
                    }
                    val got = real[key]!!
                    if (kotlin.math.abs(got.width - w) > kotlin.math.abs(worstW)) worstW = got.width - w
                    if (kotlin.math.abs(got.height - h) > kotlin.math.abs(worstH)) worstH = got.height - h
                    minTouch = minOf(minTouch, touch[key]!!.height, touch[key]!!.width)
                }
                check("recipe $name at $scale", kotlin.math.abs(worstW) <= 1 && kotlin.math.abs(worstH) <= 1,
                    "worst difference $worstW x $worstH px; smallest side with touch padding ${minTouch / base.density} dp")
            }
        }
        phase = 1
    }
}

@Composable
private fun mutableStateOfRemember(v: Int) = remember { mutableStateOf(v) }

@Composable
private fun Unbounded(content: @Composable () -> Unit) = Layout(content) { ms, _ ->
    val p = ms.map { it.measure(Constraints()) }
    layout(0, 0) { p.forEach { it.place(0, 0) } }
}

/** Compose widens hit areas for touch only, and a plain `MotionEvent.obtain` has no tool type. */
fun finger(t: Long, action: Int, x: Float, y: Float): MotionEvent = MotionEvent.obtain(
    t, t, action, 1, arrayOf(MotionEvent.PointerProperties().apply { id = 0; toolType = MotionEvent.TOOL_TYPE_FINGER }),
    arrayOf(MotionEvent.PointerCoords().apply { this.x = x; this.y = y; pressure = 1f; size = 1f }),
    0, 0, 1f, 1f, 0, 0, android.view.InputDevice.SOURCE_TOUCHSCREEN, 0)

/** Two 40 dp buttons placed at engine rectangles, with different gaps between them. */
@Composable
private fun Hits(activity: Activity) {
    val density = LocalDensity.current
    val modes = LocalInputModeManager.current
    val bounds = remember { HashMap<String, Rect>() }
    val focused = remember { HashMap<String, Rect>() }
    val hits = remember { ArrayList<String>() }
    var native by remember { mutableStateOf(true) }
    val focus = remember { FocusRequester() }
    val gaps = listOf(0, 4, 8, 16)
    Box(Modifier.fillMaxSize()) {
        for ((i, gap) in gaps.withIndex()) for (n in 0..1) {
            val key = "$gap/$n"
            At(with(density) { (20 + i * 90).dp.roundToPx() }, with(density) { (100 + n * (40 + gap)).dp.roundToPx() },
                with(density) { 70.dp.roundToPx() }, with(density) { 40.dp.roundToPx() }) {
                val minimum = if (native) LocalMinimumInteractiveComponentSize.current else Dp.Unspecified
                CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides minimum) {
                    var inside by remember { mutableStateOf(Rect.Zero) }
                    Button({ hits += key }, (if (key == "0/0") Modifier.focusRequester(focus) else Modifier)
                        .onGloballyPositioned { inside = it.boundsInWindow(); bounds[key] = inside }
                        .onFocusChanged { if (it.isFocused) focused[key] = inside }, contentPadding = PaddingValues()) { Text("B") }
                }
            }
        }
    }
    LaunchedEffect(Unit) {
        val dp = density.density
        fun tap(x: Float, y: Float): String {
            hits.clear()
            val t = SystemClock.uptimeMillis()
            for (a in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP))
                finger(t, a, x, y).also { activity.window.decorView.dispatchTouchEvent(it); it.recycle() }
            return hits.joinToString().substringAfter('/').ifEmpty { "-" }
        }
        for (mode in listOf(true, false)) {
            native = mode
            kotlinx.coroutines.delay(500)
            val name = if (mode) "compose minimum size on" else "compose minimum size off"
            val first = bounds["0/0"]!!
            check("$name: button fills its 70 x 40 dp rectangle", first.height == Math.round(40 * dp).toFloat() && first.width == Math.round(70 * dp).toFloat(), "${first.width / dp} x ${first.height / dp} dp")
            // Engine rectangles, whatever Compose reports.
            val top = first.center.y - 20 * dp
            for (gap in gaps) {
                val x = bounds["$gap/0"]!!.center.x
                val map = (-8 until 80 + gap + 8).joinToString("") { d -> tap(x, top + (d + 0.5f) * dp) }
                val a = map.substring(8, 48); val between = map.substring(48, 48 + gap); val b = map.substring(48 + gap, 88 + gap)
                check("$name: gap $gap dp, each button gets its own presses", a.all { it == '0' } && b.all { it == '1' },
                    "first owns ${a.count { it == '0' }} of its 40 dp, second ${b.count { it == '1' }}; gap '$between'; outside '${map.take(8)}' and '${map.takeLast(8)}'")
            }
        }
        val keyboard = modes.requestInputMode(InputMode.Keyboard)
        kotlinx.coroutines.delay(200)
        focus.requestFocus()
        kotlinx.coroutines.delay(300)
        check("focus bounds equal the engine rectangle", focused["0/0"]?.height == 40 * dp, "keyboard mode $keyboard, ${focused["0/0"]}")
        info("END metrics")
    }
}

@Composable
private fun At(x: Int, y: Int, w: Int, h: Int, content: @Composable () -> Unit) = Layout(content) { ms, _ ->
    val p = ms.map { it.measure(Constraints.fixed(w, h)) }
    layout(0, 0) { p.forEach { it.place(x, y) } }
}

/**
 * A native text field that grows as lines are added, above a label. First the engine places both,
 * one round trip after the field reports its size. Then both sit in one native column.
 */
@Composable
fun Expanding(activity: Activity) {
    var shared by remember { mutableStateOf(false) }
    var text by remember { mutableStateOf("one") }
    var enginePlace by remember { mutableStateOf(0) }
    var field by remember { mutableStateOf(Rect.Zero) }
    var sibling by remember { mutableStateOf(Rect.Zero) }
    val focus = remember { FocusRequester() }
    val styles = styles()
    val editor: @Composable (Modifier) -> Unit = { m ->
        BasicTextField(text, { text = it }, m.focusRequester(focus)
            .onGloballyPositioned { field = it.boundsInWindow() }, textStyle = styles.body)
    }
    val label: @Composable (Modifier) -> Unit = { m ->
        Text("sibling", m.onGloballyPositioned { sibling = it.boundsInWindow() }, style = styles.body)
    }
    Box(Modifier.safeDrawingPadding()) {
        if (shared) Column { editor(Modifier); label(Modifier) }
        else Layout({
            editor(Modifier.onSizeChanged { s ->
                // Stand-in for size event, engine turn and batch: 12 ms, then the next main turn.
                main.postDelayed({ enginePlace = s.height }, 12)
            })
            label(Modifier)
        }) { ms, c ->
            val a = ms[0].measure(Constraints(maxWidth = c.maxWidth)); val b = ms[1].measure(Constraints(maxWidth = c.maxWidth))
            layout(c.maxWidth, c.maxHeight) { a.place(0, 0); b.place(0, enginePlace) }
        }
    }
    LaunchedEffect(Unit) {
        val frames = ArrayList<Float>()
        val listener = android.view.ViewTreeObserver.OnDrawListener { frames += field.bottom - sibling.top }
        activity.window.decorView.viewTreeObserver.addOnDrawListener(listener)
        for (mode in listOf(false, true)) {
            shared = mode; text = "one"
            kotlinx.coroutines.delay(700)
            focus.requestFocus()
            kotlinx.coroutines.delay(700)
            frames.clear()
            repeat(10) { text += "\nline"; kotlinx.coroutines.delay(300) }
            val grown = frames.filter { it > 0.5f }.size
            repeat(10) { text = text.substringBeforeLast('\n'); kotlinx.coroutines.delay(300) }
            val gaps = frames.filter { it < -0.5f }.size
            // Focus and cursor survived only if typing still lands in the field.
            for (a in listOf(android.view.KeyEvent.ACTION_DOWN, android.view.KeyEvent.ACTION_UP))
                activity.window.decorView.dispatchKeyEvent(android.view.KeyEvent(a, android.view.KeyEvent.KEYCODE_X))
            kotlinx.coroutines.delay(200)
            check("${if (mode) "shared container" else "engine placed"}: no overlap or gap while the field changes", grown == 0 && gaps == 0,
                "20 changes, $grown overlapping frames, $gaps frames with a gap, worst ${frames.maxOf { kotlin.math.abs(it) }} px, typing afterwards gives '$text'")
        }
        info("END expand")
    }
}
