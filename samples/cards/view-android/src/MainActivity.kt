package dev.perigee.cards.view

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.os.Build
import android.os.Bundle
import android.os.Debug
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.graphics.Rect
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import dev.perigee.api.HostConfig
import dev.perigee.api.PerigeeEngine
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ScrollProps
import dev.perigee.builtins.generated.TextProps
import dev.perigee.view.Material3ViewPlugin
import dev.perigee.view.PerigeeAccessibilityDelegate
import dev.perigee.view.PerigeeCanvasGroup
import dev.perigee.view.PerigeeTextView
import dev.perigee.view.PerigeeViewHost
import dev.perigee.view.PerigeeViewSurface
import dev.perigee.view.RetroViewPlugin
import dev.perigee.view.ViewBuiltinsPlugin
import dev.perigee.view.ViewPalette
import dev.perigee.view.ViewPlatformRegistry
import dev.perigee.view.ViewSurfaceProblem
import dev.perigee.view.ViewTextPort
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread
import kotlin.math.abs

private const val TAG = "VIEW_BENCH"
private const val BUNDLE_ASSET = "cards.bundle"

/** A loaded engine with its retained text port and control registry, reused across in-host mounts. */
private class WarmViewEngine(
    val engine: PerigeeEngine,
    val textPort: ViewTextPort,
    val registry: ViewPlatformRegistry,
) : AutoCloseable {
    fun createHost(input: Map<String, Any>): PerigeeViewHost =
        PerigeeViewHost(
            engine = engine,
            textPort = textPort,
            registry = registry,
            surface = 1,
            input = input,
        )

    override fun close() {
        engine.close()
        textPort.close()
    }
}

/** Retained warm engine + View host state that can outlive Activity recreation. */
private class CardsViewState {
    var warm: WarmViewEngine? = null
    var host: PerigeeViewHost? = null
    var feed: Feed? = null
    var hostOnly: Boolean = false
    var configured: Boolean = false
    var dark: Boolean = false
    var dynamic: Boolean = false
    var fontScale: Float = 1f
    var workload: String = "edit"
    var timed: Boolean = false
    var starting: Boolean = false
    var disposed: Boolean = false
        private set

    fun unmount() {
        host?.dispose()
        host = null
        feed = null
    }

    fun disposeAll() {
        if (disposed) return
        disposed = true
        host?.dispose()
        host = null
        feed = null
        warm?.close()
        warm = null
    }
}

private object CardsViewRuntime {
    var state: CardsViewState? = null
}

/**
 * Pure Android `Activity` hosting the 200-card Perigee benchmark screen on the retained
 * [PerigeeViewSurface] renderer (zero Compose, zero Material, zero `androidx.*`).
 *
 * Supports both the standard `bench.py` (`PERIGEE_BENCH`) protocol and View-specific commands:
 * - `workload:edit|reorder|bulk|none`, `time:<workload>`, `palette`, `dynamic`, `font`, `alloc:<workload>`, `mounts:<n>`
 * - `design:default` / `design:material3` / `design:retro`, `a11y_audit`
 * Launch extras: `workload`, `host` (empty screen for in-host mounts), `press` (`x`, `y`).
 */
class MainActivity : Activity() {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var surface: PerigeeViewSurface
    private lateinit var probe: Probe
    private lateinit var state: CardsViewState
    private var pendingCommand: String? = null
    private var startupCancelled = false
    private var touchSlop = 0
    private var downX = 0f
    private var downY = 0f
    private var expectedCount = 0

    private val ticker = object : Runnable {
        override fun run() {
            if (!state.disposed && state.workload != "none") {
                tick(state.workload)
            }
            main.postDelayed(this, 500L)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        touchSlop = ViewConfiguration.get(this).scaledTouchSlop
        val initialPalette = ViewPalette.fromContext(this)
        window.decorView.setBackgroundColor(initialPalette.surface)

        surface = PerigeeViewSurface(this)
        setContentView(surface)
        probe = Probe(window.decorView)

        val current = CardsViewRuntime.state?.takeIf { !it.disposed } ?: CardsViewState().also {
            it.dark = initialPalette.dark
            CardsViewRuntime.state = it
        }
        state = current

        pendingCommand = intent.getStringExtra("do")
        if (!current.configured) {
            current.configured = true
            current.hostOnly = intent.hasExtra("host")
            intent.getStringExtra("workload")?.let { current.workload = it }
            if (!current.hostOnly) {
                if (savedInstanceState == null) {
                    probe.expect(
                        "usable",
                        start = SystemClock.uptimeMillis() * 1_000_000,
                        beforeDraw = { state.host?.shows(::isAddButton) == true },
                        afterDraw = { (state.host?.presented ?: 0L) > 0L },
                    ) {
                        val host = state.host ?: return@expect
                        host.confirmHealthy()
                        reportFullyDrawn()
                        Log.i(TAG, "VIEW_BENCH: usable cards=${state.feed?.size ?: 0} rev=${host.presented}")
                        if (intent.hasExtra("press")) press(host)
                    }
                }
                mountAsync()
            }
        } else {
            intent.getStringExtra("workload")?.let { current.workload = it }
            current.host?.let { bindHost(it) }
        }
        main.postDelayed(ticker, 500L)
    }

    override fun onDestroy() {
        startupCancelled = true
        main.removeCallbacksAndMessages(null)
        probe.clear()
        surface.unbind()
        if (isFinishing) {
            state.disposeAll()
            if (CardsViewRuntime.state === state) {
                CardsViewRuntime.state = null
            }
        }
        super.onDestroy()
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        probe.touched(event)
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            downX = event.x
            downY = event.y
        }
        val handled = super.dispatchTouchEvent(event)
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            val host = state.host
            if (host != null && isTap(event) && hitAdd(event)) {
                val current = countOf(host)
                if (current != null) {
                    val next = if (probe.pendingName == "tap") expectedCount + 1 else current + 1
                    expectedCount = next
                    val target = "Count: $next"
                    probe.expectFromTouch(
                        "tap",
                        beforeDraw = { host.shows { (it as? TextProps)?.text?.plain == target } },
                    )
                }
            }
        }
        return handled
    }

    @Suppress("DEPRECATION")
    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        if (surface.handleBackPressed()) return
        super.onBackPressed()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val command = intent.getStringExtra("do") ?: return
        handleCommand(command)
    }

    private fun mountAsync(onReady: (() -> Unit)? = null) {
        val warm = state.warm
        if (warm != null) {
            val nextFeed = Feed(loadCards(applicationContext))
            val nextHost = warm.createHost(nextFeed.input())
            state.host?.dispose()
            state.feed = nextFeed
            state.host = nextHost
            bindHost(nextHost)
            onReady?.invoke()
            return
        }
        if (state.starting) return
        state.starting = true
        val appContext = applicationContext
        val isDebuggable = (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
        val feedRef = AtomicReference<Result<Pair<Feed, Map<String, Any>>>?>()
        val feedThread = thread(name = "cards-view-feed") {
            feedRef.set(
                runCatching {
                    val loaded = Feed(loadCards(appContext))
                    loaded to loaded.input()
                },
            )
        }
        thread(name = "cards-view-start") {
            val result = runCatching {
                val registry = createCardsViewRegistry(ViewBuiltinsPlugin.DESIGN)
                val textPort = ViewTextPort(appContext)
                val bundle = appContext.assets.open(BUNDLE_ASSET).use { it.readBytes() }
                val engine = BoltFfiEngine(
                    textPort,
                    registry.controls,
                    registry.design,
                    registry.overrides, bundle = bundle, debug = isDebuggable,
                    hostConfig = HostConfig(cacheDir = appContext.cacheDir.absolutePath))
                runCatching { engine.loadBundle() }.onFailure { engine.close() }.getOrThrow()
                feedThread.join()
                val (feed, initialInput) = runCatching { checkNotNull(feedRef.get()).getOrThrow() }
                    .onFailure { engine.close() }
                    .getOrThrow()
                val createdWarm = WarmViewEngine(engine, textPort, registry)
                Triple(createdWarm, feed, initialInput)
            }
            main.post {
                state.starting = false
                val (createdWarm, feed, initialInput) = result.getOrElse { error ->
                    Log.e(TAG, "startup failed: $error", error)
                    if (!isDestroyed && !isFinishing) {
                        setContentView(recoveryView(this, ViewSurfaceProblem("start", "$error")))
                    }
                    return@post
                }
                if (startupCancelled || state.disposed || isDestroyed || isFinishing) {
                    createdWarm.close()
                    return@post
                }
                state.warm = createdWarm
                val host = createdWarm.createHost(initialInput)
                state.feed = feed
                state.host = host
                bindHost(host)
                onReady?.invoke()
            }
        }
    }

    private fun bindHost(host: PerigeeViewHost) {
        surface.bind(host) { problem ->
            recoveryView(this, problem)
        }
        val queued = pendingCommand
        if (queued != null) {
            pendingCommand = null
            surface.post {
                if (!state.disposed) handleCommand(queued)
            }
        }
    }

    private fun tick(kind: String) {
        val currentFeed = state.feed ?: return
        val host = state.host ?: return
        val start = System.nanoTime()
        val update = currentFeed.update(kind)
        host.updateInput(update.input)
        if (state.timed) timeUpdate(kind, update.key, update.value, start, host)
    }

    private fun timeUpdate(workload: String, key: String, value: Any, start: Long, host: PerigeeViewHost) {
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

    private fun handleCommand(command: String) {
        val name = command.substringBefore(':')
        val arg = if (':' in command) command.substringAfter(':') else ""
        when (name) {
            "workload" -> {
                state.workload = arg.ifBlank { "none" }
                state.timed = false
                probe.clear()
                Log.i(TAG, "VIEW_BENCH: workload=${state.workload}")
            }

            "time" -> {
                state.workload = arg.ifBlank { "none" }
                state.timed = state.workload != "none"
                if (!state.timed) probe.clear()
            }

            "palette" -> {
                val host = state.host ?: return
                val before = host.presented
                val beforePalette = host.palettePresented
                val nextDark = !state.dark
                state.dark = nextDark
                val nextPalette = ViewPalette.fromContext(this, dynamic = state.dynamic, darkOverride = nextDark)
                val beforeRelayouts = totalRelayoutCount(surface.canvasGroup)
                window.decorView.setBackgroundColor(nextPalette.surface)
                surface.setPaletteOverride(nextPalette)
                probe.expect(
                    "palette",
                    afterDraw = { host.palettePresented > beforePalette || host.presented > before },
                ) {
                    val delta = totalRelayoutCount(surface.canvasGroup) - beforeRelayouts
                    Log.i(TAG, "VIEW_BENCH: palette_relayouts=$delta dark=$nextDark dynamic=${state.dynamic}")
                }
            }

            "dynamic" -> {
                val nextDynamic = !state.dynamic
                state.dynamic = nextDynamic
                val nextPalette = ViewPalette.fromContext(this, dynamic = nextDynamic, darkOverride = state.dark)
                window.decorView.setBackgroundColor(nextPalette.surface)
                surface.setPaletteOverride(nextPalette)
                Log.i(TAG, "VIEW_BENCH: dynamic=$nextDynamic dark=${state.dark}")
            }

            "font" -> {
                val host = state.host ?: return
                val before = host.presented
                val nextScale = if (state.fontScale == 1f) 1.3f else 1f
                state.fontScale = nextScale
                surface.setFontScaleOverride(nextScale)
                probe.expect("font", afterDraw = { host.presented > before })
                Log.i(TAG, "VIEW_BENCH: font_scale=$nextScale")
            }

            "alloc" -> allocations(arg)

            "mounts" -> mounts(arg.toInt())

            "design" -> {
                val host = state.host ?: run {
                    pendingCommand = command
                    return
                }
                val target = when (arg) {
                    "retro" -> RetroViewPlugin.DESIGN
                    "material3", "m3" -> Material3ViewPlugin.DESIGN
                    "default", ViewBuiltinsPlugin.DESIGN -> ViewBuiltinsPlugin.DESIGN
                    else -> {
                        Log.w(TAG, "VIEW_BENCH: unknown design=$arg")
                        return
                    }
                }
                host.selectDesign(design = target)
                Log.i(TAG, "VIEW_BENCH: design=$target mount=${host.mount}")
            }

            "a11y_audit" -> {
                val report = runA11yAudit()
                Log.i(TAG, report.formatLog())
            }

            else -> Log.w(TAG, "VIEW_BENCH: unknown command=$command")
        }
        Log.i(BENCH_TAG, "did $command")
    }

    /** Presses Add from inside the process, so no adb delay hides a late first input. */
    private fun press(host: PerigeeViewHost) {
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
                    Log.i(BENCH_TAG, "press count=$count")
                } else {
                    main.postDelayed(this, 16)
                }
            }
        })
    }

    private fun allocated() = checkNotNull(Debug.getRuntimeStat("art.gc.bytes-allocated")).toLong()

    /** Java bytes allocated per update, over 40 updates. `none` gives the cost of the measurement. */
    private fun allocations(workload: String) {
        state.workload = "none"
        state.timed = false
        probe.clear()
        val start = allocated()
        var left = 40
        main.postDelayed(object : Runnable {
            override fun run() {
                if (workload != "none") tick(workload)
                if (--left > 0) main.postDelayed(this, 100)
                else main.postDelayed({ Log.i(BENCH_TAG, "alloc-$workload ${(allocated() - start) / 40} bytes") }, 500)
            }
        }, 100)
    }

    /** Mounts and disposes the screen inside the running host. */
    private fun mounts(count: Int) {
        if (count == 0) {
            Log.i(BENCH_TAG, "mounts done")
            return
        }
        val start = System.nanoTime()
        expectedCount = 0
        mountAsync()
        probe.expect(
            "mount",
            start = start,
            beforeDraw = { state.host?.shows(::isAddButton) == true },
            afterDraw = { (state.host?.presented ?: 0L) > 0L },
        ) {
            main.postDelayed({
                surface.unbind()
                state.unmount()
                main.postDelayed({ mounts(count - 1) }, 250)
            }, 250)
        }
    }

    private fun isTap(event: MotionEvent): Boolean =
        abs(event.x - downX) <= touchSlop && abs(event.y - downY) <= touchSlop

    private fun hitAdd(event: MotionEvent): Boolean {
        val addView = findAddView(surface.canvasGroup) ?: return false
        val loc = IntArray(2)
        addView.getLocationInWindow(loc)
        val x = event.x
        val y = event.y
        return x >= loc[0] && x <= loc[0] + addView.width && y >= loc[1] && y <= loc[1] + addView.height
    }

    private fun runA11yAudit(): ViewA11yAuditReport {
        val density = resources.displayMetrics.density.coerceAtLeast(1f)
        val collected = ArrayList<ViewA11yAuditNode>()
        collectViewA11yNodes(surface.canvasGroup, density, collected)
        val textPort = state.warm?.textPort
        val stats = ViewTextPortStats(
            measureCalls = textPort?.measureCalls ?: 0L,
            cacheHits = textPort?.cacheHits ?: 0L,
            drawReuses = textPort?.drawReuses ?: 0L,
        )
        return evaluateViewA11yAudit(collected, stats)
    }
}

private fun isAddButton(props: Any): Boolean = props is ButtonProps && props.label == "Add"

private fun countOf(host: PerigeeViewHost): Int? {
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

private fun firstCardTitle(host: PerigeeViewHost): String? {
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

private fun findAddView(view: View): View? {
    if (view.visibility != View.VISIBLE) return null
    val label = (view as? TextView)?.text?.toString() ?: view.contentDescription?.toString()
    if (label == "Add" && view.isClickable) return view
    if (view is ViewGroup) {
        for (i in 0 until view.childCount) {
            findAddView(view.getChildAt(i))?.let { return it }
        }
    }
    return null
}

private fun totalRelayoutCount(view: View): Long {
    var total = when (view) {
        is PerigeeCanvasGroup -> view.relayoutCount
        is PerigeeTextView -> view.relayoutCount
        else -> 0L
    }
    if (view is ViewGroup) {
        for (i in 0 until view.childCount) {
            total += totalRelayoutCount(view.getChildAt(i))
        }
    }
    return total
}

private fun collectViewA11yNodes(view: View, density: Float, out: MutableList<ViewA11yAuditNode>) {
    if (view.visibility != View.VISIBLE) return
    val delegateMeta = (view.accessibilityDelegate as? PerigeeAccessibilityDelegate)?.metadata
    if (delegateMeta?.isHidden == true ||
        view.importantForAccessibility == View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
    ) {
        return
    }

    val isHeading = delegateMeta?.isHeading ?: view.isAccessibilityHeading
    val isClickable = delegateMeta?.isClickable ?: view.isClickable
    val ownLabel = (delegateMeta?.contentDescription ?: view.contentDescription?.toString())
        ?.trim()
        ?.takeIf { it.isNotEmpty() }
    val effectiveLabel = ownLabel ?: if (isClickable && view is ViewGroup) {
        collectDescendantLabel(view)
    } else {
        null
    }

    if (isHeading || isClickable || effectiveLabel != null) {
        out += ViewA11yAuditNode(
            label = effectiveLabel,
            isHeading = isHeading,
            isClickable = isClickable,
            widthDp = view.width / density,
            heightDp = view.height / density,
        )
    }

    if (view is ViewGroup) {
        for (i in 0 until view.childCount) {
            collectViewA11yNodes(view.getChildAt(i), density, out)
        }
    }
    collectVirtualA11yNodes(view, density, out)
}

private fun collectVirtualA11yNodes(view: View, density: Float, out: MutableList<ViewA11yAuditNode>) {
    val provider = view.accessibilityNodeProvider ?: return
    val hostInfo = provider.createAccessibilityNodeInfo(View.NO_ID) ?: return
    val virtualCount = hostInfo.childCount
    val bounds = Rect()
    for (i in 0 until virtualCount) {
        val childInfo = provider.createAccessibilityNodeInfo(i) ?: continue
        val label = (childInfo.contentDescription ?: childInfo.text)?.toString()?.trim()?.takeIf { it.isNotEmpty() }
        val isHeading = childInfo.isHeading
        val isClickable = childInfo.isClickable
        @Suppress("DEPRECATION")
        childInfo.getBoundsInParent(bounds)
        if (isHeading || isClickable || label != null) {
            out += ViewA11yAuditNode(
                label = label,
                isHeading = isHeading,
                isClickable = isClickable,
                widthDp = bounds.width() / density,
                heightDp = bounds.height() / density,
            )
        }
    }
}

private fun collectDescendantLabel(group: ViewGroup): String? {
    val parts = ArrayList<String>()
    fun visit(view: View) {
        if (view.visibility != View.VISIBLE) return
        val delegateMeta = (view.accessibilityDelegate as? PerigeeAccessibilityDelegate)?.metadata
        if (delegateMeta?.isHidden == true ||
            view.importantForAccessibility == View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        ) {
            return
        }
        val label = (delegateMeta?.contentDescription ?: view.contentDescription?.toString())
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
        if (label != null) parts += label
        if (view is ViewGroup) {
            for (i in 0 until view.childCount) visit(view.getChildAt(i))
        }
        val provider = view.accessibilityNodeProvider
        if (provider != null) {
            val hostInfo = provider.createAccessibilityNodeInfo(View.NO_ID)
            val virtualCount = hostInfo?.childCount ?: 0
            for (i in 0 until virtualCount) {
                val childInfo = provider.createAccessibilityNodeInfo(i) ?: continue
                val childLabel = (childInfo.contentDescription ?: childInfo.text)
                    ?.toString()
                    ?.trim()
                    ?.takeIf { it.isNotEmpty() }
                if (childLabel != null) parts += childLabel
            }
        }
    }
    for (i in 0 until group.childCount) visit(group.getChildAt(i))
    val ownProvider = group.accessibilityNodeProvider
    if (ownProvider != null) {
        val hostInfo = ownProvider.createAccessibilityNodeInfo(View.NO_ID)
        val virtualCount = hostInfo?.childCount ?: 0
        for (i in 0 until virtualCount) {
            val childInfo = ownProvider.createAccessibilityNodeInfo(i) ?: continue
            val childLabel = (childInfo.contentDescription ?: childInfo.text)
                ?.toString()
                ?.trim()
                ?.takeIf { it.isNotEmpty() }
            if (childLabel != null) parts += childLabel
        }
    }
    return parts.joinToString(", ").takeIf { it.isNotEmpty() }
}

private fun recoveryView(context: Context, problem: ViewSurfaceProblem): View = LinearLayout(context).apply {
    orientation = LinearLayout.VERTICAL
    gravity = Gravity.CENTER
    val space = (24 * resources.displayMetrics.density).toInt()
    setPadding(space, space, space, space)
    addView(
        TextView(context).apply {
            text = "This screen can't be shown right now."
            textSize = 18f
            gravity = Gravity.CENTER
            isAccessibilityHeading = true
        },
    )
    addView(
        TextView(context).apply {
            text = "Code: ${problem.code}"
            gravity = Gravity.CENTER
        },
    )
    val activity = context as? Activity
    if (activity != null) {
        addView(
            Button(context).apply {
                text = "Close"
                setOnClickListener { activity.finish() }
            },
        )
    }
}
