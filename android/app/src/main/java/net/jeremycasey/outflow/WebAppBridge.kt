package net.jeremycasey.outflow

import android.content.Context
import android.content.Intent
import android.util.Log
import android.webkit.JavascriptInterface

/**
 * JS → native bridge, exposed to the web app as `window.OutflowNative`.
 *
 * The WebView authenticates via a persisted cookie, so the app itself needs
 * nothing here. But the home-screen widget makes its own HTTP requests and can't
 * read the WebView's cookie, so the web login screen passes the session token
 * down to us (the login response echoes it in the body for exactly this) and we
 * keep it for the widget. Sign-out passes null to clear it.
 *
 * addJavascriptInterface exposes this object to whatever page the WebView is
 * showing, so every method first checks that the current main-frame page is on
 * the configured server's origin — a foreign page (should one ever load) can't
 * plant a token or poke native UI. Bridge calls arrive on a binder thread, so
 * the page URL is mirrored into [pageUrl] by the WebViewClient (UI thread)
 * rather than read from the WebView here.
 */
class WebAppBridge(private val context: Context, private val prefs: AppPrefs) {
    /** The committed main-frame URL, kept current by MainActivity's client. */
    @Volatile
    var pageUrl: String? = null

    private fun callerTrusted(method: String): Boolean {
        val ok = ServerOrigin.matches(pageUrl, prefs.baseUrl)
        if (!ok) Log.w(TAG, "bridge.$method ignored: page is not on the server origin")
        return ok
    }

    @JavascriptInterface
    fun saveToken(token: String?) {
        if (!callerTrusted("saveToken")) return
        prefs.accessToken = token?.takeIf { it.isNotBlank() }
    }

    /** Open the NATIVE app-settings screen (server URL, Google Wallet capture).
     *  The web app shows an "App settings" overflow item when this exists.
     *  Bridge methods run off the UI thread, hence NEW_TASK + app context. */
    @JavascriptInterface
    fun openAppSettings() {
        if (!callerTrusted("openAppSettings")) return
        context.applicationContext.startActivity(
            Intent(context, AppSettingsActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
        )
    }

    companion object {
        const val TAG = "OutflowWebView"
    }
}
