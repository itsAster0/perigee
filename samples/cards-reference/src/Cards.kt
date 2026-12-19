package dev.perigee.cards.reference

import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import org.json.JSONArray

@Immutable
data class Card(val id: Int, val title: String, val body: String)

fun loadCards(context: Context): List<Card> {
    val json = JSONArray(context.assets.open("cards.json").use { it.readBytes().decodeToString() })
    return List(json.length()) { i ->
        json.getJSONObject(i).let { Card(it.getInt("id"), it.getString("title"), it.getString("body")) }
    }
}

/** The screen's state and the workloads from docs/benchmarks.md. */
class CardsState(private val original: List<Card>) {
    val cards = mutableStateListOf<Card>().apply { addAll(original) }
    var count by mutableIntStateOf(0)
    var selected by mutableStateOf<Int?>(null)
    var dark by mutableStateOf(false)
    var fontScale by mutableStateOf(1f)
    private var tick = 0

    /** Applies one update and returns the probe key and value that show it on screen. */
    fun update(workload: String): Pair<String, Any> {
        tick++
        when (workload) {
            "edit" -> {
                val id = tick * 37 % original.size + 1
                val at = cards.indexOfFirst { it.id == id }
                cards[at] = cards[at].copy(body = "${original[id - 1].body} Update $tick.")
                return "body" to cards[at].body
            }
            "reorder" -> {
                cards.add(0, cards.removeAt(cards.lastIndex))
                return "first" to cards[0].id
            }
            "bulk" -> for (i in cards.indices) {
                cards[i] = cards[i].copy(body = "${original[cards[i].id - 1].body} Update $tick.")
            }
        }
        return "body" to cards[0].body
    }
}

private val Light: ColorScheme = lightColorScheme()
private val Dark: ColorScheme = darkColorScheme()

/** [drawn] hears what each draw pass put on screen, so a probe can time visible changes. */
@Composable
fun CardsScreen(state: CardsState, drawn: (String, Any?) -> Unit) {
    val base = LocalDensity.current
    MaterialTheme(colorScheme = if (state.dark) Dark else Light) {
        CompositionLocalProvider(LocalDensity provides Density(base.density, base.fontScale * state.fontScale)) {
            val dark = state.dark
            val scale = state.fontScale
            Column(
                Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)
                    .drawWithContent { drawContent(); drawn("palette", dark) }
                    .safeDrawingPadding().padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Header(state, drawn)
                Column(
                    Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    for (card in state.cards) key(card.id) { CardRow(card, scale, state, drawn) }
                }
            }
        }
    }
}

@Composable
private fun Header(state: CardsState, drawn: (String, Any?) -> Unit) {
    val count = state.count
    val selected = state.selected
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            if (selected == null) "Cards" else "Card $selected",
            Modifier.weight(1f).drawWithContent { drawContent(); drawn("selected", selected) },
            color = MaterialTheme.colorScheme.onSurface,
            style = MaterialTheme.typography.titleLarge,
        )
        Text(
            "Count: $count",
            Modifier.drawWithContent { drawContent(); drawn("count", count) },
            color = MaterialTheme.colorScheme.onSurface,
            style = MaterialTheme.typography.bodyMedium,
        )
        Button(onClick = { state.count++ }) { Text("Add") }
        Button(onClick = { state.selected = null }) { Text("Clear") }
    }
}

@Composable
private fun CardRow(card: Card, scale: Float, state: CardsState, drawn: (String, Any?) -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .onPlaced { if (it.positionInParent().y == 0f) drawn("first", card.id) }
            .clickable { state.selected = card.id }
            .drawWithContent { drawContent(); drawn("font", scale); drawn("body", card.body) }
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(card.title, color = MaterialTheme.colorScheme.onSurface, style = MaterialTheme.typography.titleMedium)
        Text(card.body, color = MaterialTheme.colorScheme.onSurface, style = MaterialTheme.typography.bodyMedium)
    }
}
