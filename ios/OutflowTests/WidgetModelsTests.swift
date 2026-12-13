import Foundation
import Testing
@testable import Outflow

/// Port of the Android `WidgetModelsTest` (JVM) — same cases, same names,
/// minus the multi-card layout/font tests (iOS configures one card per widget
/// instance, so periodRuns/widgetColumns/widgetRows never ported).
struct WidgetModelsTests {
    /// A fixed calendar so the tests don't drift with the machine: Gregorian,
    /// UTC, weeks starting Monday (what an AU device resolves to).
    private static let cal: Calendar = {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(identifier: "UTC")!
        c.firstWeekday = 2
        return c
    }()

    private func d(_ year: Int, _ month: Int, _ day: Int) -> Date {
        Self.cal.date(from: DateComponents(year: year, month: month, day: day))!
    }

    private func r(_ from: String, _ to: String) -> IsoDateRange {
        IsoDateRange(from: from, to: to)
    }

    private let us = Locale(identifier: "en_US")

    @Test func formatCentsGroupsThousands() {
        #expect(formatCents(123_456_789, locale: us) == "1,234,567.89")
        #expect(formatCents(100_000, locale: us) == "1,000.00")
    }

    @Test func formatCentsKeepsSmallAndNegativeAmountsSane() {
        #expect(formatCents(5, locale: us) == "0.05")
        #expect(formatCents(0, locale: us) == "0.00")
        #expect(formatCents(-123_450, locale: us) == "-1,234.50")
    }

    @Test func formatCentsFollowsTheLocalesSeparators() {
        #expect(formatCents(123_456_789, locale: Locale(identifier: "de_DE")) == "1.234.567,89")
    }

    @Test func deepLinkCarriesTheAccountAndThePeriodsRange() {
        let card = WidgetCard(accountId: 3, accountName: "Everyday", period: .thisMonth, fields: [.total])
        #expect(
            card.transactionsDeepLink(today: d(2026, 7, 10), calendar: Self.cal)
                == "/transactions?account=3&range=2026-07-01_2026-07-10"
        )
    }

    @Test func allAccountsDeepLinkOmitsTheAccountParam() {
        let card = WidgetCard(accountId: nil, accountName: "All accounts", period: .last7Days, fields: [.outflow])
        #expect(
            card.transactionsDeepLink(today: d(2026, 7, 10), calendar: Self.cal)
                == "/transactions?range=2026-07-04_2026-07-10"
        )
    }

    @Test func todayAndYesterdayAreSingleDayRanges() {
        #expect(Period.today.range(today: d(2026, 7, 10), calendar: Self.cal) == r("2026-07-10", "2026-07-10"))
        #expect(Period.yesterday.range(today: d(2026, 7, 10), calendar: Self.cal) == r("2026-07-09", "2026-07-09"))
        // Yesterday's deep link filters to yesterday, not today.
        let card = WidgetCard(accountId: 3, accountName: "Everyday", period: .yesterday, fields: [.outflow])
        #expect(
            card.transactionsDeepLink(today: d(2026, 7, 10), calendar: Self.cal)
                == "/transactions?account=3&range=2026-07-09_2026-07-09"
        )
    }

    @Test func thisWeekStartsOnTheCalendarsFirstWeekday() {
        // 2026-07-10 is a Friday; Monday-start weeks begin 2026-07-06.
        #expect(Period.thisWeek.range(today: d(2026, 7, 10), calendar: Self.cal) == r("2026-07-06", "2026-07-10"))
    }

    @Test func singleDayBaselinesAreTheTrailing30DaysBeforeTheDayInQuestion() {
        #expect(
            Period.today.baselineRanges(today: d(2026, 7, 10), calendar: Self.cal)
                == [r("2026-06-10", "2026-07-09")]
        )
        #expect(
            Period.yesterday.baselineRanges(today: d(2026, 7, 10), calendar: Self.cal)
                == [r("2026-06-09", "2026-07-08")]
        )
    }

    @Test func singleDayComparisonReadsIts30DayBaselineAsADailyAverage() {
        // 60,000 over 30 days → 2,000/day; spent 2,500 today → 25% over.
        let cmp = spendComparison(outflow: 2_500, baselineOutflows: [60_000], period: .today)
        #expect(cmp?.pct == 25)
        #expect(cmp?.label == "vs 30-day avg")
    }

    @Test func thisMonthBaselinesAreTheSameElapsedSpanOfThePrior3Months() {
        #expect(
            Period.thisMonth.baselineRanges(today: d(2026, 7, 12), calendar: Self.cal) == [
                r("2026-06-01", "2026-06-12"),
                r("2026-05-01", "2026-05-12"),
                r("2026-04-01", "2026-04-12"),
            ]
        )
    }

    @Test func monthEndBaselinesClampToShorterMonths() {
        #expect(
            Period.thisMonth.baselineRanges(today: d(2026, 7, 31), calendar: Self.cal) == [
                r("2026-06-01", "2026-06-30"),
                r("2026-05-01", "2026-05-31"),
                r("2026-04-01", "2026-04-30"),
            ]
        )
    }

    @Test func thisYearBaselinesAreTheSameElapsedSpanOfPriorYears() {
        #expect(
            Period.thisYear.baselineRanges(today: d(2026, 7, 12), calendar: Self.cal) == [
                r("2025-01-01", "2025-07-12"),
                r("2024-01-01", "2024-07-12"),
                r("2023-01-01", "2023-07-12"),
            ]
        )
    }

    @Test func rollingBaselinesTileBackwardsWithoutGapsOrOverlap() {
        #expect(
            Period.last7Days.baselineRanges(today: d(2026, 7, 10), calendar: Self.cal) == [
                r("2026-06-27", "2026-07-03"),
                r("2026-06-20", "2026-06-26"),
                r("2026-06-13", "2026-06-19"),
            ]
        )
    }

    @Test func thisWeekBaselinesAreTheSameElapsedSpanOfPriorWeeks() {
        // Friday July 10, Monday-start: this week began Jul 6; the three
        // baselines run Monday..Friday of the prior three weeks.
        #expect(
            Period.thisWeek.baselineRanges(today: d(2026, 7, 10), calendar: Self.cal) == [
                r("2026-06-29", "2026-07-03"),
                r("2026-06-22", "2026-06-26"),
                r("2026-06-15", "2026-06-19"),
            ]
        )
    }

    @Test func spendComparisonIsASignedPercentAgainstTheBaselineMean() {
        // avg = 1,000; spent 1,123 → 12% over (truncated).
        let over = spendComparison(outflow: 1_123, baselineOutflows: [900, 1_000, 1_100], period: .thisMonth)
        #expect(over?.pct == 12)
        #expect(over?.label == "vs 3-mo avg")

        let under = spendComparison(outflow: 800, baselineOutflows: [900, 1_000, 1_100], period: .thisWeek)
        #expect(under?.pct == -20)
        #expect(under?.label == "vs 3-wk avg")
    }

    @Test func spendComparisonStaysSilentWithoutHistory() {
        #expect(spendComparison(outflow: 1_000, baselineOutflows: [0, 0, 0], period: .thisMonth) == nil)
        #expect(spendComparison(outflow: 1_000, baselineOutflows: [], period: .thisMonth) == nil)
    }
}

/// Port of the Android layout cases, driving the multi-card "Account cards"
/// widget. The column tests pass Android's 280 min-width explicitly so the
/// original cases carry over verbatim (the iOS default is 150 — smaller
/// fonts).
struct WidgetLayoutTests {
    private func card(_ name: String, _ period: Period) -> WidgetCard {
        WidgetCard(accountId: 1, accountName: name, period: period, fields: [.outflow])
    }

    @Test func columnsGrowWithWidthCappedAt3AndAtTheCardCount() {
        #expect(widgetColumns(width: 200, cardCount: 5, minCardWidth: 280) == 1)
        #expect(widgetColumns(width: 559, cardCount: 5, minCardWidth: 280) == 1)
        #expect(widgetColumns(width: 560, cardCount: 5, minCardWidth: 280) == 2)
        #expect(widgetColumns(width: 1400, cardCount: 5, minCardWidth: 280) == 3)
        #expect(widgetColumns(width: 1400, cardCount: 2, minCardWidth: 280) == 2)
        #expect(widgetColumns(width: 1400, cardCount: 0, minCardWidth: 280) == 1)
    }

    @Test func consecutiveSamePeriodCardsShareOneHeading() {
        let cards = [card("a", .today), card("b", .thisMonth), card("c", .thisMonth)]
        let runs = periodRuns(cards)
        #expect(runs.map(\.period) == [.today, .thisMonth])
        // Original positions survive — they index the fetched stats.
        #expect(runs.map { $0.cards.map(\.index) } == [[0], [1, 2]])
        #expect(runs[1].cards.map(\.card.accountName) == ["b", "c"])
    }

    @Test func cardOrderWinsOverGroupingAnInterruptedPeriodRepeatsItsHeading() {
        let cards = [card("a", .thisMonth), card("b", .today), card("c", .thisMonth)]
        #expect(periodRuns(cards).map(\.period) == [.thisMonth, .today, .thisMonth])
    }

    @Test func smallGroupsPackSideBySideEachUnderItsOwnHeading() {
        let runs = periodRuns([card("a", .today), card("b", .yesterday)])
        let rows = widgetRows(runs, cols: 2)
        #expect(rows.count == 1)
        #expect(rows[0].map(\.heading) == ["Today", "Yesterday"])
        #expect(rows[0].map(\.card.index) == [0, 1])
    }

    @Test func aGroupThatDoesntFitTheLeftoverSlotsStartsAFreshRow() {
        let runs = periodRuns([card("a", .today), card("b", .thisMonth), card("c", .thisMonth)])
        let rows = widgetRows(runs, cols: 2)
        #expect(rows.map(\.count) == [1, 2])
        #expect(rows[1].map(\.heading) == ["This month", nil])
    }

    @Test func aGroupJoinsAPartlyFilledRowWhenItFitsEntirely() {
        let runs = periodRuns([card("a", .thisMonth), card("b", .thisMonth), card("c", .today)])
        let rows = widgetRows(runs, cols: 3)
        #expect(rows.count == 1)
        #expect(rows[0].map(\.heading) == ["This month", nil, "Today"])
    }

    @Test func aGroupWiderThanTheColumnsChunksAcrossRowsHeadingOnlyOnItsFirstCard() {
        let runs = periodRuns((1...3).map { card("a\($0)", .thisWeek) })
        let rows = widgetRows(runs, cols: 2)
        #expect(rows.map(\.count) == [2, 1])
        #expect(rows[0].map(\.heading) == ["This week", nil])
        // Continuation row carries no heading at all.
        #expect(rows[1].map(\.heading) == [nil])
        #expect(rows.flatMap { $0 }.map(\.card.index) == [0, 1, 2])
    }

    @Test func oneColumnStacksEveryCardHeadingsOnEachRunsFirst() {
        let runs = periodRuns([card("a", .today), card("b", .yesterday)])
        let rows = widgetRows(runs, cols: 1)
        #expect(rows.map(\.count) == [1, 1])
        #expect(rows.flatMap { $0 }.map(\.heading) == ["Today", "Yesterday"])
        #expect(widgetRows([], cols: 2).isEmpty)
    }

    @Test func aSingleSharedPeriodIsOneRunAndNoCardsIsNone() {
        let runs = periodRuns([card("a", .today), card("b", .today)])
        #expect(runs.count == 1)
        #expect(runs[0].cards.map(\.index) == [0, 1])
        #expect(periodRuns([]).isEmpty)
    }
}
