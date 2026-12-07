package dev.oxbot.push

import android.Manifest
import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import android.webkit.WebView
import androidx.core.app.NotificationManagerCompat
import app.tauri.PermissionState
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging

/** The channel pushes show on (Settings → Notifications on the phone). */
const val CHANNEL = "bots"
private const val NOTIFICATIONS = "notifications"
private const val CAMERA = "camera"

@InvokeArg
class WatchArgs {
    lateinit var handler: Channel
}

// Push notifications: the permission (Android 13+), the Firebase push token,
// the channel, and which notification was tapped. A tap carries the push's
// data ("bot", "kind") in the intent that opens the app.
@TauriPlugin(
    permissions = [
        Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = NOTIFICATIONS),
        Permission(strings = [Manifest.permission.CAMERA], alias = CAMERA),
    ]
)
class PushPlugin(private val activity: Activity) : Plugin(activity) {
    companion object {
        private var instance: PushPlugin? = null

        /** Firebase gave a new token (PushService). */
        fun tokenChanged(token: String) {
            instance?.send(JSObject().put("event", "token").put("token", token))
        }

        /** A silent push asks for a catch-up (PushService). */
        fun syncRequested() {
            val plugin = instance ?: return
            plugin.activity.runOnUiThread { plugin.send(JSObject().put("event", "sync")) }
        }

        /** The channel, made once (Android 8+). */
        fun makeChannel(context: Context) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
            val manager = context.getSystemService(NotificationManager::class.java) ?: return
            if (manager.getNotificationChannel(CHANNEL) != null) return
            val channel = NotificationChannel(CHANNEL, "Bots", NotificationManager.IMPORTANCE_HIGH)
            channel.description = "Scheduled results, OKs and sign-ins, kids' messages"
            manager.createNotificationChannel(channel)
        }
    }

    private var watcher: Channel? = null
    /** A tap that came before anyone watched (the one that opened the app). */
    private var pending: JSObject? = null

    override fun load(webView: WebView) {
        super.load(webView)
        instance = this
        makeChannel(activity)
        activity.intent?.let { tapped(it) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        tapped(intent)
    }

    /** A notification tapped: the intent carries the push's data. Taken
     *  out, so the same tap doesn't open the bot again later. */
    private fun tapped(intent: Intent) {
        val bot = intent.getStringExtra("bot") ?: return
        val kind = intent.getStringExtra("kind") ?: ""
        intent.removeExtra("bot")
        intent.removeExtra("kind")
        send(JSObject().put("event", "tap").put("bot", bot).put("kind", kind))
    }

    private fun send(event: JSObject) {
        val w = watcher
        if (w != null) {
            w.send(event)
        } else if (event.getString("event") == "tap") {
            pending = event
        }
    }

    @Command
    fun watch(invoke: Invoke) {
        val args = invoke.parseArgs(WatchArgs::class.java)
        watcher = args.handler
        pending?.let { args.handler.send(it) }
        pending = null
        invoke.resolve()
    }

    private fun state(): String {
        if (FirebaseApp.getApps(activity).isEmpty()) return "unavailable"
        if (NotificationManagerCompat.from(activity).areNotificationsEnabled()) return "granted"
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return "denied"
        return when (getPermissionState(NOTIFICATIONS)) {
            PermissionState.PROMPT, PermissionState.PROMPT_WITH_RATIONALE -> "prompt"
            // Allowed, then turned off in the phone's settings; or "don't ask again".
            else -> "denied"
        }
    }

    private fun answer(invoke: Invoke) {
        invoke.resolve(JSObject().put("state", state()))
    }

    @Command
    fun permission(invoke: Invoke) {
        answer(invoke)
    }

    @Command
    fun request(invoke: Invoke) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && state() == "prompt") {
            requestPermissionForAlias(NOTIFICATIONS, invoke, "requested")
        } else {
            answer(invoke)
        }
    }

    @PermissionCallback
    private fun requested(invoke: Invoke) {
        answer(invoke)
    }

    // The classic FCM registration token, which accounts sends to (as on
    // an iPhone). Firebase 25.1+ marks it deprecated in favour of
    // register(), which targets the Firebase installation id instead: a move
    // for accounts and this together, later.
    @Suppress("DEPRECATION")
    @Command
    fun token(invoke: Invoke) {
        if (FirebaseApp.getApps(activity).isEmpty()) {
            invoke.reject("This build has no push service.")
            return
        }
        val messaging = FirebaseMessaging.getInstance()
        // Off until now (the manifest): no token for a phone that never asked.
        messaging.isAutoInitEnabled = true
        messaging.token.addOnCompleteListener { task ->
            val token = if (task.isSuccessful) task.result else null
            if (token.isNullOrEmpty()) {
                invoke.reject(task.exception?.message ?: "No push token yet.")
            } else {
                invoke.resolve(JSObject().put("token", token))
            }
        }
    }

    // The camera ("while using the app"), asked once in advance so scanning
    // a code or taking a photo just works. Photos need no permission on
    // Android (its photo picker), so "photos" is always granted here.
    private fun cameraState(): String = when (getPermissionState(CAMERA)) {
        PermissionState.GRANTED -> "granted"
        PermissionState.PROMPT, PermissionState.PROMPT_WITH_RATIONALE -> "prompt"
        else -> "denied"
    }

    private fun mediaAnswer(invoke: Invoke) {
        invoke.resolve(JSObject().put("camera", cameraState()).put("photos", "granted"))
    }

    @Command
    fun media(invoke: Invoke) {
        mediaAnswer(invoke)
    }

    @Command
    fun askMedia(invoke: Invoke) {
        if (cameraState() == "prompt") {
            requestPermissionForAlias(CAMERA, invoke, "mediaAsked")
        } else {
            mediaAnswer(invoke)
        }
    }

    @PermissionCallback
    private fun mediaAsked(invoke: Invoke) {
        mediaAnswer(invoke)
    }

    /** The app's page in the phone's settings (camera, notifications). */
    @Command
    fun openAppSettings(invoke: Invoke) {
        val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
            .setData(android.net.Uri.fromParts("package", activity.packageName, null))
        try {
            activity.startActivity(intent)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("The phone's settings couldn't be opened.")
        }
    }

    /** The catch-up is done (an iPhone needs to know; here nothing to do). */
    @Command
    fun syncDone(invoke: Invoke) {
        invoke.resolve()
    }

    @Command
    fun openSettings(invoke: Invoke) {
        val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
        } else {
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                .setData(android.net.Uri.fromParts("package", activity.packageName, null))
        }
        try {
            activity.startActivity(intent)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("The phone's settings couldn't be opened.")
        }
    }
}
