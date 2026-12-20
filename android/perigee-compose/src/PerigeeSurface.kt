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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import dev.perigee.api.ControlMetrics
import dev.perigee.api.ErrorCode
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

    private val registry: PlatformRegistry = registry
    private var activeDesign = registry.design
    private var components: List<ComponentBinding<*>> = registry.select(engine.components)
    internal var controls by mutableStateOf(controlMetrics(components))
        private set
    internal var selectionKey by mutableStateOf(selectionKeyOf(components))
        private set
    private var lastSurroundings: Surroundings? = null
    private var activeLease: SurfaceLease? = null
    private val repairAllowance = RepairAllowance()
    internal val themeClock = ThemeClock()
    private var input: Any? = input
    private var disposed = false
    private var terminalFailure = false

    var mount by mutableStateOf<MountId?>(null)
        private set

    /** Set when there is nothing to show. The host has to offer its own screen. */
    var problem by mutableStateOf<SurfaceProblem?>(null)
        private set
    internal var renderer by mutableStateOf<SurfaceRenderer?>(null)
        private set

    /** The last revision that was drawn since the current activity attached, or 0. */
    val presented: Long get() = renderer?.presented ?: 0

    /** The last local palette revision that was drawn since the current activity attached, or 0. */
    val palettePresented: Long get() = renderer?.palettePresented ?: 0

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

    private fun failTerminally(surfaceProblem: SurfaceProblem) {
        terminalFailure = true
        problem = surfaceProblem
        renderer?.stop()
        renderer = null
        mount?.let(::end)
        mount = null
    }

    private fun heard(event: MountEvent) {
        when (event.kind) {
            MountEventKind.Failed, MountEventKind.BlockedFallback -> {
                problem = SurfaceProblem(event.code, event.message)
                if (event.kind == MountEventKind.Failed) {
                    terminalFailure = true
                    mount = null
                    renderer?.stop()
                    renderer = null
                }
            }
            MountEventKind.Resumed -> if (!terminalFailure) problem = null
            MountEventKind.Disposed -> mount = null
            // Another attachment is all it needs.
            MountEventKind.RendererLost -> renderer?.recover(event.message)
            else -> {}
        }
    }

    internal fun attach() = SurfaceLease(this).also { activeLease = it }

    /** Belongs to one composition. A newer one takes over, and the older one then changes nothing. */
    internal class SurfaceLease(private val host: SurfaceHost) {
        private var ended = false

        fun offer(surroundings: Surroundings) {
            if (ended || host.activeLease !== this) return
            if (surroundings.environment.width <= 0 || surroundings.environment.height <= 0) return
            if (host.disposed || host.terminalFailure || host.problem != null && host.mount == null) return
            host.lastSurroundings = surroundings
            val current = host.renderer ?: run {
                val mount = host.mount ?: host.start(surroundings) ?: return
                val made = SurfaceRenderer(
                    host.engine, mount, host.components, host.post, host::failTerminally, host.repairAllowance,
                )
                host.renderer = made
                made.offer(surroundings)
                made.start()
                return
            }
            current.offer(surroundings)
        }

        fun end() {
            if (ended) return
            ended = true
            if (host.activeLease === this) {
                host.renderer?.stop()
                host.renderer = null
                host.activeLease = null
            }
        }
    }

    /**
     * Switches control providers for this surface from the retained [PlatformRegistry] catalog.
     * Validates completeness and compatibility before touching the live surface, pauses new input,
     * drains accepted edits, replaces the attachment on the same mount with fresh emitters and a
     * fresh snapshot, and rolls back to the previous selection if takeover fails.
     */
    fun selectDesign(design: String? = null, overrides: Map<String, String> = emptyMap()) {
        check(!disposed) { "surface host is disposed" }
        val nextComponents = registry.resolve(engine.components, design, overrides)
        if (nextComponents == components) return
        val nextControls = controlMetrics(nextComponents)
        val nextKey = selectionKeyOf(nextComponents)
        val currentMount = mount
        val prevRenderer = renderer
        val prevDesign = activeDesign
        val prevSurroundings = lastSurroundings
        val nextSurroundings = prevSurroundings?.let { preparedSurroundings(it, nextControls, nextKey) }
        prevRenderer?.pauseInput()
        try {
            prevRenderer?.drainAccepted()
            currentMount?.let { prepare(it, design, nextComponents) }
        } catch (error: Exception) {
            prevRenderer?.resumeInput()
            throw error
        }
        activeDesign = design
        if (currentMount == null || prevRenderer == null) {
            components = nextComponents
            controls = nextControls
            selectionKey = nextKey
            return
        }

        val prevComponents = components
        val prevControls = controls
        val prevKey = selectionKey
        prevRenderer.stop()

        components = nextComponents
        controls = nextControls
        selectionKey = nextKey
        if (nextSurroundings != null) lastSurroundings = nextSurroundings

        val rollback: (String) -> Unit = rollback@{ reason ->
            if (disposed || mount != currentMount) return@rollback
            activeDesign = prevDesign
            components = prevComponents
            controls = prevControls
            selectionKey = prevKey
            val rollbackSurroundings = (lastSurroundings ?: prevSurroundings)?.let {
                preparedSurroundings(it, prevControls, prevKey)
            }
            if (rollbackSurroundings != null) lastSurroundings = rollbackSurroundings
            try {
                prepare(currentMount, prevDesign, prevComponents)
            } catch (error: PerigeeException) {
                failTerminally(SurfaceProblem(error.code.name.lowercase(), error.message.orEmpty()))
                return@rollback
            }
            val restored = SurfaceRenderer(
                engine, currentMount, prevComponents, post, ::failTerminally, repairAllowance,
            )
            renderer = restored
            rollbackSurroundings?.let(restored::offer)
            if (!restored.start()) {
                failTerminally(SurfaceProblem("renderer", reason))
            }
        }

        val takeover = SurfaceRenderer(
            engine, currentMount, nextComponents, post, ::failTerminally, repairAllowance,
            onTakeoverFailed = rollback,
        )
        renderer = takeover
        nextSurroundings?.let(takeover::offer)
        takeover.start()
    }

    private fun prepare(mount: MountId, design: String?, bindings: List<ComponentBinding<*>>) {
        engine.prepareDesign(mount, design, bindings.associate { it.codec.name to it.id })
    }

    private fun preparedSurroundings(
        base: Surroundings,
        nextControls: Map<String, ControlMetrics>,
        nextKey: String,
    ): Surroundings {
        val text = textPort.environment(
            base.text.styles,
            base.text.density,
            base.text.typefaces,
            DEFAULT_CONTROL_METRICS + nextControls,
            nextKey,
        )
        return base.copy(
            environment = base.environment.copy(fontRevision = text.fontRevision, metrics = text.metrics),
            text = text,
        )
    }

    private companion object {
        fun controlMetrics(components: List<ComponentBinding<*>>): Map<String, ControlMetrics> =
            components.flatMap { it.metrics.entries }.associate { it.key to it.value }

        fun selectionKeyOf(components: List<ComponentBinding<*>>): String =
            components.joinToString(",") { it.id }
    }

    private fun start(surroundings: Surroundings): MountId? = try {
        repairAllowance.reset()
        engine.mount(surface, surroundings.environment, input).also { created ->
            try {
                if (components != registry.select(engine.components)) prepare(created, activeDesign, components)
                mount = created
            } catch (error: PerigeeException) {
                end(created)
                throw error
            }
        }
    } catch (error: PerigeeException) {
        terminalFailure = true
        problem = SurfaceProblem(error.code.name.lowercase(), error.message.orEmpty())
        null
    }

    /** New data for the scripts. They see the newest only. */
    fun updateInput(value: Any?) {
        try {
            mount?.let { engine.updateInput(it, value) }
        } catch (error: PerigeeException) {
            // The mount ended first. `heard` reports that soon, and a retry starts with this value.
            if (error.code != ErrorCode.NoMount && error.code != ErrorCode.Stopped) throw error
        }
        input = value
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
        terminalFailure = false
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
 * Snapshot of Perigee's surface composition context (logical theme, text environment and font
 * resolver) captured outside a separate window such as a modal dialog or bottom sheet.
 */
@Stable
class PerigeeModalContext internal constructor(
    private val theme: ThemeScope,
    private val text: () -> TextEnvironment,
    private val fonts: FontFamily.Resolver,
) {
    @Composable
    internal fun Provide(content: @Composable () -> Unit) {
        CompositionLocalProvider(
            LocalTheme provides theme,
            LocalTextEnvironment provides text,
            LocalFontFamilyResolver provides fonts,
            content = content,
        )
    }
}

/** Captures the active Perigee surface context so it can be re-provided inside a modal window. */
@Composable
fun rememberPerigeeModalContext(): PerigeeModalContext {
    val theme = LocalTheme.current
    val text = LocalTextEnvironment.current
    val fonts = LocalFontFamilyResolver.current
    return remember(theme, text, fonts) { PerigeeModalContext(theme, text, fonts) }
}

/**
 * Re-provides Perigee's logical theme, text environment and font resolver inside a separate
 * window (such as a modal dialog or bottom sheet). Capture [context] with
 * [rememberPerigeeModalContext] outside the window when nested overrides must cross window
 * boundaries, or omit it to forward the current composition context.
 */
@Composable
fun ProvidePerigeeModalContext(
    context: PerigeeModalContext = rememberPerigeeModalContext(),
    content: @Composable () -> Unit,
) {
    context.Provide(content)
}

private class OfferRef {
    var lease: SurfaceHost.SurfaceLease? = null
    var surroundings: Surroundings? = null
}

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
    val offerRef = remember { OfferRef() }
    Box(
        modifier
            .onConsumedWindowInsetsChanged { consumed.insets = it }
            .onSizeChanged { newSize ->
                size = newSize
                if (newSize.width > 0 && newSize.height > 0 && host.renderer == null) {
                    val lease = offerRef.lease
                    val base = offerRef.surroundings
                    if (lease != null && base != null) {
                        lease.offer(
                            base.copy(
                                environment = base.environment.copy(
                                    width = newSize.width,
                                    height = newSize.height,
                                ),
                            ),
                        )
                    }
                }
            },
    ) {
        CompositionLocalProvider(LocalFontFamilyResolver provides host.textPort.fonts) {
            val surroundings = surroundings(
                host.textPort, size, consumed, host.controls, host.themeClock, host.selectionKey,
            )
            val attempt = host.attempt
            val lease = remember(host, attempt) { host.attach() }
            SideEffect {
                offerRef.lease = lease
                offerRef.surroundings = surroundings
                lease.offer(surroundings)
            }
            DisposableEffect(lease) {
                onDispose {
                    if (offerRef.lease === lease) {
                        offerRef.lease = null
                        offerRef.surroundings = null
                    }
                    lease.end()
                }
            }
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
    val revision = remember(store) { { store.revision } }
    CompositionLocalProvider(
        LocalTheme provides theme,
        LocalTextEnvironment provides text,
        LocalFontFamilyResolver provides host.textPort.fonts,
    ) {
        Placed(store.roots, Modifier, revision = revision)
        // Its own layer, so that noting a frame draws nothing else again.
        Box(
            Modifier.requiredSize(1.dp).graphicsLayer {}.drawBehind {
                renderer.onDrawn(store.revision, renderer.paletteRevision)
            },
        )
    }
}
