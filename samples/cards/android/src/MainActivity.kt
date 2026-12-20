package dev.perigee.cards

import android.app.Application
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import androidx.lifecycle.AndroidViewModel
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.compose.PerigeeSurface
import dev.perigee.compose.SurfaceHost
import dev.perigee.compose.SurfaceProblem
import kotlinx.coroutines.flow.first

const val TAG = "PERIGEE_BENCH"

/** Keeps the screen across rotation and brings it new data twice a second. */
class CardsModel(app: Application) : AndroidViewModel(app) {
    val feed = Feed(loadCards(app))
    val session = Session.cards(app, feed)
    var workload = "edit"
    var dark by mutableStateOf<Boolean?>(null)
    var dynamic by mutableStateOf(false)
    var fontScale by mutableStateOf(1f)
    private val main = Handler(Looper.getMainLooper())

    private val ticker = object : Runnable {
        override fun run() {
            if (workload != "none") {
                feed.update(workload)
                session.update()
            }
            main.postDelayed(this, 500)
        }
    }

    init {
        main.postDelayed(ticker, 500)
    }

    override fun onCleared() {
        main.removeCallbacks(ticker)
        session.end()
    }
}

/**
 * Commands, sent as `am start` string extra `do`:
 *   workload:edit|reorder|bulk|none   palette   dynamic   font
 */
class MainActivity : ComponentActivity() {
    private val model: CardsModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        intent.getStringExtra("workload")?.let { model.workload = it }
        showCards()
    }

    private fun showCards() = setContent {
        val session = model.session
        val dark = model.dark ?: isSystemInDarkTheme()
        CardsTheme(dark, model.dynamic, model.fontScale) {
            Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
                session.host?.let { host ->
                    PerigeeSurface(host, Modifier.fillMaxSize()) { problem -> LaunchedEffect(problem) { session.fail(problem) } }
                    LaunchedEffect(host) { confirmWhenUsable(host) }
                }
            }
        }
        session.problem?.let { problem -> LaunchedEffect(problem) { showRecovery(problem) } }
    }

    /** The app decides what usable means. Here somebody can press Add. */
    private suspend fun confirmWhenUsable(host: SurfaceHost) {
        snapshotFlow { host.presented > 0 && host.shows { it is ButtonProps && it.label == "Add" } }.first { it }
        host.confirmHealthy()
        reportFullyDrawn()
    }

    private fun showRecovery(problem: SurfaceProblem) {
        Log.w(TAG, "recovery ${problem.code}: ${problem.message}")
        val retry = { model.session.retry(); showCards() }
        setContentView(recoveryView(this, problem.code, retry.takeIf { model.session.canRetry }))
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val command = intent.getStringExtra("do") ?: return
        when (command.substringBefore(':')) {
            "workload" -> model.workload = command.substringAfter(':')
            "palette" -> model.dark = !(model.dark ?: false)
            "dynamic" -> model.dynamic = !model.dynamic
            "font" -> model.fontScale = if (model.fontScale == 1f) 1.3f else 1f
        }
        Log.i(TAG, "did $command")
    }
}

@Composable
fun CardsTheme(dark: Boolean, dynamic: Boolean, fontScale: Float, content: @Composable () -> Unit) {
    val base = LocalDensity.current
    val context = LocalContext.current
    val scheme = when {
        dynamic && android.os.Build.VERSION.SDK_INT >= 31 ->
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        else -> if (dark) Dark else Light
    }
    MaterialTheme(colorScheme = scheme) {
        val density = if (fontScale == 1f) base else Density(base.density, base.fontScale * fontScale)
        CompositionLocalProvider(LocalDensity provides density, content = content)
    }
}

private val Light = lightColorScheme()
private val Dark = darkColorScheme()
