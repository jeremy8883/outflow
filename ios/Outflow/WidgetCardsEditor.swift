import SwiftUI
import WidgetKit

/// The card-list editor behind the "Account cards" widget — the iOS
/// counterpart of the Android `WidgetConfigActivity`, living in the app
/// because the system edit-widget UI can't express a reorderable
/// variable-length list. Tap a card to edit it; every mutation persists
/// immediately and reloads the widget timelines.
struct WidgetCardsEditor: View {
    // Starts from what the widget actually renders: the stored list, or the
    // default all-accounts card when nothing's configured yet — so the first
    // visit shows an editable card, not an empty list.
    @State private var cards = WidgetStore.effectiveCards()
    @State private var sheet: SheetMode?

    /// Which card the sheet is editing — nil index = adding a new one.
    private struct SheetMode: Identifiable {
        let index: Int?
        var id: Int { index ?? -1 }
    }

    var body: some View {
        List {
            if cards.isEmpty {
                Text("No cards — the widget shows the default all-accounts card until you add one.")
                    .foregroundStyle(.secondary)
            } else {
                Section {
                    ForEach(Array(cards.enumerated()), id: \.offset) { index, card in
                        Button {
                            sheet = SheetMode(index: index)
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(card.accountName)
                                        .foregroundStyle(.primary)
                                    Text("\(card.period.label) · \(summary(card))")
                                        .font(.footnote)
                                        .foregroundStyle(.secondary)
                                }
                                Spacer()
                                Image(systemName: "chevron.right")
                                    .font(.footnote)
                                    .foregroundStyle(.tertiary)
                            }
                        }
                    }
                    .onDelete { offsets in
                        cards.remove(atOffsets: offsets)
                        save()
                    }
                    .onMove { from, to in
                        cards.move(fromOffsets: from, toOffset: to)
                        save()
                    }
                } footer: {
                    Text("Tap a card to edit it. Consecutive cards with the same period share one heading. The widget can't scroll — keep the list short enough for its size.")
                }
            }
        }
        .navigationTitle("Widget cards")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                EditButton()
                Button {
                    sheet = SheetMode(index: nil)
                } label: {
                    Image(systemName: "plus")
                }
            }
        }
        .sheet(item: $sheet) { mode in
            CardSheet(initial: mode.index.map { cards[$0] }) { card in
                if let index = mode.index {
                    cards[index] = card
                } else {
                    cards.append(card)
                }
                save()
            }
        }
    }

    private func save() {
        WidgetStore.saveCards(cards)
        WidgetCenter.shared.reloadAllTimelines()
    }

    private func summary(_ card: WidgetCard) -> String {
        StatField.allCases
            .filter { card.fields.contains($0) }
            .map(\.label)
            .joined(separator: ", ")
    }
}

/// Add/edit form for one card — `initial` nil means adding.
private struct CardSheet: View {
    let initial: WidgetCard?
    let onSave: (WidgetCard) -> Void

    @Environment(\.dismiss) private var dismiss

    private static let allId = "all"

    @State private var accounts: [Account]?
    @State private var accountsError: String?
    @State private var selection: String
    @State private var period: Period
    @State private var fields: Set<StatField>

    init(initial: WidgetCard?, onSave: @escaping (WidgetCard) -> Void) {
        self.initial = initial
        self.onSave = onSave
        _selection = State(initialValue: initial?.accountId.map(String.init) ?? Self.allId)
        _period = State(initialValue: initial?.period ?? .thisMonth)
        _fields = State(initialValue: initial?.fields ?? [.accountName, .total])
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Account") {
                    Picker("Account", selection: $selection) {
                        Text(WidgetCard.allAccountsLabel).tag(Self.allId)
                        ForEach(accounts ?? []) { a in
                            Text("\(a.name) (\(a.currency))").tag(String(a.id))
                        }
                        // Editing offline: keep the card's own account
                        // selectable even though the list didn't load.
                        if let initial, let id = initial.accountId,
                           accounts?.contains(where: { $0.id == id }) != true {
                            Text(initial.accountName).tag(String(id))
                        }
                    }
                    if accounts == nil && accountsError == nil {
                        ProgressView()
                    }
                    if let accountsError {
                        Text(accountsError)
                            .font(.footnote)
                            .foregroundStyle(.red)
                    }
                }
                Section("Period") {
                    Picker("Period", selection: $period) {
                        ForEach(Period.allCases, id: \.self) { p in
                            Text(p.label).tag(p)
                        }
                    }
                }
                Section("Show") {
                    ForEach(StatField.allCases, id: \.self) { field in
                        Toggle(field.label, isOn: binding(field))
                    }
                }
            }
            .navigationTitle(initial == nil ? "Add card" : "Edit card")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(initial == nil ? "Add" : "Save") {
                        onSave(card)
                        dismiss()
                    }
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
    }

    private func binding(_ field: StatField) -> Binding<Bool> {
        Binding(
            get: { fields.contains(field) },
            set: { on in
                if on { fields.insert(field) } else { fields.remove(field) }
            }
        )
    }

    private var card: WidgetCard {
        let account = accounts?.first { String($0.id) == selection }
        // Name fallbacks when the account list didn't load: an unchanged
        // selection keeps the card's stored name.
        let keptName = initial.flatMap { i in
            i.accountId.map(String.init) == selection ? i.accountName : nil
        }
        return WidgetCard(
            accountId: selection == Self.allId ? nil : Int64(selection),
            accountName: selection == Self.allId
                ? WidgetCard.allAccountsLabel
                : (account?.name ?? keptName ?? "Account \(selection)"),
            period: period,
            // An all-off card renders nothing — fall back to the balance,
            // like the Android config's default card.
            fields: fields.isEmpty ? [.total] : fields
        )
    }
}

#Preview {
    NavigationStack { WidgetCardsEditor() }
}
