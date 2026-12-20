package dev.perigee.compose

import android.os.Handler
import android.os.Looper
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.MutableWindowInsets
import androidx.compose.foundation.layout.onConsumedWindowInsetsChanged
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalFontFamilyResolver
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import dev.perigee.api.ControlMetrics
import dev.perigee.api.MountEvent
import dev.perigee.api.MountEventKind
import dev.perigee.api.MountId
import dev.perigee.api.MountListener
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException

/**
 * One mounted screen, which outlives the activities that show it. Keep it in a `ViewModel` or another
 * retained holder, and [dispose] it when the screen is gone for good. Use it on the main thread.
 */
@Stable
class SurfaceHost internal constructor(
    private val engine: PerigeeEngine,
    internal val textPort: ComposeTextPort,
    registry: PlatformRegistry,
    private val surface: Int,
    input: Any?,
    private val onEvent: (MountEvent) -> Unit,
    private val post: (() -> Unit) -> Unit,
) {
    /** Create it after the engine has loaded a bundle. */
    constructor(
        engine: PerigeeEngine,
        textPort: ComposeTextPort,
        registry: PlatformRegistry,
        surface: Int = 1,
        input: Any? = null,
        onEvent: (MountEvent) -> Unit = {},
    ) : this(engine, textPort, registry, surface, input, onEvent, ::postToMain)

    private val components = registry.select(engine.components)
    internal val controls: Map<String, ControlMetrics> =
        components.flatMap { it.metrics.entries }.associate { it.key to it.value }
    private val repairAllowance = RepairAllowance()
    internal val themeClock = ThemeClock()
    private var input: Any? = input
    private var disposed = false

    var mount by mutableStateOf<MountId?>(null)
        private set

    /** Set when there is nothing to show. The host has to offer its own screen. */
    var problem by mutableStateOf<SurfaceProblem?>(null)
        private set
    internal var renderer by mutableStateOf<SurfaceRenderer?>(null)
        private set

    /** The last revision that was drawn since the current activity attached, or 0. */
    val presented: Long get() = renderer?.presented ?: 0

    /**
     * Whether any node on screen matches. It gets each node's properties, such as `ButtonProps`. Read
     * it in composition or a snapshot flow to follow changes.
     */
    fun shows(check: (props: Any) -> Boolean): Boolean {
        fun within(nodes: List<Node>): Boolean = nodes.any { check(it.look.props) || within(it.look.children) }
        return renderer?.store?.let { within(it.roots) } ?: false
    }

    private val listener = MountListener { event ->
        post {
            if (event.mount == mount) heard(event)
            onEvent(event)
        }
    }

    init {
        engine.addListener(listener)
    }

    private fun heard(event: MountEvent) {
        when (event.kind) {
            MountEventKind.Failed, MountEventKind.BlockedFallback -> {
                problem = SurfaceProblem(event.code, event.message)
                if (event.kind == MountEventKind.Failed) {
                    mount = null
                    renderer?.stop()
                    renderer = null
                }
            }
            MountEventKind.Resumed -> problem = null
            MountEventKind.Disposed -> mount = null
            // Another attachment is all it needs.
            MountEventKind.RendererLost -> renderer?.recover(event.message)
            else -> {}
        }
    }

    internal fun attach() = SurfaceLease(this)

    /** Belongs to one composition. A newer one takes over, and the older one then changes nothing. */
    internal class SurfaceLease(private val host: SurfaceHost) {
        private var renderer: SurfaceRenderer? = null

        fun offer(surroundings: Surroundings) {
            if (surroundings.environment.width <= 0 || surroundings.environment.height <= 0) return
            if (host.disposed || host.problem != null && host.mount == null) return
            val current = renderer ?: run {
                val mount = host.mount ?: host.start(surroundings) ?: return
                host.renderer?.stop()
                val made = SurfaceRenderer(
                    host.engine, mount, host.components, host.post, { host.problem = it }, host.repairAllowance,
                )
                renderer = made
                host.renderer = made
                made.offer(surroundings)
                made.start()
                return
            }
            current.offer(surroundings)
        }

        fun end() {
            renderer?.stop()
            if (host.renderer === renderer) host.renderer = null
            renderer = null
        }
    }

    private fun start(surroundings: Surroundings): MountId? = try {
        repairAllowance.reset()
        engine.mount(surface, surroundings.environment, input).also { mount = it }
    } catch (error: PerigeeException) {
        problem = SurfaceProblem(error.code.name.lowercase(), error.message.orEmpty())
        null
    }

    /** New data for the scripts. They see the newest only. */
    fun updateInput(value: Any?) {
        input = value
        val mount = mount ?: return
        try {
            engine.updateInput(mount, value)
        } catch (_: PerigeeException) {
            // It just ended. The next mount starts with this value.
        }
    }

    /** Call it once a usable screen is visible: not a spinner, nor an error. */
    fun confirmHealthy() {
        renderer?.confirmHealthy()
    }

    /** One fresh start with the same bundle and data. Nothing of the old state survives. */
    fun retry() {
        renderer?.stop()
        renderer = null
        mount?.let(::end)
        mount = null
        repairAllowance.reset()
        attempt += 1
        problem = null
    }

    internal var attempt by mutableStateOf(0)
        private set

    fun dispose() {
        if (disposed) return
        disposed = true
        renderer?.stop()
        renderer = null
        mount?.let(::end)
        mount = null
        engine.removeListener(listener)
    }

    private fun end(mount: MountId) = try {
        engine.dispose(mount)
    } catch (_: PerigeeException) {
        // It ended by itself.
    }
}

// Ordinary messages can wait behind the frame that is being drawn. These don't.
private val main by lazy { Handler.createAsync(Looper.getMainLooper()) }

private fun postToMain(work: () -> Unit) {
    main.post(work)
}

/** The published text environment, as a function so that only its readers follow it. */
internal val LocalTextEnvironment = staticCompositionLocalOf<() -> TextEnvironment> { error("no Perigee surface") }

/**
 * Shows a mounted screen and fills the space it gets. If there is nothing to show, it shows
 * [fallback], which must work without the engine.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PerigeeSurface(
    host: SurfaceHost,
    modifier: Modifier = Modifier,
    fallback: @Composable (SurfaceProblem) -> Unit = {},
) {
    var size by remember { mutableStateOf(IntSize.Zero) }
    val consumed = remember { MutableWindowInsets() }
    Box(modifier.onConsumedWindowInsetsChanged { consumed.insets = it }.onSizeChanged { size = it }) {
        CompositionLocalProvider(LocalFontFamilyResolver provides host.textPort.fonts) {
            val surroundings = surroundings(host.textPort, size, consumed, host.controls, host.themeClock)
            val attempt = host.attempt
            val lease = remember(host, attempt) { host.attach() }
            SideEffect { lease.offer(surroundings) }
            DisposableEffect(lease) { onDispose(lease::end) }
        }
        host.problem?.let { fallback(it) } ?: host.renderer?.let { Screen(it, host) }
    }
}

@Composable
private fun Screen(renderer: SurfaceRenderer, host: SurfaceHost) {
    val store = renderer.store
    if (store.text == null) return
    val theme = remember(store) { ThemeScope(null, emptyMap()) { store.palette!! } }
    val text = remember(store) { { store.text!! } }
    CompositionLocalProvider(
        LocalTheme provides theme,
        LocalTextEnvironment provides text,
        LocalFontFamilyResolver provides host.textPort.fonts,
    ) {
        Placed(store.roots, Modifier)
        // Its own layer, so that noting a frame draws nothing else again.
        Box(
            Modifier.requiredSize(1.dp).graphicsLayer {}.drawBehind { renderer.onDrawn(store.revision) },
        )
    }
}
