package net.jeremycasey.outflow.summary

import android.content.Context
import android.util.Log
import net.jeremycasey.outflow.Notifications
import net.jeremycasey.outflow.widget.OutflowApi
import java.time.LocalDate

/**
 * Fetch today's summary and post the notification — the one path shared by
 * the nightly alarm ([DailySummaryReceiver]) and the settings screen's "Send
 * now" test button. Failures are logged (tag [TAG]) and reported to the
 * caller as a user-readable message; the alarm swallows them, the button
 * shows them.
 */
object DailySummaryNotifier {
    const val TAG = "OutflowSummary"

    /** Returns null on success, else what went wrong. */
    suspend fun fetchAndNotify(context: Context): String? {
        val summary = try {
            OutflowApi(context).dailySummary(LocalDate.now().toString())
        } catch (e: Exception) {
            Log.w(TAG, "daily summary fetch failed", e)
            return e.message ?: "Couldn't reach the server"
        }
        val posted = Notifications.postDailySummary(
            context,
            title = DailySummaryFormat.title(summary),
            text = DailySummaryFormat.body(summary),
            date = summary.date,
        )
        if (!posted) {
            Log.w(TAG, "daily summary notification blocked (permission?)")
            return "Notification blocked — allow notifications for Outflow in system settings."
        }
        Log.i(TAG, "daily summary posted for ${summary.date}")
        return null
    }
}
