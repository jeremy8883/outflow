package net.jeremycasey.outflow.widget

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.glance.ColorFilter
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.GlanceTheme
import androidx.glance.Image
import androidx.glance.ImageProvider
import androidx.glance.LocalContext
import androidx.glance.LocalSize
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetManager
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.SizeMode
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.lazy.LazyColumn
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.state.getAppWidgetState
import androidx.glance.background
import androidx.glance.currentState
import androidx.glance.color.ColorProvider
import androidx.glance.layout.Alignment
import androidx.glance.layout.Box
import androidx.glance.layout.Column
import androidx.glance.layout.Row
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.padding
import androidx.glance.layout.size
import androidx.glance.state.PreferencesGlanceStateDefinition
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import net.jeremycasey.outflow.MainActivity
import net.jeremycasey.outflow.R

/**
 * Home-screen widget: a list of configured "cards", each summarising one
 * account over one period with the chosen stat lines. Data is fetched from
 * the server on each refresh (see widget-info `updatePeriodMillis`). Layout
 * adapts to the frame: wide frames put cards side by side, short ones shrink
 * the text, and overflow scrolls (see the layout heuristics in WidgetModels).
 */
class OutflowGlanceWidget : GlanceAppWidget() {
    // Recompose per actual frame size so columns/font can fit to it.
    override val sizeMode: SizeMode = SizeMode.Exact

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val appWidgetId = GlanceAppWidgetManager(context).getAppWidgetId(id)
        // Loaded before provideContent so a session (re)start paints real
        // content immediately — no blank frame while a fetch runs.
        val initial = loadModel(context, appWidgetId)
        val initialRev = getAppWidgetState(context, PreferencesGlanceStateDefinition, id)[CONFIG_REV] ?: 0L
        provideContent {
            var model by remember { mutableStateOf(initial) }
            // A live session outlasts a reconfigure, and update() only
            // recomposes — it does NOT re-run provideGlance. So the config
            // screen bumps CONFIG_REV in the glance state, and the
            // composition reloads itself when the revision moves.
            val rev = currentState(CONFIG_REV) ?: 0L
            LaunchedEffect(rev) {
                if (rev != initialRev) model = loadModel(context, appWidgetId)
            }
            GlanceTheme {
                WidgetContent(
                    cards = model.cards,
                    stats = model.shown?.stats,
                    defaultCurrency = model.shown?.defaultCurrency ?: "AUD",
                    error = model.error,
                    font = model.font,
                )
            }
        }
    }

    companion object {
        /** Bumped (in the widget's glance state) by WidgetConfigActivity after
         *  a save, so a live composition reloads config + data. */
        val CONFIG_REV = longPreferencesKey("config_rev")
    }
}

/** Everything one render needs, loaded together so config and data can't skew. */
private data class WidgetModel(
    val cards: List<WidgetCard>,
    val font: WidgetFontSize,
    val shown: CachedStats?,
    val error: String?,
)

private suspend fun loadModel(context: Context, appWidgetId: Int): WidgetModel {
    val cards = WidgetStore.load(context, appWidgetId)
    val font = WidgetStore.loadFontSize(context, appWidgetId)
    val api = OutflowApi(context)
    val result = runCatching {
        CachedStats(stats = api.widgetStats(cards), defaultCurrency = api.defaultCurrency())
    }
    // A good fetch refreshes the cache; a failed one falls back to it, so
    // a flaky connection degrades to slightly-old numbers + a stale notice
    // rather than an error-only widget. (Size guard: `save` clears the
    // cache on reconfigure, but stay defensive about positional pairing.)
    result.onSuccess { WidgetStore.saveStats(context, appWidgetId, it) }
    val shown = result.getOrNull()
        ?: WidgetStore.loadStats(context, appWidgetId)?.takeIf { it.stats.size == cards.size }
    return WidgetModel(cards, font, shown, result.exceptionOrNull()?.message)
}

class OutflowGlanceReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = OutflowGlanceWidget()
}

@Composable
private fun WidgetContent(
    cards: List<WidgetCard>,
    stats: List<CardStats>?,
    defaultCurrency: String,
    error: String?,
    font: WidgetFontSize,
) {
    val context = LocalContext.current
    Box(
        modifier = GlanceModifier
            .fillMaxSize()
            .background(GlanceTheme.colors.background)
            .padding(8.dp)
            .clickable(actionStartActivity(Intent(context, MainActivity::class.java))),
    ) {
        when {
            cards.isEmpty() ->
                Text("Outflow — tap to open", style = label(font))
            // No cached numbers to fall back on — the error is all there is.
            error != null && stats == null ->
                Text("Couldn't load: $error", style = label(font))
            else -> {
                // Consecutive same-period cards share one small heading (the
                // period label); card order is never changed, so a period
                // split by another period gets a second heading. Whole groups
                // pack into the same row when they fit (widgetRows), each
                // heading sitting above its own group's first card — so a
                // one-card Today and a one-card Yesterday sit side by side.
                val cols = widgetColumns(LocalSize.current.width.value, cards.size)
                val rows = widgetRows(periodRuns(cards), cols)
                LazyColumn(modifier = GlanceModifier.fillMaxSize()) {
                    rows.forEachIndexed { r, row ->
                        // Continuation chunks of a wide group have no headings
                        // — skip the heading strip so their cards sit flush.
                        if (row.any { it.heading != null }) {
                            item {
                                Row(
                                    modifier = GlanceModifier
                                        .fillMaxWidth()
                                        // Breathing room between groups, none
                                        // above the first row.
                                        .padding(top = if (r == 0) 0.dp else 6.dp),
                                ) {
                                    row.forEach { slot ->
                                        Box(modifier = GlanceModifier.defaultWeight()) {
                                            slot.heading?.let { Text(it, style = smallLabel(font)) }
                                        }
                                    }
                                    repeat(cols - row.size) {
                                        Box(modifier = GlanceModifier.defaultWeight()) {}
                                    }
                                }
                            }
                        }
                        item {
                            Row(modifier = GlanceModifier.fillMaxWidth()) {
                                row.forEach { slot ->
                                    Box(modifier = GlanceModifier.defaultWeight()) {
                                        CardRow(slot.card.value, stats?.getOrNull(slot.card.index), defaultCurrency, font = font)
                                    }
                                }
                                // Keep a short last row's cards the same width as
                                // the full rows above them.
                                repeat(cols - row.size) {
                                    Box(modifier = GlanceModifier.defaultWeight()) {}
                                }
                            }
                        }
                    }
                }
            }
        }
        // Refresh failed but the last good numbers are still on screen.
        if (error != null && stats != null && cards.isNotEmpty()) {
            StaleNotice(font = font, modifier = GlanceModifier.fillMaxSize())
        }
    }
}

@Composable
private fun StaleNotice(font: WidgetFontSize, modifier: GlanceModifier) {
    Box(modifier = modifier, contentAlignment = Alignment.BottomEnd) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Image(
                provider = ImageProvider(R.drawable.ic_widget_error),
                contentDescription = null,
                colorFilter = ColorFilter.tint(GlanceTheme.colors.error),
                modifier = GlanceModifier.size(font.smallSp.dp),
            )
            Text(
                "Unable to fetch latest",
                style = smallLabel(font),
                modifier = GlanceModifier.padding(start = 3.dp),
            )
        }
    }
}

@Composable
private fun CardRow(
    card: WidgetCard,
    cs: CardStats?,
    defaultCurrency: String,
    font: WidgetFontSize,
) {
    val context = LocalContext.current
    val s = cs?.stats
    Column(
        modifier = GlanceModifier
            .fillMaxWidth()
            .padding(vertical = 4.dp)
            .clickable(actionStartActivity(deepLinkIntent(context, card))),
    ) {
        if (StatField.ACCOUNT_NAME in card.fields) {
            val name = s?.accountName?.takeIf { it.isNotBlank() } ?: card.accountName
            Text(
                name,
                style = TextStyle(
                    fontWeight = FontWeight.Medium,
                    color = GlanceTheme.colors.onBackground,
                    fontSize = font.bodySp.sp,
                ),
            )
        }
        if (s == null) {
            Text("—", style = value(font))
        } else {
            // The code is noise when the account is already in the app's
            // default currency; keep it only for foreign/crypto accounts.
            val cur = s.currency
                .takeIf { it.isNotBlank() && it != defaultCurrency }
                ?.let { "$it " } ?: ""
            if (StatField.INFLOW in card.fields) Text("In  $cur${formatCents(s.inflow)}", style = inflow(font))
            if (StatField.OUTFLOW in card.fields) Text("Out $cur${formatCents(s.outflow)}", style = outflow(font))
            // Silently absent when there's no baseline history — a percent
            // against nothing is noise.
            cs.comparison?.let { cmp ->
                when {
                    cmp.pct > 0 -> Text("▲ ${cmp.pct}% ${cmp.label}", style = outflow(font))
                    cmp.pct < 0 -> Text("▼ ${-cmp.pct}% ${cmp.label}", style = inflow(font))
                    else -> Text("≈ ${cmp.label}", style = label(font))
                }
            }
            if (StatField.TOTAL in card.fields) Text("Bal $cur${formatCents(s.balance)}", style = balance(font))
        }
    }
}

/** Tap target: the transactions page filtered to this card's account+period.
 *  The unique data URI keeps Android from collapsing the cards' PendingIntents
 *  (extras don't participate in Intent.filterEquals). */
private fun deepLinkIntent(context: Context, card: WidgetCard): Intent {
    val path = card.transactionsDeepLink()
    return Intent(context, MainActivity::class.java)
        .setData(Uri.parse("outflow://widget$path"))
        .putExtra(MainActivity.EXTRA_DEEP_LINK_PATH, path)
}

@Composable
private fun label(font: WidgetFontSize) =
    TextStyle(color = GlanceTheme.colors.onSurfaceVariant, fontSize = font.bodySp.sp)

@Composable
private fun smallLabel(font: WidgetFontSize) =
    TextStyle(color = GlanceTheme.colors.onSurfaceVariant, fontSize = font.smallSp.sp)

@Composable
private fun value(font: WidgetFontSize) =
    TextStyle(color = GlanceTheme.colors.onBackground, fontSize = font.bodySp.sp)

@Composable
private fun inflow(font: WidgetFontSize) = TextStyle(
    color = ColorProvider(day = Color(0xFF2E7D32), night = Color(0xFF81C784)),
    fontSize = font.bodySp.sp,
)

@Composable
private fun outflow(font: WidgetFontSize) = TextStyle(
    color = ColorProvider(day = Color(0xFFC62828), night = Color(0xFFE57373)),
    fontSize = font.bodySp.sp,
)

@Composable
private fun balance(font: WidgetFontSize) = TextStyle(
    fontWeight = FontWeight.Bold,
    color = GlanceTheme.colors.onBackground,
    fontSize = font.bodySp.sp,
)
