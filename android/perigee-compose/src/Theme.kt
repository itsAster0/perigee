package dev.perigee.compose

import androidx.compose.material3.ColorScheme
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorScope
import dev.perigee.api.ColorValue

/** The host's colours at one moment. Surfaces keep them until the engine has answered to a change. */
@Immutable
data class HostPalette(
    val surface: Color,
    val surfaceInk: Color,
    val accent: Color,
    val accentInk: Color,
    val critical: Color,
    val criticalInk: Color,
    val tonal: Color,
    val tonalInk: Color,
    val criticalTonal: Color,
    val criticalTonalInk: Color,
    val outline: Color,
    val dark: Boolean,
    val highContrast: Boolean,
) {
    constructor(scheme: ColorScheme, dark: Boolean, highContrast: Boolean) : this(
        scheme.surface, scheme.onSurface, scheme.primary, scheme.onPrimary, scheme.error, scheme.onError,
        scheme.secondaryContainer, scheme.onSecondaryContainer, scheme.errorContainer, scheme.onErrorContainer,
        scheme.outline, dark, highContrast,
    )

    operator fun get(role: ColorRole, part: ColorPart): Color = when (role) {
        ColorRole.Surface -> if (part == ColorPart.Fill) surface else surfaceInk
        ColorRole.Accent -> if (part == ColorPart.Fill) accent else accentInk
        ColorRole.Critical -> if (part == ColorPart.Fill) critical else criticalInk
        ColorRole.Secondary -> if (part == ColorPart.Fill) tonal else tonalInk
        ColorRole.Tertiary -> if (part == ColorPart.Fill) {
            if (dark) Color(0xFF633B48) else Color(0xFFFFD8E4)
        } else {
            if (dark) Color(0xFFFFD8E4) else Color(0xFF633B48)
        }
        ColorRole.SurfaceLowest -> if (part == ColorPart.Fill) {
            if (dark) Color(0xFF0F0D13) else Color(0xFFFFFFFF)
        } else {
            surfaceInk
        }
        ColorRole.SurfaceLow -> if (part == ColorPart.Fill) {
            if (dark) Color(0xFF1D1B20) else Color(0xFFF7F2FA)
        } else {
            surfaceInk
        }
        ColorRole.SurfaceContainer -> if (part == ColorPart.Fill) {
            if (dark) Color(0xFF211F26) else Color(0xFFF3EDF7)
        } else {
            surfaceInk
        }
        ColorRole.SurfaceHigh -> if (part == ColorPart.Fill) {
            if (dark) Color(0xFF2B2930) else Color(0xFFECE6F0)
        } else {
            surfaceInk
        }
        ColorRole.SurfaceHighest -> if (part == ColorPart.Fill) {
            if (dark) Color(0xFF36343B) else Color(0xFFE6E0E9)
        } else {
            surfaceInk
        }
        ColorRole.Outline -> if (part == ColorPart.Fill) outline else outline.copy(alpha = 0.42f)
        ColorRole.AccentContainer -> if (part == ColorPart.Fill) tonal else tonalInk
        ColorRole.SecondaryContainer -> if (part == ColorPart.Fill) tonal else tonalInk
        ColorRole.TertiaryContainer -> if (part == ColorPart.Fill) {
            if (dark) Color(0xFF633B48) else Color(0xFFFFD8E4)
        } else {
            if (dark) Color(0xFFFFD8E4) else Color(0xFF633B48)
        }
        ColorRole.SurfaceVariant -> if (part == ColorPart.Fill) {
            if (dark) Color(0xFF49454F) else Color(0xFFE7E0EC)
        } else {
            surfaceInk.copy(alpha = 0.72f)
        }
        ColorRole.OutlineVariant -> if (part == ColorPart.Fill) outline.copy(alpha = 0.42f) else surfaceInk
    }
}

/** Looks a role up from the nearest theme outwards, and then in the host's palette. */
@Stable
class ThemeScope internal constructor(
    private val parent: ThemeScope?,
    private val overrides: ColorScope,
    private val host: () -> HostPalette,
) {
    /** Reading it while drawing means that a new palette only draws again. */
    val palette: HostPalette get() = host()

    fun resolve(color: ColorValue): Color = when (color) {
        is ColorValue.Literal -> with(palette) {
            Color(
                when {
                    dark -> if (highContrast) color.darkContrast else color.dark
                    else -> if (highContrast) color.lightContrast else color.light
                },
            )
        }
        is ColorValue.Role -> {
            val pair = overrides[color.role]
            // Inside an override a role means what it meant around the theme.
            if (pair != null && parent != null) parent.resolve(pair[color.part])
            else parent?.resolve(color) ?: palette[color.role, color.part]
        }
    }

    fun resolve(role: ColorRole, part: ColorPart): Color = resolve(ColorValue.Role(role, part))

    /** Some theme around here replaces it. */
    fun overrides(role: ColorRole): Boolean = role in overrides || parent?.overrides(role) == true

    internal fun nested(scopes: List<ColorScope>): ThemeScope =
        scopes.fold(this) { outer, scope -> ThemeScope(outer, scope, host) }
}

val LocalTheme = staticCompositionLocalOf<ThemeScope> { error("no Perigee surface around this") }
