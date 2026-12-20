package dev.perigee.cards

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.perigee.api.MountEvent
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.api.TextPort
import dev.perigee.app.plugins
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.boltffi.generated.perigeeEngine
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.compose.ComposeTextPort
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceHost
import dev.perigee.compose.SurfaceProblem
import kotlin.concurrent.thread

/** Loads the native library, so call it on a background thread. */
fun startEngine(
    text: TextPort, registry: PlatformRegistry, bundle: ByteArray, debug: Boolean = false,
): PerigeeEngine = BoltFfiEngine(text, registry.controls, registry.design, registry.overrides) { renderer, port, sink, host ->
    perigeeEngine(renderer, bundle, debug, port, sink, host)
}

/**
 * The engine and the one screen of this app. It outlives its activities and runs on the main thread,
 * which never waits for the engine.
 */
class Session(
    context: Context,
    private val input: () -> Any?,
    private val start: (Context) -> Pair<PerigeeEngine, (PerigeeEngine) -> SurfaceHost>,
) {
    private val context = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private var engine: PerigeeEngine? = null
    private var ended = false
    private var run = 0

    /** Ready to show. Null while it starts. */
    var host by mutableStateOf<SurfaceHost?>(null)
        private set

    /** The host has to show its own screen. */
    var problem by mutableStateOf<SurfaceProblem?>(null)
        private set

    /** What the last retry was for. The same again means that another one won't help. */
    private var retried: String? = null
    val canRetry: Boolean get() = problem?.code != retried

    private val overdue = Runnable {
        if (host?.presented == 0L || host == null) fail(SurfaceProblem("timeout", "nothing to show in $PATIENCE_MS ms"))
    }

    init {
        launch()
    }

    private fun launch() {
        val mine = ++run
        main.removeCallbacks(overdue)
        main.postDelayed(overdue, PATIENCE_MS)
        thread(name = "cards-start") {
            val result = runCatching {
                val (engine, makeHost) = start(context)
                runCatching { engine.loadBundle() }.onFailure { engine.close() }.getOrThrow()
                engine to makeHost
            }
            main.post {
                val started = result.getOrElse {
                    // Also a library that doesn't load, which is an `Error`.
                    if (!ended && mine == run && problem == null) fail(SurfaceProblem(codeOf(it), "$it"))
                    return@post
                }
                if (ended || mine != run || problem != null) return@post started.first.close()
                engine = started.first
                host = started.second(started.first)
            }
        }
    }

    private fun codeOf(error: Throwable) = (error as? PerigeeException)?.code?.name?.lowercase() ?: "start"

    fun fail(problem: SurfaceProblem) {
        main.removeCallbacks(overdue)
        this.problem = problem
    }

    /** One fresh start with everything new. The old engine may be stuck, and nobody waits for it. */
    fun retry() {
        retried = problem?.code
        release()
        problem = null
        launch()
    }

    fun update() {
        host?.updateInput(input())
    }

    private fun release() {
        host?.dispose()
        host = null
        engine?.close()
        engine = null
    }

    fun end() {
        ended = true
        main.removeCallbacks(overdue)
        release()
    }

    companion object {
        const val PATIENCE_MS = 10_000L

        fun cards(context: Context, feed: Feed, onEvent: (MountEvent) -> Unit = {}) =
            Session(context, feed::input) { app ->
                val registry = PlatformRegistry(plugins(), design = BuiltinsPlatformPlugin.DESIGN)
                val text = ComposeTextPort(app)
                val bundle = app.assets.open("cards.bundle").use { it.readBytes() }
                startEngine(text, registry, bundle) to { engine ->
                    SurfaceHost(engine, text, registry, input = feed.input(), onEvent = onEvent)
                }
            }
    }
}
