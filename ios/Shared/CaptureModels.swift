import Foundation

/// Pure logic behind Apple Pay capture (see `LogPaymentIntent` /
/// `CaptureStore`): the queued-item shape, the defensive amount parser for
/// the Shortcuts-provided text, and the card → account routing that decides
/// which `capture_transactions` batch each item joins. All testable without
/// UserDefaults or the network.

/// One captured payment, as queued on the phone. Persisted JSON mirrors the
/// `capture_transactions` wire shape (snake_case keys) — except `card_name`,
/// which is client-side routing input and never sent to the server.
nonisolated struct CaptureItem: Codable, Hashable {
    /// Client-generated id for idempotent retries — fixed at enqueue time, so
    /// a re-flush of a half-landed batch dedups server-side.
    let captureId: String
    /// Signed minor units, ledger convention: negative = outflow.
    let amount: Int64
    let merchant: String?
    /// The Apple Pay card/pass name from the Shortcuts trigger.
    let cardName: String?
    /// Local calendar date of the purchase (YYYY-MM-DD, device timezone).
    let date: String
    /// Full ISO 8601 timestamp of the tap.
    let capturedAt: String

    enum CodingKeys: String, CodingKey {
        case captureId = "capture_id"
        case amount
        case merchant = "description"
        case cardName = "card_name"
        case date
        case capturedAt = "captured_at"
    }
}

/// Payments on this card go to this account. Matching is on the normalized
/// card name; the account name is display-only.
nonisolated struct CardRoute: Codable, Hashable, Identifiable {
    var cardName: String
    var accountId: Int64
    var accountName: String

    var id: String { cardName }
}

/// Shortcuts hands card names through verbatim; users shouldn't lose a route
/// to stray whitespace or capitalisation.
nonisolated func normalizeCardName(_ name: String) -> String {
    name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
}

/// The account a capture from this card lands in — its route's, else nil
/// (the item waits, unrouted). Deliberately no default-account fallback: a
/// new card would silently log to the wrong account; an explicit route per
/// card fails safe instead (the payment queues until the card is mapped).
nonisolated func resolveCaptureAccount(cardName: String?, routes: [CardRoute]) -> Int64? {
    guard let cardName else { return nil }
    let key = normalizeCardName(cardName)
    guard !key.isEmpty else { return nil }
    return routes.first { normalizeCardName($0.cardName) == key }?.accountId
}

nonisolated struct CaptureBatch: Hashable {
    let accountId: Int64
    let items: [CaptureItem]
}

/// Group the queue into one server batch per resolved account (the command
/// takes a single account per call), in first-appearance order. Items no
/// route covers come back as `unrouted` — they stay queued rather than being
/// guessed into the wrong account.
nonisolated func captureBatches(
    _ items: [CaptureItem],
    routes: [CardRoute]
) -> (batches: [CaptureBatch], unrouted: [CaptureItem]) {
    var order: [Int64] = []
    var grouped: [Int64: [CaptureItem]] = [:]
    var unrouted: [CaptureItem] = []
    for item in items {
        guard let account = resolveCaptureAccount(cardName: item.cardName, routes: routes) else {
            unrouted.append(item)
            continue
        }
        if grouped[account] == nil { order.append(account) }
        grouped[account, default: []].append(item)
    }
    return (order.map { CaptureBatch(accountId: $0, items: grouped[$0]!) }, unrouted)
}

/// How long an unrouted capture may wait for its card rule before it's
/// dropped — don't hold payment data indefinitely for a card that's never
/// mapped (the bank import brings the transaction anyway; only the early
/// capture metadata is lost).
nonisolated let captureMaxQueueAge: TimeInterval = 86_400

/// True once a queued capture has outlived `maxAge`. An unparseable
/// timestamp counts as expired — better to drop a corrupt item than keep it
/// forever (the queue only ever holds our own well-formed writes).
nonisolated func captureIsExpired(
    _ item: CaptureItem,
    now: Date,
    maxAge: TimeInterval = captureMaxQueueAge
) -> Bool {
    guard let captured = ISO8601DateFormatter().date(from: item.capturedAt) else { return true }
    return now.timeIntervalSince(captured) > maxAge
}

/// Parse the Shortcuts trigger's amount text ("$12.34", "12,34 €", "1,234.56")
/// into fiat minor units, defensively — unparseable text returns nil, never a
/// guess (the Android `WalletNotificationParser` rule). With both separators
/// present the later one is the decimal point; a single separator kind that
/// repeats, or has exactly three digits after it, reads as grouping ("1,234"
/// is 1234, not 1.234).
nonisolated func parseAmountMinor(_ text: String) -> Int64? {
    var negative = false
    var cleaned = ""
    for ch in text {
        if ch.isWholeNumber || ch == "." || ch == "," {
            cleaned.append(ch)
        } else if ch == "-" || ch == "\u{2212}" { // ASCII hyphen or typographic minus
            negative = true
        }
    }
    guard cleaned.contains(where: \.isWholeNumber) else { return nil }

    let decimal: Character?
    switch (cleaned.lastIndex(of: "."), cleaned.lastIndex(of: ",")) {
    case let (dot?, comma?): decimal = dot > comma ? "." : ","
    case let (dot?, nil): decimal = separatorRole(".", lastAt: dot, in: cleaned)
    case let (nil, comma?): decimal = separatorRole(",", lastAt: comma, in: cleaned)
    case (nil, nil): decimal = nil
    }

    let intDigits: String
    let fracDigits: String
    if let decimal, let split = cleaned.lastIndex(of: decimal) {
        intDigits = cleaned[..<split].filter(\.isWholeNumber)
        fracDigits = cleaned[cleaned.index(after: split)...].filter(\.isWholeNumber)
    } else {
        intDigits = cleaned.filter(\.isWholeNumber)
        fracDigits = ""
    }
    guard let units = Int64(intDigits.isEmpty ? "0" : intDigits),
          let cents = Int64(String((fracDigits + "00").prefix(2))),
          units <= (Int64.max - cents) / 100
    else { return nil }
    let value = units * 100 + cents
    return negative ? -value : value
}

/// Nil = the separator is grouping, not the decimal point.
private nonisolated func separatorRole(
    _ separator: Character,
    lastAt last: String.Index,
    in s: String
) -> Character? {
    if s.filter({ $0 == separator }).count > 1 { return nil }
    let digitsAfter = s[s.index(after: last)...].filter(\.isWholeNumber).count
    return digitsAfter == 3 ? nil : separator
}

/// The purchase's local calendar date (what the pending match compares
/// against the bank's dates — see `capture.rs`).
nonisolated func captureLocalDate(_ date: Date, timeZone: TimeZone = .current) -> String {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = timeZone
    let c = calendar.dateComponents([.year, .month, .day], from: date)
    return String(format: "%04d-%02d-%02d", c.year!, c.month!, c.day!)
}

/// Full ISO 8601 timestamp with the device's UTC offset — the
/// `transactions.captured_at` provenance value.
nonisolated func captureTimestamp(_ date: Date, timeZone: TimeZone = .current) -> String {
    let formatter = ISO8601DateFormatter()
    formatter.timeZone = timeZone
    return formatter.string(from: date)
}
