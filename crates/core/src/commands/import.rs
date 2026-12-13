//! CSV / QIF import: a read-only `preview` that classifies each row as
//! New / Duplicate / Error, and a `commit` that inserts the New (and approved)
//! rows as a single undoable command. Parsing + hashing live in Rust (see
//! [`crate::commands::import_parse`]) so preview and commit always agree.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

use crate::commands::import_parse::{
    detect_date_format, detect_format, fnv1a_hex, parse_date, parse_file, row_base_key, row_hash,
    DateFmt,
};
use crate::commands::categorize;
use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::commands::seed;
use crate::commands::transactions;
use crate::commands::validate;
use crate::dates::iso_to_days;
use crate::error::AppResult;
use crate::models::{Category, ImportBatch, Transaction, TransactionFields};

fn row_to_import_batch(r: &Row) -> rusqlite::Result<ImportBatch> {
    Ok(ImportBatch {
        id: r.get(0)?,
        account_id: r.get(1)?,
        filename: r.get(2)?,
        file_hash: r.get(3)?,
        format: r.get(4)?,
        date_format: r.get(5)?,
        row_count: r.get(6)?,
        imported_count: r.get(7)?,
        created_at: r.get(8)?,
    })
}

/// Every import batch belonging to an account. Used to cascade-delete them when
/// the account is removed — `import_batches.account_id` is `ON DELETE RESTRICT`,
/// so they'd otherwise block the delete.
pub fn batches_for_account_in_tx(
    conn: &Connection,
    account_id: i64,
) -> AppResult<Vec<ImportBatch>> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id, filename, file_hash, format, date_format,
                row_count, imported_count, created_at
           FROM import_batches WHERE account_id = ?1 ORDER BY id",
    )?;
    let rows = stmt.query_map(params![account_id], row_to_import_batch)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowStatus {
    New,
    Duplicate,
    /// A genuine problem (unparseable amount, unrecognized date). Blocks import.
    Error,
    /// A clean row carrying nothing to import (e.g. a zero-amount balance-forward
    /// line). Silently excluded from the import; never an error, never blocks.
    Skipped,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviewRow {
    pub line_no: usize,
    /// ISO date if parseable under the applied format, else `None`.
    pub date: Option<String>,
    pub date_raw: String,
    pub amount: i64,
    pub description: Option<String>,
    pub notes: Option<String>,
    pub balance: Option<i64>,
    pub import_hash: Option<String>,
    pub status: RowStatus,
    pub error: Option<String>,
    /// Category this row would get on commit: the matched pending twin's
    /// category when it has one (carrying the user's choice across a pending
    /// refresh or the row's clearing), else what an auto-categorisation rule
    /// assigns. Only set for `New` rows. Surfaced read-only in the preview.
    pub suggested_category_id: Option<i64>,
    /// Pending twin this `New` row matched: same account and amount, a similar
    /// description ([`descriptions_similar`]), dated up to
    /// [`PENDING_MATCH_WINDOW_DAYS`] before this row (the bank re-dates a
    /// transaction to its cleared date when it posts). On commit the inserted
    /// row adopts `pending_date` as its display date (keeping the file's date in
    /// `statement_date`) and the pending row is consumed.
    pub pending_txn_id: Option<i64>,
    /// The matched pending row's date — when the transaction was actually made.
    pub pending_date: Option<String>,
    /// The matched twin's owner, carried onto the committed row exactly like
    /// the category: set on a posted match *and* on a pending refresh, so an
    /// attribution (e.g. from a Wallet notification capture) survives both the
    /// refresh cycle and the row's eventual clearing.
    pub pending_owner_id: Option<i64>,
    /// The matched twin's capture timestamp (Wallet capture), carried the same
    /// way as the owner.
    pub pending_captured_at: Option<String>,
    /// The matched twin's notes, carried the same way — a note typed on a
    /// pending row (they're editable in the grid) survives the refresh cycle
    /// and the row's eventual clearing. Wins over the file's own notes column
    /// when both are present (the twin's note is the user's).
    pub pending_notes: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportPreview {
    pub account_id: i64,
    pub filename: String,
    pub file_hash: String,
    pub format: String,
    /// Date format actually applied (a `DateFmt` label, e.g. `"DD/MM/YYYY"`).
    pub date_format: String,
    /// Format auto-detected from the sheet, or `None` if ambiguous/undetectable.
    pub date_format_detected: Option<String>,
    pub date_format_ambiguous: bool,
    /// The format used for this account's previous import, if any.
    pub previous_date_format: Option<String>,
    pub rows: Vec<PreviewRow>,
    pub new_count: usize,
    pub duplicate_count: usize,
    pub error_count: usize,
    /// Rows ignored as having nothing to import (currently: zero-amount lines).
    pub skipped_count: usize,
    /// Whether the file carries a balance column at all. The frontend hides the
    /// liability-balance control when there's nothing to negate.
    pub has_balance_column: bool,
    /// What auto-detection concluded from the raw balances: `true` when the file
    /// uses the "amount owed" convention (a debit *raises* the balance), so its
    /// balance column runs opposite to ours and should be negated.
    pub liability_balance_detected: bool,
    /// The convention actually applied to this preview — the caller's override if
    /// one was given, else `liability_balance_detected`. When `true`, every row's
    /// balance (and the synthesized opening) is negated into our sign convention.
    pub liability_balance: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportResult {
    /// `None` when nothing was imported (all duplicate/error) — no command is
    /// written in that case, so there is nothing to undo.
    pub batch_id: Option<i64>,
    pub imported_count: usize,
    pub duplicate_count: usize,
    pub error_count: usize,
}

const DEFAULT_DATE_FMT: DateFmt = DateFmt::Dmy;

/// How many days before its cleared date a pending row may sit and still be
/// recognised as the same transaction. Banks post a pending transaction under
/// its *cleared* date, typically 0–3 days after the purchase — 5 covers a
/// weekend-straddling clear (seen in the wild at 5 days).
const PENDING_MATCH_WINDOW_DAYS: i64 = 5;

/// Minimum description similarity (normalised Levenshtein) for a posted row to
/// claim a pending twin. The wider clearing window makes an amount-only match
/// too loose — a repeat purchase of the same amount could steal a lingering
/// pending row's date and category — so the descriptions must also agree.
/// Containment short-circuits as similar: the pending-side description is
/// often a truncation of the posted one (and a Wallet capture's merchant
/// string a truncation of both).
const PENDING_MATCH_MIN_SIMILARITY: f64 = 0.8;

/// Lowercase and collapse whitespace, so casing/spacing churn between the
/// pending and posted exports doesn't read as dissimilarity.
fn normalize_description(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Longest description prefix [`descriptions_similar`] feeds to Levenshtein.
const MAX_SIMILARITY_CHARS: usize = 256;

/// Classic two-row Levenshtein over chars (descriptions are short).
fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            curr[j + 1] = sub.min(prev[j + 1] + 1).min(curr[j] + 1);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Whether two descriptions plausibly name the same transaction: one contains
/// the other (after normalising), or they sit within
/// [`PENDING_MATCH_MIN_SIMILARITY`] by Levenshtein. A missing/empty side is
/// similar by definition — with nothing to compare, the amount+date heuristic
/// stands alone, as it always did.
fn descriptions_similar(a: Option<&str>, b: Option<&str>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return true;
    };
    let (a, b) = (normalize_description(a), normalize_description(b));
    if a.is_empty() || b.is_empty() {
        return true;
    }
    if a.contains(&b) || b.contains(&a) {
        return true;
    }
    // Levenshtein is O(len_a × len_b) and runs under the DB lock, so bound it:
    // real bank descriptions are far shorter than this, and comparing just the
    // prefixes keeps a pathological megabyte-long description from freezing
    // the app.
    let prefix = |s: &str| s.chars().take(MAX_SIMILARITY_CHARS).collect::<Vec<char>>();
    let (a, b) = (prefix(&a), prefix(&b));
    let dist = levenshtein(&a, &b);
    let max_len = a.len().max(b.len());
    1.0 - dist as f64 / max_len as f64 >= PENDING_MATCH_MIN_SIMILARITY
}

/// One of the account's pending rows, a candidate twin for a file row.
struct PendingCandidate {
    id: i64,
    date: String,
    days: i64,
    amount: i64,
    /// Compared against the file row's description on a posted match — see
    /// [`descriptions_similar`].
    description: Option<String>,
    /// Carried onto the matching file row (user categorisation of a pending row
    /// must survive both a pending refresh and the row's eventual clearing).
    category_id: Option<i64>,
    /// Carried the same way — attribution set on a pending row (e.g. by a
    /// Wallet capture) survives refresh and clearing.
    owner_id: Option<i64>,
    /// Carried the same way — a Wallet capture's timestamp survives refresh
    /// and clearing.
    captured_at: Option<String>,
    /// Carried the same way — notes typed on a pending row survive refresh
    /// and clearing.
    notes: Option<String>,
}

/// The account's pending rows, ready for matching. Rows whose date won't parse
/// (shouldn't happen — pending rows come from an import) are skipped.
fn pending_candidates(conn: &Connection, account_id: i64) -> AppResult<Vec<PendingCandidate>> {
    let mut stmt = conn.prepare(
        "SELECT id, date, amount, description, category_id, owner_id, captured_at, notes
         FROM transactions
         WHERE account_id = ?1 AND is_pending = 1 ORDER BY id",
    )?;
    let rows = stmt.query_map(params![account_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?,
            r.get::<_, Option<i64>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut pool = Vec::new();
    for row in rows {
        let (id, date, amount, description, category_id, owner_id, captured_at, notes) = row?;
        if let Some(days) = iso_to_days(&date) {
            pool.push(PendingCandidate {
                id,
                date,
                days,
                amount,
                description,
                category_id,
                owner_id,
                captured_at,
                notes,
            });
        }
    }
    Ok(pool)
}

/// Claim the pending row that best matches a file row: identical amount, dated
/// 0–`window` days *before* the row's date, and a similar description
/// (`description = None` skips that check — the pending-refresh path, which
/// already matches on exact date). Of several candidates the latest-dated
/// (closest) wins, ties broken by lowest id. The winner is removed from the
/// pool so one pending row never backs two file rows.
fn take_pending_match(
    pool: &mut Vec<PendingCandidate>,
    amount: i64,
    row_date: &str,
    window: i64,
    description: Option<&str>,
) -> Option<PendingCandidate> {
    let row_days = iso_to_days(row_date)?;
    let best = pool
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            p.amount == amount
                && (0..=window).contains(&(row_days - p.days))
                && descriptions_similar(description, p.description.as_deref())
        })
        .max_by_key(|(_, p)| (p.days, std::cmp::Reverse(p.id)))
        .map(|(i, _)| i)?;
    Some(pool.swap_remove(best))
}

/// Existing per-hash counts for one account, so re-uploads dedup by bucket.
/// Only *posted* rows count: pending rows are ephemeral (replaced wholesale on
/// each pending import), so they must never dedup-block a later real import of
/// the same transaction once it posts.
fn existing_hash_counts(conn: &Connection, account_id: i64) -> AppResult<HashMap<String, i64>> {
    let mut stmt = conn.prepare(
        "SELECT import_hash, COUNT(*) FROM transactions
         WHERE account_id = ?1 AND import_hash IS NOT NULL AND is_pending = 0
         GROUP BY import_hash",
    )?;
    let rows = stmt.query_map(params![account_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut map = HashMap::new();
    for row in rows {
        let (h, c) = row?;
        map.insert(h, c);
    }
    Ok(map)
}

/// The date format used for this account's most recent import, falling back to
/// the most recent import across all accounts.
fn previous_date_format(conn: &Connection, account_id: i64) -> AppResult<Option<String>> {
    let by_account: Option<String> = conn
        .query_row(
            "SELECT date_format FROM import_batches WHERE account_id = ?1 ORDER BY id DESC LIMIT 1",
            params![account_id],
            |r| r.get(0),
        )
        .ok();
    if by_account.is_some() {
        return Ok(by_account);
    }
    Ok(conn
        .query_row(
            "SELECT date_format FROM import_batches ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .ok())
}

/// Does the file's balance column run in the "amount owed" (liability)
/// convention, where a debit *raises* the balance? Walk the rows in date order
/// and look at how the balance moves across each adjacent pair: normally a row's
/// balance equals the previous one plus its amount (`delta == amount`); in the
/// inverted convention it's minus (`delta == -amount`). We tally exact matches
/// each way and take the majority. Crucially this is exact, so a *drifting*
/// statement (where the balance jumps by more than the recorded amount) matches
/// neither and abstains — it never gets mistaken for a liability. Ties, same-day
/// rows that don't chain, and balance-less files fall back to `false` (normal).
fn detect_liability_balance(rows: &[PreviewRow]) -> bool {
    let mut chrono: Vec<&PreviewRow> = rows
        .iter()
        .filter(|r| r.status != RowStatus::Error && r.date.is_some() && r.balance.is_some())
        .collect();
    chrono.sort_by(|a, b| a.date.cmp(&b.date));
    let (mut normal, mut inverted) = (0i32, 0i32);
    for pair in chrono.windows(2) {
        let (Some(prev), Some(cur)) = (pair[0].balance, pair[1].balance) else {
            continue;
        };
        let amount = pair[1].amount;
        if amount == 0 {
            continue;
        }
        let delta = cur - prev;
        if delta == amount {
            normal += 1;
        } else if delta == -amount {
            inverted += 1;
        }
    }
    inverted > normal
}

/// Parse + classify a file without mutating anything. Shared by preview and
/// commit so both produce identical hashes/classifications.
pub fn preview_impl(
    conn: &Connection,
    account_id: i64,
    filename: String,
    content: String,
    date_format: Option<String>,
    liability_balance: Option<bool>,
    is_pending: bool,
    format_type: Option<String>,
) -> AppResult<ImportPreview> {
    // `format_type` selects a named layout; the default (None / "bank") keeps the
    // historical behaviour of choosing CSV vs QIF purely from the filename.
    let format = match format_type.as_deref() {
        Some("australian-super") => "australian-super".to_string(),
        _ => detect_format(&filename),
    };
    let file_hash = fnv1a_hex(&content);
    // Amounts are parsed at the account currency's minor-unit scale: 2 decimals
    // for fiat, 8 (satoshi-style) for crypto accounts. Existing fiat accounts
    // keep decimals = 2, so pre-existing dedup hashes stay stable. An unknown
    // account falls back to 2 rather than erroring — preview historically
    // never read the account, and file-shape errors should surface first.
    let currency: Option<String> = conn
        .query_row(
            "SELECT currency FROM accounts WHERE id = ?1",
            [account_id],
            |r| r.get(0),
        )
        .optional()?;
    let decimals =
        crate::commands::exchange_rates::decimals_for(currency.as_deref().unwrap_or(""));
    let raw_rows = parse_file(&content, &format, decimals)?;
    let has_balance_column = raw_rows.iter().any(|r| r.balance.is_some());

    let date_strs: Vec<&str> = raw_rows.iter().map(|r| r.date_raw.as_str()).collect();
    let (detected, ambiguous) = detect_date_format(&date_strs);
    let previous = previous_date_format(conn, account_id)?;

    let applied: DateFmt = match &date_format {
        Some(s) => DateFmt::from_label(s)?,
        None => {
            if let (Some(d), false) = (detected, ambiguous) {
                d
            } else if let Some(p) = &previous {
                DateFmt::from_label(p).unwrap_or(DEFAULT_DATE_FMT)
            } else {
                DEFAULT_DATE_FMT
            }
        }
    };

    let rules = categorize::load_active_rules(conn)?;
    // A pending import is a 100% replace: the account's existing pending rows are
    // all deleted and the file re-inserted, so nothing dedups — every parseable
    // row is New. (Non-pending imports still dedup against posted rows.)
    let mut existing = if is_pending {
        HashMap::new()
    } else {
        existing_hash_counts(conn, account_id)?
    };
    // The account's current pending rows. A posted file matches against them to
    // adopt purchase dates (and consume the twins); a pending refresh matches
    // only to carry categories across the wholesale replace (see below).
    let mut pending_pool = pending_candidates(conn, account_id)?;
    let mut seen: HashMap<String, i64> = HashMap::new();
    let mut rows = Vec::with_capacity(raw_rows.len());
    let (mut new_count, mut duplicate_count, mut error_count, mut skipped_count) = (0, 0, 0, 0);

    for r in &raw_rows {
        let date = parse_date(&r.date_raw, applied);

        // Genuine problems: an amount we couldn't parse, or a date we can't read
        // under the applied format. These block the whole import (see frontend).
        if r.parse_error.is_some() || date.is_none() {
            error_count += 1;
            let error = if let Some(e) = &r.parse_error {
                Some(e.clone())
            } else {
                Some(format!(
                    "unrecognized date \"{}\" for format {}",
                    r.date_raw,
                    applied.label()
                ))
            };
            rows.push(PreviewRow {
                line_no: r.line_no,
                date,
                date_raw: r.date_raw.clone(),
                amount: r.amount,
                description: r.description.clone(),
                notes: r.notes.clone(),
                balance: r.balance,
                import_hash: None,
                status: RowStatus::Error,
                error,
                suggested_category_id: None,
                pending_txn_id: None,
                pending_date: None,
                pending_owner_id: None,
                pending_captured_at: None,
                pending_notes: None,
            });
            continue;
        }

        let date = date.unwrap();

        // A clean row with no money attached (banks emit zero-amount lines for
        // balance carry-forwards, fee reversals netting to nil, etc.). There's
        // nothing to add to the ledger, so skip it rather than failing — a single
        // such line would otherwise block an entire statement.
        if r.amount == 0 {
            skipped_count += 1;
            rows.push(PreviewRow {
                line_no: r.line_no,
                date: Some(date),
                date_raw: r.date_raw.clone(),
                amount: 0,
                description: r.description.clone(),
                notes: r.notes.clone(),
                balance: r.balance,
                import_hash: None,
                status: RowStatus::Skipped,
                error: None,
                suggested_category_id: None,
                pending_txn_id: None,
                pending_date: None,
                pending_owner_id: None,
                pending_captured_at: None,
                pending_notes: None,
            });
            continue;
        }

        let base = row_base_key(
            account_id,
            &date,
            r.amount,
            r.description.as_deref(),
            r.notes.as_deref(),
        );
        let ordinal = {
            let slot = seen.entry(base.clone()).or_insert(0);
            let o = *slot;
            *slot += 1;
            o
        };
        let hash = row_hash(&base, ordinal);

        let status = match existing.get_mut(&hash) {
            Some(count) if *count >= 1 => {
                *count -= 1;
                duplicate_count += 1;
                RowStatus::Duplicate
            }
            _ => {
                new_count += 1;
                RowStatus::New
            }
        };

        // Only New rows claim a pending twin — a Duplicate is already in the
        // ledger, so its twin (if any) was consumed by the import that added it.
        // A posted import matches back across the clearing window, gated on
        // description similarity; a pending refresh matches its own set exactly
        // (same date — pending dates are stable across exports), purely to
        // carry categories over the replace — no description gate there, so a
        // bank rewriting its pending text (or absorbing a Wallet capture's
        // short merchant string) can't block the carry.
        let twin = match status {
            RowStatus::New => {
                let (window, desc) = if is_pending {
                    (0, None)
                } else {
                    (PENDING_MATCH_WINDOW_DAYS, r.description.as_deref())
                };
                take_pending_match(&mut pending_pool, r.amount, &date, window, desc)
            }
            _ => None,
        };
        // Only a posted import records the twin itself (commit consumes it and
        // adopts its date). A pending refresh deletes the whole pending set
        // anyway, so recording the twin would have commit delete it twice.
        let (pending_txn_id, pending_date) = if is_pending {
            (None, None)
        } else {
            (
                twin.as_ref().map(|t| t.id),
                twin.as_ref().map(|t| t.date.clone()),
            )
        };

        // The twin's owner, capture timestamp and notes carry over just like
        // its category below — both a posted match and a pending refresh
        // preserve them.
        let pending_owner_id = twin.as_ref().and_then(|t| t.owner_id);
        let pending_captured_at = twin.as_ref().and_then(|t| t.captured_at.clone());
        let pending_notes = twin.as_ref().and_then(|t| t.notes.clone());

        // Only New rows get a suggestion — duplicates already exist with
        // whatever category they were given. The twin's category (a pending row
        // the user/AI already categorised) wins over rule matching, so the
        // choice survives the refresh/clearing; commit applies exactly this.
        let suggested_category_id = match status {
            RowStatus::New => twin.and_then(|t| t.category_id).or_else(|| {
                categorize::match_category(&rules, r.description.as_deref(), r.amount)
            }),
            _ => None,
        };

        rows.push(PreviewRow {
            line_no: r.line_no,
            date: Some(date),
            date_raw: r.date_raw.clone(),
            amount: r.amount,
            description: r.description.clone(),
            notes: r.notes.clone(),
            balance: r.balance,
            import_hash: Some(hash),
            status,
            error: None,
            suggested_category_id,
            pending_txn_id,
            pending_date,
            pending_owner_id,
            pending_captured_at,
            pending_notes,
        });
    }

    // The file's balance column may run in the opposite ("amount owed")
    // convention — a loan statement where a debit *raises* the balance. Detect
    // that from how the parsed balances move, let the caller override, and if it
    // applies flip every balance into our convention (negative = you owe).
    // Amounts are already correct either way, so only balances move; the
    // synthesized opening (commit) then back-solves to a negative start. Done
    // after the rows are built so detection can use their parsed dates.
    let liability_balance_detected = detect_liability_balance(&rows);
    let apply_liability = liability_balance.unwrap_or(liability_balance_detected);
    if apply_liability {
        for r in &mut rows {
            if let Some(b) = r.balance {
                r.balance = Some(-b);
            }
        }
    }

    Ok(ImportPreview {
        account_id,
        filename,
        file_hash,
        format,
        date_format: applied.label().to_string(),
        date_format_detected: detected.map(|d| d.label().to_string()),
        date_format_ambiguous: ambiguous,
        previous_date_format: previous,
        rows,
        new_count,
        duplicate_count,
        error_count,
        skipped_count,
        has_balance_column,
        liability_balance_detected,
        liability_balance: apply_liability,
    })
}

/// Reorder date-sorted rows so each day runs oldest-to-newest. Within a day,
/// follow the balance chain when the rows form one; otherwise keep file order
/// (reversed for a newest-first file). Cross-day order is already handled by the
/// caller's date sort.
fn order_chronologically(rows: Vec<&PreviewRow>, descending: bool) -> Vec<&PreviewRow> {
    let mut out: Vec<&PreviewRow> = Vec::with_capacity(rows.len());
    let mut i = 0;
    while i < rows.len() {
        let mut j = i + 1;
        while j < rows.len() && rows[j].date == rows[i].date {
            j += 1;
        }
        let group = &rows[i..j];
        match chain_order(group) {
            Some(perm) => out.extend(perm.into_iter().map(|k| group[k])),
            None if descending => out.extend(group.iter().rev().copied()),
            None => out.extend(group.iter().copied()),
        }
        i = j;
    }
    out
}

/// If every row in the group has a balance and they form a single
/// balance-consistent chain — each row's pre-balance (`balance - amount`) equals
/// the previous row's balance — return the chronological permutation of indices.
/// `None` when the group can't be ordered from balances alone: a missing
/// balance, a gap, a duplicate balance, or more than one possible start.
fn chain_order(group: &[&PreviewRow]) -> Option<Vec<usize>> {
    if group.len() < 2 {
        return None;
    }
    let mut after_to_idx: HashMap<i64, usize> = HashMap::new();
    let mut before_to_idx: HashMap<i64, usize> = HashMap::new();
    for (i, r) in group.iter().enumerate() {
        let after = r.balance?;
        let before = after - r.amount;
        if after_to_idx.insert(after, i).is_some() {
            return None; // duplicate balance — ambiguous
        }
        if before_to_idx.insert(before, i).is_some() {
            return None;
        }
    }
    // The chain head is the row whose pre-balance is no other row's balance.
    let mut head = None;
    for (i, r) in group.iter().enumerate() {
        let before = r.balance.unwrap() - r.amount;
        if !after_to_idx.contains_key(&before) {
            if head.is_some() {
                return None; // more than one head — not a single chain
            }
            head = Some(i);
        }
    }
    let mut order = Vec::with_capacity(group.len());
    let mut visited = vec![false; group.len()];
    let mut cur = head?;
    while !visited[cur] {
        visited[cur] = true;
        order.push(cur);
        match before_to_idx.get(&group[cur].balance.unwrap()) {
            Some(&next) => cur = next,
            None => break,
        }
    }
    (order.len() == group.len()).then_some(order)
}

/// Whether the file lists rows newest-first. Compares adjacent parseable dates
/// (ISO strings sort chronologically) and reports the dominant direction;
/// `false` for ties, single-date files, and ascending files — i.e. only flips
/// when the file is clearly descending. Used only as the fallback ordering when
/// a day has no usable balance chain.
fn statement_is_descending(rows: &[PreviewRow]) -> bool {
    let dates: Vec<&str> = rows.iter().filter_map(|r| r.date.as_deref()).collect();
    let (mut ascending, mut descending) = (0i32, 0i32);
    for pair in dates.windows(2) {
        match pair[0].cmp(pair[1]) {
            std::cmp::Ordering::Less => ascending += 1,
            std::cmp::Ordering::Greater => descending += 1,
            std::cmp::Ordering::Equal => {}
        }
    }
    descending > ascending
}

/// Insert the New (and approved) rows as one undoable command. Re-runs the
/// classification server-side; `approved_line_nos` (if given) further filters
/// which New rows to insert.
pub fn commit_impl(
    conn: &mut Connection,
    account_id: i64,
    filename: String,
    content: String,
    date_format: String,
    approved_line_nos: Option<Vec<usize>>,
    liability_balance: Option<bool>,
    is_pending: bool,
    format_type: Option<String>,
) -> AppResult<ImportResult> {
    let preview = preview_impl(
        conn,
        account_id,
        filename.clone(),
        content,
        Some(date_format),
        liability_balance,
        is_pending,
        format_type,
    )?;

    let approved: Option<HashSet<usize>> =
        approved_line_nos.map(|v| v.into_iter().collect());
    let mut to_insert: Vec<&PreviewRow> = preview
        .rows
        .iter()
        .filter(|r| r.status == RowStatus::New)
        .filter(|r| approved.as_ref().map_or(true, |s| s.contains(&r.line_no)))
        .collect();

    // Row id is our chronological order — the per-row `balance` only chains
    // oldest-to-newest, and the balance-integrity check (commands/balance.rs)
    // walks by (date, id). So order rows chronologically before assigning ids:
    // sort by date, then within each day follow the balance chain (robust to
    // however the bank ordered the file). Days without a usable chain (e.g.
    // balance-less CSVs) fall back to file order, reversed when the file is
    // clearly newest-first.
    to_insert.sort_by(|a, b| a.date.cmp(&b.date));
    to_insert = order_chronologically(to_insert, statement_is_descending(&preview.rows));

    let result_base = ImportResult {
        batch_id: None,
        imported_count: 0,
        duplicate_count: preview.duplicate_count,
        error_count: preview.error_count,
    };
    // A pending import is a 100% replace, so it must still run when the file has
    // no new rows *if* there are stale pending rows to clear. A normal (or empty
    // pending, nothing-to-clear) import with nothing to insert is a no-op.
    let clearing_pending = is_pending
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions WHERE account_id = ?1 AND is_pending = 1)",
            params![account_id],
            |r| r.get::<_, bool>(0),
        )?;
    if to_insert.is_empty() && !clearing_pending {
        return Ok(result_base);
    }

    let tx = conn.transaction()?;
    let batch_id = next_id_in(&tx, "import_batches")?;
    let now = now_in(&tx)?;
    let base_tid = next_id_in(&tx, "transactions")?;

    let batch = ImportBatch {
        id: batch_id,
        account_id,
        filename,
        file_hash: preview.file_hash.clone(),
        format: preview.format.clone(),
        date_format: preview.date_format.clone(),
        row_count: preview.rows.len() as i64,
        imported_count: to_insert.len() as i64,
        created_at: now.clone(),
    };

    let mut forward = vec![Op::CreateImportBatch { row: batch }];

    // A pending import is a 100% replace: delete every existing pending row for
    // this account (captured in full so undo restores the previous set) before
    // inserting the file. Pending rows never ground the ledger, so the
    // opening-balance handling below is skipped when `is_pending`.
    let mut pending_replace_inverse: Vec<Op> = Vec::new();
    if is_pending {
        let mut stmt = tx.prepare(&format!(
            "SELECT {} FROM transactions WHERE account_id = ?1 AND is_pending = 1",
            transactions::SELECT_COLS
        ))?;
        let existing_pending: Vec<Transaction> = stmt
            .query_map(params![account_id], transactions::row_to_transaction)?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);
        for row in existing_pending {
            forward.push(Op::DeleteTransaction { id: row.id });
            pending_replace_inverse.push(Op::CreateTransaction { row });
        }
    }

    // Consume the pending twins matched by this import (posted imports only —
    // a pending import's rows never match). Each matched pending row is
    // deleted with the import, and the inserted row adopts its date below, so
    // the posted row *replaces* the twin instead of double-counting beside it.
    // Undo recreates the twins along with removing the batch.
    let mut consumed_pending_inverse: Vec<Op> = Vec::new();
    for pid in to_insert.iter().filter_map(|r| r.pending_txn_id) {
        let row: Transaction = tx.query_row(
            &format!(
                "SELECT {} FROM transactions WHERE id = ?1",
                transactions::SELECT_COLS
            ),
            params![pid],
            transactions::row_to_transaction,
        )?;
        forward.push(Op::DeleteTransaction { id: row.id });
        consumed_pending_inverse.push(Op::CreateTransaction { row });
    }

    // Keep the account's single Opening Balance row correct. It's the plug that
    // makes SUM(amount) equal the real balance, and it must stay the
    // chronologically-first row — the integrity walk ignores its amount only
    // because nothing anchors before it. Two cases, both folded into this command
    // so undo reverts them with the import:
    //   * first import into an empty account -> create it from the balance
    //     implied just before the earliest statement line;
    //   * an import that reaches *earlier* than the existing opening -> move it
    //     back to the new earliest date, re-grounding its amount on that row's
    //     balance (or, for a balance-less file, shrinking it by the backdated
    //     rows so the current balance is unchanged).
    // Skipped entirely for a pending import — pending rows never ground the
    // ledger, and `to_insert` may even be empty (clearing stale pending rows).
    let mut opening_inverse: Vec<Op> = Vec::new();
    let mut import_base = base_tid;
    if !is_pending {
        // Pending rows never ground the ledger (and a matched twin is consumed by
        // this very commit), so they don't count towards "empty" — otherwise a
        // posted import that follows a pending-only import would skip creating the
        // opening plug, leaving the ledger short by the opening balance.
        let account_was_empty = tx.query_row::<i64, _, _>(
            "SELECT COUNT(*) FROM transactions WHERE account_id = ?1 AND is_pending = 0",
            params![account_id],
            |r| r.get(0),
        )? == 0;
        let opening_category_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM categories WHERE name = ?1 LIMIT 1",
                params![seed::OPENING_BALANCE_CATEGORY],
                |r| r.get(0),
            )
            .optional()?;
        let existing_opening = match opening_category_id {
            Some(cat) => tx
                .query_row(
                    "SELECT id, date, amount, category_id, description, notes, owner_id
                       FROM transactions WHERE account_id = ?1 AND category_id = ?2 LIMIT 1",
                    params![account_id, cat],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, Option<i64>>(3)?,
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<i64>>(6)?,
                        ))
                    },
                )
                .optional()?,
            None => None,
        };

        let earliest = to_insert[0];
        let earliest_date = earliest.date.clone().expect("New rows have a parsed date");

        if let Some((op_id, op_date, op_amount, op_cat, op_desc, op_notes, op_owner)) =
            existing_opening
        {
            // Reposition only when this import brings in rows before the opening.
            if earliest_date < op_date {
                let new_amount = match earliest.balance {
                    // A balance anchors the true pre-statement balance: re-ground on it.
                    Some(b) => b - earliest.amount,
                    // Balance-less: shrink the plug by the rows now sitting before the
                    // old opening, keeping the current balance — unless the opening is
                    // still a zero placeholder, which just moves date so a fresh
                    // account's first history sums up.
                    None if op_amount == 0 => 0,
                    None => {
                        let backdated: i64 = to_insert
                            .iter()
                            .filter(|r| {
                                r.date.as_deref().map_or(false, |d| d < op_date.as_str())
                            })
                            .map(|r| r.amount)
                            .sum();
                        op_amount - backdated
                    }
                };
                forward.push(Op::UpdateTransaction {
                    id: op_id,
                    fields: TransactionFields {
                        date: earliest_date.clone(),
                        amount: new_amount,
                        account_id,
                        category_id: op_cat,
                        description: op_desc.clone(),
                        notes: op_notes.clone(),
                        owner_id: op_owner,
                    },
                });
                opening_inverse.push(Op::UpdateTransaction {
                    id: op_id,
                    fields: TransactionFields {
                        date: op_date,
                        amount: op_amount,
                        account_id,
                        category_id: op_cat,
                        description: op_desc,
                        notes: op_notes,
                        owner_id: op_owner,
                    },
                });
            }
        } else if account_was_empty {
            // First import into an empty account: create the opening from the balance
            // just before the earliest line. Needs that row to carry a balance and
            // the opening to be non-zero; its id is the lowest of the batch.
            if let Some(opening_amount) = earliest
                .balance
                .map(|b| b - earliest.amount)
                .filter(|amount| *amount != 0)
            {
                let cat_id = match opening_category_id {
                    Some(id) => id,
                    None => {
                        let id = next_id_in(&tx, "categories")?;
                        forward.push(Op::CreateCategory {
                            row: Category {
                                id,
                                name: seed::OPENING_BALANCE_CATEGORY.into(),
                                kind: "transfer".into(),
                                group_id: None,
                                created_at: now.clone(),
                                system: true,
                            },
                        });
                        opening_inverse.push(Op::DeleteCategory { id });
                        id
                    }
                };
                let opening = Transaction {
                    id: base_tid,
                    date: earliest_date.clone(),
                    amount: opening_amount,
                    account_id,
                    category_id: Some(cat_id),
                    description: Some(seed::OPENING_BALANCE_CATEGORY.into()),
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
                // Undo deletes the opening row before its category.
                opening_inverse.insert(0, Op::DeleteTransaction { id: opening.id });
                forward.push(Op::CreateTransaction { row: opening });
                import_base = base_tid + 1;
            }
        }
    }

    let mut txns = Vec::with_capacity(to_insert.len());
    for (i, r) in to_insert.iter().enumerate() {
        let statement_date = r.date.clone().expect("New rows have a parsed date");
        let row = Transaction {
            id: import_base + i as i64,
            // A row that matched a pending twin adopts the twin's date — when
            // the transaction was actually made; the bank's cleared date stays
            // in `statement_date` (all posted rows carry it, matched or not).
            date: r.pending_date.clone().unwrap_or_else(|| statement_date.clone()),
            amount: r.amount,
            account_id,
            // The preview already evaluated the rules for this row, so reuse it —
            // preview and commit agree by construction.
            category_id: r.suggested_category_id,
            description: r.description.clone(),
            // A matched twin's notes (user-typed on the pending row) beat the
            // file's own notes column, mirroring the category above.
            notes: r.pending_notes.clone().or_else(|| r.notes.clone()),
            created_at: now.clone(),
            updated_at: now.clone(),
            import_batch_id: Some(batch_id),
            // Pending rows are ephemeral and never dedup against, so they carry no
            // hash (see existing_hash_counts).
            import_hash: if is_pending { None } else { r.import_hash.clone() },
            balance: r.balance,
            statement_date: (!is_pending).then_some(statement_date),
            is_pending,
            // Attribution survives the pending lifecycle: a matched twin's owner
            // and capture timestamp (like its category) move onto the
            // posted/refreshed row.
            owner_id: r.pending_owner_id,
            captured_at: r.pending_captured_at.clone(),
        };
        validate::transaction_fields(&TransactionFields {
            date: row.date.clone(),
            amount: row.amount,
            account_id,
            category_id: None,
            description: row.description.clone(),
            notes: row.notes.clone(),
            owner_id: None,
        })?;
        txns.push(row);
    }
    for t in &txns {
        forward.push(Op::CreateTransaction { row: t.clone() });
    }

    // Inverse: imported rows first, then the opening row + its category, then
    // the batch — so no FK (transactions -> import_batches / categories) is ever
    // violated on undo.
    let mut inverse: Vec<Op> = txns
        .iter()
        .rev()
        .map(|t| Op::DeleteTransaction { id: t.id })
        .collect();
    // Restore the pending twins this import consumed (empty for a pending import).
    inverse.extend(consumed_pending_inverse);
    inverse.extend(opening_inverse);
    // Recreate the pending rows this import replaced (empty for a normal import).
    inverse.extend(pending_replace_inverse);
    inverse.push(Op::DeleteImportBatch { id: batch_id });

    // The count is appended so the UI can label undo/redo "Import N
    // transactions" (see frontend friendlyCommandLabel).
    apply_in_tx(&tx, &format!("transaction.import:{}", txns.len()), &forward, &inverse)?;
    tx.commit()?;

    Ok(ImportResult {
        batch_id: Some(batch_id),
        imported_count: txns.len(),
        ..result_base
    })
}

/// Every import batch, newest first. Lets the UI label an imported row with the
/// file it came from and show that batch's details on demand.
pub fn list_batches_impl(conn: &Connection) -> AppResult<Vec<ImportBatch>> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id, filename, file_hash, format, date_format,
                row_count, imported_count, created_at
           FROM import_batches ORDER BY id DESC",
    )?;
    let rows = stmt.query_map([], row_to_import_batch)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::log::{redo, undo};
    use crate::commands::{categories, rules};
    use crate::db::open_in_memory;
    use crate::models::{CategoryFields, RuleFields};
    use crate::rules_tree::{BoolOp, CompareOp, RuleNode, TargetField};

    // A bare account with no Opening Balance row, so import is exercised as the
    // creator of the opening (the empty-account path). Production accounts already
    // carry one (accounts::create_impl) and hit the reposition path instead, which
    // is covered in the balance module.
    fn seed_account(conn: &mut Connection) -> i64 {
        seed_named_account(conn, "Acct")
    }

    // `accounts.name` is UNIQUE, so a test that needs a second account must name
    // it distinctly (calling `seed_account` twice would collide).
    fn seed_named_account(conn: &mut Connection, name: &str) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES (?1, 'checking', 'AUD', datetime('now'))",
            [name],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn head(conn: &Connection) -> i64 {
        conn.query_row("SELECT head_seq FROM log_head WHERE id = 1", [], |r| r.get(0))
            .unwrap()
    }

    const ISO: &str = "YYYY-MM-DD";

    fn commit(
        conn: &mut Connection,
        acct: i64,
        content: &str,
    ) -> ImportResult {
        commit_impl(
            conn,
            acct,
            "bank.csv".into(),
            content.into(),
            ISO.into(),
            None,
            None,
            false,
            None,
        )
        .unwrap()
    }

    fn commit_pending(conn: &mut Connection, acct: i64, content: &str) -> ImportResult {
        commit_impl(
            conn,
            acct,
            "pending.csv".into(),
            content.into(),
            ISO.into(),
            None,
            None,
            true,
            None,
        )
        .unwrap()
    }

    fn pending_count(conn: &Connection, acct: i64) -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM transactions WHERE account_id = ?1 AND is_pending = 1",
            [acct],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn pending_import_replaces_the_accounts_existing_pending_rows() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);

        // First pending import: two rows.
        let first = commit_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-01,A,-1.00\n2026-06-02,B,-2.00\n",
        );
        assert_eq!(first.imported_count, 2);
        assert_eq!(pending_count(&conn, acct), 2);

        // Second pending import: a single, different row. The 100% replace wipes
        // the previous two and leaves only this one.
        let second = commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-03,C,-3.00\n");
        assert_eq!(second.imported_count, 1);
        assert_eq!(pending_count(&conn, acct), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 1);
        let desc: String = conn
            .query_row("SELECT description FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(desc, "C");

        // Undo restores the previous pending set exactly (both A and B back).
        undo(&mut conn).unwrap();
        assert_eq!(pending_count(&conn, acct), 2);
        let mut names: Vec<String> = conn
            .prepare("SELECT description FROM transactions ORDER BY description")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        names.sort();
        assert_eq!(names, vec!["A".to_string(), "B".to_string()]);

        // Redo re-applies the replace.
        redo(&mut conn).unwrap();
        assert_eq!(pending_count(&conn, acct), 1);
    }

    #[test]
    fn pending_import_does_not_touch_posted_rows() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);

        // A posted (normal) import.
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Posted,-5.00\n");
        let posted_before = count(
            &conn,
            "SELECT COUNT(*) FROM transactions WHERE is_pending = 0",
        );

        // Two rounds of pending imports leave the posted rows untouched.
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-02,P1,-1.00\n");
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-02,P2,-2.00\n");
        assert_eq!(pending_count(&conn, acct), 1);
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM transactions WHERE is_pending = 0"),
            posted_before,
        );
    }

    #[test]
    fn pending_rows_never_dedup_block_a_later_posted_import() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let row = "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n";

        // The same transaction arrives first as pending (the bank showed it before
        // it settled), then as a posted row. The posted import must see it as New.
        commit_pending(&mut conn, acct, row);
        let preview =
            preview_impl(&conn, acct, "bank.csv".into(), row.into(), Some(ISO.into()), None, false, None)
                .unwrap();
        assert_eq!(preview.new_count, 1);
        assert_eq!(preview.duplicate_count, 0);
    }

    #[test]
    fn empty_pending_import_clears_stale_pending_rows() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);

        commit_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-01,A,-1.00\n2026-06-02,B,-2.00\n",
        );
        assert_eq!(pending_count(&conn, acct), 2);

        // Re-importing a header-only (no rows) pending file still wipes them: the
        // bank now shows nothing pending.
        let res = commit_pending(&mut conn, acct, "Date,Payee,Amount\n");
        assert_eq!(res.imported_count, 0);
        assert_eq!(pending_count(&conn, acct), 0);

        // And that clear is undoable.
        undo(&mut conn).unwrap();
        assert_eq!(pending_count(&conn, acct), 2);
    }

    /// `(date, statement_date, is_pending)` of every transaction, ordered by id.
    fn date_rows(conn: &Connection) -> Vec<(String, Option<String>, bool)> {
        let mut stmt = conn
            .prepare("SELECT date, statement_date, is_pending FROM transactions ORDER BY id")
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        rows
    }

    #[test]
    fn posted_import_adopts_pending_date_and_consumes_the_twin() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // The bank shows the purchase as pending on the 1st...
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");

        // ...and it clears (with a re-written date) on the 3rd. The preview
        // flags the match.
        let cleared = "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n";
        let preview = preview_impl(
            &conn, acct, "bank.csv".into(), cleared.into(), Some(ISO.into()), None, false, None,
        )
        .unwrap();
        let row = preview.rows.iter().find(|r| r.status == RowStatus::New).unwrap();
        assert!(row.pending_txn_id.is_some());
        assert_eq!(row.pending_date.as_deref(), Some("2026-06-01"));

        let r = commit(&mut conn, acct, cleared);
        assert_eq!(r.imported_count, 1);
        // The pending twin is consumed and the posted row adopts its date,
        // keeping the cleared date as the statement date.
        assert_eq!(pending_count(&conn, acct), 0);
        assert_eq!(
            date_rows(&conn),
            vec![("2026-06-01".into(), Some("2026-06-03".into()), false)],
        );
    }

    #[test]
    fn undo_restores_the_consumed_pending_twin() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n");
        assert_eq!(pending_count(&conn, acct), 0);

        // One undo removes the posted import *and* brings the pending twin back.
        undo(&mut conn).unwrap();
        assert_eq!(pending_count(&conn, acct), 1);
        assert_eq!(
            date_rows(&conn),
            vec![("2026-06-01".into(), None, true)],
        );

        redo(&mut conn).unwrap();
        assert_eq!(pending_count(&conn, acct), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 1);
    }

    #[test]
    fn pending_match_only_reaches_back_five_days() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");

        // Six days later: too far, no match (the pending row survives).
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-07,COFFEE SHOP,-4.00\n");
        assert_eq!(pending_count(&conn, acct), 1);

        // Exactly five days (a weekend-straddling clear): matches.
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-10,Lunch,-9.00\n");
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-15,LUNCH BAR,-9.00\n");
        assert_eq!(pending_count(&conn, acct), 0);
    }

    #[test]
    fn pending_match_requires_a_similar_description() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // A lingering pending row must not be claimed by an unrelated posted
        // row that merely shares its amount inside the window.
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Spotify,-15.99\n");
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-03,NETFLIX.COM SYDNEY,-15.99\n");
        assert_eq!(pending_count(&conn, acct), 1);
        // The unmatched posted row keeps its own (cleared) date.
        assert_eq!(
            date_rows(&conn),
            vec![
                ("2026-06-01".into(), None, true),
                ("2026-06-03".into(), Some("2026-06-03".into()), false),
            ],
        );

        // Near-identical text (casing/spacing churn, a typo-scale difference)
        // clears the similarity bar.
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-04,spotify.  ,-15.99\n");
        assert_eq!(pending_count(&conn, acct), 0);
    }

    #[test]
    fn pending_match_tolerates_truncated_descriptions() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // A Wallet capture's merchant string is a short truncation of the
        // bank's posted description — containment counts as similar.
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coles,-52.30\n");
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-03,COLES 0584 SYDNEY AU,-52.30\n");
        assert_eq!(pending_count(&conn, acct), 0);
        assert_eq!(
            date_rows(&conn),
            vec![("2026-06-01".into(), Some("2026-06-03".into()), false)],
        );
    }

    #[test]
    fn pending_match_skips_the_description_gate_when_a_side_is_missing() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // A pending export with no payee text: amount+date must still match,
        // as it did before the gate existed.
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,,-4.00\n");
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n");
        assert_eq!(pending_count(&conn, acct), 0);
        assert_eq!(
            date_rows(&conn),
            vec![("2026-06-01".into(), Some("2026-06-03".into()), false)],
        );
    }

    #[test]
    fn pending_refresh_carry_is_not_description_gated() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        let cat = categorize_pending(&mut conn, "Eating out");

        // The bank rewrote the pending description entirely between exports.
        // The refresh matches on exact date+amount alone, so the category
        // still carries.
        commit_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-01,VISA PURCHASE 7291,-4.00\n",
        );
        let carried: Option<i64> = conn
            .query_row(
                "SELECT category_id FROM transactions WHERE is_pending = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(carried, Some(cat));
    }

    #[test]
    fn description_similarity_examples() {
        // Containment (truncation) is similar regardless of length.
        assert!(descriptions_similar(Some("COLES 0584 SYDNEY AU"), Some("Coles")));
        // Whitespace/casing churn normalises away.
        assert!(descriptions_similar(Some("  coffee   SHOP "), Some("Coffee Shop")));
        // Typo-scale edits pass the 0.8 bar…
        assert!(descriptions_similar(
            Some("NETFLIX.COM SYDNEY"),
            Some("NETFLX.COM SYDNEY"),
        ));
        // …different merchants don't.
        assert!(!descriptions_similar(Some("Spotify"), Some("NETFLIX.COM")));
        assert!(!descriptions_similar(
            Some("WOOLWORTHS 1234 NSW"),
            Some("BUNNINGS 771000 NSW"),
        ));
        // A missing or empty side abstains rather than blocking.
        assert!(descriptions_similar(None, Some("Coffee")));
        assert!(descriptions_similar(Some("Coffee"), None));
        assert!(descriptions_similar(Some("   "), Some("Coffee")));
    }

    #[test]
    fn pending_match_never_looks_forward() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // A pending row dated *after* the cleared row can't be its twin.
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-04,Coffee,-4.00\n");
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n");
        assert_eq!(pending_count(&conn, acct), 1);
    }

    #[test]
    fn pending_match_requires_same_amount_and_account() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let other = seed_named_account(&mut conn, "Other");
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");

        // Same window, different amount: no match.
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-02,COFFEE SHOP,-4.50\n");
        assert_eq!(pending_count(&conn, acct), 1);

        // Same amount and window, but into the other account: no match.
        commit_impl(
            &mut conn,
            other,
            "bank.csv".into(),
            "Date,Payee,Amount\n2026-06-02,COFFEE SHOP,-4.00\n".into(),
            ISO.into(),
            None,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(pending_count(&conn, acct), 1);
    }

    #[test]
    fn one_pending_row_backs_at_most_one_file_row() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");

        // Two identical cleared rows, one pending twin: exactly one adopts the
        // pending date, the other keeps the cleared date.
        commit(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-03,COFFEE,-4.00\n2026-06-03,COFFEE,-4.00\n",
        );
        assert_eq!(pending_count(&conn, acct), 0);
        let dates: Vec<String> = date_rows(&conn).into_iter().map(|(d, _, _)| d).collect();
        assert_eq!(
            dates.iter().filter(|d| d.as_str() == "2026-06-01").count(),
            1,
        );
        assert_eq!(
            dates.iter().filter(|d| d.as_str() == "2026-06-03").count(),
            1,
        );
    }

    #[test]
    fn closest_pending_candidate_wins() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-01,Coffee Shop A,-4.00\n2026-06-02,Coffee Shop B,-4.00\n",
        );

        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n");
        // The nearer (06-02) twin is consumed; the earlier one survives.
        assert_eq!(pending_count(&conn, acct), 1);
        let survivor: String = conn
            .query_row(
                "SELECT description FROM transactions WHERE is_pending = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(survivor, "Coffee Shop A");
        let adopted: String = conn
            .query_row(
                "SELECT date FROM transactions WHERE is_pending = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(adopted, "2026-06-02");
    }

    /// Create a category and assign it to the account's single pending row.
    fn categorize_pending(conn: &mut Connection, name: &str) -> i64 {
        let cat = categories::create_impl(
            conn,
            CategoryFields {
                name: name.into(),
                kind: "expense".into(),
                group_id: None,
            },
        )
        .unwrap()
        .id;
        let pending_id: i64 = conn
            .query_row(
                "SELECT id FROM transactions WHERE is_pending = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        transactions::set_category_many_impl(
            conn,
            &[transactions::CategoryAssignment {
                transaction_id: pending_id,
                category_id: cat,
                notes: None,
            }],
        )
        .unwrap();
        cat
    }

    #[test]
    fn pending_category_carries_onto_the_posted_row() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        let cat = categorize_pending(&mut conn, "Eating out");

        // The preview already shows the twin's category as the suggestion...
        let cleared = "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n";
        let preview = preview_impl(
            &conn, acct, "bank.csv".into(), cleared.into(), Some(ISO.into()), None, false, None,
        )
        .unwrap();
        let row = preview.rows.iter().find(|r| r.status == RowStatus::New).unwrap();
        assert_eq!(row.suggested_category_id, Some(cat));

        // ...and the committed posted row carries it.
        commit(&mut conn, acct, cleared);
        let posted_cat: Option<i64> = conn
            .query_row(
                "SELECT category_id FROM transactions WHERE is_pending = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(posted_cat, Some(cat));
    }

    #[test]
    fn pending_category_survives_a_pending_refresh() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        let cat = categorize_pending(&mut conn, "Eating out");

        // The next pending export still lists the purchase (same date, same
        // amount) plus a new one. The replace re-inserts both, and the
        // categorised row keeps its category; the new row has none.
        commit_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n2026-06-02,Groceries,-20.00\n",
        );
        assert_eq!(pending_count(&conn, acct), 2);
        let coffee_cat: Option<i64> = conn
            .query_row(
                "SELECT category_id FROM transactions WHERE amount = -400",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let groceries_cat: Option<i64> = conn
            .query_row(
                "SELECT category_id FROM transactions WHERE amount = -2000",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(coffee_cat, Some(cat));
        assert_eq!(groceries_cat, None);
    }

    /// Seed a user and stamp them as owner of every pending row (direct SQL —
    /// tests only care about the carry-over, not how the owner was set).
    fn own_pending(conn: &Connection, username: &str) -> i64 {
        let user =
            crate::commands::users::create_impl(conn, username, None, "password123").unwrap();
        conn.execute(
            "UPDATE transactions SET owner_id = ?1 WHERE is_pending = 1",
            params![user.id],
        )
        .unwrap();
        user.id
    }

    #[test]
    fn pending_owner_carries_onto_the_posted_row() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        let owner = own_pending(&conn, "jeremy");

        // The preview surfaces the twin's owner alongside its category...
        let cleared = "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n";
        let preview = preview_impl(
            &conn, acct, "bank.csv".into(), cleared.into(), Some(ISO.into()), None, false, None,
        )
        .unwrap();
        let row = preview.rows.iter().find(|r| r.status == RowStatus::New).unwrap();
        assert_eq!(row.pending_owner_id, Some(owner));

        // ...and the committed posted row inherits it.
        commit(&mut conn, acct, cleared);
        let posted_owner: Option<i64> = conn
            .query_row(
                "SELECT owner_id FROM transactions WHERE is_pending = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(posted_owner, Some(owner));
    }

    #[test]
    fn pending_owner_survives_a_pending_refresh() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        let owner = own_pending(&conn, "jeremy");

        // The refresh re-inserts both rows; the attributed one keeps its owner,
        // the new one has none.
        commit_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n2026-06-02,Groceries,-20.00\n",
        );
        let coffee_owner: Option<i64> = conn
            .query_row(
                "SELECT owner_id FROM transactions WHERE amount = -400",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let groceries_owner: Option<i64> = conn
            .query_row(
                "SELECT owner_id FROM transactions WHERE amount = -2000",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(coffee_owner, Some(owner));
        assert_eq!(groceries_owner, None);
    }

    /// Type notes onto every pending row (direct SQL — these tests care about
    /// the carry-over, not how the note was set).
    fn annotate_pending(conn: &Connection, notes: &str) {
        conn.execute(
            "UPDATE transactions SET notes = ?1 WHERE is_pending = 1",
            params![notes],
        )
        .unwrap();
    }

    #[test]
    fn pending_notes_carry_onto_the_posted_row() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        annotate_pending(&conn, "split with dave");

        // The preview surfaces the twin's notes alongside its category/owner...
        let cleared = "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n";
        let preview = preview_impl(
            &conn, acct, "bank.csv".into(), cleared.into(), Some(ISO.into()), None, false, None,
        )
        .unwrap();
        let row = preview.rows.iter().find(|r| r.status == RowStatus::New).unwrap();
        assert_eq!(row.pending_notes.as_deref(), Some("split with dave"));

        // ...and the committed posted row inherits them.
        commit(&mut conn, acct, cleared);
        let posted_notes: Option<String> = conn
            .query_row(
                "SELECT notes FROM transactions WHERE is_pending = 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(posted_notes.as_deref(), Some("split with dave"));
    }

    #[test]
    fn pending_notes_survive_a_pending_refresh() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        annotate_pending(&conn, "split with dave");

        // The refresh re-inserts both rows; the annotated one keeps its notes,
        // the new one has none.
        commit_pending(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n2026-06-02,Groceries,-20.00\n",
        );
        let coffee_notes: Option<String> = conn
            .query_row(
                "SELECT notes FROM transactions WHERE amount = -400",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let groceries_notes: Option<String> = conn
            .query_row(
                "SELECT notes FROM transactions WHERE amount = -2000",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(coffee_notes.as_deref(), Some("split with dave"));
        assert_eq!(groceries_notes, None);
    }

    #[test]
    fn pending_refresh_carries_categories_only_on_exact_date_match() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        categorize_pending(&mut conn, "Eating out");

        // Same amount a day later is a different purchase, not a refresh of the
        // same one — the category must not jump onto it.
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-02,Other,-4.00\n");
        let cat: Option<i64> = conn
            .query_row(
                "SELECT category_id FROM transactions WHERE is_pending = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cat, None);
    }

    #[test]
    fn matched_import_still_dedups_on_reupload() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        let cleared = "Date,Payee,Amount\n2026-06-03,COFFEE SHOP,-4.00\n";
        commit(&mut conn, acct, cleared);

        // Re-uploading the statement dedups against the stored import_hash —
        // the adopted (rewritten) date doesn't break idempotence, because the
        // hash was computed from the file's own values.
        let preview = preview_impl(
            &conn, acct, "bank.csv".into(), cleared.into(), Some(ISO.into()), None, false, None,
        )
        .unwrap();
        assert_eq!(preview.new_count, 0);
        assert_eq!(preview.duplicate_count, 1);
    }

    #[test]
    fn posted_rows_carry_statement_date_pending_rows_do_not() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // An unmatched posted row: statement_date mirrors its date.
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,A,-1.00\n");
        // A pending row: no statement date (its date IS the purchase date).
        commit_pending(&mut conn, acct, "Date,Payee,Amount\n2026-06-02,B,-2.00\n");
        assert_eq!(
            date_rows(&conn),
            vec![
                ("2026-06-01".into(), Some("2026-06-01".into()), false),
                ("2026-06-02".into(), None, true),
            ],
        );
    }

    #[test]
    fn list_batches_returns_each_committed_import_newest_first() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,A,-4.00\n");
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-02,B,-5.00\n");

        let batches = list_batches_impl(&conn).unwrap();
        assert_eq!(batches.len(), 2);
        // Newest first (highest id), and the filename is carried through.
        assert!(batches[0].id > batches[1].id);
        assert_eq!(batches[0].filename, "bank.csv");
        assert_eq!(batches[0].account_id, acct);
    }

    #[test]
    fn same_amount_same_day_both_imported() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let csv = "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n2026-06-01,Coffee,-4.00\n";
        let r = commit(&mut conn, acct, csv);
        assert_eq!(r.imported_count, 2);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 2);
    }

    #[test]
    fn exact_reupload_is_idempotent() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let csv = "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n2026-06-02,Salary,2000.00\n";
        let first = commit(&mut conn, acct, csv);
        assert_eq!(first.imported_count, 2);

        let preview = preview_impl(&conn, acct, "bank.csv".into(), csv.into(), Some(ISO.into()), None, false, None)
            .unwrap();
        assert_eq!(preview.new_count, 0);
        assert_eq!(preview.duplicate_count, 2);

        let second = commit(&mut conn, acct, csv);
        assert_eq!(second.imported_count, 0);
        assert_eq!(second.duplicate_count, 2);
        assert_eq!(second.batch_id, None);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 2);
    }

    #[test]
    fn partial_reupload_imports_only_missing_occurrence() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // DB already has one of two identical rows.
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n");
        // File contains the same row twice.
        let two = "Date,Payee,Amount\n2026-06-01,Coffee,-4.00\n2026-06-01,Coffee,-4.00\n";
        let preview =
            preview_impl(&conn, acct, "bank.csv".into(), two.into(), Some(ISO.into()), None, false, None).unwrap();
        assert_eq!(preview.duplicate_count, 1);
        assert_eq!(preview.new_count, 1);

        let r = commit(&mut conn, acct, two);
        assert_eq!(r.imported_count, 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 2);
    }

    #[test]
    fn import_is_a_single_undo_step_that_removes_rows_and_batch() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // Seeding the account is itself one logged command.
        let head_before = head(&conn);
        let log_before = count(&conn, "SELECT COUNT(*) FROM command_log");
        let csv = "Date,Payee,Amount\n2026-06-01,A,-1.00\n2026-06-02,B,-2.00\n2026-06-03,C,-3.00\n";
        commit(&mut conn, acct, csv);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 3);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM import_batches"), 1);
        // The whole import is a single new command.
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM command_log"), log_before + 1);
        assert_eq!(head(&conn), head_before + 1);

        undo(&mut conn).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM import_batches"), 0);
        assert_eq!(head(&conn), head_before);

        redo(&mut conn).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 3);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM import_batches"), 1);
    }

    #[test]
    fn mixed_file_imports_only_new_and_undo_leaves_prior_rows() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit(&mut conn, acct, "Date,Payee,Amount\n2026-06-01,A,-1.00\n");
        // Second file: one duplicate (A) + one new (B).
        let mixed = "Date,Payee,Amount\n2026-06-01,A,-1.00\n2026-06-02,B,-2.00\n";
        let r = commit(&mut conn, acct, mixed);
        assert_eq!(r.imported_count, 1);
        assert_eq!(r.duplicate_count, 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 2);

        undo(&mut conn).unwrap();
        // Only the second import's new row is removed; the first row remains.
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 1);
    }

    #[test]
    fn approved_line_nos_filters_inserts() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let csv = "Date,Payee,Amount\n2026-06-01,A,-1.00\n2026-06-02,B,-2.00\n";
        // Only approve line 2 (the B row); line 3 is the second data row.
        let r = commit_impl(
            &mut conn,
            acct,
            "bank.csv".into(),
            csv.into(),
            ISO.into(),
            Some(vec![2]),
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(r.imported_count, 1);
        let description: String = conn
            .query_row("SELECT description FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(description, "A");
    }

    #[test]
    fn preview_does_not_mutate() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let head_before = head(&conn);
        let csv = "Date,Payee,Amount\n2026-06-01,A,-1.00\n";
        preview_impl(&conn, acct, "bank.csv".into(), csv.into(), Some(ISO.into()), None, false, None).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 0);
        // Preview is read-only: the undo head is unchanged from before.
        assert_eq!(head(&conn), head_before);
    }

    #[test]
    fn error_rows_are_excluded_not_fatal() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // Row 3 has a bad date -> error; row 4 imports. (A zero-amount row is
        // skipped, not errored — see zero_amount_rows_are_skipped_not_errors.)
        let csv = "Date,Payee,Amount\n2026-06-01,Zero,0.00\nnope,Bad,-1.00\n2026-06-02,Good,-2.00\n";
        let preview =
            preview_impl(&conn, acct, "bank.csv".into(), csv.into(), Some(ISO.into()), None, false, None).unwrap();
        assert_eq!(preview.error_count, 1);
        assert_eq!(preview.skipped_count, 1);
        assert_eq!(preview.new_count, 1);

        let r = commit(&mut conn, acct, csv);
        assert_eq!(r.imported_count, 1);
        assert_eq!(r.error_count, 1);
    }

    #[test]
    fn zero_amount_rows_are_skipped_not_errors() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // A zero-amount line alongside a real one: the zero is skipped (not an
        // error, so it never blocks), and only the real row imports.
        let csv = "Date,Payee,Amount\n2026-06-01,Carry forward,0.00\n2026-06-02,Coffee,-4.50\n";
        let preview =
            preview_impl(&conn, acct, "bank.csv".into(), csv.into(), Some(ISO.into()), None, false, None).unwrap();
        assert_eq!(preview.error_count, 0);
        assert_eq!(preview.skipped_count, 1);
        assert_eq!(preview.new_count, 1);
        let skipped = preview
            .rows
            .iter()
            .find(|r| r.status == RowStatus::Skipped)
            .expect("zero-amount row present");
        // Skipped rows keep a parsed date and carry no error message.
        assert!(skipped.date.is_some());
        assert!(skipped.error.is_none());

        let r = commit(&mut conn, acct, csv);
        assert_eq!(r.imported_count, 1);
        assert_eq!(r.error_count, 0);
    }

    #[test]
    fn unmappable_csv_is_invalid_error() {
        let conn = open_in_memory().unwrap();
        let res = preview_impl(&conn, 1, "x.csv".into(), "Foo,Bar\n1,2\n".into(), None, None, false, None);
        assert!(matches!(res, Err(crate::error::AppError::Invalid(_))));
    }

    #[test]
    fn ambiguous_dates_flagged_and_default_applied() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let csv = "Date,Payee,Amount\n03/04/2026,A,-1.00\n05/06/2026,B,-2.00\n";
        let preview = preview_impl(&conn, acct, "bank.csv".into(), csv.into(), None, None, false, None).unwrap();
        assert!(preview.date_format_ambiguous);
        assert_eq!(preview.date_format_detected, None);
        // Falls back to the default DD/MM/YYYY when no prior import exists.
        assert_eq!(preview.date_format, "DD/MM/YYYY");
    }

    #[test]
    fn previous_account_date_format_is_remembered() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // First import establishes MM/DD/YYYY for this account.
        commit_impl(
            &mut conn,
            acct,
            "bank.csv".into(),
            "Date,Payee,Amount\n06/13/2026,A,-1.00\n".into(),
            "MM/DD/YYYY".into(),
            None,
            None,
            false,
            None,
        )
        .unwrap();
        // A later ambiguous file should fall back to the remembered format.
        let csv = "Date,Payee,Amount\n03/04/2026,B,-2.00\n";
        let preview = preview_impl(&conn, acct, "bank.csv".into(), csv.into(), None, None, false, None).unwrap();
        assert_eq!(preview.previous_date_format.as_deref(), Some("MM/DD/YYYY"));
        assert_eq!(preview.date_format, "MM/DD/YYYY");
    }

    #[test]
    fn descending_file_is_stored_oldest_first() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // Newest-first file (incl. a shared date): row id must end up
        // chronological so the per-row balance chains correctly downstream.
        commit(
            &mut conn,
            acct,
            "Date,Payee,Amount\n\
             2026-06-03,C,-3.00\n\
             2026-06-02,B2,-2.50\n\
             2026-06-02,B1,-2.00\n\
             2026-06-01,A,-1.00\n",
        );
        let dates: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT date FROM transactions ORDER BY id ASC")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(
            dates,
            vec!["2026-06-01", "2026-06-02", "2026-06-02", "2026-06-03"]
        );
    }

    #[test]
    fn rules_set_suggestion_in_preview_and_category_on_commit() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let petrol = categories::create_impl(
            &mut conn,
            CategoryFields {
                name: "Petrol".into(),
                kind: "expense".into(),
                group_id: None,
            },
        )
        .unwrap()
        .id;
        // outflow > $20 AND description contains "bp" -> Petrol
        rules::create_impl(
            &mut conn,
            RuleFields {
                name: "Petrol".into(),
                category_id: Some(petrol),
                tree: RuleNode::Group {
                    operator: BoolOp::And,
                    children: vec![
                        RuleNode::Comparison {
                            field: TargetField::Outflow,
                            op: CompareOp::Gt,
                            value: "2000".into(),
                        },
                        RuleNode::Comparison {
                            field: TargetField::Description,
                            op: CompareOp::Contains,
                            value: "bp".into(),
                        },
                    ],
                },
                enabled: true,
            },
            None,
        )
        .unwrap();

        let csv = "Date,Payee,Amount\n2026-06-01,BP CONNECT,-45.20\n2026-06-02,BP CONNECT,-7.11\n";
        let preview =
            preview_impl(&conn, acct, "bank.csv".into(), csv.into(), Some(ISO.into()), None, false, None).unwrap();
        // The >$20 BP row gets the suggestion; the $7.11 one does not.
        let big = preview.rows.iter().find(|r| r.amount == -4520).unwrap();
        let small = preview.rows.iter().find(|r| r.amount == -711).unwrap();
        assert_eq!(big.suggested_category_id, Some(petrol));
        assert_eq!(small.suggested_category_id, None);

        commit(&mut conn, acct, csv);
        let categorised: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM transactions WHERE category_id = ?1",
                params![petrol],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(categorised, 1);

        // Undoing the import clears the categorisation with it.
        undo(&mut conn).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM transactions"), 0);
    }

    #[test]
    fn ascending_file_keeps_its_order() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        commit(
            &mut conn,
            acct,
            "Date,Payee,Amount\n2026-06-01,A,-1.00\n2026-06-02,B,-2.00\n2026-06-03,C,-3.00\n",
        );
        let dates: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT date FROM transactions ORDER BY id ASC")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(dates, vec!["2026-06-01", "2026-06-02", "2026-06-03"]);
    }

    // A loan statement in the "amount owed" convention: balances are positive and
    // a debit (interest) *raises* the balance while a credit (repayment) lowers it
    // — the opposite of our convention.
    const LOAN_CSV: &str = "Date,Payee,Amount,Balance\n\
        2026-01-01,Interest,-10.00,1010.00\n\
        2026-02-01,Repayment,200.00,810.00\n\
        2026-03-01,Repayment,200.00,610.00\n";

    fn opening_amount(conn: &Connection) -> i64 {
        conn.query_row(
            "SELECT amount FROM transactions WHERE description = ?1",
            params![seed::OPENING_BALANCE_CATEGORY],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn liability_balance_is_auto_detected_and_negates_balances() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);

        let preview =
            preview_impl(&conn, acct, "bank.csv".into(), LOAN_CSV.into(), Some(ISO.into()), None, false, None)
                .unwrap();
        assert!(preview.has_balance_column);
        assert!(preview.liability_balance_detected);
        assert!(preview.liability_balance);
        // Balances are flipped into our convention (negative = you owe).
        let interest = preview.rows.iter().find(|r| r.amount == -1000).unwrap();
        assert_eq!(interest.balance, Some(-101000));

        commit(&mut conn, acct, LOAN_CSV);
        // The synthesized opening is negative — you owe ~$1000 at the start.
        assert_eq!(opening_amount(&conn), -100000);
        // Repaying it walks the balance *up* toward zero, not further negative.
        let latest: i64 = conn
            .query_row(
                "SELECT amount FROM transactions ORDER BY date DESC, id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(latest, 20000); // a +$200 repayment, unchanged
    }

    #[test]
    fn normal_balance_is_not_flagged_as_liability() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let csv = "Date,Payee,Amount,Balance\n\
            2026-01-01,Deposit,100.00,1100.00\n\
            2026-02-01,Coffee,-5.00,1095.00\n";
        let preview =
            preview_impl(&conn, acct, "bank.csv".into(), csv.into(), Some(ISO.into()), None, false, None)
                .unwrap();
        assert!(preview.has_balance_column);
        assert!(!preview.liability_balance_detected);
        assert!(!preview.liability_balance);
        // Balances pass through unchanged.
        let deposit = preview.rows.iter().find(|r| r.amount == 10000).unwrap();
        assert_eq!(deposit.balance, Some(110000));
    }

    #[test]
    fn liability_balance_override_beats_detection() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        // Force OFF on a loan file that would auto-detect ON: balances stay positive.
        let off =
            preview_impl(&conn, acct, "bank.csv".into(), LOAN_CSV.into(), Some(ISO.into()), Some(false), false, None)
                .unwrap();
        assert!(off.liability_balance_detected);
        assert!(!off.liability_balance);
        let interest = off.rows.iter().find(|r| r.amount == -1000).unwrap();
        assert_eq!(interest.balance, Some(101000));
    }

    #[test]
    fn detect_liability_balance_ignores_files_without_a_balance_column() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let csv = "Date,Payee,Amount\n2026-01-01,A,-1.00\n2026-02-01,B,2.00\n";
        let preview =
            preview_impl(&conn, acct, "bank.csv".into(), csv.into(), Some(ISO.into()), None, false, None)
                .unwrap();
        assert!(!preview.has_balance_column);
        assert!(!preview.liability_balance_detected);
        assert!(!preview.liability_balance);
    }

    #[test]
    fn crypto_account_imports_at_8_decimals() {
        let mut conn = open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES ('Wallet', 'crypto', 'BTC', datetime('now'))",
            [],
        )
        .unwrap();
        let acct = conn.last_insert_rowid();

        let csv = "Date,Description,Amount\n\
                   2026-01-01,Buy,0.05230000\n\
                   2026-02-01,Spend,-0.50\n";
        let result = commit(&mut conn, acct, csv);
        assert_eq!(result.imported_count, 2);

        let amounts: Vec<i64> = {
            let mut stmt = conn
                .prepare(
                    "SELECT amount FROM transactions WHERE account_id = ?1
                       AND import_batch_id IS NOT NULL ORDER BY date",
                )
                .unwrap();
            stmt.query_map([acct], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        // Satoshi-style minor units: 0.0523 BTC → 5_230_000.
        assert_eq!(amounts, vec![5_230_000, -50_000_000]);

        // The same file on a fiat account parses at 2 decimals (and truncates),
        // proving the scale comes from the account.
        let fiat = seed_named_account(&mut conn, "Fiat");
        let result = commit(&mut conn, fiat, csv);
        assert_eq!(result.imported_count, 2);
        let fiat_amounts: Vec<i64> = {
            let mut stmt = conn
                .prepare(
                    "SELECT amount FROM transactions WHERE account_id = ?1
                       AND import_batch_id IS NOT NULL ORDER BY date",
                )
                .unwrap();
            stmt.query_map([fiat], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(fiat_amounts, vec![5, -50]);
    }

    fn seed_super_account(conn: &mut Connection, name: &str) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES (?1, 'super', 'AUD', datetime('now'))",
            [name],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    #[test]
    fn australian_super_format_maps_columns_and_is_idempotent() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_super_account(&mut conn, "Super");

        // Tab-delimited, with the real amount in the final Total Amount column and
        // Title/Description joined into the description. The breakdown column
        // (SG Contributions) is ignored.
        let content = "Date\tCategory\tTitle\tDescription\tSG Contributions\tTotal Amount\n\
                       2025-07-25\tINSURANCE\tInsurance - Premium\tDeath\t\t-6.14\n\
                       2025-12-08\tCONTRIBUTIONS\tContribution - Personal\t\t20000\t20000\n";

        let preview = preview_impl(
            &conn,
            acct,
            "super.csv".into(),
            content.into(),
            None,
            None,
            false,
            Some("australian-super".into()),
        )
        .unwrap();
        assert_eq!(preview.new_count, 2);

        let premium = preview.rows.iter().find(|r| r.line_no == 2).unwrap();
        assert_eq!(
            premium.description.as_deref(),
            Some("Insurance - Premium - Death")
        );
        assert_eq!(premium.amount, -614);

        // No detail column → description is just the title.
        let contribution = preview.rows.iter().find(|r| r.line_no == 3).unwrap();
        assert_eq!(
            contribution.description.as_deref(),
            Some("Contribution - Personal")
        );
        assert_eq!(contribution.amount, 2_000_000);

        // Commit, then re-import the same file: the second run is a no-op (dedup).
        let res = commit_impl(
            &mut conn,
            acct,
            "super.csv".into(),
            content.into(),
            ISO.into(),
            None,
            None,
            false,
            Some("australian-super".into()),
        )
        .unwrap();
        assert_eq!(res.imported_count, 2);

        let again = commit_impl(
            &mut conn,
            acct,
            "super.csv".into(),
            content.into(),
            ISO.into(),
            None,
            None,
            false,
            Some("australian-super".into()),
        )
        .unwrap();
        assert_eq!(again.imported_count, 0);
        assert_eq!(again.duplicate_count, 2);
    }
}
