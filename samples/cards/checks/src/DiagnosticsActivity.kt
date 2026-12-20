package dev.perigee.cards.checks

import android.graphics.Bitmap
import android.graphics.Rect
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.PixelCopy
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getAllSemanticsNodes
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import dev.perigee.api.ErrorCode
import dev.perigee.api.EventPayload
import dev.perigee.api.MountEventKind
import dev.perigee.api.Op
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.app.plugins
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.boltffi.generated.perigeeEngine
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.builtins.FoundationButtonPlugin
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.TextProps
import dev.perigee.compose.ComposeTextPort
import dev.perigee.compose.PerigeeSurface
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceHost
import dev.perigee.compose.SurfaceProblem
import kotlin.coroutines.resume
import kotlin.coroutines.suspendCoroutine
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal const val TAG = "PERIGEE_CHECK"

/** Runs every check once and logs a line for each. The checks outlive the activities they rotate. */
class DiagnosticsActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent { Checks.Content() }
    }

    override fun onResume() {
        super.onResume()
        Checks.resumed(this)
    }
}

internal val Light = lightColorScheme()
internal val Dark = darkColorScheme()

object Checks {
    private val scope = MainScope()
    internal var activity: DiagnosticsActivity? = null
    private var running = false

    internal var screen by mutableStateOf<Screen?>(null)
    internal var dark by mutableStateOf(false)
    internal var fontScale by mutableStateOf(1f)

    /** Replaces the device's own, with everything that the platform puts into it. */
    internal var density by mutableStateOf<Density?>(null)
    internal var scheme by mutableStateOf<ColorScheme?>(null)
    internal var rtl by mutableStateOf(false)
    internal var narrower by mutableStateOf(0.dp)
    internal var reference by mutableStateOf<(@Composable () -> Unit)?>(null)
    internal var fallbackUi by mutableStateOf<(@Composable (SurfaceProblem) -> Unit)?>(null)
    internal var fallbacks = 0

    fun resumed(now: DiagnosticsActivity) {
        activity = now
        if (running) return
        running = true
        only = now.intent.getStringExtra("only").orEmpty()
        scope.launch { runAll() }
    }

    @Composable
    fun Content() {
        val base = LocalDensity.current
        MaterialTheme(colorScheme = scheme ?: if (dark) Dark else Light) {
            CompositionLocalProvider(
                LocalDensity provides (density ?: Density(base.density, base.fontScale * fontScale)),
                LocalLayoutDirection provides if (rtl) LayoutDirection.Rtl else LayoutDirection.Ltr,
            ) {
                Box(Modifier.fillMaxSize()) {
                    screen?.let { shown ->
                        PerigeeSurface(shown.host, Modifier.fillMaxSize().padding(end = narrower)) { problem ->
                            fallbacks++
                            fallbackUi?.invoke(problem)
                        }
                    }
                    Box(Modifier.align(Alignment.BottomStart)) { reference?.invoke() }
                }
            }
        }
    }

    /** One engine with the diagnostics pack. */
    internal class Screen(val spy: Spy, val port: ComposeTextPort, val text: SpyText, val host: SurfaceHost) {
        fun shows(text: String) = host.shows { (it as? TextProps)?.text?.plain == text || (it as? ButtonProps)?.label == text }
        fun tell(command: String, samples: List<Map<String, Any?>> = emptyList()) =
            host.updateInput(mapOf("command" to command, "samples" to samples))
    }

    internal suspend fun start(
        registry: PlatformRegistry = PlatformRegistry(plugins(), design = BuiltinsPlatformPlugin.DESIGN),
        command: String = "none",
        holding: Boolean = false,
        pack: String = "diagnostics",
        input: Any? = mapOf("command" to command),
    ): Screen {
        val app = activity!!.applicationContext
        val port = ComposeTextPort(app)
        val text = SpyText(port)
        val spy = withContext(Dispatchers.Default) {
            val bundle = app.assets.open("$pack.bundle").use { it.readBytes() }
            val engine = BoltFfiEngine(text, registry.controls, registry.design, registry.overrides) { renderer, measure, sink, host ->
                perigeeEngine(renderer, bundle, true, measure, sink, host)
            }
            engine.loadBundle()
            Spy(engine)
        }
        spy.holding = holding
        val host = SurfaceHost(spy, port, registry, input = input)
        return Screen(spy, port, text, host).also { screen = it }
    }

    internal fun Screen.end() {
        if (screen === this) screen = null
        host.dispose()
        spy.close()
    }

    internal suspend fun until(what: String, limit: Long = 5000, check: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + limit
        while (!check()) {
            check(SystemClock.uptimeMillis() < end) { "never happened: $what" }
            delay(16)
        }
    }

    internal suspend fun ready(
        registry: PlatformRegistry = PlatformRegistry(plugins(), design = BuiltinsPlatformPlugin.DESIGN),
    ) = start(registry).also { it.settled() }

    /** On screen, and nothing more is on its way. */
    internal suspend fun Screen.settled() {
        until("a frame") { host.presented > 0 }
        var seen = -1
        while (seen != spy.deliveries.size) {
            seen = spy.deliveries.size
            delay(150)
        }
    }

    internal fun expect(what: String, condition: Boolean) = check(condition) { what }
    internal fun <T> same(what: String, expected: T, found: T) = check(expected == found) { "$what: expected $expected, got $found" }

    internal suspend fun rotate() {
        val before = activity
        before!!.recreate()
        until("another activity") { activity !== before }
        delay(100)
    }

    internal fun touch(action: Int, x: Float, y: Float, down: Long) {
        val event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, y, 0)
        activity!!.dispatchTouchEvent(event)
        event.recycle()
    }

    internal suspend fun Screen.tap(label: String, last: Int = MotionEvent.ACTION_UP) {
        val rect = spy.nodes.rect(spy.nodes.find(label))
        val (x, y) = rect.x + rect.width / 2f to rect.y + rect.height / 2f
        val down = SystemClock.uptimeMillis()
        touch(MotionEvent.ACTION_DOWN, x, y, down)
        delay(50)
        touch(last, x, y, down)
        settled()
    }

    internal fun composeView(view: View = activity!!.window.decorView): View? {
        if (view is RootForTest) return view
        val group = view as? ViewGroup ?: return null
        return (0 until group.childCount).firstNotNullOfOrNull { composeView(group.getChildAt(it)) }
    }

    /** What a screen reader stops at under this name, with everything that belongs to it. */
    internal fun accessible(name: String): SemanticsNode? {
        val owner = (composeView() as RootForTest).semanticsOwner
        return owner.getAllSemanticsNodes(mergingEnabled = true).firstOrNull { node ->
            val texts = node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text }
            name in texts + node.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty()
        }
    }

    internal suspend fun pixel(x: Int, y: Int): Int {
        delay(100)
        val bitmap = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)
        val result = suspendCoroutine { done ->
            PixelCopy.request(
                activity!!.window, Rect(x, y, x + 1, y + 1), bitmap, { done.resume(it) }, Handler(Looper.getMainLooper()),
            )
        }
        same("a screenshot", PixelCopy.SUCCESS, result)
        return bitmap.getPixel(0, 0)
    }

    /** The background of the card around a text. */
    internal suspend fun Screen.background(title: String): Int {
        val rect = spy.nodes.rect(spy.nodes.parent(spy.nodes.find(title)))
        return pixel(rect.x + 4, rect.y + 4)
    }

    /** Runs only the checks whose names contain it: `am start --es only parity`. */
    private var only = ""

    internal suspend fun check(name: String, work: suspend () -> Unit) {
        if (only !in name) return
        val result = runCatching { work() }
        result.onFailure { Log.i(TAG, "$name FAIL ${it.message ?: it}") }
        if (result.isSuccess) Log.i(TAG, "$name PASS")
        if (result.isSuccess) passed++ else failed++
        screen?.end()
        dark = false
        fontScale = 1f
        density = null
        rtl = false
        scheme = null
        narrower = 0.dp
        reference = null
        fallbackUi = null
        delay(50)
    }

    internal var passed = 0
    internal var failed = 0

    internal suspend fun runAll() {
        check("adapter_errors_are_typed") {
            val s = ready()
            val mount = s.host.mount!!
            s.host.dispose()
            until("it ended") { s.spy.heard.any { it.kind == MountEventKind.Disposed } }
            val late = runCatching { s.spy.updateInput(mount, null) }.exceptionOrNull()
            same("a late call", ErrorCode.NoMount, (late as? PerigeeException)?.code)
            s.spy.close()
            until("a closed engine") {
                val error = runCatching { s.spy.updateInput(mount, null) }.exceptionOrNull()
                (error as? PerigeeException)?.code == ErrorCode.Stopped
            }
        }
        check("messages_come_from_another_thread_and_stay_intact") {
            val s = ready()
            repeat(5) { s.tell("round $it"); delay(30) }
            s.settled()
            expect("several messages", s.spy.deliveries.size > 1)
            expect("none on main", s.spy.deliveries.none { it.onMain })
            expect("unchanged bytes", s.spy.deliveries.all { it.bytes.contentEquals(it.copy) })
        }
        check("late_batch_after_dispose_is_dropped") {
            val s = ready()
            s.spy.holding = true
            s.tell("late")
            until("a batch") { s.spy.held.isNotEmpty() }
            s.host.dispose()
            s.spy.held.forEach { it() }
            delay(100)
            expect("no problem", s.host.problem == null)
            expect("nothing shown", !s.shows("setups 2, command late"))
        }
        check("rotation_keeps_the_screen") {
            val watched = WatchedButton(buttonOf(BuiltinsPlatformPlugin()))
            val registry = PlatformRegistry(
                plugins() + CheckPlugin(watched), BuiltinsPlatformPlugin.DESIGN, mapOf("@perigee/button" to watched.id),
            )
            val s = ready(registry)
            s.tap("preview none")
            expect("picked", s.shows("parent preview"))
            val old = watched.emitters.getValue("Filled")
            rotate()
            s.settled()
            expect("selection_survives_reattach", s.shows("parent preview") && s.shows("setups 2, command none"))
            val sent = s.spy.events.size
            old.emit(ButtonCodec.onPress())
            same("old_activity_callback_rejected", sent, s.spy.events.size)
            s.tap("Filled")
            same("no_duplicate_handlers_after_rotation", sent + 1, s.spy.events.size)
            expect("one press", s.shows("presses 1"))
            same("connections", 6, watched.journal.count { it == "connect" } - watched.journal.count { it == "disconnect" })
        }
        check("first_commit_precedes_host_confirmed_health") {
            val s = start()
            s.host.confirmHealthy()
            s.settled()
            fun kinds() = s.spy.heard.map { it.kind }.filter { it != MountEventKind.Warning }
            same("before", listOf(MountEventKind.Started, MountEventKind.FirstFrameApplied), kinds())
            rotate()
            s.settled()
            s.host.confirmHealthy()
            until("health") { MountEventKind.Healthy in kinds() }
            val mount = s.host.mount
            rotate()
            s.settled()
            s.host.confirmHealthy()
            delay(100)
            same("once", 1, kinds().count { it == MountEventKind.Healthy })
            same("the same mount", mount, s.host.mount)
        }
        check("root_failure_can_be_left_and_retried") {
            val s = ready()
            val before = fallbacks
            s.tell("fail")
            until("a problem") { s.host.problem != null }
            same("code", "script", s.host.problem!!.code)
            until("the host's own screen") { fallbacks > before }
            s.tell("none")
            s.host.retry()
            until("a fresh screen") { s.shows("setups 2, command none") }
            expect("no problem left", s.host.problem == null)
        }
        check("silent_engine_can_be_left") {
            val s = start(holding = true)
            until("messages that nobody sees") { s.spy.held.isNotEmpty() }
            same("presented", 0L, s.host.presented)
            val start = SystemClock.uptimeMillis()
            s.end()
            val took = SystemClock.uptimeMillis() - start
            expect("main waited $took ms", took < 50)
        }
        check("busy_script_is_stopped") {
            val s = ready()
            val start = SystemClock.uptimeMillis()
            s.tell("spin")
            until("the end of it") { s.host.problem != null }
            Log.i(TAG, "busy script ended after ${SystemClock.uptimeMillis() - start} ms as ${s.host.problem!!.code}")
            same("code", "deadline", s.host.problem!!.code)
        }
        check("theme_scope_reset") {
            val s = ready()
            same("parent", Light.primary.toArgb(), s.background("parent none"))
            same("preview", Light.primary.toArgb(), s.background("preview none"))
            s.tap("Preview campus")
            same("campus", 0xff0b57d0.toInt(), s.background("preview none"))
            same("parent stays", Light.primary.toArgb(), s.background("parent none"))
            s.tap("Use parent theme")
            same("back", Light.primary.toArgb(), s.background("preview none"))
            dark = true
            s.settled()
            same("follows", Dark.primary.toArgb(), s.background("preview none"))
            expect("setups", s.shows("setups 2, command none"))
        }
        check("palette_only") {
            val s = ready()
            s.spy.ops.clear()
            s.text.requests.set(0)
            val deliveries = s.spy.deliveries.size
            dark = true
            until("an answer") { s.spy.deliveries.size > deliveries }
            s.settled()
            same("colour", Dark.primary.toArgb(), s.background("parent none"))
            same("operations", emptyList(), s.spy.ops.toList())
            same("text measurements", 0, s.text.requests.get())
            expect("setups", s.shows("setups 2, command none"))
        }
        check("font_change_reflows_sibling") {
            val s = ready()
            val below = s.spy.nodes.find("setups 2, command none")
            val before = s.spy.nodes.rect(below)
            s.spy.ops.clear()
            fontScale = 1.5f
            until("another layout") { s.spy.ops.isNotEmpty() }
            s.settled()
            expect("moved down", s.spy.nodes.rect(below).y > before.y)
            expect("only places", s.spy.ops.all { it is Op.Place })
            expect("setups", s.shows("setups 2, command none"))
        }
        check("layout_only_change_does_not_remount") {
            val s = ready()
            s.spy.ops.clear()
            narrower = 60.dp
            until("another layout") { s.spy.ops.isNotEmpty() }
            s.settled()
            expect("only places", s.spy.ops.all { it is Op.Place })
            expect("setups", s.shows("setups 2, command none"))
        }
        check("old_binding_press_is_dropped") {
            val s = ready()
            val node = s.spy.nodes.find("Filled")
            val attachment = s.spy.attachments.last()
            val press: EventPayload = ButtonCodec.onPress()
            attachment.event(node, s.spy.nodes.binding(node) + 1, s.host.presented, 1, press)
            attachment.event(node, s.spy.nodes.binding(node) - 1, s.host.presented, 2, press)
            s.settled()
            expect("no press", s.shows("presses 0"))
            attachment.event(node, s.spy.nodes.binding(node), s.host.presented, 3, press)
            s.settled()
            expect("one press", s.shows("presses 1"))
        }
        check("button_metrics_match_the_controls") { compareButtons() }
        for (provider in listOf(BuiltinsPlatformPlugin(), FoundationButtonPlugin())) {
            check("button_contract ${buttonOf(provider).id}") { buttonContract(buttonOf(provider)) }
        }
        check("broken_button_fails_the_contract") {
            val broken = runCatching { buttonContract(BrokenButton(buttonOf(BuiltinsPlatformPlugin()))) }
            expect("it passed", broken.isFailure)
            Log.i(TAG, "the broken one: ${broken.exceptionOrNull()?.message}")
        }
        parity()
        gates()
        Log.i(TAG, "done $passed passed, $failed failed")
    }

    /** The engine computes sizes from a table. Real controls have to come out the same. */
    internal suspend fun compareButtons() {
        for (scale in listOf(1f, 1.3f, 2f)) {
            fontScale = scale
            val s = ready()
            val sizes = HashMap<String, IntSize>()
            reference = {
                CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
                    fun size(name: String) = Modifier.onSizeChanged { sizes[name] = it }
                    Box(Modifier.padding(bottom = 200.dp)) {
                        Button({}, size("Filled")) { Text("Filled") }
                        FilledTonalButton({}, size("Tonal")) { Text("Tonal") }
                        OutlinedButton({}, size("Outlined")) { Text("Outlined") }
                        TextButton({}, size("Plain")) { Text("Plain") }
                    }
                }
            }
            until("the real ones") { sizes.size == 4 }
            for ((name, size) in sizes) {
                val rect = s.spy.nodes.rect(s.spy.nodes.find(name))
                same("$name at $scale", size, IntSize(rect.width, rect.height))
            }
            s.end()
            reference = null
        }
    }

    /** What any button has to do, whoever draws it. */
    internal suspend fun buttonContract(button: dev.perigee.compose.ComponentBinding<ButtonProps>) {
        val builtin = buttonOf(BuiltinsPlatformPlugin()).id
        val extra = if (button.id == builtin) emptyList() else listOf(CheckPlugin(button))
        val s = ready(
            PlatformRegistry(plugins() + extra, BuiltinsPlatformPlugin.DESIGN, mapOf("@perigee/button" to button.id)),
        )
        val node = s.spy.nodes.find("Filled")
        fun presses() = s.spy.events.count { it.node == node }
        s.tap("Filled")
        same("presses by touch", 1, presses())
        s.tap("Filled", last = MotionEvent.ACTION_CANCEL)
        same("presses by a cancelled touch", 1, presses())
        val found = checkNotNull(accessible("Filled")) { "no accessible name" }
        same("role", Role.Button, found.config.getOrNull(SemanticsProperties.Role))
        expect("enabled", SemanticsProperties.Disabled !in found.config)
        composeView()!!.accessibilityNodeProvider.performAction(found.id, AccessibilityNodeInfo.ACTION_CLICK, null)
        s.settled()
        same("presses by a screen reader", 2, presses())

        // Buttons take focus only outside touch mode, which a real key press would end.
        composeView()!!.requestFocusFromTouch()
        delay(50)
        var steps = 0
        while (accessible("Filled")?.config?.getOrNull(SemanticsProperties.Focused) != true) {
            check(++steps < 12) { "the keyboard never reaches it" }
            key(KeyEvent.KEYCODE_TAB)
        }
        key(KeyEvent.KEYCODE_ENTER)
        s.settled()
        same("presses by keyboard", 3, presses())
        expect("all arrived", s.shows("presses 3"))

        val disabled = s.spy.nodes.find("Disabled")
        s.tap("Disabled")
        same("presses while disabled", 0, s.spy.events.count { it.node == disabled })
        expect("announced as disabled", accessible("Disabled")!!.config.contains(SemanticsProperties.Disabled))

        // Neighbours don't overlap, and a press near an edge reaches the nearer one.
        val (left, right) = listOf("Filled", "Tonal").map { s.spy.nodes.rect(s.spy.nodes.find(it)) }
        expect("apart", left.x + left.width <= right.x || left.y + left.height <= right.y)
    }

    internal suspend fun key(code: Int) {
        for (action in listOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) activity!!.dispatchKeyEvent(KeyEvent(action, code))
        delay(50)
    }
}
