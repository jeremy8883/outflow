package net.jeremycasey.outflow.summary

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import net.jeremycasey.outflow.AppPrefs

/** Alarms are lost on reboot AND on every package update (each Android
 *  Studio deploy included) — re-register the nightly summary when it's on. */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED &&
            intent.action != Intent.ACTION_MY_PACKAGE_REPLACED
        ) {
            return
        }
        if (AppPrefs.get(context).nightlySummaryEnabled) {
            DailySummaryScheduler.schedule(context)
        }
    }
}
