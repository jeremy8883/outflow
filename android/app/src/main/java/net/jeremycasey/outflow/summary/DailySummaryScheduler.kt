package net.jeremycasey.outflow.summary

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import net.jeremycasey.outflow.AppPrefs
import java.time.ZonedDateTime

/**
 * The nightly-summary alarm: an inexact daily repeat at the time picked in
 * app settings (default [DEFAULT_HOUR]; exact alarms need a special
 * permission and a to-the-minute notification buys nothing here). Alarms
 * don't survive a reboot, so [BootReceiver] re-registers it; scheduling is
 * idempotent (same PendingIntent → the alarm is replaced, never duplicated)
 * — changing the time in settings just calls [schedule] again.
 */
object DailySummaryScheduler {
    /** 9 pm — late enough to cover the day's spending, early enough to be seen. */
    const val DEFAULT_HOUR = 21

    /** The next occurrence of hour:minute strictly after `now` (pure — tested). */
    fun nextRunAt(now: ZonedDateTime, hour: Int, minute: Int): ZonedDateTime {
        val today = now.withHour(hour).withMinute(minute).withSecond(0).withNano(0)
        return if (today.isAfter(now)) today else today.plusDays(1)
    }

    fun schedule(context: Context) {
        val prefs = AppPrefs.get(context)
        val next = nextRunAt(ZonedDateTime.now(), prefs.nightlySummaryHour, prefs.nightlySummaryMinute)
        context.getSystemService(AlarmManager::class.java).setInexactRepeating(
            AlarmManager.RTC_WAKEUP,
            next.toInstant().toEpochMilli(),
            AlarmManager.INTERVAL_DAY,
            pendingIntent(context),
        )
    }

    fun cancel(context: Context) {
        context.getSystemService(AlarmManager::class.java).cancel(pendingIntent(context))
    }

    /** Re-register if the alarm went missing while the feature is on — a
     *  force-stop cancels alarms (and package updates did too, before
     *  [BootReceiver] handled MY_PACKAGE_REPLACED). Called on app open; the
     *  FLAG_NO_CREATE probe keeps it from re-anchoring a live alarm. */
    fun ensureScheduled(context: Context) {
        if (!AppPrefs.get(context).nightlySummaryEnabled) return
        val existing = PendingIntent.getBroadcast(
            context,
            0,
            Intent(context, DailySummaryReceiver::class.java),
            PendingIntent.FLAG_NO_CREATE or PendingIntent.FLAG_IMMUTABLE,
        )
        if (existing == null) schedule(context)
    }

    private fun pendingIntent(context: Context): PendingIntent =
        PendingIntent.getBroadcast(
            context,
            0,
            Intent(context, DailySummaryReceiver::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
}
