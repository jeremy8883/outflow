package net.jeremycasey.outflow

import android.content.Context
import net.jeremycasey.outflow.summary.DailySummaryScheduler
import org.json.JSONArray

/**
 * App-wide config shared by the WebView shell and the home-screen widget:
 * - [baseUrl]: the server URL (e.g. https://outflow.example.com). Entered on
 *   first run.
 * - [accessToken]: the login token. The WebView itself authenticates with a
 *   cookie (persisted by CookieManager), but the widget makes its own HTTP
 *   calls, so the web login hands the token to native via the JS bridge
 *   (see [WebAppBridge]) and we stash it here for the widget to use as a bearer.
 *
 * Stored in app-private SharedPreferences (the app sandbox); fine for a personal,
 * single-user app.
 */
class AppPrefs(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(NAME, Context.MODE_PRIVATE)

    var baseUrl: String?
        get() = prefs.getString(KEY_BASE_URL, null)
        set(value) {
            val normalized = value?.trim()?.trimEnd('/')
            prefs.edit().putString(KEY_BASE_URL, normalized).apply()
            // Every host ever connected to feeds the server-URL dropdown, so
            // switching between servers (e.g. a LAN dev box) is a tap.
            hostHistory = HostHistory.add(hostHistory, normalized)
        }

    /** Past server URLs, most recent first (see [HostHistory]). JSON array,
     *  same storage trick as the capture queue. */
    var hostHistory: List<String>
        get() = runCatching {
            val arr = JSONArray(prefs.getString(KEY_HOST_HISTORY, null) ?: "[]")
            List(arr.length()) { arr.getString(it) }
        }.getOrDefault(emptyList())
        private set(value) =
            prefs.edit().putString(KEY_HOST_HISTORY, JSONArray(value).toString()).apply()

    var accessToken: String?
        get() = prefs.getString(KEY_TOKEN, null)
        set(value) = prefs.edit().putString(KEY_TOKEN, value).apply()

    /** Google Wallet notification capture: the opt-in switch (off by default —
     *  see WalletCaptureService), the target account captures land in, and the
     *  offline queue (a JSON array managed by CaptureQueue). */
    var captureEnabled: Boolean
        get() = prefs.getBoolean(KEY_CAPTURE_ENABLED, false)
        set(value) = prefs.edit().putBoolean(KEY_CAPTURE_ENABLED, value).apply()

    var captureAccountId: Long
        get() = prefs.getLong(KEY_CAPTURE_ACCOUNT_ID, -1L)
        set(value) = prefs.edit().putLong(KEY_CAPTURE_ACCOUNT_ID, value).apply()

    /** Dismiss the Wallet notification once it's been captured. Off by default;
     *  only ever applies to notifications the parser could read (see
     *  WalletCaptureService) — anything else is left untouched. */
    var captureAutoDismiss: Boolean
        get() = prefs.getBoolean(KEY_CAPTURE_AUTO_DISMISS, false)
        set(value) = prefs.edit().putBoolean(KEY_CAPTURE_AUTO_DISMISS, value).apply()

    /** The opt-in app lock: fingerprint (or device PIN) required to open the
     *  app after the grace period in the background (see lock.AppLockPolicy).
     *  Also gates the widget's configuration screen. */
    var appLockEnabled: Boolean
        get() = prefs.getBoolean(KEY_APP_LOCK, false)
        set(value) = prefs.edit().putBoolean(KEY_APP_LOCK, value).apply()

    /** The nightly daily-spend-summary notification (see DailySummaryScheduler)
     *  and its local time of day (default 9 pm). */
    var nightlySummaryEnabled: Boolean
        get() = prefs.getBoolean(KEY_NIGHTLY_SUMMARY, false)
        set(value) = prefs.edit().putBoolean(KEY_NIGHTLY_SUMMARY, value).apply()

    var nightlySummaryHour: Int
        get() = prefs.getInt(KEY_NIGHTLY_HOUR, DailySummaryScheduler.DEFAULT_HOUR)
        set(value) = prefs.edit().putInt(KEY_NIGHTLY_HOUR, value).apply()

    var nightlySummaryMinute: Int
        get() = prefs.getInt(KEY_NIGHTLY_MINUTE, 0)
        set(value) = prefs.edit().putInt(KEY_NIGHTLY_MINUTE, value).apply()

    /** Display name for the chosen account, so the settings screen can render
     *  offline. */
    var captureAccountName: String?
        get() = prefs.getString(KEY_CAPTURE_ACCOUNT_NAME, null)
        set(value) = prefs.edit().putString(KEY_CAPTURE_ACCOUNT_NAME, value).apply()

    var captureQueue: String?
        get() = prefs.getString(KEY_CAPTURE_QUEUE, null)
        set(value) = prefs.edit().putString(KEY_CAPTURE_QUEUE, value).apply()

    companion object {
        private const val NAME = "outflow"
        private const val KEY_BASE_URL = "base_url"
        private const val KEY_HOST_HISTORY = "host_history"
        private const val KEY_TOKEN = "access_token"
        private const val KEY_CAPTURE_ENABLED = "capture_enabled"
        private const val KEY_CAPTURE_ACCOUNT_ID = "capture_account_id"
        private const val KEY_CAPTURE_ACCOUNT_NAME = "capture_account_name"
        private const val KEY_CAPTURE_QUEUE = "capture_queue"
        private const val KEY_CAPTURE_AUTO_DISMISS = "capture_auto_dismiss"
        private const val KEY_APP_LOCK = "app_lock_enabled"
        private const val KEY_NIGHTLY_SUMMARY = "nightly_summary_enabled"
        private const val KEY_NIGHTLY_HOUR = "nightly_summary_hour"
        private const val KEY_NIGHTLY_MINUTE = "nightly_summary_minute"

        /** Static accessor for non-Activity contexts (the widget). */
        fun get(context: Context) = AppPrefs(context)
    }
}
