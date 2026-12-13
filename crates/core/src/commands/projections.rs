//! End-of-month balance projection from the recent run rate. Read-only, like
//! the other analytics.
//!
//! Deliberately a *balance* forecast, not a spending forecast: the run rate is
//! the **raw** signed net over a trailing window — transfers, income, pending
//! rows, everything — so it's consistent with the actual ledger balance being
//! projected (when all accounts are selected, intra-currency transfers cancel
//! out). For "what am I spending on", see `reports`/`spending`; the `mtd_*`
//! fields here bridge the two. One row per currency, never summed across
//! (currency lives on the account — see CLAUDE.md).

use rusqlite::{params_from_iter, types::Value, Connection};
use serde::Serialize;

use crate::dates::{civil_from_days, days_from_civil, days_to_iso, iso_to_days, resolve_today};
use crate::error::{AppError, AppResult};

/// The run-rate window adapters default to: wide enough to smooth salary
/// cycles and quarterly bills.
pub const DEFAULT_WINDOW_DAYS: i64 = 90;

/// One currency's projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectionRow {
    pub currency: String,
    pub today: String,
    /// Last day of `today`'s month.
    pub month_end: String,
    /// Days after `today` through `month_end` (0 on the last day of the month).
    pub days_remaining: i64,
    /// Current raw ledger balance of the selected accounts in this currency.
    pub balance: i64,
    /// Month-to-date (1st..today) raw inflow, cents (≥ 0).
    pub mtd_inflow: i64,
    /// Month-to-date raw outflow magnitude, cents (≥ 0).
    pub mtd_outflow: i64,
    /// The trailing window the run rate is measured over.
    pub window_days: i64,
    /// Raw signed net over `(today - window_days, today]`.
    pub window_net: i64,
    /// `window_net / window_days`, truncated toward zero.
    pub avg_daily_net: i64,
    /// `balance + window_net × days_remaining / window_days` — where the
    /// balance lands at month end if the recent run rate holds.
    pub projected_eom_balance: i64,
}

/// Project each currency's end-of-month balance from its trailing run rate.
/// Empty `account_ids` means all accounts; currencies with no transactions at
/// all are omitted. `window_days` must be positive (the CLI defaults to 90 —
/// wide enough to smooth salary cycles and quarterly bills).
pub fn projection_impl(
    conn: &Connection,
    account_ids: &[i64],
    window_days: i64,
    today: Option<String>,
) -> AppResult<Vec<ProjectionRow>> {
    use std::collections::HashMap;

    if window_days <= 0 {
        return Err(AppError::Invalid("window must be a positive number of days".into()));
    }
    let today = resolve_today(conn, today)?;
    let today_days = iso_to_days(&today).expect("resolve_today validated");
    let (y, m, _) = civil_from_days(today_days);
    let first_of_next = if m == 12 {
        days_from_civil(y + 1, 1, 1)
    } else {
        days_from_civil(y, m + 1, 1)
    };
    let month_end_days = first_of_next - 1;
    let first_of_month = days_to_iso(days_from_civil(y, m, 1));
    let window_start = days_to_iso(today_days - window_days); // exclusive

    // The shared account restriction; each aggregate below appends its own
    // date predicates and reuses these params first.
    let mut acct_sql = String::new();
    let acct_params: Vec<Value> = if account_ids.is_empty() {
        Vec::new()
    } else {
        let placeholders = vec!["?"; account_ids.len()].join(", ");
        acct_sql = format!(" AND t.account_id IN ({placeholders})");
        account_ids.iter().map(|id| Value::Integer(*id)).collect()
    };

    // Which currencies exist (and their all-time balance) defines the row set.
    let mut balances: Vec<(String, i64)> = Vec::new();
    {
        let sql = format!(
            "SELECT a.currency, COALESCE(SUM(t.amount), 0) \
             FROM transactions t JOIN accounts a ON a.id = t.account_id \
             WHERE 1=1{acct_sql} GROUP BY a.currency ORDER BY a.currency",
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(acct_params.iter().cloned()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        for row in rows {
            balances.push(row?);
        }
    }

    // Month-to-date in/out per currency.
    let mut mtd: HashMap<String, (i64, i64)> = HashMap::new();
    {
        let sql = format!(
            "SELECT a.currency, \
                SUM(CASE WHEN t.amount > 0 THEN t.amount ELSE 0 END), \
                SUM(CASE WHEN t.amount < 0 THEN -t.amount ELSE 0 END) \
             FROM transactions t JOIN accounts a ON a.id = t.account_id \
             WHERE 1=1{acct_sql} AND t.date >= ? AND t.date <= ? \
             GROUP BY a.currency",
        );
        let mut p = acct_params.clone();
        p.push(Value::Text(first_of_month.clone()));
        p.push(Value::Text(today.clone()));
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(p), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<i64>>(1)?.unwrap_or(0),
                r.get::<_, Option<i64>>(2)?.unwrap_or(0),
            ))
        })?;
        for row in rows {
            let (ccy, inflow, outflow) = row?;
            mtd.insert(ccy, (inflow, outflow));
        }
    }

    // Trailing-window signed net per currency.
    let mut window: HashMap<String, i64> = HashMap::new();
    {
        let sql = format!(
            "SELECT a.currency, COALESCE(SUM(t.amount), 0) \
             FROM transactions t JOIN accounts a ON a.id = t.account_id \
             WHERE 1=1{acct_sql} AND t.date > ? AND t.date <= ? \
             GROUP BY a.currency",
        );
        let mut p = acct_params.clone();
        p.push(Value::Text(window_start));
        p.push(Value::Text(today.clone()));
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(p), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (ccy, net) = row?;
            window.insert(ccy, net);
        }
    }

    let days_remaining = month_end_days - today_days;
    Ok(balances
        .into_iter()
        .map(|(currency, balance)| {
            let (mtd_inflow, mtd_outflow) = mtd.get(&currency).copied().unwrap_or((0, 0));
            let window_net = window.get(&currency).copied().unwrap_or(0);
            ProjectionRow {
                today: today.clone(),
                month_end: days_to_iso(month_end_days),
                days_remaining,
                balance,
                mtd_inflow,
                mtd_outflow,
                window_days,
                window_net,
                avg_daily_net: window_net / window_days,
                projected_eom_balance: balance + window_net * days_remaining / window_days,
                currency,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::transactions;
    use crate::db::open_in_memory;
    use crate::models::TransactionFields;

    fn account(conn: &mut Connection, name: &str, currency: &str) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES (?1, 'checking', ?2, datetime('now'))",
            rusqlite::params![name, currency],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn txn(conn: &mut Connection, account_id: i64, date: &str, amount: i64) {
        transactions::create_impl(
            conn,
            TransactionFields {
                date: date.into(),
                amount,
                account_id,
                category_id: None,
                description: None,
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn projects_from_the_window_run_rate() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        // Old history establishes the balance but sits outside the window.
        txn(&mut conn, a, "2026-01-10", 100_000);
        // Inside the 30-day window ending 2026-07-04 (i.e. after 2026-06-04):
        // net -3000.
        txn(&mut conn, a, "2026-06-10", -2000);
        txn(&mut conn, a, "2026-07-02", -1000);

        let rows = projection_impl(&conn, &[], 30, Some("2026-07-04".into())).unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.currency, "AUD");
        assert_eq!(r.today, "2026-07-04");
        assert_eq!(r.month_end, "2026-07-31");
        assert_eq!(r.days_remaining, 27);
        assert_eq!(r.balance, 97_000);
        assert_eq!(r.window_net, -3000);
        assert_eq!(r.avg_daily_net, -100);
        // 97000 + (-3000 * 27 / 30) = 97000 - 2700.
        assert_eq!(r.projected_eom_balance, 94_300);
        // July 1–4 movement only.
        assert_eq!(r.mtd_inflow, 0);
        assert_eq!(r.mtd_outflow, 1000);
    }

    #[test]
    fn last_day_of_month_projects_the_balance_itself() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        txn(&mut conn, a, "2026-07-10", -5000);
        txn(&mut conn, a, "2026-07-20", 20_000);

        let rows = projection_impl(&conn, &[], 30, Some("2026-07-31".into())).unwrap();
        let r = &rows[0];
        assert_eq!(r.days_remaining, 0);
        assert_eq!(r.projected_eom_balance, r.balance);
        assert_eq!(r.balance, 15_000);
    }

    #[test]
    fn leap_february_month_end() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        txn(&mut conn, a, "2028-02-01", -1000);

        let rows = projection_impl(&conn, &[], 30, Some("2028-02-10".into())).unwrap();
        let r = &rows[0];
        assert_eq!(r.month_end, "2028-02-29");
        assert_eq!(r.days_remaining, 19);
    }

    #[test]
    fn december_rolls_into_the_new_year() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        txn(&mut conn, a, "2026-12-01", -1000);

        let rows = projection_impl(&conn, &[], 30, Some("2026-12-05".into())).unwrap();
        assert_eq!(rows[0].month_end, "2026-12-31");
        assert_eq!(rows[0].days_remaining, 26);
    }

    #[test]
    fn currencies_stay_separate() {
        let mut conn = open_in_memory().unwrap();
        let aud = account(&mut conn, "AUD acct", "AUD");
        let usd = account(&mut conn, "USD acct", "USD");
        txn(&mut conn, aud, "2026-07-01", -1000);
        txn(&mut conn, usd, "2026-07-01", -700);

        let rows = projection_impl(&conn, &[], 30, Some("2026-07-04".into())).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].currency, "AUD");
        assert_eq!(rows[0].balance, -1000);
        assert_eq!(rows[1].currency, "USD");
        assert_eq!(rows[1].balance, -700);
    }

    #[test]
    fn quiet_window_projects_a_flat_balance() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        txn(&mut conn, a, "2025-01-10", 50_000); // long before the window

        let rows = projection_impl(&conn, &[], 90, Some("2026-07-04".into())).unwrap();
        let r = &rows[0];
        assert_eq!(r.window_net, 0);
        assert_eq!(r.avg_daily_net, 0);
        assert_eq!(r.projected_eom_balance, r.balance);
    }

    #[test]
    fn account_filter_scopes_everything() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        let b = account(&mut conn, "B", "AUD");
        txn(&mut conn, a, "2026-07-01", -1000);
        txn(&mut conn, b, "2026-07-01", -9999);

        let rows = projection_impl(&conn, &[a], 30, Some("2026-07-04".into())).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].balance, -1000);
        assert_eq!(rows[0].window_net, -1000);
    }

    #[test]
    fn rejects_a_nonpositive_window() {
        let conn = open_in_memory().unwrap();
        assert!(projection_impl(&conn, &[], 0, Some("2026-07-04".into())).is_err());
        assert!(projection_impl(&conn, &[], -5, Some("2026-07-04".into())).is_err());
    }
}
