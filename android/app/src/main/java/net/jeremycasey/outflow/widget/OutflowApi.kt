package net.jeremycasey.outflow.widget

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import net.jeremycasey.outflow.AppPrefs
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.net.HttpURLConnection
import java.net.URL
import java.time.LocalDate

data class Account(val id: Long, val name: String, val currency: String)

/** `capture_transactions` result; `uncategorized` drives the "needs a
 *  category" notification. `merged` = items folded into a scraped pending row
 *  the bank already listed; `deduped` = Wallet re-notifications of a payment
 *  already captured, dropped server-side (both 0 from servers predating the
 *  field). */
data class CaptureResponse(
    val inserted: Int,
    val merged: Int,
    val duplicates: Int,
    val deduped: Int,
    val uncategorized: Int,
)

/** `daily_summary` result: today's spend against the 30-day norm, all in
 *  default-currency minor units, plus the optional AI note. */
data class DailySummary(
    val date: String,
    val currency: String,
    val spent: Long,
    val txCount: Long,
    val avgSpent30d: Long,
    val aiMessage: String?,
)

data class AccountStats(
    /** Null for the all-cash-flow-accounts card. */
    val accountId: Long?,
    val accountName: String,
    val currency: String,
    val inflow: Long,
    val outflow: Long,
    val net: Long,
    val balance: Long,
)

/** One widget card's numbers: its own window's stats, plus the spend
 *  comparison when the card asked for it (null = not asked, or no baseline
 *  history to compare against). */
data class CardStats(val stats: AccountStats, val comparison: SpendComparison?)

/**
 * Minimal client for the Outflow command API, used by the widget + its config
 * screen (the WebView uses its own cookie session). Auth is the access token the
 * web login stashed in [AppPrefs], sent as a bearer header.
 */
class OutflowApi(context: Context) {
    private val prefs = AppPrefs.get(context)

    class NotConfigured(message: String) : Exception(message)

    private fun call(command: String, body: JSONObject): String {
        val base = prefs.baseUrl ?: throw NotConfigured("No server URL — open the app first.")
        val token = prefs.accessToken
            ?: throw NotConfigured("Not logged in — open the app and sign in first.")
        val conn = (URL("$base/api/cmd/$command").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            connectTimeout = 15000
            readTimeout = 15000
            doOutput = true
            setRequestProperty("Content-Type", "application/json")
            setRequestProperty("Authorization", "Bearer $token")
        }
        conn.outputStream.use { it.write(body.toString().toByteArray()) }
        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val text = stream?.bufferedReader()?.use { it.readText() } ?: ""
        conn.disconnect()
        if (code !in 200..299) {
            val msg = runCatching { JSONObject(text).optString("error") }.getOrNull()
            throw Exception(if (msg.isNullOrBlank()) "HTTP $code" else msg)
        }
        return text
    }

    /** Send queued phone captures (see capture/CaptureQueue). `items` already
     *  carries the wire shape (snake_case keys); the server dedups on each
     *  item's capture_id, so retries are safe. */
    suspend fun captureTransactions(accountId: Long, items: JSONArray): CaptureResponse =
        withContext(Dispatchers.IO) {
            val o = JSONObject(
                call(
                    "capture_transactions",
                    JSONObject().put("accountId", accountId).put("items", items),
                ),
            )
            CaptureResponse(
                inserted = o.optInt("inserted"),
                merged = o.optInt("merged"),
                duplicates = o.optInt("duplicates"),
                deduped = o.optInt("deduped"),
                uncategorized = o.optInt("uncategorized"),
            )
        }

    /** The nightly notification's numbers (+ optional AI note) for the given
     *  device-local date. */
    suspend fun dailySummary(date: String): DailySummary = withContext(Dispatchers.IO) {
        val o = JSONObject(call("daily_summary", JSONObject().put("date", date)))
        DailySummary(
            date = o.optString("date", date),
            currency = o.optString("currency", "AUD"),
            spent = o.optLong("spent"),
            txCount = o.optLong("tx_count"),
            avgSpent30d = o.optLong("avg_spent_30d"),
            aiMessage = o.optString("ai_message").takeIf { it.isNotBlank() },
        )
    }

    /** The `default_currency` setting ("AUD" when unset — the server-side
     *  default). The widget elides the currency code for accounts already in
     *  it. `get_setting` answers with a bare JSON string or null. */
    suspend fun defaultCurrency(): String = withContext(Dispatchers.IO) {
        val text = call("get_setting", JSONObject().put("key", "default_currency"))
        (JSONTokener(text).nextValue() as? String)?.takeIf { it.isNotBlank() } ?: "AUD"
    }

    suspend fun listAccounts(): List<Account> = withContext(Dispatchers.IO) {
        val arr = JSONArray(call("list_accounts", JSONObject()))
        (0 until arr.length()).map { i ->
            val o = arr.getJSONObject(i)
            Account(o.getLong("id"), o.getString("name"), o.optString("currency", "AUD"))
        }
    }

    /** Fetch stats for each card's (account, period) — one batched call, with
     *  each comparing card's three baseline windows appended behind its own.
     *  Returns results in the same order as [cards]. */
    suspend fun widgetStats(cards: List<WidgetCard>): List<CardStats> =
        withContext(Dispatchers.IO) {
            // One `today` for every range so a refresh straddling midnight
            // can't mix windows.
            val today = LocalDate.now()
            val items = JSONArray()
            fun addItem(accountId: Long?, from: String, to: String): Int {
                items.put(
                    JSONObject().apply {
                        accountId?.let { put("accountId", it) }
                        put("from", from)
                        put("to", to)
                    },
                )
                return items.length() - 1
            }

            val mainIdx = IntArray(cards.size)
            val baselineIdx = arrayOfNulls<IntRange>(cards.size)
            cards.forEachIndexed { i, c ->
                val (from, to) = c.period.range(today)
                mainIdx[i] = addItem(c.accountId, from, to)
                if (StatField.COMPARE in c.fields) {
                    val ranges = c.period.baselineRanges(today)
                    val first = ranges.map { (f, t) -> addItem(c.accountId, f, t) }.first()
                    baselineIdx[i] = first until first + ranges.size
                }
            }

            val arr = JSONArray(call("widget_stats", JSONObject().put("items", items)))
            fun statsAt(i: Int): AccountStats {
                val o = arr.getJSONObject(i)
                return AccountStats(
                    accountId = if (o.isNull("account_id")) null else o.getLong("account_id"),
                    accountName = o.optString("account_name"),
                    currency = o.optString("currency"),
                    inflow = o.getLong("inflow"),
                    outflow = o.getLong("outflow"),
                    net = o.getLong("net"),
                    balance = o.getLong("balance"),
                )
            }
            cards.mapIndexed { i, c ->
                val stats = statsAt(mainIdx[i])
                val comparison = baselineIdx[i]?.let { range ->
                    spendComparison(stats.outflow, range.map { statsAt(it).outflow }, c.period)
                }
                CardStats(stats, comparison)
            }
        }
}
