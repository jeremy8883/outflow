import AppIntents
import SwiftUI
import WidgetKit

/// The home-screen widget: the card list from the app's settings (Manage
/// widget cards) with period-run headings, packed into columns (`widgetRows`)
/// — the Android widget proper. Until the user configures anything it shows
/// `WidgetStore.defaultCards` (all cash-flow accounts: in/out/balance), so a
/// freshly added widget is useful with zero setup.
///
/// Data is fetched from the server on each timeline refresh; a failed refresh
/// falls back to the last good numbers plus a stale notice (`WidgetStore`),
/// so a flaky connection degrades to slightly-old stats rather than an
/// error-only widget. No scrolling on iOS — cards past the frame are cut
/// off, so the list is kept short by the user.

/// Parameterless by design: the card list lives in the app's settings,
/// shared by every instance of this widget — the system edit-widget UI can't
/// express a per-instance variable-length list.
struct CardsConfigurationIntent: WidgetConfigurationIntent {
    static let title: LocalizedStringResource = "Account cards"
    static let description = IntentDescription("The card list from Outflow's app settings.")
}

struct CardsProvider: AppIntentTimelineProvider {
    struct Entry: TimelineEntry {
        let date: Date
        let cards: [WidgetCard]
        let stats: [CardStats]?
        let defaultCurrency: String
        /// True when `stats` came from the cache after a failed refresh.
        let isStale: Bool
        /// The fetch failure, shown only when there's no cache to fall back on.
        let error: String?
    }

    func placeholder(in context: Context) -> Entry {
        // Redaction placeholder — believable numbers, never fetched.
        Entry(
            date: .now,
            cards: WidgetStore.defaultCards,
            stats: [
                CardStats(
                    stats: AccountStats(
                        accountId: nil, accountName: WidgetCard.allAccountsLabel, currency: "AUD",
                        inflow: 420_000, outflow: 180_000, net: 240_000, balance: 1_234_500
                    ),
                    comparison: nil
                ),
            ],
            defaultCurrency: "AUD",
            isStale: false,
            error: nil
        )
    }

    func snapshot(for configuration: CardsConfigurationIntent, in context: Context) async -> Entry {
        await load()
    }

    func timeline(for configuration: CardsConfigurationIntent, in context: Context) async -> Timeline<Entry> {
        // The system trims aggressive schedules to its refresh budget anyway;
        // half-hourly matches the Android widget's update period.
        Timeline(entries: [await load()], policy: .after(.now + 30 * 60))
    }

    private func load() async -> Entry {
        let cards = WidgetStore.effectiveCards()
        let api = OutflowApi()
        do {
            let stats = try await api.widgetStats(cards)
            let currency = try await api.defaultCurrency()
            WidgetStore.saveListStats(WidgetStore.CachedList(stats: stats, defaultCurrency: currency))
            return Entry(date: .now, cards: cards, stats: stats, defaultCurrency: currency, isStale: false, error: nil)
        } catch {
            // saveCards clears this cache on reconfigure, but stay defensive
            // about positional pairing.
            let cached = WidgetStore.loadListStats().flatMap { $0.stats.count == cards.count ? $0 : nil }
            return Entry(
                date: .now,
                cards: cards,
                stats: cached?.stats,
                defaultCurrency: cached?.defaultCurrency ?? "AUD",
                isStale: cached != nil,
                error: error.localizedDescription
            )
        }
    }
}

struct CardsWidgetEntryView: View {
    var entry: CardsProvider.Entry

    @Environment(\.widgetFamily) private var family

    var body: some View {
        Group {
            if entry.stats == nil, let error = entry.error {
                Text("Couldn't load: \(error)")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            } else {
                GeometryReader { geo in
                    let cols = widgetColumns(width: geo.size.width, cardCount: entry.cards.count)
                    let rows = widgetRows(periodRuns(entry.cards), cols: cols)
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(rows.enumerated()), id: \.offset) { r, row in
                            // Continuation chunks of a wide group have no
                            // headings — skip the strip so their cards sit flush.
                            if row.contains(where: { $0.heading != nil }) {
                                gridRow(row, cols: cols, topPadding: r == 0 ? 0 : 6) { slot in
                                    Text(slot.heading ?? " ")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                }
                            }
                            gridRow(row, cols: cols, topPadding: 0) { slot in
                                // Per-card Links only work in medium/large;
                                // the small family gets one whole-widget tap
                                // target via .widgetURL below.
                                if family == .systemSmall {
                                    cardLines(slot)
                                } else {
                                    Link(destination: deepLinkURL(slot.card.card, today: entry.date)) {
                                        cardLines(slot)
                                    }
                                }
                            }
                        }
                        Spacer(minLength: 0)
                        if entry.isStale {
                            StaleNotice()
                        }
                    }
                }
            }
        }
        .widgetURL(family == .systemSmall
            ? entry.cards.first.map { deepLinkURL($0, today: entry.date) }
            : nil)
        .containerBackground(Color(.systemBackground), for: .widget)
    }

    private func cardLines(_ slot: WidgetSlot) -> some View {
        CardLines(
            card: slot.card.card,
            cs: stat(at: slot.card.index),
            defaultCurrency: entry.defaultCurrency
        )
    }

    private func stat(at index: Int) -> CardStats? {
        guard let stats = entry.stats, stats.indices.contains(index) else { return nil }
        return stats[index]
    }

    /// One grid row: each slot at equal width, plus empty fillers so a short
    /// last row's cards stay the same width as the full rows above them.
    private func gridRow(
        _ row: [WidgetSlot],
        cols: Int,
        topPadding: CGFloat,
        @ViewBuilder content: @escaping (WidgetSlot) -> some View
    ) -> some View {
        HStack(alignment: .top, spacing: 8) {
            ForEach(row, id: \.card.index) { slot in
                content(slot)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            ForEach(0..<(cols - row.count), id: \.self) { _ in
                Color.clear.frame(maxWidth: .infinity, maxHeight: 1)
            }
        }
        .padding(.top, topPadding)
    }
}

// --- Shared rendering -----------------------------------------------------

/// The stat lines of one card — the Android `CardRow`, minus the period
/// heading (rendered in the period-run heading strip above).
struct CardLines: View {
    let card: WidgetCard
    let cs: CardStats?
    let defaultCurrency: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if card.fields.contains(.accountName) {
                let fetched = cs?.stats.accountName ?? ""
                Text(fetched.isEmpty ? card.accountName : fetched)
                    .font(.caption)
                    .fontWeight(.medium)
                    .lineLimit(1)
            }
            if let cs {
                // The code is noise when the account is already in the app's
                // default currency; keep it only for foreign/crypto accounts.
                let cur = cs.stats.currency != defaultCurrency && !cs.stats.currency.isEmpty
                    ? "\(cs.stats.currency) " : ""
                if card.fields.contains(.inflow) {
                    Text("In  \(cur)\(formatCents(cs.stats.inflow))")
                        .font(.caption)
                        .foregroundStyle(inflowColor)
                }
                if card.fields.contains(.outflow) {
                    Text("Out \(cur)\(formatCents(cs.stats.outflow))")
                        .font(.caption)
                        .foregroundStyle(outflowColor)
                }
                // Silently absent when there's no baseline history — a
                // percent against nothing is noise.
                if let cmp = cs.comparison {
                    if cmp.pct > 0 {
                        Text("▲ \(cmp.pct)% \(cmp.label)").font(.caption).foregroundStyle(outflowColor)
                    } else if cmp.pct < 0 {
                        Text("▼ \(-cmp.pct)% \(cmp.label)").font(.caption).foregroundStyle(inflowColor)
                    } else {
                        Text("≈ \(cmp.label)").font(.caption).foregroundStyle(.secondary)
                    }
                }
                if card.fields.contains(.total) {
                    Text("Bal \(cur)\(formatCents(cs.stats.balance))")
                        .font(.caption)
                        .fontWeight(.bold)
                }
            } else {
                Text("—").font(.caption)
            }
        }
    }
}

/// Refresh failed but the last good numbers are still on screen.
struct StaleNotice: View {
    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 9))
                .foregroundStyle(.red)
            Text("Unable to fetch latest")
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

func deepLinkURL(_ card: WidgetCard, today: Date) -> URL {
    URL(string: "outflow://widget" + card.transactionsDeepLink(today: today))
        ?? URL(string: "outflow://widget")!
}

// The Android widget's inflow/outflow hues (day/night pairs).
private let inflowColor = Color(UIColor { trait in
    trait.userInterfaceStyle == .dark ? rgb(0x81C784) : rgb(0x2E7D32)
})
private let outflowColor = Color(UIColor { trait in
    trait.userInterfaceStyle == .dark ? rgb(0xE57373) : rgb(0xC62828)
})

private func rgb(_ v: UInt32) -> UIColor {
    UIColor(
        red: CGFloat((v >> 16) & 0xFF) / 255,
        green: CGFloat((v >> 8) & 0xFF) / 255,
        blue: CGFloat(v & 0xFF) / 255,
        alpha: 1
    )
}

// --- Widget definition ------------------------------------------------------

struct OutflowCardsWidget: Widget {
    let kind: String = "OutflowCardsWidget"

    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: kind, intent: CardsConfigurationIntent.self, provider: CardsProvider()) { entry in
            CardsWidgetEntryView(entry: entry)
        }
        .configurationDisplayName("Account cards")
        .description("Account stats, arranged under App settings → Manage widget cards. Tap a card to open its transactions.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
    }
}

#Preview(as: .systemSmall) {
    OutflowCardsWidget()
} timeline: {
    CardsProvider.Entry(
        date: .now,
        cards: WidgetStore.defaultCards,
        stats: [
            CardStats(
                stats: AccountStats(accountId: nil, accountName: "All cash-flow accounts", currency: "AUD", inflow: 420_000, outflow: 187_550, net: 232_450, balance: 812_300),
                comparison: nil
            ),
        ],
        defaultCurrency: "AUD",
        isStale: false,
        error: nil
    )
}

#Preview(as: .systemLarge) {
    OutflowCardsWidget()
} timeline: {
    CardsProvider.Entry(
        date: .now,
        cards: [
            WidgetCard(accountId: nil, accountName: "All cash-flow accounts", period: .today, fields: [.outflow]),
            WidgetCard(accountId: nil, accountName: "All cash-flow accounts", period: .yesterday, fields: [.outflow]),
            WidgetCard(accountId: 1, accountName: "Everyday", period: .thisMonth, fields: [.accountName, .outflow, .compare, .total]),
        ],
        stats: [
            CardStats(
                stats: AccountStats(accountId: nil, accountName: "All cash-flow accounts", currency: "AUD", inflow: 0, outflow: 4_250, net: -4_250, balance: 812_300),
                comparison: nil
            ),
            CardStats(
                stats: AccountStats(accountId: nil, accountName: "All cash-flow accounts", currency: "AUD", inflow: 0, outflow: 12_800, net: -12_800, balance: 816_550),
                comparison: nil
            ),
            CardStats(
                stats: AccountStats(accountId: 1, accountName: "Everyday", currency: "AUD", inflow: 420_000, outflow: 187_550, net: 232_450, balance: 1_234_500),
                comparison: SpendComparison(pct: 12, label: "vs 3-mo avg")
            ),
        ],
        defaultCurrency: "AUD",
        isStale: false,
        error: nil
    )
}
