package dev.perigee.spike.counter

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.material3.Button
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntRect

class Node(val id: Long, val kind: Int) {
    val props = mutableStateMapOf<Int, Any>()
    val children = mutableStateListOf<Node>()
    var rect by mutableStateOf(IntRect.Zero)
    var binding = 0
}

/** Applies batches on main. The engine already validated nothing here, so every ID is checked. */
class Tree {
    var root by mutableStateOf(Node(1, 1))
    var rev = 0L
    private var nodes = HashMap<Long, Node>().apply { put(1, root) }
    fun find(kind: Int) = nodes.values.filter { it.kind == kind }.sortedBy { it.id }

    fun apply(bytes: ByteArray) {
        val r = Reader(bytes)
        if (r.u16() != 1) throw WireException("protocol")
        val base = r.i64(); val next = r.i64(); val snapshot = r.u8() == 1
        if (!snapshot && base != rev) throw WireException("base $base, have $rev")
        if (snapshot) nodes = HashMap()
        fun node(id: Long) = nodes[id] ?: throw WireException("unknown node $id")
        repeat(r.i32()) {
            when (val op = r.u8()) {
                1 -> { val id = r.i64(); nodes[id] = Node(id, r.u16()) }
                2 -> {
                    val node = node(r.i64()); val format = r.u8()
                    val schema = SCHEMAS[node.kind] ?: throw WireException("unknown component ${node.kind}")
                    decodeProps(format, schema, Reader(r.bytes())) { id, v -> node.props[id] = v }
                }
                3 -> { val parent = node(r.i64()); val child = node(r.i64()); parent.children.add(r.i32(), child) }
                4 -> { val id = r.i64(); node(id); nodes.remove(id) }
                5 -> { val node = node(r.i64()); node.binding = r.i32() }
                6 -> {
                    val node = node(r.i64()); val x = r.i32(); val y = r.i32(); val w = r.i32(); val h = r.i32()
                    node.rect = IntRect(x, y, x + w, y + h)
                }
                else -> throw WireException("unknown op $op")
            }
        }
        r.end()
        if (snapshot) root = node(1)
        rev = next
    }
}

class Styles(val body: TextStyle, val title: TextStyle, val label: TextStyle) {
    operator fun get(role: Int) = when (role) { 1 -> title; 2 -> label; else -> body }
}

@Composable
fun styles() = MaterialTheme.typography.let { t ->
    // Direction follows the content on both sides, as docs/spikes/ios-measure.md requires.
    fun TextStyle.content() = copy(textDirection = TextDirection.Content)
    Styles(t.bodyLarge.content(), t.titleLarge.content(), t.labelLarge.content())
}

/** [drawn] hears each text as it is drawn; [wrong] hears any text whose native size differs. */
@Composable
fun Render(node: Node, styles: Styles, press: (Node) -> Unit, drawn: (Node, String) -> Unit, wrong: (String) -> Unit) {
    when (node.kind) {
        1 -> Layout({ for (child in node.children) key(child.id) { Render(child, styles, press, drawn, wrong) } }) { measurables, _ ->
            val placed = measurables.mapIndexed { i, m ->
                val r = node.children[i].rect
                m.measure(Constraints.fixed(r.width, r.height)) to r
            }
            layout(node.rect.width, node.rect.height) { for ((p, r) in placed) p.place(r.left, r.top) }
        }
        2 -> {
            val text = node.props[1] as? String ?: ""
            Text(text, Modifier.drawWithContent { drawContent(); drawn(node, text) }, style = styles[node.props[2] as? Int ?: 0],
                onTextLayout = { l ->
                    if (l.multiParagraph.height > node.rect.height + 1f || l.hasVisualOverflow) wrong("'$text' ${l.size} in ${node.rect}")
                })
        }
        // The engine owns the rectangle. Compose still widens the touch area while hit testing.
        3 -> CompositionLocalProvider(LocalMinimumInteractiveComponentSize provides Dp.Unspecified) {
            Button({ press(node) }, contentPadding = PaddingValues()) {
                Text(node.props[1] as? String ?: "", style = styles[2], maxLines = 1)
            }
        }
        else -> Box(Modifier)
    }
}
