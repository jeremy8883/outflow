import SwiftUI
import WidgetKit

/// Load state for the WebView, owned by `WebScreen` and mutated by the
/// `WebView` coordinator's navigation callbacks.
@Observable
final class WebViewModel {
    /// Non-nil once a main-frame load fails; the native error screen covers
    /// the WebView until a retry — without it a dead server leaves the app
    /// unusable with no way out.
    var loadError: String?
    /// False until the current page has finished loading cleanly. While false
    /// the WebView underneath is blank or mid-failure, so a native spinner
    /// covers it.
    var pageReady = false
    /// Wired up by the WebView coordinator (it knows whether to reload or
    /// re-issue the original request).
    var retryHandler: (() -> Void)?
    /// Wired up by the coordinator too: navigates the live WebView to an
    /// in-app path+query the SPA understands (a widget deep link).
    var openPathHandler: ((String) -> Void)?
    /// A deep link that arrived before the WebView existed (cold start) —
    /// the coordinator drains it right after wiring the handler.
    var pendingPath: String?

    func retry() {
        loadError = nil
        retryHandler?()
    }

    func openPath(_ path: String) {
        loadError = nil
        if let openPathHandler {
            openPathHandler(path)
        } else {
            pendingPath = path
        }
    }

    func resetForNewLoad() {
        loadError = nil
        pageReady = false
    }
}

/// The WebView plus its native overlays (spinner until the first clean load,
/// full-screen error on a failed one). Mirrors the Android `WebViewScreen`.
struct WebScreen: View {
    let baseUrl: String
    /// A widget-tap deep link (path+query the SPA understands); consumed by
    /// the live WebView, then cleared via `onDeepLinkHandled`.
    let deepLinkPath: String?
    let onDeepLinkHandled: () -> Void
    let onOpenAppSettings: () -> Void

    @State private var model = WebViewModel()

    var body: some View {
        ZStack {
            WebView(
                urlString: baseUrl,
                model: model,
                onSaveToken: { token in
                    AppPrefs.shared.accessToken = token.flatMap { $0.isEmpty ? nil : $0 }
                    // The widget authenticates with this token — wake it up
                    // on login/logout.
                    WidgetCenter.shared.reloadAllTimelines()
                },
                onOpenAppSettings: onOpenAppSettings
            )
            .onChange(of: deepLinkPath, initial: true) { _, path in
                guard let path else { return }
                model.openPath(path)
                onDeepLinkHandled()
            }
            if model.loadError == nil && !model.pageReady {
                Color(.systemBackground).ignoresSafeArea()
                ProgressView()
            }
            if let detail = model.loadError {
                LoadErrorView(
                    url: baseUrl,
                    detail: detail,
                    onRetry: { model.retry() },
                    onOpenSettings: onOpenAppSettings
                )
            }
        }
    }
}

private struct LoadErrorView: View {
    let url: String
    let detail: String
    let onRetry: () -> Void
    let onOpenSettings: () -> Void

    var body: some View {
        ZStack {
            Color(.systemBackground).ignoresSafeArea()
            VStack(alignment: .leading, spacing: 0) {
                Text("Can't reach Outflow")
                    .font(.title2.bold())
                Text(url)
                    .font(.subheadline)
                    .padding(.top, 8)
                Text(detail)
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .padding(.top, 4)
                HStack(spacing: 12) {
                    Button("Try again", action: onRetry)
                        .buttonStyle(.borderedProminent)
                    // The way out when the address itself is the problem —
                    // change it in settings and the page reloads on return.
                    Button("App settings", action: onOpenSettings)
                        .buttonStyle(.bordered)
                }
                .padding(.top, 24)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(24)
        }
    }
}
