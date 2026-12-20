package dev.perigee.cards.view

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.ViewTreeObserver
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import dev.perigee.api.PerigeeEngine
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.boltffi.generated.perigeeEngine
import dev.perigee.builtins.generated.ButtonProps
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

private const val TAG = "VIEW_BENCH"
private const val BUNDLE_ASSET = "cards.bundle"

/** Retained engine + View host session that can outlive Activity recreation. */
private class CardsViewSession(
    val engine: PerigeeEngine,
    val textPort: ViewTextPort,
    val registry: ViewPlatformRegistry,
    val host: PerigeeViewHost,
    val feed: Feed,
) {
    var dark: Boolean = false
    var fontScale: Float = 1f
    var workload: String = "none"
    var usableReported: Boolean = false
    var disposed: Boolean = false
        private set

    fun dispose() {
        if (disposed) return
        disposed = true
        host.dispose()
        engine.close()
    }
}

private object CardsViewRuntime {
    var session: CardsViewSession? = null
}

/**
 * Pure Android `Activity` hosting the 200-card Perigee benchmark screen on the retained
 * [PerigeeViewSurface] renderer (zero Compose, zero Material, zero `androidx.*`).
 *
 * Supported `am start --es do <cmd>` commands:
 * - `design:retro` / `design:default` — live design swap on the active mount
 * - `palette` — light/dark palette-only toggle (logs `VIEW_BENCH: palette_relayouts=<delta>`)
 * - `font` — font scale 1.0 / 1.3 toggle
 * - `a11y_audit` — live View hierarchy TalkBack + text-cache audit (`VIEW_AUDIT: ...`)
 * - `workload:edit|reorder|bulk|none` — periodic feed update workload
 */
class MainActivity : Activity() {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var surface: PerigeeViewSurface
    private var activeSession: CardsViewSession? = null
    private var pendingCommand: String? = null
    private var preDrawListener: ViewTreeObserver.OnPreDrawListener? = null
    private var startupCancelled = false

    private val ticker = object : Runnable {
        override fun run() {
            val current = activeSession
            if (current != null && !current.disposed && current.workload != "none") {
                val update = current.feed.update(current.workload)
                current.host.updateInput(update.input)
            }
            main.postDelayed(this, 500L)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val initialPalette = ViewPalette.fromContext(this)
        window.decorView.setBackgroundColor(initialPalette.surface)

        surface = PerigeeViewSurface(this)
        setContentView(surface)

        pendingCommand = intent.getStringExtra("do")
        val initialWorkload = intent.getStringExtra("workload")

        val retained = CardsViewRuntime.session
        if (retained != null && !retained.disposed) {
            if (initialWorkload != null) retained.workload = initialWorkload
            attachSession(retained)
        } else {
            startSessionAsync(
                initialDark = initialPalette.dark,
                initialWorkload = initialWorkload ?: "none",
            )
        }
        main.postDelayed(ticker, 500L)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val command = intent.getStringExtra("do") ?: return
        val current = activeSession
        if (current == null || current.disposed) {
            pendingCommand = command
            return
        }
        handleCommand(current, command)
    }

    override fun onDestroy() {
        startupCancelled = true
        main.removeCallbacksAndMessages(null)
        detachUsableWatcher()
        surface.unbind()
        if (isFinishing) {
            activeSession?.dispose()
            if (CardsViewRuntime.session === activeSession) {
                CardsViewRuntime.session = null
            }
        }
        activeSession = null
        super.onDestroy()
    }

    private fun startSessionAsync(initialDark: Boolean, initialWorkload: String) {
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
                    registry.overrides,
                ) { renderer, port, sink, hostCallback ->
                    perigeeEngine(renderer, bundle, isDebuggable, port, sink, hostCallback)
                }
                runCatching { engine.loadBundle() }.onFailure { engine.close() }.getOrThrow()
                feedThread.join()
                val (feed, initialInput) = runCatching { checkNotNull(feedRef.get()).getOrThrow() }
                    .onFailure { engine.close() }
                    .getOrThrow()
                val host = PerigeeViewHost(
                    engine = engine,
                    textPort = textPort,
                    registry = registry,
                    surface = 1,
                    input = initialInput,
                )
                CardsViewSession(engine, textPort, registry, host, feed).apply {
                    dark = initialDark
                    workload = initialWorkload
                }
            }
            main.post {
                val created = result.getOrElse { error ->
                    Log.e(TAG, "startup failed: $error", error)
                    if (!isDestroyed && !isFinishing) {
                        setContentView(recoveryView(this, ViewSurfaceProblem("start", "$error")))
                    }
                    return@post
                }
                if (startupCancelled || isDestroyed || isFinishing) {
                    created.dispose()
                    return@post
                }
                CardsViewRuntime.session = created
                attachSession(created)
            }
        }
    }

    private fun attachSession(session: CardsViewSession) {
        activeSession = session
        surface.bind(session.host) { problem ->
            recoveryView(this, problem)
        }
        if (!session.usableReported) {
            watchUntilUsable(session)
        }
        val queued = pendingCommand
        if (queued != null) {
            pendingCommand = null
            surface.post {
                if (!session.disposed) handleCommand(session, queued)
            }
        }
    }

    private fun watchUntilUsable(session: CardsViewSession) {
        detachUsableWatcher()
        val listener = ViewTreeObserver.OnPreDrawListener {
            if (session.disposed || session.usableReported) {
                detachUsableWatcher()
                return@OnPreDrawListener true
            }
            val host = session.host
            if (host.shows(::isAddButton)) {
                val checkCommitted = Runnable {
                    val finish = {
                        if (!session.disposed && !session.usableReported && host.presented > 0L) {
                            session.usableReported = true
                            detachUsableWatcher()
                            host.confirmHealthy()
                            reportFullyDrawn()
                            Log.i(TAG, "VIEW_BENCH: usable cards=${session.feed.size} rev=${host.presented}")
                        }
                    }
                    if (host.presented > 0L) finish() else main.post { finish() }
                }
                if (Build.VERSION.SDK_INT >= 29) {
                    surface.viewTreeObserver.registerFrameCommitCallback(checkCommitted)
                } else {
                    surface.post { surface.post(checkCommitted) }
                }
            }
            true
        }
        preDrawListener = listener
        surface.viewTreeObserver.addOnPreDrawListener(listener)
    }

    private fun detachUsableWatcher() {
        val listener = preDrawListener ?: return
        preDrawListener = null
        if (surface.viewTreeObserver.isAlive) {
            surface.viewTreeObserver.removeOnPreDrawListener(listener)
        }
    }

    private fun handleCommand(session: CardsViewSession, command: String) {
        val name = command.substringBefore(':')
        val arg = if (':' in command) command.substringAfter(':') else ""
        when (name) {
            "design" -> {
                val target = when (arg) {
                    "retro" -> RetroViewPlugin.DESIGN
                    "default", ViewBuiltinsPlugin.DESIGN -> ViewBuiltinsPlugin.DESIGN
                    else -> {
                        Log.w(TAG, "VIEW_BENCH: unknown design=$arg")
                        return
                    }
                }
                session.host.selectDesign(design = target)
                Log.i(TAG, "VIEW_BENCH: design=$target mount=${session.host.mount}")
            }

            "palette" -> {
                val nextDark = !session.dark
                session.dark = nextDark
                val nextPalette = if (nextDark) ViewPalette.Dark else ViewPalette.Light
                val beforeRelayouts = totalRelayoutCount(surface.canvasGroup)
                session.host.applyPaletteOnly(nextPalette)
                surface.post {
                    val delta = totalRelayoutCount(surface.canvasGroup) - beforeRelayouts
                    Log.i(TAG, "VIEW_BENCH: palette_relayouts=$delta dark=$nextDark")
                }
            }

            "font" -> {
                val nextScale = if (session.fontScale == 1f) 1.3f else 1f
                session.fontScale = nextScale
                applyFontScale(nextScale)
                Log.i(TAG, "VIEW_BENCH: font_scale=$nextScale")
            }

            "a11y_audit" -> {
                val report = runA11yAudit(session)
                Log.i(TAG, report.formatLog())
            }

            "workload" -> {
                session.workload = arg.ifBlank { "none" }
                Log.i(TAG, "VIEW_BENCH: workload=${session.workload}")
            }

            else -> Log.w(TAG, "VIEW_BENCH: unknown command=$command")
        }
    }

    private fun applyFontScale(scale: Float) {
        val nextConfig = Configuration(resources.configuration).apply {
            fontScale = scale
        }
        @Suppress("DEPRECATION")
        resources.updateConfiguration(nextConfig, resources.displayMetrics)
        surface.dispatchConfigurationChanged(nextConfig)
    }

    private fun runA11yAudit(session: CardsViewSession): ViewA11yAuditReport {
        val density = resources.displayMetrics.density.coerceAtLeast(1f)
        val collected = ArrayList<ViewA11yAuditNode>()
        collectViewA11yNodes(surface.canvasGroup, density, collected)
        val stats = ViewTextPortStats(
            measureCalls = session.textPort.measureCalls,
            cacheHits = session.textPort.cacheHits,
            drawReuses = session.textPort.drawReuses,
        )
        return evaluateViewA11yAudit(collected, stats)
    }
}

private fun isAddButton(props: Any): Boolean = props is ButtonProps && props.label == "Add"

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
    }
    for (i in 0 until group.childCount) visit(group.getChildAt(i))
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
