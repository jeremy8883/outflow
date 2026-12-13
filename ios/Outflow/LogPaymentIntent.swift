import AppIntents
import Foundation

/// The Shortcuts action behind Apple Pay capture. iOS has no counterpart of
/// Android's NotificationListenerService, but the Shortcuts **Transaction**
/// automation fires on every Apple Pay tap with the amount, merchant and
/// card as variables — the user wires those into this intent (setup guide:
/// App settings → Apple Pay capture), which queues the purchase and flushes
/// it to `capture_transactions`. Runs in the background, no app open.
///
/// Which account it lands in is the card → account routing in
/// `CaptureStore` — every card needs its own explicit rule (no default
/// fallback, so a new card can't be guessed into the wrong account); an
/// unmapped card's payment waits in the queue until a rule exists.
struct LogPaymentIntent: AppIntent {
    static let title: LocalizedStringResource = "Log transaction"
    static let description = IntentDescription(
        "Queues an Apple Pay purchase into Outflow as a pending transaction. Wire it to a Shortcuts Wallet automation — see App settings → Apple Pay capture in Outflow."
    )

    // Text, not a number: the trigger's Amount is a currency amount and the
    // text coercion ("$12.34", "12,34 €") always works. Parsed defensively.
    @Parameter(title: "Amount")
    var amount: String

    @Parameter(title: "Merchant")
    var merchant: String?

    @Parameter(title: "Card or Pass")
    var card: String?

    static var parameterSummary: some ParameterSummary {
        Summary("Log \(\.$amount) at \(\.$merchant) paid with \(\.$card)")
    }

    struct CaptureError: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        // Refuse rather than guess — a failed automation notification beats a
        // silent wrong amount in the ledger.
        guard let parsed = parseAmountMinor(amount), parsed != 0 else {
            throw CaptureError(message: "Couldn't read an amount from “\(amount)” — nothing was logged.")
        }
        let now = Date()
        let merchantName = trimmed(merchant)
        let cardName = trimmed(card)
        CaptureStore.enqueue(CaptureItem(
            captureId: UUID().uuidString.lowercased(),
            // The trigger reports purchases as positive; the ledger stores
            // outflows negative (a refund's minus sign flips it back to an
            // inflow).
            amount: -parsed,
            merchant: merchantName,
            cardName: cardName,
            date: captureLocalDate(now),
            capturedAt: captureTimestamp(now)
        ))

        let target = CaptureStore.routedAccountName(for: cardName)
        do {
            _ = try await CaptureStore.flush()
        } catch {
            // Queued is success — the next flush (app open, another tap,
            // "Send now") retries it.
            return .result(dialog: "Queued — Outflow will send it once it can reach the server.")
        }
        guard let target else {
            return .result(dialog: "Queued for one day — add a card rule for “\(cardName ?? "this card")” under Apple Pay capture in Outflow's app settings.")
        }
        return .result(dialog: "Logged \(amount) at \(merchantName ?? "unknown merchant") → \(target).")
    }

    private func trimmed(_ value: String?) -> String? {
        let t = value?.trimmingCharacters(in: .whitespacesAndNewlines)
        return t?.isEmpty == false ? t : nil
    }
}
