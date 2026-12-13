import SwiftUI

/// The server-URL input, shared by the first-run setup screen and the app
/// settings. Free text plus autocomplete suggestions of previously used hosts
/// (`AppPrefs.hostHistory`) — switching between the production URL and a LAN dev
/// box shouldn't mean retyping either. Mirrors the Android `ServerUrlField`;
/// iOS has no exposed-dropdown control, so suggestions render as tappable rows
/// under the field while it's focused.
struct ServerUrlField: View {
    @Binding var value: String
    let history: [String]

    @FocusState private var focused: Bool

    private var suggestions: [String] {
        let typed = HostHistory.normalize(value)
        // Filter as the user types, but when the field holds a known host (the
        // settings screen opens with the current one) offer all the *others* —
        // filtering by the current value would leave nothing to switch to.
        if typed.isEmpty || history.contains(typed) {
            return history.filter { $0 != typed }
        }
        return history.filter { $0.localizedCaseInsensitiveContains(typed) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Server URL")
                .font(.caption)
                .foregroundStyle(.secondary)
            TextField("https://outflow.example.com", text: $value)
                .textFieldStyle(.roundedBorder)
                .keyboardType(.URL)
                .textContentType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focused)
            // Cleartext is allowed for LAN dev boxes, but plain http:// to a
            // public host would send the password and ledger in the clear.
            if ServerOrigin.isInsecurePublic(value) {
                Text("Not encrypted: http:// sends your login and data in plain text. Use https:// unless this is your home network.")
                    .font(.caption)
                    .foregroundStyle(.red)
            }
            if focused && !suggestions.isEmpty {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(suggestions, id: \.self) { host in
                        Button {
                            value = host
                            focused = false
                        } label: {
                            Text(host)
                                .lineLimit(1)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 10)
                        }
                        .buttonStyle(.plain)
                        if host != suggestions.last {
                            Divider()
                        }
                    }
                }
                .background(.background.secondary, in: RoundedRectangle(cornerRadius: 8))
            }
        }
    }
}
