package dev.perigee.push

import android.content.Context
import android.util.AtomicFile
import dev.perigee.notifications.Opening
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

data class PushMessage(
    val id: String, val title: String?, val body: String?, val data: Map<String, String>, val atMs: Long,
)

internal const val MAX_MESSAGES = 64
/** FCM allows 4 KiB for the data of a message. Only a forged one has more. */
private const val MAX_CHARS = 8192

internal fun Map<String, String>.isSane() = size <= 64 && entries.sumOf { it.key.length + it.value.length } <= MAX_CHARS

internal interface MessageStore {
    fun read(): List<PushMessage>
    fun write(messages: List<PushMessage>)
}

/** Orders arrivals, drains and wakes under one lock. The listener must only queue. */
internal class MessageLog(private val store: MessageStore) {
    private var listener: ((Int) -> Boolean)? = null

    /** When full, the oldest message makes room. Returns whether the listener of a [visible] app heard it. */
    @Synchronized fun add(message: PushMessage, visible: Boolean): Boolean {
        val messages = (store.read() + message).takeLast(MAX_MESSAGES)
        store.write(messages)
        return visible && listener?.invoke(messages.size) == true
    }

    /** Clears first. A failed write throws, so no message is ever handed out twice. */
    @Synchronized fun drain(): List<PushMessage> {
        val messages = store.read()
        if (messages.isNotEmpty()) store.write(emptyList())
        return messages
    }

    @Synchronized fun watch(listener: (Int) -> Boolean) {
        this.listener = listener
        val waiting = store.read().size
        if (waiting > 0) listener(waiting)
    }
}

/** Not in the preferences, which stay in memory and are part of backups. */
internal class SavedMessages(context: Context) : MessageStore {
    private val file = AtomicFile(File(context.noBackupFilesDir, "dev.perigee.push.json"))

    override fun read(): List<PushMessage> {
        if (!file.baseFile.exists()) return emptyList()
        return runCatching { decode(file.readFully().decodeToString()) }.getOrDefault(emptyList())
    }

    override fun write(messages: List<PushMessage>) {
        val out = file.startWrite()
        try {
            out.write(encode(messages).encodeToByteArray())
            file.finishWrite(out)
        } catch (error: Exception) {
            file.failWrite(out)
            throw error
        }
    }
}

internal fun encode(messages: List<PushMessage>): String = JSONArray(messages.map {
    JSONObject().put("id", it.id).put("title", it.title).put("body", it.body)
        .put("data", JSONObject(it.data)).put("at_ms", it.atMs)
}).toString()

internal fun decode(text: String): List<PushMessage> {
    val saved = JSONArray(text)
    return List(saved.length()) { at ->
        with(saved.getJSONObject(at)) {
            val data = getJSONObject("data")
            PushMessage(
                getString("id"), if (has("title")) getString("title") else null,
                if (has("body")) getString("body") else null,
                data.keys().asSequence().associateWith(data::getString), getLong("at_ms"),
            )
        }
    }
}

/** Reports a token once to each listener. */
internal class TokenLog {
    private var token: String? = null
    private var listener: ((String) -> Unit)? = null

    @Synchronized fun update(token: String) {
        if (token == this.token) return
        this.token = token
        listener?.invoke(token)
    }

    @Synchronized fun watch(listener: (String) -> Unit) {
        this.listener = listener
        token?.let(listener)
    }
}

/** Reads what Firebase adds to the intent of a notification that it showed itself. Null for any other intent. */
internal fun opening(extras: Map<String, String>, nowMs: Long): Opening? {
    val id = extras["google.message_id"] ?: extras["message_id"] ?: return null
    if (id.length !in 1..256) return null
    val data = extras.filterKeys {
        !it.startsWith("google.") && !it.startsWith("gcm.") && it !in setOf("from", "message_id", "message_type", "collapse_key")
    }
    if (!data.isSane()) return null
    val route = data["route"]?.takeIf { it.encodeToByteArray().size in 1..128 && it.none(Char::isISOControl) }
    return Opening(id, true, null, route, data - "route", nowMs)
}
