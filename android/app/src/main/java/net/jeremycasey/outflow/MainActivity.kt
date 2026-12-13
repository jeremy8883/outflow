package net.jeremycasey.outflow

import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.util.Log
import android.view.WindowManager
import android.webkit.CookieManager
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import net.jeremycasey.outflow.capture.CaptureQueue
import net.jeremycasey.outflow.lock.AppLock
import net.jeremycasey.outflow.lock.BiometricUnlock
import net.jeremycasey.outflow.lock.LockScreen
import net.jeremycasey.outflow.summary.DailySummaryScheduler
import net.jeremycasey.outflow.ui.theme.OutflowTheme

/**
 * Single-activity WebView shell over the hosted Outflow web app. Login persists
 * via the WebView's cookie store; file inputs (CSV import, restore-from-file)
 * are wired through the system file chooser. A failed page load swaps in a
 * native error screen (retry + app settings) — without it a dead server left
 * the app unusable with no way out.
 */
class MainActivity : ComponentActivity() {
    private var filePathCallback: ValueCallback<Array<Uri>>? = null

    // Bumped on every resume so the base URL re-reads after the user returns
    // from the app-settings screen (where it can be changed).
    private val resumeTick = mutableIntStateOf(0)

    // A pending in-app deep link (a path+query the web app understands, e.g.
    // "/transactions?category=none"), set by a notification tap. Consumed by
    // the WebView once loaded. The activity is singleTask, so a tap while the
    // app is alive arrives via onNewIntent instead of a fresh activity.
    private val deepLinkPath = mutableStateOf<String?>(null)

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        intent.getStringExtra(EXTRA_DEEP_LINK_PATH)?.let { deepLinkPath.value = it }
    }

    // App lock: when the pref is on, an opaque cover + the system unlock
    // sheet on cold start and after the background grace period. The WebView
    // stays alive (and can keep navigating, e.g. a deep link) underneath.
    private val locked = mutableStateOf(false)

    override fun onStart() {
        super.onStart()
        AppLock.activityStarted(SystemClock.elapsedRealtime())
        val lockEnabled = AppPrefs(this).appLockEnabled
        locked.value = AppLock.isLocked(lockEnabled)
        // Don't leak balances into the recents thumbnail while the lock is on.
        if (Build.VERSION.SDK_INT >= 33) setRecentsScreenshotEnabled(!lockEnabled)
        setSecureForLock(locked.value)
    }

    override fun onPause() {
        super.onPause()
        // API 31-32 have no setRecentsScreenshotEnabled: best-effort FLAG_SECURE
        // as we leave, so the thumbnail taken now comes out blank. Cleared
        // again on resume unless the lock cover is up.
        if (AppPrefs(this).appLockEnabled) setSecureForLock(true)
    }

    /** FLAG_SECURE on API 31-32 only (33+ uses setRecentsScreenshotEnabled,
     *  which doesn't also block the user's own screenshots). */
    private fun setSecureForLock(secure: Boolean) {
        if (Build.VERSION.SDK_INT >= 33) return
        if (secure) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }

    override fun onStop() {
        super.onStop()
        AppLock.activityStopped(SystemClock.elapsedRealtime())
    }

    private fun requestUnlock() {
        BiometricUnlock.show(this, "Unlock Outflow") { ok ->
            if (ok) {
                AppLock.noteUnlocked()
                locked.value = false
                setSecureForLock(false)
            }
        }
    }

    private val fileChooser =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            val cb = filePathCallback
            filePathCallback = null
            cb?.onReceiveValue(
                WebChromeClient.FileChooserParams.parseResult(result.resultCode, result.data),
            )
        }

    override fun onResume() {
        super.onResume()
        resumeTick.intValue++
        setSecureForLock(locked.value)
        // Opportunistic retry for captures queued while offline (no-op when
        // the queue is empty).
        CaptureQueue.flushAsync(this)
        // Re-arm the nightly summary if a force-stop wiped its alarm.
        DailySummaryScheduler.ensureScheduled(this)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        deepLinkPath.value = intent?.getStringExtra(EXTRA_DEEP_LINK_PATH)
        val prefs = AppPrefs(this)
        setContent {
            OutflowTheme {
                Box {
                    var baseUrl by remember { mutableStateOf(prefs.baseUrl) }
                    // Re-read after returning from the native settings screen —
                    // the server URL may have changed there.
                    LaunchedEffect(resumeTick.intValue) { baseUrl = prefs.baseUrl }
                    val url = baseUrl
                    if (url.isNullOrBlank()) {
                        SetupScreen(
                            history = prefs.hostHistory,
                            onSave = {
                                prefs.baseUrl = it
                                baseUrl = prefs.baseUrl
                            },
                        )
                    } else {
                        WebViewScreen(
                            url = url,
                            prefs = prefs,
                            locked = locked.value,
                            deepLinkPath = deepLinkPath.value,
                            onDeepLinkHandled = { deepLinkPath.value = null },
                            onPickFiles = { cb, intent ->
                                filePathCallback?.onReceiveValue(null)
                                filePathCallback = cb
                                runCatching { fileChooser.launch(intent) }
                                    .onFailure { filePathCallback = null; cb.onReceiveValue(null) }
                            },
                        )
                    }
                    if (locked.value) LockScreen(onRequestUnlock = { requestUnlock() })
                }
            }
        }
    }

    companion object {
        /** Intent extra: a path+query to open inside the WebView. */
        const val EXTRA_DEEP_LINK_PATH = "net.jeremycasey.outflow.DEEP_LINK_PATH"
    }
}

@Composable
private fun SetupScreen(history: List<String>, onSave: (String) -> Unit) {
    var value by remember { mutableStateOf("") }
    Scaffold(modifier = Modifier.fillMaxSize()) { padding ->
        Column(modifier = Modifier.padding(padding).padding(24.dp).fillMaxWidth()) {
            Text("Outflow", style = MaterialTheme.typography.headlineSmall)
            Text(
                "Enter your Outflow server address.",
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.padding(top = 8.dp, bottom = 16.dp),
            )
            ServerUrlField(
                value = value,
                onValueChange = { value = it },
                history = history,
                modifier = Modifier.fillMaxWidth(),
            )
            Button(
                onClick = { if (value.isNotBlank()) onSave(value) },
                enabled = value.isNotBlank(),
                modifier = Modifier.padding(top = 16.dp),
            ) { Text("Connect") }
        }
    }
}

@SuppressLint("SetJavaScriptEnabled")
@Composable
private fun WebViewScreen(
    url: String,
    prefs: AppPrefs,
    locked: Boolean,
    deepLinkPath: String?,
    onDeepLinkHandled: () -> Unit,
    onPickFiles: (ValueCallback<Array<Uri>>, android.content.Intent) -> Unit,
) {
    var webView by remember { mutableStateOf<WebView?>(null) }
    // Non-null once a main-frame load fails; the native error screen covers
    // the WebView (and Chrome's own error page) until a retry.
    var loadError by remember { mutableStateOf<String?>(null) }
    // False until the current page has finished loading cleanly. While false
    // the WebView underneath is blank or still showing Chrome's error page
    // from a failed load (briefly visible on retry otherwise), so a native
    // spinner covers it. Once true it stays true across in-app navigation —
    // the loaded SPA owns its own loading states.
    var pageReady by remember { mutableStateOf(false) }
    // The base URL the WebView was last pointed at — reload when settings
    // change it out from under us.
    var loadedUrl by remember { mutableStateOf(url) }
    // Mirror of webView.canGoBack() as Compose state. Reading canGoBack()
    // directly in BackHandler(enabled=) freezes at composition time — SPA
    // pushState navigations don't recompose anything, so back would exit the
    // app despite history. doUpdateVisitedHistory fires on every history
    // change (loads, pushState, goBack) and keeps this current.
    var canGoBack by remember { mutableStateOf(false) }

    LaunchedEffect(url) {
        if (url != loadedUrl) {
            loadedUrl = url
            loadError = null
            // A different server's page may still be on screen — hide it.
            pageReady = false
            webView?.loadUrl(url)
        }
    }

    // A notification tap: navigate the (already running) SPA to the filtered
    // view. On a cold start this lands right after the factory's initial
    // loadUrl and simply supersedes it.
    LaunchedEffect(deepLinkPath, webView) {
        val path = deepLinkPath ?: return@LaunchedEffect
        val view = webView ?: return@LaunchedEffect
        onDeepLinkHandled()
        // MainActivity is exported: any app can hand us a "path". Only a
        // plain path on our own server is followed (see DeepLink.resolve).
        val target = DeepLink.resolve(url, path)
        if (target == null) {
            Log.w(WebAppBridge.TAG, "ignored deep link that leaves the server origin")
            return@LaunchedEffect
        }
        loadError = null
        view.loadUrl(target)
    }

    // Hardware back navigates the web history before exiting the app — but
    // never the (hidden) page under the lock cover: there back exits instead.
    BackHandler(enabled = !locked && loadError == null && canGoBack) { webView?.goBack() }

    Scaffold(modifier = Modifier.fillMaxSize()) { padding ->
        Box(modifier = Modifier.padding(padding).fillMaxSize()) {
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { ctx ->
                    WebView(ctx).apply {
                        settings.javaScriptEnabled = true
                        settings.domStorageEnabled = true
                        // Persist cookies (the login cookie) across app restarts.
                        // First-party only: the SPA embeds nothing cross-site.
                        CookieManager.getInstance().setAcceptCookie(true)
                        val bridge = WebAppBridge(ctx, prefs)
                        addJavascriptInterface(bridge, "OutflowNative")
                        webViewClient = object : WebViewClient() {
                            // Only the configured server renders in-app. Other
                            // web links (docs, blockchain.com, Dropbox) open in
                            // the browser; any other scheme (intent:, file:,
                            // javascript:, …) is dropped. Server redirects stay
                            // in-app so an auth hop in front of the server
                            // (e.g. a reverse-proxy login) still works.
                            override fun shouldOverrideUrlLoading(
                                view: WebView,
                                request: WebResourceRequest,
                            ): Boolean {
                                val target = request.url.toString()
                                if (ServerOrigin.matches(target, prefs.baseUrl)) return false
                                val scheme = request.url.scheme?.lowercase()
                                val web = scheme == "http" || scheme == "https"
                                if (web && request.isForMainFrame && request.isRedirect) return false
                                if (web && request.isForMainFrame) {
                                    try {
                                        view.context.startActivity(
                                            Intent(Intent.ACTION_VIEW, request.url)
                                                .addCategory(Intent.CATEGORY_BROWSABLE)
                                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                                        )
                                    } catch (e: ActivityNotFoundException) {
                                        Log.w(WebAppBridge.TAG, "no app to open external link", e)
                                    }
                                } else {
                                    Log.w(WebAppBridge.TAG, "blocked navigation to a $scheme: URL")
                                }
                                return true
                            }

                            // Keeps the bridge's origin check current (it can't
                            // read the WebView from its binder thread).
                            override fun onPageStarted(view: WebView, startedUrl: String?, favicon: Bitmap?) {
                                bridge.pageUrl = startedUrl
                            }

                            // Only main-frame failures kill the app; a broken
                            // subresource (an image, a beacon) must not flip
                            // the whole screen to an error.
                            override fun onReceivedError(
                                view: WebView,
                                request: WebResourceRequest,
                                error: WebResourceError,
                            ) {
                                if (request.isForMainFrame) {
                                    loadError = error.description.toString()
                                    pageReady = false
                                }
                            }

                            override fun onReceivedHttpError(
                                view: WebView,
                                request: WebResourceRequest,
                                errorResponse: WebResourceResponse,
                            ) {
                                // The server always answers page loads with the
                                // SPA, so a main-frame HTTP error means the host
                                // is wrong or the server is down (502/530).
                                if (request.isForMainFrame) {
                                    loadError = "The server responded with HTTP ${errorResponse.statusCode}."
                                    pageReady = false
                                }
                            }

                            override fun onPageFinished(view: WebView, finishedUrl: String) {
                                // Fires after a failed load too (Chrome's error
                                // page "finishes") — only a clean load reveals
                                // the WebView.
                                if (loadError == null) pageReady = true
                            }

                            override fun doUpdateVisitedHistory(
                                view: WebView,
                                visitedUrl: String?,
                                isReload: Boolean,
                            ) {
                                bridge.pageUrl = visitedUrl
                                canGoBack = view.canGoBack()
                            }
                        }
                        webChromeClient = object : WebChromeClient() {
                            override fun onShowFileChooser(
                                view: WebView?,
                                callback: ValueCallback<Array<Uri>>,
                                params: FileChooserParams,
                            ): Boolean {
                                onPickFiles(callback, params.createIntent())
                                return true
                            }
                        }
                        loadUrl(url)
                        webView = this
                    }
                },
            )
            if (loadError == null && !pageReady) {
                LoadingScreen()
            }
            loadError?.let { detail ->
                LoadErrorScreen(
                    url = loadedUrl,
                    detail = detail,
                    onRetry = {
                        loadError = null
                        webView?.reload()
                    },
                )
            }
        }
    }
}

@Composable
private fun LoadingScreen() {
    Surface(modifier = Modifier.fillMaxSize()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
    }
}

@Composable
private fun LoadErrorScreen(url: String, detail: String, onRetry: () -> Unit) {
    val context = LocalContext.current
    Surface(modifier = Modifier.fillMaxSize()) {
        Column(
            modifier = Modifier.fillMaxSize().padding(24.dp),
            verticalArrangement = Arrangement.Center,
        ) {
            Text("Can't reach Outflow", style = MaterialTheme.typography.headlineSmall)
            Text(
                url,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.padding(top = 8.dp),
            )
            Text(
                detail,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(top = 4.dp),
            )
            Row(modifier = Modifier.padding(top = 24.dp)) {
                Button(onClick = onRetry) { Text("Try again") }
                Spacer(Modifier.width(12.dp))
                // The way out when the address itself is the problem —
                // change it in settings and the page reloads on return.
                OutlinedButton(onClick = {
                    context.startActivity(Intent(context, AppSettingsActivity::class.java))
                }) { Text("App settings") }
            }
        }
    }
}
