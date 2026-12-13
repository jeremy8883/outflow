//! Daily crypto→fiat exchange rates, synced lazily from CoinGecko.
//!
//! The `exchange_rates` table is a derived, re-fetchable CACHE, not ledger
//! data: rows are written directly, outside `commands::log::apply_in_tx` /
//! the command_log — the same non-undoable carve-out as `settings` and schema
//! migrations. Losing or re-fetching a rate never changes what the user did.
//!
//! Sync design (see [`sync_exchange_rates`]):
//! - Only coins actually held (currencies of `kind = 'crypto'` accounts) are
//!   fetched, quoted in the `default_currency` setting.
//! - Daily history is backfilled from each coin's earliest transaction date,
//!   capped at 365 days back (the CoinGecko free tier serves no more).
//! - If today's rate is stored for every needed pair and no backfill gap
//!   exists, no HTTP happens at all — the command is then just a few SELECTs,
//!   cheap enough to sit behind the frontend's blanket cache invalidation.
//! - HTTP runs with the DB lock released (the AI-command shape), so a slow
//!   CoinGecko call never blocks other commands.
//!
//! This module is also the backend's single source of "what is a crypto
//! currency": the curated ticker table and the per-currency decimals rule
//! (8 minor-unit decimals for crypto, 2 for fiat) used by validation and
//! import parsing. The frontend mirrors just the ticker list in
//! `src/utils/money.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::Value;

use crate::commands::{secrets, settings};
use crate::dates::{days_to_iso, iso_to_days, resolve_today};
use crate::error::{AppError, AppResult};

/// Curated ticker → CoinGecko id table — the set of currencies a crypto
/// account may use. Mirrored (tickers only) in `src/utils/money.ts`.
pub const CRYPTO_COINS: &[(&str, &str)] = &[
    ("BTC", "bitcoin"),
    ("ETH", "ethereum"),
    ("SOL", "solana"),
    ("XRP", "ripple"),
    ("ADA", "cardano"),
    ("DOGE", "dogecoin"),
    ("LTC", "litecoin"),
    ("DOT", "polkadot"),
    ("LINK", "chainlink"),
    ("AVAX", "avalanche-2"),
];

pub fn coingecko_id(ticker: &str) -> Option<&'static str> {
    CRYPTO_COINS
        .iter()
        .find(|(t, _)| *t == ticker)
        .map(|(_, id)| *id)
}

pub fn is_crypto_currency(currency: &str) -> bool {
    coingecko_id(currency).is_some()
}

/// Minor-unit decimals for a currency: crypto amounts are stored satoshi-style
/// at 8 decimals (uniform across coins), everything else at the usual 2.
pub fn decimals_for(currency: &str) -> u32 {
    if is_crypto_currency(currency) {
        8
    } else {
        2
    }
}

/// The CoinGecko free tier serves at most the past 365 days of history.
const MAX_BACKFILL_DAYS: i64 = 365;

#[derive(Debug, Clone, Serialize)]
pub struct ExchangeRate {
    pub base_currency: String,
    pub quote_currency: String,
    pub date: String,
    pub rate: f64,
}

#[derive(Debug, Serialize)]
pub struct SyncRatesResult {
    pub quote_currency: String,
    /// The most recent stored rate per held crypto currency.
    pub latest: Vec<ExchangeRate>,
    /// `false` when everything was already fresh (no HTTP performed).
    pub synced: bool,
}

/// One coin's fetch plan: which CoinGecko id and how many days of history.
struct CoinPlan {
    ticker: String,
    gecko_id: &'static str,
    days: i64,
}

/// Decide what to fetch. Pure.
///
/// `coins` is `(ticker, earliest transaction date)` per held coin; `have` is
/// the set of already-stored dates per ticker for the quote currency. The
/// backfill window is `[max(earliest, today − 365), today]` (today only when
/// the coin has no transactions); a coin is skipped when every date in its
/// window is already stored.
fn build_plans(
    coins: &[(String, Option<String>)],
    have: &HashMap<String, HashSet<String>>,
    today: &str,
) -> Vec<CoinPlan> {
    let Some(today_days) = iso_to_days(today) else {
        return Vec::new();
    };
    let mut plans = Vec::new();
    for (ticker, earliest) in coins {
        // A held currency outside the curated table can't be priced — skip it.
        let Some(gecko_id) = coingecko_id(ticker) else {
            continue;
        };
        let start_days = earliest
            .as_deref()
            .and_then(iso_to_days)
            .map(|d| d.max(today_days - MAX_BACKFILL_DAYS))
            .unwrap_or(today_days)
            // An earliest date in the future (possible: transactions can be
            // post-dated) still needs today's rate.
            .min(today_days);
        let stored = have.get(ticker);
        let missing = (start_days..=today_days)
            .any(|d| !stored.is_some_and(|s| s.contains(&days_to_iso(d))));
        if !missing {
            continue;
        }
        plans.push(CoinPlan {
            ticker: ticker.clone(),
            gecko_id,
            // CoinGecko's `days=N` returns data from N days ago through now;
            // N ≥ 1 (days=1 still includes the current price).
            days: (today_days - start_days).max(1),
        });
    }
    plans
}

/// Parse CoinGecko's `{"prices": [[ts_ms, price], ...]}` into `(date, rate)`
/// pairs, one per UTC day, keeping the LAST point per date. The endpoint's
/// granularity varies with the requested range (5-minutely / hourly / daily),
/// and its final point is the current price — last-per-date collapses all of
/// that to "the most recent price known for each day".
fn parse_market_chart(json: &str) -> AppResult<Vec<(String, f64)>> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| AppError::Rates(format!("unexpected CoinGecko response: {e}")))?;
    let prices = v
        .get("prices")
        .and_then(Value::as_array)
        .ok_or_else(|| AppError::Rates("CoinGecko response has no prices".into()))?;
    // BTreeMap: later points overwrite earlier ones per date, iteration stays
    // date-ordered.
    let mut by_date: BTreeMap<String, f64> = BTreeMap::new();
    for point in prices {
        let (Some(ts_ms), Some(rate)) = (
            point.get(0).and_then(Value::as_i64),
            point.get(1).and_then(Value::as_f64),
        ) else {
            return Err(AppError::Rates("malformed CoinGecko price point".into()));
        };
        // ms since epoch → day serial since 1970-01-01 (UTC), the same basis
        // as dates::days_from_civil.
        by_date.insert(days_to_iso(ts_ms.div_euclid(86_400_000)), rate);
    }
    Ok(by_date.into_iter().collect())
}

/// Distinct crypto currencies held, with each one's earliest transaction date
/// across all of its accounts (`None` for a coin with no transactions yet).
fn held_coins(conn: &Connection) -> AppResult<Vec<(String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT a.currency, MIN(t.date)
           FROM accounts a
           LEFT JOIN transactions t ON t.account_id = a.id
          WHERE a.kind = 'crypto'
          GROUP BY a.currency",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// All stored dates per base currency for one quote currency.
fn stored_dates(
    conn: &Connection,
    quote: &str,
) -> AppResult<HashMap<String, HashSet<String>>> {
    let mut stmt = conn.prepare(
        "SELECT base_currency, date FROM exchange_rates WHERE quote_currency = ?1",
    )?;
    let rows = stmt.query_map(params![quote], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut have: HashMap<String, HashSet<String>> = HashMap::new();
    for row in rows {
        let (base, date) = row?;
        have.entry(base).or_default().insert(date);
    }
    Ok(have)
}

fn upsert_rates(
    conn: &Connection,
    base: &str,
    quote: &str,
    rows: &[(String, f64)],
) -> AppResult<()> {
    let mut stmt = conn.prepare(
        "INSERT INTO exchange_rates (base_currency, quote_currency, date, rate)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (base_currency, quote_currency, date)
         DO UPDATE SET rate = excluded.rate, fetched_at = datetime('now')",
    )?;
    for (date, rate) in rows {
        stmt.execute(params![base, quote, date, rate])?;
    }
    Ok(())
}

/// All stored daily rates per base currency for one quote currency, ascending
/// by date — the valuation source for historical reports (Net worth).
pub fn rate_history(
    conn: &Connection,
    quote: &str,
) -> AppResult<HashMap<String, Vec<(String, f64)>>> {
    let mut stmt = conn.prepare(
        "SELECT base_currency, date, rate FROM exchange_rates
          WHERE quote_currency = ?1
          ORDER BY base_currency, date",
    )?;
    let rows = stmt.query_map(params![quote], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, f64>(2)?,
        ))
    })?;
    let mut out: HashMap<String, Vec<(String, f64)>> = HashMap::new();
    for row in rows {
        let (base, date, rate) = row?;
        out.entry(base).or_default().push((date, rate));
    }
    Ok(out)
}

/// The rate as of `date`: the latest entry on or before it, clamped to the
/// earliest stored rate for dates that predate coverage (so an old balance
/// keeps a value rather than dropping to 0). This clamp is an approximation —
/// callers that care (the net-worth report) compare `date` against
/// `history.first()` to warn when a value is locked to that earliest rate.
/// `None` iff `history` is empty. Ascending by date, as [`rate_history`]
/// returns it.
pub fn rate_at(history: &[(String, f64)], date: &str) -> Option<f64> {
    if history.is_empty() {
        return None;
    }
    let idx = history.partition_point(|(d, _)| d.as_str() <= date);
    // idx == 0 → every stored rate is later than `date`: clamp to the earliest.
    Some(history[idx.saturating_sub(1)].1)
}

/// The most recent stored rate per base currency for one quote currency.
fn latest_rates(conn: &Connection, quote: &str) -> AppResult<Vec<ExchangeRate>> {
    let mut stmt = conn.prepare(
        "SELECT base_currency, quote_currency, date, rate
           FROM exchange_rates er
          WHERE quote_currency = ?1
            AND date = (SELECT MAX(date) FROM exchange_rates
                         WHERE base_currency = er.base_currency
                           AND quote_currency = er.quote_currency)
          ORDER BY base_currency",
    )?;
    let rows = stmt.query_map(params![quote], |r| {
        Ok(ExchangeRate {
            base_currency: r.get(0)?,
            quote_currency: r.get(1)?,
            date: r.get(2)?,
            rate: r.get(3)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// One CoinGecko market_chart GET. No `interval` param on purpose: explicit
/// `interval=daily` is Enterprise-only on the current API; auto granularity
/// (5-minutely/hourly/daily depending on range) is fine because
/// [`parse_market_chart`] collapses to one point per day anyway. The demo key
/// header is sent only when a key is stored — keyless works at lower limits.
fn fetch_market_chart(
    api_key: Option<&str>,
    gecko_id: &str,
    quote: &str,
    days: i64,
) -> AppResult<String> {
    let url = format!(
        "https://api.coingecko.com/api/v3/coins/{gecko_id}/market_chart\
         ?vs_currency={}&days={days}",
        quote.to_lowercase()
    );
    let mut request = ureq::get(&url);
    if let Some(key) = api_key {
        request = request.set("x-cg-demo-api-key", key);
    }
    match request.call() {
        Ok(r) => r
            .into_string()
            .map_err(|e| AppError::Rates(format!("couldn't read CoinGecko response: {e}"))),
        // Non-2xx: surface CoinGecko's own error message when we can parse it.
        Err(ureq::Error::Status(code, r)) => {
            let raw = r.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| {
                    v.get("status")
                        .and_then(|s| s.get("error_message"))
                        .or_else(|| v.get("error"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or(raw);
            let hint = if code == 429 {
                " (rate limited — a free demo API key in Settings raises the limit)"
            } else {
                ""
            };
            Err(AppError::Rates(format!(
                "CoinGecko API error {code}{hint}: {detail}"
            )))
        }
        Err(e) => Err(AppError::Rates(format!("couldn't reach CoinGecko: {e}"))),
    }
}

/// Ensure daily rates are stored for every held crypto currency (quoted in the
/// `default_currency` setting) and return the latest stored rate per coin.
///
/// Fresh data → no HTTP at all. Otherwise each coin is fetched with the DB
/// lock released and upserted as it lands; a failing coin doesn't stop the
/// rest (partial data is fine — the upsert is idempotent and the next sync
/// fills the gap). Errors only when every needed fetch failed.
pub fn sync_exchange_rates(conn: &Mutex<Connection>) -> AppResult<SyncRatesResult> {
    let (quote, coins, have, today) = {
        let conn = conn.lock().unwrap();
        let quote = settings::get_impl(&conn, "default_currency")?
            .unwrap_or_else(|| "AUD".to_string());
        let coins = held_coins(&conn)?;
        let have = stored_dates(&conn, &quote)?;
        let today = resolve_today(&conn, None)?;
        (quote, coins, have, today)
    };

    let plans = build_plans(&coins, &have, &today);
    if plans.is_empty() {
        let conn = conn.lock().unwrap();
        return Ok(SyncRatesResult {
            latest: latest_rates(&conn, &quote)?,
            quote_currency: quote,
            synced: false,
        });
    }

    let api_key = secrets::load().coingecko_api_key;
    let mut first_err: Option<AppError> = None;
    let mut any_ok = false;
    for plan in &plans {
        let rows = fetch_market_chart(api_key.as_deref(), plan.gecko_id, &quote, plan.days)
            .and_then(|body| parse_market_chart(&body));
        match rows {
            Ok(rows) => {
                let conn = conn.lock().unwrap();
                upsert_rates(&conn, &plan.ticker, &quote, &rows)?;
                any_ok = true;
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
    }
    if !any_ok {
        if let Some(e) = first_err {
            return Err(e);
        }
    }

    let conn = conn.lock().unwrap();
    Ok(SyncRatesResult {
        latest: latest_rates(&conn, &quote)?,
        quote_currency: quote,
        synced: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::accounts;
    use crate::db::open_in_memory;
    use crate::models::AccountFields;

    #[test]
    fn coin_table_lookups() {
        assert_eq!(coingecko_id("BTC"), Some("bitcoin"));
        assert_eq!(coingecko_id("AVAX"), Some("avalanche-2"));
        assert_eq!(coingecko_id("AUD"), None);
        assert!(is_crypto_currency("DOGE"));
        assert!(!is_crypto_currency("USD"));
        assert_eq!(decimals_for("BTC"), 8);
        assert_eq!(decimals_for("AUD"), 2);
    }

    #[test]
    fn parse_market_chart_keeps_last_point_per_date() {
        // Two points on 1970-01-01 (0ms and 12h) and one on 1970-01-02.
        let json = r#"{"prices": [[0, 10.0], [43200000, 11.5], [86400000, 12.0]]}"#;
        let rows = parse_market_chart(json).unwrap();
        assert_eq!(
            rows,
            vec![
                ("1970-01-01".to_string(), 11.5),
                ("1970-01-02".to_string(), 12.0),
            ]
        );
    }

    #[test]
    fn parse_market_chart_rejects_garbage() {
        assert!(parse_market_chart("not json").is_err());
        assert!(parse_market_chart(r#"{"nope": []}"#).is_err());
        assert!(parse_market_chart(r#"{"prices": [["x", 1.0]]}"#).is_err());
    }

    fn have(entries: &[(&str, &[&str])]) -> HashMap<String, HashSet<String>> {
        entries
            .iter()
            .map(|(t, dates)| {
                (
                    t.to_string(),
                    dates.iter().map(|d| d.to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn build_plans_covers_gap_skip_and_cap() {
        let today = "2026-07-05";

        // No held coins → nothing to do.
        assert!(build_plans(&[], &have(&[]), today).is_empty());

        // No transactions and nothing stored → today only (days floor of 1).
        let plans = build_plans(&[("BTC".into(), None)], &have(&[]), today);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].days, 1);
        assert_eq!(plans[0].gecko_id, "bitcoin");

        // Fully stored window → skipped.
        let plans = build_plans(
            &[("BTC".into(), Some("2026-07-04".into()))],
            &have(&[("BTC", &["2026-07-04", "2026-07-05"])]),
            today,
        );
        assert!(plans.is_empty());

        // A gap inside the window → fetched, days spans back to the earliest tx.
        let plans = build_plans(
            &[("BTC".into(), Some("2026-07-01".into()))],
            &have(&[("BTC", &["2026-07-01", "2026-07-03", "2026-07-05"])]),
            today,
        );
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].days, 4);

        // Ancient first transaction → capped at the free tier's 365 days.
        let plans = build_plans(&[("ETH".into(), Some("2020-01-01".into()))], &have(&[]), today);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].days, 365);

        // A held currency outside the curated table can't be priced → skipped.
        assert!(build_plans(&[("WEIRDCOIN".into(), None)], &have(&[]), today).is_empty());
    }

    #[test]
    fn upsert_is_idempotent_and_latest_picks_max_date() {
        let conn = open_in_memory().unwrap();
        let rows = vec![
            ("2026-07-03".to_string(), 100_000.0),
            ("2026-07-04".to_string(), 101_000.0),
        ];
        upsert_rates(&conn, "BTC", "AUD", &rows).unwrap();
        upsert_rates(&conn, "BTC", "AUD", &rows).unwrap(); // no dupes
        upsert_rates(&conn, "BTC", "AUD", &[("2026-07-04".into(), 102_000.0)]).unwrap();

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM exchange_rates", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);

        let latest = latest_rates(&conn, "AUD").unwrap();
        assert_eq!(latest.len(), 1);
        assert_eq!(latest[0].date, "2026-07-04");
        assert_eq!(latest[0].rate, 102_000.0);

        // A different quote currency is a separate series.
        assert!(latest_rates(&conn, "USD").unwrap().is_empty());
    }

    #[test]
    fn rate_history_and_rate_at_lookups() {
        let conn = open_in_memory().unwrap();
        upsert_rates(
            &conn,
            "BTC",
            "AUD",
            &[
                ("2026-07-01".into(), 100_000.0),
                ("2026-07-03".into(), 110_000.0),
            ],
        )
        .unwrap();
        upsert_rates(&conn, "DOGE", "AUD", &[("2026-07-02".into(), 0.35)]).unwrap();
        upsert_rates(&conn, "BTC", "USD", &[("2026-07-01".into(), 65_000.0)]).unwrap();

        let history = rate_history(&conn, "AUD").unwrap();
        assert_eq!(history.len(), 2); // the USD row is a separate quote
        let btc = &history["BTC"];
        assert_eq!(btc.len(), 2);

        // Exact date, between dates (carry the earlier), after the last.
        assert_eq!(rate_at(btc, "2026-07-01"), Some(100_000.0));
        assert_eq!(rate_at(btc, "2026-07-02"), Some(100_000.0));
        assert_eq!(rate_at(btc, "2026-07-09"), Some(110_000.0));
        // Before coverage → clamped to the earliest stored rate (the caller
        // flags this as approximate rather than dropping the value to 0).
        assert_eq!(rate_at(btc, "2025-01-01"), Some(100_000.0));
        assert_eq!(rate_at(&[], "2026-07-01"), None);
    }

    #[test]
    fn sync_skips_http_when_fresh() {
        let mut conn = open_in_memory().unwrap();
        accounts::create_impl(
            &mut conn,
            AccountFields {
                name: "Cold wallet".into(),
                kind: "crypto".into(),
                currency: "BTC".into(),
                wallet_address: Some("bc1qexample".into()),
            },
        )
        .unwrap();

        // The account's only row is today's Opening Balance, so seeding today's
        // rate makes the window fully stored → empty plans → no HTTP. (If the
        // skip logic regressed, this test would fail by attempting a network
        // call — there is no CoinGecko reachable from the test environment.)
        let today: String = conn
            .query_row("SELECT date('now')", [], |r| r.get(0))
            .unwrap();
        upsert_rates(&conn, "BTC", "AUD", &[(today, 100_000.0)]).unwrap();

        let conn = Mutex::new(conn);
        let result = sync_exchange_rates(&conn).unwrap();
        assert!(!result.synced);
        assert_eq!(result.quote_currency, "AUD");
        assert_eq!(result.latest.len(), 1);
        assert_eq!(result.latest[0].base_currency, "BTC");
        assert_eq!(result.latest[0].rate, 100_000.0);
    }

    #[test]
    fn held_coins_reports_earliest_tx_per_currency() {
        let mut conn = open_in_memory().unwrap();
        accounts::create_impl(
            &mut conn,
            AccountFields {
                name: "Wallet".into(),
                kind: "crypto".into(),
                currency: "BTC".into(),
                wallet_address: None,
            },
        )
        .unwrap();
        accounts::create_impl(
            &mut conn,
            AccountFields {
                name: "Everyday".into(),
                kind: "checking".into(),
                currency: "AUD".into(),
                wallet_address: None,
            },
        )
        .unwrap();

        let coins = held_coins(&conn).unwrap();
        // Only the crypto account's currency, with the auto Opening Balance row
        // (dated today) as its earliest transaction.
        assert_eq!(coins.len(), 1);
        assert_eq!(coins[0].0, "BTC");
        assert!(coins[0].1.is_some());
    }
}
