package dev.perigee.view

import android.animation.TimeInterpolator
import android.graphics.Path
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.ln
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.sinh
import kotlin.math.cosh
import kotlin.math.sqrt

/**
 * Analytical damped harmonic spring specification matching Jetpack Compose Material 3 Expressive
 * `MotionScheme.expressive()` (`ExpressiveMotionTokens.kt`, v41.1.19).
 *
 * Pure math — zero Compose or `androidx.*` dependencies.
 */
data class Material3SpringSpec(
    val dampingRatio: Float,
    val stiffness: Float,
) {
    /**
     * Evaluates normalized spring progress at [timeSec] seconds starting from 0 with zero initial
     * velocity toward target 1. Under-damped springs (`dampingRatio < 1`) naturally overshoot and
     * oscillate before settling at 1.
     */
    fun evaluate(timeSec: Float): Float {
        if (timeSec <= 0f) return 0f
        val zeta = dampingRatio.toDouble().coerceAtLeast(0.05)
        val omega = sqrt(stiffness.toDouble().coerceAtLeast(1.0))
        val t = timeSec.toDouble()
        val displacement = when {
            zeta < 1.0 - 1e-4 -> {
                val dampedOmega = omega * sqrt(1.0 - zeta * zeta)
                val decay = exp(-zeta * omega * t)
                decay * (cos(dampedOmega * t) + (zeta * omega / dampedOmega) * sin(dampedOmega * t))
            }
            zeta > 1.0 + 1e-4 -> {
                val root = sqrt(zeta * zeta - 1.0)
                val decay = exp(-zeta * omega * t)
                decay * (cosh(omega * root * t) + (zeta / root) * sinh(omega * root * t))
            }
            else -> {
                val decay = exp(-omega * t)
                decay * (1.0 + omega * t)
            }
        }
        return (1.0 - displacement).toFloat()
    }

    /** Estimates settling duration in milliseconds (within ~0.2% envelope) for `ValueAnimator`. */
    fun settledDurationMs(): Long {
        val zeta = dampingRatio.toDouble().coerceAtLeast(0.1)
        val omega = sqrt(stiffness.toDouble().coerceAtLeast(1.0))
        val rate = if (zeta <= 1.0) zeta * omega else omega * (zeta - sqrt(zeta * zeta - 1.0))
        val seconds = (-ln(0.002) / rate.coerceAtLeast(0.5)).coerceIn(0.12, 1.2)
        return (seconds * 1000.0).roundToInt().toLong()
    }

    /** Returns an Android [TimeInterpolator] sampling this exact analytical spring over its duration. */
    fun toInterpolator(): TimeInterpolator {
        val totalSec = settledDurationMs().toFloat() / 1000f
        return TimeInterpolator { input ->
            if (input <= 0f) 0f
            else if (input >= 1f) 1f
            else evaluate(input * totalSec)
        }
    }
}

/** Official Jetpack Compose Material 3 Expressive & Standard motion schemes (`ExpressiveMotionTokens.kt`). */
object Material3MotionScheme {
    val ExpressiveFastSpatial = Material3SpringSpec(dampingRatio = 0.6f, stiffness = 800f)
    val ExpressiveDefaultSpatial = Material3SpringSpec(dampingRatio = 0.8f, stiffness = 380f)
    val ExpressiveSlowSpatial = Material3SpringSpec(dampingRatio = 0.8f, stiffness = 200f)
    val ExpressiveFastEffects = Material3SpringSpec(dampingRatio = 1.0f, stiffness = 3800f)
    val ExpressiveDefaultEffects = Material3SpringSpec(dampingRatio = 1.0f, stiffness = 1600f)
    val ExpressiveSlowEffects = Material3SpringSpec(dampingRatio = 1.0f, stiffness = 800f)
    val LoadingMorph = Material3SpringSpec(dampingRatio = 0.6f, stiffness = 200f)

    val StandardFastSpatial = Material3SpringSpec(dampingRatio = 0.9f, stiffness = 1400f)
    val StandardDefaultSpatial = Material3SpringSpec(dampingRatio = 0.9f, stiffness = 700f)
    val StandardSlowSpatial = Material3SpringSpec(dampingRatio = 0.9f, stiffness = 300f)
}

/** Official Material 3 Expressive shape corner scale (`ShapeTokens.kt`). */
object Material3ShapeScale {
    const val NONE_DP: Float = 0f
    const val EXTRA_SMALL_DP: Float = 4f
    const val SMALL_DP: Float = 8f
    const val MEDIUM_DP: Float = 12f
    const val LARGE_DP: Float = 16f
    const val LARGE_INCREASED_DP: Float = 20f
    const val EXTRA_LARGE_DP: Float = 28f
    const val EXTRA_LARGE_INCREASED_DP: Float = 32f
    const val EXTRA_EXTRA_LARGE_DP: Float = 48f
}

/**
 * The `outlineVariant` of a theme that replaces `outline`: its ink, unless that stands out from
 * [surface] more than the outline itself. Themes may give a readable text colour as the ink, which
 * would draw every decorative line darker than the outline.
 */
internal fun quieterLine(outline: Int, ink: Int, surface: Int): Int {
    val base = argbLuminance(surface)
    return if (abs(argbLuminance(ink) - base) > abs(argbLuminance(outline) - base)) outline else ink
}

/**
 * Full Material 3 Expressive tonal surface container & role color ladder
 * (`ColorLightTokens.kt`, `ColorDarkTokens.kt`, `expressiveLightColorScheme()`).
 */
data class Material3ColorTokens(
    val surface: Int,
    val onSurface: Int,
    val onSurfaceVariant: Int,
    val surfaceContainerLowest: Int,
    val surfaceContainerLow: Int,
    val surfaceContainer: Int,
    val surfaceContainerHigh: Int,
    val surfaceContainerHighest: Int,
    val primary: Int,
    val onPrimary: Int,
    val primaryContainer: Int,
    val onPrimaryContainer: Int,
    val secondary: Int,
    val onSecondary: Int,
    val secondaryContainer: Int,
    val onSecondaryContainer: Int,
    val tertiary: Int,
    val onTertiary: Int,
    val tertiaryContainer: Int,
    val onTertiaryContainer: Int,
    val outline: Int,
    val outlineVariant: Int,
    val inverseSurface: Int,
    val inverseOnSurface: Int,
    val inversePrimary: Int,
) {
    companion object {
        val ExpressiveLight = Material3ColorTokens(
            surface = 0xFFFEF7FF.toInt(),
            onSurface = 0xFF1D1B20.toInt(),
            onSurfaceVariant = 0xFF49454F.toInt(),
            surfaceContainerLowest = 0xFFFFFFFF.toInt(),
            surfaceContainerLow = 0xFFF7F2FA.toInt(),
            surfaceContainer = 0xFFF3EDF7.toInt(),
            surfaceContainerHigh = 0xFFECE6F0.toInt(),
            surfaceContainerHighest = 0xFFE6E0E9.toInt(),
            primary = 0xFF6750A4.toInt(),
            onPrimary = 0xFFFFFFFF.toInt(),
            primaryContainer = 0xFFEADDFF.toInt(),
            onPrimaryContainer = 0xFF4F378B.toInt(),
            secondary = 0xFF625B71.toInt(),
            onSecondary = 0xFFFFFFFF.toInt(),
            secondaryContainer = 0xFFE8DEF8.toInt(),
            onSecondaryContainer = 0xFF4A4458.toInt(),
            tertiary = 0xFF7D5260.toInt(),
            onTertiary = 0xFFFFFFFF.toInt(),
            tertiaryContainer = 0xFFFFD8E4.toInt(),
            onTertiaryContainer = 0xFF633B48.toInt(),
            outline = 0xFF79747E.toInt(),
            outlineVariant = 0xFFCAC4D0.toInt(),
            inverseSurface = 0xFF322F35.toInt(),
            inverseOnSurface = 0xFFF5EFF7.toInt(),
            inversePrimary = 0xFFD0BCFF.toInt(),
        )

        val ExpressiveDark = Material3ColorTokens(
            surface = 0xFF141218.toInt(),
            onSurface = 0xFFE6E0E9.toInt(),
            onSurfaceVariant = 0xFFCAC4D0.toInt(),
            surfaceContainerLowest = 0xFF0F0D13.toInt(),
            surfaceContainerLow = 0xFF1D1B20.toInt(),
            surfaceContainer = 0xFF211F26.toInt(),
            surfaceContainerHigh = 0xFF2B2930.toInt(),
            surfaceContainerHighest = 0xFF36343B.toInt(),
            primary = 0xFFD0BCFF.toInt(),
            onPrimary = 0xFF381E72.toInt(),
            primaryContainer = 0xFF4F378B.toInt(),
            onPrimaryContainer = 0xFFEADDFF.toInt(),
            secondary = 0xFFCCC2DC.toInt(),
            onSecondary = 0xFF332D41.toInt(),
            secondaryContainer = 0xFF4A4458.toInt(),
            onSecondaryContainer = 0xFFE8DEF8.toInt(),
            tertiary = 0xFFEFB8C8.toInt(),
            onTertiary = 0xFF492532.toInt(),
            tertiaryContainer = 0xFF633B48.toInt(),
            onTertiaryContainer = 0xFFFFD8E4.toInt(),
            outline = 0xFF938F99.toInt(),
            outlineVariant = 0xFF49454F.toInt(),
            inverseSurface = 0xFFE6E0E9.toInt(),
            inverseOnSurface = 0xFF322F35.toInt(),
            inversePrimary = 0xFF6750A4.toInt(),
        )

        /**
         * Derives a high-contrast M3 `inversePrimary` against [inverseSurface] (e.g. a bright tint
         * on dark snackbars in light mode — including monochrome `#000000` primary — and a deep
         * accent on light snackbars in dark mode).
         */
        internal fun deriveInversePrimary(primary: Int, inverseSurface: Int): Int {
            val invDark = argbLuminance(inverseSurface) < 0.45f
            val target = if (invDark) 0xFFFFFFFF.toInt() else 0xFF000000.toInt()
            // Blend toward the contrasting pole until luminance separation is comfortably readable.
            var candidate = blendArgb(primary, target, if (invDark) 0.55f else 0.45f)
            val invLum = argbLuminance(inverseSurface)
            val contrast = abs(argbLuminance(candidate) - invLum)
            if (contrast < 0.42f) {
                candidate = blendArgb(primary, target, if (invDark) 0.78f else 0.72f)
            }
            return candidate
        }

        /**
         * Resolves exact M3 Expressive tokens for [theme], deriving effective light/dark polarity
         * from `surface` luminance when `ColorRole.Surface` is overridden, honoring explicit role
         * overrides (`Secondary`, `Tertiary`, `SurfaceLowest`..`SurfaceHighest`, `Outline`), and
         * deriving the remaining tonal container ladder smoothly from `surface` and `primary`.
         */
        fun resolve(theme: ViewTheme): Material3ColorTokens {
            val dark = theme.isEffectiveDark()
            val polarityFlipped = dark != theme.palette.dark
            val defaults = if (dark) ExpressiveDark else ExpressiveLight
            val surface = theme.resolve(dev.perigee.api.ColorRole.Surface, dev.perigee.api.ColorPart.Fill)
            val onSurface = theme.resolve(dev.perigee.api.ColorRole.Surface, dev.perigee.api.ColorPart.Ink)
            val primary = theme.resolve(dev.perigee.api.ColorRole.Accent, dev.perigee.api.ColorPart.Fill)
            val onPrimary = theme.resolve(dev.perigee.api.ColorRole.Accent, dev.perigee.api.ColorPart.Ink)
            val hasRoleOverride = theme.overrides(dev.perigee.api.ColorRole.Accent) ||
                theme.overrides(dev.perigee.api.ColorRole.AccentContainer) ||
                theme.overrides(dev.perigee.api.ColorRole.Surface) ||
                theme.overrides(dev.perigee.api.ColorRole.Secondary) ||
                theme.overrides(dev.perigee.api.ColorRole.SecondaryContainer) ||
                theme.overrides(dev.perigee.api.ColorRole.Tertiary) ||
                theme.overrides(dev.perigee.api.ColorRole.TertiaryContainer) ||
                theme.overrides(dev.perigee.api.ColorRole.SurfaceLowest) ||
                theme.overrides(dev.perigee.api.ColorRole.SurfaceLow) ||
                theme.overrides(dev.perigee.api.ColorRole.SurfaceContainer) ||
                theme.overrides(dev.perigee.api.ColorRole.SurfaceHigh) ||
                theme.overrides(dev.perigee.api.ColorRole.SurfaceHighest) ||
                theme.overrides(dev.perigee.api.ColorRole.Outline) ||
                theme.overrides(dev.perigee.api.ColorRole.SurfaceVariant) ||
                theme.overrides(dev.perigee.api.ColorRole.OutlineVariant)
            if (!hasRoleOverride && !polarityFlipped && surface == defaults.surface && primary == defaults.primary) {
                return defaults
            }
            val tonal = theme.palette.tonal
            val tonalInk = theme.palette.tonalInk
            val derivePrimaryContainer = theme.overrides(dev.perigee.api.ColorRole.Accent) || polarityFlipped
            val primaryContainer = when {
                theme.overrides(dev.perigee.api.ColorRole.AccentContainer) ->
                    theme.resolve(dev.perigee.api.ColorRole.AccentContainer, dev.perigee.api.ColorPart.Fill)
                derivePrimaryContainer ->
                    blendArgb(surface, primary, if (dark) 0.30f else 0.14f)
                else -> tonal
            }
            val onPrimaryContainer = when {
                theme.overrides(dev.perigee.api.ColorRole.AccentContainer) ->
                    theme.resolve(dev.perigee.api.ColorRole.AccentContainer, dev.perigee.api.ColorPart.Ink)
                derivePrimaryContainer ->
                    if (dark) blendArgb(primary, 0xFFFFFFFF.toInt(), 0.55f) else blendArgb(primary, 0xFF000000.toInt(), 0.25f)
                else -> tonalInk
            }
            val step = if (dark) 0xFFFFFFFF.toInt() else primary
            val lowMix = if (dark) 0.04f else 0.03f
            val baseMix = if (dark) 0.07f else 0.05f
            val highMix = if (dark) 0.11f else 0.08f
            val highestMix = if (dark) 0.15f else 0.11f
            val surfaceContainerLowest = if (theme.overrides(dev.perigee.api.ColorRole.SurfaceLowest)) {
                theme.resolve(dev.perigee.api.ColorRole.SurfaceLowest, dev.perigee.api.ColorPart.Fill)
            } else if (dark) {
                blendArgb(surface, 0xFF000000.toInt(), 0.22f)
            } else {
                0xFFFFFFFF.toInt()
            }
            val surfaceContainerLow = if (theme.overrides(dev.perigee.api.ColorRole.SurfaceLow)) {
                theme.resolve(dev.perigee.api.ColorRole.SurfaceLow, dev.perigee.api.ColorPart.Fill)
            } else {
                blendArgb(surface, step, lowMix)
            }
            val surfaceContainer = if (theme.overrides(dev.perigee.api.ColorRole.SurfaceContainer)) {
                theme.resolve(dev.perigee.api.ColorRole.SurfaceContainer, dev.perigee.api.ColorPart.Fill)
            } else {
                blendArgb(surface, step, baseMix)
            }
            val surfaceContainerHigh = if (theme.overrides(dev.perigee.api.ColorRole.SurfaceHigh)) {
                theme.resolve(dev.perigee.api.ColorRole.SurfaceHigh, dev.perigee.api.ColorPart.Fill)
            } else {
                blendArgb(surface, step, highMix)
            }
            val surfaceContainerHighest = if (theme.overrides(dev.perigee.api.ColorRole.SurfaceHighest)) {
                theme.resolve(dev.perigee.api.ColorRole.SurfaceHighest, dev.perigee.api.ColorPart.Fill)
            } else {
                blendArgb(surface, step, highestMix)
            }
            val secondary = blendArgb(primary, onSurface, 0.35f)
            val secondaryContainer = when {
                theme.overrides(dev.perigee.api.ColorRole.SecondaryContainer) ->
                    theme.resolve(dev.perigee.api.ColorRole.SecondaryContainer, dev.perigee.api.ColorPart.Fill)
                theme.overrides(dev.perigee.api.ColorRole.Secondary) ->
                    theme.resolve(dev.perigee.api.ColorRole.Secondary, dev.perigee.api.ColorPart.Fill)
                theme.overrides(dev.perigee.api.ColorRole.Surface) || polarityFlipped ->
                    blendArgb(surface, secondary, if (dark) 0.26f else 0.14f)
                else -> tonal
            }
            val onSecondaryContainer = when {
                theme.overrides(dev.perigee.api.ColorRole.SecondaryContainer) ->
                    theme.resolve(dev.perigee.api.ColorRole.SecondaryContainer, dev.perigee.api.ColorPart.Ink)
                theme.overrides(dev.perigee.api.ColorRole.Secondary) ->
                    theme.resolve(dev.perigee.api.ColorRole.Secondary, dev.perigee.api.ColorPart.Ink)
                theme.overrides(dev.perigee.api.ColorRole.Surface) || polarityFlipped ->
                    onSurface
                else -> tonalInk
            }
            val tertiaryContainer = when {
                theme.overrides(dev.perigee.api.ColorRole.TertiaryContainer) ->
                    theme.resolve(dev.perigee.api.ColorRole.TertiaryContainer, dev.perigee.api.ColorPart.Fill)
                theme.overrides(dev.perigee.api.ColorRole.Tertiary) ->
                    theme.resolve(dev.perigee.api.ColorRole.Tertiary, dev.perigee.api.ColorPart.Fill)
                else -> defaults.tertiaryContainer
            }
            val onTertiaryContainer = when {
                theme.overrides(dev.perigee.api.ColorRole.TertiaryContainer) ->
                    theme.resolve(dev.perigee.api.ColorRole.TertiaryContainer, dev.perigee.api.ColorPart.Ink)
                theme.overrides(dev.perigee.api.ColorRole.Tertiary) ->
                    theme.resolve(dev.perigee.api.ColorRole.Tertiary, dev.perigee.api.ColorPart.Ink)
                else -> defaults.onTertiaryContainer
            }
            val outline = when {
                theme.overrides(dev.perigee.api.ColorRole.Outline) ->
                    theme.resolve(dev.perigee.api.ColorRole.Outline, dev.perigee.api.ColorPart.Fill)
                polarityFlipped ->
                    blendArgb(surface, onSurface, if (dark) 0.55f else 0.48f)
                else -> theme.palette.outline
            }
            val outlineVariant = when {
                theme.overrides(dev.perigee.api.ColorRole.OutlineVariant) ->
                    theme.resolve(dev.perigee.api.ColorRole.OutlineVariant, dev.perigee.api.ColorPart.Fill)
                theme.overrides(dev.perigee.api.ColorRole.Outline) ->
                    quieterLine(
                        outline,
                        theme.resolve(dev.perigee.api.ColorRole.Outline, dev.perigee.api.ColorPart.Ink),
                        surface,
                    )
                else -> argbWithAlpha(outline, 0.42f)
            }
            val onSurfaceVariant = when {
                theme.overrides(dev.perigee.api.ColorRole.SurfaceVariant) ->
                    theme.resolve(dev.perigee.api.ColorRole.SurfaceVariant, dev.perigee.api.ColorPart.Ink)
                else -> argbWithAlpha(onSurface, 0.72f)
            }
            return Material3ColorTokens(
                surface = surface,
                onSurface = onSurface,
                onSurfaceVariant = onSurfaceVariant,
                surfaceContainerLowest = surfaceContainerLowest,
                surfaceContainerLow = surfaceContainerLow,
                surfaceContainer = surfaceContainer,
                surfaceContainerHigh = surfaceContainerHigh,
                surfaceContainerHighest = surfaceContainerHighest,
                primary = primary,
                onPrimary = onPrimary,
                primaryContainer = primaryContainer,
                onPrimaryContainer = onPrimaryContainer,
                secondary = secondary,
                onSecondary = onPrimary,
                secondaryContainer = secondaryContainer,
                onSecondaryContainer = onSecondaryContainer,
                tertiary = defaults.tertiary,
                onTertiary = defaults.onTertiary,
                tertiaryContainer = tertiaryContainer,
                onTertiaryContainer = onTertiaryContainer,
                outline = outline,
                outlineVariant = outlineVariant,
                inverseSurface = onSurface,
                inverseOnSurface = surface,
                inversePrimary = deriveInversePrimary(primary, onSurface),
            )
        }
    }
}

/** Official Material 3 Expressive emphasized typography tokens (`TypographyTokens.kt`). */
object Material3TypographyScale {
    val DisplayLargeEmphasized = ViewTextRoleStyle(57f, 64f, 0f, 500)
    val DisplayMediumEmphasized = ViewTextRoleStyle(45f, 52f, 0f, 500)
    val DisplaySmallEmphasized = ViewTextRoleStyle(36f, 44f, 0f, 500)
    val HeadlineLargeEmphasized = ViewTextRoleStyle(32f, 40f, 0f, 500)
    val HeadlineMediumEmphasized = ViewTextRoleStyle(28f, 36f, 0f, 500)
    val HeadlineSmallEmphasized = ViewTextRoleStyle(24f, 32f, 0f, 500)
    val TitleLargeEmphasized = ViewTextRoleStyle(22f, 28f, 0f, 500)
    val TitleMediumEmphasized = ViewTextRoleStyle(16f, 24f, 0.15f, 700)
    val TitleSmallEmphasized = ViewTextRoleStyle(14f, 20f, 0.1f, 700)
    val BodyLargeEmphasized = ViewTextRoleStyle(16f, 24f, 0.15f, 500)
    val BodyMediumEmphasized = ViewTextRoleStyle(14f, 20f, 0.25f, 500)
    val BodySmallEmphasized = ViewTextRoleStyle(12f, 16f, 0.4f, 500)
    val LabelLargeEmphasized = ViewTextRoleStyle(14f, 20f, 0.1f, 700)
    val LabelMediumEmphasized = ViewTextRoleStyle(12f, 16f, 0.5f, 700)
    val LabelSmallEmphasized = ViewTextRoleStyle(11f, 16f, 0.5f, 700)
}

/**
 * Exact Material 3 Expressive `ButtonGroup` press-expansion layout (`ButtonGroup.kt`):
 * pressing item `i` widens it by up to `expandedRatio` (default `15%`) while compressing adjacent
 * neighbor(s) symmetrically so the total group width stays invariant.
 */
object Material3ButtonGroupLayout {
    const val EXPANDED_RATIO: Float = 0.15f

    fun computeWidths(
        count: Int,
        totalWidth: Float,
        gap: Float,
        pressedIndex: Int,
        pressProgress: Float,
        expandedRatio: Float = EXPANDED_RATIO,
    ): FloatArray {
        if (count <= 0) return FloatArray(0)
        val totalGap = gap * (count - 1).coerceAtLeast(0)
        val baseW = ((totalWidth - totalGap) / count.toFloat()).coerceAtLeast(1f)
        val widths = FloatArray(count) { baseW }
        if (count == 1 || pressedIndex !in 0 until count || pressProgress <= 0f) {
            return widths
        }
        val anim = pressProgress.coerceIn(0f, 1.35f)
        val maxNeighborShrink = (baseW * 0.22f).coerceAtLeast(0f)
        when (pressedIndex) {
            0 -> {
                val growth = (anim * min(expandedRatio * baseW, maxNeighborShrink)).coerceAtMost(widths[1] * 0.5f)
                widths[0] += growth
                widths[1] -= growth
            }
            count - 1 -> {
                val growth = (anim * min(expandedRatio * baseW, maxNeighborShrink)).coerceAtMost(widths[count - 2] * 0.5f)
                widths[count - 1] += growth
                widths[count - 2] -= growth
            }
            else -> {
                val half = (anim * min(expandedRatio * baseW * 0.5f, maxNeighborShrink)).coerceAtMost(widths[pressedIndex - 1] * 0.45f)
                widths[pressedIndex - 1] -= half
                widths[pressedIndex + 1] -= half
                widths[pressedIndex] += half * 2f
            }
        }
        return widths
    }
}

/**
 * Exact Material 3 Expressive wavy progress path generator (`WavyProgressIndicator.kt`):
 * - Linear determinate wavelength: `40dp`, indeterminate wavelength: `20dp`, amplitude: `3dp`
 * - Circular wavelength: `15dp` (snapped to integer loop cycles), amplitude: `1.6dp`
 * - Determinate amplitude switches to `0` at `progress <= 0.1f` or `>= 0.95f`, eased over 500ms.
 */
object Material3WavyPath {
    const val LINEAR_DETERMINATE_WAVELENGTH_DP: Float = 40f
    const val LINEAR_INDETERMINATE_WAVELENGTH_DP: Float = 20f
    const val LINEAR_AMPLITUDE_DP: Float = 3f
    const val CIRCULAR_WAVELENGTH_DP: Float = 15f
    const val CIRCULAR_AMPLITUDE_DP: Float = 1.6f
    const val STROKE_WIDTH_DP: Float = 4f
    const val GAP_DP: Float = 4f
    const val STOP_INDICATOR_DP: Float = 4f

    /** `MotionTokens.DurationLong2`: how long the amplitude takes to switch on or off. */
    const val AMPLITUDE_DURATION_MS: Long = 500L

    /**
     * `WavyProgressIndicatorDefaults.indicatorAmplitude`: flat at or below 10% and at or above
     * 95%, full wave between. The change is eased over [AMPLITUDE_DURATION_MS].
     */
    fun determinateAmplitudeFactor(progress: Float): Float =
        if (progress <= 0.1f || progress >= 0.95f) 0f else 1f

    fun buildLinearWave(
        startX: Float,
        endX: Float,
        centerY: Float,
        wavelengthPx: Float,
        amplitudePx: Float,
        phaseFraction: Float,
        outPath: Path,
    ) {
        outPath.reset()
        val length = endX - startX
        if (length <= 0.5f) return
        val wl = wavelengthPx.coerceAtLeast(4f)
        val steps = max(8, (length / (wl / 12f)).roundToInt()).coerceAtMost(240)
        val phaseRad = phaseFraction * 2.0 * PI
        for (i in 0..steps) {
            val x = startX + (length * i.toFloat() / steps.toFloat())
            val y = if (amplitudePx <= 0.05f) {
                centerY
            } else {
                centerY + (amplitudePx * sin((2.0 * PI * x / wl) - phaseRad)).toFloat()
            }
            if (i == 0) outPath.moveTo(x, y) else outPath.lineTo(x, y)
        }
    }

    fun buildCircularWave(
        centerX: Float,
        centerY: Float,
        baseRadius: Float,
        startAngleDeg: Float,
        sweepAngleDeg: Float,
        wavelengthPx: Float,
        amplitudePx: Float,
        phaseFraction: Float,
        outPath: Path,
    ) {
        outPath.reset()
        if (sweepAngleDeg <= 0.5f || baseRadius <= 1f) return
        val circumference = (2.0 * PI * baseRadius).toFloat()
        val cycles = max(4, (circumference / wavelengthPx.coerceAtLeast(4f)).roundToInt())
        val steps = max(16, (sweepAngleDeg / 3f).roundToInt()).coerceAtMost(180)
        val phaseRad = phaseFraction * 2.0 * PI
        for (i in 0..steps) {
            val angleDeg = startAngleDeg + sweepAngleDeg * (i.toFloat() / steps.toFloat())
            val angleRad = angleDeg * (PI / 180.0)
            val r = if (amplitudePx <= 0.05f) {
                baseRadius
            } else {
                baseRadius + (amplitudePx * sin(cycles * angleRad - phaseRad)).toFloat()
            }
            val x = centerX + (r * cos(angleRad)).toFloat()
            val y = centerY + (r * sin(angleRad)).toFloat()
            if (i == 0) outPath.moveTo(x, y) else outPath.lineTo(x, y)
        }
    }
}
