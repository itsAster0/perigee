package dev.perigee.compose

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.sp
import dev.perigee.api.ColorPair
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.Flow
import dev.perigee.api.TextRecipe
import dev.perigee.api.TextRequest
import dev.perigee.api.TextSpan
import dev.perigee.api.TextUnavailableException
import dev.perigee.api.TextWidth
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.builtins.look
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotEquals
import kotlin.test.assertSame

class TextRecipeTest {
    private val port = ComposeTextPort(noFonts)
    private fun environment(typefaces: List<Any> = listOf("a"), density: Density = Density(2f)) =
        port.environment(styles, density, typefaces, emptyMap())

    @Test
    fun role_decides_whatever_the_recipe_leaves_out() {
        val text = environment()
        assertEquals(styles.title.copy(textDirection = TextDirection.Content),
            textStyleFor(TextRecipe(TypeRole.Title), text))
        val own = textStyleFor(
            TextRecipe(TypeRole.Body, size = 30.0, weight = 700, tracking = 1.0, leading = 40.0, direction = Flow.Rtl),
            text,
        )
        assertEquals(listOf(30.sp, 40.sp, 1.sp), listOf(own.fontSize, own.lineHeight, own.letterSpacing))
        assertEquals(FontWeight.Bold, own.fontWeight)
        assertEquals(TextDirection.Rtl, own.textDirection)
        val large = textStyleFor(TextRecipe(TypeRole.Body, size = 30.0), text)
        assertEquals(TextUnit.Unspecified, large.lineHeight)
    }

    @Test
    fun measuring_ignores_colours_only() {
        val span = TextSpan("b", size = 20.0, weight = 700, italic = true, color = ColorValue.Literal(1, 2, 3, 4))
        val spans = listOf(TextSpan("a"), span)
        val measured = annotated(spans)
        val drawn = annotated(spans) { Color.Red }
        assertEquals(measured.text, drawn.text)
        assertEquals(drawn.spanStyles.map { it.copy(it.item.copy(color = Color.Unspecified)) }, measured.spanStyles)
    }

    @Test
    fun same_inputs_give_the_same_environment() {
        val first = environment()
        assertSame(first, environment())
        val loaded = environment(typefaces = listOf("b"))
        assertNotEquals(first.metrics.generation, loaded.metrics.generation)
        assertEquals(first.fontRevision + 1, loaded.fontRevision)
        val denser = environment(typefaces = listOf("b"), density = Density(3f))
        assertEquals(loaded.fontRevision, denser.fontRevision)
    }

    @Test
    fun forgotten_environment_is_reported() {
        val first = environment()
        repeat(20) { environment(density = Density(10f + it)) }
        val request = TextRequest(
            listOf(TextSpan("x")), TextRecipe(TypeRole.Body), false, null, 2.0, 1.0, 0, first.metrics.generation,
            "en", false, TextWidth.Max,
        )
        assertFailsWith<TextUnavailableException> { port.measure(request) }
    }

    private fun role(role: ColorRole, part: ColorPart = ColorPart.Fill) = ColorValue.Role(role, part)
    private fun solid(argb: Int) = ColorValue.Literal(argb, argb, argb, argb)

    @Test
    fun nearest_theme_wins_and_refers_outwards() {
        var host = palette
        val root = ThemeScope(null, emptyMap()) { host }
        val red = ColorPair(solid(0xffaa0000.toInt()), solid(-1))
        // Accent becomes what critical is around it, and critical what accent is around it.
        val swapped = mapOf(
            ColorRole.Accent to ColorPair(role(ColorRole.Critical), role(ColorRole.Critical, ColorPart.Ink)),
            ColorRole.Critical to ColorPair(role(ColorRole.Accent), role(ColorRole.Accent, ColorPart.Ink)),
        )
        assertEquals(palette.accent, root.resolve(role(ColorRole.Accent)))
        val outer = root.nested(listOf(mapOf(ColorRole.Critical to red)))
        assertEquals(Color(0xffaa0000), outer.resolve(role(ColorRole.Critical)))
        assertEquals(palette.accent, outer.resolve(role(ColorRole.Accent)))
        val inner = root.nested(listOf(mapOf(ColorRole.Critical to red), swapped))
        assertEquals(Color(0xffaa0000), inner.resolve(role(ColorRole.Accent)))
        assertEquals(palette.accent, inner.resolve(role(ColorRole.Critical)))
        host = palette.copy(accent = Color.Green)
        assertEquals(Color.Green, inner.resolve(role(ColorRole.Critical)), "follows the host")
    }

    @Test
    fun literal_follows_appearance_and_contrast() {
        val color = ColorValue.Literal(light = 1, dark = 2, lightContrast = 3, darkContrast = 4)
        val seen = listOf(false to false, true to false, false to true, true to true).map { (dark, high) ->
            ThemeScope(null, emptyMap()) { palette.copy(dark = dark, highContrast = high) }.resolve(color)
        }
        assertEquals(listOf(1, 2, 3, 4).map { Color(it) }, seen)
    }

    @Test
    fun button_takes_both_colours_from_one_place() {
        val root = ThemeScope(null, emptyMap()) { palette }
        val tonal = ButtonProps(variant = ButtonVariant.Tonal)
        assertEquals(palette.tonal to palette.tonalInk, look(tonal, root).run { fill to ink })
        val themed = root.nested(listOf(mapOf(ColorRole.Accent to ColorPair(solid(-2), solid(-3)))))
        assertEquals(Color(-2) to Color(-3), look(tonal, themed).run { fill to ink })
        val remove = look(ButtonProps(destructive = true), root)
        assertEquals(palette.critical to palette.criticalInk, remove.fill to remove.ink)
        assertFalse(themed.overrides(ColorRole.Critical))
    }
}
