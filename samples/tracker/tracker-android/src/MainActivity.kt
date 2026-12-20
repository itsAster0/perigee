package dev.perigee.tracker

import android.app.Application
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.View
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
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.lifecycle.AndroidViewModel
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.compose.AndroidNativeBridge
import dev.perigee.compose.ComposeTextPort
import dev.perigee.compose.PerigeeSurface
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceHost
import dev.perigee.compose.SurfaceProblem
import kotlin.concurrent.thread
import kotlinx.coroutines.flow.first

private const val TAG = "PerigeeTracker"
private const val BUNDLE_ASSET = "tracker.bundle"
private const val STATE_VERSION = "tracker.state.version"
private const val STATE_ACCOUNT = "tracker.state.account"
private const val STATE_GRANTS = "tracker.state.grants"
private const val STATE_GRANT_REV = "tracker.state.grant_rev"

private class MainLooperScheduler(
    private val handler: Handler = Handler(Looper.getMainLooper()),
) : TrackerScheduler {
    override fun post(work: () -> Unit) {
        handler.post(work)
    }

    override fun schedule(delayMs: Long, work: () -> Unit): AutoCloseable {
        val runnable = Runnable { work() }
        handler.postDelayed(runnable, delayMs)
        return AutoCloseable { handler.removeCallbacks(runnable) }
    }
}

/**
 * Retains the [TrackerSession] (engine, in-memory repository, live mount, and native bridge)
 * across Activity rotation and closes everything only when the host finishes permanently.
 */
class TrackerModel(app: Application) : AndroidViewModel(app) {
    private var retainedSession: TrackerSession? = null

    fun ensureSession(config: TrackerLaunchConfig): TrackerSession {
        val existing = retainedSession
        if (existing != null && !existing.isClosed) {
            existing.startIfNeeded()
            return existing
        }

        val app = getApplication<Application>()
        val dispatcher = AndroidNativeBridge.backgroundDispatcher("tracker-native")
        val nativeHost = NativeIntegrationHost.create(
            platform = "android",
            plugins = emptyList(),
            acceptedRequirements = emptySet(),
            dispatcher = dispatcher,
        )
        val nativeBridge = AndroidNativeBridge(nativeHost)
        val platformRegistry = PlatformRegistry(
            listOf(BuiltinsPlatformPlugin()),
            design = BuiltinsPlatformPlugin.DESIGN,
        )
        val textPort = ComposeTextPort(app)
        val created = TrackerSession(
            config = config,
            bridge = nativeBridge,
            dispatcher = dispatcher,
            scheduler = MainLooperScheduler(),
            runAsync = { work -> thread(name = "tracker-start", block = work) },
            createEngine = {
                val bundle = app.assets.open(BUNDLE_ASSET).use { it.readBytes() }
                BoltFfiEngine(
                    textPort,
                    platformRegistry.controls,
                    platformRegistry.design,
                    platformRegistry.overrides,
                    bundle = bundle,
                    debug = config.automationEnabled,
                )
            },
            createSurface = { engine, surface, input, onEvent ->
                ComposeTrackerSurface(
                    SurfaceHost(
                        engine = engine,
                        textPort = textPort,
                        registry = platformRegistry,
                        surface = surface,
                        input = input,
                        onEvent = onEvent,
                    ),
                )
            },
        )
        retainedSession = created
        created.startIfNeeded()
        return created
    }

    override fun onCleared() {
        retainedSession?.close()
        retainedSession = null
    }
}

class MainActivity : ComponentActivity() {
    private val model: TrackerModel by viewModels()
    private lateinit var session: TrackerSession
    private var reportedFullyDrawn = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        val isDebuggable = isAppDebuggable()
        val restored = savedInstanceState?.let(::readTrackerSavedState)
        val launchConfig = resolveTrackerLaunchConfig(
            automationEnabled = isDebuggable,
            intentAccount = intent.getStringExtra("account"),
            intentGrants = intent.getStringExtra("grants"),
            restored = restored,
        )

        session = model.ensureSession(launchConfig)
        session.onActivityCreated(this)
        session.attachRecoveryListener { problem ->
            if (isDestroyed || isFinishing) return@attachRecoveryListener
            if (problem != null) showRecovery(problem) else showContent()
        }

        val existingProblem = session.problem
        if (existingProblem != null) {
            showRecovery(existingProblem)
        } else {
            showContent()
        }
    }

    private fun showContent() {
        setContent {
            val scheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()
            MaterialTheme(colorScheme = scheme) {
                Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
                    val activeSurface = session.surface as? ComposeTrackerSurface
                    if (activeSurface == null) {
                        Text(session.status)
                    } else {
                        val activeHost = activeSurface.host
                        PerigeeSurface(activeHost, Modifier.fillMaxSize()) { problem ->
                            LaunchedEffect(problem) { session.fail(problem) }
                        }
                        LaunchedEffect(activeSurface) {
                            confirmWhenUsable(activeSurface)
                        }
                    }
                }
            }
        }
    }

    private suspend fun confirmWhenUsable(activeSurface: ComposeTrackerSurface) {
        val host = activeSurface.host
        snapshotFlow {
            host.problem == null &&
                host.presented > 0L &&
                isTrackerUsable(host::shows)
        }.first { it }
        if (session.confirmPresentationIfUsable(activeSurface) && !reportedFullyDrawn) {
            reportedFullyDrawn = true
            reportFullyDrawn()
        }
    }

    private fun showRecovery(problem: SurfaceProblem) {
        Log.w(TAG, "Tracker terminal recovery code=${problem.code}: ${problem.message}")
        val retryAction: (() -> Unit)? = if (session.canRetry) {
            { session.retry() }
        } else {
            null
        }
        setContentView(
            trackerRecoveryView(
                context = this,
                code = problem.code,
                onRetry = retryAction,
                onClose = ::closeFromRecovery,
            ),
        )
    }

    private fun closeFromRecovery() {
        session.close()
        finish()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        if (::session.isInitialized) {
            writeTrackerSavedState(outState, session.snapshotSavedState())
        }
    }

    override fun onStart() {
        super.onStart()
        session.onActivityStarted(this)
    }

    override fun onStop() {
        session.onActivityStopped(this)
        super.onStop()
    }

    @Suppress("DEPRECATION")
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (::session.isInitialized) {
            session.onTrimMemory(level)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (!isAppDebuggable()) return
        val command = intent.getStringExtra("do") ?: return
        val outcome = session.handleCommand(
            command = command,
            onA11yAudit = ::runA11yAudit,
        )
        Log.i(TAG, "did $command -> $outcome")
    }

    override fun onDestroy() {
        if (::session.isInitialized) {
            session.attachRecoveryListener(null)
            session.onActivityDestroyed(this)
        }
        super.onDestroy()
    }

    private fun isAppDebuggable(): Boolean =
        (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0

    private fun runA11yAudit(): String {
        val root = (findComposeRoot(window.decorView) as? RootForTest)
            ?.semanticsOwner
            ?.rootSemanticsNode
            ?: return "TRACKER_AUDIT: no_root"
        val density = resources.displayMetrics.density.coerceAtLeast(1f)
        val collected = ArrayList<A11yAuditNode>()
        collectSemantics(root, density, collected)
        val report = evaluateA11yAudit(collected)
        val line = report.formatLog()
        Log.i(TAG, line)
        return line
    }
}

private fun writeTrackerSavedState(outState: Bundle, state: TrackerSavedState) {
    outState.putInt(STATE_VERSION, state.version)
    outState.putString(STATE_ACCOUNT, state.account)
    outState.putStringArrayList(STATE_GRANTS, ArrayList(state.grants))
    outState.putInt(STATE_GRANT_REV, state.grantRevision)
}

private fun readTrackerSavedState(bundle: Bundle): TrackerSavedState? {
    if (!bundle.containsKey(STATE_VERSION)) return null
    return TrackerSavedState.restore(
        version = bundle.getInt(STATE_VERSION, -1),
        account = bundle.getString(STATE_ACCOUNT),
        grants = bundle.getStringArrayList(STATE_GRANTS),
        grantRevision = bundle.getInt(STATE_GRANT_REV, 0),
    )
}

private fun findComposeRoot(view: View): View? {
    if (view is RootForTest) return view
    val group = view as? ViewGroup ?: return null
    return (0 until group.childCount).firstNotNullOfOrNull { findComposeRoot(group.getChildAt(it)) }
}

private fun collectSemantics(node: SemanticsNode, density: Float, out: MutableList<A11yAuditNode>) {
    val config = node.config
    val isHeading = config.getOrNull(SemanticsProperties.Heading) != null
    val contentDesc = config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString(" ")
    val text = config.getOrNull(SemanticsProperties.Text)?.joinToString(" ") { it.text }
    val editable = config.getOrNull(SemanticsProperties.EditableText)?.text
    val label = listOfNotNull(contentDesc, text, editable)
        .map(String::trim)
        .firstOrNull(String::isNotEmpty)
    val isClickable = config.getOrNull(SemanticsActions.OnClick) != null ||
        config.getOrNull(SemanticsActions.SetText) != null ||
        config.getOrNull(SemanticsProperties.ToggleableState) != null
    val size = node.size
    out += A11yAuditNode(
        label = label,
        isHeading = isHeading,
        isClickable = isClickable,
        widthDp = size.width / density,
        heightDp = size.height / density,
    )
    for (child in node.children) {
        collectSemantics(child, density, out)
    }
}
