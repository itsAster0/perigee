package dev.perigee.cards

import android.content.Context
import org.json.JSONArray

data class Card(val id: Int, val title: String, val body: String)

fun loadCards(context: Context): List<Card> {
    val json = JSONArray(context.assets.open("cards.json").use { it.readBytes().decodeToString() })
    return List(json.length()) { i ->
        json.getJSONObject(i).let { Card(it.getInt("id"), it.getString("title"), it.getString("body")) }
    }
}

/** The host's data and the workloads from docs/benchmarks.md. */
class Feed(private val original: List<Card>) {
    private val cards = original.toMutableList()
    private var tick = 0

    /** What the screen gets to see. */
    fun input(): Map<String, Any> = mapOf(
        "cards" to cards.map { mapOf("id" to it.id, "title" to it.title, "body" to it.body) },
    )

    /** Applies one update and returns what it makes visible. */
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
                return "first" to cards[0].title
            }
            "bulk" -> for (i in cards.indices) {
                cards[i] = cards[i].copy(body = "${original[cards[i].id - 1].body} Update $tick.")
            }
        }
        return "body" to cards[0].body
    }
}
