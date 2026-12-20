package dev.perigee.compose

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.MeasurePolicy
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.layoutId
import androidx.compose.ui.unit.Constraints

/** Puts the children of a component exactly where the engine wants them. */
@Composable
fun Children(node: NodeScope<*>, modifier: Modifier = Modifier) {
    Placed(node.node.look.children, modifier)
}

/**
 * Renders a single child [NodeScope] at its engine-resolved pixel constraints, preserving its
 * shared decorations and nested theme overrides.
 */
@Composable
fun RenderChild(child: NodeScope<*>, modifier: Modifier = Modifier) {
    val sized = modifier.layout { measurable, _ ->
        val rect = child.rect
        val placeable = measurable.measure(exactly(rect.width, rect.height))
        layout(placeable.width, placeable.height) { placeable.placeRelative(0, 0) }
    }
    Draw(child.node, sized)
}

@Composable
internal fun Placed(children: List<Node>, modifier: Modifier, revision: (() -> Long)? = null) {
    val policy = if (revision == null) {
        AtEngineRects
    } else {
        remember(revision) {
            MeasurePolicy { measurables, constraints ->
                traceSection("perigee.compose:${revision()}") {
                    AtEngineRects.run { measure(measurables, constraints) }
                }
            }
        }
    }
    Layout(
        content = { for (child in children) key(child.id) { Draw(child) } },
        modifier = modifier,
        measurePolicy = policy,
    )
}

/** Reads each place while measuring, so a batch that only moves things composes nothing. */
private val AtEngineRects = MeasurePolicy { measurables, constraints ->
    val placed = measurables.map { measurable ->
        val rect = (measurable.layoutId as NodeScope<*>).rect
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
internal fun Draw(node: Node, modifier: Modifier = Modifier) {
    val shared = node.look.shared
    if (shared.scopes.isEmpty()) {
        Themed(node, modifier)
    } else {
        val outer = LocalTheme.current
        val theme = remember(outer, shared.scopes) { outer.nested(shared.scopes) }
        CompositionLocalProvider(LocalTheme provides theme) { Themed(node, modifier) }
    }
}

@Composable
private fun Themed(node: Node, modifier: Modifier) {
    @Suppress("UNCHECKED_CAST")
    val binding = node.binding as ComponentBinding<Any>
    binding.Render(node.scope, modifier.layoutId(node.scope).shared(node.look.shared, LocalTheme.current))
}
