package dev.oxbot.push

import android.app.PendingIntent
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage

// Firebase's messages to this phone. With the app closed, Android shows a
// push itself (the manifest's channel and icon) and a tap opens the app with
// the push's data; this hears new tokens, and pushes while the app is open,
// shown the same way.
class PushService : FirebaseMessagingService() {
    // Deprecated with getToken (see PushPlugin.token).
    @Deprecated("Firebase's classic token, as PushPlugin.token")
    override fun onNewToken(token: String) {
        PushPlugin.tokenChanged(token)
    }

    override fun onMessageReceived(message: RemoteMessage) {
        // A silent push: the home has something new. The app catches up if
        // it's running (in the background too); if not, it does on opening.
        if (message.data["kind"] == "sync") {
            PushPlugin.syncRequested()
            return
        }
        val shown = message.notification ?: return
        if (!NotificationManagerCompat.from(this).areNotificationsEnabled()) return
        PushPlugin.makeChannel(this)
        val open = packageManager.getLaunchIntentForPackage(packageName) ?: return
        open.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        for ((key, value) in message.data) open.putExtra(key, value)
        val id = (message.messageId ?: System.currentTimeMillis().toString()).hashCode()
        val tap = PendingIntent.getActivity(
            this,
            id,
            open,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_oxbot)
            .setContentTitle(shown.title)
            .setContentText(shown.body)
            .setAutoCancel(true)
            .setContentIntent(tap)
            .build()
        try {
            NotificationManagerCompat.from(this).notify(id, notification)
        } catch (e: SecurityException) {
            // The permission was taken away just now: nothing to show.
        }
    }
}
