import SwiftUI
import WebKit

/// The WKWebView wrapper for the hosted Outflow web app. Login persists via
/// the default WKWebsiteDataStore's cookie storage; `<input type="file">`
/// (CSV import, restore-from-file) gets the system document picker from
/// WKWebView for free — no chooser plumbing like Android needed.
///
/// The JS → native bridge is a user script that defines `window.OutflowNative`
/// (the same shape the Android shell exposes via addJavascriptInterface, so
/// the web app's feature detection in src/utils/native.ts works unchanged)
/// and forwards calls through a script message handler. Messages are only
/// honoured from the main frame of the configured server's origin, and only
/// that origin renders in-app — anything else opens in the system browser.
struct WebView: UIViewRepresentable {
    let urlString: String
    let model: WebViewModel
    let onSaveToken: (String?) -> Void
    let onOpenAppSettings: () -> Void

    private static let messageHandlerName = "outflow"

    private static let bridgeScript = """
    window.OutflowNative = {
      saveToken: function (token) {
        window.webkit.messageHandlers.outflow.postMessage({
          fn: "saveToken",
          token: token == null ? null : String(token),
        });
      },
      openAppSettings: function () {
        window.webkit.messageHandlers.outflow.postMessage({ fn: "openAppSettings" });
      },
    };
    """

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.userContentController.addUserScript(
            WKUserScript(source: Self.bridgeScript, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        )
        config.userContentController.add(context.coordinator, name: Self.messageHandlerName)

        let webView = WKWebView(frame: .zero, configuration: config)
        webView.navigationDelegate = context.coordinator
        webView.uiDelegate = context.coordinator
        // Edge swipes navigate the SPA's history — the counterpart of the
        // Android shell's hardware-back handling.
        webView.allowsBackForwardNavigationGestures = true
        // Avoid a white flash before the page paints in dark mode.
        webView.isOpaque = false
        webView.backgroundColor = .systemBackground
        #if DEBUG
        // Inspectable from Safari's Develop menu on a connected Mac.
        webView.isInspectable = true
        #endif

        context.coordinator.webView = webView
        model.retryHandler = { [weak coordinator = context.coordinator] in coordinator?.retry() }
        model.openPathHandler = { [weak coordinator = context.coordinator] in coordinator?.openPath($0) }
        context.coordinator.load(urlString)
        // A deep link that raced ahead of the WebView (cold start from a
        // widget tap) supersedes the initial load.
        if let pending = model.pendingPath {
            model.pendingPath = nil
            context.coordinator.openPath(pending)
        }
        return webView
    }

    func updateUIView(_ webView: WKWebView, context: Context) {
        context.coordinator.parent = self
        // The base URL changed out from under us (the settings screen) —
        // reload in place. A different server's page may still be on screen,
        // so hide it until the new load finishes.
        if urlString != context.coordinator.loadedUrlString {
            let coordinator = context.coordinator
            DispatchQueue.main.async {
                self.model.resetForNewLoad()
                coordinator.load(self.urlString)
            }
        }
    }

    static func dismantleUIView(_ webView: WKWebView, coordinator: Coordinator) {
        // The user content controller retains its message handlers (a retain
        // cycle through the coordinator otherwise).
        webView.configuration.userContentController.removeScriptMessageHandler(forName: messageHandlerName)
    }

    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler {
        var parent: WebView
        weak var webView: WKWebView?
        private(set) var loadedUrlString = ""

        init(_ parent: WebView) {
            self.parent = parent
        }

        func load(_ urlString: String) {
            loadedUrlString = urlString
            guard let webView else { return }
            if let url = URL(string: urlString), url.scheme != nil {
                webView.load(URLRequest(url: url))
            } else {
                parent.model.loadError = "“\(urlString)” is not a valid URL."
            }
        }

        func retry() {
            guard let webView else { return }
            // After a failed *provisional* navigation nothing is committed and
            // reload() is a no-op — re-issue the original load instead.
            if webView.url != nil {
                webView.reload()
            } else {
                load(loadedUrlString)
            }
        }

        /// A widget tap: navigate the (already running) SPA to the filtered
        /// view. On a cold start this lands right after the initial load and
        /// simply supersedes it. Only a plain path on our own server is
        /// followed (see `DeepLink.resolve`) — `outflow://` URLs can be opened
        /// by any app or web page.
        func openPath(_ path: String) {
            guard let webView else { return }
            guard let url = DeepLink.resolve(baseUrl: loadedUrlString, path: path) else {
                print("Outflow: ignored deep link that leaves the server origin")
                return
            }
            webView.load(URLRequest(url: url))
        }

        /// Opens an http(s) URL in the system browser; other schemes (tel:,
        /// other apps' custom schemes, …) are dropped.
        private func openExternally(_ url: URL) {
            guard let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" else { return }
            UIApplication.shared.open(url)
        }

        // MARK: WKNavigationDelegate

        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationAction: WKNavigationAction,
            decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
        ) {
            // target="_blank" (no target frame) is handled by
            // createWebViewWith below; subframes are left alone (the SPA
            // embeds none, and they can't reach the bridge).
            guard let frame = navigationAction.targetFrame, frame.isMainFrame else {
                decisionHandler(.allow)
                return
            }
            // Only the configured server renders in-app. Other web links
            // (docs, blockchain.com, Dropbox) open in the browser; any other
            // scheme is dropped.
            guard let url = navigationAction.request.url else {
                decisionHandler(.cancel)
                return
            }
            if ServerOrigin.matches(url, baseUrl: loadedUrlString) {
                decisionHandler(.allow)
                return
            }
            openExternally(url)
            decisionHandler(.cancel)
        }

        // Unlike Android, these fire for main-frame document loads only — a
        // broken subresource can't flip the screen to an error.
        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            fail(error)
        }

        func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            fail(error)
        }

        private func fail(_ error: Error) {
            // A superseded load (rapid retry, a redirect mid-flight) is not a
            // dead server.
            if (error as NSError).code == NSURLErrorCancelled { return }
            parent.model.loadError = error.localizedDescription
            parent.model.pageReady = false
        }

        func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationResponse: WKNavigationResponse,
            decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
        ) {
            // The server always answers page loads with the SPA, so a
            // main-frame HTTP error means the host is wrong or the
            // server is down (502/530).
            if navigationResponse.isForMainFrame,
               let response = navigationResponse.response as? HTTPURLResponse,
               response.statusCode >= 400 {
                parent.model.loadError = "The server responded with HTTP \(response.statusCode)."
                parent.model.pageReady = false
                decisionHandler(.cancel)
                return
            }
            decisionHandler(.allow)
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            // Only a clean load reveals the WebView. Once true it stays true
            // across in-app navigation (pushState doesn't re-fire this) — the
            // loaded SPA owns its own loading states.
            if parent.model.loadError == nil {
                parent.model.pageReady = true
            }
        }

        // MARK: WKUIDelegate

        func webView(
            _ webView: WKWebView,
            createWebViewWith configuration: WKWebViewConfiguration,
            for navigationAction: WKNavigationAction,
            windowFeatures: WKWindowFeatures
        ) -> WKWebView? {
            // target="_blank" links (e.g. a wallet address on blockchain.com)
            // open in the system browser; returning nil would silently drop
            // them.
            if let url = navigationAction.request.url {
                openExternally(url)
            }
            return nil
        }

        // MARK: WKScriptMessageHandler

        func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
            guard message.name == WebView.messageHandlerName,
                  let body = message.body as? [String: Any],
                  let fn = body["fn"] as? String
            else { return }
            // Only the server's own page may plant a token or open settings —
            // never a foreign page or an embedded frame.
            let origin = message.frameInfo.securityOrigin
            guard message.frameInfo.isMainFrame,
                  let caller = ServerOrigin.key(scheme: origin.`protocol`, host: origin.host, port: origin.port),
                  caller == ServerOrigin.of(URL(string: loadedUrlString))
            else {
                print("Outflow: bridge.\(fn) ignored: caller is not the server origin")
                return
            }
            switch fn {
            case "saveToken":
                // NSNull (a JS null on sign-out) fails the cast — exactly the
                // clear-the-token behavior we want.
                parent.onSaveToken(body["token"] as? String)
            case "openAppSettings":
                parent.onOpenAppSettings()
            default:
                break
            }
        }
    }
}
