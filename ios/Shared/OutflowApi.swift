import Foundation

nonisolated struct Account: Codable, Hashable, Identifiable {
    let id: Int64
    let name: String
    let currency: String
}

nonisolated struct AccountStats: Codable, Hashable {
    /// Nil for the all-cash-flow-accounts card.
    let accountId: Int64?
    let accountName: String
    let currency: String
    let inflow: Int64
    let outflow: Int64
    let net: Int64
    let balance: Int64

    enum CodingKeys: String, CodingKey {
        case accountId = "account_id"
        case accountName = "account_name"
        case currency, inflow, outflow, net, balance
    }
}

/// The `capture_transactions` answer (see capture.rs).
nonisolated struct CaptureResult: Codable {
    let inserted: Int
    let duplicates: Int
    let uncategorized: Int
}

/// One widget card's numbers: its own window's stats, plus the spend
/// comparison when the card asked for it (nil = not asked, or no baseline
/// history to compare against).
nonisolated struct CardStats: Hashable, Codable {
    let stats: AccountStats
    let comparison: SpendComparison?
}

/// Minimal client for the Outflow command API, used by the widget extension
/// (the WebView uses its own cookie session). Auth is the access token the
/// web login stashed in `AppPrefs` via the JS bridge, sent as a bearer
/// header. Port of the Android `OutflowApi`.
nonisolated final class OutflowApi {
    private let prefs: AppPrefs

    init(prefs: AppPrefs = .shared) {
        self.prefs = prefs
    }

    struct NotConfigured: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    struct ServerError: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    private func call(_ command: String, _ body: [String: Any]) async throws -> Data {
        guard let base = prefs.baseUrl else {
            throw NotConfigured(message: "No server URL — open the app first.")
        }
        guard let token = prefs.accessToken else {
            throw NotConfigured(message: "Not logged in — open the app and sign in first.")
        }
        guard let url = URL(string: "\(base)/api/cmd/\(command)") else {
            throw NotConfigured(message: "The server URL is invalid.")
        }
        var request = URLRequest(url: url, timeoutInterval: 15)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200...299).contains(code) else {
            let message = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any])?["error"] as? String
            throw ServerError(message: message?.isEmpty == false ? message! : "HTTP \(code)")
        }
        return data
    }

    func listAccounts() async throws -> [Account] {
        try JSONDecoder().decode([Account].self, from: await call("list_accounts", [:]))
    }

    /// The `default_currency` setting ("AUD" when unset — the server-side
    /// default). The widget elides the currency code for accounts already in
    /// it. `get_setting` answers with a bare JSON string or null.
    func defaultCurrency() async throws -> String {
        let data = try await call("get_setting", ["key": "default_currency"])
        let value = try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed])
        let currency = value as? String
        return currency?.isEmpty == false ? currency! : "AUD"
    }

    /// Send one batch of captured payments to an account. Items go on the
    /// wire without the client-side `card_name` (routing already happened —
    /// that's what picked `accountId`).
    func captureTransactions(accountId: Int64, items: [CaptureItem]) async throws -> CaptureResult {
        let wire: [[String: Any]] = items.map { item in
            var o: [String: Any] = [
                "capture_id": item.captureId,
                "amount": item.amount,
                "date": item.date,
                "captured_at": item.capturedAt,
            ]
            if let merchant = item.merchant { o["description"] = merchant }
            return o
        }
        let data = try await call("capture_transactions", ["accountId": accountId, "items": wire])
        return try JSONDecoder().decode(CaptureResult.self, from: data)
    }

    /// Fetch stats for each card's (account, period) — one batched call, with
    /// each comparing card's three baseline windows appended behind its own.
    /// Returns results in the same order as `cards`.
    func widgetStats(
        _ cards: [WidgetCard],
        today: Date = Date(),
        calendar: Calendar = .current
    ) async throws -> [CardStats] {
        // The one `today` for every range so a refresh straddling midnight
        // can't mix windows.
        var items: [[String: Any]] = []
        func addItem(_ accountId: Int64?, _ range: IsoDateRange) -> Int {
            var o: [String: Any] = ["from": range.from, "to": range.to]
            if let accountId { o["accountId"] = accountId }
            items.append(o)
            return items.count - 1
        }

        var mainIdx: [Int] = []
        var baselineIdx: [Range<Int>?] = []
        for c in cards {
            mainIdx.append(addItem(c.accountId, c.period.range(today: today, calendar: calendar)))
            if c.fields.contains(.compare) {
                let ranges = c.period.baselineRanges(today: today, calendar: calendar)
                let first = items.count
                for r in ranges { _ = addItem(c.accountId, r) }
                baselineIdx.append(first..<(first + ranges.count))
            } else {
                baselineIdx.append(nil)
            }
        }

        let data = try await call("widget_stats", ["items": items])
        let stats = try JSONDecoder().decode([AccountStats].self, from: data)
        // Results pair positionally with the request items; a short answer
        // must throw (the Android port surfaces it as a JSON error), not trap
        // on an index.
        guard stats.count == items.count else {
            throw ServerError(message: "The server answered \(stats.count) of \(items.count) stats.")
        }
        return cards.enumerated().map { i, c in
            let main = stats[mainIdx[i]]
            let comparison = baselineIdx[i].flatMap { range in
                spendComparison(
                    outflow: main.outflow,
                    baselineOutflows: range.map { stats[$0].outflow },
                    period: c.period
                )
            }
            return CardStats(stats: main, comparison: comparison)
        }
    }
}
