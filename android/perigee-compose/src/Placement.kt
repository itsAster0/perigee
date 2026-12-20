package dev.perigee.compose

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.MeasurePolicy
import androidx.compose.ui.layout.layoutId
import androidx.compose.ui.unit.Constraints

/** Puts the children of a component exactly where the engine wants them. */
@Composable
fun Children(node: NodeScope<*>, modifier: Modifier = Modifier) {
    Placed(node.node.look.children, modifier)
}

@Composable
internal fun Placed(children: List<Node>, modifier: Modifier) {
    Layout(
        content = { for (child in children) key(child.id) { Draw(child) } },
        modifier = modifier,
        measurePolicy = AtEngineRects,
    )
}

/** Reads each place while measuring, so a batch that only moves things composes nothing. */
private val AtEngineRects = MeasurePolicy { measurables, constraints ->
    val placed = measurables.map { measurable ->
        val rect = (measurable.layoutId as Node).place.rect
        measurable.measure(exactly(rect.width, rect.height)) to rect
    }
    layout(constraints.maxWidth, constraints.maxHeight) {
        // The one place where right-to-left is mirrored.
        for ((placeable, rect) in placed) placeable.placeRelative(rect.x, rect.y)
    }
}

/** Constraints can't hold every size, and a long list is taller than they allow. */
internal fun exactly(width: Int, height: Int) = Constraints.fitPrioritizingWidth(width, width, height, height)

@Composable
internal fun Draw(node: Node) {
    val shared = node.look.shared
    if (shared.scopes.isEmpty()) {
        Themed(node)
    } else {
        val outer = LocalTheme.current
        val theme = remember(outer, shared.scopes) { outer.nested(shared.scopes) }
        CompositionLocalProvider(LocalTheme provides theme) { Themed(node) }
    }
}

@Composable
private fun Themed(node: Node) {
    @Suppress("UNCHECKED_CAST")
    val binding = node.binding as ComponentBinding<Any>
    binding.Render(node.scope, Modifier.layoutId(node).shared(node.look.shared, LocalTheme.current))
}
