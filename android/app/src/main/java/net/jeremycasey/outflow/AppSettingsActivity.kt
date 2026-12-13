package net.jeremycasey.outflow

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberTimePickerState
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
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.launch
import net.jeremycasey.outflow.capture.CaptureQueue
import net.jeremycasey.outflow.lock.AppLock
import net.jeremycasey.outflow.lock.BiometricUnlock
import net.jeremycasey.outflow.lock.LockScreen
import net.jeremycasey.outflow.summary.DailySummaryNotifier
import net.jeremycasey.outflow.summary.DailySummaryScheduler
import net.jeremycasey.outflow.ui.theme.OutflowTheme
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import net.jeremycasey.outflow.widget.Account
import net.jeremycasey.outflow.widget.OutflowApi

/**
 * Native app settings, opened from the web app's overflow menu ("App
 * settings", via the JS bridge). Hosts the things the web UI can't:
 *  - the server URL (previously settable only on first run);
 *  - the Google Wallet capture opt-in: notification access (a system special
 *    access the user must grant by hand), the target account, and the offline
 *    queue's state.
 */
class AppSettingsActivity : ComponentActivity() {
    // Bumped on every resume so the notification-access status re-reads after
    // the user returns from the system settings screen.
    private val resumeTick = mutableIntStateOf(0)

    // POST_NOTIFICATIONS (runtime on 13+), asked for lazily when a feature
    // that posts notifications is switched on. A denial isn't fatal — the
    // features still run, their notifications just stay invisible until the
    // user grants it from system settings.
    private val notificationPermission =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

    private fun ensureNotificationPermission() {
        if (Build.VERSION.SDK_INT >= 33 &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            notificationPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    override fun onResume() {
        super.onResume()
        resumeTick.intValue++
    }

    // Same gate as MainActivity — defense in depth: the lock mustn't be
    // switchable off from a settings screen that outlived the grace period.
    private val locked = mutableStateOf(false)

    override fun onStart() {
        super.onStart()
        AppLock.activityStarted(SystemClock.elapsedRealtime())
        locked.value = AppLock.isLocked(AppPrefs(this).appLockEnabled)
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
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Android 15+ (targetSdk 35+) forces edge-to-edge regardless, but the
        // status-bar icon contrast still comes from the XML theme (always
        // white) — this sets it from light/dark mode like MainActivity.
        enableEdgeToEdge()
        val prefs = AppPrefs(this)
        setContent {
            OutflowTheme {
                if (locked.value) {
                    LockScreen(onRequestUnlock = { requestUnlock() })
                    return@OutflowTheme
                }
                SettingsScreen(
                    prefs = prefs,
                    api = OutflowApi(this),
                    resumeTick = resumeTick.intValue,
                    onClose = { finish() },
                    hasNotificationAccess = { hasNotificationAccess() },
                    isLockAvailable = { BiometricUnlock.available(this) },
                    onConfirmEnableLock = { onDone ->
                        BiometricUnlock.show(this, "Confirm to enable app lock") { ok ->
                            // A fresh unlock, so enabling doesn't immediately
                            // cover this very screen.
                            if (ok) AppLock.noteUnlocked()
                            onDone(ok)
                        }
                    },
                    onOpenNotificationAccess = {
                        startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
                    },
                    onNotificationsNeeded = { ensureNotificationPermission() },
                    onPreviewSummary = { onDone ->
                        lifecycleScope.launch {
                            onDone(
                                DailySummaryNotifier.fetchAndNotify(this@AppSettingsActivity)
                                    ?: "Sent — check your notifications.",
                            )
                        }
                    },
                    onSendNow = { onDone ->
                        lifecycleScope.launch {
                            val result = runCatching { CaptureQueue.flush(this@AppSettingsActivity) }
                            onDone(
                                result.fold(
                                    onSuccess = { n ->
                                        if (n == 0) "Nothing queued." else "Sent $n capture(s)."
                                    },
                                    onFailure = { e -> e.message ?: "Couldn't send" },
                                ),
                            )
                        }
                    },
                )
            }
        }
    }

    private fun hasNotificationAccess(): Boolean =
        Settings.Secure.getString(contentResolver, "enabled_notification_listeners")
            ?.split(':')
            ?.any { it.startsWith(packageName) } == true
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SettingsScreen(
    prefs: AppPrefs,
    api: OutflowApi,
    resumeTick: Int,
    onClose: () -> Unit,
    hasNotificationAccess: () -> Boolean,
    isLockAvailable: () -> Boolean,
    onConfirmEnableLock: (onDone: (Boolean) -> Unit) -> Unit,
    onOpenNotificationAccess: () -> Unit,
    onNotificationsNeeded: () -> Unit,
    onPreviewSummary: (onDone: (String) -> Unit) -> Unit,
    onSendNow: (onDone: (String) -> Unit) -> Unit,
) {
    Scaffold(
        modifier = Modifier.fillMaxSize(),
        // An explicit way out: this activity sits on top of the WebView, and
        // the system back gesture alone isn't discoverable enough.
        topBar = {
            TopAppBar(
                title = { Text("App settings") },
                navigationIcon = {
                    IconButton(onClick = onClose) {
                        Icon(
                            Icons.AutoMirrored.Filled.ArrowBack,
                            contentDescription = "Back to Outflow",
                        )
                    }
                },
            )
        },
    ) { padding ->
        Column(
            // The 16dp is content padding — it must come after verticalScroll
            // so the scroll viewport runs edge to edge and the content (not
            // the scroll area) carries the margins.
            modifier = Modifier
                .padding(padding)
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
        ) {
            ServerSection(prefs)
            AppLockSection(
                prefs = prefs,
                resumeTick = resumeTick,
                isLockAvailable = isLockAvailable,
                onConfirmEnableLock = onConfirmEnableLock,
            )
            WalletCaptureSection(
                prefs = prefs,
                api = api,
                resumeTick = resumeTick,
                hasNotificationAccess = hasNotificationAccess,
                onOpenNotificationAccess = onOpenNotificationAccess,
                onNotificationsNeeded = onNotificationsNeeded,
                onSendNow = onSendNow,
            )
            NightlySummarySection(
                prefs = prefs,
                onNotificationsNeeded = onNotificationsNeeded,
                onPreviewSummary = onPreviewSummary,
            )
        }
    }
}

@Composable
private fun ServerSection(prefs: AppPrefs) {
    var url by remember { mutableStateOf(prefs.baseUrl ?: "") }
    // Saving pushes the URL to the front of the history, so re-read it.
    var history by remember { mutableStateOf(prefs.hostHistory) }
    var saved by remember { mutableStateOf(false) }
    Card(modifier = Modifier.fillMaxWidth()) {
        Column(modifier = Modifier.padding(16.dp)) {
            Text("Server", style = MaterialTheme.typography.titleMedium)
            ServerUrlField(
                value = url,
                onValueChange = { url = it; saved = false },
                history = history,
                modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
            )
            Row(modifier = Modifier.padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                OutlinedButton(
                    onClick = {
                        prefs.baseUrl = url
                        history = prefs.hostHistory
                        saved = true
                    },
                    enabled = url.isNotBlank() && url.trim().trimEnd('/') != prefs.baseUrl,
                ) { Text("Save") }
                if (saved) {
                    Spacer(Modifier.width(12.dp))
                    Text("Saved — Outflow reloads when you go back.", style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}

@Composable
private fun AppLockSection(
    prefs: AppPrefs,
    resumeTick: Int,
    isLockAvailable: () -> Boolean,
    onConfirmEnableLock: (onDone: (Boolean) -> Unit) -> Unit,
) {
    var enabled by remember { mutableStateOf(prefs.appLockEnabled) }
    // Re-checked on return from system settings, where a screen lock or a
    // fingerprint may have just been enrolled.
    val available = remember(resumeTick) { isLockAvailable() }
    Card(modifier = Modifier.fillMaxWidth().padding(top = 16.dp)) {
        Column(modifier = Modifier.padding(16.dp)) {
            Text("Security", style = MaterialTheme.typography.titleMedium)
            Text(
                "Requires your fingerprint — or your device PIN as a fallback — " +
                    "to open Outflow after it's been in the background for a " +
                    "minute. Also covers the widget's setup screen (the widget's " +
                    "cards themselves stay visible).",
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.padding(top = 4.dp),
            )
            Row(
                modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Require unlock to open", modifier = Modifier.weight(1f))
                Switch(
                    checked = enabled,
                    enabled = available,
                    onCheckedChange = { on ->
                        if (on) {
                            // Prove auth works before it can lock anyone out;
                            // the pref flips only on success.
                            onConfirmEnableLock { ok ->
                                if (ok) {
                                    enabled = true
                                    prefs.appLockEnabled = true
                                }
                            }
                        } else {
                            // The user authenticated to get here — no re-ask.
                            enabled = false
                            prefs.appLockEnabled = false
                        }
                    },
                )
            }
            if (!available) {
                Text(
                    "Set up a screen lock or fingerprint in your device's " +
                        "system settings first.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
        }
    }
}

@Composable
private fun WalletCaptureSection(
    prefs: AppPrefs,
    api: OutflowApi,
    resumeTick: Int,
    hasNotificationAccess: () -> Boolean,
    onOpenNotificationAccess: () -> Unit,
    onNotificationsNeeded: () -> Unit,
    onSendNow: (onDone: (String) -> Unit) -> Unit,
) {
    var enabled by remember { mutableStateOf(prefs.captureEnabled) }
    var autoDismiss by remember { mutableStateOf(prefs.captureAutoDismiss) }
    var accountId by remember { mutableStateOf(prefs.captureAccountId) }
    var accountName by remember { mutableStateOf(prefs.captureAccountName) }
    var accounts by remember { mutableStateOf<List<Account>?>(null) }
    var accountsError by remember { mutableStateOf<String?>(null) }
    var pickerOpen by remember { mutableStateOf(false) }
    var sendResult by remember { mutableStateOf<String?>(null) }
    // Re-evaluated when the user comes back from the system settings screen
    // (resumeTick) — a plain read would go stale.
    val accessGranted = remember(resumeTick) { hasNotificationAccess() }

    // The account list needs the network; load it lazily once the section is
    // shown. The screen still works offline (name from prefs).
    LaunchedEffect(Unit) {
        runCatching { api.listAccounts() }
            .onSuccess { accounts = it }
            .onFailure { accountsError = it.message ?: "Couldn't load accounts" }
    }

    Card(modifier = Modifier.fillMaxWidth().padding(top = 16.dp)) {
        Column(modifier = Modifier.padding(16.dp)) {
            Text("Google Wallet capture", style = MaterialTheme.typography.titleMedium)
            Text(
                "Reads Wallet's tap-to-pay notifications and adds each payment " +
                    "to Outflow as a pending transaction — with the exact time, " +
                    "and attributed to you. The bank import replaces it when the " +
                    "payment posts. Only Google Wallet notifications are read, " +
                    "and only while this is on.",
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.padding(top = 4.dp),
            )

            Row(
                modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Capture payments", modifier = Modifier.weight(1f))
                Switch(
                    checked = enabled,
                    onCheckedChange = {
                        enabled = it
                        prefs.captureEnabled = it
                        // Captures can raise a "needs a category" notification.
                        if (it) onNotificationsNeeded()
                    },
                )
            }

            if (enabled) {
                // Step 1: notification access (system special access).
                if (!accessGranted) {
                    Text(
                        "Notification access is required. Android will show a " +
                            "warning — the service only ever reads Google Wallet " +
                            "payment notifications.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                        modifier = Modifier.padding(top = 12.dp),
                    )
                    Button(
                        onClick = onOpenNotificationAccess,
                        modifier = Modifier.padding(top = 8.dp),
                    ) { Text("Grant notification access") }
                } else {
                    Text(
                        "Notification access granted ✓",
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.padding(top = 12.dp),
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("Auto-dismiss Wallet notifications")
                        Text(
                            "Clears the Wallet notification once its payment is " +
                                "captured. Notifications that can't be read as a " +
                                "payment (tickets, passes) are always left alone.",
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                    Switch(
                        checked = autoDismiss,
                        onCheckedChange = {
                            autoDismiss = it
                            prefs.captureAutoDismiss = it
                        },
                    )
                }

                // Step 2: which account captures land in.
                Text(
                    "Captured payments go to:",
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.padding(top = 12.dp),
                )
                OutlinedButton(onClick = { pickerOpen = true }, modifier = Modifier.padding(top = 4.dp)) {
                    Text(accountName ?: "Choose account…")
                }
                DropdownMenu(expanded = pickerOpen, onDismissRequest = { pickerOpen = false }) {
                    accounts?.forEach { a ->
                        DropdownMenuItem(
                            text = { Text("${a.name} (${a.currency})") },
                            onClick = {
                                accountId = a.id
                                accountName = a.name
                                prefs.captureAccountId = a.id
                                prefs.captureAccountName = a.name
                                pickerOpen = false
                            },
                        )
                    }
                }
                if (accounts == null && accountsError == null) {
                    CircularProgressIndicator(modifier = Modifier.padding(top = 8.dp))
                }
                accountsError?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                }
                if (accountId <= 0) {
                    Text(
                        "Captures are ignored until an account is chosen.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                        modifier = Modifier.padding(top = 4.dp),
                    )
                }

                // Queue state + manual flush — only when something is actually
                // stuck. The queue drains within moments of connectivity, so
                // the healthy state (empty) needs no UI at all. Re-read after
                // a resume or a send so the count stays honest.
                val context = LocalContext.current
                val queued = remember(resumeTick, sendResult) { CaptureQueue.size(context) }
                if (queued > 0) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "$queued captured payment(s) waiting to reach the " +
                                "server (retried automatically).",
                            style = MaterialTheme.typography.bodySmall,
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedButton(onClick = { onSendNow { sendResult = it } }) { Text("Send now") }
                    }
                }
                // Kept outside the `queued > 0` block: a successful send
                // empties the queue and hides the row, but its outcome
                // ("Sent 1 capture(s).") must stay on screen.
                sendResult?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(top = 4.dp))
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun NightlySummarySection(
    prefs: AppPrefs,
    onNotificationsNeeded: () -> Unit,
    onPreviewSummary: (onDone: (String) -> Unit) -> Unit,
) {
    var enabled by remember { mutableStateOf(prefs.nightlySummaryEnabled) }
    var hour by remember { mutableIntStateOf(prefs.nightlySummaryHour) }
    var minute by remember { mutableIntStateOf(prefs.nightlySummaryMinute) }
    var pickerOpen by remember { mutableStateOf(false) }
    var previewResult by remember { mutableStateOf<String?>(null) }
    val context = LocalContext.current
    Card(modifier = Modifier.fillMaxWidth().padding(top = 16.dp)) {
        Column(modifier = Modifier.padding(16.dp)) {
            Text("Nightly summary", style = MaterialTheme.typography.titleMedium)
            Text(
                "An evening notification with what you spent today, against " +
                    "your 30-day average. When an Anthropic API key is set up " +
                    "in Outflow's settings, it includes a short AI note on the " +
                    "day. Tapping it opens today's transactions.",
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.padding(top = 4.dp),
            )
            Row(
                modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Daily spend summary", modifier = Modifier.weight(1f))
                Switch(
                    checked = enabled,
                    onCheckedChange = {
                        enabled = it
                        prefs.nightlySummaryEnabled = it
                        if (it) {
                            DailySummaryScheduler.schedule(context)
                            onNotificationsNeeded()
                        } else {
                            DailySummaryScheduler.cancel(context)
                        }
                    },
                )
            }
            if (enabled) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Notify at", modifier = Modifier.weight(1f))
                    OutlinedButton(onClick = { pickerOpen = true }) {
                        Text(formatTimeOfDay(hour, minute))
                    }
                }
                // End-to-end test of the whole path (server, login token,
                // notification permission) without waiting for tonight.
                Row(
                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Try it now", modifier = Modifier.weight(1f))
                    OutlinedButton(onClick = { onPreviewSummary { previewResult = it } }) {
                        Text("Send now")
                    }
                }
                previewResult?.let {
                    Text(
                        it,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.padding(top = 4.dp),
                    )
                }
            }
        }
    }
    if (pickerOpen) {
        val state = rememberTimePickerState(initialHour = hour, initialMinute = minute)
        AlertDialog(
            onDismissRequest = { pickerOpen = false },
            title = { Text("Daily summary time") },
            text = { TimePicker(state = state) },
            confirmButton = {
                TextButton(onClick = {
                    hour = state.hour
                    minute = state.minute
                    prefs.nightlySummaryHour = state.hour
                    prefs.nightlySummaryMinute = state.minute
                    // Same PendingIntent → the existing alarm is replaced.
                    DailySummaryScheduler.schedule(context)
                    pickerOpen = false
                }) { Text("OK") }
            },
            dismissButton = {
                TextButton(onClick = { pickerOpen = false }) { Text("Cancel") }
            },
        )
    }
}

private fun formatTimeOfDay(hour: Int, minute: Int): String =
    LocalTime.of(hour, minute).format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT))
