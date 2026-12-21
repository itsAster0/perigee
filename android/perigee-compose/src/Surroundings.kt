package dev.perigee.compose

import android.app.UiModeManager
import android.content.Context
import android.database.ContentObserver
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.exclude
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontSynthesis
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import dev.perigee.api.Contrast
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.Environment

/** One state of the host. The engine gets [environment]. Drawing uses all of it, and only together. */
@Immutable
data class Surroundings(
    val environment: Environment,
    val palette: HostPalette,
    val text: TextEnvironment,
)

/** Tracks theme revisions across activity recreation without mutating state during composition. */
internal class ThemeClock {
    private var last: HostPalette? = null
    private var revision = 0

    fun nextFor(palette: HostPalette): Int =
        if (palette == last) revision else revision + 1

    fun commit(palette: HostPalette, revision: Int) {
        last = palette
        this.revision = revision
    }
}

/** Default fixed control metrics for built-in M2 controls. */
internal val DEFAULT_CONTROL_METRICS: Map<String, ControlMetrics> = mapOf(
    "switch" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 52f, 32f),
    "slider" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 120f, 48f),
    "image" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f),
    "screen.bar" to ControlMetrics(Edges(0f, 64f, 0f, 0f), 0f, 64f),
    "screen.bar.large_title" to ControlMetrics(Edges(0f, 152f, 0f, 0f), 0f, 152f),
    "tabs.bar" to ControlMetrics(Edges(0f, 0f, 0f, 80f), 0f, 80f),
    "segmented" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 140f, 48f),
    "progress" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 40f, 40f),
    "loading_indicator" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f),
    "split_button.filled" to ControlMetrics(Edges(16f, 10f, 56f, 10f), 98f, 48f),
    "split_button.tonal" to ControlMetrics(Edges(16f, 10f, 56f, 10f), 98f, 48f),
    "split_button.outlined" to ControlMetrics(Edges(16f, 10f, 56f, 10f), 98f, 48f),
    "fab.small" to ControlMetrics(Edges(16f, 8f, 16f, 8f), 40f, 40f),
    "fab.baseline" to ControlMetrics(Edges(16f, 12f, 16f, 12f), 56f, 56f),
    "fab.medium" to ControlMetrics(Edges(26f, 20f, 26f, 20f), 80f, 80f),
    "fab.large" to ControlMetrics(Edges(24f, 16f, 24f, 16f), 96f, 96f),
    "icon" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 24f, 24f),
    "icon_button" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f),
    "checkbox" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f),
    "radio" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f),
    "chip.assist" to ControlMetrics(Edges(16f, 8f, 16f, 8f), 56f, 40f),
    "chip.filter" to ControlMetrics(Edges(28f, 8f, 16f, 8f), 56f, 40f),
    "chip.input" to ControlMetrics(Edges(16f, 8f, 30f, 8f), 56f, 40f),
    "chip.suggestion" to ControlMetrics(Edges(16f, 8f, 16f, 8f), 56f, 40f),
    "search_bar" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 200f, 56f),
    "picker" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 180f, 48f),
    "nav_rail.bar" to ControlMetrics(Edges(80f, 0f, 0f, 0f), 80f, 0f),
    "nav_rail.bar.expanded" to ControlMetrics(Edges(220f, 0f, 0f, 0f), 220f, 0f),
    "badge" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 16f, 16f),
    "divider.horizontal" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 0f, 1f),
    "divider.vertical" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 1f, 0f),
    "list_item" to ControlMetrics(Edges(16f, 16f, 16f, 16f), 0f, 56f),
    "list_item.supporting" to ControlMetrics(Edges(16f, 12f, 16f, 28f), 0f, 72f),
    "bottom_app_bar" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 0f, 80f),
)

/** Follows everything in the host that a surface depends on. */
@Composable
internal fun surroundings(
    port: ComposeTextPort,
    size: IntSize,
    consumed: WindowInsets,
    controls: Map<String, ControlMetrics>,
    themeClock: ThemeClock,
    selectionKey: String = "",
): Surroundings {
    val context = LocalContext.current
    val density = LocalDensity.current
    val direction = LocalLayoutDirection.current
    val typography = MaterialTheme.typography
    val scheme = MaterialTheme.colorScheme
    val styles = remember(typography) {
        TextStyles(
            body = typography.bodyMedium,
            title = typography.titleLarge,
            label = typography.labelLarge,
            display = typography.displaySmall,
            headline = typography.headlineSmall,
        )
    }
    val typefaces = with(styles) { listOf(body, title, label) }.map { style ->
        // Reading the state brings this back when a font finishes loading.
        port.fonts.resolve(
            style.fontFamily, style.fontWeight ?: FontWeight.Normal, style.fontStyle ?: FontStyle.Normal,
            style.fontSynthesis ?: FontSynthesis.All,
        ).value
    }
    val mergedControls = remember(controls) { DEFAULT_CONTROL_METRICS + controls }
    val text = remember(port, styles, density, typefaces, mergedControls, selectionKey) {
        port.environment(styles, density, typefaces, mergedControls, selectionKey)
    }
    val configuration = LocalConfiguration.current
    val contrast = remember(configuration) { contrast(context) }
    val palette = remember(scheme, contrast) {
        HostPalette(
            scheme, dark = scheme.surface.luminance() < 0.5f, highContrast = contrast == Contrast.High,
        )
    }
    val safe = WindowInsets.safeDrawing.exclude(consumed)
    val rtl = direction == LayoutDirection.Rtl
    val left = safe.getLeft(density, direction)
    val right = safe.getRight(density, direction)
    val themeRevision = themeClock.nextFor(palette)
    SideEffect { themeClock.commit(palette, themeRevision) }
    val environment = Environment(
        width = size.width,
        height = size.height,
        insets = Edges(
            start = if (rtl) right else left, top = safe.getTop(density),
            end = if (rtl) left else right, bottom = safe.getBottom(density),
        ),
        density = density.density,
        fontScale = density.fontScale,
        locale = configuration.locales[0].toLanguageTag(),
        rtl = rtl,
        contrast = contrast,
        reducedMotion = reducedMotion(context),
        // Android has no such settings.
        reducedTransparency = false,
        differentiateWithoutColor = false,
        fontRevision = text.fontRevision,
        themeRevision = themeRevision,
        metrics = text.metrics,
    )
    return remember(environment, palette, text) { Surroundings(environment, palette, text) }
}

private fun contrast(context: Context): Contrast {
    if (Build.VERSION.SDK_INT < 34) return Contrast.Standard
    val level = context.getSystemService(UiModeManager::class.java)?.contrast ?: return Contrast.Standard
    return when {
        level >= 2 / 3f -> Contrast.High
        level >= 1 / 3f -> Contrast.Medium
        else -> Contrast.Standard
    }
}

@Composable
private fun reducedMotion(context: Context): Boolean {
    fun read() = Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    var reduced by remember { mutableStateOf(read()) }
    DisposableEffect(context) {
        val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) { reduced = read() }
        }
        val setting = Settings.Global.getUriFor(Settings.Global.ANIMATOR_DURATION_SCALE)
        context.contentResolver.registerContentObserver(setting, false, observer)
        onDispose { context.contentResolver.unregisterContentObserver(observer) }
    }
    return reduced
}
