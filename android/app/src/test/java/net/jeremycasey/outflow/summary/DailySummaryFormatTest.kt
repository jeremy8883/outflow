package net.jeremycasey.outflow.summary

import net.jeremycasey.outflow.widget.DailySummary
import org.junit.Assert.assertEquals
import org.junit.Test

class DailySummaryFormatTest {
    private fun summary(
        spent: Long = 6_550,
        txCount: Long = 2,
        avg: Long = 12_005,
        ai: String? = null,
    ) = DailySummary(
        date = "2026-07-09",
        currency = "AUD",
        spent = spent,
        txCount = txCount,
        avgSpent30d = avg,
        aiMessage = ai,
    )

    @Test
    fun `title carries the day's spend`() {
        assertEquals("Spent AUD 65.50 today", DailySummaryFormat.title(summary()))
        assertEquals("No spending today", DailySummaryFormat.title(summary(spent = 0)))
    }

    @Test
    fun `body shows count and average, ai note on its own line`() {
        assertEquals(
            "2 transactions · 30-day average AUD 120.05/day",
            DailySummaryFormat.body(summary()),
        )
        assertEquals(
            "1 transaction · 30-day average AUD 120.05/day\nA quiet day — well under your average.",
            DailySummaryFormat.body(summary(txCount = 1, ai = "A quiet day — well under your average.")),
        )
    }
}
