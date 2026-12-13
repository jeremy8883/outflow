package net.jeremycasey.outflow.capture

import android.app.Notification
import android.service.notification.NotificationListenerService
import android.util.Log
import android.service.notification.StatusBarNotification
import net.jeremycasey.outflow.AppPrefs
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

/**
 * Reads Google Wallet tap-to-pay notifications and turns them into pending
 * Outflow transactions — with the exact time of day and (via the session that
 * POSTs them) who tapped. The bank's own import later matches and replaces
 * them; see crates/core/src/commands/capture.rs for the server half.
 *
 * Requires the user to grant notification access (a special access toggle in
 * system settings — the app-settings screen deep-links there) AND to opt in
 * inside the app with a target account. Both off by default: until then every
 * notification is ignored. Only Wallet's package is ever inspected.
 */
class WalletCaptureService : NotificationListenerService() {

    override fun onNotificationPosted(sbn: StatusBarNotification) {
        val prefs = AppPrefs.get(this)
        if (!prefs.captureEnabled || prefs.captureAccountId <= 0) return
        if (sbn.packageName !in WALLET_PACKAGES) return
        // Ongoing/foreground notifications are status chrome, not payments.
        if (sbn.isOngoing) return

        val extras = sbn.notification.extras
        val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()
        val text = extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()
            ?: extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()
        // Unparseable → skip (tickets, passes, new layouts): the transaction
        // still arrives with the bank import, we just miss the early capture.
        // Logged so a payment that never captured can be diagnosed from
        // `adb logcat -s OutflowCapture` — the text stays on the device, and
        // only in debug builds (release logs the event, redacted).
        val parsed = WalletNotificationParser.parse(title, text)
        if (parsed == null) {
            Log.i(
                CaptureQueue.TAG,
                "wallet notification skipped (unparseable): title=${CaptureQueue.redact(title)} text=${CaptureQueue.redact(text)}",
            )
            return
        }

        val at = Instant.ofEpochMilli(sbn.postTime).atZone(ZoneId.systemDefault())
        CaptureQueue.enqueue(
            this,
            CaptureQueue.Item(
                // Notification key + post time: stable across re-deliveries of
                // the same notification, unique across distinct payments.
                captureId = "${sbn.key}:${sbn.postTime}",
                amountMinor = parsed.amountMinor,
                merchant = parsed.merchant,
                date = at.toLocalDate().toString(),
                capturedAt = at.format(DateTimeFormatter.ISO_OFFSET_DATE_TIME),
            ),
        )
        CaptureQueue.flushAsync(this)

        // Opt-in tidy-up: the payment is in Outflow, so the Wallet notification
        // has served its purpose. This line is only reached when the parser
        // succeeded — anything it couldn't read (tickets, passes, new layouts)
        // returned above and stays in the shade untouched.
        if (prefs.captureAutoDismiss) {
            runCatching { cancelNotification(sbn.key) }
        }
    }

    companion object {
        /** Google Wallet (the tap-to-pay app). */
        val WALLET_PACKAGES = setOf("com.google.android.apps.walletnfcrel")
    }
}
