package net.jeremycasey.outflow.summary

import org.junit.Assert.assertEquals
import org.junit.Test
import java.time.ZoneId
import java.time.ZonedDateTime

class DailySummarySchedulerTest {
    private val zone = ZoneId.of("Australia/Sydney")
    private fun at(date: String, hour: Int, minute: Int = 0): ZonedDateTime =
        ZonedDateTime.of(2026, 7, date.toInt(), hour, minute, 0, 0, zone)

    @Test
    fun `before the picked time schedules for today`() {
        assertEquals(at("09", 21), DailySummaryScheduler.nextRunAt(at("09", 14, 30), 21, 0))
        assertEquals(at("09", 7, 15), DailySummaryScheduler.nextRunAt(at("09", 7, 14), 7, 15))
    }

    @Test
    fun `after the picked time rolls to tomorrow`() {
        assertEquals(at("10", 21), DailySummaryScheduler.nextRunAt(at("09", 22, 5), 21, 0))
        assertEquals(at("10", 21, 30), DailySummaryScheduler.nextRunAt(at("09", 21, 45), 21, 30))
    }

    @Test
    fun `exactly the picked time rolls to tomorrow`() {
        // "Strictly after now" — an alarm set for this instant would misfire.
        assertEquals(at("10", 21), DailySummaryScheduler.nextRunAt(at("09", 21), 21, 0))
    }
}
