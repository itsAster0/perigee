package dev.perigee.view

import android.app.UiModeManager
import android.content.Context
import android.content.res.Configuration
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
import dev.perigee.api.SharedProps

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
        ColorRole.Secondary -> if (part == ColorPart.Fill) tonal else tonalInk
        ColorRole.Tertiary -> {
            val defaults = if (dark) Material3ColorTokens.ExpressiveDark else Material3ColorTokens.ExpressiveLight
            if (part == ColorPart.Fill) defaults.tertiaryContainer else defaults.onTertiaryContainer
        }
        ColorRole.SurfaceLowest -> if (part == ColorPart.Fill) {
            if (dark) blendArgb(surface, 0xFF000000.toInt(), 0.22f) else 0xFFFFFFFF.toInt()
        } else {
            surfaceInk
        }
        ColorRole.SurfaceLow -> if (part == ColorPart.Fill) {
            blendArgb(surface, if (dark) 0xFFFFFFFF.toInt() else accent, if (dark) 0.04f else 0.03f)
        } else {
            surfaceInk
        }
        ColorRole.SurfaceContainer -> if (part == ColorPart.Fill) {
            blendArgb(surface, if (dark) 0xFFFFFFFF.toInt() else accent, if (dark) 0.07f else 0.05f)
        } else {
            surfaceInk
        }
        ColorRole.SurfaceHigh -> if (part == ColorPart.Fill) {
            blendArgb(surface, if (dark) 0xFFFFFFFF.toInt() else accent, if (dark) 0.11f else 0.08f)
        } else {
            surfaceInk
        }
        ColorRole.SurfaceHighest -> if (part == ColorPart.Fill) {
            blendArgb(surface, if (dark) 0xFFFFFFFF.toInt() else accent, if (dark) 0.15f else 0.11f)
        } else {
            surfaceInk
        }
        ColorRole.Outline -> if (part == ColorPart.Fill) outline else argbWithAlpha(outline, 0.42f)
        ColorRole.AccentContainer -> if (part == ColorPart.Fill) tonal else tonalInk
        ColorRole.SecondaryContainer -> if (part == ColorPart.Fill) tonal else tonalInk
        ColorRole.TertiaryContainer -> {
            val defaults = if (dark) Material3ColorTokens.ExpressiveDark else Material3ColorTokens.ExpressiveLight
            if (part == ColorPart.Fill) defaults.tertiaryContainer else defaults.onTertiaryContainer
        }
        ColorRole.SurfaceVariant -> if (part == ColorPart.Fill) {
            blendArgb(surface, if (dark) 0xFFFFFFFF.toInt() else accent, if (dark) 0.07f else 0.05f)
        } else {
            argbWithAlpha(surfaceInk, 0.72f)
        }
        ColorRole.OutlineVariant -> if (part == ColorPart.Fill) argbWithAlpha(outline, 0.42f) else surfaceInk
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

        /** Material 3 baseline light color scheme using pure ARGB tokens (zero Material dependency). */
        val Material3Light: ViewPalette = ViewPalette(
            surface = 0xFFFEF7FF.toInt(),
            surfaceInk = 0xFF1D1B20.toInt(),
            accent = 0xFF6750A4.toInt(),
            accentInk = 0xFFFFFFFF.toInt(),
            critical = 0xFFB3261E.toInt(),
            criticalInk = 0xFFFFFFFF.toInt(),
            tonal = 0xFFE8DEF8.toInt(),
            tonalInk = 0xFF1D192B.toInt(),
            criticalTonal = 0xFFF9DEDC.toInt(),
            criticalTonalInk = 0xFF410E0B.toInt(),
            outline = 0xFF79747E.toInt(),
            dark = false,
            highContrast = false,
        )

        /** Material 3 baseline dark color scheme using pure ARGB tokens (zero Material dependency). */
        val Material3Dark: ViewPalette = ViewPalette(
            surface = 0xFF141218.toInt(),
            surfaceInk = 0xFFE6E0E9.toInt(),
            accent = 0xFFD0BCFF.toInt(),
            accentInk = 0xFF381E72.toInt(),
            critical = 0xFFF2B8B5.toInt(),
            criticalInk = 0xFF601410.toInt(),
            tonal = 0xFF4A4458.toInt(),
            tonalInk = 0xFFE8DEF8.toInt(),
            criticalTonal = 0xFF8C1D18.toInt(),
            criticalTonalInk = 0xFFF9DEDC.toInt(),
            outline = 0xFF938F99.toInt(),
            dark = true,
            highContrast = false,
        )

        /**
         * Resolves a [ViewPalette] purely from Android platform theme attributes or Android 12+
         * dynamic system color resources (`android.R.color.system_*`) with zero Material dependencies.
         */
        fun fromContext(context: Context, dynamic: Boolean = false, darkOverride: Boolean? = null): ViewPalette {
            val nightMode = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
            val dark = darkOverride ?: (nightMode == Configuration.UI_MODE_NIGHT_YES)
            val highContrast = hostContrast(context) == Contrast.High
            if (dynamic && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                dynamicFromContext(context, dark, highContrast)?.let { return it }
            }
            val base = if (dark) Dark else Light
            val attrSurface = resolveAttrColor(context, android.R.attr.colorBackground)
            val attrInk = resolveAttrColor(context, android.R.attr.textColorPrimary)
            val surfaceMatchesMode = attrSurface != null && (argbLuminance(attrSurface) < 0.5) == dark
            val surface = if (surfaceMatchesMode) attrSurface else base.surface
            val surfaceInk = if (surfaceMatchesMode && attrInk != null) attrInk else base.surfaceInk
            val accent = resolveAttrColor(context, android.R.attr.colorAccent) ?: base.accent
            val critical = resolveAttrColor(context, android.R.attr.colorError) ?: base.critical
            val accentInk = if (argbLuminance(accent) > 0.5) 0xFF000000.toInt() else 0xFFFFFFFF.toInt()
            val criticalInk = if (argbLuminance(critical) > 0.5) 0xFF000000.toInt() else 0xFFFFFFFF.toInt()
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

        /** Resolves Android 12+ platform dynamic Material You system palette (zero Material deps). */
        fun dynamicFromContext(
            context: Context,
            dark: Boolean,
            highContrast: Boolean = hostContrast(context) == Contrast.High,
        ): ViewPalette? {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return null
            val base = if (dark) Material3Dark else Material3Light
            return runCatching {
                if (dark) {
                    base.copy(
                        surface = context.getColor(android.R.color.system_neutral1_900),
                        surfaceInk = context.getColor(android.R.color.system_neutral1_100),
                        accent = context.getColor(android.R.color.system_accent1_200),
                        accentInk = context.getColor(android.R.color.system_accent1_800),
                        tonal = context.getColor(android.R.color.system_accent2_700),
                        tonalInk = context.getColor(android.R.color.system_accent2_100),
                        outline = context.getColor(android.R.color.system_neutral2_400),
                        dark = true,
                        highContrast = highContrast,
                    )
                } else {
                    base.copy(
                        surface = context.getColor(android.R.color.system_neutral1_10),
                        surfaceInk = context.getColor(android.R.color.system_neutral1_900),
                        accent = context.getColor(android.R.color.system_accent1_600),
                        accentInk = context.getColor(android.R.color.system_neutral1_0),
                        tonal = context.getColor(android.R.color.system_accent2_100),
                        tonalInk = context.getColor(android.R.color.system_accent2_900),
                        outline = context.getColor(android.R.color.system_neutral2_500),
                        dark = false,
                        highContrast = highContrast,
                    )
                }
            }.getOrNull()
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
    }
}

/** Looks a colour role up from the nearest nested theme outwards, then in the host's [ViewPalette]. */
class ViewTheme internal constructor(
    private val parent: ViewTheme?,
    private val overrides: ColorScope,
    private val host: () -> ViewPalette,
    /** The springs that apply here, after every theme around the node. */
    internal val motion: ViewMotionScheme = parent?.motion ?: ViewMotionScheme.Default,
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

    /**
     * Whether this theme scope is effectively dark: derives from the resolved `surface` fill
     * luminance whenever an enclosing `ui.Theme` overrides [ColorRole.Surface], falling back to
     * [ViewPalette.dark] otherwise.
     */
    fun isEffectiveDark(): Boolean =
        if (overrides(ColorRole.Surface)) {
            argbLuminance(resolve(ColorRole.Surface, ColorPart.Fill)) < 0.5
        } else {
            palette.dark
        }

    /** Applies nested theme [scopes] outermost-first. */
    fun nested(scopes: List<ColorScope>): ViewTheme =
        scopes.fold(this) { outer, scope -> ViewTheme(outer, scope, host) }

    /** The theme for a node with [shared]: its colour scopes and its springs. */
    internal fun nested(shared: SharedProps): ViewTheme {
        val colors = nested(shared.scopes)
        val springs = shared.motion.springs
        return if (springs.isEmpty()) colors else ViewTheme(colors, emptyMap(), host, colors.motion.with(springs))
    }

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

/** Pure-Kotlin relative brightness in 0..1 from ARGB channels (safe in headless JVM tests). */
internal fun argbLuminance(argb: Int): Double {
    val r = ((argb ushr 16) and 0xFF) / 255.0
    val g = ((argb ushr 8) and 0xFF) / 255.0
    val b = (argb and 0xFF) / 255.0
    return 0.2126 * r + 0.7152 * g + 0.0722 * b
}
