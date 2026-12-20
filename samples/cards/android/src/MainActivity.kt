package dev.perigee.cards

import android.app.Application
import android.content.Intent
import android.os.Bundle
import android.os.Debug
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.Density
import androidx.lifecycle.AndroidViewModel
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ScrollProps
import dev.perigee.builtins.generated.TextProps
import dev.perigee.compose.PerigeeSurface
import dev.perigee.compose.SurfaceHost
import dev.perigee.compose.SurfaceProblem
import kotlin.math.abs
import kotlinx.coroutines.flow.first

/** Keeps the screen across rotation and brings it new data twice a second. */
class CardsModel(app: Application) : AndroidViewModel(app) {
    var feed: Feed? = null
        private set
    var session by mutableStateOf<Session?>(null)
        private set
    var hostOnly = false
        private set
    var workload = "edit"
    var timed = false
    var dark by mutableStateOf<Boolean?>(null)
    var dynamic by mutableStateOf(false)
    var fontScale by mutableStateOf(1f)
    var onTick: ((workload: String, key: String, value: Any, start: Long, host: SurfaceHost) -> Unit)? = null
    private var configured = false
    private val main = Handler(Looper.getMainLooper())

    private val ticker = object : Runnable {
        override fun run() {
            if (workload != "none") tick(workload)
            main.postDelayed(this, 500)
        }
    }

    init {
        main.postDelayed(ticker, 500)
    }

    fun configure(hostOnly: Boolean, initialWorkload: String?) {
        if (configured) return
        configured = true
        this.hostOnly = hostOnly
        initialWorkload?.let { workload = it }
        if (!hostOnly) mount()
    }

    fun mount(): Session {
        val app = getApplication<Application>()
        val existing = session
        if (existing != null) {
            val nextFeed = Feed(loadCards(app))
            feed = nextFeed
            existing.remount(nextFeed::input)
            return existing
        }
        val nextSession = Session.cards(app, onFeedReady = { loaded ->
            if (session != null) feed = loaded
        })
        session = nextSession
        return nextSession
    }

    fun unmount() {
        session?.unmount()
        feed = null
    }

    fun tick(kind: String) {
        val currentFeed = feed ?: return
        val currentSession = session ?: return
        val host = currentSession.host ?: return
        val start = System.nanoTime()
        val update = currentFeed.update(kind)
        currentSession.update(update.input)
        if (timed) onTick?.invoke(kind, update.key, update.value, start, host)
    }

    override fun onCleared() {
        main.removeCallbacks(ticker)
        session?.end()
        session = null
        feed = null
    }
}

/**
 * Commands, sent as `am start` string extra `do`:
 *   workload:edit|reorder|bulk|none   time:<workload>   palette   dynamic   font
 *   alloc:<workload>   mounts:<n>
 * Launch extras: `workload`, `host` (empty screen for in-host mounts), `press` (`x`, `y`).
 */
class MainActivity : ComponentActivity() {
    private val model: CardsModel by viewModels()
    private val main = Handler(Looper.getMainLooper())
    private lateinit var probe: Probe
    private var touchSlop = 0
    private var downX = 0f
    private var downY = 0f
    private var expectedCount = 0
    private var lastDark = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        touchSlop = ViewConfiguration.get(this).scaledTouchSlop
        probe = Probe(window.decorView)
        model.onTick = ::timeUpdate
        model.configure(intent.hasExtra("host"), intent.getStringExtra("workload"))
        if (!model.hostOnly && savedInstanceState == null) {
            probe.expect(
                "usable",
                start = SystemClock.uptimeMillis() * 1_000_000,
                beforeDraw = { model.session?.host?.shows(::isAddButton) == true },
                afterDraw = { (model.session?.host?.presented ?: 0L) > 0L },
            ) {
                val host = model.session?.host ?: return@expect
                host.confirmHealthy()
                reportFullyDrawn()
                if (intent.hasExtra("press")) press(host)
            }
        }
        showCards()
    }

    override fun onDestroy() {
        model.onTick = null
        main.removeCallbacksAndMessages(null)
        super.onDestroy()
    }

    private fun showCards() = setContent {
        val session = model.session
        val dark = model.dark ?: isSystemInDarkTheme()
        lastDark = dark
        CardsTheme(dark, model.dynamic, model.fontScale) {
            Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
                session?.host?.let { host ->
                    PerigeeSurface(host, Modifier.fillMaxSize()) { problem ->
                        LaunchedEffect(problem) { session.fail(problem) }
                    }
                    if (!model.hostOnly) {
                        LaunchedEffect(host) { confirmWhenUsable(host) }
                    }
                }
            }
        }
        session?.problem?.let { problem -> LaunchedEffect(problem) { showRecovery(problem) } }
    }

    /** The app decides what usable means. Here somebody can press Add. */
    private suspend fun confirmWhenUsable(host: SurfaceHost) {
        snapshotFlow { host.presented > 0 && host.shows(::isAddButton) }.first { it }
        host.confirmHealthy()
    }

    private fun showRecovery(problem: SurfaceProblem) {
        Log.w(TAG, "recovery ${problem.code}: ${problem.message}")
        val session = model.session ?: return
        val retry = { session.retry(); showCards() }
        setContentView(recoveryView(this, problem.code, retry.takeIf { session.canRetry }))
    }

    private fun timeUpdate(workload: String, key: String, value: Any, start: Long, host: SurfaceHost) {
        val check: () -> Boolean = when (key) {
            "first" -> {
                val title = value as String
                { firstCardTitle(host) == title }
            }
            else -> {
                val body = value as String
                { host.shows { (it as? TextProps)?.text?.plain == body } }
            }
        }
        probe.expect("update-$workload", start, beforeDraw = check)
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        probe.touched(event)
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            downX = event.x
            downY = event.y
        }
        val handled = super.dispatchTouchEvent(event)
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            val host = model.session?.host
            if (host != null && isTap(event) && hitAdd(event)) {
                val current = countOf(host)
                if (current != null) {
                    val next = if (probe.pendingName == "tap") expectedCount + 1 else current + 1
                    expectedCount = next
                    val target = "Count: $next"
                    probe.expectFromTouch("tap", beforeDraw = { host.shows { (it as? TextProps)?.text?.plain == target } })
                }
            }
        }
        return handled
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val command = intent.getStringExtra("do") ?: return
        when (val name = command.substringBefore(':')) {
            "workload" -> {
                model.workload = command.substringAfter(':')
                model.timed = false
                probe.clear()
            }
            "time" -> {
                model.workload = command.substringAfter(':')
                model.timed = model.workload != "none"
                if (!model.timed) probe.clear()
            }
            "palette" -> {
                val host = model.session?.host ?: return
                val before = host.presented
                val beforePalette = host.palettePresented
                val nextDark = !lastDark
                lastDark = nextDark
                model.dark = nextDark
                probe.expect(
                    name,
                    afterDraw = { host.palettePresented > beforePalette || host.presented > before },
                )
            }
            "dynamic" -> model.dynamic = !model.dynamic
            "font" -> {
                val host = model.session?.host ?: return
                val before = host.presented
                model.fontScale = if (model.fontScale == 1f) 1.3f else 1f
                probe.expect(name, afterDraw = { host.presented > before })
            }
            "alloc" -> allocations(command.substringAfter(':'))
            "mounts" -> mounts(command.substringAfter(':').toInt())
        }
        Log.i(TAG, "did $command")
    }

    /** Presses Add from inside the process, so no adb delay hides a late first input. */
    private fun press(host: SurfaceHost) {
        val view = window.decorView
        val x = intent.getFloatExtra("x", 0f)
        val y = intent.getFloatExtra("y", 0f)
        val now = SystemClock.uptimeMillis()
        for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
            MotionEvent.obtain(now, now, action, x, y, 0).also { view.dispatchTouchEvent(it); it.recycle() }
        }
        val deadline = SystemClock.uptimeMillis() + 2_000L
        main.post(object : Runnable {
            override fun run() {
                val count = countOf(host) ?: 0
                if (count > 0 || SystemClock.uptimeMillis() >= deadline) {
                    Log.i(TAG, "press count=$count")
                } else {
                    main.postDelayed(this, 16)
                }
            }
        })
    }

    private fun allocated() = checkNotNull(Debug.getRuntimeStat("art.gc.bytes-allocated")).toLong()

    /** Java bytes allocated per update, over 40 updates. `none` gives the cost of the measurement. */
    private fun allocations(workload: String) {
        model.workload = "none"
        model.timed = false
        probe.clear()
        val start = allocated()
        var left = 40
        main.postDelayed(object : Runnable {
            override fun run() {
                if (workload != "none") model.tick(workload)
                if (--left > 0) main.postDelayed(this, 100)
                else main.postDelayed({ Log.i(TAG, "alloc-$workload ${(allocated() - start) / 40} bytes") }, 500)
            }
        }, 100)
    }

    /** Mounts and disposes the screen inside the running host. */
    private fun mounts(count: Int) {
        if (count == 0) {
            Log.i(TAG, "mounts done")
            return
        }
        val start = System.nanoTime()
        expectedCount = 0
        val session = model.mount()
        probe.expect(
            "mount",
            start = start,
            beforeDraw = { session.host?.shows(::isAddButton) == true },
            afterDraw = { (session.host?.presented ?: 0L) > 0L },
        ) {
            main.postDelayed({
                model.unmount()
                main.postDelayed({ mounts(count - 1) }, 250)
            }, 250)
        }
    }

    private fun isTap(event: MotionEvent): Boolean =
        abs(event.x - downX) <= touchSlop && abs(event.y - downY) <= touchSlop

    private fun hitAdd(event: MotionEvent): Boolean {
        val root = (composeView(window.decorView) as? RootForTest)?.semanticsOwner?.rootSemanticsNode ?: return false
        val bounds = findAddBounds(root) ?: return false
        return bounds.contains(Offset(event.x, event.y))
    }
}

private fun isAddButton(props: Any): Boolean = props is ButtonProps && props.label == "Add"

private fun countOf(host: SurfaceHost): Int? {
    var found: Int? = null
    host.shows { props ->
        val text = (props as? TextProps)?.text?.plain ?: return@shows false
        if (text.startsWith("Count: ")) {
            found = text.removePrefix("Count: ").toIntOrNull()
            true
        } else {
            false
        }
    }
    return found
}

private fun firstCardTitle(host: SurfaceHost): String? {
    var inScroll = false
    var title: String? = null
    host.shows { props ->
        when {
            props is ScrollProps -> {
                inScroll = true
                false
            }
            inScroll && props is TextProps -> {
                title = props.text.plain
                true
            }
            else -> false
        }
    }
    return title
}

private fun composeView(view: View): View? {
    if (view is RootForTest) return view
    val group = view as? ViewGroup ?: return null
    return (0 until group.childCount).firstNotNullOfOrNull { composeView(group.getChildAt(it)) }
}

private fun findAddBounds(node: SemanticsNode): Rect? {
    if (node.config.getOrNull(SemanticsProperties.Text)?.any { it.text == "Add" } == true) {
        return node.boundsInWindow
    }
    for (child in node.children) {
        findAddBounds(child)?.let { return it }
    }
    return null
}

@Composable
fun CardsTheme(dark: Boolean, dynamic: Boolean, fontScale: Float, content: @Composable () -> Unit) {
    val base = LocalDensity.current
    val context = LocalContext.current
    val scheme = when {
        dynamic && android.os.Build.VERSION.SDK_INT >= 31 ->
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        else -> if (dark) Dark else Light
    }
    MaterialTheme(colorScheme = scheme) {
        val density = if (fontScale == 1f) base else Density(base.density, base.fontScale * fontScale)
        CompositionLocalProvider(LocalDensity provides density, content = content)
    }
}

private val Light = lightColorScheme()
private val Dark = darkColorScheme()
