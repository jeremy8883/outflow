package net.jeremycasey.outflow.summary

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import net.jeremycasey.outflow.AppPrefs

/**
 * Fires on the nightly alarm: asks the server for the day's spend summary and
 * posts it as a notification. Best-effort — offline, logged out, or a dead
 * server just means no notification tonight (the alarm repeats tomorrow); a
 * scheduled recap must never surface an error. Failures still land in logcat
 * (tag [DailySummaryNotifier.TAG]) for diagnosis.
 */
class DailySummaryReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (!AppPrefs.get(context).nightlySummaryEnabled) return
        // The HTTP call can't run on the main thread; goAsync keeps the
        // receiver alive across the coroutine (well within its ~30s budget).
        val pending = goAsync()
        val app = context.applicationContext
        CoroutineScope(Dispatchers.IO).launch {
            try {
                DailySummaryNotifier.fetchAndNotify(app)
            } finally {
                pending.finish()
            }
        }
    }
}
