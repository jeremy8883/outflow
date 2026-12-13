package net.jeremycasey.outflow.widget

import java.time.LocalDate
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Test

class WidgetModelsTest {
    @Test
    fun `formatCents groups thousands`() {
        assertEquals("1,234,567.89", formatCents(123_456_789, Locale.US))
        assertEquals("1,000.00", formatCents(100_000, Locale.US))
    }

    @Test
    fun `formatCents keeps small and negative amounts sane`() {
        assertEquals("0.05", formatCents(5, Locale.US))
        assertEquals("0.00", formatCents(0, Locale.US))
        assertEquals("-1,234.50", formatCents(-123_450, Locale.US))
    }

    @Test
    fun `formatCents follows the locale's separators`() {
        assertEquals("1.234.567,89", formatCents(123_456_789, Locale.GERMANY))
    }

    @Test
    fun `columns grow with width, capped at 3 and at the card count`() {
        assertEquals(1, widgetColumns(200f, cardCount = 5)) // narrower than one min-width card
        assertEquals(1, widgetColumns(559f, cardCount = 5))
        assertEquals(2, widgetColumns(560f, cardCount = 5))
        assertEquals(3, widgetColumns(1400f, cardCount = 5)) // capped at 3
        assertEquals(2, widgetColumns(1400f, cardCount = 2)) // capped at the card count
        assertEquals(1, widgetColumns(1400f, cardCount = 0))
    }

    @Test
    fun `font size resolves from its stored key, defaulting to medium`() {
        assertEquals(WidgetFontSize.SMALL, WidgetFontSize.fromKey("small"))
        assertEquals(WidgetFontSize.LARGE, WidgetFontSize.fromKey("large"))
        // Pre-setting widgets have no stored key — medium keeps them unchanged.
        assertEquals(WidgetFontSize.MEDIUM, WidgetFontSize.fromKey(null))
        assertEquals(WidgetFontSize.MEDIUM, WidgetFontSize.fromKey("garbage"))
    }

    @Test
    fun `deep link carries the account and the period's range`() {
        val card = WidgetCard(3, "Everyday", Period.THIS_MONTH, setOf(StatField.TOTAL))
        assertEquals(
            "/transactions?account=3&range=2026-07-01_2026-07-10",
            card.transactionsDeepLink(LocalDate.of(2026, 7, 10)),
        )
    }

    @Test
    fun `all-accounts deep link omits the account param`() {
        val card = WidgetCard(null, "All accounts", Period.LAST_7_DAYS, setOf(StatField.OUTFLOW))
        assertEquals(
            "/transactions?range=2026-07-04_2026-07-10",
            card.transactionsDeepLink(LocalDate.of(2026, 7, 10)),
        )
    }

    @Test
    fun `today and yesterday are single-day ranges`() {
        assertEquals("2026-07-10" to "2026-07-10", Period.TODAY.range(LocalDate.of(2026, 7, 10)))
        assertEquals("2026-07-09" to "2026-07-09", Period.YESTERDAY.range(LocalDate.of(2026, 7, 10)))
        // Yesterday's deep link filters to yesterday, not today.
        val card = WidgetCard(3, "Everyday", Period.YESTERDAY, setOf(StatField.OUTFLOW))
        assertEquals(
            "/transactions?account=3&range=2026-07-09_2026-07-09",
            card.transactionsDeepLink(LocalDate.of(2026, 7, 10)),
        )
    }

    @Test
    fun `single-day baselines are the trailing 30 days before the day in question`() {
        assertEquals(
            listOf("2026-06-10" to "2026-07-09"),
            Period.TODAY.baselineRanges(LocalDate.of(2026, 7, 10)),
        )
        assertEquals(
            listOf("2026-06-09" to "2026-07-08"),
            Period.YESTERDAY.baselineRanges(LocalDate.of(2026, 7, 10)),
        )
    }

    @Test
    fun `single-day comparison reads its 30-day baseline as a daily average`() {
        // 60,000 over 30 days → 2,000/day; spent 2,500 today → 25% over.
        val cmp = spendComparison(2_500, listOf(60_000), Period.TODAY)
        assertEquals(25L, cmp!!.pct)
        assertEquals("vs 30-day avg", cmp.label)
    }

    @Test
    fun `this-month baselines are the same elapsed span of the prior 3 months`() {
        assertEquals(
            listOf(
                "2026-06-01" to "2026-06-12",
                "2026-05-01" to "2026-05-12",
                "2026-04-01" to "2026-04-12",
            ),
            Period.THIS_MONTH.baselineRanges(LocalDate.of(2026, 7, 12)),
        )
    }

    @Test
    fun `month-end baselines clamp to shorter months`() {
        assertEquals(
            listOf(
                "2026-06-01" to "2026-06-30",
                "2026-05-01" to "2026-05-31",
                "2026-04-01" to "2026-04-30",
            ),
            Period.THIS_MONTH.baselineRanges(LocalDate.of(2026, 7, 31)),
        )
    }

    @Test
    fun `this-year baselines are the same elapsed span of prior years`() {
        assertEquals(
            listOf(
                "2025-01-01" to "2025-07-12",
                "2024-01-01" to "2024-07-12",
                "2023-01-01" to "2023-07-12",
            ),
            Period.THIS_YEAR.baselineRanges(LocalDate.of(2026, 7, 12)),
        )
    }

    @Test
    fun `rolling baselines tile backwards without gaps or overlap`() {
        assertEquals(
            listOf(
                "2026-06-27" to "2026-07-03",
                "2026-06-20" to "2026-06-26",
                "2026-06-13" to "2026-06-19",
            ),
            Period.LAST_7_DAYS.baselineRanges(LocalDate.of(2026, 7, 10)),
        )
    }

    @Test
    fun `spend comparison is a signed percent against the baseline mean`() {
        // avg = 1,000; spent 1,123 → 12% over (truncated).
        val over = spendComparison(1_123, listOf(900, 1_000, 1_100), Period.THIS_MONTH)
        assertEquals(12L, over!!.pct)
        assertEquals("vs 3-mo avg", over.label)

        val under = spendComparison(800, listOf(900, 1_000, 1_100), Period.THIS_WEEK)
        assertEquals(-20L, under!!.pct)
        assertEquals("vs 3-wk avg", under.label)
    }

    @Test
    fun `spend comparison stays silent without history`() {
        assertEquals(null, spendComparison(1_000, listOf(0, 0, 0), Period.THIS_MONTH))
        assertEquals(null, spendComparison(1_000, emptyList(), Period.THIS_MONTH))
    }

    private fun card(name: String, period: Period) =
        WidgetCard(1, name, period, setOf(StatField.OUTFLOW))

    @Test
    fun `consecutive same-period cards share one heading`() {
        val cards = listOf(
            card("a", Period.TODAY),
            card("b", Period.THIS_MONTH),
            card("c", Period.THIS_MONTH),
        )
        val runs = periodRuns(cards)
        assertEquals(listOf(Period.TODAY, Period.THIS_MONTH), runs.map { it.period })
        // Original positions survive — they index the fetched stats.
        assertEquals(listOf(listOf(0), listOf(1, 2)), runs.map { r -> r.cards.map { it.index } })
        assertEquals(listOf("b", "c"), runs[1].cards.map { it.value.accountName })
    }

    @Test
    fun `card order wins over grouping - an interrupted period repeats its heading`() {
        val cards = listOf(
            card("a", Period.THIS_MONTH),
            card("b", Period.TODAY),
            card("c", Period.THIS_MONTH),
        )
        assertEquals(
            listOf(Period.THIS_MONTH, Period.TODAY, Period.THIS_MONTH),
            periodRuns(cards).map { it.period },
        )
    }

    @Test
    fun `small groups pack side by side, each under its own heading`() {
        val runs = periodRuns(listOf(card("a", Period.TODAY), card("b", Period.YESTERDAY)))
        val rows = widgetRows(runs, cols = 2)
        assertEquals(1, rows.size)
        assertEquals(listOf("Today", "Yesterday"), rows[0].map { it.heading })
        assertEquals(listOf(0, 1), rows[0].map { it.card.index })
    }

    @Test
    fun `a group that doesn't fit the leftover slots starts a fresh row`() {
        val runs = periodRuns(
            listOf(
                card("a", Period.TODAY),
                card("b", Period.THIS_MONTH),
                card("c", Period.THIS_MONTH),
            ),
        )
        val rows = widgetRows(runs, cols = 2)
        assertEquals(listOf(1, 2), rows.map { it.size })
        assertEquals(listOf("This month", null), rows[1].map { it.heading })
    }

    @Test
    fun `a group joins a partly filled row when it fits entirely`() {
        val runs = periodRuns(
            listOf(
                card("a", Period.THIS_MONTH),
                card("b", Period.THIS_MONTH),
                card("c", Period.TODAY),
            ),
        )
        val rows = widgetRows(runs, cols = 3)
        assertEquals(1, rows.size)
        assertEquals(listOf("This month", null, "Today"), rows[0].map { it.heading })
    }

    @Test
    fun `a group wider than the columns chunks across rows, heading only on its first card`() {
        val runs = periodRuns((1..3).map { card("a$it", Period.THIS_WEEK) })
        val rows = widgetRows(runs, cols = 2)
        assertEquals(listOf(2, 1), rows.map { it.size })
        assertEquals(listOf("This week", null), rows[0].map { it.heading })
        // Continuation row carries no heading at all.
        assertEquals(listOf<String?>(null), rows[1].map { it.heading })
        assertEquals(listOf(0, 1, 2), rows.flatten().map { it.card.index })
    }

    @Test
    fun `one column stacks every card, headings on each run's first`() {
        val runs = periodRuns(listOf(card("a", Period.TODAY), card("b", Period.YESTERDAY)))
        val rows = widgetRows(runs, cols = 1)
        assertEquals(listOf(1, 1), rows.map { it.size })
        assertEquals(listOf("Today", "Yesterday"), rows.flatten().map { it.heading })
        assertEquals(emptyList<List<WidgetSlot>>(), widgetRows(emptyList(), cols = 2))
    }

    @Test
    fun `a single shared period is one run, and no cards is none`() {
        val cards = listOf(card("a", Period.TODAY), card("b", Period.TODAY))
        val runs = periodRuns(cards)
        assertEquals(1, runs.size)
        assertEquals(listOf(0, 1), runs[0].cards.map { it.index })
        assertEquals(emptyList<PeriodRun>(), periodRuns(emptyList()))
    }
}
