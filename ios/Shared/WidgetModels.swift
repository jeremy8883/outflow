import Foundation

// Port of the Android widget's pure logic (WidgetModels.kt). The Android
// widget renders a configurable LIST of cards per widget and needs layout
// packing (periodRuns/widgetColumns/widgetRows) plus a font-size setting;
// on iOS each widget instance is ONE card configured through the system's
// edit-widget UI, so none of that machinery ports — only the date maths,
// the comparison, the formatting and the deep link.

/// An inclusive (from, to) pair of ISO yyyy-MM-dd strings for the server's
/// date filters.
nonisolated struct IsoDateRange: Hashable {
    let from: String
    let to: String
}

/// The stat lines a card can show.
nonisolated enum StatField: String, CaseIterable, Codable {
    case accountName = "account_name"
    case inflow
    case outflow

    /// Spending vs the average of the three prior like-for-like windows
    /// (`Period.baselineRanges`) — "▲ 12% vs 3-mo avg".
    case compare

    /// The account's current running balance (all-time), not a period sum.
    case total

    var label: String {
        switch self {
        case .accountName: "Account name"
        case .inflow: "Inflow"
        case .outflow: "Outflow"
        case .compare: "Spending vs recent average"
        case .total: "Balance"
        }
    }
}

/// The time windows a card can summarise. Date ranges are computed in the
/// device's local calendar when the widget refreshes.
nonisolated enum Period: String, CaseIterable, Codable {
    case today
    case yesterday
    case thisWeek = "this_week"
    case last7Days = "last_7_days"
    case thisMonth = "this_month"
    case last30Days = "last_30_days"
    case thisYear = "this_year"
    case last365Days = "last_365_days"

    var label: String {
        switch self {
        case .today: "Today"
        case .yesterday: "Yesterday"
        case .thisWeek: "This week"
        case .last7Days: "Last 7 days"
        case .thisMonth: "This month"
        case .last30Days: "Last 30 days"
        case .thisYear: "This year"
        case .last365Days: "Last 365 days"
        }
    }

    func range(today: Date, calendar: Calendar = .current) -> IsoDateRange {
        let (from, to): (Date, Date) =
            switch self {
            case .today: (today, today)
            case .yesterday: (days(-1, from: today, calendar), days(-1, from: today, calendar))
            case .thisWeek: (startOfWeek(today, calendar), today)
            case .last7Days: (days(-6, from: today, calendar), today)
            case .thisMonth: (startOfMonth(today, calendar), today)
            case .last30Days: (days(-29, from: today, calendar), today)
            case .thisYear: (startOfYear(today, calendar), today)
            case .last365Days: (days(-364, from: today, calendar), today)
            }
        return IsoDateRange(from: iso(from, calendar), to: iso(to, calendar))
    }

    /// Short tag for the comparison line, e.g. "▲ 12% vs 3-mo avg".
    var comparisonLabel: String {
        switch self {
        case .today, .yesterday: "vs 30-day avg"
        case .thisWeek: "vs 3-wk avg"
        case .last7Days: "vs prior 7d avg"
        case .thisMonth: "vs 3-mo avg"
        case .last30Days: "vs prior 30d avg"
        case .thisYear: "vs 3-yr avg"
        case .last365Days: "vs prior 365d avg"
        }
    }

    /// How many days of baseline one day of the current window compares
    /// against — `spendComparison` divides each baseline window's outflow by
    /// this. 1 for the like-for-like windows; 30 for the single-day periods,
    /// whose lone baseline window is a trailing month read as a daily
    /// average.
    var baselineWindowDays: Int64 {
        switch self {
        case .today, .yesterday: 30
        default: 1
        }
    }

    /// The windows behind the comparison line. The single-day periods
    /// baseline against ONE trailing 30-day window, read as a daily average
    /// via `baselineWindowDays` (three single days was too twitchy a base).
    /// Every other period uses three like-for-like windows: calendar periods
    /// compare the same elapsed span (on July 12 "this month" compares to
    /// Apr/May/Jun 1st–12th — against *full* prior months the line would
    /// read "under average" until the 30th); rolling periods use the three
    /// windows immediately before the current one.
    func baselineRanges(today: Date, calendar: Calendar = .current) -> [IsoDateRange] {
        let windows: [(Date, Date)] =
            switch self {
            case .today:
                [(days(-30, from: today, calendar), days(-1, from: today, calendar))]
            case .yesterday: {
                let y = days(-1, from: today, calendar)
                return [(days(-30, from: y, calendar), days(-1, from: y, calendar))]
            }()
            case .thisWeek: (1...3).map { k in
                (
                    calendar.date(byAdding: .weekOfYear, value: -k, to: startOfWeek(today, calendar))!,
                    calendar.date(byAdding: .weekOfYear, value: -k, to: today)!
                )
            }
            // Calendar's month/year subtraction clamps the day, so a Jul 31
            // baseline ends Jun 30 rather than skipping the month.
            case .thisMonth: (1...3).map { k in
                let m = calendar.date(byAdding: .month, value: -k, to: today)!
                return (startOfMonth(m, calendar), m)
            }
            case .thisYear: (1...3).map { k in
                let y = calendar.date(byAdding: .year, value: -k, to: today)!
                return (startOfYear(y, calendar), y)
            }
            case .last7Days: (1...3).map { windowBack(today, days: 7, k: $0, calendar) }
            case .last30Days: (1...3).map { windowBack(today, days: 30, k: $0, calendar) }
            case .last365Days: (1...3).map { windowBack(today, days: 365, k: $0, calendar) }
            }
        return windows.map { IsoDateRange(from: iso($0.0, calendar), to: iso($0.1, calendar)) }
    }
}

/// The k-th `days`-long window before the current rolling one — contiguous
/// and non-overlapping.
private nonisolated func windowBack(_ today: Date, days count: Int, k: Int, _ calendar: Calendar) -> (Date, Date) {
    let to = days(-(count * k), from: today, calendar)
    return (days(-(count - 1), from: to, calendar), to)
}

private nonisolated func days(_ n: Int, from date: Date, _ calendar: Calendar) -> Date {
    calendar.date(byAdding: .day, value: n, to: date)!
}

private nonisolated func startOfWeek(_ date: Date, _ calendar: Calendar) -> Date {
    calendar.dateInterval(of: .weekOfYear, for: date)!.start
}

private nonisolated func startOfMonth(_ date: Date, _ calendar: Calendar) -> Date {
    calendar.dateInterval(of: .month, for: date)!.start
}

private nonisolated func startOfYear(_ date: Date, _ calendar: Calendar) -> Date {
    calendar.dateInterval(of: .year, for: date)!.start
}

private nonisolated func iso(_ date: Date, _ calendar: Calendar) -> String {
    // Manual formatting from components sidesteps DateFormatter's independent
    // timezone/calendar state — the calendar passed in is the whole truth.
    let c = calendar.dateComponents([.year, .month, .day], from: date)
    return String(format: "%04d-%02d-%02d", c.year!, c.month!, c.day!)
}

/// One configured widget. `accountId` nil = the "All cash-flow accounts"
/// card (the server sums default-currency, non-investment accounts).
nonisolated struct WidgetCard: Hashable, Codable {
    var accountId: Int64?
    var accountName: String
    var period: Period
    var fields: Set<StatField>

    /// Label for the all-accounts picker entry / card heading.
    static let allAccountsLabel = "All cash-flow accounts"

    /// The in-app path a card tap opens: the transactions page filtered to
    /// the card's account over the card's period — the same filters its stats
    /// were computed with (`?range=` is the page's "from_to" serialization).
    /// The all-accounts card omits `account`, landing on the page's
    /// all-accounts cash-flow view (which excludes investment kinds, like the
    /// server does).
    func transactionsDeepLink(today: Date, calendar: Calendar = .current) -> String {
        let r = period.range(today: today, calendar: calendar)
        let account = accountId.map { "account=\($0)&" } ?? ""
        return "/transactions?\(account)range=\(r.from)_\(r.to)"
    }
}

/// Format signed integer cents for display with the locale's digit grouping,
/// e.g. 123456789 -> "1,234,567.89" (or "1.234.567,89" under a de locale).
nonisolated func formatCents(_ cents: Int64, locale: Locale = .current) -> String {
    let formatter = NumberFormatter()
    formatter.numberStyle = .decimal
    formatter.locale = locale
    formatter.minimumFractionDigits = 2
    formatter.maximumFractionDigits = 2
    return formatter.string(from: NSDecimalNumber(decimal: Decimal(cents) / 100))!
}

/// The comparison line's payload: percent above (+) / below (−) the baseline
/// average, with the period-appropriate tag.
nonisolated struct SpendComparison: Hashable, Codable {
    let pct: Int64
    let label: String
}

/// Compare a period's outflow to the mean of its baseline windows' outflows,
/// scaled down to the current window's length (`Period.baselineWindowDays` —
/// the single-day periods baseline against a whole trailing month). Nil when
/// there's no baseline spend at all (a percent of zero history is noise, not
/// signal).
nonisolated func spendComparison(
    outflow: Int64,
    baselineOutflows: [Int64],
    period: Period
) -> SpendComparison? {
    if baselineOutflows.isEmpty { return nil }
    let avg = baselineOutflows.reduce(0, +) / (Int64(baselineOutflows.count) * period.baselineWindowDays)
    if avg <= 0 { return nil }
    return SpendComparison(pct: (outflow - avg) * 100 / avg, label: period.comparisonLabel)
}

// --- Layout (the list widget) -------------------------------------------
// Port of the Android widget's packing logic, used by the multi-card
// "Account cards" widget. iOS widgets can't scroll, so cards past the frame
// are simply cut off — the card list is kept short by the user.

/// A card keeping its position in the configured list — which is also its
/// position in the fetched stats.
nonisolated struct IndexedCard: Hashable {
    let index: Int
    let card: WidgetCard
}

/// A run of consecutive cards sharing a `Period` — one widget heading.
nonisolated struct PeriodRun: Hashable {
    let period: Period
    var cards: [IndexedCard]
}

/// Split `cards` into runs of consecutive same-period cards, preserving the
/// configured order — the widget renders one period heading per run. Order
/// wins over grouping: a period interrupted by another gets a second heading
/// rather than having its cards pulled together.
nonisolated func periodRuns(_ cards: [WidgetCard]) -> [PeriodRun] {
    var runs: [PeriodRun] = []
    for (i, card) in cards.enumerated() {
        let indexed = IndexedCard(index: i, card: card)
        if var last = runs.last, last.period == card.period {
            last.cards.append(indexed)
            runs[runs.count - 1] = last
        } else {
            runs.append(PeriodRun(period: card.period, cards: [indexed]))
        }
    }
    return runs
}

/// A card column narrower than this squashes amounts into wrapping. (The
/// Android constant is 280dp for its larger fonts; the iOS cards render in
/// .caption, so half that reads fine.)
nonisolated let defaultMinCardWidth: CGFloat = 150

/// How many cards sit side by side in a frame `width` points wide: one per
/// `minCardWidth` of room, capped at 3 and at the card count itself.
nonisolated func widgetColumns(width: CGFloat, cardCount: Int, minCardWidth: CGFloat = defaultMinCardWidth) -> Int {
    max(1, min(Int(width / minCardWidth), 3, max(1, cardCount)))
}

/// One grid slot: a card (keeping its stats index) plus the period heading
/// rendered above it — the run's label on its first card, nil on the rest.
nonisolated struct WidgetSlot: Hashable {
    let card: IndexedCard
    let heading: String?
}

/// Pack `runs` into rows of up to `cols` slots. A whole run joins the current
/// row when all its cards fit in the leftover slots — so one-card groups like
/// Today and Yesterday sit side by side, each under its own heading — and
/// otherwise starts a fresh row; a run wider than `cols` chunks across full
/// rows with the heading only on its first card.
nonisolated func widgetRows(_ runs: [PeriodRun], cols: Int) -> [[WidgetSlot]] {
    var rows: [[WidgetSlot]] = []
    var row: [WidgetSlot] = []
    for run in runs {
        if !row.isEmpty && row.count + run.cards.count > cols {
            rows.append(row)
            row = []
        }
        for (i, indexed) in run.cards.enumerated() {
            row.append(WidgetSlot(card: indexed, heading: i == 0 ? run.period.label : nil))
            if row.count == cols {
                rows.append(row)
                row = []
            }
        }
    }
    if !row.isEmpty { rows.append(row) }
    return rows
}
