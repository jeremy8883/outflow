import SwiftUI

/// First-run screen: nothing works until the app knows where the Outflow
/// server lives. Mirrors the Android `SetupScreen`.
struct SetupView: View {
    let history: [String]
    let onSave: (String) -> Void

    @State private var value = ""

    private var normalized: String { HostHistory.normalize(value) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                Text("Outflow")
                    .font(.title2.bold())
                Text("Enter your Outflow server address.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .padding(.top, 8)
                    .padding(.bottom, 16)
                ServerUrlField(value: $value, history: history)
                Button("Connect") {
                    onSave(normalized)
                }
                .buttonStyle(.borderedProminent)
                .disabled(normalized.isEmpty)
                .padding(.top, 16)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(24)
        }
    }
}

#Preview {
    SetupView(history: ["https://outflow.example.com", "http://192.168.1.5:3847"]) { _ in }
}
