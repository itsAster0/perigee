package dev.perigee.tracker

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.os.Bundle
import android.util.Log
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.boltffi.generated.perigeeEngine
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.compose.AndroidNativeBridge
import dev.perigee.compose.ComposeTextPort
import dev.perigee.compose.PerigeeSurface
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceHost
import kotlin.concurrent.thread

private const val TAG = "PerigeeTracker"
private const val BUNDLE_ASSET = "tracker.bundle"

class MainActivity : ComponentActivity() {
    private var host by mutableStateOf<SurfaceHost?>(null)
    private var status by mutableStateOf("Loading courses...")
    private var engine: BoltFfiEngine? = null
    private var controller: TrackerHostController? = null
    private var textPort: ComposeTextPort? = null
    private var registry: PlatformRegistry? = null
    private val dispatcher = AndroidNativeBridge.backgroundDispatcher("tracker-native")
    private val nativeHost = NativeIntegrationHost.create(
        platform = "android",
        plugins = emptyList(),
        acceptedRequirements = emptySet(),
        dispatcher = dispatcher,
    )
    private val nativeBridge = AndroidNativeBridge(nativeHost)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        nativeBridge.onStartup()
        nativeBridge.onActivityCreated(this)

        val initialAccount = intent.getStringExtra("account") ?: "student-a"
        val initialGrants = parseGrantList(intent.getStringExtra("grants"))
        val isDebuggable = (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0

        setContent {
            val scheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()
            MaterialTheme(colorScheme = scheme) {
                Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
                    val activeHost = host
                    if (activeHost == null) {
                        Text(status)
                    } else {
                        PerigeeSurface(activeHost, Modifier.fillMaxSize()) { problem ->
                            Text("Tracker unavailable (${problem.code}): ${problem.message}")
                        }
                    }
                }
            }
        }

        val platformRegistry = PlatformRegistry(
            listOf(BuiltinsPlatformPlugin()),
            design = BuiltinsPlatformPlugin.DESIGN,
        )
        val port = ComposeTextPort(applicationContext)
        registry = platformRegistry
        textPort = port

        thread(name = "tracker-start") {
            val result = runCatching {
                val bundle = assets.open(BUNDLE_ASSET).use { it.readBytes() }
                val started = BoltFfiEngine(
                    port,
                    platformRegistry.controls,
                    platformRegistry.design,
                    platformRegistry.overrides,
                ) { renderer, textCallback, sink, hostCallback ->
                    perigeeEngine(renderer, bundle, isDebuggable, textCallback, sink, hostCallback)
                }
                runCatching { started.loadBundle() }.onFailure { started.close() }.getOrThrow()
                started
            }
            runOnUiThread {
                val started = result.getOrElse { error ->
                    status = "Failed to start tracker: $error"
                    Log.e(TAG, status, error)
                    return@runOnUiThread
                }
                if (isDestroyed || isFinishing) {
                    started.close()
                    return@runOnUiThread
                }
                engine = started
                val hostController = TrackerHostController(
                    engine = started,
                    bridge = nativeBridge,
                    surface = 1,
                    initialAccount = initialAccount,
                    initialGrants = initialGrants,
                )
                controller = hostController
                host = SurfaceHost(
                    hostController.grantingEngine,
                    port,
                    platformRegistry,
                    surface = hostController.surface,
                    input = hostController.mountInput(),
                )
            }
        }
    }

    override fun onStart() {
        super.onStart()
        nativeBridge.onActivityStarted(this)
    }

    override fun onStop() {
        nativeBridge.onActivityStopped(this)
        super.onStop()
    }

    @Suppress("DEPRECATION")
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        controller?.onTrimMemory(level)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val command = intent.getStringExtra("do") ?: return
        val activeController = controller ?: return
        val outcome = activeController.handleCommand(
            command = command,
            onRemount = { nextInput ->
                val port = textPort ?: return@handleCommand
                val platformRegistry = registry ?: return@handleCommand
                host?.dispose()
                host = SurfaceHost(
                    activeController.grantingEngine,
                    port,
                    platformRegistry,
                    surface = activeController.surface,
                    input = nextInput,
                )
            },
            onUpdateInput = { nextInput ->
                host?.updateInput(nextInput)
            },
            onA11yAudit = { runA11yAudit() },
        )
        Log.i(TAG, "did $command -> $outcome")
    }

    override fun onDestroy() {
        nativeBridge.onActivityDestroyed(this)
        nativeBridge.onTeardown()
        dispatcher.close()
        host?.dispose()
        host = null
        engine?.close()
        engine = null
        controller = null
        super.onDestroy()
    }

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
    val bounds = node.boundsInWindow
    out += A11yAuditNode(
        label = label,
        isHeading = isHeading,
        isClickable = isClickable,
        widthDp = bounds.width / density,
        heightDp = bounds.height / density,
    )
    for (child in node.children) {
        collectSemantics(child, density, out)
    }
}
