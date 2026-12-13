import SwiftUI

/// Apple Pay capture configuration — the iOS counterpart of the Android
/// capture card in `AppSettingsActivity`, plus the card → account routing
/// table Android doesn't have yet. Payments arrive via the "Log transaction"
/// Shortcuts intent (`LogPaymentIntent`); this screen decides where they
/// land and hosts the automation setup guide.
struct CaptureSettingsView: View {
    @State private var accounts: [Account]?
    @State private var accountsError: String?
    @State private var routes = CaptureStore.routes()
    @State private var queuedCount = CaptureStore.queued().count
    @State private var showAddRoute = false
    @State private var sending = false
    @State private var sendResult: String?
    @State private var sendFailed = false

    var body: some View {
        Form {
            Section {
                Text("A Shortcuts automation fires on every Apple Pay tap and logs the payment into Outflow as a pending transaction — merchant, exact time, and the right account for the card you paid with. The bank's posted import later matches and replaces it.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }

            Section {
                ForEach(routes) { route in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(route.cardName)
                        Text("→ \(route.accountName)")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
                .onDelete { offsets in
                    routes.remove(atOffsets: offsets)
                    CaptureStore.saveRoutes(routes)
                }
                Button("Add card rule") { showAddRoute = true }
                    .disabled(accounts?.isEmpty != false)
                if accounts == nil && accountsError == nil {
                    ProgressView()
                }
                if let accountsError {
                    Text(accountsError)
                        .font(.footnote)
                        .foregroundStyle(.red)
                }
            } header: {
                Text("Card rules")
            } footer: {
                // Deliberately no default account: a new card would silently
                // log to the wrong place. Explicit rules fail safe.
                Text("Every card needs its own rule, so a new card can never land in the wrong account. Payments from an unmapped card wait in the queue for one day for you to add its rule, then are dropped — the bank import still brings the transaction. Match by the name Shortcuts reports; cards you've already paid with are suggested.")
            }

            Section("Queue") {
                HStack {
                    Text(queuedCount == 1 ? "1 payment waiting" : "\(queuedCount) payments waiting")
                    Spacer()
                    Button("Send now") { sendNow() }
                        .disabled(queuedCount == 0 || sending)
                }
                if sending {
                    ProgressView()
                }
                if let sendResult {
                    Text(sendResult)
                        .font(.footnote)
                        .foregroundStyle(sendFailed ? .red : .secondary)
                }
            }

            Section("Set up the automation") {
                VStack(alignment: .leading, spacing: 8) {
                    step(1, "In the Shortcuts app, open the Automation tab and tap +.")
                    step(2, "Choose the Wallet trigger, pick your cards (or leave all), select Run Immediately, then Next.")
                    step(3, "Tap Create New Shortcut, then pick Outflow and its “Log transaction” action.")
                    step(4, "For each field of the action: insert Shortcut Input, then tap the inserted token and pick the matching property — Amount, Merchant, or Card or Pass. (The trigger's transaction IS the Shortcut Input; its details are properties of it.)")
                    Text("Every Apple Pay tap on this iPhone then logs itself here automatically.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .padding(.top, 4)
                }
                .padding(.vertical, 4)
            }
        }
        .navigationTitle("Apple Pay capture")
        .navigationBarTitleDisplayMode(.inline)
        .sheet(isPresented: $showAddRoute) {
            AddRouteSheet(
                accounts: accounts ?? [],
                suggestions: CaptureStore.seenCards().filter { seen in
                    !routes.contains { normalizeCardName($0.cardName) == normalizeCardName(seen) }
                }
            ) { route in
                // One rule per card: replace an existing route for the same name.
                routes.removeAll { normalizeCardName($0.cardName) == normalizeCardName(route.cardName) }
                routes.append(route)
                CaptureStore.saveRoutes(routes)
            }
        }
        .task {
            do {
                accounts = try await OutflowApi().listAccounts()
            } catch {
                accountsError = error.localizedDescription
            }
        }
    }

    private func sendNow() {
        sending = true
        sendResult = nil
        Task {
            defer {
                sending = false
                queuedCount = CaptureStore.queued().count
            }
            do {
                let outcome = try await CaptureStore.flush()
                sendFailed = false
                var parts = [outcome.sent == 1 ? "Sent 1 payment." : "Sent \(outcome.sent) payments."]
                if outcome.unrouted > 0 {
                    parts.append("\(outcome.unrouted) still waiting — no account matches their card.")
                }
                sendResult = parts.joined(separator: " ")
            } catch {
                sendFailed = true
                sendResult = error.localizedDescription
            }
        }
    }

    private func step(_ n: Int, _ text: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text("\(n).")
                .font(.footnote.bold())
                .foregroundStyle(.secondary)
            Text(text)
                .font(.footnote)
        }
    }
}

private struct AddRouteSheet: View {
    let accounts: [Account]
    /// Card names seen on past captures, minus ones already routed.
    let suggestions: [String]
    let onAdd: (CardRoute) -> Void

    @Environment(\.dismiss) private var dismiss

    @State private var cardName = ""
    @State private var accountId: Int64?

    var body: some View {
        NavigationStack {
            Form {
                Section("Card") {
                    TextField("Card name (as Shortcuts reports it)", text: $cardName)
                    ForEach(suggestions, id: \.self) { name in
                        Button {
                            cardName = name
                        } label: {
                            Label(name, systemImage: "creditcard")
                        }
                    }
                }
                Section("Account") {
                    Picker("Account", selection: $accountId) {
                        Text("Choose…").tag(Int64?.none)
                        ForEach(accounts) { a in
                            Text(a.name).tag(Int64?.some(a.id))
                        }
                    }
                }
            }
            .navigationTitle("Add card rule")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Add") {
                        if let route { onAdd(route) }
                        dismiss()
                    }
                    .disabled(route == nil)
                }
            }
        }
    }

    private var route: CardRoute? {
        let name = cardName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty,
              let accountId,
              let account = accounts.first(where: { $0.id == accountId })
        else { return nil }
        return CardRoute(cardName: name, accountId: account.id, accountName: account.name)
    }
}

#Preview {
    NavigationStack { CaptureSettingsView() }
}
