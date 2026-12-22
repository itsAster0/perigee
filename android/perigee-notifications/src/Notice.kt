package dev.perigee.notifications

import org.json.JSONArray
import org.json.JSONObject

/** Without a [route], a press is stored as an [ActionEvent] and the app stays closed. */
data class NoticeAction(
    val id: String,
    val title: String,
    val route: String? = null,
    val params: Map<String, String> = emptyMap(),
)

/** A bar from 0 to [max]. With [toMs] set, its position follows the clock whenever it is drawn. */
data class NoticeProgress(
    val value: Int? = null,
    val max: Int = 100,
    val indeterminate: Boolean = false,
    val fromMs: Long = 0,
    val toMs: Long = 0,
    val segments: List<Int> = emptyList(),
    val points: List<Int> = emptyList(),
    val promoted: Boolean = false,
) {
    private val timed get() = toMs > fromMs
    internal val hasBar get() = timed || indeterminate || value != null

    fun valueAt(nowMs: Long): Int {
        if (!timed) return (value ?: 0).coerceIn(0, max)
        val part = (nowMs - fromMs).toDouble() / (toMs - fromMs)
        return (part.coerceIn(0.0, 1.0) * max).toInt()
    }
}

data class Notice(
    val id: String,
    val channel: String,
    val title: String,
    val body: String,
    val atMs: Long = 0,
    val route: String = "",
    val params: Map<String, String> = emptyMap(),
    val bigText: String? = null,
    val lines: List<String> = emptyList(),
    val subText: String? = null,
    val shortText: String? = null,
    val countdownToMs: Long? = null,
    val ongoing: Boolean = false,
    val onlyAlertOnce: Boolean = false,
    val autoCancel: Boolean = true,
    val timeoutMs: Long = 0,
    val progress: NoticeProgress? = null,
    val actions: List<NoticeAction> = emptyList(),
)

internal enum class NoticeStyle { Plain, BigText, Lines, Progress }

/** Android draws one style. Marks on the bar need the progress one, and promotion prefers it. */
internal fun Notice.style(sdk: Int): NoticeStyle {
    val marked = progress != null && progress.hasBar &&
        (progress.promoted || progress.segments.isNotEmpty() || progress.points.isNotEmpty())
    return when {
        sdk >= 36 && marked -> NoticeStyle.Progress
        lines.isNotEmpty() -> NoticeStyle.Lines
        bigText != null -> NoticeStyle.BigText
        else -> NoticeStyle.Plain
    }
}

/** What the app keeps about a notification: enough to draw it later and to trust a tap on it. */
internal data class Row(val token: String, val notice: Notice, val target: String, val icon: Int)

internal class Opened(val route: String, val params: Map<String, String>, val next: Row?)

private fun Notice.targets() = listOf(route, params, autoCancel, actions.map { Triple(it.id, it.route, it.params) })

/** Keeps the token while only the look changes, so an update can't void a tap that is on its way. */
internal fun tokenFor(old: Row?, next: Notice, fresh: () -> String): String =
    old?.takeIf { it.notice.targets() == next.targets() }?.token ?: fresh()

/** Accepts a token once. A notification that stays on screen continues with a new one. */
internal fun Row.open(token: String, action: String?, fresh: () -> String): Opened? {
    if (token.isEmpty() || token != this.token) return null
    val button = action?.let { id -> notice.actions.find { it.id == id } ?: return null }
    val route = (if (button == null) notice.route else button.route.orEmpty()).ifEmpty { return null }
    val next = if (notice.autoCancel) null else copy(token = fresh())
    return Opened(route, button?.params ?: notice.params, next)
}

private fun JSONArray.strings() = List(length(), ::getString)
private fun JSONArray.ints() = List(length(), ::getInt)
private fun JSONArray.objects() = List(length(), ::getJSONObject)
private fun JSONObject.text(name: String) = if (has(name)) getString(name) else null
internal fun JSONObject.params() = getJSONObject("params").let { all ->
    all.keys().asSequence().associateWith(all::getString)
}

/** `put` skips a null value. */
internal fun Row.encode(): String = with(notice) {
    val bar = progress?.run {
        JSONObject().put("value", value).put("max", max).put("indeterminate", indeterminate)
            .put("from_ms", fromMs).put("to_ms", toMs).put("promoted", promoted)
            .put("segments", JSONArray(segments)).put("points", JSONArray(points))
    }
    val buttons = actions.map {
        JSONObject().put("id", it.id).put("title", it.title).put("route", it.route).put("params", JSONObject(it.params))
    }
    JSONObject().put("token", token).put("target", target).put("icon", icon)
        .put("id", id).put("channel", channel).put("title", title).put("body", body).put("at_ms", atMs)
        .put("route", route).put("params", JSONObject(params)).put("big_text", bigText).put("lines", JSONArray(lines))
        .put("sub_text", subText).put("short_text", shortText).put("countdown_to_ms", countdownToMs)
        .put("ongoing", ongoing).put("only_alert_once", onlyAlertOnce).put("auto_cancel", autoCancel)
        .put("timeout_ms", timeoutMs).put("progress", bar).put("actions", JSONArray(buttons)).toString()
}

internal fun decodeRow(text: String): Row = with(JSONObject(text)) {
    val bar = optJSONObject("progress")?.run {
        NoticeProgress(if (has("value")) getInt("value") else null, getInt("max"), getBoolean("indeterminate"),
            getLong("from_ms"), getLong("to_ms"), getJSONArray("segments").ints(), getJSONArray("points").ints(),
            getBoolean("promoted"))
    }
    val buttons = getJSONArray("actions").objects().map {
        NoticeAction(it.getString("id"), it.getString("title"), it.text("route"), it.params())
    }
    val notice = Notice(getString("id"), getString("channel"), getString("title"), getString("body"), getLong("at_ms"),
        getString("route"), params(), text("big_text"), getJSONArray("lines").strings(), text("sub_text"),
        text("short_text"), if (has("countdown_to_ms")) getLong("countdown_to_ms") else null,
        getBoolean("ongoing"), getBoolean("only_alert_once"), getBoolean("auto_cancel"), getLong("timeout_ms"),
        bar, buttons)
    Row(getString("token"), notice, getString("target"), getInt("icon"))
}
