package net.jeremycasey.outflow.summary

import net.jeremycasey.outflow.widget.DailySummary
import net.jeremycasey.outflow.widget.formatCents

/**
 * Notification copy for the nightly summary — pure string building, kept out
 * of the receiver so it's JVM-unit-testable.
 */
object DailySummaryFormat {
    fun title(s: DailySummary): String =
        if (s.spent == 0L) {
            "No spending today"
        } else {
            "Spent ${s.currency} ${formatCents(s.spent)} today"
        }

    /** Body line(s): the numbers, then the AI note (when the server sent one)
     *  on its own line — visible in full via BigTextStyle. */
    fun body(s: DailySummary): String {
        val txs = if (s.txCount == 1L) "1 transaction" else "${s.txCount} transactions"
        val lines = mutableListOf(
            "$txs · 30-day average ${s.currency} ${formatCents(s.avgSpent30d)}/day",
        )
        s.aiMessage?.let { lines += it }
        return lines.joinToString("\n")
    }
}
