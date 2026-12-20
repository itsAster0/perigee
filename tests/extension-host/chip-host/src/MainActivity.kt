package dev.example.chiphost

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import dev.example.chips.ChipListenerSubscription
import dev.example.chips.ChipNativePlugin
import dev.perigee.api.*
import dev.perigee.app.plugins
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.boltffi.generated.perigeeEngine
import dev.perigee.compose.*
import kotlin.concurrent.thread

class MainActivity : ComponentActivity() {
    private var host by mutableStateOf<SurfaceHost?>(null)
    private var engine: BoltFfiEngine? = null
    private var devClient: DevClient? = null
    private var status by mutableStateOf("Loading")
    private var eventSubscription: ChipListenerSubscription? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val startedBefore = ChipHostNative.host.isStarted
        ChipHostNative.bridge.onStartup()
        if (!startedBefore) {
            ChipHostNative.logState("startup")
        }
        ChipHostNative.bridge.onActivityCreated(this)
        eventSubscription = ChipHostNative.plugin.addListener(NativeEventConsumer { event ->
            ChipHostNative.logState("event:${ChipNativePlugin.labelFrom(event) ?: ""}")
            true
        })
        ChipHostNative.logState("attach")
        if (intent.getBooleanExtra("failFirst", false)) {
            sendBroadcast(Intent(this, ChipReceiver::class.java)
                .putExtra("chipEvent", "ping-${ChipHostNative.plugin.attachCount}"))
        }
        setContent {
            MaterialTheme {
                val screen = host
                if (screen == null) Text(status)
                else PerigeeSurface(screen, Modifier.fillMaxSize()) { problem ->
                    if (problem.message.contains("fixture attachment")) {
                        androidx.compose.material3.Button(onClick = screen::retry) { Text("Retry attachment") }
                    } else Text(problem.message)
                }
            }
        }
        val checks = ChipChecks(window.decorView)
        val asset = if (intent.getBooleanExtra("todo", false)) "todo.bundle" else "chip.bundle"
        val testing = intent.getBooleanExtra("failFirst", false)
        val isDebuggable = (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
        // Only the debug host can opt in via run-as. Launcher extras are untrusted.
        val devMarker = java.io.File(cacheDir, "perigee-dev")
        val providers = plugins().map { if (testing && it.id == "@example/chips") checks.wrap(it) else it }
        val registry = PlatformRegistry(providers, design = "@perigee/material")
        val text = ComposeTextPort(applicationContext)
        thread(name = "chip-start") {
            val devRequested = isDebuggable && devMarker.isDirectory
            val result = runCatching {
                val bundle = assets.open(asset).use { it.readBytes() }
                val started = BoltFfiEngine(if (testing) checks.observe(text) else text, registry.controls, registry.design, registry.overrides) {
                    renderer, port, sink, callbacks -> perigeeEngine(renderer, bundle, isDebuggable, port, sink, callbacks)
                }
                val loadedHash = runCatching { started.loadBundle() }.onFailure { started.close() }.getOrThrow()
                started to loadedHash
            }
            runOnUiThread {
                val (started, loadedHash) = result.getOrElse { status = it.toString(); return@runOnUiThread }
                if (isDestroyed || isFinishing) return@runOnUiThread started.close()
                engine = started
                val linked = if (testing) FailFirst(started) else started
                host = SurfaceHost(linked, text, registry)
                if (devRequested) {
                    devClient = DevClient(
                        host = "127.0.0.1",
                        port = 8089,
                        target = BoltFfiDevTarget(started),
                        surface = 1,
                        initialHash = loadedHash,
                        onStatus = { devStatus -> Log.i("PerigeeDev", devStatus.toString()) },
                    ).also { it.start() }
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        ChipHostNative.bridge.onActivityStarted(this)
        ChipHostNative.logState("foreground")
    }

    override fun onStop() {
        ChipHostNative.bridge.onActivityStopped(this)
        ChipHostNative.logState("background")
        super.onStop()
    }

    override fun onDestroy() {
        eventSubscription?.close()
        eventSubscription = null
        ChipHostNative.bridge.onActivityDestroyed(this)
        ChipHostNative.logState("detach")
        devClient?.close()
        devClient = null
        host?.dispose()
        engine?.close()
        super.onDestroy()
    }

}

class ChipReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val payload = intent.getStringExtra("chipEvent") ?: return
        ChipHostNative.bridge.deliver(ChipNativePlugin.EVENT_CHANNEL, Value.Str(payload))
    }
}

/** Builds the chip-host [NativeIntegrationHost] with optional [ChipNativePlugin] and extras. */
internal fun createChipNativeHost(
    platform: String = "android",
    chipNative: ChipNativePlugin? = ChipNativePlugin(),
    extraPlugins: List<NativeIntegrationPlugin> = emptyList(),
    acceptedRequirements: Set<NativeRequirement> = ChipNativePlugin.REQUIREMENTS,
    dispatcher: EventDispatcher,
    clockMs: () -> Long = System::currentTimeMillis,
    maxQueuedEvents: Int = NativeIntegrationHost.DEFAULT_MAX_QUEUED_EVENTS,
): NativeIntegrationHost {
    val registered = buildList {
        if (chipNative != null) add(chipNative)
        addAll(extraPlugins)
    }
    return NativeIntegrationHost.create(
        platform = platform,
        plugins = registered,
        acceptedRequirements = acceptedRequirements,
        dispatcher = dispatcher,
        clockMs = clockMs,
        maxQueuedEvents = maxQueuedEvents,
    )
}

/** Process-scoped holder for native plugin lifecycle so activity recreation preserves process state. */
internal object ChipHostNative {
    const val LOG_TAG: String = "ChipNative"
    val plugin: ChipNativePlugin = ChipNativePlugin()
    private val dispatcher = AndroidNativeBridge.backgroundDispatcher("chip-native-events")
    val host: NativeIntegrationHost = createChipNativeHost(
        chipNative = plugin,
        dispatcher = dispatcher,
    )
    val bridge: AndroidNativeBridge = AndroidNativeBridge(host)

    fun logState(phase: String) {
        val history = plugin.lifecycleHistory
        val startups = history.count { it == HostLifecycleEvent.Startup }
        val fg = history.count { it == HostLifecycleEvent.Foreground }
        val bg = history.count { it == HostLifecycleEvent.Background }
        val attached = plugin.attachCount
        val detached = plugin.detachCount
        val events = plugin.deliveredEvents.size
        val active = plugin.activeActivityCount
        val listeners = plugin.activeListenerCount
        Log.i(
            LOG_TAG,
            "startups=$startups fg=$fg bg=$bg attached=$attached detached=$detached events=$events active=$active listeners=$listeners phase=$phase",
        )
    }
}

/** Fault injection lives in the test host, outside the plugin and the adapter. */
private class FailFirst(private val linked: PerigeeEngine) : PerigeeEngine by linked {
    private var attempts = 0
    override fun attach(mount: MountId, listener: MessageListener): Attachment {
        if (++attempts == 1) throw PerigeeException(ErrorCode.Unavailable, "fixture attachment")
        var first = true
        return linked.attach(mount) { bytes ->
            if (first) {
                check(Protocol.decode(bytes) is ToRenderer.Snapshot)
                first = false
            }
            listener.onMessage(bytes)
        }
    }
}
