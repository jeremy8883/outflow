//! Phone-captured payments — the server half of the Android Google Wallet
//! notification capture. The phone reads tap-to-pay notifications, queues them
//! offline, and POSTs batches here (`capture_transactions`).
//!
//! Each capture becomes a **pending-style row** (`is_pending = 1`): an early,
//! rich signal — merchant, exact timestamp, and who tapped — that rides the
//! existing pending/matching rails instead of a parallel path. When the bank's
//! posted import arrives it matches the capture (same account/amount, 0–3-day
//! window) and the posted row inherits the capture's category, `owner_id`, and
//! `captured_at` while the capture row is consumed — no double-count. If the
//! account also gets pending CSV/scraper imports, the next pending refresh
//! *absorbs* the capture the same way (exact date+amount match), so the two
//! feeds coexist.
//!
//! The flush can also run in the *other* order: a scrape lands the bank's
//! pending row first (the phone was offline, or the scrape ran between the tap
//! and the flush), and inserting the capture would sit a duplicate beside it
//! until the next refresh absorbs both. So a flush first tries to **merge**
//! each item into an existing uncaptured pending row — same account, identical
//! amount, dates within [`MERGE_DATE_WINDOW_DAYS`], and the descriptions
//! confirming it's the same purchase (one a prefix of the other, with the
//! [`MERGE_MIN_DESC_CHARS`] length guard). A merge just stamps the row with
//! the capture's owner, timestamp, and dedup hash; when the check can't
//! confirm, the old duplicate-then-absorbed behaviour is the safe fallback.
//!
//! Idempotency: the phone retries after network failures, so every item
//! carries a client-generated `capture_id` (derived from the notification).
//! It's stored in `transactions.import_hash` under a `capture:` namespace
//! (same column as CSV/wallet-sync dedup, distinct format) and re-sends are
//! skipped. Once a capture is consumed by a posted match its hash leaves the
//! DB, so a *very* late retry could re-insert a stale pending row — the
//! phone's queue flushes within seconds of connectivity, so this stays
//! theoretical; an eventual pending refresh would clear it anyway.
//!
//! **Debounce.** Wallet emits more than one notification per payment: the
//! amount shows immediately, then the merchant string settles a beat later as
//! a *fresh* notification (new key/post-time ⇒ a new `capture_id`), so the
//! idempotency check above can't catch it — both would land, a visible
//! duplicate. So a capture is also dropped when the account already carries a
//! capture (inserted OR merged, this batch or already in the DB) for the
//! *same amount* within [`DEBOUNCE_WINDOW_SECS`] of its `captured_at`. The
//! first one wins; later re-notifications of the same payment fold away. The
//! known, deliberate trade: two genuinely distinct purchases of the identical
//! amount on the same card inside that window collapse to one — the bank's
//! later posting is the source of truth either way, and tap-to-pay rarely
//! fires twice for the same cents in two minutes.
//!
//! Rules apply like import (against the merchant string); pending rows never
//! ground balances, so opening-balance maintenance is skipped. The whole batch
//! is ONE undoable command (`transaction.capture:N`).

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::commands::categorize;
use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::commands::transactions;
use crate::commands::validate;
use crate::dates::iso_to_days;
use crate::error::{AppError, AppResult};
use crate::models::Transaction;

/// One captured notification, as queued by the phone. Nested wire shape is
/// snake_case (like `TransactionFields`); see the Kotlin client.
#[derive(Debug, Clone, Deserialize)]
pub struct CaptureItem {
    /// Client-generated id for idempotent retries (derived from the Android
    /// notification key + post time). Dedup key, never displayed.
    pub capture_id: String,
    /// Signed minor units. Tap-to-pay is an outflow, so normally negative —
    /// but refunds notify too, so positive is allowed.
    pub amount: i64,
    /// Merchant string parsed from the notification.
    pub description: Option<String>,
    /// Local calendar date of the purchase (YYYY-MM-DD, device timezone) —
    /// what the pending match compares against the bank's dates.
    pub date: String,
    /// Full ISO 8601 timestamp of the notification.
    pub captured_at: String,
}

#[derive(Debug, Serialize)]
pub struct CaptureResult {
    pub inserted: usize,
    /// Items folded into an existing scraped pending row instead of inserted —
    /// the bank's pending export already listed the purchase.
    pub merged: usize,
    /// Items skipped because their `capture_id` is already in the ledger (a
    /// retry of a batch that partially reached us).
    pub duplicates: usize,
    /// Items dropped as a Wallet re-notification of a payment we already
    /// captured (same account + amount within [`DEBOUNCE_WINDOW_SECS`]) —
    /// distinct from `duplicates`, which is exact-`capture_id` retries.
    pub deduped: usize,
    /// Inserted (or merged) rows carrying no category. The phone raises a
    /// "needs a category" notification when this is non-zero.
    pub uncategorized: usize,
}

/// Namespaced dedup hash for a capture id.
fn capture_hash(capture_id: &str) -> String {
    format!("capture:{capture_id}")
}

/// Minimum length (in chars) of the *shorter* description before a prefix
/// match is trusted to mean "same purchase". The Wallet notification carries a
/// shorter merchant string than the bank's pending export ("SQ *BREWTOWN
/// COFFEE" vs "SQ *BREWTOWN COFFEE PTY SYDNEY"), so equality can't work — but
/// a bare prefix on a short string ("COLES") would happily conflate distinct
/// purchases, hence the guard. Too short to trust ⇒ no merge, and the
/// self-healing fallback (a duplicate pending row the next refresh absorbs)
/// applies.
const MERGE_MIN_DESC_CHARS: usize = 15;

/// How far apart the capture's device-local date and the bank pending row's
/// date may sit and still merge — absorbs a date-boundary tap (a late-night
/// purchase the bank records under the next day) and timezone skew, in either
/// direction.
const MERGE_DATE_WINDOW_DAYS: i64 = 1;

/// Two captures for the same account+amount whose `captured_at` sit within
/// this many seconds are the same payment — Wallet re-notifying as the
/// merchant string settles (see the module docs' Debounce note). Generous
/// enough to cover a slow correction, short enough that it won't swallow a
/// genuinely-later repeat purchase.
const DEBOUNCE_WINDOW_SECS: i64 = 120;

/// Epoch seconds for an ISO 8601 timestamp (offset-aware), via SQLite's
/// `strftime` — the same "SQLite is the clock" trick the crate uses elsewhere
/// to stay date-crate-free. `None` if the string doesn't parse (a malformed
/// `captured_at` simply doesn't participate in the debounce).
fn captured_epoch(conn: &Connection, iso: &str) -> Option<i64> {
    conn.query_row(
        "SELECT CAST(strftime('%s', ?1) AS INTEGER)",
        params![iso],
        |r| r.get::<_, Option<i64>>(0),
    )
    .ok()
    .flatten()
}

/// True when the two descriptions read as the same purchase: one is a
/// case-insensitive prefix of the other, and the shorter is long enough
/// ([`MERGE_MIN_DESC_CHARS`]) for that prefix to be meaningful.
fn descriptions_confirm_same_purchase(capture: &str, pending: &str) -> bool {
    let a = capture.trim().to_lowercase();
    let b = pending.trim().to_lowercase();
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    short.chars().count() >= MERGE_MIN_DESC_CHARS && long.starts_with(short.as_str())
}

/// Claim the pending row this capture merges into, if any: identical amount,
/// dated within [`MERGE_DATE_WINDOW_DAYS`], descriptions confirming the same
/// purchase. Closest date wins, ties broken by lowest id; the winner leaves
/// the pool so two items never merge into one row. The pool is pre-filtered to
/// uncaptured rows — a pending row represents one tap, so a second identical
/// purchase must not fold into an already-captured row.
fn take_merge_match(pool: &mut Vec<Transaction>, item: &CaptureItem) -> Option<Transaction> {
    let capture_desc = item.description.as_deref()?;
    let item_days = iso_to_days(&item.date)?;
    let best = pool
        .iter()
        .enumerate()
        .filter(|(_, t)| t.amount == item.amount)
        .filter_map(|(i, t)| {
            let diff = (iso_to_days(&t.date)? - item_days).abs();
            let same = diff <= MERGE_DATE_WINDOW_DAYS
                && t.description
                    .as_deref()
                    .is_some_and(|d| descriptions_confirm_same_purchase(capture_desc, d));
            same.then_some((i, diff, t.id))
        })
        .min_by_key(|&(_, diff, id)| (diff, id))
        .map(|(i, _, _)| i)?;
    Some(pool.swap_remove(best))
}

/// Insert a batch of phone captures as pending rows (one undoable command).
/// `owner_id` is the session user — whoever's phone captured it made the
/// purchase.
pub fn capture_impl(
    conn: &mut Connection,
    account_id: i64,
    owner_id: Option<i64>,
    items: &[CaptureItem],
) -> AppResult<CaptureResult> {
    let account_exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM accounts WHERE id = ?1)",
            params![account_id],
            |r| r.get(0),
        )?;
    if !account_exists {
        return Err(AppError::NotFound(format!("account {account_id}")));
    }

    let tx = conn.transaction()?;
    let rules = categorize::load_active_rules(&tx)?;
    let now = now_in(&tx)?;
    let base_id = next_id_in(&tx, "transactions")?;

    // Pending rows this batch may merge into instead of duplicating (see the
    // module docs) — only rows not already carrying a capture.
    let mut merge_pool: Vec<Transaction> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT {} FROM transactions
              WHERE account_id = ?1 AND is_pending = 1 AND captured_at IS NULL
              ORDER BY id",
            transactions::SELECT_COLS
        ))?;
        let pool = stmt
            .query_map(params![account_id], transactions::row_to_transaction)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        pool
    };

    // Payments this account already captured, as (amount, captured_at epoch
    // seconds) — the debounce pool. Includes rows captured *and* merged (both
    // carry `captured_at`); extended in-loop with this batch's own additions
    // so a correction in the same flush as its original still folds away.
    let mut recent_captures: Vec<(i64, i64)> = {
        let mut stmt = tx.prepare(
            "SELECT amount, CAST(strftime('%s', captured_at) AS INTEGER)
               FROM transactions
              WHERE account_id = ?1
                AND captured_at IS NOT NULL
                AND strftime('%s', captured_at) IS NOT NULL",
        )?;
        let pool = stmt
            .query_map(params![account_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        pool
    };

    let mut rows: Vec<Transaction> = Vec::with_capacity(items.len());
    let mut merged_rows: Vec<Transaction> = Vec::new();
    let mut merge_forward: Vec<Op> = Vec::new();
    let mut merge_inverse: Vec<Op> = Vec::new();
    let mut duplicates = 0usize;
    let mut deduped = 0usize;
    for item in items {
        if item.capture_id.trim().is_empty() {
            return Err(AppError::Invalid("capture_id is required".into()));
        }
        if item.amount == 0 {
            return Err(AppError::Invalid("amount cannot be zero".into()));
        }
        if !validate::is_iso_date(&item.date) {
            return Err(AppError::Invalid(format!(
                "invalid date (expected YYYY-MM-DD): {}",
                item.date
            )));
        }
        let hash = capture_hash(&item.capture_id);
        // Idempotent retry: this capture already landed (and batches are
        // small, so a per-item lookup is fine).
        let seen: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions WHERE import_hash = ?1)",
            params![hash],
            |r| r.get(0),
        )?;
        if seen {
            duplicates += 1;
            continue;
        }
        let item_epoch = captured_epoch(&tx, &item.captured_at);
        // The bank's scraped pending export already lists this purchase (the
        // scrape ran between the tap and this flush) — stamp its row with the
        // capture's owner, timestamp, and (for retry idempotency) hash instead
        // of inserting a duplicate. Bank-supplied fields and the category stay.
        // Expressed as delete + recreate under the same id so the existing Op
        // vocabulary covers fields `TransactionFields` deliberately omits
        // (captured_at, import_hash).
        if let Some(row) = take_merge_match(&mut merge_pool, item) {
            let merged = Transaction {
                owner_id: owner_id.or(row.owner_id),
                captured_at: Some(item.captured_at.clone()),
                import_hash: Some(hash),
                updated_at: now.clone(),
                ..row.clone()
            };
            merge_forward.push(Op::DeleteTransaction { id: row.id });
            merge_forward.push(Op::CreateTransaction { row: merged.clone() });
            merge_inverse.push(Op::DeleteTransaction { id: row.id });
            merge_inverse.push(Op::CreateTransaction { row });
            if let Some(epoch) = item_epoch {
                recent_captures.push((item.amount, epoch));
            }
            merged_rows.push(merged);
            continue;
        }
        // Wallet re-notified a payment we already captured this account for
        // (same amount, within the debounce window) — the merchant string
        // settling a moment after the amount. Drop the re-notification.
        if let Some(epoch) = item_epoch {
            let is_renotification = recent_captures
                .iter()
                .any(|&(amt, e)| amt == item.amount && (epoch - e).abs() <= DEBOUNCE_WINDOW_SECS);
            if is_renotification {
                deduped += 1;
                continue;
            }
            recent_captures.push((item.amount, epoch));
        }
        rows.push(Transaction {
            id: base_id + rows.len() as i64,
            date: item.date.clone(),
            amount: item.amount,
            account_id,
            // Same rule evaluation as CSV import, against the merchant string.
            category_id: categorize::match_category(
                &rules,
                item.description.as_deref(),
                item.amount,
            ),
            description: item.description.clone(),
            notes: None,
            created_at: now.clone(),
            updated_at: now.clone(),
            import_batch_id: None,
            import_hash: Some(hash),
            balance: None,
            statement_date: None,
            is_pending: true,
            owner_id,
            captured_at: Some(item.captured_at.clone()),
        });
    }

    if rows.is_empty() && merged_rows.is_empty() {
        // Nothing new (all retried duplicates, or an empty batch) — don't log
        // an empty command.
        return Ok(CaptureResult { inserted: 0, merged: 0, duplicates, deduped, uncategorized: 0 });
    }
    // A merged row still needing a category counts too — the user has to
    // categorise it either way.
    let uncategorized = rows
        .iter()
        .chain(merged_rows.iter())
        .filter(|r| r.category_id.is_none())
        .count();

    let mut forward: Vec<Op> = rows
        .iter()
        .map(|r| Op::CreateTransaction { row: r.clone() })
        .collect();
    forward.extend(merge_forward);
    let mut inverse: Vec<Op> = rows
        .iter()
        .rev()
        .map(|r| Op::DeleteTransaction { id: r.id })
        .collect();
    inverse.extend(merge_inverse);
    // Count appended so undo/redo can read "Capture N payments".
    let count = rows.len() + merged_rows.len();
    apply_in_tx(&tx, &format!("transaction.capture:{count}"), &forward, &inverse)?;
    tx.commit()?;

    Ok(CaptureResult {
        inserted: rows.len(),
        merged: merged_rows.len(),
        duplicates,
        deduped,
        uncategorized,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::import;
    use crate::commands::log::undo;
    use crate::db::open_in_memory;

    fn seed_account(conn: &Connection) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES ('Card', 'checking', 'AUD', datetime('now'))",
            [],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn seed_user(conn: &Connection) -> i64 {
        crate::commands::users::create_impl(conn, "jeremy", None, "password123")
            .unwrap()
            .id
    }

    fn item(id: &str, amount: i64, date: &str) -> CaptureItem {
        CaptureItem {
            capture_id: id.into(),
            amount,
            description: Some("COLES 1234".into()),
            date: date.into(),
            captured_at: format!("{date}T14:32:05+10:00"),
        }
    }

    #[test]
    fn captures_land_as_attributed_pending_rows() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        let user = seed_user(&conn);

        let r = capture_impl(
            &mut conn,
            acct,
            Some(user),
            &[item("n1", -1240, "2026-07-09")],
        )
        .unwrap();
        assert_eq!((r.inserted, r.duplicates), (1, 0));
        // No rules in this DB, so the capture lands uncategorised.
        assert_eq!(r.uncategorized, 1);

        let (pending, owner, cap, hash): (bool, Option<i64>, Option<String>, String) = conn
            .query_row(
                "SELECT is_pending, owner_id, captured_at, import_hash FROM transactions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert!(pending);
        assert_eq!(owner, Some(user));
        assert_eq!(cap.as_deref(), Some("2026-07-09T14:32:05+10:00"));
        assert_eq!(hash, "capture:n1");

        // One undo removes the batch.
        undo(&mut conn).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn rule_matched_captures_are_not_counted_uncategorized() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        conn.execute(
            "INSERT INTO categories (name, kind, created_at) VALUES ('Groceries', 'expense', datetime('now'))",
            [],
        )
        .unwrap();
        let cat = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO rules (name, category_id, tree, enabled, position) VALUES ('coles', ?1, ?2, 1, 0)",
            params![
                cat,
                r#"{"type":"comparison","field":"description","op":"contains","value":"COLES"}"#
            ],
        )
        .unwrap();

        let r = capture_impl(
            &mut conn,
            acct,
            None,
            &[
                item("n1", -1240, "2026-07-09"), // description "COLES 1234" — matches
                CaptureItem { description: Some("MYSTERY SHOP".into()), ..item("n2", -900, "2026-07-09") },
            ],
        )
        .unwrap();
        assert_eq!((r.inserted, r.uncategorized), (2, 1));
    }

    #[test]
    fn retries_are_idempotent() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);

        let batch = [item("n1", -1240, "2026-07-09"), item("n2", -500, "2026-07-09")];
        let first = capture_impl(&mut conn, acct, None, &batch).unwrap();
        assert_eq!((first.inserted, first.duplicates), (2, 0));

        // Full retry: nothing inserted, nothing logged (undo state unchanged).
        let retry = capture_impl(&mut conn, acct, None, &batch).unwrap();
        assert_eq!((retry.inserted, retry.duplicates), (0, 2));
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2);
        let commands: i64 = conn
            .query_row("SELECT COUNT(*) FROM command_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(commands, 1);

        // Partial retry inserts only the new item.
        let partial = capture_impl(
            &mut conn,
            acct,
            None,
            &[item("n2", -500, "2026-07-09"), item("n3", -900, "2026-07-10")],
        )
        .unwrap();
        assert_eq!((partial.inserted, partial.duplicates), (1, 1));
    }

    #[test]
    fn validation_rejects_bad_items_and_unknown_accounts() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        assert!(matches!(
            capture_impl(&mut conn, 999, None, &[item("n1", -1, "2026-07-09")]).unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(capture_impl(&mut conn, acct, None, &[item("n1", 0, "2026-07-09")]).is_err());
        assert!(capture_impl(&mut conn, acct, None, &[item("n1", -1, "9/7/2026")]).is_err());
        assert!(capture_impl(&mut conn, acct, None, &[item("  ", -1, "2026-07-09")]).is_err());
    }

    /// Land a scraped pending export (the bank's pending rows) to merge against.
    fn seed_scraped_pending(conn: &mut Connection, acct: i64, csv: &str) {
        import::commit_impl(
            conn,
            acct,
            "pending.csv".into(),
            csv.into(),
            "YYYY-MM-DD".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();
    }

    #[test]
    fn capture_merges_into_a_matching_scraped_pending_row() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        let user = seed_user(&conn);
        seed_scraped_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-07-09,SQ *BREWTOWN COFFEE PTY SYDNEY,-4.00\n",
        );

        // The Wallet notification carries a shorter (and differently-cased)
        // merchant string — a confirming prefix, so the flush merges.
        let r = capture_impl(
            &mut conn,
            acct,
            Some(user),
            &[CaptureItem {
                description: Some("SQ *Brewtown Coffee".into()),
                ..item("n1", -400, "2026-07-09")
            }],
        )
        .unwrap();
        assert_eq!((r.inserted, r.merged, r.duplicates), (0, 1, 0));
        // The merged row still needs a category, so the phone gets told.
        assert_eq!(r.uncategorized, 1);

        // One pending row: the bank's fields intact, the capture's metadata on.
        let (n, desc, owner, cap, hash): (i64, String, Option<i64>, Option<String>, Option<String>) =
            conn.query_row(
                "SELECT COUNT(*), description, owner_id, captured_at, import_hash FROM transactions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(desc, "SQ *BREWTOWN COFFEE PTY SYDNEY");
        assert_eq!(owner, Some(user));
        assert_eq!(cap.as_deref(), Some("2026-07-09T14:32:05+10:00"));
        assert_eq!(hash.as_deref(), Some("capture:n1"));

        // Undo restores the plain scraped row (the pending import stays).
        undo(&mut conn).unwrap();
        let (n, owner, cap): (i64, Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT COUNT(*), owner_id, captured_at FROM transactions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(owner, None);
        assert_eq!(cap, None);
    }

    #[test]
    fn capture_merge_is_idempotent_on_retry() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        seed_scraped_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-07-09,SQ *BREWTOWN COFFEE PTY SYDNEY,-4.00\n",
        );
        let batch = [CaptureItem {
            description: Some("SQ *BREWTOWN COFFEE".into()),
            ..item("n1", -400, "2026-07-09")
        }];
        let first = capture_impl(&mut conn, acct, None, &batch).unwrap();
        assert_eq!((first.merged, first.duplicates), (1, 0));

        // The merged row carries the capture hash, so the retry is a no-op.
        let retry = capture_impl(&mut conn, acct, None, &batch).unwrap();
        assert_eq!((retry.inserted, retry.merged, retry.duplicates), (0, 0, 1));
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn capture_merge_requires_a_long_confirming_prefix() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        seed_scraped_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-07-09,COLES 1234 SYDNEY AU,-12.40\n2026-07-09,NON MATCHING MERCHANT NAME,-9.00\n",
        );

        // "COLES 1234" is a prefix, but too short to trust; the second item's
        // description is long enough but no prefix at all. Both insert.
        let r = capture_impl(
            &mut conn,
            acct,
            None,
            &[
                item("n1", -1240, "2026-07-09"), // description "COLES 1234"
                CaptureItem {
                    description: Some("SOME OTHER LONG MERCHANT".into()),
                    ..item("n2", -900, "2026-07-09")
                },
            ],
        )
        .unwrap();
        assert_eq!((r.inserted, r.merged), (2, 0));
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 4);
    }

    #[test]
    fn capture_merge_skips_already_captured_rows() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        seed_scraped_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-07-09,SQ *BREWTOWN COFFEE PTY SYDNEY,-4.00\n",
        );

        // Two identical taps (same amount, date, merchant — a genuine repeat
        // purchase), spaced past the debounce window so they read as distinct
        // payments. Only one can be the scraped row; the other must insert,
        // not fold into the already-captured row.
        let mk = |id: &str, captured_at: &str| CaptureItem {
            description: Some("SQ *BREWTOWN COFFEE".into()),
            captured_at: captured_at.into(),
            ..item(id, -400, "2026-07-09")
        };
        let r = capture_impl(
            &mut conn,
            acct,
            None,
            &[
                mk("n1", "2026-07-09T14:32:05+10:00"),
                mk("n2", "2026-07-09T16:00:00+10:00"),
            ],
        )
        .unwrap();
        assert_eq!((r.inserted, r.merged, r.deduped), (1, 1, 0));
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn capture_merge_tolerates_one_day_of_date_skew() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        // The bank recorded the late-night tap under the next day; a second
        // pending row sits two days out — outside the window.
        seed_scraped_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-07-10,SQ *BREWTOWN COFFEE PTY SYDNEY,-4.00\n2026-07-11,SQ *BREWTOWN COFFEE PTY SYDNEY,-3.00\n",
        );

        let mk = |id: &str, amount: i64| CaptureItem {
            description: Some("SQ *BREWTOWN COFFEE".into()),
            ..item(id, amount, "2026-07-09")
        };
        let r = capture_impl(&mut conn, acct, None, &[mk("n1", -400), mk("n2", -300)]).unwrap();
        assert_eq!((r.inserted, r.merged), (1, 1));
    }

    #[test]
    fn posted_import_consumes_the_capture_and_inherits_its_metadata() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        let user = seed_user(&conn);

        // Tap on the 9th, captured with time-of-day + owner...
        capture_impl(&mut conn, acct, Some(user), &[item("n1", -400, "2026-07-09")]).unwrap();

        // ...the bank posts it (re-dated) on the 11th.
        let csv = "Date,Payee,Amount\n2026-07-11,COLES,-4.00\n";
        import::commit_impl(
            &mut conn,
            acct,
            "bank.csv".into(),
            csv.into(),
            "YYYY-MM-DD".into(),
            None,
            None,
            false,
            None,
        )
        .unwrap();

        // The capture row is consumed; the posted row keeps the purchase date,
        // the owner, and the capture timestamp.
        let (count, pending): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(is_pending), 0) FROM transactions WHERE amount = -400",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((count, pending), (1, 0));
        let (date, owner, cap, stmt): (String, Option<i64>, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT date, owner_id, captured_at, statement_date FROM transactions WHERE amount = -400",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(date, "2026-07-09");
        assert_eq!(owner, Some(user));
        assert_eq!(cap.as_deref(), Some("2026-07-09T14:32:05+10:00"));
        assert_eq!(stmt.as_deref(), Some("2026-07-11"));
    }

    #[test]
    fn pending_refresh_absorbs_the_capture() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        let user = seed_user(&conn);
        capture_impl(&mut conn, acct, Some(user), &[item("n1", -400, "2026-07-09")]).unwrap();

        // The scraper's pending export lists the same purchase (same date +
        // amount). The 100% replace absorbs the capture: one pending row
        // remains, still attributed and still carrying the timestamp.
        let csv = "Date,Payee,Amount\n2026-07-09,Coles,-4.00\n";
        import::commit_impl(
            &mut conn,
            acct,
            "pending.csv".into(),
            csv.into(),
            "YYYY-MM-DD".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let (owner, cap): (Option<i64>, Option<String>) = conn
            .query_row("SELECT owner_id, captured_at FROM transactions", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(owner, Some(user));
        assert_eq!(cap.as_deref(), Some("2026-07-09T14:32:05+10:00"));
    }

    /// Build a capture with an explicit amount, description and timestamp —
    /// for the debounce tests, which turn on the `captured_at` spacing.
    fn renote(id: &str, amount: i64, desc: &str, captured_at: &str) -> CaptureItem {
        CaptureItem {
            capture_id: id.into(),
            amount,
            description: Some(desc.into()),
            date: "2026-07-09".into(),
            captured_at: captured_at.into(),
        }
    }

    #[test]
    fn debounce_drops_a_wallet_renotification_within_the_window() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        let user = seed_user(&conn);

        // Wallet shows the amount first as a bare string, then re-notifies 20s
        // later (a fresh notification, so a new capture_id) with the merchant
        // settled. Same amount ⇒ the second folds away.
        let r = capture_impl(
            &mut conn,
            acct,
            Some(user),
            &[
                renote("k:1000", -1850, "Payment", "2026-07-09T14:32:05+10:00"),
                renote("k:21000", -1850, "THE COFFEE CLUB", "2026-07-09T14:32:25+10:00"),
            ],
        )
        .unwrap();
        assert_eq!((r.inserted, r.merged, r.deduped), (1, 0, 1));

        // Exactly one row survived — the first-seen capture.
        let (n, desc): (i64, String) = conn
            .query_row("SELECT COUNT(*), description FROM transactions", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(desc, "Payment");
    }

    #[test]
    fn debounce_spans_separate_flushes() {
        // The correction usually arrives *after* the first capture already
        // flushed and cleared the phone queue — so the debounce must see the
        // row already in the DB, not just in-batch.
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);

        let first = capture_impl(
            &mut conn,
            acct,
            None,
            &[renote("k:1000", -1850, "Payment", "2026-07-09T14:32:05+10:00")],
        )
        .unwrap();
        assert_eq!(first.inserted, 1);

        let second = capture_impl(
            &mut conn,
            acct,
            None,
            &[renote("k:21000", -1850, "THE COFFEE CLUB", "2026-07-09T14:32:25+10:00")],
        )
        .unwrap();
        assert_eq!((second.inserted, second.deduped), (0, 1));

        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn debounce_leaves_distinct_purchases_outside_the_window_alone() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);

        // Same amount, but minutes apart — two real purchases, both kept.
        let r = capture_impl(
            &mut conn,
            acct,
            None,
            &[
                renote("k:1", -1850, "THE COFFEE CLUB", "2026-07-09T08:00:00+10:00"),
                renote("k:2", -1850, "THE COFFEE CLUB", "2026-07-09T08:05:00+10:00"),
            ],
        )
        .unwrap();
        assert_eq!((r.inserted, r.deduped), (2, 0));
    }

    #[test]
    fn debounce_drops_a_renotification_of_a_merged_capture() {
        // The first capture merged into a scraped pending row (so it's not an
        // inserted row); the re-notification must still be recognised as a
        // duplicate of it, not inserted beside it.
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&conn);
        seed_scraped_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-07-09,SQ *BREWTOWN COFFEE PTY SYDNEY,-4.00\n",
        );

        let r = capture_impl(
            &mut conn,
            acct,
            None,
            &[
                renote("k:1000", -400, "SQ *BREWTOWN COFFEE", "2026-07-09T14:32:05+10:00"),
                renote("k:21000", -400, "Payment", "2026-07-09T14:32:25+10:00"),
            ],
        )
        .unwrap();
        assert_eq!((r.inserted, r.merged, r.deduped), (0, 1, 1));

        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }
}
