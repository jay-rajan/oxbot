package dev.oxbot.push

import android.Manifest
import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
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
import com.google.android.play.core.appupdate.AppUpdateManagerFactory
import com.google.android.play.core.appupdate.AppUpdateOptions
import com.google.android.play.core.install.model.AppUpdateType
import com.google.android.play.core.install.model.UpdateAvailability
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging

/** The channel pushes show on (Settings → Notifications on the phone). */
const val CHANNEL = "bots"
private const val NOTIFICATIONS = "notifications"
private const val CAMERA = "camera"
private const val MICROPHONE = "microphone"

@InvokeArg
class WatchArgs {
    lateinit var handler: Channel
}

@InvokeArg
class ListenArgs {
    lateinit var handler: Channel
    var lang: String? = null
    /** Listening again after a pause (not the person's tap): no chime. */
    var again: Boolean = false
}

// Push notifications: the permission (Android 13+), the Firebase push token,
// the channel, and which notification was tapped. A tap carries the push's
// data ("bot", "kind") in the intent that opens the app.
@TauriPlugin(
    permissions = [
        Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = NOTIFICATIONS),
        Permission(strings = [Manifest.permission.CAMERA], alias = CAMERA),
        Permission(strings = [Manifest.permission.RECORD_AUDIO], alias = MICROPHONE),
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

    // A newer version on Google Play: whether there is one (and Play lets
    // it be installed from the app), and its version code. Only for apps
    // installed from Play; a sideloaded build hears "none".
    @Command
    fun updateCheck(invoke: Invoke) {
        val manager = AppUpdateManagerFactory.create(activity)
        manager.appUpdateInfo
            .addOnSuccessListener { info ->
                val waiting = info.updateAvailability() == UpdateAvailability.UPDATE_AVAILABLE ||
                    info.updateAvailability() == UpdateAvailability.DEVELOPER_TRIGGERED_UPDATE_IN_PROGRESS
                val ret = JSObject()
                ret.put("available", waiting && info.isUpdateTypeAllowed(AppUpdateType.IMMEDIATE))
                ret.put("version", info.availableVersionCode().toString())
                invoke.resolve(ret)
            }
            .addOnFailureListener { e ->
                val ret = JSObject()
                ret.put("available", false)
                ret.put("error", e.message ?: "")
                invoke.resolve(ret)
            }
    }

    // Play's own update screen: it downloads the new version and restarts
    // the app into it.
    @Command
    fun updateStart(invoke: Invoke) {
        val manager = AppUpdateManagerFactory.create(activity)
        manager.appUpdateInfo
            .addOnSuccessListener { info ->
                val waiting = info.updateAvailability() == UpdateAvailability.UPDATE_AVAILABLE ||
                    info.updateAvailability() == UpdateAvailability.DEVELOPER_TRIGGERED_UPDATE_IN_PROGRESS
                if (!waiting) {
                    invoke.reject("This is the newest version.")
                    return@addOnSuccessListener
                }
                manager.startUpdateFlow(info, activity, AppUpdateOptions.defaultOptions(AppUpdateType.IMMEDIATE))
                invoke.resolve()
            }
            .addOnFailureListener { e -> invoke.reject(e.message ?: "Google Play didn't answer.") }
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

    // The microphone, for talking instead of typing: asked the first time
    // the person taps it, and used only while the app is open and in front
    // (it stops when the app goes to the background: onPause). Speech turns
    // into words on the phone, with Android's own recognizer.
    private var recognizer: SpeechRecognizer? = null
    /** The phone's on-device recognizer refused (its language isn't there):
     *  the regular one from then on. */
    private var onDeviceRefused = false

    /** The recognizer: on the phone itself where it can (Android 13+), which
     *  also listens through pauses in one session; else the regular one. */
    private fun makeRecognizer(): Pair<SpeechRecognizer, Boolean> {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !onDeviceRefused &&
            SpeechRecognizer.isOnDeviceRecognitionAvailable(activity)
        ) {
            return SpeechRecognizer.createOnDeviceSpeechRecognizer(activity) to true
        }
        return SpeechRecognizer.createSpeechRecognizer(activity) to false
    }

    /** Listening again after a pause: the recognizer's start chime is muted
     *  (media and system sounds, for a moment). The first tap's chime stays. */
    private fun hushChime() {
        val audio = activity.getSystemService(android.content.Context.AUDIO_SERVICE) as? AudioManager ?: return
        val streams = intArrayOf(AudioManager.STREAM_MUSIC, AudioManager.STREAM_SYSTEM)
        try {
            for (s in streams) audio.adjustStreamVolume(s, AudioManager.ADJUST_MUTE, 0)
        } catch (e: Exception) {
            return
        }
        Handler(Looper.getMainLooper()).postDelayed({
            try {
                for (s in streams) audio.adjustStreamVolume(s, AudioManager.ADJUST_UNMUTE, 0)
            } catch (e: Exception) {
                // Nothing to undo.
            }
        }, 700)
    }

    private fun micState(): String {
        if (!SpeechRecognizer.isRecognitionAvailable(activity)) return "unavailable"
        return when (getPermissionState(MICROPHONE)) {
            PermissionState.GRANTED -> "granted"
            PermissionState.PROMPT, PermissionState.PROMPT_WITH_RATIONALE -> "prompt"
            else -> "denied"
        }
    }

    private fun micAnswer(invoke: Invoke) {
        invoke.resolve(JSObject().put("state", micState()))
    }

    @Command
    fun speech(invoke: Invoke) {
        micAnswer(invoke)
    }

    @Command
    fun askSpeech(invoke: Invoke) {
        if (micState() == "prompt") {
            requestPermissionForAlias(MICROPHONE, invoke, "speechAsked")
        } else {
            micAnswer(invoke)
        }
    }

    @PermissionCallback
    private fun speechAsked(invoke: Invoke) {
        micAnswer(invoke)
    }

    @Command
    fun listen(invoke: Invoke) {
        val args = invoke.parseArgs(ListenArgs::class.java)
        if (micState() != "granted") {
            invoke.reject("The microphone isn't allowed for Oxbot.")
            return
        }
        val out = args.handler
        activity.runOnUiThread {
            recognizer?.destroy()
            val (r, onDevice) = makeRecognizer()
            recognizer = r
            if (args.again) hushChime()
            // Android 13+: one long session through pauses (segments), so the
            // recognizer doesn't stop and start again, chiming each time.
            val segmented = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
            // Words of the segments heard so far: every event carries them all.
            var said = ""
            fun joined(more: String): String = listOf(said, more).filter { it.isNotBlank() }.joinToString(" ")
            var ended = false
            fun done() {
                if (ended) return
                ended = true
                out.send(JSObject().put("event", "end"))
                r.destroy()
                if (recognizer === r) recognizer = null
            }
            fun words(b: Bundle?): String =
                b?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull() ?: ""
            r.setRecognitionListener(object : RecognitionListener {
                override fun onReadyForSpeech(params: Bundle?) {
                    out.send(JSObject().put("event", "ready"))
                }
                override fun onBeginningOfSpeech() {}
                override fun onRmsChanged(rmsdB: Float) {}
                override fun onBufferReceived(buffer: ByteArray?) {}
                override fun onEndOfSpeech() {}
                override fun onError(error: Int) {
                    // The on-device recognizer without this language: the
                    // regular one next time (the app listens again).
                    if (onDevice && (error == SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED ||
                            error == SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE ||
                            error == SpeechRecognizer.ERROR_CLIENT)
                    ) {
                        onDeviceRefused = true
                    }
                    done()
                }
                override fun onResults(results: Bundle?) {
                    out.send(JSObject().put("event", "final").put("text", joined(words(results))))
                    done()
                }
                override fun onPartialResults(partialResults: Bundle?) {
                    val t = words(partialResults)
                    if (t.isNotEmpty()) out.send(JSObject().put("event", "partial").put("text", joined(t)))
                }
                override fun onSegmentResults(segmentResults: Bundle) {
                    said = joined(words(segmentResults))
                    out.send(JSObject().put("event", "partial").put("text", said))
                }
                override fun onEndOfSegmentedSession() {
                    out.send(JSObject().put("event", "final").put("text", said))
                    done()
                }
                override fun onEvent(eventType: Int, params: Bundle?) {}
            })
            val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                .putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, activity.packageName)
            args.lang?.let { intent.putExtra(RecognizerIntent.EXTRA_LANGUAGE, it) }
            if (segmented) {
                // One session for a minute (the most the recognizer takes; it
                // ignores more), through pauses; then the app listens again,
                // quietly. An int: a long reads as not set.
                intent.putExtra(RecognizerIntent.EXTRA_SEGMENTED_SESSION, RecognizerIntent.EXTRA_SPEECH_INPUT_MINIMUM_LENGTH_MILLIS)
                intent.putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_MINIMUM_LENGTH_MILLIS, 60_000)
            }
            r.startListening(intent)
            invoke.resolve()
        }
    }

    @Command
    fun stopListening(invoke: Invoke) {
        activity.runOnUiThread {
            recognizer?.stopListening()
            invoke.resolve()
        }
    }

    /** The app left the screen: the microphone stops at once. */
    override fun onPause() {
        super.onPause()
        activity.runOnUiThread {
            recognizer?.cancel()
            recognizer?.destroy()
            recognizer = null
        }
    }
}
