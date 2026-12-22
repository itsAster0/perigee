package dev.perigee.compose

import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.sp
import dev.perigee.api.ColorValue
import dev.perigee.api.Flow
import dev.perigee.api.TextRecipe
import dev.perigee.api.TextSpan
import dev.perigee.api.TypeRole
import androidx.compose.ui.graphics.Color

/** The final style for a text, without its colour. Whoever measures or draws gets it from here. */
fun textStyleFor(recipe: TextRecipe, text: TextEnvironment): TextStyle {
    val base = when (recipe.role) {
        TypeRole.Body -> text.styles.body
        TypeRole.Title -> text.styles.title
        TypeRole.Label -> text.styles.label
        TypeRole.Display -> text.styles.display
        TypeRole.Headline -> text.styles.headline
    }
    // A control that draws its label in its own type, such as a large button or app bar, keeps
    // the role's family and features but takes its size, line height, tracking and weight.
    val label = recipe.control?.let { text.metrics.controls[it]?.label }
    val role = if (label == null) {
        base
    } else {
        base.copy(
            fontSize = label.sizeSp.sp,
            lineHeight = label.lineHeightSp.sp,
            letterSpacing = label.trackingSp.sp,
            fontWeight = FontWeight(label.weight),
        )
    }
    return role.copy(
        fontSize = recipe.size.sp(role.fontSize),
        // A fixed line height or role tracking from the role would distort a custom size.
        lineHeight = recipe.leading.sp(if (recipe.size == null) role.lineHeight else TextUnit.Unspecified),
        letterSpacing = recipe.tracking.sp(if (recipe.size == null) role.letterSpacing else TextUnit.Unspecified),
        fontWeight = recipe.weight?.let(::FontWeight) ?: if (recipe.emphasized) {
            FontWeight(((role.fontWeight?.weight ?: 400) + 150).coerceIn(500, 800))
        } else {
            role.fontWeight
        },
        fontFeatureSettings = if (recipe.tabularNums) "tnum" else role.fontFeatureSettings,
        textDirection = when (recipe.direction) {
            Flow.Content -> TextDirection.Content
            Flow.Ltr -> TextDirection.Ltr
            Flow.Rtl -> TextDirection.Rtl
        },
    )
}

private fun Double?.sp(otherwise: TextUnit): TextUnit = this?.sp ?: otherwise

/** The text with its spans. [paint] is left out for measuring, because no colour changes a size. */
internal fun annotated(spans: List<TextSpan>, paint: ((ColorValue) -> Color)? = null): AnnotatedString {
    spans.singleOrNull()?.takeIf { it == TextSpan(it.text) }?.let { return AnnotatedString(it.text) }
    return buildAnnotatedString {
        for (span in spans) {
            val style = SpanStyle(
                color = span.color?.let { color -> paint?.invoke(color) } ?: Color.Unspecified,
                fontSize = span.size.sp(TextUnit.Unspecified),
                fontWeight = span.weight?.let(::FontWeight),
                fontStyle = if (span.italic) FontStyle.Italic else null,
            )
            withStyle(style) { append(span.text) }
        }
    }
}

/** Resolve a control's measurement recipe against the typography of this surface. */
@androidx.compose.runtime.Composable
fun textStyleFor(recipe: TextRecipe): TextStyle = textStyleFor(recipe, LocalTextEnvironment.current())
