package dev.perigee.notifications

import org.json.JSONArray
import org.json.JSONObject

/** Without a [route], a press is stored as an [ActionEvent] and the app stays closed. */
data class NoticeAction(
    val id: String,
    val title: String,
    val route: String? = null,
    val params: Map<String, String> = emptyMap(),
    /** Takes the notification down once the press of an event button is stored. */
    val dismiss: Boolean = false,
)

/** Semantic colour span over [Notice.title] or [Notice.body] (`start`/`end` in UTF-16 code units). */
data class NoticeTone(
    val start: Int,
    val end: Int,
    val tone: String,
)

/** A bar from 0 to [max]. With [toMs] set, its position follows the clock whenever it is drawn. */
data class NoticeProgress(
    val value: Int? = null,
    val max: Int = 100,
    val indeterminate: Boolean = false,
    val fromMs: Long = 0,
    val toMs: Long = 0,
    val segments: List<Int> = emptyList(),
    val segmentTones: List<String> = emptyList(),
    val points: List<Int> = emptyList(),
    val pointTones: List<String> = emptyList(),
    val promoted: Boolean = false,
) {
    internal val timed get() = toMs > fromMs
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
    val titleTone: NoticeTone? = null,
    val bodyTone: NoticeTone? = null,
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
        (progress.promoted || progress.segments.isNotEmpty() || progress.points.isNotEmpty() ||
            progress.segmentTones.any { it.isNotEmpty() })
    return when {
        sdk >= 36 && marked -> NoticeStyle.Progress
        lines.isNotEmpty() -> NoticeStyle.Lines
        bigText != null -> NoticeStyle.BigText
        else -> NoticeStyle.Plain
    }
}

/** What the app keeps about a notification: enough to draw it later and to trust a tap on it. */
internal data class Row(
    val token: String, val notice: Notice, val target: String, val icon: Int,
    /** Set for a timed notification only. */
    val group: String = "",
) {
    /** Tells it apart on screen and in intents. An ID never contains a slash. */
    val key get() = if (group.isEmpty()) notice.id else "$group/${notice.id}"
}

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

private fun NoticeTone.toJson() = JSONObject().put("start", start).put("end", end).put("tone", tone)
private fun JSONObject.toTone() = NoticeTone(getInt("start"), getInt("end"), getString("tone"))

/** `put` skips a null value. */
internal fun Notice.toJson(): JSONObject {
    val bar = progress?.run {
        JSONObject().put("value", value).put("max", max).put("indeterminate", indeterminate)
            .put("from_ms", fromMs).put("to_ms", toMs).put("promoted", promoted)
            .put("segments", JSONArray(segments)).put("segment_tones", JSONArray(segmentTones))
            .put("points", JSONArray(points)).put("point_tones", JSONArray(pointTones))
    }
    val buttons = actions.map {
        JSONObject().put("id", it.id).put("title", it.title).put("route", it.route)
            .put("params", JSONObject(it.params)).put("dismiss", it.dismiss)
    }
    return JSONObject()
        .put("id", id).put("channel", channel).put("title", title).put("body", body)
        .put("title_tone", titleTone?.toJson()).put("body_tone", bodyTone?.toJson()).put("at_ms", atMs)
        .put("route", route).put("params", JSONObject(params)).put("big_text", bigText).put("lines", JSONArray(lines))
        .put("sub_text", subText).put("short_text", shortText).put("countdown_to_ms", countdownToMs)
        .put("ongoing", ongoing).put("only_alert_once", onlyAlertOnce).put("auto_cancel", autoCancel)
        .put("timeout_ms", timeoutMs).put("progress", bar).put("actions", JSONArray(buttons))
}

internal fun JSONObject.toNotice(): Notice {
    val bar = optJSONObject("progress")?.run {
        NoticeProgress(
            value = if (has("value")) getInt("value") else null,
            max = getInt("max"),
            indeterminate = getBoolean("indeterminate"),
            fromMs = getLong("from_ms"),
            toMs = getLong("to_ms"),
            segments = getJSONArray("segments").ints(),
            segmentTones = optJSONArray("segment_tones")?.strings().orEmpty(),
            points = getJSONArray("points").ints(),
            pointTones = optJSONArray("point_tones")?.strings().orEmpty(),
            promoted = getBoolean("promoted"),
        )
    }
    val buttons = getJSONArray("actions").objects().map {
        NoticeAction(it.getString("id"), it.getString("title"), it.text("route"), it.params(), it.optBoolean("dismiss"))
    }
    return Notice(
        id = getString("id"),
        channel = getString("channel"),
        title = getString("title"),
        body = getString("body"),
        titleTone = optJSONObject("title_tone")?.toTone(),
        bodyTone = optJSONObject("body_tone")?.toTone(),
        atMs = getLong("at_ms"),
        route = getString("route"),
        params = params(),
        bigText = text("big_text"),
        lines = getJSONArray("lines").strings(),
        subText = text("sub_text"),
        shortText = text("short_text"),
        countdownToMs = if (has("countdown_to_ms")) getLong("countdown_to_ms") else null,
        ongoing = getBoolean("ongoing"),
        onlyAlertOnce = getBoolean("only_alert_once"),
        autoCancel = getBoolean("auto_cancel"),
        timeoutMs = getLong("timeout_ms"),
        progress = bar,
        actions = buttons,
    )
}

internal fun Row.toJson(): JSONObject = notice.toJson().put("token", token).put("target", target).put("icon", icon)

internal fun JSONObject.toRow(group: String = "") =
    Row(getString("token"), toNotice(), getString("target"), getInt("icon"), group)

private fun FrameGroup.toJson(): JSONObject {
    val looks = frames.map {
        JSONObject().put("from_ms", it.fromMs).put("end_ms", it.endMs).put("notice", it.notice.toJson())
    }
    val last = drawn.values.map {
        JSONObject().put("from_ms", it.fromMs).put("since_ms", it.sinceMs).put("row", it.row.toJson())
    }
    return JSONObject().put("frames", JSONArray(looks)).put("redraw_every_ms", redrawEveryMs)
        .put("target", target).put("icon", icon).put("drawn", JSONArray(last))
}

private fun JSONObject.toGroup(name: String) = FrameGroup(
    getJSONArray("frames").objects().map {
        NoticeFrame(it.getLong("from_ms"), it.getLong("end_ms"), it.getJSONObject("notice").toNotice())
    },
    getLong("redraw_every_ms"), getString("target"), getString("icon"),
    getJSONArray("drawn").objects().map {
        Drawn(it.getLong("from_ms"), it.getLong("since_ms"), it.getJSONObject("row").toRow(name))
    }.associateBy { it.row.notice.id },
)

internal fun encodeGroups(groups: Map<String, FrameGroup>): String =
    JSONObject(groups.mapValues { it.value.toJson() }).toString()

internal fun decodeGroups(text: String): Map<String, FrameGroup> = with(JSONObject(text)) {
    keys().asSequence().associateWith { getJSONObject(it).toGroup(it) }
}
