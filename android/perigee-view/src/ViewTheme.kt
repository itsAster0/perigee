package dev.perigee.view

import android.app.UiModeManager
import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.os.Build
import android.util.TypedValue
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorScope
import dev.perigee.api.ColorValue
import dev.perigee.api.Contrast
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.Environment

/**
 * The host's resolved ARGB colours at one moment. Surfaces keep them until the engine has answered
 * to a surroundings change, and palette-only changes re-tint views via `invalidate()` without layout.
 */
data class ViewPalette(
    val surface: Int,
    val surfaceInk: Int,
    val accent: Int,
    val accentInk: Int,
    val critical: Int,
    val criticalInk: Int,
    val tonal: Int,
    val tonalInk: Int,
    val criticalTonal: Int,
    val criticalTonalInk: Int,
    val outline: Int,
    val dark: Boolean,
    val highContrast: Boolean,
) {
    operator fun get(role: ColorRole, part: ColorPart): Int = when (role) {
        ColorRole.Surface -> if (part == ColorPart.Fill) surface else surfaceInk
        ColorRole.Accent -> if (part == ColorPart.Fill) accent else accentInk
        ColorRole.Critical -> if (part == ColorPart.Fill) critical else criticalInk
    }

    companion object {
        val Light: ViewPalette = ViewPalette(
            surface = 0xFFFFFFFF.toInt(),
            surfaceInk = 0xFF1C1B1F.toInt(),
            accent = 0xFF1A56DB.toInt(),
            accentInk = 0xFFFFFFFF.toInt(),
            critical = 0xFFB3261E.toInt(),
            criticalInk = 0xFFFFFFFF.toInt(),
            tonal = 0xFFE3ECFA.toInt(),
            tonalInk = 0xFF102A56.toInt(),
            criticalTonal = 0xFFF9DEDC.toInt(),
            criticalTonalInk = 0xFF410E0B.toInt(),
            outline = 0xFF79747E.toInt(),
            dark = false,
            highContrast = false,
        )

        val Dark: ViewPalette = ViewPalette(
            surface = 0xFF141218.toInt(),
            surfaceInk = 0xFFE6E0E9.toInt(),
            accent = 0xFF8AB4F8.toInt(),
            accentInk = 0xFF062E6F.toInt(),
            critical = 0xFFF2B8B5.toInt(),
            criticalInk = 0xFF601410.toInt(),
            tonal = 0xFF283752.toInt(),
            tonalInk = 0xFFD2E3FC.toInt(),
            criticalTonal = 0xFF8C1D18.toInt(),
            criticalTonalInk = 0xFFF9DEDC.toInt(),
            outline = 0xFF938F99.toInt(),
            dark = true,
            highContrast = false,
        )

        /** Resolves a [ViewPalette] purely from Android platform theme attributes (zero Material). */
        fun fromContext(context: Context): ViewPalette {
            val nightMode = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
            val dark = nightMode == Configuration.UI_MODE_NIGHT_YES
            val highContrast = hostContrast(context) == Contrast.High
            val base = if (dark) Dark else Light
            val surface = resolveAttrColor(context, android.R.attr.colorBackground) ?: base.surface
            val surfaceInk = resolveAttrColor(context, android.R.attr.textColorPrimary) ?: base.surfaceInk
            val accent = resolveAttrColor(context, android.R.attr.colorAccent) ?: base.accent
            val critical = resolveAttrColor(context, android.R.attr.colorError) ?: base.critical
            val accentInk = if (luminance(accent) > 0.5) 0xFF000000.toInt() else 0xFFFFFFFF.toInt()
            val criticalInk = if (luminance(critical) > 0.5) 0xFF000000.toInt() else 0xFFFFFFFF.toInt()
            return base.copy(
                surface = surface,
                surfaceInk = surfaceInk,
                accent = accent,
                accentInk = accentInk,
                critical = critical,
                criticalInk = criticalInk,
                dark = dark,
                highContrast = highContrast,
            )
        }

        private fun resolveAttrColor(context: Context, attr: Int): Int? {
            val typed = TypedValue()
            if (!context.theme.resolveAttribute(attr, typed, true)) return null
            return when {
                typed.type in TypedValue.TYPE_FIRST_COLOR_INT..TypedValue.TYPE_LAST_COLOR_INT -> typed.data
                typed.resourceId != 0 -> runCatching { context.getColor(typed.resourceId) }.getOrNull()
                else -> null
            }
        }

        private fun luminance(argb: Int): Double {
            val r = Color.red(argb) / 255.0
            val g = Color.green(argb) / 255.0
            val b = Color.blue(argb) / 255.0
            return 0.2126 * r + 0.7152 * g + 0.0722 * b
        }
    }
}

/** Looks a colour role up from the nearest nested theme outwards, then in the host's [ViewPalette]. */
class ViewTheme internal constructor(
    private val parent: ViewTheme?,
    private val overrides: ColorScope,
    private val host: () -> ViewPalette,
) {
    /** Always reads the active palette so a palette switch only invalidates paint. */
    val palette: ViewPalette get() = host()

    fun resolve(color: ColorValue): Int = when (color) {
        is ColorValue.Literal -> with(palette) {
            when {
                dark -> if (highContrast) color.darkContrast else color.dark
                else -> if (highContrast) color.lightContrast else color.light
            }
        }
        is ColorValue.Role -> {
            val pair = overrides[color.role]
            // Inside an override, a role refers to what it meant around this theme.
            if (pair != null && parent != null) parent.resolve(pair[color.part])
            else parent?.resolve(color) ?: palette[color.role, color.part]
        }
    }

    fun resolve(role: ColorRole, part: ColorPart): Int = resolve(ColorValue.Role(role, part))

    /** Whether any enclosing theme scope replaces [role]. */
    fun overrides(role: ColorRole): Boolean = role in overrides || parent?.overrides(role) == true

    /** Applies nested theme [scopes] outermost-first. */
    fun nested(scopes: List<ColorScope>): ViewTheme =
        scopes.fold(this) { outer, scope -> ViewTheme(outer, scope, host) }

    companion object {
        fun root(host: () -> ViewPalette): ViewTheme = ViewTheme(null, emptyMap(), host)
    }
}

/** One coherent host snapshot. The engine gets [environment]; drawing uses all three together. */
data class ViewSurroundings(
    val environment: Environment,
    val palette: ViewPalette,
    val text: ViewTextEnvironment,
)

/** Tracks theme revisions across palette updates without triggering layout. */
internal class ViewThemeClock {
    private var last: ViewPalette? = null
    private var revision = 0

    fun nextFor(palette: ViewPalette): Int =
        if (palette == last) revision else revision + 1

    fun commit(palette: ViewPalette, revision: Int) {
        last = palette
        this.revision = revision
    }
}

/** Default fixed control metrics for built-in controls. */
internal val DEFAULT_VIEW_CONTROL_METRICS: Map<String, ControlMetrics> = mapOf(
    "switch" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 52f, 32f),
    "slider" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 120f, 48f),
    "image" to ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f),
    "screen.bar" to ControlMetrics(Edges(0f, 64f, 0f, 0f), 0f, 64f),
    "screen.bar.large_title" to ControlMetrics(Edges(0f, 152f, 0f, 0f), 0f, 152f),
    "tabs.bar" to ControlMetrics(Edges(0f, 0f, 0f, 80f), 0f, 80f),
)

internal fun hostContrast(context: Context): Contrast {
    if (Build.VERSION.SDK_INT < 34) return Contrast.Standard
    val level = runCatching {
        context.getSystemService(UiModeManager::class.java)?.contrast
    }.getOrNull() ?: return Contrast.Standard
    return when {
        level >= 2f / 3f -> Contrast.High
        level >= 1f / 3f -> Contrast.Medium
        else -> Contrast.Standard
    }
}

/** Multiplies ARGB alpha channel by [factor] in 0..1 without allocating a Color object. */
internal fun argbWithAlpha(argb: Int, factor: Float): Int {
    val alpha = (((argb ushr 24) and 0xFF) * factor.coerceIn(0f, 1f)).toInt().coerceIn(0, 255)
    return (alpha shl 24) or (argb and 0x00FFFFFF)
}
