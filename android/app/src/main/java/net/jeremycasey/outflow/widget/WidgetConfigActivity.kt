package net.jeremycasey.outflow.widget

import android.appwidget.AppWidgetManager
import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.runtime.toMutableStateList
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.unit.dp
import androidx.glance.appwidget.GlanceAppWidgetManager
import androidx.glance.appwidget.state.updateAppWidgetState
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.launch
import net.jeremycasey.outflow.AppPrefs
import net.jeremycasey.outflow.lock.AppLock
import net.jeremycasey.outflow.lock.BiometricUnlock
import net.jeremycasey.outflow.lock.LockScreen
import net.jeremycasey.outflow.ui.theme.OutflowTheme

/** Configuration screen launched when a widget is added (or reconfigured). */
class WidgetConfigActivity : ComponentActivity() {
    // App-lock gate, same as MainActivity: this screen opens straight from
    // the home screen (widget reconfigure) and lists account names.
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
        // Status-bar icon contrast in light/dark mode — same fix as
        // AppSettingsActivity (the XML theme alone leaves the icons white).
        enableEdgeToEdge()
        val appWidgetId = intent?.extras?.getInt(
            AppWidgetManager.EXTRA_APPWIDGET_ID,
            AppWidgetManager.INVALID_APPWIDGET_ID,
        ) ?: AppWidgetManager.INVALID_APPWIDGET_ID
        // Default to cancelled so backing out doesn't place a broken widget.
        setResult(RESULT_CANCELED)
        if (appWidgetId == AppWidgetManager.INVALID_APPWIDGET_ID) {
            finish()
            return
        }

        setContent {
            OutflowTheme {
                if (locked.value) {
                    LockScreen(onRequestUnlock = { requestUnlock() })
                    return@OutflowTheme
                }
                ConfigScreen(
                    initial = WidgetStore.load(this, appWidgetId),
                    initialFont = WidgetStore.loadFontSize(this, appWidgetId),
                    api = OutflowApi(this),
                    onSave = { cards, font -> save(appWidgetId, cards, font) },
                )
            }
        }
    }

    private fun save(appWidgetId: Int, cards: List<WidgetCard>, font: WidgetFontSize) {
        WidgetStore.save(this, appWidgetId, cards)
        WidgetStore.saveFontSize(this, appWidgetId, font)
        lifecycleScope.launch {
            val gid = GlanceAppWidgetManager(this@WidgetConfigActivity).getGlanceIdBy(appWidgetId)
            // update() alone only recomposes an already-live widget session
            // with its stale in-memory config — bumping the revision is what
            // makes the composition reload (see CONFIG_REV in the widget).
            updateAppWidgetState(this@WidgetConfigActivity, gid) { prefs ->
                prefs[OutflowGlanceWidget.CONFIG_REV] =
                    (prefs[OutflowGlanceWidget.CONFIG_REV] ?: 0L) + 1
            }
            OutflowGlanceWidget().update(this@WidgetConfigActivity, gid)
            setResult(
                RESULT_OK,
                Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, appWidgetId),
            )
            finish()
        }
    }
}

@Composable
private fun ConfigScreen(
    initial: List<WidgetCard>,
    initialFont: WidgetFontSize,
    api: OutflowApi,
    onSave: (List<WidgetCard>, WidgetFontSize) -> Unit,
) {
    var accounts by remember { mutableStateOf<List<Account>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var font by remember { mutableStateOf(initialFont) }
    val cards: SnapshotStateList<WidgetCard> = remember { initial.toMutableStateList() }
    val scrollState = rememberScrollState()
    // Laid-out height of each card editor (by list index, padding included),
    // so a move can shift the scroll by exactly the distance the moved card
    // travels — it stays put on screen instead of the list jumping around it.
    val cardHeights = remember { mutableMapOf<Int, Int>() }
    fun moveCard(from: Int, to: Int) {
        cards.add(to, cards.removeAt(from))
        // The moved card travels by the height of the card it swapped with.
        cardHeights[to]?.let { swapped ->
            scrollState.dispatchRawDelta(if (to > from) swapped.toFloat() else -swapped.toFloat())
        }
    }

    LaunchedEffect(Unit) {
        runCatching { api.listAccounts() }
            .onSuccess { accounts = it }
            .onFailure { error = it.message ?: "Couldn't load accounts" }
    }

    Scaffold(modifier = Modifier.fillMaxSize()) { padding ->
        Column(
            modifier = Modifier
                .padding(padding)
                .padding(16.dp)
                .fillMaxSize()
                .verticalScroll(scrollState),
        ) {
            Text("Widget cards", style = MaterialTheme.typography.headlineSmall)
            val accs = accounts
            when {
                error != null -> Text(error!!, modifier = Modifier.padding(top = 12.dp))
                accs == null -> CircularProgressIndicator(modifier = Modifier.padding(top = 16.dp))
                else -> {
                    cards.forEachIndexed { i, card ->
                        CardEditor(
                            card = card,
                            accounts = accs,
                            onChange = { cards[i] = it },
                            onRemove = { cards.removeAt(i) },
                            onMoveUp = if (i > 0) ({ moveCard(i, i - 1) }) else null,
                            onMoveDown = if (i < cards.lastIndex) ({ moveCard(i, i + 1) }) else null,
                            modifier = Modifier.onGloballyPositioned { cardHeights[i] = it.size.height },
                        )
                    }
                    OutlinedButton(
                        onClick = {
                            val a = accs.first()
                            cards.add(
                                WidgetCard(a.id, a.name, Period.THIS_MONTH, setOf(StatField.TOTAL)),
                            )
                        },
                        enabled = accs.isNotEmpty(),
                        modifier = Modifier.padding(top = 8.dp),
                    ) { Text("Add card") }
                    // Per-card settings above, whole-widget settings below.
                    HorizontalDivider(modifier = Modifier.padding(top = 16.dp))
                    Dropdown(
                        label = "Text size",
                        current = font.label,
                        options = WidgetFontSize.entries.map { it.label },
                        onPick = { idx -> font = WidgetFontSize.entries[idx] },
                    )
                    Button(
                        onClick = { onSave(cards.toList(), font) },
                        enabled = cards.isNotEmpty(),
                        modifier = Modifier.padding(top = 16.dp),
                    ) { Text("Save") }
                }
            }
        }
    }
}

@Composable
private fun CardEditor(
    card: WidgetCard,
    accounts: List<Account>,
    onChange: (WidgetCard) -> Unit,
    onRemove: () -> Unit,
    onMoveUp: (() -> Unit)?,
    onMoveDown: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    // The measuring modifier sits outside the vertical padding so a recorded
    // height is the full slot the card occupies, gap included.
    Card(modifier = modifier.fillMaxWidth().padding(vertical = 6.dp)) {
        Column(modifier = Modifier.padding(12.dp)) {
            // Account picker; entry 0 is the all-cash-flow-accounts card.
            Dropdown(
                label = "Account",
                current = if (card.accountId == null) ALL_ACCOUNTS_LABEL
                else accounts.firstOrNull { it.id == card.accountId }?.name ?: card.accountName,
                options = listOf(ALL_ACCOUNTS_LABEL) + accounts.map { it.name },
                onPick = { idx ->
                    if (idx == 0) {
                        onChange(card.copy(accountId = null, accountName = "All accounts"))
                    } else {
                        val a = accounts[idx - 1]
                        onChange(card.copy(accountId = a.id, accountName = a.name))
                    }
                },
            )
            // Period picker
            Dropdown(
                label = "Period",
                current = card.period.label,
                options = Period.entries.map { it.label },
                onPick = { idx -> onChange(card.copy(period = Period.entries[idx])) },
            )
            // Stat checkboxes
            Text("Show", style = MaterialTheme.typography.labelMedium, modifier = Modifier.padding(top = 8.dp))
            StatField.entries.forEach { field ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(
                        checked = field in card.fields,
                        onCheckedChange = { checked ->
                            val next = card.fields.toMutableSet()
                            if (checked) next.add(field) else next.remove(field)
                            onChange(card.copy(fields = next))
                        },
                    )
                    Text(field.label)
                }
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
            ) {
                TextButton(onClick = onRemove) { Text("Remove") }
                Spacer(Modifier.weight(1f))
                // Widget cards render top-to-bottom in list order.
                IconButton(onClick = onMoveUp ?: {}, enabled = onMoveUp != null) {
                    Icon(Icons.Default.KeyboardArrowUp, contentDescription = "Move up")
                }
                IconButton(onClick = onMoveDown ?: {}, enabled = onMoveDown != null) {
                    Icon(Icons.Default.KeyboardArrowDown, contentDescription = "Move down")
                }
            }
        }
    }
}

@Composable
private fun Dropdown(
    label: String,
    current: String,
    options: List<String>,
    onPick: (Int) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Column(modifier = Modifier.padding(top = 8.dp)) {
        Text(label, style = MaterialTheme.typography.labelMedium)
        OutlinedButton(onClick = { open = true }) { Text(current.ifBlank { "Select…" }) }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            options.forEachIndexed { idx, opt ->
                DropdownMenuItem(
                    text = { Text(opt) },
                    onClick = {
                        open = false
                        onPick(idx)
                    },
                )
            }
        }
    }
}
