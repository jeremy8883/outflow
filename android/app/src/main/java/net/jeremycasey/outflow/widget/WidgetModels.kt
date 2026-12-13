package net.jeremycasey.outflow.widget

import java.math.BigDecimal
import java.text.DecimalFormat
import java.text.DecimalFormatSymbols
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.temporal.WeekFields
import java.util.Locale

/** The stat columns a card can show. */
enum class StatField(val key: String, val label: String) {
    ACCOUNT_NAME("account_name", "Account name"),
    INFLOW("inflow", "Inflow"),
    OUTFLOW("outflow", "Outflow"),

    /** Spending vs the average of the three prior like-for-like windows
     *  ([Period.baselineRanges]) — "▲ 12% vs 3-mo avg". */
    COMPARE("compare", "Spending vs recent average"),

    /** The account's current running balance (all-time), not a period sum. */
    TOTAL("total", "Balance");

    companion object {
        fun fromKey(k: String) = entries.firstOrNull { it.key == k }
    }
}

/** The time windows a card can summarise. Date ranges are computed in the
 *  device's local time when the widget refreshes. */
enum class Period(val key: String, val label: String) {
    TODAY("today", "Today"),
    YESTERDAY("yesterday", "Yesterday"),
    THIS_WEEK("this_week", "This week"),
    LAST_7_DAYS("last_7_days", "Last 7 days"),
    THIS_MONTH("this_month", "This month"),
    LAST_30_DAYS("last_30_days", "Last 30 days"),
    THIS_YEAR("this_year", "This year"),
    LAST_365_DAYS("last_365_days", "Last 365 days");

    /** (from, to) as ISO yyyy-MM-dd strings for the server's date filters. */
    fun range(today: LocalDate = LocalDate.now()): Pair<String, String> {
        val (from, to) = when (this) {
            TODAY -> today to today
            YESTERDAY -> today.minusDays(1).let { it to it }
            THIS_WEEK -> today.with(WeekFields.of(Locale.getDefault()).dayOfWeek(), 1) to today
            LAST_7_DAYS -> today.minusDays(6) to today
            THIS_MONTH -> today.withDayOfMonth(1) to today
            LAST_30_DAYS -> today.minusDays(29) to today
            THIS_YEAR -> today.withDayOfYear(1) to today
            LAST_365_DAYS -> today.minusDays(364) to today
        }
        val fmt = DateTimeFormatter.ISO_LOCAL_DATE
        return from.format(fmt) to to.format(fmt)
    }

    /** Short tag for the comparison line, e.g. "▲ 12% vs 3-mo avg". */
    val comparisonLabel: String
        get() = when (this) {
            TODAY, YESTERDAY -> "vs 30-day avg"
            THIS_WEEK -> "vs 3-wk avg"
            LAST_7_DAYS -> "vs prior 7d avg"
            THIS_MONTH -> "vs 3-mo avg"
            LAST_30_DAYS -> "vs prior 30d avg"
            THIS_YEAR -> "vs 3-yr avg"
            LAST_365_DAYS -> "vs prior 365d avg"
        }

    /** How many days of baseline one day of the current window compares
     *  against — [spendComparison] divides each baseline window's outflow by
     *  this. 1 for the like-for-like windows; 30 for the single-day periods,
     *  whose lone baseline window is a trailing month read as a daily
     *  average. */
    val baselineWindowDays: Long
        get() = when (this) {
            TODAY, YESTERDAY -> 30L
            else -> 1L
        }

    /** The windows behind the comparison line. The single-day periods
     *  baseline against ONE trailing 30-day window, read as a daily average
     *  via [baselineWindowDays] (three single days was too twitchy a base).
     *  Every other period uses three like-for-like windows: calendar periods
     *  compare the same elapsed span (on July 12 "this month" compares to
     *  Apr/May/Jun 1st–12th — against *full* prior months the line would
     *  read "under average" until the 30th); rolling periods use the three
     *  windows immediately before the current one. */
    fun baselineRanges(today: LocalDate = LocalDate.now()): List<Pair<String, String>> {
        val windows = when (this) {
            TODAY -> listOf(today.minusDays(30) to today.minusDays(1))
            YESTERDAY -> today.minusDays(1).let { listOf(it.minusDays(30) to it.minusDays(1)) }
            THIS_WEEK -> (1..3L).map { k ->
                val start = today.with(WeekFields.of(Locale.getDefault()).dayOfWeek(), 1)
                start.minusWeeks(k) to today.minusWeeks(k)
            }
            // minusMonths/minusYears clamp the day, so a Jul 31 baseline
            // ends Jun 30 rather than skipping the month.
            THIS_MONTH -> (1..3L).map { k -> today.minusMonths(k).let { it.withDayOfMonth(1) to it } }
            THIS_YEAR -> (1..3L).map { k -> today.minusYears(k).let { it.withDayOfYear(1) to it } }
            LAST_7_DAYS -> (1..3L).map { k -> windowBack(today, 7, k) }
            LAST_30_DAYS -> (1..3L).map { k -> windowBack(today, 30, k) }
            LAST_365_DAYS -> (1..3L).map { k -> windowBack(today, 365, k) }
        }
        val fmt = DateTimeFormatter.ISO_LOCAL_DATE
        return windows.map { (from, to) -> from.format(fmt) to to.format(fmt) }
    }

    companion object {
        fun fromKey(k: String) = entries.firstOrNull { it.key == k } ?: THIS_MONTH

        /** The k-th `days`-long window before the current rolling one —
         *  contiguous and non-overlapping. */
        private fun windowBack(today: LocalDate, days: Long, k: Long): Pair<LocalDate, LocalDate> {
            val to = today.minusDays(days * k)
            return to.minusDays(days - 1) to to
        }
    }
}

/** One composable card on the widget. [accountId] `null` = the "All cash-flow
 *  accounts" card (the server sums default-currency, non-investment accounts). */
data class WidgetCard(
    val accountId: Long?,
    val accountName: String,
    val period: Period,
    val fields: Set<StatField>,
)

/** Label for the all-accounts picker entry / card heading. */
const val ALL_ACCOUNTS_LABEL = "All cash-flow accounts"

/** A run of consecutive cards sharing a [Period] — one widget heading. Each
 *  card keeps its position in the configured list ([IndexedValue.index]),
 *  which is also its position in the fetched stats. */
data class PeriodRun(val period: Period, val cards: List<IndexedValue<WidgetCard>>)

/** Split [cards] into runs of consecutive same-period cards, preserving the
 *  configured order — the widget renders one period heading per run. Order
 *  wins over grouping: a period interrupted by another gets a second heading
 *  rather than having its cards pulled together. */
fun periodRuns(cards: List<WidgetCard>): List<PeriodRun> {
    val runs = mutableListOf<PeriodRun>()
    for (iv in cards.withIndex()) {
        val last = runs.lastOrNull()
        if (last != null && last.period == iv.value.period) {
            runs[runs.lastIndex] = last.copy(cards = last.cards + iv)
        } else {
            runs.add(PeriodRun(iv.value.period, listOf(iv)))
        }
    }
    return runs
}

/** Format signed integer cents for display with the locale's digit grouping,
 *  e.g. 123456789 -> "1,234,567.89" (or "1.234.567,89" under a de locale). */
fun formatCents(cents: Long, locale: Locale = Locale.getDefault()): String =
    DecimalFormat("#,##0.00", DecimalFormatSymbols(locale))
        .format(BigDecimal(cents).movePointLeft(2))

/** The in-app path a card tap opens: the transactions page filtered to the
 *  card's account over the card's period — the same filters its stats were
 *  computed with (`?range=` is the page's "from_to" serialization). The
 *  all-accounts card omits `account`, landing on the page's all-accounts
 *  cash-flow view (which excludes investment kinds, like the server does). */
fun WidgetCard.transactionsDeepLink(today: LocalDate = LocalDate.now()): String {
    val (from, to) = period.range(today)
    val account = accountId?.let { "account=$it&" } ?: ""
    return "/transactions?${account}range=${from}_$to"
}

// --- Layout ------------------------------------------------------------------
// The widget fits its frame: wide frames lay cards out in columns and whatever
// doesn't fit vertically scrolls. Text size is a per-widget setting — an
// earlier fit-to-height auto-scaler was scrapped as too glitchy.

/** A card column narrower than this squashes amounts into wrapping.
 *  (140 looked fine on paper but cramped on a Galaxy Fold — err roomy.) */
const val MIN_CARD_WIDTH_DP = 280f

/** How many cards sit side by side in a frame [widthDp] wide: one per
 *  MIN_CARD_WIDTH_DP of room, capped at 3 (launcher cells are coarse — past
 *  that the columns read as clutter) and at the card count itself. */
fun widgetColumns(widthDp: Float, cardCount: Int): Int =
    (widthDp / MIN_CARD_WIDTH_DP).toInt()
        .coerceIn(1, 3)
        .coerceAtMost(maxOf(1, cardCount))

/** One grid slot: a card (keeping its stats index) plus the period heading
 *  rendered above it — the run's label on its first card, null on the rest. */
data class WidgetSlot(val card: IndexedValue<WidgetCard>, val heading: String?)

/** Pack [runs] into rows of up to [cols] slots. A whole run joins the current
 *  row when all its cards fit in the leftover slots — so one-card groups like
 *  Today and Yesterday sit side by side, each under its own heading — and
 *  otherwise starts a fresh row; a run wider than [cols] chunks across full
 *  rows with the heading only on its first card. */
fun widgetRows(runs: List<PeriodRun>, cols: Int): List<List<WidgetSlot>> {
    val rows = mutableListOf<List<WidgetSlot>>()
    var row = mutableListOf<WidgetSlot>()
    for (run in runs) {
        if (row.isNotEmpty() && row.size + run.cards.size > cols) {
            rows.add(row)
            row = mutableListOf()
        }
        for ((i, iv) in run.cards.withIndex()) {
            row.add(WidgetSlot(iv, heading = if (i == 0) run.period.label else null))
            if (row.size == cols) {
                rows.add(row)
                row = mutableListOf()
            }
        }
    }
    if (row.isNotEmpty()) rows.add(row)
    return rows
}

/** Per-widget text size, picked in the config screen. [bodySp] is the stat
 *  lines; [smallSp] the small print (period headings, stale notice). */
enum class WidgetFontSize(val key: String, val label: String, val bodySp: Float, val smallSp: Float) {
    SMALL("small", "Small", 11f, 9f),
    MEDIUM("medium", "Medium", 14f, 11f),
    LARGE("large", "Large", 17f, 13f);

    companion object {
        /** MEDIUM matches the pre-setting rendering, so existing widgets
         *  (no stored key) look unchanged. */
        fun fromKey(k: String?) = entries.firstOrNull { it.key == k } ?: MEDIUM
    }
}

/** The comparison line's payload: percent above (+) / below (−) the baseline
 *  average, with the period-appropriate tag. */
data class SpendComparison(val pct: Long, val label: String)

/** Compare a period's outflow to the mean of its baseline windows' outflows,
 *  scaled down to the current window's length ([Period.baselineWindowDays] —
 *  the single-day periods baseline against a whole trailing month). Null when
 *  there's no baseline spend at all (a percent of zero history is noise, not
 *  signal). */
fun spendComparison(
    outflow: Long,
    baselineOutflows: List<Long>,
    period: Period,
): SpendComparison? {
    if (baselineOutflows.isEmpty()) return null
    val avg = baselineOutflows.sum() / (baselineOutflows.size * period.baselineWindowDays)
    if (avg <= 0) return null
    return SpendComparison(pct = (outflow - avg) * 100 / avg, label = period.comparisonLabel)
}
