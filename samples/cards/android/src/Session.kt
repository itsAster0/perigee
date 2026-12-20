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

/** A loaded engine with its retained text port and control registry, reused across in-host mounts. */
class WarmEngine(
    val engine: PerigeeEngine,
    val text: ComposeTextPort,
    val registry: PlatformRegistry,
) : AutoCloseable {
    fun host(input: Any?, onEvent: (MountEvent) -> Unit = {}): SurfaceHost =
        SurfaceHost(engine, text, registry, input = input, onEvent = onEvent)

    override fun close() {
        engine.close()
    }
}

/**
 * The engine and the one screen of this app. It outlives its activities and runs on the main thread,
 * which never waits for the engine.
 */
class Session(
    context: Context,
    private var input: () -> Any?,
    private val onEvent: (MountEvent) -> Unit = {},
    private val start: (Context) -> WarmEngine,
) {
    private val context = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private var warm: WarmEngine? = null
    private var starting = false
    private var mounted = true
    private var ended = false
    private var run = 0

    /** Ready to show. Null while it starts or when unmounted. */
    var host by mutableStateOf<SurfaceHost?>(null)
        private set

    /** The host has to show its own screen. */
    var problem by mutableStateOf<SurfaceProblem?>(null)
        private set

    /** What the last retry was for. The same again means that another one won't help. */
    private var retried: String? = null
    val canRetry: Boolean get() = problem?.code != retried

    private val overdue = Runnable {
        if (mounted && (host?.presented == 0L || host == null)) {
            fail(SurfaceProblem("timeout", "nothing to show in $PATIENCE_MS ms"))
        }
    }

    init {
        launch()
    }

    private fun armOverdue() {
        main.removeCallbacks(overdue)
        main.postDelayed(overdue, PATIENCE_MS)
    }

    private fun launch() {
        val mine = ++run
        starting = true
        armOverdue()
        thread(name = "cards-start") {
            val result = runCatching {
                val created = start(context)
                runCatching { created.engine.loadBundle() }.onFailure { created.close() }.getOrThrow()
                created
            }
            main.post {
                val started = result.getOrElse {
                    if (mine == run) starting = false
                    // Also a library that doesn't load, which is an `Error`.
                    if (!ended && mounted && mine == run && problem == null) {
                        fail(SurfaceProblem(codeOf(it), "$it"))
                    }
                    return@post
                }
                if (ended || mine != run || problem != null) return@post started.close()
                starting = false
                warm = started
                if (mounted) host = started.host(input(), onEvent)
            }
        }
    }

    private fun codeOf(error: Throwable) = (error as? PerigeeException)?.code?.name?.lowercase() ?: "start"

    fun fail(problem: SurfaceProblem) {
        main.removeCallbacks(overdue)
        this.problem = problem
    }

    /**
     * Mounts a fresh screen with [nextInput], reusing the warm engine when already ready.
     * Falls back to starting a fresh engine if none is ready yet.
     */
    fun remount(nextInput: () -> Any?) {
        if (ended) return
        host?.dispose()
        host = null
        input = nextInput
        mounted = true
        problem = null
        retried = null
        val ready = warm
        if (ready != null) {
            armOverdue()
            host = ready.host(input(), onEvent)
        } else if (!starting) {
            launch()
        } else {
            armOverdue()
        }
    }

    /** Disposes the current surface host while keeping a healthy warm engine alive for future mounts. */
    fun unmount() {
        mounted = false
        main.removeCallbacks(overdue)
        host?.dispose()
        host = null
        if (problem != null) {
            // Do not reuse an engine that just surfaced a failure.
            run++
            starting = false
            warm?.close()
            warm = null
        }
        problem = null
        retried = null
    }

    /** One fresh start with everything new. The old engine may be stuck, and nobody waits for it. */
    fun retry() {
        retried = problem?.code
        release()
        problem = null
        mounted = true
        launch()
    }

    fun update(value: Any? = input()) {
        val current = host ?: return
        // Before the first mount exists, SurfaceHost caches input for engine.mount(...), which needs a full snapshot.
        current.updateInput(if (current.mount == null) input() else value)
    }

    private fun release() {
        host?.dispose()
        host = null
        run++
        starting = false
        warm?.close()
        warm = null
    }

    fun end() {
        ended = true
        mounted = false
        main.removeCallbacks(overdue)
        release()
    }

    companion object {
        const val PATIENCE_MS = 10_000L

        fun cards(context: Context, feed: Feed, onEvent: (MountEvent) -> Unit = {}) =
            Session(context, feed::input, onEvent) { app ->
                val registry = PlatformRegistry(plugins(), design = BuiltinsPlatformPlugin.DESIGN)
                val text = ComposeTextPort(app)
                val bundle = app.assets.open("cards.bundle").use { it.readBytes() }
                WarmEngine(startEngine(text, registry, bundle), text, registry)
            }
    }
}
