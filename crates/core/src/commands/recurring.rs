//! Recurring-transaction detection: find repeating charges (subscriptions,
//! bills, salaries) by grouping the ledger on the normalised merchant key and
//! testing the gaps between occurrences against known cadences. Read-only —
//! like [`crate::commands::reports`], it never touches the undo model.
//!
//! The grouping key is [`crate::commands::ai_rules::normalise_description`] —
//! the same key `spending --by payee` buckets on — plus the amount's sign, so
//! a Netflix refund never joins the Netflix charge series. Transfers (which
//! includes the Opening Balance and Correction categories) are excluded;
//! `loan_payment` rows are deliberately kept — a mortgage repayment is exactly
//! the kind of bill this exists to surface. Pending rows are skipped: they're
//! ephemeral and re-dated when they clear.

use rusqlite::{params_from_iter, types::Value, Connection};
use serde::Serialize;

use crate::commands::ai_rules::normalise_description;
use crate::dates::{days_to_iso, iso_to_days, resolve_today};
use crate::error::AppResult;

/// How far back to look for occurrences: enough history to see ~2 yearly
/// intervals, small enough that long-dead merchants age out of the scan.
const LOOKBACK_DAYS: i64 = 800;

/// A series needs at least this many occurrences before a cadence is claimed.
const MIN_OCCURRENCES: usize = 3;

/// One detected recurring series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecurringItem {
    pub account_id: i64,
    pub account_name: String,
    pub currency: String,
    /// The normalised description the series groups on.
    pub payee: String,
    /// One raw description from the series, for display.
    pub example_description: String,
    /// `weekly` | `fortnightly` | `monthly` | `quarterly` | `yearly`.
    pub cadence: String,
    /// Median observed gap between occurrences, in days.
    pub interval_days: i64,
    pub occurrences: usize,
    /// Median magnitude with the series' sign, signed cents — the amount you'd
    /// quote as "the bill" even if odd months vary.
    pub typical_amount: i64,
    pub last_amount: i64,
    pub last_date: String,
    /// `last_date + interval_days` — when the next occurrence is due.
    pub next_expected: String,
    /// Whether the series is still alive: the gap since `last_date` hasn't
    /// meaningfully overshot the cadence. Lapsed series are reported with
    /// `false` rather than dropped — "did I cancel that?" is a real question.
    pub active: bool,
}

/// Classify a median interval into a cadence band, with the per-band jitter
/// tolerance used by the regularity gate and the `active` window. Gaps outside
/// every band (e.g. 45 days) are noise, not a cadence.
fn classify(median_days: i64) -> Option<(&'static str, i64)> {
    match median_days {
        6..=8 => Some(("weekly", 2)),
        12..=16 => Some(("fortnightly", 3)),
        27..=32 => Some(("monthly", 5)),
        85..=95 => Some(("quarterly", 10)),
        350..=380 => Some(("yearly", 20)),
        _ => None,
    }
}

/// Lower median of an unsorted slice. Callers guarantee it's non-empty.
fn median(values: &[i64]) -> i64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted[(sorted.len() - 1) / 2]
}

/// One candidate ledger row, dates already as day serials.
struct CandidateRow {
    account_id: i64,
    account_name: String,
    currency: String,
    date_days: i64,
    amount: i64,
    description: String,
}

/// The pure half of the detection, unit-testable without a `Connection`.
/// `rows` may arrive in any order.
fn detect(rows: Vec<CandidateRow>, today_days: i64) -> Vec<RecurringItem> {
    use std::collections::HashMap;

    // Group on (account, merchant key, sign): one series per direction of
    // money per merchant per account.
    struct Series {
        account_name: String,
        currency: String,
        example: String,
        /// (day serial, summed amount) per distinct day, built sorted.
        occurrences: Vec<(i64, i64)>,
    }
    let mut groups: HashMap<(i64, String, i64), Series> = HashMap::new();

    let mut rows = rows;
    rows.sort_by_key(|r| r.date_days);
    for r in rows {
        let key = (r.account_id, normalise_description(&r.description), r.amount.signum());
        let series = groups.entry(key).or_insert_with(|| Series {
            account_name: r.account_name,
            currency: r.currency,
            example: r.description,
            occurrences: Vec::new(),
        });
        // A same-day split charge (two rows, one purchase) is one occurrence.
        match series.occurrences.last_mut() {
            Some((day, amount)) if *day == r.date_days => *amount += r.amount,
            _ => series.occurrences.push((r.date_days, r.amount)),
        }
    }

    let mut out: Vec<RecurringItem> = Vec::new();
    for ((account_id, payee, sign), series) in groups {
        if series.occurrences.len() < MIN_OCCURRENCES {
            continue;
        }
        let days: Vec<i64> = series.occurrences.iter().map(|(d, _)| *d).collect();
        let intervals: Vec<i64> = days.windows(2).map(|w| w[1] - w[0]).collect();
        let interval = median(&intervals);
        let Some((cadence, tolerance)) = classify(interval) else {
            continue;
        };
        // Regularity gate: at least 80% of the gaps sit within tolerance of
        // the median — one skipped or late payment survives, coincidental
        // same-merchant purchases don't.
        let regular = intervals
            .iter()
            .filter(|d| (**d - interval).abs() <= tolerance)
            .count();
        if regular * 5 < intervals.len() * 4 {
            continue;
        }

        let magnitudes: Vec<i64> = series.occurrences.iter().map(|(_, a)| a.abs()).collect();
        let (last_days, last_amount) = *series.occurrences.last().unwrap();
        out.push(RecurringItem {
            account_id,
            account_name: series.account_name,
            currency: series.currency,
            payee,
            example_description: series.example,
            cadence: cadence.to_string(),
            interval_days: interval,
            occurrences: series.occurrences.len(),
            typical_amount: sign * median(&magnitudes),
            last_amount,
            last_date: days_to_iso(last_days),
            next_expected: days_to_iso(last_days + interval),
            active: today_days - last_days <= interval + 2 * tolerance,
        });
    }

    // Live bills first, biggest first; then a stable name/account order so
    // equal series don't shuffle between runs.
    out.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then(b.typical_amount.abs().cmp(&a.typical_amount.abs()))
            .then(a.payee.cmp(&b.payee))
            .then(a.account_id.cmp(&b.account_id))
    });
    out
}

/// Detect recurring series across the ledger. Empty `account_ids` means all
/// accounts; `today` (validated ISO) anchors the lookback window and the
/// `active` test, defaulting to the current date.
pub fn recurring_impl(
    conn: &Connection,
    account_ids: &[i64],
    today: Option<String>,
) -> AppResult<Vec<RecurringItem>> {
    let today = resolve_today(conn, today)?;
    let today_days = iso_to_days(&today).expect("resolve_today validated");

    let mut sql = String::from(
        "SELECT t.account_id, a.name, a.currency, t.date, t.amount, t.description \
         FROM transactions t \
         JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id \
         WHERE t.is_pending = 0 \
           AND t.description IS NOT NULL AND TRIM(t.description) <> '' \
           AND (c.kind IS NULL OR c.kind <> 'transfer') \
           AND t.date >= ?",
    );
    let mut p: Vec<Value> = vec![Value::Text(days_to_iso(today_days - LOOKBACK_DAYS))];
    if !account_ids.is_empty() {
        let placeholders = vec!["?"; account_ids.len()].join(", ");
        sql.push_str(&format!(" AND t.account_id IN ({placeholders})"));
        for id in account_ids {
            p.push(Value::Integer(*id));
        }
    }

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(p), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;

    let mut candidates = Vec::new();
    for row in rows {
        let (account_id, account_name, currency, date, amount, description) = row?;
        // A malformed date can't join interval math; skip the row.
        let Some(date_days) = iso_to_days(&date) else {
            continue;
        };
        candidates.push(CandidateRow {
            account_id,
            account_name,
            currency,
            date_days,
            amount,
            description,
        });
    }
    Ok(detect(candidates, today_days))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{categories, transactions};
    use crate::db::open_in_memory;
    use crate::models::{CategoryFields, TransactionFields};

    const TODAY: &str = "2026-07-04";

    fn account(conn: &mut Connection, name: &str, currency: &str) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES (?1, 'checking', ?2, datetime('now'))",
            rusqlite::params![name, currency],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn txn(conn: &mut Connection, account_id: i64, date: &str, amount: i64, desc: &str) {
        txn_cat(conn, account_id, date, amount, desc, None);
    }

    fn txn_cat(
        conn: &mut Connection,
        account_id: i64,
        date: &str,
        amount: i64,
        desc: &str,
        category_id: Option<i64>,
    ) {
        transactions::create_impl(
            conn,
            TransactionFields {
                date: date.into(),
                amount,
                account_id,
                category_id,
                description: Some(desc.into()),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();
    }

    fn run(conn: &Connection) -> Vec<RecurringItem> {
        recurring_impl(conn, &[], Some(TODAY.into())).unwrap()
    }

    #[test]
    fn detects_a_monthly_subscription() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        for date in ["2026-03-15", "2026-04-15", "2026-05-15", "2026-06-15"] {
            txn(&mut conn, a, date, -1999, "NETFLIX.COM 4029357733");
        }

        let items = run(&conn);
        assert_eq!(items.len(), 1);
        let it = &items[0];
        assert_eq!(it.payee, "netflix.com");
        assert_eq!(it.cadence, "monthly");
        assert_eq!(it.occurrences, 4);
        assert_eq!(it.typical_amount, -1999);
        assert_eq!(it.last_date, "2026-06-15");
        // Median interval is 31 days (Mar→Apr 31, Apr→May 30, May→Jun 31;
        // lower median of [30, 31, 31] is 31).
        assert_eq!(it.interval_days, 31);
        assert_eq!(it.next_expected, "2026-07-16");
        assert!(it.active);
    }

    #[test]
    fn detects_weekly_with_jitter() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        // Gaps of 7, 6, 8, 7 days.
        for date in ["2026-06-01", "2026-06-08", "2026-06-14", "2026-06-22", "2026-06-29"] {
            txn(&mut conn, a, date, -550, "F45 TRAINING");
        }

        let items = run(&conn);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].cadence, "weekly");
        assert!(items[0].active);
    }

    #[test]
    fn two_occurrences_are_not_a_series() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        txn(&mut conn, a, "2026-05-15", -1999, "NETFLIX.COM");
        txn(&mut conn, a, "2026-06-15", -1999, "NETFLIX.COM");
        assert!(run(&conn).is_empty());
    }

    #[test]
    fn irregular_gaps_are_rejected() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        // Median gap lands in the monthly band but the spread is chaos:
        // gaps 5, 29, 41, 63 — only one within ±5 of the median 35... median
        // of [5,29,41,63] (lower) = 29, within band; gaps within tol: 29 only.
        for date in ["2026-01-10", "2026-01-15", "2026-02-13", "2026-03-26", "2026-05-28"] {
            txn(&mut conn, a, date, -5000, "SOME SHOP");
        }
        assert!(run(&conn).is_empty());
    }

    #[test]
    fn one_late_payment_survives_the_gate() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        // Gaps 30, 31, 30, 42, 30: one bill paid ~12 days late, the rest on
        // schedule. 4 of 5 gaps sit within ±5 of the median 30 — exactly the
        // 80% floor, so a single hiccup doesn't hide the series.
        for date in [
            "2026-01-05", "2026-02-04", "2026-03-07", "2026-04-06", "2026-05-18", "2026-06-17",
        ] {
            txn(&mut conn, a, date, -8500, "AGL ENERGY");
        }

        let items = run(&conn);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].cadence, "monthly");
    }

    #[test]
    fn refunds_do_not_join_the_charge_series() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        for date in ["2026-03-15", "2026-04-15", "2026-05-15", "2026-06-15"] {
            txn(&mut conn, a, date, -1999, "NETFLIX.COM");
        }
        // A one-off refund between charges must not perturb the intervals.
        txn(&mut conn, a, "2026-05-20", 1999, "NETFLIX.COM");

        let items = run(&conn);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].typical_amount, -1999);
        assert_eq!(items[0].occurrences, 4);
    }

    #[test]
    fn same_payee_in_two_accounts_is_two_series() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        let b = account(&mut conn, "B", "AUD");
        for date in ["2026-04-01", "2026-05-01", "2026-06-01"] {
            txn(&mut conn, a, date, -1500, "SPOTIFY");
            txn(&mut conn, b, date, -1500, "SPOTIFY");
        }

        let items = run(&conn);
        assert_eq!(items.len(), 2);
        let ids: Vec<i64> = items.iter().map(|i| i.account_id).collect();
        assert!(ids.contains(&a) && ids.contains(&b));
    }

    #[test]
    fn same_day_split_charge_is_one_occurrence() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        for date in ["2026-04-01", "2026-05-01", "2026-06-01"] {
            txn(&mut conn, a, date, -1000, "GYM MEMBERSHIP");
        }
        // The June bill was split into two rows on the same day.
        txn(&mut conn, a, "2026-06-01", -500, "GYM MEMBERSHIP");

        let items = run(&conn);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].occurrences, 3);
        assert_eq!(items[0].last_amount, -1500);
    }

    #[test]
    fn lapsed_series_reports_inactive() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        // Monthly through January, then silence — cancelled five months ago.
        for date in ["2025-10-10", "2025-11-10", "2025-12-10", "2026-01-10"] {
            txn(&mut conn, a, date, -1299, "STAN");
        }

        let items = run(&conn);
        assert_eq!(items.len(), 1);
        assert!(!items[0].active);
        assert_eq!(items[0].last_date, "2026-01-10");
    }

    #[test]
    fn transfers_are_excluded_but_loan_payments_kept() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        let xfer = categories::create_impl(
            &mut conn,
            CategoryFields { name: "To savings".into(), kind: "transfer".into(), group_id: None },
        )
        .unwrap()
        .id;
        let mortgage = categories::create_impl(
            &mut conn,
            CategoryFields {
                name: "Mortgage".into(),
                kind: "loan_payment".into(),
                group_id: None,
            },
        )
        .unwrap()
        .id;
        for date in ["2026-04-01", "2026-05-01", "2026-06-01"] {
            txn_cat(&mut conn, a, date, -50000, "TRANSFER TO SAVINGS", Some(xfer));
            txn_cat(&mut conn, a, date, -229200, "HOME LOAN REPAYMENT", Some(mortgage));
        }

        let items = run(&conn);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].payee, "home loan repayment");
        assert_eq!(items[0].cadence, "monthly");
    }

    #[test]
    fn pending_rows_are_ignored() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        for date in ["2026-04-15", "2026-05-15"] {
            txn(&mut conn, a, date, -1999, "NETFLIX.COM");
        }
        // The third charge is only pending: not enough posted occurrences yet.
        conn.execute(
            "INSERT INTO transactions (date, amount, account_id, description,
                                       created_at, updated_at, is_pending)
             VALUES ('2026-06-15', -1999, ?1, 'NETFLIX.COM',
                     datetime('now'), datetime('now'), 1)",
            rusqlite::params![a],
        )
        .unwrap();

        assert!(run(&conn).is_empty());
    }

    #[test]
    fn old_history_outside_the_lookback_is_ignored() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        // Monthly, but three years ago — outside the 800-day lookback.
        for date in ["2023-01-10", "2023-02-10", "2023-03-10", "2023-04-10"] {
            txn(&mut conn, a, date, -1999, "OLD GYM");
        }
        assert!(run(&conn).is_empty());
    }

    #[test]
    fn sorts_active_first_then_by_size() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        for date in ["2026-04-01", "2026-05-01", "2026-06-01"] {
            txn(&mut conn, a, date, -1500, "SPOTIFY");
            txn(&mut conn, a, date, -229200, "HOME LOAN REPAYMENT");
        }
        for date in ["2025-10-10", "2025-11-10", "2025-12-10"] {
            txn(&mut conn, a, date, -999999, "CANCELLED THING");
        }

        let items = run(&conn);
        let payees: Vec<&str> = items.iter().map(|i| i.payee.as_str()).collect();
        assert_eq!(items.len(), 3);
        // Active (loan, spotify) precede the bigger-but-lapsed series.
        assert_eq!(payees[0], "home loan repayment");
        assert_eq!(payees[1], "spotify");
        assert_eq!(payees[2], "cancelled thing");
        assert!(!items[2].active);
    }

    #[test]
    fn classify_band_edges() {
        assert_eq!(classify(5), None);
        assert_eq!(classify(6).unwrap().0, "weekly");
        assert_eq!(classify(8).unwrap().0, "weekly");
        assert_eq!(classify(9), None);
        assert_eq!(classify(12).unwrap().0, "fortnightly");
        assert_eq!(classify(16).unwrap().0, "fortnightly");
        assert_eq!(classify(26), None);
        assert_eq!(classify(27).unwrap().0, "monthly");
        assert_eq!(classify(32).unwrap().0, "monthly");
        assert_eq!(classify(45), None);
        assert_eq!(classify(90).unwrap().0, "quarterly");
        assert_eq!(classify(365).unwrap().0, "yearly");
        assert_eq!(classify(400), None);
    }

    #[test]
    fn median_is_the_lower_median() {
        assert_eq!(median(&[3]), 3);
        assert_eq!(median(&[30, 31]), 30);
        assert_eq!(median(&[31, 30, 31]), 31);
        assert_eq!(median(&[5, 29, 41, 63]), 29);
    }
}
