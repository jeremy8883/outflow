//! The one-call "state of the ledger" snapshot: balances, month-to-date
//! spending, live recurring bills, and the end-of-month projection, composed
//! from the sibling read-only commands with a single resolved `today` so the
//! sections are internally consistent. Built as the first call an AI agent
//! makes before drilling into `transactions`/`spending`/etc.

use rusqlite::Connection;
use serde::Serialize;

use crate::commands::projections::{self, ProjectionRow, DEFAULT_WINDOW_DAYS};
use crate::commands::recurring::{self, RecurringItem};
use crate::commands::reports::{self, CategoryBreakdownRow};
use crate::commands::{accounts, balance};
use crate::dates::{civil_from_days, days_from_civil, days_to_iso, iso_to_days, resolve_today};
use crate::error::AppResult;

/// One account with its current raw ledger balance folded in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountSummary {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub currency: String,
    pub balance: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub today: String,
    /// Every account (ordered by id), zero-balance ones included.
    pub accounts: Vec<AccountSummary>,
    /// Per-category income/expense nets from the 1st of the month through today
    /// (true-cost view: transfers/loan legs excluded, corrections kept;
    /// refunds net against their category's expense).
    pub month_to_date: Vec<CategoryBreakdownRow>,
    /// Live recurring series only — lapsed ones are the `recurring` command's
    /// business, not a dashboard's.
    pub recurring: Vec<RecurringItem>,
    /// End-of-month balance projection per currency, at the default window.
    pub projections: Vec<ProjectionRow>,
}

/// Compose the snapshot across all accounts. `today` (validated ISO) anchors
/// every section, defaulting to the current date.
pub fn overview_impl(conn: &Connection, today: Option<String>) -> AppResult<Overview> {
    let today = resolve_today(conn, today)?;
    let today_days = iso_to_days(&today).expect("resolve_today validated");
    let (y, m, _) = civil_from_days(today_days);
    let first_of_month = days_to_iso(days_from_civil(y, m, 1));

    let account_rows = accounts::list_impl(conn)?;
    let balances = balance::account_balances_impl(conn)?;
    let accounts = account_rows
        .into_iter()
        .map(|a| AccountSummary {
            balance: balances
                .iter()
                .find(|b| b.account_id == a.id)
                .map(|b| b.balance)
                .unwrap_or(0),
            id: a.id,
            name: a.name,
            kind: a.kind,
            currency: a.currency,
        })
        .collect();

    let month_to_date = reports::category_breakdown_impl(
        conn,
        vec![],
        vec![],
        Some(first_of_month),
        Some(today.clone()),
        false,
    )?;

    let recurring = recurring::recurring_impl(conn, &[], Some(today.clone()))?
        .into_iter()
        .filter(|item| item.active)
        .collect();

    let projections = projections::projection_impl(conn, &[], DEFAULT_WINDOW_DAYS, Some(today.clone()))?;

    Ok(Overview {
        today,
        accounts,
        month_to_date,
        recurring,
        projections,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::transactions;
    use crate::db::open_in_memory;
    use crate::models::TransactionFields;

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

    fn txn(conn: &mut Connection, account_id: i64, date: &str, amount: i64, desc: Option<&str>) {
        transactions::create_impl(
            conn,
            TransactionFields {
                date: date.into(),
                amount,
                account_id,
                category_id: None,
                description: desc.map(Into::into),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn composes_every_section_from_one_today() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "Everyday", "AUD");
        let empty = account(&mut conn, "Empty", "USD");

        // Balance history + a June/July boundary: only July is month-to-date.
        txn(&mut conn, a, "2026-06-20", 100_000, None);
        txn(&mut conn, a, "2026-07-02", -2500, Some("Corner Cafe"));

        // A live monthly subscription.
        for date in ["2026-04-15", "2026-05-15", "2026-06-15"] {
            txn(&mut conn, a, date, -1999, Some("NETFLIX.COM"));
        }
        // A long-lapsed one that must not reach the dashboard.
        for date in ["2025-08-01", "2025-09-01", "2025-10-01"] {
            txn(&mut conn, a, date, -1299, Some("STAN"));
        }

        let o = overview_impl(&conn, Some(TODAY.into())).unwrap();
        assert_eq!(o.today, TODAY);

        // Accounts: both listed, the empty one at zero.
        assert_eq!(o.accounts.len(), 2);
        let ea = o.accounts.iter().find(|x| x.id == a).unwrap();
        assert_eq!(ea.balance, 100_000 - 2500 - 3 * 1999 - 3 * 1299);
        let ee = o.accounts.iter().find(|x| x.id == empty).unwrap();
        assert_eq!(ee.balance, 0);
        assert_eq!(ee.currency, "USD");

        // Month-to-date covers July 1–4 only: just the café spend.
        assert_eq!(o.month_to_date.len(), 1);
        assert_eq!(o.month_to_date[0].expense, 2500);

        // Recurring: Netflix is live, Stan is lapsed and filtered out.
        assert_eq!(o.recurring.len(), 1);
        assert_eq!(o.recurring[0].payee, "netflix.com");
        assert!(o.recurring[0].active);

        // Projection exists for AUD (the only currency with transactions) and
        // agrees with the section's shared today.
        assert_eq!(o.projections.len(), 1);
        assert_eq!(o.projections[0].currency, "AUD");
        assert_eq!(o.projections[0].today, TODAY);
        assert_eq!(o.projections[0].balance, ea.balance);
    }
}
