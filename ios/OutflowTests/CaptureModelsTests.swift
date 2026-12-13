import Foundation
import Testing
@testable import Outflow

/// The pure half of Apple Pay capture: the defensive amount parser for the
/// Shortcuts-provided text, the card → account routing, and the local-date
/// helpers (the spirit of the Android `WalletNotificationParserTest`).
struct CaptureModelsTests {
    // MARK: parseAmountMinor

    @Test func parsesSymbolAndPlainAmounts() {
        #expect(parseAmountMinor("$12.34") == 1234)
        #expect(parseAmountMinor("A$4.00") == 400)
        #expect(parseAmountMinor("12") == 1200)
        #expect(parseAmountMinor("12.5") == 1250)
        #expect(parseAmountMinor(" 7.03 AUD ") == 703)
    }

    @Test func parsesEuropeanFormats() {
        #expect(parseAmountMinor("12,34 €") == 1234)
        #expect(parseAmountMinor("1.234,56") == 123456)
        #expect(parseAmountMinor("1,234.56") == 123456)
    }

    @Test func loneThousandsSeparatorReadsAsGrouping() {
        #expect(parseAmountMinor("1,234") == 123400)
        #expect(parseAmountMinor("1.234") == 123400)
        #expect(parseAmountMinor("1,234,567") == 123456700)
    }

    @Test func negativeAmountsKeepTheirSign() {
        #expect(parseAmountMinor("-$5.00") == -500)
        #expect(parseAmountMinor("−5,00") == -500) // typographic minus
    }

    @Test func garbageIsRejectedNotGuessed() {
        #expect(parseAmountMinor("") == nil)
        #expect(parseAmountMinor("Coles") == nil)
        #expect(parseAmountMinor("$") == nil)
    }

    // MARK: Routing

    private let routes = [
        CardRoute(cardName: "ANZ Rewards Visa", accountId: 1, accountName: "Everyday"),
        CardRoute(cardName: "Amex Explorer", accountId: 2, accountName: "Amex"),
    ]

    @Test func routesByCardNameIgnoringCaseAndWhitespace() {
        #expect(resolveCaptureAccount(cardName: "anz rewards visa", routes: routes) == 1)
        #expect(resolveCaptureAccount(cardName: "  Amex Explorer ", routes: routes) == 2)
    }

    // No default-account fallback by design: a new card must never be
    // guessed into the wrong account — it waits for an explicit rule.
    @Test func unmappedCardIsUnroutedNotGuessed() {
        #expect(resolveCaptureAccount(cardName: "Some Other Card", routes: routes) == nil)
        #expect(resolveCaptureAccount(cardName: nil, routes: routes) == nil)
        #expect(resolveCaptureAccount(cardName: "   ", routes: routes) == nil)
    }

    // MARK: Batching

    private func item(_ id: String, card: String?) -> CaptureItem {
        CaptureItem(
            captureId: id,
            amount: -1234,
            merchant: "COLES",
            cardName: card,
            date: "2026-07-09",
            capturedAt: "2026-07-09T14:32:05+10:00"
        )
    }

    @Test func batchesGroupByAccountInFirstAppearanceOrder() {
        let items = [
            item("a", card: "ANZ Rewards Visa"),
            item("b", card: "Amex Explorer"),
            item("c", card: "anz rewards visa"),
        ]
        let (batches, unrouted) = captureBatches(items, routes: routes)
        #expect(batches.map(\.accountId) == [1, 2])
        #expect(batches[0].items.map(\.captureId) == ["a", "c"])
        #expect(batches[1].items.map(\.captureId) == ["b"])
        #expect(unrouted.isEmpty)
    }

    @Test func uncoveredItemsComeBackUnroutedNotGuessed() {
        let items = [
            item("a", card: "Mystery Card"),
            item("b", card: "ANZ Rewards Visa"),
            item("c", card: nil),
        ]
        let (batches, unrouted) = captureBatches(items, routes: routes)
        #expect(batches.map(\.accountId) == [1])
        #expect(batches[0].items.map(\.captureId) == ["b"])
        #expect(unrouted.map(\.captureId) == ["a", "c"])
    }

    // MARK: Expiry

    @Test func unroutedItemsExpireAfterADay() {
        let captured = item("a", card: "Mystery Card") // capturedAt 2026-07-09T14:32:05+10:00
        let capturedInstant = ISO8601DateFormatter().date(from: captured.capturedAt)!
        #expect(!captureIsExpired(captured, now: capturedInstant.addingTimeInterval(86_400)))
        #expect(captureIsExpired(captured, now: capturedInstant.addingTimeInterval(86_401)))
    }

    @Test func corruptTimestampsCountAsExpired() {
        let corrupt = CaptureItem(
            captureId: "x", amount: -1, merchant: nil, cardName: nil,
            date: "2026-07-09", capturedAt: "not a timestamp"
        )
        #expect(captureIsExpired(corrupt, now: Date(timeIntervalSince1970: 0)))
    }

    // MARK: Dates

    @Test func captureDatesAreLocalToTheDevice() {
        // 2026-07-09T20:00Z is already the 10th in Sydney (AEST, +10 — no
        // DST in July).
        let instant = Date(timeIntervalSince1970: 1_783_627_200)
        let sydney = TimeZone(identifier: "Australia/Sydney")!
        #expect(captureLocalDate(instant, timeZone: sydney) == "2026-07-10")
        #expect(captureTimestamp(instant, timeZone: sydney) == "2026-07-10T06:00:00+10:00")
    }

    // MARK: Persistence shape

    @Test func queueItemsPersistInWireShapePlusCardName() throws {
        let data = try JSONEncoder().encode(item("n1", card: "Amex Explorer"))
        let json = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(json["capture_id"] as? String == "n1")
        #expect(json["amount"] as? Int64 == -1234)
        #expect(json["description"] as? String == "COLES")
        #expect(json["card_name"] as? String == "Amex Explorer")
        #expect(json["date"] as? String == "2026-07-09")
        #expect(json["captured_at"] as? String == "2026-07-09T14:32:05+10:00")
    }
}
