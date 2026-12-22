package dev.perigee.dnd

import android.app.Activity
import android.app.AlarmManager
import android.app.AutomaticZenRule
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.service.notification.Condition

private const val PREFIX = "dev.perigee.dnd."
private const val BOUNDARY = PREFIX + "boundary"
private val lock = Any()

data class DndStatus(val supported: Boolean, val granted: Boolean)

/** One app-owned rule. Android opens `target` when the user taps the rule in the settings. */
class AndroidDnd(context: Context, private val target: Class<out Activity>) {
    private val app = context.applicationContext

    /** Android 9 can't switch a rule from outside a bound service, so it counts as unsupported. */
    fun status() = DndStatus(SUPPORTED, AndroidDndSystem(app, null).granted)

    fun openAccessSettings(): Boolean = try {
        app.startActivity(Intent(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        true
    } catch (_: ActivityNotFoundException) {
        false
    }

    /** False without access, which the user can withdraw at any time. */
    fun setRule(schedule: DndSchedule): Boolean = change { it.set(schedule, System.currentTimeMillis()) }

    fun removeRule(): Boolean = change { it.remove() }

    private fun change(action: (DndRule) -> Boolean): Boolean = synchronized(lock) {
        try {
            action(DndRule(AndroidDndSystem(app, target), SavedDnd(app)))
        } catch (_: SecurityException) {
            false
        }
    }
}

/** Declare it in the manifest. It works from the stored schedule and starts no engine. */
class PerigeeDndReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action !in ACTIONS) return
        val app = context.applicationContext
        synchronized(lock) {
            try {
                DndRule(AndroidDndSystem(app, null), SavedDnd(app)).refresh(System.currentTimeMillis())
            } catch (_: RuntimeException) {
                // Access can end between two calls, and the next change tries again.
            }
        }
    }

    private companion object {
        val ACTIONS = setOf(BOUNDARY, Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED,
            Intent.ACTION_TIME_CHANGED, Intent.ACTION_TIMEZONE_CHANGED)
    }
}

private val SUPPORTED = Build.VERSION.SDK_INT >= 29

private class SavedDnd(context: Context) : DndStore {
    private val prefs = context.getSharedPreferences(PREFIX + "rule", Context.MODE_PRIVATE)

    override fun read() = Saved(prefs.getString("id", null), prefs.getString("schedule", null)?.let(::decodeSchedule))

    /** `putString` removes the key for a null value. */
    override fun write(saved: Saved) =
        prefs.edit().putString("id", saved.ruleId).putString("schedule", saved.schedule?.encode()).commit()
}

/** Only `add` needs the target. */
private class AndroidDndSystem(private val app: Context, private val target: Class<out Activity>?) : DndSystem {
    private val manager = app.getSystemService(NotificationManager::class.java)!!
    private val condition: Uri = Condition.newId(app).appendPath("perigee").build()

    override val granted get() = SUPPORTED && manager.isNotificationPolicyAccessGranted

    override fun enabled(id: String) = manager.getAutomaticZenRule(id)?.isEnabled

    override fun add(schedule: DndSchedule): String? {
        val settings = ComponentName(app, checkNotNull(target))
        val filter = NotificationManager.INTERRUPTION_FILTER_PRIORITY
        val rule = if (Build.VERSION.SDK_INT >= 35) Api35.rule(schedule, condition, settings, filter)
            else AutomaticZenRule(schedule.name, null, settings, condition, null, filter, true)
        return manager.addAutomaticZenRule(rule)
    }

    /** Starts from the current rule, so the user's own changes to it stay. */
    override fun update(id: String, schedule: DndSchedule, enabled: Boolean): Boolean {
        val rule = manager.getAutomaticZenRule(id) ?: return false
        val described = Build.VERSION.SDK_INT < 35 || Api35.describes(rule, schedule)
        // Android may switch a rule off for a moment when it is written.
        if (described && rule.name == schedule.name && rule.isEnabled == enabled) return true
        rule.name = schedule.name
        rule.isEnabled = enabled
        return manager.updateAutomaticZenRule(id, if (described) rule else Api35.describe(rule, schedule))
    }

    override fun remove(id: String) { manager.removeAutomaticZenRule(id) }

    override fun setState(id: String, active: Boolean, label: String?) {
        val state = if (active) Condition.STATE_TRUE else Condition.STATE_FALSE
        manager.setAutomaticZenRuleState(id, if (Build.VERSION.SDK_INT >= 35) Api35.condition(condition, label.orEmpty(), state)
            else Condition(condition, label.orEmpty(), state))
    }

    /** Exact only where the app already may. Otherwise Android can be some minutes late. */
    override fun arm(atMs: Long?) {
        val alarms = app.getSystemService(AlarmManager::class.java)!!
        val pending = PendingIntent.getBroadcast(app, 0, Intent(app, PerigeeDndReceiver::class.java).setAction(BOUNDARY),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        when {
            atMs == null -> alarms.cancel(pending)
            Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms() ->
                alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, pending)
            else -> alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, pending)
        }
    }
}

/** Kept apart so that older versions never load these calls. */
private object Api35 {
    fun rule(schedule: DndSchedule, condition: Uri, settings: ComponentName, filter: Int): AutomaticZenRule =
        AutomaticZenRule.Builder(schedule.name, condition)
            .setType(AutomaticZenRule.TYPE_SCHEDULE_TIME)
            .setTriggerDescription(schedule.triggerDescription)
            .setConfigurationActivity(settings)
            .setInterruptionFilter(filter)
            .build()

    fun describes(rule: AutomaticZenRule, schedule: DndSchedule) =
        rule.triggerDescription.orEmpty() == schedule.triggerDescription

    fun describe(rule: AutomaticZenRule, schedule: DndSchedule): AutomaticZenRule =
        AutomaticZenRule.Builder(rule).setTriggerDescription(schedule.triggerDescription).build()

    fun condition(id: Uri, summary: String, state: Int) = Condition(id, summary, state, Condition.SOURCE_SCHEDULE)
}
