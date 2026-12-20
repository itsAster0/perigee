package dev.example.chiphost

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import dev.perigee.api.*
import dev.perigee.app.plugins
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.boltffi.generated.perigeeEngine
import dev.perigee.compose.*
import kotlin.concurrent.thread

class MainActivity : ComponentActivity() {
    private var host by mutableStateOf<SurfaceHost?>(null)
    private var engine: BoltFfiEngine? = null
    private var status by mutableStateOf("Loading")

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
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
        val testing = intent.getBooleanExtra("failFirst", false)
        val providers = plugins().map { if (testing && it.id == "@example/chips") checks.wrap(it) else it }
        val registry = PlatformRegistry(providers, design = "@perigee/material")
        val text = ComposeTextPort(applicationContext)
        thread(name = "chip-start") {
            val result = runCatching {
                val bundle = assets.open("chip.bundle").use { it.readBytes() }
                val started = BoltFfiEngine(if (testing) checks.observe(text) else text, registry.controls, registry.design, registry.overrides) {
                    renderer, port, sink, callbacks -> perigeeEngine(renderer, bundle, true, port, sink, callbacks)
                }
                runCatching { started.loadBundle() }.onFailure { started.close() }.getOrThrow()
                started
            }
            runOnUiThread {
                val started = result.getOrElse { status = it.toString(); return@runOnUiThread }
                if (isDestroyed || isFinishing) return@runOnUiThread started.close()
                engine = started
                val linked = if (testing) FailFirst(started) else started
                host = SurfaceHost(linked, text, registry)
            }
        }
    }

    override fun onDestroy() {
        host?.dispose()
        engine?.close()
        super.onDestroy()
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
