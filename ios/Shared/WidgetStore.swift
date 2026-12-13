import Foundation

/// App-Group persistence for the widget: the configured card list, and a
/// cache of the last successfully fetched stats so a failed refresh can keep
/// showing real numbers (+ a stale notice) instead of wiping the widget to an
/// error.
nonisolated enum WidgetStore {
    /// The card list the widget renders, configured in the app's settings.
    /// (Android configures a list per widget in its config activity; iOS
    /// keeps ONE list, shared by every instance of the widget — the system
    /// edit-widget UI can't express a variable-length list.)
    static func loadCards() -> [WidgetCard] {
        guard let data = AppPrefs.groupDefaults.data(forKey: cardsKey) else { return [] }
        return (try? JSONDecoder().decode([WidgetCard].self, from: data)) ?? []
    }

    static func saveCards(_ cards: [WidgetCard]) {
        guard let data = try? JSONEncoder().encode(cards) else { return }
        AppPrefs.groupDefaults.set(data, forKey: cardsKey)
        // Cached stats pair positionally with the cards — a reconfigure
        // would show the old accounts' numbers under the new headings.
        AppPrefs.groupDefaults.removeObject(forKey: listStatsKey)
    }

    /// What a never-configured (or cleared) widget shows: the all-accounts
    /// view with the everyday numbers. Kept in sync with the settings editor,
    /// which starts from the same list.
    static let defaultCards = [
        WidgetCard(
            accountId: nil,
            accountName: WidgetCard.allAccountsLabel,
            period: .thisMonth,
            fields: [.inflow, .outflow, .total]
        )
    ]

    /// The stored list, or the default card when nothing is configured —
    /// what the widget actually renders. Never empty.
    static func effectiveCards() -> [WidgetCard] {
        let cards = loadCards()
        return cards.isEmpty ? defaultCards : cards
    }

    struct CachedList: Codable {
        let stats: [CardStats]
        let defaultCurrency: String
    }

    static func loadListStats() -> CachedList? {
        guard let data = AppPrefs.groupDefaults.data(forKey: listStatsKey) else { return nil }
        return try? JSONDecoder().decode(CachedList.self, from: data)
    }

    static func saveListStats(_ cached: CachedList) {
        guard let data = try? JSONEncoder().encode(cached) else { return }
        AppPrefs.groupDefaults.set(data, forKey: listStatsKey)
    }

    private static let cardsKey = "widget_cards"
    private static let listStatsKey = "widget_stats_cards"
}
