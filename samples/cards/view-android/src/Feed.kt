package dev.perigee.cards.view

import android.content.Context
import dev.perigee.view.Material3ViewPlugin
import dev.perigee.view.RetroViewPlugin
import dev.perigee.view.ViewBuiltinsPlugin
import dev.perigee.view.ViewPlatformRegistry
import org.json.JSONArray
import kotlin.math.min
import kotlin.math.roundToInt

data class Card(val id: Int, val title: String, val body: String)

/** Result of one workload tick: what became visible plus the payload to send to the screen. */
data class FeedUpdate(val key: String, val value: Any, val input: Map<String, Any>)

fun loadCards(context: Context): List<Card> {
    val json = JSONArray(context.assets.open("cards.json").use { it.readBytes().decodeToString() })
    return List(json.length()) { i ->
        json.getJSONObject(i).let { Card(it.getInt("id"), it.getString("title"), it.getString("body")) }
    }
}

/** The host's 200-card data and the workloads from docs/benchmarks.md. */
class Feed(private val original: List<Card>) {
    private val cards = original.toMutableList()
    private var tick = 0

    val size: Int get() = cards.size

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

/** Builds the Cards View-renderer registry with built-in, Material 3, and retro pluggable designs. */
fun createCardsViewRegistry(design: String? = ViewBuiltinsPlugin.DESIGN): ViewPlatformRegistry =
    ViewPlatformRegistry(
        plugins = listOf(ViewBuiltinsPlugin(), Material3ViewPlugin(), RetroViewPlugin()),
        design = design,
    )

/** Snapshot of one live Android View node extracted for accessibility auditing. */
data class ViewA11yAuditNode(
    val label: String?,
    val isHeading: Boolean,
    val isClickable: Boolean,
    val widthDp: Float,
    val heightDp: Float,
)

/** Diagnostic counters from [dev.perigee.view.ViewTextPort] captured during an audit. */
data class ViewTextPortStats(
    val measureCalls: Long = 0L,
    val cacheHits: Long = 0L,
    val drawReuses: Long = 0L,
)

/** Summary of an accessibility and text-cache pass over a live [dev.perigee.view.PerigeeViewSurface]. */
data class ViewA11yAuditReport(
    val headingCount: Int,
    val labeledCount: Int,
    val clickableCount: Int,
    val unlabeledInteractiveCount: Int,
    val undersizedInteractiveCount: Int,
    val minInteractiveDp: Float,
    val textStats: ViewTextPortStats = ViewTextPortStats(),
) {
    val passed: Boolean
        get() = headingCount > 0 && unlabeledInteractiveCount == 0 && undersizedInteractiveCount == 0

    fun formatLog(): String {
        val minDp = if (clickableCount == 0) 0 else minInteractiveDp.roundToInt()
        return "VIEW_AUDIT: headings=$headingCount labeled=$labeledCount clickable=$clickableCount " +
            "unlabeled=$unlabeledInteractiveCount undersized=$undersizedInteractiveCount " +
            "min_dp=$minDp draw_reuses=${textStats.drawReuses} pass=$passed " +
            "measure_calls=${textStats.measureCalls} cache_hits=${textStats.cacheHits}"
    }
}

/** Evaluates TalkBack accessibility invariants (headings, labels, and >= 48dp touch targets). */
fun evaluateViewA11yAudit(
    nodes: List<ViewA11yAuditNode>,
    textStats: ViewTextPortStats = ViewTextPortStats(),
    minTouchDp: Float = 48f,
): ViewA11yAuditReport {
    var headings = 0
    var labeled = 0
    var clickable = 0
    var unlabeledInteractive = 0
    var undersizedInteractive = 0
    var minInteractive = Float.POSITIVE_INFINITY

    for (node in nodes) {
        if (node.isHeading) headings += 1
        val hasLabel = !node.label.isNullOrBlank()
        if (hasLabel) labeled += 1
        if (node.isClickable) {
            clickable += 1
            if (!hasLabel) unlabeledInteractive += 1
            val dim = min(node.widthDp, node.heightDp)
            if (dim < minInteractive) minInteractive = dim
            if (dim + 0.5f < minTouchDp) undersizedInteractive += 1
        }
    }

    return ViewA11yAuditReport(
        headingCount = headings,
        labeledCount = labeled,
        clickableCount = clickable,
        unlabeledInteractiveCount = unlabeledInteractive,
        undersizedInteractiveCount = undersizedInteractive,
        minInteractiveDp = if (clickable == 0) 0f else minInteractive,
        textStats = textStats,
    )
}
