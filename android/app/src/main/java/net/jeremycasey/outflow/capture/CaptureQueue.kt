package net.jeremycasey.outflow.capture

import android.content.Context
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import net.jeremycasey.outflow.AppPrefs
import net.jeremycasey.outflow.BuildConfig
import net.jeremycasey.outflow.Notifications
import net.jeremycasey.outflow.widget.OutflowApi
import org.json.JSONArray
import org.json.JSONObject

/**
 * Offline queue between the notification listener and the server. Captures are
 * appended here first (SharedPreferences, JSON — survives process death) and
 * flushed opportunistically: right after each capture, on app resume, and from
 * the app-settings screen. The server dedups on `capture_id`, so a flush that
 * half-succeeded is safely retried in full.
 *
 * Queue items mirror the `capture_transactions` wire shape (snake_case keys)
 * so a flush just wraps them in `items`.
 */
object CaptureQueue {
    /** Logcat tag for the whole capture pipeline (listener → queue → flush):
     *  `adb logcat -s OutflowCapture`. Mirrors the summary's `OutflowSummary`. */
    const val TAG = "OutflowCapture"

    /** Payment details (amounts, merchants, raw notification text) only reach
     *  logcat in debug builds — release logs keep the event, drop the money.
     *  Any app with READ_LOGS/adb access could otherwise read spending. */
    fun redact(value: Any?): String = if (BuildConfig.DEBUG) value.toString() else "<redacted>"

    data class Item(
        val captureId: String,
        val amountMinor: Long,
        val merchant: String?,
        /** Local calendar date (YYYY-MM-DD, device timezone). */
        val date: String,
        /** Full ISO 8601 timestamp of the notification. */
        val capturedAt: String,
    )

    private val scope = CoroutineScope(Dispatchers.IO)

    @Synchronized
    fun enqueue(context: Context, item: Item) {
        val arr = load(context)
        // The listener can re-deliver a notification (e.g. on rebind); don't
        // queue the same capture twice. The server would dedup anyway.
        for (i in 0 until arr.length()) {
            if (arr.getJSONObject(i).optString("capture_id") == item.captureId) return
        }
        arr.put(
            JSONObject().apply {
                put("capture_id", item.captureId)
                put("amount", item.amountMinor)
                if (item.merchant != null) put("description", item.merchant)
                put("date", item.date)
                put("captured_at", item.capturedAt)
            },
        )
        save(context, arr)
        Log.i(TAG, "queued ${item.captureId} (${redact(item.amountMinor)} minor units, ${redact(item.merchant ?: "no merchant")}) — ${arr.length()} waiting")
    }

    @Synchronized
    fun size(context: Context): Int = load(context).length()

    /** Fire-and-forget flush on the IO dispatcher (safe from any thread). */
    fun flushAsync(context: Context) {
        val app = context.applicationContext
        scope.launch {
            runCatching { flush(app) }
                .onFailure { Log.w(TAG, "flush failed — queue kept for retry", it) }
        }
    }

    /**
     * POST everything queued as one `capture_transactions` batch; the queue is
     * cleared only on a 2xx (the server's per-item `capture_id` dedup makes a
     * retry of a half-landed batch safe). Throws on failure — callers that
     * surface errors (the settings screen's "Send now") want the message;
     * `flushAsync` swallows it and leaves the queue for the next trigger.
     * Returns the number of items sent.
     */
    suspend fun flush(context: Context): Int {
        val accountId = AppPrefs.get(context).captureAccountId
        val batch: JSONArray
        synchronized(this) {
            batch = load(context)
        }
        if (batch.length() == 0) return 0
        if (accountId <= 0) {
            Log.w(TAG, "flush skipped: ${batch.length()} queued but no capture account configured")
            return 0
        }

        Log.i(TAG, "flushing ${batch.length()} capture(s) to account $accountId")
        val result = OutflowApi(context).captureTransactions(accountId, batch)
        Log.i(TAG, "flush ok: inserted=${result.inserted} merged=${result.merged} duplicates=${result.duplicates} deduped=${result.deduped} uncategorized=${result.uncategorized}")

        synchronized(this) {
            // Drop exactly what we sent; anything enqueued mid-flight stays.
            val current = load(context)
            val sent = (0 until batch.length())
                .map { batch.getJSONObject(it).optString("capture_id") }
                .toSet()
            val remaining = JSONArray()
            for (i in 0 until current.length()) {
                val o = current.getJSONObject(i)
                if (o.optString("capture_id") !in sent) remaining.put(o)
            }
            save(context, remaining)
        }

        // Rows no rule could categorise: nudge the user to file them now,
        // while the purchase is still fresh. Tapping opens the transactions
        // page pre-filtered to uncategorised.
        if (result.uncategorized > 0) {
            Notifications.postNeedsCategory(context, result.uncategorized)
        }
        return batch.length()
    }

    private fun load(context: Context): JSONArray =
        runCatching { JSONArray(AppPrefs.get(context).captureQueue ?: "[]") }
            .getOrDefault(JSONArray())

    private fun save(context: Context, arr: JSONArray) {
        AppPrefs.get(context).captureQueue = if (arr.length() == 0) null else arr.toString()
    }
}
