package dev.perigee.notifications

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Bundle
import org.json.JSONArray
import org.json.JSONObject

/** One press of an event button. */
data class ActionEvent(val id: String, val action: String, val params: Map<String, String>, val atMs: Long)

internal interface EventStore {
    fun read(): List<ActionEvent>
    fun write(events: List<ActionEvent>): Boolean
}

/** Orders presses, drains and wakes under one lock. The listener must only queue. */
internal class EventLog {
    private var listener: ((Int) -> Unit)? = null

    /** When full, the oldest press makes room. Returns false if the press isn't stored. */
    @Synchronized fun press(store: EventStore, event: ActionEvent): Boolean {
        val events = (store.read() + event).takeLast(MAX_EVENTS)
        val stored = store.write(events)
        listener?.invoke(events.size)
        return stored
    }

    /** Clears first. A failed write returns nothing, so no press is ever handed out twice. */
    @Synchronized fun drain(store: EventStore): List<ActionEvent> {
        val events = store.read()
        if (events.isNotEmpty()) check(store.write(emptyList()))
        return events
    }

    @Synchronized fun watch(store: EventStore, listener: (Int) -> Unit) {
        this.listener = listener
        listener(store.read().size)
    }
}

internal const val MAX_EVENTS = 64
internal val eventLog = EventLog()

internal class SavedEvents(context: Context) : EventStore {
    private val prefs = context.getSharedPreferences(PREFIX + "events", Context.MODE_PRIVATE)

    override fun read(): List<ActionEvent> = runCatching {
        val saved = JSONArray(prefs.getString("events", null) ?: return emptyList())
        List(saved.length()) { at ->
            with(saved.getJSONObject(at)) {
                ActionEvent(getString("id"), getString("action"), params(), getLong("at_ms"))
            }
        }
    }.getOrDefault(emptyList())

    override fun write(events: List<ActionEvent>): Boolean {
        val rows = events.map {
            JSONObject().put("id", it.id).put("action", it.action)
                .put("params", JSONObject(it.params)).put("at_ms", it.atMs)
        }
        return prefs.edit().putString("events", JSONArray(rows).toString()).commit()
    }
}

internal fun Map<String, String>.toBundle() = Bundle().also { forEach(it::putString) }

/** Stores the press of an event button and may dismiss its notification. It starts no activity or engine. */
class PerigeeNotificationActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != PREFIX + "event") return
        val key = intent.data?.schemeSpecificPart ?: return
        // A press on a frame names the frame, not its group.
        val id = key.substringAfterLast('/')
        val action = intent.data?.fragment ?: return
        val extras = intent.getBundleExtra("params") ?: Bundle()
        val params = extras.keySet().associateWith { extras.getString(it).orEmpty() }
        // The process may end after this returns, so the write is synchronous.
        val now = System.currentTimeMillis()
        val stored = eventLog.press(SavedEvents(context), ActionEvent(id, action, params, now))
        // A press that got lost can be repeated only while the notification is there.
        if (stored && intent.getBooleanExtra("dismiss", false)) context.dismiss(key, now)
    }
}
