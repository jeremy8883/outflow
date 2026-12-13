import SwiftUI

/// Native app settings, opened from the web app's overflow menu ("App
/// settings", via the JS bridge) or from the load-error screen. Phase 1 hosts
/// only the server URL (previously settable only on first run); the capture
/// setup guide, app lock and nightly summary land here in later phases.
struct AppSettingsView: View {
    @Environment(\.dismiss) private var dismiss

    @State private var url: String
    @State private var history: [String]
    @State private var saved = false
    @State private var appLockEnabled = AppPrefs.shared.appLockEnabled
    @State private var appLockError: String?

    init() {
        let prefs = AppPrefs.shared
        _url = State(initialValue: prefs.baseUrl ?? "")
        _history = State(initialValue: prefs.hostHistory)
    }

    private var canSave: Bool {
        let normalized = HostHistory.normalize(url)
        return !normalized.isEmpty && normalized != AppPrefs.shared.baseUrl
    }

    /// Turning the lock ON runs a confirm prompt first and flips the pref
    /// only on success — never trust an unverified prompt as the only way
    /// into the app (Android parity). This screen is itself behind the lock,
    /// so turning it OFF is a plain switch.
    private var appLockBinding: Binding<Bool> {
        Binding(
            get: { appLockEnabled },
            set: { on in
                appLockError = nil
                guard on else {
                    appLockEnabled = false
                    AppPrefs.shared.appLockEnabled = false
                    return
                }
                Task {
                    do {
                        if try await AppLockController.deviceAuth(reason: "Confirm to turn on the app lock") {
                            appLockEnabled = true
                            AppPrefs.shared.appLockEnabled = true
                        }
                    } catch {
                        // e.g. no passcode set on the device, or the user
                        // cancelled — the toggle stays off either way.
                        appLockError = error.localizedDescription
                    }
                }
            }
        )
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    GroupBox("Server") {
                        VStack(alignment: .leading, spacing: 8) {
                            ServerUrlField(value: $url, history: history)
                            HStack(spacing: 12) {
                                Button("Save") {
                                    AppPrefs.shared.baseUrl = url
                                    // Saving pushes the URL to the front of the
                                    // history, so re-read it.
                                    history = AppPrefs.shared.hostHistory
                                    saved = true
                                }
                                .buttonStyle(.bordered)
                                .disabled(!canSave)
                                if saved {
                                    Text("Saved — Outflow reloads when you go back.")
                                        .font(.footnote)
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 4)
                    }
                    GroupBox("Security") {
                        VStack(alignment: .leading, spacing: 8) {
                            Toggle("Require Face ID or passcode", isOn: appLockBinding)
                            Text("Locks Outflow when it opens, and after more than a minute in the background.")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            if let appLockError {
                                Text(appLockError)
                                    .font(.footnote)
                                    .foregroundStyle(.red)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 4)
                    }
                    GroupBox("Apple Pay capture") {
                        VStack(alignment: .leading, spacing: 8) {
                            Text("Log tap-to-pay purchases into Outflow the moment they happen, routed to the right account per card, via a Shortcuts automation.")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            NavigationLink("Set up payment capture") {
                                CaptureSettingsView()
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 4)
                    }
                    GroupBox("Home-screen widget") {
                        VStack(alignment: .leading, spacing: 8) {
                            Text("The widget shows a list of cards — one account and period each, in your order. Until you add any, it shows a default all-accounts card.")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            NavigationLink("Manage widget cards") {
                                WidgetCardsEditor()
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 4)
                    }
                }
                .padding(16)
            }
            .navigationTitle("App settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }
}

#Preview {
    AppSettingsView()
}
