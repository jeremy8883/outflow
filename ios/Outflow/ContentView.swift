import SwiftUI

/// Root switcher for the WebView shell over the hosted Outflow web app:
/// first-run setup until a server URL exists, then the WebView. The native
/// settings sheet can change the URL, so it's re-read on dismiss and the
/// WebView reloads in place — no app restart. Mirrors the Android
/// `MainActivity` composition.
struct ContentView: View {
    @Environment(\.scenePhase) private var scenePhase
    @State private var baseUrl = AppPrefs.shared.baseUrl
    @State private var showAppSettings = false
    // A pending in-app deep link (a path+query the web app understands, e.g.
    // "/transactions?account=3&range=…"), set by a widget tap. Consumed by
    // the WebView once loaded.
    @State private var deepLinkPath: String?
    @State private var lock = AppLockController()

    var body: some View {
        ZStack {
            Group {
                if let baseUrl, !baseUrl.isEmpty {
                    WebScreen(
                        baseUrl: baseUrl,
                        deepLinkPath: deepLinkPath,
                        onDeepLinkHandled: { deepLinkPath = nil },
                        onOpenAppSettings: { showAppSettings = true }
                    )
                } else {
                    SetupView(history: AppPrefs.shared.hostHistory) { url in
                        AppPrefs.shared.baseUrl = url
                        baseUrl = AppPrefs.shared.baseUrl
                    }
                }
            }
            // Hide balances from the app-switcher snapshot the moment the
            // app leaves the foreground (only while the lock is enabled).
            if lock.enabled && scenePhase != .active && !lock.isLocked {
                PrivacyCover()
            }
            // Opaque, composed OVER the live WebView — deep-link navigation
            // still lands underneath while locked.
            if lock.isLocked {
                LockScreenView { lock.requestUnlock() }
            }
        }
        .onChange(of: scenePhase) { _, phase in
            lock.scenePhaseChanged(phase)
            if phase == .active {
                // Coming back after a long background relocks — go straight
                // to Face ID instead of waiting for a button tap.
                lock.requestUnlock()
                // Retry any captures the "Log transaction" intent couldn't send
                // (offline at tap time); failures just stay queued.
                CaptureStore.flushQuietly()
            }
        }
        .onChange(of: lock.isLocked) { _, locked in
            // The settings sheet presents above this view's ZStack, so the
            // lock can't cover it — close it instead (it reopens from the
            // web overflow menu once unlocked). Android gates its settings
            // activity the same way.
            if locked { showAppSettings = false }
        }
        .onOpenURL { url in
            // outflow://widget/transactions?… → the SPA path+query. Any app or
            // page can open an outflow:// URL, so only the widget's exact
            // shape gets through (the WebView re-checks the final origin).
            if let path = DeepLink.path(from: url) { deepLinkPath = path }
        }
        .sheet(isPresented: $showAppSettings, onDismiss: {
            // The server URL may have changed there.
            baseUrl = AppPrefs.shared.baseUrl
        }) {
            AppSettingsView()
        }
    }
}

#Preview {
    ContentView()
}
