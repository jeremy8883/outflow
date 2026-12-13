//! Balance integrity: cross-check the per-row `balance` captured on imported
//! transactions against the running sum of the ledger. Read-only — it computes
//! nothing into the state tables and writes no command-log entry, so it never
//! touches the undo model.
//!
//! Each imported row carries the bank's running balance *after* that row (see
//! [`crate::commands::import`]). So between two consecutive imported "anchors"
//! the bank's reported balance change must equal the sum of every transaction
//! (imported or manual) that falls between them in chronological order. Where
//! it doesn't, the ledger has drifted from the statement — a deleted/edited
//! import, or a manual row the bank never saw.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::commands::seed::{self, CORRECTION_CATEGORY, OPENING_BALANCE_CATEGORY};
use crate::commands::validate;
use crate::error::{AppError, AppResult};
use crate::models::{Transaction, TransactionFields};

/// One place where the ledger disagrees with the imported statement balances.
/// The drift is localized to the segment that *ends* at `to_transaction_id`
/// (the later anchor); `difference` is `reported − expected` in signed cents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Discrepancy {
    /// The anchor that opened this segment, or `None` when the drift sits in the
    /// first anchored segment (no earlier anchor bounds it).
    pub from_transaction_id: Option<i64>,
    /// The anchor that closed the segment — where the mismatch surfaces.
    pub to_transaction_id: i64,
    pub to_date: String,
    /// Balance the ledger computed by walking amounts from the prior anchor.
    pub expected_balance: i64,
    /// Balance the imported file reported on the closing anchor row.
    pub reported_balance: i64,
    /// `reported_balance − expected_balance`. Positive ⇒ the bank shows more
    /// than the ledger (a missing inflow / an extra outflow); negative the
    /// reverse.
    pub difference: i64,
}

/// One account's current ledger balance: the signed-cent sum of all its
/// transaction amounts — the running total every register row builds toward.
/// Distinct from [`BalanceCheck::current_balance`], which grounds the ledger
/// against imported statements; this is the raw ledger sum and is always
/// defined (manual-only accounts included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountBalance {
    pub account_id: i64,
    pub balance: i64,
}

/// Result of checking one account's imported balances against its ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BalanceCheck {
    pub account_id: i64,
    /// Whether the account has at least one imported row with a balance to
    /// anchor against. Nothing can be verified without one.
    pub anchored: bool,
    /// `true` when every checkable segment reconciled. Always `true` for an
    /// un-anchored account — there is simply nothing to contradict.
    pub ok: bool,
    /// The most recent imported balance: the bank's last word on this account.
    pub reported_balance: Option<i64>,
    /// `reported_balance` carried forward over any manual rows entered since the
    /// last import — the account's current balance, grounded on the statement.
    pub current_balance: Option<i64>,
    pub discrepancies: Vec<Discrepancy>,
}

/// Walk one account's transactions in chronological order, grounding on each
/// imported balance and reporting every segment whose ledger sum disagrees.
pub fn check_impl(conn: &Connection, account_id: i64) -> AppResult<BalanceCheck> {
    // Within a date the order is: the Opening Balance row first (it's the
    // ledger's starting point — the walk relies on it preceding every anchor so
    // its amount is never folded into `expected`), then reconciliation
    // corrections (which must settle *inside* the segment they fix, ahead of the
    // same-date anchor that closes it), then everything else. `-1` when a
    // category doesn't exist yet — matches no row, so that rank is inert.
    let opening_category_id: i64 = conn
        .query_row(
            "SELECT id FROM categories WHERE name = ?1 LIMIT 1",
            params![OPENING_BALANCE_CATEGORY],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(-1);
    let correction_category_id: i64 = conn
        .query_row(
            "SELECT id FROM categories WHERE name = ?1 LIMIT 1",
            params![CORRECTION_CATEGORY],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(-1);
    let mut stmt = conn.prepare(
        // Pending rows are excluded: grounding reconciles the *posted* ledger
        // against the bank, and pending imports are ephemeral (see import.rs).
        // The walk runs in *statement* order — COALESCE(statement_date, date) —
        // because that's the order the bank's running balances chain in: a row
        // that adopted its pending twin's earlier date (import.rs) still
        // anchors at the date it cleared.
        "SELECT id, COALESCE(statement_date, date) AS eff_date, amount, balance
         FROM transactions
         WHERE account_id = ?1 AND is_pending = 0
         ORDER BY eff_date ASC,
                  CASE WHEN category_id = ?2 THEN 0
                       WHEN category_id = ?3 THEN 1
                       ELSE 2 END ASC,
                  id ASC",
    )?;
    let rows = stmt.query_map(
        params![account_id, opening_category_id, correction_category_id],
        |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<i64>>(3)?,
        ))
    })?;

    // `expected` is the ledger balance accumulated since the last anchor; `None`
    // until the first anchor grounds it. Re-grounding it at every anchor keeps a
    // single drift reported once, against its own segment, instead of cascading
    // into every later one. After the final anchor it tracks the manual rows
    // entered since, so it doubles as the account's current grounded balance.
    let mut expected: Option<i64> = None;
    let mut last_anchor_id: Option<i64> = None;
    let mut reported_balance: Option<i64> = None;
    let mut discrepancies = Vec::new();

    for row in rows {
        let (id, date, amount, balance) = row?;
        if let Some(e) = expected.as_mut() {
            *e += amount;
        }
        if let Some(b) = balance {
            if let Some(e) = expected {
                if e != b {
                    discrepancies.push(Discrepancy {
                        from_transaction_id: last_anchor_id,
                        to_transaction_id: id,
                        to_date: date,
                        expected_balance: e,
                        reported_balance: b,
                        difference: b - e,
                    });
                }
            }
            expected = Some(b);
            last_anchor_id = Some(id);
            reported_balance = Some(b);
        }
    }

    Ok(BalanceCheck {
        account_id,
        anchored: reported_balance.is_some(),
        ok: discrepancies.is_empty(),
        reported_balance,
        current_balance: expected,
        discrepancies,
    })
}

/// Sum each account's transaction amounts into its current ledger balance.
/// Pure read; accounts with no transactions are omitted. Drives the sidebar's
/// per-currency totals and the running-balance column.
pub fn account_balances_impl(conn: &Connection) -> AppResult<Vec<AccountBalance>> {
    let mut stmt = conn.prepare(
        "SELECT account_id, COALESCE(SUM(amount), 0) AS balance
         FROM transactions
         GROUP BY account_id
         ORDER BY account_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(AccountBalance {
            account_id: r.get(0)?,
            balance: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// One calendar-month slice of an account's ledger: the raw inflow/outflow that
/// landed in the month, plus the running ledger balance at the month's close.
/// Unlike [`crate::commands::reports`], nothing is excluded — transfers and the
/// Opening Balance row are counted, so `inflow - outflow` is the month's net and
/// the `closing_balance` of the last month equals the account's current balance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonthlyAccountBalance {
    /// `YYYY-MM`.
    pub month: String,
    /// Sum of positive amounts in the month, in cents (always ≥ 0).
    pub inflow: i64,
    /// Magnitude of negative amounts in the month, in cents (always ≥ 0).
    pub outflow: i64,
    /// `inflow - outflow`: the signed net movement for the month.
    pub net: i64,
    /// Running ledger balance after the month's last transaction.
    pub closing_balance: i64,
}

/// One account's balance overview: metadata, the raw ledger balance, lifetime
/// inflow/outflow, and a month-by-month breakdown (oldest first). Raw totals,
/// not income/expense reporting — see [`MonthlyAccountBalance`]. Drives the
/// CLI's `balances` command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountBalanceReport {
    pub account_id: i64,
    pub name: String,
    pub kind: String,
    pub currency: String,
    /// Signed-cent sum of every transaction up to the window's end — the
    /// ledger balance as of `to` (the current balance when unbounded).
    pub balance: i64,
    /// Sum of positive amounts in the window, in cents (always ≥ 0);
    /// lifetime when unbounded.
    pub inflow: i64,
    /// Magnitude of negative amounts in the window, in cents (always ≥ 0);
    /// lifetime when unbounded.
    pub outflow: i64,
    pub months: Vec<MonthlyAccountBalance>,
}

/// Build a per-account balance overview for every account (ordered by id),
/// including accounts with no transactions (zero balance, empty `months`).
///
/// `from`/`to` (inclusive `YYYY-MM-DD`, either optional) window the breakdown:
/// `months` covers only the window and `inflow`/`outflow` become window totals,
/// but each account's running balance is seeded with its *carry-in* — the sum
/// of everything before `from` — so `closing_balance` stays the true ledger
/// balance at that point in time, not just the movement inside the window.
/// With no bounds this is the all-time report, unchanged.
///
/// Two reads (plus a carry-in pass when `from` is set): the account list, then
/// one grouped pass over the ledger bucketing each account's amounts by
/// `YYYY-MM`. Window totals and the running `closing_balance` are accumulated
/// in chronological order in Rust.
pub fn account_balance_reports_impl(
    conn: &Connection,
    from: Option<String>,
    to: Option<String>,
) -> AppResult<Vec<AccountBalanceReport>> {
    let mut acct_stmt =
        conn.prepare("SELECT id, name, kind, currency FROM accounts ORDER BY id")?;
    let mut reports: Vec<AccountBalanceReport> = acct_stmt
        .query_map([], |r| {
            Ok(AccountBalanceReport {
                account_id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                currency: r.get(3)?,
                balance: 0,
                inflow: 0,
                outflow: 0,
                months: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // Carry-in: the balance each account brings into the window, so the first
    // in-window month's closing_balance is the real ledger balance (same trick
    // as reports::balance_history_impl).
    if let Some(ref f) = from {
        let mut carry_stmt = conn.prepare(
            "SELECT account_id, COALESCE(SUM(amount), 0) FROM transactions \
             WHERE date < ?1 GROUP BY account_id",
        )?;
        let carries = carry_stmt
            .query_map(params![f], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (account_id, carry) in carries {
            if let Some(report) = reports.iter_mut().find(|a| a.account_id == account_id) {
                report.balance = carry;
            }
        }
    }

    let mut sql = String::from(
        "SELECT account_id, strftime('%Y-%m', date) AS month, \
            SUM(CASE WHEN amount > 0 THEN amount ELSE 0 END) AS inflow, \
            SUM(CASE WHEN amount < 0 THEN -amount ELSE 0 END) AS outflow \
         FROM transactions WHERE 1=1",
    );
    let mut p: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(f) = from {
        sql.push_str(" AND date >= ?");
        p.push(rusqlite::types::Value::Text(f));
    }
    if let Some(t) = to {
        sql.push_str(" AND date <= ?");
        p.push(rusqlite::types::Value::Text(t));
    }
    sql.push_str(" GROUP BY account_id, month ORDER BY account_id ASC, month ASC");
    let mut month_stmt = conn.prepare(&sql)?;
    let monthly = month_stmt
        .query_map(rusqlite::params_from_iter(p), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (account_id, month, inflow, outflow) in monthly {
        let Some(report) = reports.iter_mut().find(|a| a.account_id == account_id) else {
            continue; // No matching account (shouldn't happen given the FK).
        };
        report.inflow += inflow;
        report.outflow += outflow;
        report.balance += inflow - outflow;
        report.months.push(MonthlyAccountBalance {
            month,
            inflow,
            outflow,
            net: inflow - outflow,
            closing_balance: report.balance, // Running total as of this month.
        });
    }

    Ok(reports)
}

/// The running ledger balance *after* one transaction: the signed-cent sum of
/// every amount up to and including it, in the same chronological order the
/// register and the integrity walk use (date, then Opening/Correction first,
/// then id). Compared against an imported row's captured statement balance, this
/// is what surfaces drift on a single row's import-details view.
pub fn calculated_balance_at_impl(
    conn: &Connection,
    transaction_id: i64,
) -> AppResult<i64> {
    // The account, effective date and id of the target row anchor the "up to
    // and including" cut-off in the chronological ordering below. Effective =
    // COALESCE(statement_date, date): same statement order as check_impl, so a
    // row that adopted its pending twin's earlier date is still compared at the
    // point it cleared — where its captured statement balance is meaningful.
    let (account_id, date, id): (i64, String, i64) = conn
        .query_row(
            "SELECT account_id, COALESCE(statement_date, date), id
               FROM transactions WHERE id = ?1",
            params![transaction_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::Invalid("transaction not found".into()))?;

    // Same rank as check_impl: Opening Balance first within a date, then
    // Correction, then everything else; ties broken by id.
    let opening_category_id: i64 = conn
        .query_row(
            "SELECT id FROM categories WHERE name = ?1 LIMIT 1",
            params![OPENING_BALANCE_CATEGORY],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(-1);
    let correction_category_id: i64 = conn
        .query_row(
            "SELECT id FROM categories WHERE name = ?1 LIMIT 1",
            params![CORRECTION_CATEGORY],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(-1);

    // A row's rank, mirroring the ORDER BY, so the "<= target" comparison is on
    // the same (date, rank, id) tuple the walk orders by.
    let rank = |cat: Option<i64>| -> i64 {
        if cat == Some(opening_category_id) {
            0
        } else if cat == Some(correction_category_id) {
            1
        } else {
            2
        }
    };
    let target_cat: Option<i64> = conn
        .query_row(
            "SELECT category_id FROM transactions WHERE id = ?1",
            params![transaction_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let target_rank = rank(target_cat);

    let mut stmt = conn.prepare(
        // Pending rows never ground the ledger (see check_impl).
        "SELECT COALESCE(statement_date, date), category_id, amount, id \
         FROM transactions \
         WHERE account_id = ?1 AND is_pending = 0",
    )?;
    let rows = stmt.query_map(params![account_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<i64>>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;

    let mut sum = 0i64;
    for row in rows {
        let (row_date, row_cat, amount, row_id) = row?;
        let row_rank = rank(row_cat);
        // Include the row iff it sorts at or before the target in (date, rank,
        // id) order — the chronological position of the target transaction.
        let before = (row_date.as_str(), row_rank, row_id) <= (date.as_str(), target_rank, id);
        if before {
            sum += amount;
        }
    }
    Ok(sum)
}

/// Check every account, ordered by id. Convenient for rendering per-account
/// reconciliation indicators in one round-trip.
pub fn check_all_impl(conn: &Connection) -> AppResult<Vec<BalanceCheck>> {
    let ids: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT id FROM accounts ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    ids.into_iter().map(|id| check_impl(conn, id)).collect()
}

/// Clear an account's drift by inserting one "Correction" adjustment per
/// discrepancy (amount = the difference, dated at the closing anchor). The whole
/// set lands as one undoable command; returns how many corrections were made.
///
/// The backing "Correction" category is seeded on first run, not created here.
/// Reconcile only ensures it exists (outside the command log), so it is never
/// added or removed as part of this undoable step — undoing a reconcile drops
/// the correction rows but leaves the category in place.
pub fn reconcile_impl(conn: &mut Connection, account_id: i64) -> AppResult<usize> {
    let check = check_impl(conn, account_id)?;
    if check.discrepancies.is_empty() {
        return Ok(0);
    }

    let tx = conn.transaction()?;
    let now = now_in(&tx)?;

    // Reference the seeded Correction category (ensuring it exists is idempotent
    // and stays out of the command log).
    let correction_category_id = seed::ensure_correction_category(&tx)?;

    let base_tid = next_id_in(&tx, "transactions")?;
    let mut txns = Vec::with_capacity(check.discrepancies.len());
    for (i, d) in check.discrepancies.iter().enumerate() {
        let row = Transaction {
            id: base_tid + i as i64,
            date: d.to_date.clone(),
            amount: d.difference,
            account_id,
            category_id: Some(correction_category_id),
            description: Some("Balance correction".into()),
            notes: None,
            created_at: now.clone(),
            updated_at: now.clone(),
            import_batch_id: None,
            import_hash: None,
            balance: None,
            statement_date: None,
            is_pending: false,
            owner_id: None,
            captured_at: None,
        };
        validate::transaction_fields(&TransactionFields {
            date: row.date.clone(),
            amount: row.amount,
            account_id,
            category_id: row.category_id,
            description: row.description.clone(),
            notes: None,
            owner_id: None,
        })?;
        txns.push(row);
    }
    let forward: Vec<Op> = txns
        .iter()
        .map(|t| Op::CreateTransaction { row: t.clone() })
        .collect();
    // Undo deletes the corrections; the Correction category is seeded, not part
    // of this command, so it stays.
    let inverse: Vec<Op> = txns
        .iter()
        .rev()
        .map(|t| Op::DeleteTransaction { id: t.id })
        .collect();

    // Count appended so undo/redo can read "Add N balance corrections".
    apply_in_tx(&tx, &format!("balance.reconcile:{}", txns.len()), &forward, &inverse)?;

    // Safety net: a reconcile must leave the account fully reconciled. If the
    // corrections didn't settle it (an ordering edge dated corrections can't
    // fix, or genuinely inconsistent imported balances), roll back — returning
    // here drops `tx` uncommitted — rather than leave bogus rows behind or let
    // repeated clicks pile corrections up.
    if !check_impl(&tx, account_id)?.ok {
        return Err(AppError::Invalid(
            "couldn't reconcile this account automatically — its imported \
             balances look inconsistent or can't be ordered"
                .into(),
        ));
    }

    tx.commit()?;
    Ok(txns.len())
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::log::undo;
    use crate::commands::{accounts, categories, import, transactions};
    use crate::db::open_in_memory;
    use crate::models::{AccountFields, TransactionFields};

    const ISO: &str = "YYYY-MM-DD";

    // A bare account (no Opening Balance row) so these tests drive import as the
    // creator of the opening; the eager-created-then-grounded path has its own
    // test (`import_grounds_the_eager_opening_balance`).
    fn seed_account(conn: &mut Connection) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES ('Acct', 'checking', 'AUD', datetime('now'))",
            [],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    /// Import a Date,Payee,Amount,Balance CSV as a real batch.
    fn import_csv(conn: &mut Connection, account_id: i64, csv: &str) {
        import::commit_impl(
            conn,
            account_id,
            "bank.csv".into(),
            csv.into(),
            ISO.into(),
            None,
            None,
            false,
            None,
        )
        .unwrap();
    }

    fn add_manual(conn: &mut Connection, account_id: i64, date: &str, amount: i64) {
        transactions::create_impl(
            conn,
            TransactionFields {
                date: date.into(),
                amount,
                account_id,
                category_id: None,
                description: Some("manual".into()),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();
    }

    fn opening_row(conn: &Connection, account_id: i64) -> (String, i64) {
        conn.query_row(
            "SELECT date, amount FROM transactions
               WHERE account_id = ?1 AND description = 'Opening Balance'",
            params![account_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn no_imports_is_trivially_ok() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        add_manual(&mut conn, acct, "2026-06-01", -1000);

        let check = check_impl(&conn, acct).unwrap();
        assert!(!check.anchored);
        assert!(check.ok);
        assert_eq!(check.reported_balance, None);
        assert_eq!(check.current_balance, None);
        assert!(check.discrepancies.is_empty());
    }

    #[test]
    fn clean_chain_reconciles() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // 100.00 -> 90.00 (-10) -> 85.00 (-5): internally consistent.
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-01,A,-10.00,90.00\n\
                   2026-06-02,B,-5.00,85.00\n";
        import_csv(&mut conn, acct, csv);

        let check = check_impl(&conn, acct).unwrap();
        assert!(check.anchored);
        assert!(check.ok, "discrepancies: {:?}", check.discrepancies);
        assert_eq!(check.reported_balance, Some(8500));
        assert_eq!(check.current_balance, Some(8500));
    }

    #[test]
    fn pending_rows_are_excluded_from_grounding_but_counted_in_the_balance() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // A grounded, reconciled chain: opening 100.00, then -10 -> -5 = 85.00.
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-01,A,-10.00,90.00\n\
                   2026-06-02,B,-5.00,85.00\n";
        import_csv(&mut conn, acct, csv);

        // A pending row that, if it counted, would break the reconciliation.
        import::commit_impl(
            &mut conn,
            acct,
            "pending.csv".into(),
            "Date,Payee,Amount\n2026-06-03,Pending,-50.00\n".into(),
            ISO.into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        // Grounding ignores the pending row: the posted ledger still reconciles.
        let check = check_impl(&conn, acct).unwrap();
        assert!(check.ok, "discrepancies: {:?}", check.discrepancies);
        assert_eq!(check.reported_balance, Some(8500));
        assert_eq!(check.current_balance, Some(8500));

        // The sidebar "available" balance, however, does count it: 85.00 - 50.00.
        let balances = account_balances_impl(&conn).unwrap();
        let acct_balance = balances
            .iter()
            .find(|b| b.account_id == acct)
            .unwrap()
            .balance;
        assert_eq!(acct_balance, 3500);
    }

    #[test]
    fn matched_pending_dates_ground_in_statement_order() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // A pending purchase on the 1st...
        import::commit_impl(
            &mut conn,
            acct,
            "pending.csv".into(),
            "Date,Payee,Amount\n2026-06-01,B,-5.00\n".into(),
            ISO.into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();
        // ...then the posted statement: A clears on the 2nd, the purchase on the
        // 3rd. The matched row adopts 2026-06-01 as its display date — *before*
        // anchor A — but its statement balance (85.00) chains after A's (90.00).
        // A walk ordered by display date would report phantom drift at A; the
        // statement-order walk reconciles.
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-02,A,-10.00,90.00\n\
                   2026-06-03,B,-5.00,85.00\n";
        import_csv(&mut conn, acct, csv);

        let (date, stmt_date): (String, String) = conn
            .query_row(
                "SELECT date, statement_date FROM transactions WHERE amount = -500",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(date, "2026-06-01");
        assert_eq!(stmt_date, "2026-06-03");

        let check = check_impl(&conn, acct).unwrap();
        assert!(check.ok, "discrepancies: {:?}", check.discrepancies);
        assert_eq!(check.current_balance, Some(8500));

        // The per-row cross-check agrees at the row's *cleared* position too.
        let id: i64 = conn
            .query_row(
                "SELECT id FROM transactions WHERE amount = -500",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(calculated_balance_at_impl(&conn, id).unwrap(), 8500);
    }

    #[test]
    fn drift_is_detected_and_localized() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // Balances drop 10.00 between the rows but the amount is only -5.00, so
        // 5.00 is unaccounted for.
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-01,A,-10.00,90.00\n\
                   2026-06-03,C,-5.00,80.00\n";
        import_csv(&mut conn, acct, csv);

        let check = check_impl(&conn, acct).unwrap();
        assert!(!check.ok);
        assert_eq!(check.discrepancies.len(), 1);
        let d = &check.discrepancies[0];
        assert_eq!(d.expected_balance, 8500); // 9000 + (-500)
        assert_eq!(d.reported_balance, 8000);
        assert_eq!(d.difference, -500);
        assert_eq!(d.to_date, "2026-06-03");
    }

    #[test]
    fn manual_row_fills_the_gap() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-01,A,-10.00,90.00\n\
                   2026-06-03,C,-5.00,80.00\n";
        import_csv(&mut conn, acct, csv);
        // The bank saw a -5.00 between the two imported rows that we hadn't
        // recorded; entering it manually reconciles the segment.
        add_manual(&mut conn, acct, "2026-06-02", -500);

        let check = check_impl(&conn, acct).unwrap();
        assert!(check.ok, "discrepancies: {:?}", check.discrepancies);
        assert_eq!(check.current_balance, Some(8000));
    }

    #[test]
    fn each_drift_is_reported_once_not_cascaded() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // Two independent 5.00 gaps. Without re-grounding, the second segment
        // would inherit the first's error and report -1000.
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-01,A,-10.00,90.00\n\
                   2026-06-02,B,-5.00,80.00\n\
                   2026-06-03,C,-5.00,70.00\n";
        import_csv(&mut conn, acct, csv);

        let check = check_impl(&conn, acct).unwrap();
        assert_eq!(check.discrepancies.len(), 2);
        assert_eq!(check.discrepancies[0].difference, -500);
        // Re-grounded at 8000, so the second segment expects 7500, not 8000.
        assert_eq!(check.discrepancies[1].expected_balance, 7500);
        assert_eq!(check.discrepancies[1].difference, -500);
    }

    #[test]
    fn single_anchor_carries_current_balance_over_manual_rows() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        import_csv(&mut conn, acct, "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,90.00\n");
        // A manual spend entered after the last import: bank hasn't seen it yet,
        // so it can't be checked, but it does move the current balance.
        add_manual(&mut conn, acct, "2026-06-05", -500);

        let check = check_impl(&conn, acct).unwrap();
        assert!(check.ok);
        assert_eq!(check.reported_balance, Some(9000));
        assert_eq!(check.current_balance, Some(8500));
    }

    #[test]
    fn calculated_balance_matches_grounded_on_clean_import() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-01,A,-10.00,90.00\n\
                   2026-06-02,B,-5.00,85.00\n";
        import_csv(&mut conn, acct, csv);

        // The last imported row reports 85.00; the ledger sum up to it agrees.
        let (id, balance): (i64, i64) = conn
            .query_row(
                "SELECT id, balance FROM transactions
                   WHERE balance IS NOT NULL ORDER BY date DESC, id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(balance, 8500);
        assert_eq!(calculated_balance_at_impl(&conn, id).unwrap(), 8500);
    }

    #[test]
    fn calculated_balance_differs_from_grounded_on_drift() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // 5.00 unaccounted between the rows: amount is -5 but the balance drops
        // 10, so the ledger (85.00) disagrees with the bank (80.00) at the row.
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-01,A,-10.00,90.00\n\
                   2026-06-03,C,-5.00,80.00\n";
        import_csv(&mut conn, acct, csv);

        let (id, balance): (i64, i64) = conn
            .query_row(
                "SELECT id, balance FROM transactions WHERE date = '2026-06-03'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(balance, 8000); // bank reported 80.00
        assert_eq!(calculated_balance_at_impl(&conn, id).unwrap(), 8500);
    }

    #[test]
    fn account_balances_sum_each_ledger() {
        let mut conn = open_in_memory().unwrap();
        let a = seed_account(&mut conn);
        let b = accounts::create_impl(
            &mut conn,
            AccountFields { name: "B".into(), kind: "checking".into(), currency: "AUD".into(), wallet_address: None },
        )
        .unwrap()
        .id;
        // a: two manual rows net -15.00. b: a clean import — opening row (10.00)
        // plus -10.00 nets to the reported 90.00.
        add_manual(&mut conn, a, "2026-06-01", -1000);
        add_manual(&mut conn, a, "2026-06-02", -500);
        import_csv(&mut conn, b, "Date,Payee,Amount,Balance\n2026-06-01,X,-10.00,90.00\n");

        let by_id: std::collections::HashMap<i64, i64> = account_balances_impl(&conn)
            .unwrap()
            .iter()
            .map(|x| (x.account_id, x.balance))
            .collect();
        assert_eq!(by_id[&a], -1500);
        assert_eq!(by_id[&b], 9000);
    }

    #[test]
    fn account_balances_omits_accounts_without_transactions() {
        let mut conn = open_in_memory().unwrap();
        let empty = seed_account(&mut conn);
        let balances = account_balances_impl(&conn).unwrap();
        assert!(balances.iter().all(|x| x.account_id != empty));
    }

    #[test]
    fn account_balance_reports_total_and_bucket_by_month() {
        let mut conn = open_in_memory().unwrap();
        let a = seed_account(&mut conn);
        // A bare account with no transactions at all (direct insert skips the
        // Opening Balance row create_impl would otherwise add).
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES ('Empty', 'savings', 'USD', datetime('now'))",
            [],
        )
        .unwrap();
        let empty = conn.last_insert_rowid();
        // Account a: Jan +30.00 / -10.00, Feb -5.00. Net 15.00.
        add_manual(&mut conn, a, "2026-01-10", 3000);
        add_manual(&mut conn, a, "2026-01-20", -1000);
        add_manual(&mut conn, a, "2026-02-05", -500);

        let reports = account_balance_reports_impl(&conn, None, None).unwrap();

        let ra = reports.iter().find(|r| r.account_id == a).unwrap();
        assert_eq!(ra.inflow, 3000);
        assert_eq!(ra.outflow, 1500);
        assert_eq!(ra.balance, 1500);
        assert_eq!(ra.months.len(), 2);

        let jan = &ra.months[0];
        assert_eq!(jan.month, "2026-01");
        assert_eq!(jan.inflow, 3000);
        assert_eq!(jan.outflow, 1000);
        assert_eq!(jan.net, 2000);
        assert_eq!(jan.closing_balance, 2000);

        let feb = &ra.months[1];
        assert_eq!(feb.month, "2026-02");
        assert_eq!(feb.net, -500);
        // Running balance carries January forward.
        assert_eq!(feb.closing_balance, 1500);

        // Accounts with no transactions still appear, with zeroed totals.
        let re = reports.iter().find(|r| r.account_id == empty).unwrap();
        assert_eq!(re.balance, 0);
        assert_eq!(re.currency, "USD");
        assert!(re.months.is_empty());
    }

    #[test]
    fn account_balance_reports_window_carries_in_the_prior_balance() {
        let mut conn = open_in_memory().unwrap();
        let a = seed_account(&mut conn);
        // Jan +30.00, Feb -10.00, Mar -5.00.
        add_manual(&mut conn, a, "2026-01-10", 3000);
        add_manual(&mut conn, a, "2026-02-05", -1000);
        add_manual(&mut conn, a, "2026-03-05", -500);

        // Window = February onward: January is out of `months`, but its +30.00
        // enters as carry-in so closing balances stay the true ledger balance.
        let reports =
            account_balance_reports_impl(&conn, Some("2026-02-01".into()), None).unwrap();
        let ra = reports.iter().find(|r| r.account_id == a).unwrap();
        assert_eq!(ra.months.len(), 2);
        assert_eq!(ra.months[0].month, "2026-02");
        assert_eq!(ra.months[0].closing_balance, 2000); // 3000 carry - 1000
        assert_eq!(ra.months[1].closing_balance, 1500);
        // inflow/outflow are window totals; balance is the real current balance.
        assert_eq!(ra.inflow, 0);
        assert_eq!(ra.outflow, 1500);
        assert_eq!(ra.balance, 1500);

        // `to` truncates the tail: balance is the ledger balance as of `to`.
        let reports = account_balance_reports_impl(
            &conn,
            Some("2026-02-01".into()),
            Some("2026-02-28".into()),
        )
        .unwrap();
        let ra = reports.iter().find(|r| r.account_id == a).unwrap();
        assert_eq!(ra.months.len(), 1);
        assert_eq!(ra.balance, 2000);

        // An empty window still reports the carry-in balance.
        let reports = account_balance_reports_impl(
            &conn,
            Some("2027-01-01".into()),
            Some("2027-12-31".into()),
        )
        .unwrap();
        let ra = reports.iter().find(|r| r.account_id == a).unwrap();
        assert!(ra.months.is_empty());
        assert_eq!(ra.balance, 1500);
        assert_eq!(ra.inflow, 0);
        assert_eq!(ra.outflow, 0);
    }

    #[test]
    fn check_all_reports_per_account() {
        let mut conn = open_in_memory().unwrap();
        let clean = seed_account(&mut conn);
        let drifted = accounts::create_impl(
            &mut conn,
            AccountFields { name: "Other".into(), kind: "checking".into(), currency: "AUD".into(), wallet_address: None },
        )
        .unwrap()
        .id;
        import_csv(&mut conn, clean, "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,90.00\n");
        import_csv(
            &mut conn,
            drifted,
            "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,90.00\n2026-06-02,B,-5.00,80.00\n",
        );

        let all = check_all_impl(&conn).unwrap();
        assert_eq!(all.len(), 2);
        let by_id: std::collections::HashMap<i64, &BalanceCheck> =
            all.iter().map(|c| (c.account_id, c)).collect();
        assert!(by_id[&clean].ok);
        assert!(!by_id[&drifted].ok);
    }

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn correction_category_id(conn: &Connection) -> Option<i64> {
        conn.query_row(
            "SELECT id FROM categories WHERE name = 'Correction' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .ok()
    }

    #[test]
    fn reconcile_clears_a_single_drift() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        import_csv(
            &mut conn,
            acct,
            "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,90.00\n2026-06-03,C,-5.00,80.00\n",
        );
        assert!(!check_impl(&conn, acct).unwrap().ok);

        let n = reconcile_impl(&mut conn, acct).unwrap();
        assert_eq!(n, 1);
        // The drift is gone, and the correction carries the missing amount.
        assert!(check_impl(&conn, acct).unwrap().ok);
        let corr = correction_category_id(&conn).unwrap();
        let (amount, date): (i64, String) = conn
            .query_row(
                "SELECT amount, date FROM transactions WHERE category_id = ?1",
                params![corr],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(amount, -500);
        assert_eq!(date, "2026-06-03");
    }

    #[test]
    fn reconcile_clears_every_segment() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        import_csv(
            &mut conn,
            acct,
            "Date,Payee,Amount,Balance\n\
             2026-06-01,A,-10.00,90.00\n\
             2026-06-02,B,-5.00,80.00\n\
             2026-06-03,C,-5.00,70.00\n",
        );
        assert_eq!(check_impl(&conn, acct).unwrap().discrepancies.len(), 2);

        let n = reconcile_impl(&mut conn, acct).unwrap();
        assert_eq!(n, 2);
        assert!(check_impl(&conn, acct).unwrap().ok);
    }

    #[test]
    fn reconcile_is_a_noop_when_already_balanced() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        import_csv(
            &mut conn,
            acct,
            "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,90.00\n2026-06-02,B,-5.00,85.00\n",
        );
        let n = reconcile_impl(&mut conn, acct).unwrap();
        assert_eq!(n, 0);
        // No correction category is conjured when there is nothing to fix.
        assert_eq!(correction_category_id(&conn), None);
    }

    #[test]
    fn reconcile_is_a_single_undo_step() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        import_csv(
            &mut conn,
            acct,
            "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,90.00\n2026-06-03,C,-5.00,80.00\n",
        );
        reconcile_impl(&mut conn, acct).unwrap();
        assert!(check_impl(&conn, acct).unwrap().ok);
        let corr = correction_category_id(&conn).unwrap();

        undo(&mut conn).unwrap();
        // The correction rows vanish in one undo, but the Correction category is
        // seeded infrastructure — it persists across the reconcile's undo.
        assert!(!check_impl(&conn, acct).unwrap().ok);
        assert!(correction_category_id(&conn).is_some());
        assert_eq!(
            count(
                &conn,
                &format!("SELECT COUNT(*) FROM transactions WHERE category_id = {corr}"),
            ),
            0,
        );
    }

    #[test]
    fn correction_category_cannot_be_edited_or_deleted() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        import_csv(
            &mut conn,
            acct,
            "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,90.00\n2026-06-03,C,-5.00,80.00\n",
        );
        reconcile_impl(&mut conn, acct).unwrap();
        let corr = correction_category_id(&conn).unwrap();

        assert!(categories::delete_impl(&mut conn, corr).is_err());
        assert!(categories::update_impl(
            &mut conn,
            corr,
            crate::models::CategoryFields {
                name: "Renamed".into(),
                kind: "expense".into(),
                group_id: None,
            },
        )
        .is_err());
    }

    #[test]
    fn newest_first_statement_reconciles_without_corrections() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // The bank lists newest-first, including the two 03-12 rows: in file
        // order the fee (later) precedes the purchase (earlier), the reverse of
        // chronological. If import didn't normalize direction, the balance walk
        // would see phantom drift on the shared date and reconcile would loop.
        let csv = "Date,Payee,Amount,Balance\n\
                   2025-03-12,Fee,-2.00,955.00\n\
                   2025-03-12,Purchase,-43.00,957.00\n\
                   2025-03-10,Deposit,1000.00,1000.00\n";
        import_csv(&mut conn, acct, csv);

        let check = check_impl(&conn, acct).unwrap();
        assert!(check.ok, "phantom discrepancies: {:?}", check.discrepancies);
        assert_eq!(check.reported_balance, Some(95500));
        // Nothing to fix, so reconcile is a no-op (no runaway corrections).
        assert_eq!(reconcile_impl(&mut conn, acct).unwrap(), 0);
    }

    #[test]
    fn reconcile_rolls_back_when_it_cant_fully_resolve() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // Two anchors share a date with a genuine gap between them, so dated
        // corrections can't sort between them — reconcile can't converge. It
        // must roll back and error, not commit non-settling corrections.
        let csv = "Date,Payee,Amount,Balance\n\
                   2025-03-12,X,-5.00,900.00\n\
                   2025-03-12,Y,-5.00,800.00\n\
                   2025-03-10,Open,1000.00,1000.00\n";
        import_csv(&mut conn, acct, csv);
        assert!(!check_impl(&conn, acct).unwrap().ok);

        let before = count(&conn, "SELECT COUNT(*) FROM transactions");
        assert!(reconcile_impl(&mut conn, acct).is_err());
        // Rolled back: nothing inserted, and no Correction category conjured.
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), before);
        assert_eq!(correction_category_id(&conn), None);
    }

    #[test]
    fn first_import_anchors_an_opening_balance() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // Balance after row A is 1000 but A is only -10, so the account started
        // at 1010 — the opening row must capture that.
        let csv = "Date,Payee,Amount,Balance\n\
                   2026-06-01,A,-10.00,1000.00\n\
                   2026-06-02,B,-5.00,995.00\n";
        import_csv(&mut conn, acct, csv);

        let check = check_impl(&conn, acct).unwrap();
        assert!(check.ok, "discrepancies: {:?}", check.discrepancies);
        assert_eq!(check.reported_balance, Some(99500));
        // The opening row holds the pre-statement balance (1010.00)...
        assert_eq!(
            count(&conn, "SELECT amount FROM transactions WHERE description = 'Opening Balance'"),
            101000,
        );
        // ...so the ledger now sums to the real balance on its own.
        assert_eq!(count(&conn, "SELECT COALESCE(SUM(amount), 0) FROM transactions"), 99500);
    }

    #[test]
    fn opening_balance_added_once_and_undone_with_its_import() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        import_csv(&mut conn, acct, "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,1000.00\n");
        let opening = "SELECT COUNT(*) FROM transactions WHERE description = 'Opening Balance'";
        assert_eq!(count(&conn, opening), 1);

        // A later import into the now-non-empty account adds no second opening.
        import_csv(&mut conn, acct, "Date,Payee,Amount,Balance\n2026-06-02,B,-5.00,995.00\n");
        assert_eq!(count(&conn, opening), 1);

        // Undo both imports: the opening row leaves with the first one.
        undo(&mut conn).unwrap();
        undo(&mut conn).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 0);
    }

    #[test]
    fn no_opening_balance_when_account_not_empty() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        add_manual(&mut conn, acct, "2026-05-01", -100);
        import_csv(&mut conn, acct, "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,1000.00\n");
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM transactions WHERE description = 'Opening Balance'"),
            0,
        );
    }

    #[test]
    fn earlier_import_repositions_and_regrounds_opening() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // First import anchors the opening at 2026-06-02 (pre-balance 990.00).
        import_csv(&mut conn, acct, "Date,Payee,Amount,Balance\n2026-06-02,B,-5.00,985.00\n");
        assert_eq!(opening_row(&conn, acct), ("2026-06-02".to_string(), 99000));

        // Importing an earlier statement moves the opening back to 2026-06-01 and
        // re-grounds it on that row's pre-balance (990 - (-10) = 1000).
        import_csv(&mut conn, acct, "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,990.00\n");
        assert_eq!(opening_row(&conn, acct), ("2026-06-01".to_string(), 100000));
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM transactions WHERE description = 'Opening Balance'"),
            1,
        );
        // The opening sorts first, so the walk still reconciles cleanly.
        let check = check_impl(&conn, acct).unwrap();
        assert!(check.ok, "discrepancies: {:?}", check.discrepancies);

        // Undo reverts the reposition back to where the first import left it.
        undo(&mut conn).unwrap();
        assert_eq!(opening_row(&conn, acct), ("2026-06-02".to_string(), 99000));
    }

    #[test]
    fn earlier_balance_less_import_shrinks_opening_keeping_balance() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // A grounded first import creates the opening at 100.00 on 2026-06-10.
        import_csv(&mut conn, acct, "Date,Payee,Amount,Balance\n2026-06-10,X,-20.00,80.00\n");
        assert_eq!(opening_row(&conn, acct), ("2026-06-10".to_string(), 10000));
        let total = |c: &Connection| count(c, "SELECT COALESCE(SUM(amount),0) FROM transactions");
        assert_eq!(total(&conn), 8000);

        // A balance-less earlier import has no anchor to re-ground on, so it's
        // absorbed into the opening: the opening moves to 2026-06-05 and shrinks
        // by the backdated -30, leaving the current balance unchanged.
        import_csv(&mut conn, acct, "Date,Payee,Amount\n2026-06-05,Y,-30.00\n");
        assert_eq!(opening_row(&conn, acct), ("2026-06-05".to_string(), 13000));
        assert_eq!(total(&conn), 8000);
    }

    #[test]
    fn import_grounds_the_eager_opening_balance() {
        let mut conn = open_in_memory().unwrap();
        // A real account already carries a zeroed opening (dated today).
        let acct = accounts::create_impl(
            &mut conn,
            AccountFields {
                name: "Real".into(),
                kind: "checking".into(),
                currency: "AUD".into(),
                wallet_address: None,
            },
        )
        .unwrap()
        .id;
        assert_eq!(opening_row(&conn, acct).1, 0);

        // A grounded import dated before today re-grounds that same opening row
        // (990 - (-10) = 1000.00) rather than adding a second one.
        import_csv(&mut conn, acct, "Date,Payee,Amount,Balance\n2026-06-01,A,-10.00,990.00\n");
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM transactions WHERE description = 'Opening Balance'"),
            1,
        );
        assert_eq!(opening_row(&conn, acct), ("2026-06-01".to_string(), 100000));
        let check = check_impl(&conn, acct).unwrap();
        assert!(check.ok, "discrepancies: {:?}", check.discrepancies);
    }
}
