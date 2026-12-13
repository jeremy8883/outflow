import Foundation

/// Offline queue between the "Log transaction" App Intent and the server, plus
/// the routing config (card → account) — the iOS counterpart of the Android
/// `CaptureQueue` and capture prefs, in App Group UserDefaults. Captures are
/// appended first and flushed opportunistically: right after each intent run,
/// on app foreground, and from the capture settings screen's "Send now". The
/// server dedups on `capture_id`, so a flush that half-succeeded is safely
/// retried in full.
nonisolated enum CaptureStore {
    // MARK: The queue

    static func queued() -> [CaptureItem] {
        decode([CaptureItem].self, queueKey) ?? []
    }

    static func enqueue(_ item: CaptureItem) {
        var items = queued()
        // Shouldn't happen with UUID ids, but never queue the same capture
        // twice — the server would dedup anyway.
        guard !items.contains(where: { $0.captureId == item.captureId }) else { return }
        items.append(item)
        encode(items, queueKey)
        if let card = item.cardName { rememberCard(card) }
    }

    // MARK: Routing config

    static func routes() -> [CardRoute] {
        decode([CardRoute].self, routesKey) ?? []
    }

    static func saveRoutes(_ routes: [CardRoute]) {
        encode(routes, routesKey)
    }

    /// Card names seen on captures, most recent first — offered as
    /// suggestions when adding a route, so the exact Shortcuts-provided name
    /// never has to be typed by hand.
    static func seenCards() -> [String] {
        AppPrefs.groupDefaults.stringArray(forKey: seenCardsKey) ?? []
    }

    static func rememberCard(_ name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        var cards = seenCards().filter { normalizeCardName($0) != normalizeCardName(trimmed) }
        cards.insert(trimmed, at: 0)
        AppPrefs.groupDefaults.set(Array(cards.prefix(12)), forKey: seenCardsKey)
    }

    /// The account name a capture from this card would land in right now —
    /// display only (the intent's confirmation dialog). Nil = unrouted.
    static func routedAccountName(for cardName: String?) -> String? {
        guard let cardName else { return nil }
        let key = normalizeCardName(cardName)
        guard !key.isEmpty else { return nil }
        return routes().first { normalizeCardName($0.cardName) == key }?.accountName
    }

    // MARK: Flush

    struct FlushOutcome {
        var sent = 0
        /// Items left queued because no card rule covers them (yet — they
        /// expire after `captureMaxQueueAge`).
        var unrouted = 0
        /// Inserted rows no rule could categorise (summed across batches).
        var uncategorized = 0
    }

    /// POST everything queued, one `capture_transactions` batch per resolved
    /// account. Each batch's items leave the queue only on its 2xx (per-item
    /// `capture_id` dedup makes a retry of a half-landed flush safe).
    /// Unroutable items stay queued for up to a day waiting for their card
    /// rule, then get dropped — no indefinite hoarding of payment data.
    /// Throws the first batch failure — batches already sent stay sent.
    static func flush(api: OutflowApi = OutflowApi()) async throws -> FlushOutcome {
        let now = Date()
        let (batches, unrouted) = captureBatches(queued(), routes: routes())
        let expired = unrouted.filter { captureIsExpired($0, now: now) }
        if !expired.isEmpty {
            remove(Set(expired.map(\.captureId)))
        }
        var outcome = FlushOutcome(unrouted: unrouted.count - expired.count)
        for batch in batches {
            let result = try await api.captureTransactions(accountId: batch.accountId, items: batch.items)
            remove(Set(batch.items.map(\.captureId)))
            outcome.sent += batch.items.count
            outcome.uncategorized += result.uncategorized
        }
        return outcome
    }

    /// Fire-and-forget flush (app foreground) — a failure just leaves the
    /// queue for the next trigger.
    static func flushQuietly() {
        Task { _ = try? await flush() }
    }

    private static func remove(_ ids: Set<String>) {
        // Drop exactly what was sent; anything enqueued mid-flight stays.
        encode(queued().filter { !ids.contains($0.captureId) }, queueKey)
    }

    private static func decode<T: Decodable>(_ type: T.Type, _ key: String) -> T? {
        guard let data = AppPrefs.groupDefaults.data(forKey: key) else { return nil }
        return try? JSONDecoder().decode(type, from: data)
    }

    private static func encode<T: Encodable>(_ value: T, _ key: String) {
        guard let data = try? JSONEncoder().encode(value) else { return }
        AppPrefs.groupDefaults.set(data, forKey: key)
    }

    private static let queueKey = "capture_queue"
    private static let routesKey = "capture_routes"
    private static let seenCardsKey = "capture_seen_cards"
}
