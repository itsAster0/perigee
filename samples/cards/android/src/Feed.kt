package dev.perigee.cards

import android.content.Context
import org.json.JSONArray

data class Card(val id: Int, val title: String, val body: String)

/** Result of one workload tick: what became visible plus the payload to send to the screen. */
data class FeedUpdate(val key: String, val value: Any, val input: Map<String, Any>)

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

    /** Full card snapshot for initial mount, bulk updates, and checks. */
    fun input(): Map<String, Any> = mapOf(
        "cards" to cards.map { cardMap(it) },
    )

    /**
     * Applies one update and returns what it makes visible along with the minimal payload:
     * incremental deltas for `edit` and `reorder` (1-based `from`/`to` indices), full list for `bulk`.
     */
    fun update(workload: String): FeedUpdate {
        tick++
        when (workload) {
            "edit" -> {
                val id = tick * 37 % original.size + 1
                val at = cards.indexOfFirst { it.id == id }
                val updated = cards[at].copy(body = "${original[id - 1].body} Update $tick.")
                cards[at] = updated
                return FeedUpdate(
                    key = "body",
                    value = updated.body,
                    input = mapOf("op" to "edit", "seq" to tick, "card" to cardMap(updated)),
                )
            }
            "reorder" -> {
                val from = cards.size
                cards.add(0, cards.removeAt(cards.lastIndex))
                return FeedUpdate(
                    key = "first",
                    value = cards[0].title,
                    input = mapOf("op" to "reorder", "seq" to tick, "from" to from, "to" to 1),
                )
            }
            "bulk" -> {
                for (i in cards.indices) {
                    cards[i] = cards[i].copy(body = "${original[cards[i].id - 1].body} Update $tick.")
                }
                return FeedUpdate("body", cards[0].body, input())
            }
        }
        return FeedUpdate("body", cards[0].body, input())
    }

    private fun cardMap(card: Card): Map<String, Any> =
        mapOf("id" to card.id, "title" to card.title, "body" to card.body)
}
