package dev.perigee.calendar

import android.Manifest.permission.READ_CALENDAR
import android.Manifest.permission.WRITE_CALENDAR
import android.app.Activity
import android.content.ContentProviderOperation
import android.content.ContentUris
import android.content.ContentValues
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.CalendarContract
import android.provider.CalendarContract.Calendars
import android.provider.CalendarContract.Events
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

private const val PREFIX = "dev.perigee.calendar."
private val PERMISSIONS = arrayOf(READ_CALENDAR, WRITE_CALENDAR)
private val lock = Any()

/** One local calendar that belongs to this app. The user can hide it but not edit its events. */
class AndroidCalendar(context: Context, private val currentActivity: () -> Activity?) {
    private val app = context.applicationContext
    private val prefs = app.getSharedPreferences(PREFIX + "access", Context.MODE_PRIVATE)
    private val prompt = AtomicReference<CountDownLatch?>()

    private val granted get() = PERMISSIONS.all { app.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }

    /** Android doesn't tell a refusal from a question that was never asked, so the app remembers. */
    fun status(): String = when {
        granted -> "granted"
        prefs.getBoolean("asked", false) -> "denied"
        else -> "undetermined"
    }

    fun request(): String {
        if (!granted) {
            val activity = checkNotNull(currentActivity())
            val done = CountDownLatch(1)
            check(prompt.compareAndSet(null, done))
            try {
                activity.runOnUiThread {
                    if (prompt.get() === done && !activity.isFinishing && !activity.isDestroyed) {
                        runCatching { activity.requestPermissions(PERMISSIONS, REQUEST) }.onFailure { done.countDown() }
                    } else done.countDown()
                }
                check(done.await(30, TimeUnit.SECONDS))
            } finally {
                prompt.compareAndSet(done, null)
            }
        }
        return if (granted) "granted" else "denied"
    }

    fun permissionResult(code: Int) {
        if (code != REQUEST) return
        prefs.edit().putBoolean("asked", true).apply()
        prompt.get()?.countDown()
    }

    /** Fails without access. After a failure partway, the next sync writes the rest. */
    fun sync(schedule: CalendarSchedule): CalendarChanges = synchronized(lock) { LocalCalendar(app).sync(schedule) }

    /** Fails without access. */
    fun remove(): Boolean = synchronized(lock) { LocalCalendar(app).remove() }

    companion object { const val REQUEST = 29402 }
}

/**
 * Acts as the sync adapter of a local account named after the package. Android lets only a sync
 * adapter write to a read-only calendar. Every URI names the account, and every selection names
 * either the account or the calendar found under it.
 */
private class LocalCalendar(app: Context) : CalendarSystem {
    private val owner = app.packageName
    private val resolver = app.contentResolver
    private val calendars = Calendars.CONTENT_URI.owned()
    private val events = Events.CONTENT_URI.owned()

    private fun Uri.owned(): Uri = buildUpon()
        .appendQueryParameter(CalendarContract.CALLER_IS_SYNCADAPTER, "true")
        .appendQueryParameter(Calendars.ACCOUNT_NAME, owner)
        .appendQueryParameter(Calendars.ACCOUNT_TYPE, CalendarContract.ACCOUNT_TYPE_LOCAL)
        .build()

    private val mine = "${Calendars.ACCOUNT_TYPE}=? AND ${Calendars.ACCOUNT_NAME}=?"
    private val me = arrayOf(CalendarContract.ACCOUNT_TYPE_LOCAL, owner)

    override fun find(): StoredCalendar? {
        val columns = arrayOf(Calendars._ID, Calendars.CALENDAR_DISPLAY_NAME, Calendars.CALENDAR_COLOR,
            Calendars.CALENDAR_TIME_ZONE)
        return checkNotNull(resolver.query(calendars, columns, mine, me, Calendars._ID)).use {
            if (!it.moveToFirst()) null
            else StoredCalendar(it.getLong(0), CalendarLook(it.getString(1).orEmpty(), it.getInt(2), it.getString(3).orEmpty()))
        }
    }

    private fun CalendarLook.values() = ContentValues().apply {
        put(Calendars.CALENDAR_DISPLAY_NAME, name)
        put(Calendars.CALENDAR_COLOR, color)
        put(Calendars.CALENDAR_TIME_ZONE, timeZone)
    }

    override fun create(look: CalendarLook): Long {
        val values = look.values().apply {
            put(Calendars.ACCOUNT_NAME, owner)
            put(Calendars.ACCOUNT_TYPE, CalendarContract.ACCOUNT_TYPE_LOCAL)
            put(Calendars.OWNER_ACCOUNT, owner)
            put(Calendars.NAME, owner)
            put(Calendars.CALENDAR_ACCESS_LEVEL, Calendars.CAL_ACCESS_READ)
            put(Calendars.VISIBLE, 1)
            put(Calendars.SYNC_EVENTS, 1)
        }
        return ContentUris.parseId(checkNotNull(resolver.insert(calendars, values)))
    }

    /** Leaves the visibility alone, because that is the user's choice. */
    override fun describe(id: Long, look: CalendarLook) {
        check(resolver.update(ContentUris.withAppendedId(calendars, id), look.values(), null, null) == 1)
    }

    override fun events(id: Long, fromMs: Long): List<StoredEvent> {
        val columns = arrayOf(Events._ID, Events.DTEND, Events._SYNC_ID, Events.DELETED, Events.TITLE, Events.DTSTART,
            Events.ALL_DAY, Events.EVENT_LOCATION, Events.DESCRIPTION, Events.EVENT_TIMEZONE)
        val selection = "${Events.CALENDAR_ID}=? AND ${Events.DTEND}>=?"
        val rows = resolver.query(events, columns, selection, arrayOf("$id", "$fromMs"), Events._ID)
        return checkNotNull(rows).use {
            buildList {
                while (it.moveToNext()) {
                    // Another app can mark an event as deleted. It then counts as unknown and is replaced.
                    val key = it.getString(2)?.takeIf { _ -> it.getInt(3) == 0 }
                    val row = key?.let { known ->
                        EventRow(CalendarEvent(known, it.getString(4).orEmpty(), it.getLong(5), it.getLong(1),
                            it.getInt(6) != 0, it.getString(7), it.getString(8)), it.getString(9).orEmpty())
                    }
                    add(StoredEvent(it.getLong(0), it.getLong(1), key, row))
                }
            }
        }
    }

    private fun EventRow.values() = ContentValues().apply {
        put(Events._SYNC_ID, event.key)
        put(Events.TITLE, event.title)
        put(Events.DTSTART, event.startMs)
        put(Events.DTEND, event.endMs)
        put(Events.ALL_DAY, if (event.allDay) 1 else 0)
        put(Events.EVENT_TIMEZONE, timeZone)
        put(Events.EVENT_LOCATION, event.location)
        put(Events.DESCRIPTION, event.description)
    }

    override fun apply(id: Long, changes: List<Change>) {
        val one = "${Events._ID}=? AND ${Events.CALENDAR_ID}=?"
        // A call to another process holds 1 MB, shared by the whole app.
        for (batch in changes.batches(100, 64 * 1024, Change::size)) {
            val operations = batch.mapTo(ArrayList()) { change ->
                when (change) {
                    is Change.Insert -> ContentProviderOperation.newInsert(events)
                        .withValues(change.row.values().apply { put(Events.CALENDAR_ID, id) })
                    is Change.Update -> ContentProviderOperation.newUpdate(events)
                        .withValues(change.row.values()).withSelection(one, arrayOf("${change.id}", "$id"))
                    is Change.Delete -> ContentProviderOperation.newDelete(events)
                        .withSelection(one, arrayOf("${change.id}", "$id"))
                }.build()
            }
            resolver.applyBatch(CalendarContract.AUTHORITY, operations)
        }
    }

    /** Android deletes the events along with their calendar. */
    override fun remove() = resolver.delete(calendars, mine, me) > 0
}

private fun Change.size(): Int = when (this) {
    is Change.Insert -> row.size()
    is Change.Update -> row.size()
    is Change.Delete -> 0
}

private fun EventRow.size() = with(event) {
    key.length + title.length + (location?.length ?: 0) + (description?.length ?: 0)
}
