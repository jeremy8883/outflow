package net.jeremycasey.outflow

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat

/**
 * The app's two notifications, both of which tap through to a filtered
 * transactions view in the WebView (see [MainActivity.EXTRA_DEEP_LINK_PATH]):
 *  - **Needs a category**: raised after a capture flush when the server
 *    reports rows no rule could categorise → `/transactions?category=none`.
 *  - **Daily summary**: the nightly spend recap → `/transactions?range=today`.
 *
 * Both paths are URL-param filters the web app already understands, so a deep
 * link is just `baseUrl + path`. Posting is best-effort: without the
 * POST_NOTIFICATIONS permission (requested when the features are enabled in
 * app settings) the notify call is silently dropped.
 */
object Notifications {
    private const val CHANNEL_NEEDS_CATEGORY = "needs_category"
    private const val CHANNEL_DAILY_SUMMARY = "daily_summary"
    private const val ID_NEEDS_CATEGORY = 1
    private const val ID_DAILY_SUMMARY = 2

    fun postNeedsCategory(context: Context, count: Int) {
        post(
            context,
            channelId = CHANNEL_NEEDS_CATEGORY,
            channelName = "Payments needing a category",
            id = ID_NEEDS_CATEGORY,
            title = if (count == 1) "1 payment needs a category" else "$count payments need a category",
            text = "Tap to categorise in Outflow.",
            path = "/transactions?category=none",
        )
    }

    /** Returns false when the notification couldn't be posted (permission
     *  missing/revoked) so the settings screen's test button can say so. */
    fun postDailySummary(context: Context, title: String, text: String, date: String): Boolean =
        post(
            context,
            channelId = CHANNEL_DAILY_SUMMARY,
            channelName = "Nightly spend summary",
            id = ID_DAILY_SUMMARY,
            title = title,
            text = text,
            // The range param is the filters' "from_to" form; one day = both
            // bounds equal.
            path = "/transactions?range=${date}_${date}",
        )

    private fun post(
        context: Context,
        channelId: String,
        channelName: String,
        id: Int,
        title: String,
        text: String,
        path: String,
    ): Boolean {
        val manager = context.getSystemService(NotificationManager::class.java)
        // Idempotent: re-creating an existing channel is a no-op.
        manager.createNotificationChannel(
            NotificationChannel(channelId, channelName, NotificationManager.IMPORTANCE_DEFAULT),
        )

        val intent = Intent(context, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            putExtra(MainActivity.EXTRA_DEEP_LINK_PATH, path)
        }
        val contentIntent = PendingIntent.getActivity(
            context,
            // The notification id doubles as the request code so the two
            // notifications keep distinct (path-carrying) intents.
            id,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val notification = NotificationCompat.Builder(context, channelId)
            .setSmallIcon(R.drawable.ic_stat_outflow)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setContentIntent(contentIntent)
            .setAutoCancel(true)
            .build()
        // notify throws SecurityException when POST_NOTIFICATIONS was never
        // granted — the feature toggles ask for it, but the user can revoke it
        // later; areNotificationsEnabled also catches a blocked channel/app.
        val compat = NotificationManagerCompat.from(context)
        if (!canPostNotifications(context) || !compat.areNotificationsEnabled()) return false
        return try {
            compat.notify(id, notification)
            true
        } catch (_: SecurityException) {
            false // permission revoked between the check and the post
        }
    }

    /** POST_NOTIFICATIONS is a runtime permission from API 33; below that,
     *  posting is governed only by the app/channel settings. */
    private fun canPostNotifications(context: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
}
