package dev.perigee.push

import android.app.Activity
import android.app.Application
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.util.Log
import com.google.android.gms.tasks.Tasks
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import dev.perigee.api.EventDispatchResult
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.notifications.AndroidNotifications
import dev.perigee.notifications.openRoute
import java.util.concurrent.ExecutionException
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/**
 * Push messages over Firebase. Without a Firebase configuration in the app there is no token and no
 * message, and nothing fails. [wake] starts the app's push job, for a message that arrives while no
 * visible app listens. Install once from Application.onCreate, since a message can start the process.
 */
class AndroidPush(private val app: Application, private val wake: () -> Unit) {
    private val tokens = TokenLog()
    private val messages = MessageLog(SavedMessages(app))
    private val opened = app.getSharedPreferences("dev.perigee.push", Context.MODE_PRIVATE)
    @Volatile private var started = 0

    fun install() {
        check(installed == null)
        installed = this
        app.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            override fun onActivityStarted(activity: Activity) { started += 1 }
            override fun onActivityStopped(activity: Activity) { started -= 1 }
            override fun onActivityCreated(activity: Activity, state: Bundle?) = Unit
            override fun onActivityResumed(activity: Activity) = Unit
            override fun onActivityPaused(activity: Activity) = Unit
            override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) = Unit
            override fun onActivityDestroyed(activity: Activity) = Unit
        })
    }

    private val configured get() = FirebaseApp.getApps(app).any { it.name == FirebaseApp.DEFAULT_APP_NAME }

    /** Null if the app has no Firebase configuration or the device no Google Play services. Waits for the network. */
    fun token(): String? {
        if (!configured) return null
        try {
            // Its successor `register` returns another kind of address, which a server has to know
            // about, and works only in apps that turn it on.
            @Suppress("DEPRECATION")
            return Tasks.await(FirebaseMessaging.getInstance().token, 15, TimeUnit.SECONDS).also(tokens::update)
        } catch (error: ExecutionException) {
            val causes = generateSequence<Throwable>(error) { it.cause }
            if (causes.any { it.message == "MISSING_INSTANCEID_SERVICE" }) return null
            throw error
        }
    }

    /** Replaces the listener of this process. It gets the token soon and again when it changes. */
    fun watchToken(listener: (String) -> Unit) {
        thread(name = "perigee-push-token") {
            tokens.watch(listener)
            // Without a network, Firebase tries again and reports the token to the service.
            runCatching { token() }
        }
    }

    /** Takes the stored messages. Each one is returned at most once. */
    fun drainMessages(): List<PushMessage> = messages.drain()

    /**
     * Replaces the listener of this process. It gets the stored count if some wait, and after each new
     * message while the app is visible, and returns whether anyone heard it.
     */
    fun watchMessages(listener: (Int) -> Boolean) {
        thread(name = "perigee-push-messages") { messages.watch(listener) }
    }

    /**
     * Forward from onCreate and onNewIntent. Covers notifications that Firebase showed while the app
     * was closed. Android can't tell who sent the intent, so its `route` is as untrusted as a link
     * from the web. A repeated intent does nothing.
     */
    fun tap(intent: Intent, notifications: AndroidNotifications, host: NativeIntegrationHost): EventDispatchResult? {
        if (!configured) return null
        // Reading the extras of a foreign intent can throw.
        val extras = runCatching {
            intent.extras?.run { keySet().mapNotNull { key -> getString(key)?.let { key to it } }.toMap() }
        }.getOrNull() ?: return null
        val opening = opening(extras, System.currentTimeMillis()) ?: return null
        val seen = opened.getString("opened", "").orEmpty().split('\n')
        if (opening.id in seen) return null
        opened.edit().putString("opened", (seen + opening.id.replace('\n', ' ')).takeLast(16).joinToString("\n")).apply()
        notifications.opened(opening)
        return opening.route?.let { host.openRoute(it, opening.params) }
    }

    internal fun renewed(token: String) = tokens.update(token)

    internal fun received(message: RemoteMessage) {
        val data = message.data
        if (!data.isSane()) return
        val note = message.notification
        val row = PushMessage(message.messageId.orEmpty(), note?.title, note?.body, data, System.currentTimeMillis())
        if (!messages.add(row, visible = started > 0)) wake()
    }

    companion object {
        @Volatile internal var installed: AndroidPush? = null
            private set
    }
}

class PerigeePushService : FirebaseMessagingService() {
    private inline fun push(use: (AndroidPush) -> Unit) {
        AndroidPush.installed?.let(use) ?: Log.w("Perigee", "AndroidPush isn't installed in Application.onCreate")
    }

    @Deprecated("Deprecated in Java")
    override fun onNewToken(token: String) = push { it.renewed(token) }
    override fun onMessageReceived(message: RemoteMessage) = push { it.received(message) }
}
