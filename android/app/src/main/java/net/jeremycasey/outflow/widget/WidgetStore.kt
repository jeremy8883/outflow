package net.jeremycasey.outflow.widget

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

/** The last successful fetch, redisplayed when a refresh fails. */
data class CachedStats(val stats: List<CardStats>, val defaultCurrency: String)

/**
 * Per-widget card configuration, stored as JSON in SharedPreferences keyed by
 * the AppWidget id. (Separate from [net.jeremycasey.outflow.AppPrefs], which
 * holds the server URL + token.) Alongside each config sits a cache of the
 * last successfully fetched stats, so a failed refresh can keep showing real
 * numbers instead of wiping the widget to an error.
 */
object WidgetStore {
    private const val NAME = "outflow_widgets"
    private fun key(appWidgetId: Int) = "cards_$appWidgetId"
    private fun statsKey(appWidgetId: Int) = "stats_$appWidgetId"
    private fun fontKey(appWidgetId: Int) = "font_$appWidgetId"

    fun load(context: Context, appWidgetId: Int): List<WidgetCard> {
        val raw = prefs(context).getString(key(appWidgetId), null) ?: return emptyList()
        return runCatching { parse(raw) }.getOrDefault(emptyList())
    }

    fun save(context: Context, appWidgetId: Int, cards: List<WidgetCard>) {
        prefs(context).edit()
            .putString(key(appWidgetId), serialize(cards))
            // Cached stats pair positionally with the cards — a reconfigure
            // would show the old accounts' numbers under the new headings.
            .remove(statsKey(appWidgetId))
            .apply()
    }

    fun remove(context: Context, appWidgetId: Int) {
        prefs(context).edit()
            .remove(key(appWidgetId))
            .remove(statsKey(appWidgetId))
            .remove(fontKey(appWidgetId))
            .apply()
    }

    fun loadFontSize(context: Context, appWidgetId: Int): WidgetFontSize =
        WidgetFontSize.fromKey(prefs(context).getString(fontKey(appWidgetId), null))

    fun saveFontSize(context: Context, appWidgetId: Int, size: WidgetFontSize) {
        prefs(context).edit().putString(fontKey(appWidgetId), size.key).apply()
    }

    fun loadStats(context: Context, appWidgetId: Int): CachedStats? {
        val raw = prefs(context).getString(statsKey(appWidgetId), null) ?: return null
        return runCatching { parseStats(raw) }.getOrNull()
    }

    fun saveStats(context: Context, appWidgetId: Int, cached: CachedStats) {
        prefs(context).edit().putString(statsKey(appWidgetId), serializeStats(cached)).apply()
    }

    private fun prefs(context: Context) =
        context.applicationContext.getSharedPreferences(NAME, Context.MODE_PRIVATE)

    private fun serialize(cards: List<WidgetCard>): String {
        val arr = JSONArray()
        for (c in cards) {
            arr.put(
                JSONObject().apply {
                    // Absent key = the all-cash-flow-accounts card.
                    c.accountId?.let { put("accountId", it) }
                    put("accountName", c.accountName)
                    put("period", c.period.key)
                    put("fields", JSONArray(c.fields.map { it.key }))
                },
            )
        }
        return arr.toString()
    }

    private fun parse(raw: String): List<WidgetCard> {
        val arr = JSONArray(raw)
        val out = ArrayList<WidgetCard>(arr.length())
        for (i in 0 until arr.length()) {
            val o = arr.getJSONObject(i)
            val fieldsArr = o.optJSONArray("fields") ?: JSONArray()
            val fields = buildSet {
                for (j in 0 until fieldsArr.length()) {
                    StatField.fromKey(fieldsArr.getString(j))?.let { add(it) }
                }
            }
            out.add(
                WidgetCard(
                    accountId = if (o.has("accountId")) o.getLong("accountId") else null,
                    accountName = o.optString("accountName"),
                    period = Period.fromKey(o.optString("period")),
                    fields = fields.ifEmpty { setOf(StatField.TOTAL) },
                ),
            )
        }
        return out
    }

    private fun serializeStats(cached: CachedStats): String {
        val arr = JSONArray()
        for (cs in cached.stats) {
            arr.put(
                JSONObject().apply {
                    cs.stats.accountId?.let { put("accountId", it) }
                    put("accountName", cs.stats.accountName)
                    put("currency", cs.stats.currency)
                    put("inflow", cs.stats.inflow)
                    put("outflow", cs.stats.outflow)
                    put("net", cs.stats.net)
                    put("balance", cs.stats.balance)
                    cs.comparison?.let {
                        put("comparison", JSONObject().put("pct", it.pct).put("label", it.label))
                    }
                },
            )
        }
        return JSONObject()
            .put("defaultCurrency", cached.defaultCurrency)
            .put("stats", arr)
            .toString()
    }

    private fun parseStats(raw: String): CachedStats {
        val o = JSONObject(raw)
        val arr = o.getJSONArray("stats")
        val stats = (0 until arr.length()).map { i ->
            val s = arr.getJSONObject(i)
            CardStats(
                stats = AccountStats(
                    accountId = if (s.has("accountId")) s.getLong("accountId") else null,
                    accountName = s.optString("accountName"),
                    currency = s.optString("currency"),
                    inflow = s.getLong("inflow"),
                    outflow = s.getLong("outflow"),
                    net = s.getLong("net"),
                    balance = s.getLong("balance"),
                ),
                comparison = s.optJSONObject("comparison")?.let {
                    SpendComparison(pct = it.getLong("pct"), label = it.getString("label"))
                },
            )
        }
        return CachedStats(stats = stats, defaultCurrency = o.getString("defaultCurrency"))
    }
}
