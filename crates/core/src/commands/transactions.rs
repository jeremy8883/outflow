use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension, Row};
use serde::Serialize;

use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::commands::seed;
use crate::commands::validate;
use crate::error::{AppError, AppResult};
use crate::models::{Transaction, TransactionFields};

/// The account's Opening Balance category id, if it exists yet.
fn opening_category_id(conn: &Connection) -> AppResult<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM categories WHERE name = ?1 LIMIT 1",
            params![seed::OPENING_BALANCE_CATEGORY],
            |r| r.get(0),
        )
        .optional()?)
}

/// Build the ops to keep an account's Opening Balance row chronologically first.
/// If a row dated `new_earliest_date` would land before the opening, the opening
/// moves back to that date; for a balance-affecting insert, `absorb` (the new
/// row's amount) is shaved off the opening so the current balance is unchanged
/// (pass 0 for a pure date move, e.g. re-dating an existing row). A still-zero
/// opening is an unestablished placeholder, so it only ever moves date — letting
/// a fresh account's first entries build the balance up. Returns empty ops when
/// there's no opening (e.g. an account created outside the normal flow) or it's
/// already first, so callers can always splice the result in unconditionally.
fn reposition_opening_ops(
    conn: &Connection,
    account_id: i64,
    new_earliest_date: &str,
    absorb: i64,
) -> AppResult<(Vec<Op>, Vec<Op>)> {
    let empty = (Vec::new(), Vec::new());
    let Some(cat) = opening_category_id(conn)? else {
        return Ok(empty);
    };
    let row = conn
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
        .optional()?;
    let Some((id, date, amount, category_id, description, notes, owner_id)) = row else {
        return Ok(empty);
    };
    if new_earliest_date >= date.as_str() {
        return Ok(empty);
    }
    let new_amount = if amount == 0 { 0 } else { amount - absorb };
    let forward = vec![Op::UpdateTransaction {
        id,
        fields: TransactionFields {
            date: new_earliest_date.to_string(),
            amount: new_amount,
            account_id,
            category_id,
            description: description.clone(),
            notes: notes.clone(),
            owner_id,
        },
    }];
    let inverse = vec![Op::UpdateTransaction {
        id,
        fields: TransactionFields {
            date,
            amount,
            account_id,
            category_id,
            description,
            notes,
            owner_id,
        },
    }];
    Ok((forward, inverse))
}

pub(crate) fn row_to_transaction(r: &Row) -> rusqlite::Result<Transaction> {
    Ok(Transaction {
        id: r.get(0)?,
        date: r.get(1)?,
        amount: r.get(2)?,
        account_id: r.get(3)?,
        category_id: r.get(4)?,
        description: r.get(5)?,
        notes: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        import_batch_id: r.get(9)?,
        import_hash: r.get(10)?,
        balance: r.get(11)?,
        statement_date: r.get(12)?,
        is_pending: r.get(13)?,
        owner_id: r.get(14)?,
        captured_at: r.get(15)?,
    })
}

pub(crate) const SELECT_COLS: &str =
    "id, date, amount, account_id, category_id, description, notes, \
     created_at, updated_at, import_batch_id, import_hash, balance, \
     statement_date, is_pending, owner_id, captured_at";

/// Append the shared transaction filters onto an existing `WHERE 1=1` clause,
/// collecting bound params in order. Used by both the full list and the paged
/// query so they filter identically — keep them in lockstep here.
#[allow(clippy::too_many_arguments)]
fn append_filters(
    sql: &mut String,
    p: &mut Vec<Value>,
    account_id: Option<i64>,
    account_ids: &[i64],
    from: Option<String>,
    to: Option<String>,
    category_id: Option<i64>,
    uncategorized: Option<bool>,
    search: Option<String>,
    min_amount: Option<i64>,
    max_amount: Option<i64>,
    exclude_investment: bool,
) {
    if let Some(aid) = account_id {
        sql.push_str(" AND account_id = ?");
        p.push(Value::Integer(aid));
    }
    // Multi-account restriction (e.g. the Reports drill-down over several selected
    // accounts). Independent of the single `account_id` above; an empty slice adds
    // no predicate.
    if !account_ids.is_empty() {
        let placeholders = vec!["?"; account_ids.len()].join(", ");
        sql.push_str(&format!(" AND account_id IN ({placeholders})"));
        for id in account_ids {
            p.push(Value::Integer(*id));
        }
    }
    if let Some(f) = from {
        sql.push_str(" AND date >= ?");
        p.push(Value::Text(f));
    }
    if let Some(t) = to {
        sql.push_str(" AND date <= ?");
        p.push(Value::Text(t));
    }
    // "Uncategorized" wins over a specific category id (the UI sends one or the
    // other, never both) — it selects rows with no category at all.
    if uncategorized == Some(true) {
        sql.push_str(" AND category_id IS NULL");
    } else if let Some(cid) = category_id {
        sql.push_str(" AND category_id = ?");
        p.push(Value::Integer(cid));
    }
    // "All words" search: the description must contain every whitespace-separated
    // term (each a case-insensitive ASCII substring), in any order — so "coffee
    // corner" matches "Corner cafe COFFEE". Each term is its own LIKE; a NULL
    // description never matches LIKE, which is the right behaviour for a search.
    if let Some(s) = search {
        for word in s.split_whitespace() {
            sql.push_str(" AND description LIKE '%' || ? || '%'");
            p.push(Value::Text(word.to_string()));
        }
    }
    // Amount filters match on the *magnitude* (`ABS(amount)`), so a single
    // "between $10 and $50" window catches both a $25 expense (stored -2500) and
    // a $25 deposit (+2500). Bounds are inclusive cents; an absent bound is open.
    if let Some(min) = min_amount {
        sql.push_str(" AND ABS(amount) >= ?");
        p.push(Value::Integer(min));
    }
    if let Some(max) = max_amount {
        sql.push_str(" AND ABS(amount) <= ?");
        p.push(Value::Integer(max));
    }
    // Drop rows belonging to investment accounts — the Reports drill-down sets
    // this so its transaction preview matches the cash-flow aggregations (which
    // exclude the same kinds via reports::push_investment_exclusion). Subquery
    // rather than a join: this WHERE is shared by queries that don't alias
    // `accounts`.
    if exclude_investment {
        sql.push_str(&format!(
            " AND account_id NOT IN (SELECT id FROM accounts WHERE kind IN ({}))",
            validate::investment_kinds_sql()
        ));
    }
}

#[allow(clippy::too_many_arguments)]
pub fn list_impl(
    conn: &Connection,
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    category_id: Option<i64>,
    uncategorized: Option<bool>,
    search: Option<String>,
    min_amount: Option<i64>,
    max_amount: Option<i64>,
    exclude_investment: bool,
) -> AppResult<Vec<Transaction>> {
    let mut sql = format!("SELECT {SELECT_COLS} FROM transactions WHERE 1=1");
    let mut p: Vec<Value> = Vec::new();
    append_filters(
        &mut sql,
        &mut p,
        account_id,
        &[], // single-account only; multi-account lives on the paged query
        from,
        to,
        category_id,
        uncategorized,
        search,
        min_amount,
        max_amount,
        exclude_investment,
    );
    sql.push_str(" ORDER BY date DESC, id DESC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(p), row_to_transaction)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// Fetch a specific set of transactions by id, newest first. Backs the
/// selection-driven AI categorisation flow, which categorises exactly the rows
/// the user checked — so, unlike `list_impl`, there's no filtering and no
/// uncategorised/rule skipping. Unknown ids are silently dropped; empty input
/// yields an empty vec.
pub fn list_by_ids_impl(conn: &Connection, ids: &[i64]) -> AppResult<Vec<Transaction>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; ids.len()].join(", ");
    let sql = format!(
        "SELECT {SELECT_COLS} FROM transactions WHERE id IN ({placeholders}) \
         ORDER BY date DESC, id DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(ids.iter().copied()), row_to_transaction)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// One page of transactions plus the total count of rows matching the filter
/// (ignoring limit/offset), so the UI can render a pager.
#[derive(Debug, Clone, Serialize)]
pub struct TransactionPage {
    pub rows: Vec<Transaction>,
    pub total: i64,
}

/// Map a UI sort key to a fixed, safe `ORDER BY` expression. Never interpolate
/// the raw client string into SQL — only these allow-listed expressions are
/// emitted. Unknown/absent keys fall back to date.
fn order_by_expr(sort: Option<&str>) -> &'static str {
    match sort {
        Some("description") => "description",
        Some("amount") => "amount",
        // Sort by the linked category's name via a correlated lookup, so we
        // don't have to join (and risk ambiguous columns against SELECT_COLS).
        Some("category") => "(SELECT name FROM categories WHERE id = transactions.category_id)",
        _ => "date",
    }
}

/// A single, server-paged + sorted slice of the filtered transactions. The
/// filter half is identical to `list_impl`; this adds ordering and a window.
#[allow(clippy::too_many_arguments)]
pub fn list_page_impl(
    conn: &Connection,
    account_id: Option<i64>,
    account_ids: &[i64],
    from: Option<String>,
    to: Option<String>,
    category_id: Option<i64>,
    uncategorized: Option<bool>,
    search: Option<String>,
    min_amount: Option<i64>,
    max_amount: Option<i64>,
    exclude_investment: bool,
    sort: Option<String>,
    dir: Option<String>,
    limit: i64,
    offset: i64,
) -> AppResult<TransactionPage> {
    // Build the shared WHERE once, then reuse its params for both the count and
    // the page query.
    let mut where_sql = String::from(" WHERE 1=1");
    let mut p: Vec<Value> = Vec::new();
    append_filters(
        &mut where_sql,
        &mut p,
        account_id,
        account_ids,
        from,
        to,
        category_id,
        uncategorized,
        search,
        min_amount,
        max_amount,
        exclude_investment,
    );

    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM transactions{where_sql}"),
        params_from_iter(p.iter().cloned()),
        |r| r.get(0),
    )?;

    let order = order_by_expr(sort.as_deref());
    let dir_sql = if dir.as_deref() == Some("asc") { "ASC" } else { "DESC" };
    // `id DESC` is a stable tiebreaker so equal sort keys page deterministically.
    let sql = format!(
        "SELECT {SELECT_COLS} FROM transactions{where_sql} \
         ORDER BY {order} {dir_sql}, id DESC LIMIT ? OFFSET ?"
    );
    p.push(Value::Integer(limit));
    p.push(Value::Integer(offset));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(params_from_iter(p), row_to_transaction)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(TransactionPage { rows, total })
}

pub fn create_impl(
    conn: &mut Connection,
    fields: TransactionFields,
) -> AppResult<Transaction> {
    validate::transaction_fields(&fields)?;
    let tx = conn.transaction()?;
    let id = next_id_in(&tx, "transactions")?;
    let now = now_in(&tx)?;
    let row = Transaction {
        id,
        date: fields.date,
        amount: fields.amount,
        account_id: fields.account_id,
        category_id: fields.category_id,
        description: fields.description,
        notes: fields.notes,
        created_at: now.clone(),
        updated_at: now,
        import_batch_id: None,
        import_hash: None,
        balance: None,
        statement_date: None,
        is_pending: false,
        owner_id: fields.owner_id,
        captured_at: None,
    };
    // A backdated entry would otherwise strand the opening; pull it back and
    // absorb the new amount so the current balance holds. No-op for a normal
    // (after-opening) entry or an account without an opening.
    let (open_fwd, open_inv) =
        reposition_opening_ops(&tx, row.account_id, &row.date, row.amount)?;
    let mut forward = vec![Op::CreateTransaction { row: row.clone() }];
    forward.extend(open_fwd);
    let mut inverse = open_inv;
    inverse.push(Op::DeleteTransaction { id });
    apply_in_tx(&tx, "transaction.create", &forward, &inverse)?;
    tx.commit()?;
    Ok(row)
}

pub fn update_impl(
    conn: &mut Connection,
    id: i64,
    fields: TransactionFields,
) -> AppResult<Transaction> {
    validate::transaction_fields(&fields)?;
    let tx = conn.transaction()?;
    let old: TransactionFields = tx.query_row(
        "SELECT date, amount, account_id, category_id, description, notes, owner_id
           FROM transactions WHERE id = ?1",
        params![id],
        |r| {
            Ok(TransactionFields {
                date: r.get(0)?,
                amount: r.get(1)?,
                account_id: r.get(2)?,
                category_id: r.get(3)?,
                description: r.get(4)?,
                notes: r.get(5)?,
                owner_id: r.get(6)?,
            })
        },
    )?;
    let opening_cat = opening_category_id(&tx)?;
    let is_opening = opening_cat.is_some() && old.category_id == opening_cat;

    let mut forward = vec![Op::UpdateTransaction {
        id,
        fields: fields.clone(),
    }];
    let mut inverse = vec![Op::UpdateTransaction {
        id,
        fields: old.clone(),
    }];

    if is_opening {
        // The opening row's amount and date are the user's to set (e.g. aligning
        // the opening with when the account really started), but its category is
        // system-managed — it must stay in the Opening Balance category.
        if fields.category_id != old.category_id {
            return Err(AppError::Invalid(
                "the opening balance's category is managed automatically".into(),
            ));
        }
        // The opening must remain the ledger's first row (the balance model
        // anchors on it), so it can't be dated after the earliest other posted
        // row. Pending rows don't ground the ledger, so they don't constrain it.
        if fields.date != old.date {
            // MIN over no rows yields a single NULL row, so this reads as None for
            // an account whose only row is the opening.
            let earliest: Option<String> = tx.query_row(
                "SELECT MIN(date) FROM transactions \
                 WHERE account_id = ?1 AND id <> ?2 AND is_pending = 0",
                params![old.account_id, id],
                |r| r.get(0),
            )?;
            if let Some(earliest) = earliest {
                if fields.date > earliest {
                    return Err(AppError::Invalid(format!(
                        "the opening balance must be on or before the first transaction ({earliest})"
                    )));
                }
            }
        }
    } else {
        // Re-dating an ordinary row before the opening pulls the opening back to
        // stay first. The row's amount is unchanged, so the balance is too —
        // hence absorb 0. Opening restore goes first in the inverse.
        let (open_fwd, open_inv) =
            reposition_opening_ops(&tx, fields.account_id, &fields.date, 0)?;
        forward.extend(open_fwd);
        let mut combined = open_inv;
        combined.append(&mut inverse);
        inverse = combined;
    }

    apply_in_tx(&tx, "transaction.update", &forward, &inverse)?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM transactions WHERE id = ?1"),
        params![id],
        row_to_transaction,
    )?;
    tx.commit()?;
    Ok(row)
}

pub fn delete_impl(conn: &mut Connection, id: i64) -> AppResult<()> {
    let tx = conn.transaction()?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM transactions WHERE id = ?1"),
        params![id],
        row_to_transaction,
    )?;
    let opening_cat = opening_category_id(&tx)?;
    if opening_cat.is_some() && row.category_id == opening_cat {
        return Err(AppError::Invalid(
            "the opening balance can't be deleted".into(),
        ));
    }
    apply_in_tx(
        &tx,
        "transaction.delete",
        &vec![Op::DeleteTransaction { id }],
        &vec![Op::CreateTransaction { row }],
    )?;
    tx.commit()?;
    Ok(())
}

/// Delete several transactions as a single undoable command. The whole batch
/// collapses into one `command_log` row, so one undo restores every row at
/// once (matching how the user selected and deleted them together).
pub fn delete_many_impl(conn: &mut Connection, ids: &[i64]) -> AppResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    let opening_cat = opening_category_id(&tx)?;
    let mut forward: Vec<Op> = Vec::with_capacity(ids.len());
    let mut inverse: Vec<Op> = Vec::with_capacity(ids.len());
    for &id in ids {
        let row = tx.query_row(
            &format!("SELECT {SELECT_COLS} FROM transactions WHERE id = ?1"),
            params![id],
            row_to_transaction,
        )?;
        if opening_cat.is_some() && row.category_id == opening_cat {
            return Err(AppError::Invalid(
                "the opening balance can't be deleted".into(),
            ));
        }
        forward.push(Op::DeleteTransaction { id });
        inverse.push(Op::CreateTransaction { row });
    }
    // Count appended so undo/redo can read "Delete N transactions".
    apply_in_tx(&tx, &format!("transaction.delete_many:{}", ids.len()), &forward, &inverse)?;
    tx.commit()?;
    Ok(())
}

/// One transaction-to-category assignment for [`set_category_many_impl`]. The
/// wire shape the frontend's AI-categorisation flow sends after resolving each
/// suggestion to a concrete (possibly just-created) category id.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct CategoryAssignment {
    pub transaction_id: i64,
    pub category_id: i64,
    /// Optional note to set alongside the category. `None` (the default, and what
    /// the category-only flow always sends) leaves the existing note untouched;
    /// `Some(_)` overwrites it (an empty string clears it). Sent by the AI flow
    /// when "also suggest notes" is enabled.
    #[serde(default)]
    pub notes: Option<String>,
}

/// Set the category on several transactions as a single undoable command — the
/// whole batch collapses into one `command_log` row, so one undo reverts every
/// assignment (matching how the user accepted them together). The inverse
/// captures each row's prior category, so undo restores the exact prior state
/// (whether that was uncategorised or a different category). An unknown id errors
/// out (the prior-category lookup finds no row) and rolls back the whole batch.
pub fn set_category_many_impl(
    conn: &mut Connection,
    assignments: &[CategoryAssignment],
) -> AppResult<usize> {
    if assignments.is_empty() {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    let mut forward: Vec<Op> = Vec::with_capacity(assignments.len());
    let mut inverse: Vec<Op> = Vec::with_capacity(assignments.len());
    for a in assignments {
        // Capture the prior category (and notes, when this assignment sets them)
        // in one read so undo restores the exact prior state. An unknown id has
        // no row here and errors out, rolling back the whole batch.
        let (old_category, old_notes): (Option<i64>, Option<String>) = tx.query_row(
            "SELECT category_id, notes FROM transactions WHERE id = ?1",
            params![a.transaction_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        forward.push(Op::SetTransactionCategory {
            id: a.transaction_id,
            category_id: Some(a.category_id),
        });
        inverse.push(Op::SetTransactionCategory {
            id: a.transaction_id,
            category_id: old_category,
        });
        if let Some(notes) = &a.notes {
            forward.push(Op::SetTransactionNotes {
                id: a.transaction_id,
                notes: Some(notes.clone()),
            });
            inverse.push(Op::SetTransactionNotes {
                id: a.transaction_id,
                notes: old_notes,
            });
        }
    }
    // Inverse must undo in reverse order of the forward ops.
    inverse.reverse();
    apply_in_tx(
        &tx,
        &format!("transaction.categorize:{}", assignments.len()),
        &forward,
        &inverse,
    )?;
    tx.commit()?;
    Ok(assignments.len())
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::accounts;
    use crate::commands::log::{redo, undo};
    use crate::db::open_in_memory;
    use crate::models::AccountFields;

    // A bare account with no Opening Balance row, so these CRUD tests assert on
    // exactly the rows they create. The opening-balance behaviour (created via
    // accounts::create_impl) has its own tests below and in the accounts/balance
    // modules.
    fn seed_account(conn: &mut Connection, name: &str) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES (?1, 'checking', 'AUD', datetime('now'))",
            params![name],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn real_account(conn: &mut Connection) -> i64 {
        accounts::create_impl(
            conn,
            AccountFields {
                name: "Real".to_string(),
                kind: "checking".to_string(),
                currency: "AUD".to_string(),
                wallet_address: None,
            },
        )
        .unwrap()
        .id
    }

    /// The opening row of an account created via `real_account`.
    fn opening_of(conn: &Connection, account_id: i64) -> Transaction {
        list_impl(conn, Some(account_id), None, None, None, None, None, None, None, false)
            .unwrap()
            .into_iter()
            .find(|t| t.description.as_deref() == Some("Opening Balance"))
            .unwrap()
    }

    fn fields_of(t: &Transaction) -> TransactionFields {
        TransactionFields {
            date: t.date.clone(),
            amount: t.amount,
            account_id: t.account_id,
            category_id: t.category_id,
            description: t.description.clone(),
            notes: t.notes.clone(),
            owner_id: t.owner_id,
        }
    }

    fn tf(date: &str, amount: i64, account_id: i64) -> TransactionFields {
        TransactionFields {
            date: date.to_string(),
            amount,
            account_id,
            category_id: None,
            description: None,
            notes: None,
            owner_id: None,
        }
    }

    #[test]
    fn create_persists_and_orders_date_desc_then_id_desc() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        create_impl(&mut conn, tf("2026-01-01", -100, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-03", -300, acct)).unwrap();
        let mid_a = create_impl(&mut conn, tf("2026-01-02", -200, acct)).unwrap();
        let mid_b = create_impl(&mut conn, tf("2026-01-02", -250, acct)).unwrap();

        let list = list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap();
        let dates: Vec<&str> = list.iter().map(|t| t.date.as_str()).collect();
        assert_eq!(dates, vec!["2026-01-03", "2026-01-02", "2026-01-02", "2026-01-01"]);
        assert_eq!(list[1].id, mid_b.id);
        assert_eq!(list[2].id, mid_a.id);
    }

    #[test]
    fn list_filters_by_account_and_date_range() {
        let mut conn = open_in_memory().unwrap();
        let a = seed_account(&mut conn, "A");
        let b = seed_account(&mut conn, "B");
        create_impl(&mut conn, tf("2026-01-01", -100, a)).unwrap();
        create_impl(&mut conn, tf("2026-02-01", -100, a)).unwrap();
        create_impl(&mut conn, tf("2026-03-01", -100, a)).unwrap();
        create_impl(&mut conn, tf("2026-02-15", -100, b)).unwrap();

        let only_a = list_impl(&conn, Some(a), None, None, None, None, None, None, None, false).unwrap();
        assert_eq!(only_a.len(), 3);

        let feb = list_impl(
            &conn,
            None,
            Some("2026-02-01".to_string()),
            Some("2026-02-28".to_string()),
            None,
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(feb.len(), 2);

        let only_a_feb = list_impl(
            &conn,
            Some(a),
            Some("2026-02-01".to_string()),
            Some("2026-02-28".to_string()),
            None,
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(only_a_feb.len(), 1);
        assert_eq!(only_a_feb[0].account_id, a);
    }

    #[test]
    fn list_filters_by_category_and_description_search() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        conn.execute(
            "INSERT INTO categories (name, kind, system) VALUES ('Food', 'expense', 0)",
            [],
        )
        .unwrap();
        let cat = conn.last_insert_rowid();

        let groceries = TransactionFields {
            description: Some("Woolworths groceries".to_string()),
            category_id: Some(cat),
            ..tf("2026-01-01", -100, acct)
        };
        create_impl(&mut conn, groceries).unwrap();
        let coffee = TransactionFields {
            description: Some("Corner cafe COFFEE".to_string()),
            ..tf("2026-01-02", -50, acct)
        };
        create_impl(&mut conn, coffee).unwrap();
        // No description, no category — shouldn't match either filter.
        create_impl(&mut conn, tf("2026-01-03", -25, acct)).unwrap();

        // Category filter narrows to the one categorised row.
        let by_cat = list_impl(&conn, None, None, None, Some(cat), None, None, None, None, false).unwrap();
        assert_eq!(by_cat.len(), 1);
        assert_eq!(by_cat[0].category_id, Some(cat));

        // Search is a case-insensitive substring on description.
        let by_search =
            list_impl(&conn, None, None, None, None, None, Some("coffee".to_string()), None, None, false)
                .unwrap();
        assert_eq!(by_search.len(), 1);
        assert_eq!(by_search[0].description.as_deref(), Some("Corner cafe COFFEE"));

        // Multi-word search requires *all* words, in any order.
        let all_words = list_impl(
            &conn,
            None,
            None,
            None,
            None,
            None,
            Some("coffee corner".to_string()),
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(all_words.len(), 1);
        assert_eq!(all_words[0].description.as_deref(), Some("Corner cafe COFFEE"));

        // A word that no single description contains alongside the others matches
        // nothing (the words AND together, they don't fall back to "any word").
        let no_match = list_impl(
            &conn,
            None,
            None,
            None,
            None,
            None,
            Some("coffee woolworths".to_string()),
            None,
            None,
            false,
        )
        .unwrap();
        assert!(no_match.is_empty());

        // Blank/whitespace search is ignored (all rows returned).
        let blank =
            list_impl(&conn, None, None, None, None, None, Some("  ".to_string()), None, None, false)
                .unwrap();
        assert_eq!(blank.len(), 3);

        // Filters compose: category AND search.
        let both = list_impl(
            &conn,
            None,
            None,
            None,
            Some(cat),
            None,
            Some("woolworths".to_string()),
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(both.len(), 1);
        let none = list_impl(
            &conn,
            None,
            None,
            None,
            Some(cat),
            None,
            Some("coffee".to_string()),
            None,
            None,
            false,
        )
        .unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn list_filters_by_uncategorized() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        conn.execute(
            "INSERT INTO categories (name, kind, system) VALUES ('Food', 'expense', 0)",
            [],
        )
        .unwrap();
        let cat = conn.last_insert_rowid();

        let categorised = TransactionFields {
            category_id: Some(cat),
            ..tf("2026-01-01", -100, acct)
        };
        create_impl(&mut conn, categorised).unwrap();
        // Two rows left without a category.
        create_impl(&mut conn, tf("2026-01-02", -50, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-03", -25, acct)).unwrap();

        // uncategorized = Some(true) returns only the null-category rows...
        let uncat = list_impl(&conn, None, None, None, None, Some(true), None, None, None, false).unwrap();
        assert_eq!(uncat.len(), 2);
        assert!(uncat.iter().all(|t| t.category_id.is_none()));

        // ...and wins over a category id if both are (defensively) supplied.
        let uncat_wins =
            list_impl(&conn, None, None, None, Some(cat), Some(true), None, None, None, false).unwrap();
        assert_eq!(uncat_wins.len(), 2);
    }

    #[test]
    fn list_filters_by_amount_magnitude() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        // Magnitudes: $5 out, $25 out, $50 *in*, $100 out.
        create_impl(&mut conn, tf("2026-01-01", -500, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-02", -2500, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-03", 5000, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-04", -10000, acct)).unwrap();

        let amounts = |min, max| {
            let mut a: Vec<i64> =
                list_impl(&conn, None, None, None, None, None, None, min, max, false)
                    .unwrap()
                    .iter()
                    .map(|t| t.amount)
                    .collect();
            a.sort();
            a
        };

        // Lower bound only: magnitude >= $10. Catches the $50 *inflow* too — the
        // filter is on ABS(amount), not the signed value.
        assert_eq!(amounts(Some(1000), None), vec![-10000, -2500, 5000]);
        // Upper bound only: magnitude <= $50.
        assert_eq!(amounts(None, Some(5000)), vec![-2500, -500, 5000]);
        // Both bounds are inclusive: [$25, $50] keeps the exact endpoints.
        assert_eq!(amounts(Some(2500), Some(5000)), vec![-2500, 5000]);
        // No bounds → no narrowing.
        assert_eq!(amounts(None, None).len(), 4);
    }

    #[test]
    fn list_page_paginates_with_total_and_respects_filters() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        for d in 1..=5 {
            create_impl(&mut conn, tf(&format!("2026-01-0{d}"), -(d as i64) * 100, acct)).unwrap();
        }

        // First page: 2 newest rows (date DESC), total reflects all 5.
        let page0 = list_page_impl(
            &conn, None, &[], None, None, None, None, None, None, None, false, None, None, 2, 0,
        )
        .unwrap();
        assert_eq!(page0.total, 5);
        assert_eq!(page0.rows.len(), 2);
        let dates: Vec<&str> = page0.rows.iter().map(|t| t.date.as_str()).collect();
        assert_eq!(dates, vec!["2026-01-05", "2026-01-04"]);

        // Last (partial) page returns the single remaining row.
        let page2 = list_page_impl(
            &conn, None, &[], None, None, None, None, None, None, None, false, None, None, 2, 4,
        )
        .unwrap();
        assert_eq!(page2.total, 5);
        assert_eq!(page2.rows.len(), 1);
        assert_eq!(page2.rows[0].date, "2026-01-01");

        // Filtering narrows the total too (date range → 2 rows).
        let filtered = list_page_impl(
            &conn,
            None,
            &[],
            Some("2026-01-04".to_string()),
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            None,
            None,
            10,
            0,
        )
        .unwrap();
        assert_eq!(filtered.total, 2);
        assert_eq!(filtered.rows.len(), 2);
    }

    #[test]
    fn list_page_exclude_investment_drops_investment_account_rows() {
        let mut conn = open_in_memory().unwrap();
        let cash = seed_account(&mut conn, "Cash");
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES ('Super', 'super', 'AUD', datetime('now'))",
            [],
        )
        .unwrap();
        let sup = conn.last_insert_rowid();
        create_impl(&mut conn, tf("2026-01-01", -100, cash)).unwrap();
        create_impl(&mut conn, tf("2026-01-02", 5000, sup)).unwrap();

        // Off: both rows (the default everywhere except the Reports drill-down).
        let all = list_page_impl(
            &conn, None, &[], None, None, None, None, None, None, None, false, None, None, 10, 0,
        )
        .unwrap();
        assert_eq!(all.total, 2);

        // On: the investment account's rows vanish from the page AND the total.
        let cash_only = list_page_impl(
            &conn, None, &[], None, None, None, None, None, None, None, true, None, None, 10, 0,
        )
        .unwrap();
        assert_eq!(cash_only.total, 1);
        assert_eq!(cash_only.rows[0].account_id, cash);
    }

    #[test]
    fn list_exclude_investment_drops_investment_account_rows() {
        let mut conn = open_in_memory().unwrap();
        let cash = seed_account(&mut conn, "Cash");
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES ('Super', 'super', 'AUD', datetime('now'))",
            [],
        )
        .unwrap();
        let sup = conn.last_insert_rowid();
        create_impl(&mut conn, tf("2026-01-01", -100, cash)).unwrap();
        create_impl(&mut conn, tf("2026-01-02", 5000, sup)).unwrap();

        // Off: every account's rows (the "All accounts" default before this flag).
        let all = list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap();
        assert_eq!(all.len(), 2);

        // On (the "All accounts" cash-flow view): the investment account drops out.
        let cash_only =
            list_impl(&conn, None, None, None, None, None, None, None, None, true).unwrap();
        assert!(cash_only.iter().all(|t| t.account_id == cash));

        // A specific investment account is still fully viewable — the frontend
        // only sets the exclusion for the no-account-selected roll-up, so a
        // selected account comes with exclude_investment = false.
        let sup_only =
            list_impl(&conn, Some(sup), None, None, None, None, None, None, None, false).unwrap();
        assert!(sup_only.iter().any(|t| t.account_id == sup));
    }

    #[test]
    fn list_page_sorts_by_amount_and_direction() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        create_impl(&mut conn, tf("2026-01-01", -300, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-02", -100, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-03", -200, acct)).unwrap();

        let asc = list_page_impl(
            &conn,
            None,
            &[],
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            Some("amount".to_string()),
            Some("asc".to_string()),
            10,
            0,
        )
        .unwrap();
        let amounts: Vec<i64> = asc.rows.iter().map(|t| t.amount).collect();
        assert_eq!(amounts, vec![-300, -200, -100]);

        let desc = list_page_impl(
            &conn,
            None,
            &[],
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            Some("amount".to_string()),
            Some("desc".to_string()),
            10,
            0,
        )
        .unwrap();
        let amounts: Vec<i64> = desc.rows.iter().map(|t| t.amount).collect();
        assert_eq!(amounts, vec![-100, -200, -300]);
    }

    #[test]
    fn update_round_trip_with_undo_redo() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        let t = create_impl(&mut conn, tf("2026-01-01", -100, acct)).unwrap();

        let new_fields = TransactionFields {
            date: "2026-01-05".to_string(),
            amount: -500,
            account_id: acct,
            category_id: None,
            description: Some("Updated".to_string()),
            notes: Some("note".to_string()),
            owner_id: None,
        };
        update_impl(&mut conn, t.id, new_fields.clone()).unwrap();

        let after = list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap()[0].clone();
        assert_eq!(after.amount, -500);
        assert_eq!(after.description.as_deref(), Some("Updated"));

        undo(&mut conn).unwrap();
        let restored = list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap()[0].clone();
        assert_eq!(restored.amount, -100);
        assert_eq!(restored.description, None);

        redo(&mut conn).unwrap();
        let redone = list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap()[0].clone();
        assert_eq!(redone.amount, -500);
        assert_eq!(redone.description.as_deref(), Some("Updated"));
    }

    #[test]
    fn delete_undo_restores_with_same_id() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        let t = create_impl(&mut conn, tf("2026-01-01", -100, acct)).unwrap();

        delete_impl(&mut conn, t.id).unwrap();
        assert!(list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap().is_empty());

        undo(&mut conn).unwrap();
        let list = list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, t.id);
        assert_eq!(list[0].amount, -100);
    }

    #[test]
    fn delete_many_is_one_undoable_batch() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        let a = create_impl(&mut conn, tf("2026-01-01", -100, acct)).unwrap();
        let b = create_impl(&mut conn, tf("2026-01-02", -200, acct)).unwrap();
        let c = create_impl(&mut conn, tf("2026-01-03", -300, acct)).unwrap();

        // Delete two of the three in one batch.
        delete_many_impl(&mut conn, &[a.id, c.id]).unwrap();
        let remaining = list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, b.id);

        // A single undo brings both back with their original ids/amounts.
        undo(&mut conn).unwrap();
        let restored = list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap();
        assert_eq!(restored.len(), 3);
        let by_id: std::collections::HashMap<i64, i64> =
            restored.iter().map(|t| (t.id, t.amount)).collect();
        assert_eq!(by_id.get(&a.id), Some(&-100));
        assert_eq!(by_id.get(&c.id), Some(&-300));

        // And a single redo deletes them again.
        redo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap().len(), 1);
    }

    #[test]
    fn delete_many_empty_is_noop() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        create_impl(&mut conn, tf("2026-01-01", -100, acct)).unwrap();
        delete_many_impl(&mut conn, &[]).unwrap();
        assert_eq!(list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap().len(), 1);
    }

    fn seed_category(conn: &Connection, name: &str) -> i64 {
        conn.execute(
            "INSERT INTO categories (name, kind, system) VALUES (?1, 'expense', 0)",
            params![name],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn category_of(conn: &Connection, id: i64) -> Option<i64> {
        conn.query_row(
            "SELECT category_id FROM transactions WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn notes_of(conn: &Connection, id: i64) -> Option<String> {
        conn.query_row(
            "SELECT notes FROM transactions WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn categorize_many_is_one_undoable_batch_restoring_prior_categories() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        let coffee = seed_category(&conn, "Coffee");
        let groceries = seed_category(&conn, "Groceries");

        // One uncategorised row and one already on Coffee.
        let a = create_impl(&mut conn, tf("2026-01-01", -100, acct)).unwrap();
        let b = create_impl(
            &mut conn,
            TransactionFields {
                category_id: Some(coffee),
                ..tf("2026-01-02", -200, acct)
            },
        )
        .unwrap();

        let changed = set_category_many_impl(
            &mut conn,
            &[
                CategoryAssignment { transaction_id: a.id, category_id: groceries, notes: None },
                CategoryAssignment { transaction_id: b.id, category_id: groceries, notes: None },
            ],
        )
        .unwrap();
        assert_eq!(changed, 2);
        assert_eq!(category_of(&conn, a.id), Some(groceries));
        assert_eq!(category_of(&conn, b.id), Some(groceries));

        // One undo restores each row's *prior* category (null and Coffee).
        undo(&mut conn).unwrap();
        assert_eq!(category_of(&conn, a.id), None);
        assert_eq!(category_of(&conn, b.id), Some(coffee));

        // And one redo re-applies the whole batch.
        redo(&mut conn).unwrap();
        assert_eq!(category_of(&conn, a.id), Some(groceries));
        assert_eq!(category_of(&conn, b.id), Some(groceries));
    }

    #[test]
    fn categorize_many_sets_notes_and_undo_restores_them() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        let groceries = seed_category(&conn, "Groceries");

        // One row with no note, one with an existing note.
        let a = create_impl(&mut conn, tf("2026-01-01", -100, acct)).unwrap();
        let b = create_impl(
            &mut conn,
            TransactionFields {
                notes: Some("keep me".to_string()),
                ..tf("2026-01-02", -200, acct)
            },
        )
        .unwrap();

        set_category_many_impl(
            &mut conn,
            &[
                CategoryAssignment {
                    transaction_id: a.id,
                    category_id: groceries,
                    notes: Some("from receipt 1".to_string()),
                },
                CategoryAssignment {
                    transaction_id: b.id,
                    category_id: groceries,
                    notes: Some("from receipt 2".to_string()),
                },
            ],
        )
        .unwrap();
        assert_eq!(notes_of(&conn, a.id).as_deref(), Some("from receipt 1"));
        assert_eq!(notes_of(&conn, b.id).as_deref(), Some("from receipt 2"));

        // One undo reverts category *and* notes to their prior state.
        undo(&mut conn).unwrap();
        assert_eq!(category_of(&conn, a.id), None);
        assert_eq!(notes_of(&conn, a.id), None);
        assert_eq!(notes_of(&conn, b.id).as_deref(), Some("keep me"));
    }

    #[test]
    fn categorize_many_empty_is_noop() {
        let mut conn = open_in_memory().unwrap();
        assert_eq!(set_category_many_impl(&mut conn, &[]).unwrap(), 0);
    }

    #[test]
    fn sequential_create_walks_back_through_undo_stack() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        create_impl(&mut conn, tf("2026-01-01", -100, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-02", -200, acct)).unwrap();
        create_impl(&mut conn, tf("2026-01-03", -300, acct)).unwrap();
        assert_eq!(list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap().len(), 3);

        undo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap().len(), 2);
        undo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap().len(), 1);
        undo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap().len(), 0);
    }

    fn account_total(conn: &Connection, account_id: i64) -> i64 {
        conn.query_row(
            "SELECT COALESCE(SUM(amount), 0) FROM transactions WHERE account_id = ?1",
            params![account_id],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn backdated_create_pulls_opening_back_and_keeps_balance() {
        let mut conn = open_in_memory().unwrap();
        let acct = real_account(&mut conn);
        let opening = opening_of(&conn, acct);
        // Establish a 1000.00 starting balance (editing the amount is allowed).
        update_impl(
            &mut conn,
            opening.id,
            TransactionFields { amount: 100000, ..fields_of(&opening) },
        )
        .unwrap();
        assert_eq!(account_total(&conn, acct), 100000);

        // A backdated entry (before the opening's placeholder "today" date) pulls
        // the opening back to that date and is absorbed into it, so the current
        // balance is unchanged.
        create_impl(&mut conn, tf("2026-06-01", -3000, acct)).unwrap();
        assert_eq!(account_total(&conn, acct), 100000);
        let moved = opening_of(&conn, acct);
        assert_eq!(moved.date, "2026-06-01");
        assert_eq!(moved.amount, 103000);

        // Undo restores the opening and removes the entry.
        undo(&mut conn).unwrap();
        let restored = opening_of(&conn, acct);
        assert_eq!(restored.amount, 100000);
        assert_eq!(account_total(&conn, acct), 100000);
    }

    #[test]
    fn opening_balance_amount_and_date_editable_category_locked() {
        let mut conn = open_in_memory().unwrap();
        let acct = real_account(&mut conn);
        let opening = opening_of(&conn, acct);

        // Editing just the amount is fine.
        update_impl(
            &mut conn,
            opening.id,
            TransactionFields { amount: 50000, ..fields_of(&opening) },
        )
        .unwrap();

        // Moving the date earlier is now allowed — align the opening with when the
        // account really started (no other rows yet, so anything goes).
        let fields = fields_of(&opening_of(&conn, acct));
        update_impl(
            &mut conn,
            opening.id,
            TransactionFields { date: "2020-01-01".into(), ..fields },
        )
        .unwrap();
        assert_eq!(opening_of(&conn, acct).date, "2020-01-01");

        // Changing its category is still rejected.
        let fields = fields_of(&opening_of(&conn, acct));
        assert!(update_impl(
            &mut conn,
            opening.id,
            TransactionFields { category_id: None, ..fields },
        )
        .is_err());

        // With a real transaction present, the opening can't be dated *after* it
        // (it must stay the ledger's first row)…
        create_impl(&mut conn, tf("2021-06-01", -3000, acct)).unwrap();
        let fields = fields_of(&opening_of(&conn, acct));
        assert!(update_impl(
            &mut conn,
            opening.id,
            TransactionFields { date: "2021-07-01".into(), ..fields },
        )
        .is_err());
        // …but dating it exactly on the first transaction is fine.
        let fields = fields_of(&opening_of(&conn, acct));
        update_impl(
            &mut conn,
            opening.id,
            TransactionFields { date: "2021-06-01".into(), ..fields },
        )
        .unwrap();
    }

    #[test]
    fn owner_round_trips_through_create_update_and_undo() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn, "Acct");
        let user = crate::commands::users::create_impl(&conn, "jeremy", None, "password123")
            .unwrap();

        // Create with an owner; it persists and comes back in reads.
        let t = create_impl(
            &mut conn,
            TransactionFields { owner_id: Some(user.id), ..tf("2026-01-01", -100, acct) },
        )
        .unwrap();
        assert_eq!(t.owner_id, Some(user.id));
        let read = list_impl(&conn, None, None, None, None, None, None, None, None, false)
            .unwrap()[0]
            .clone();
        assert_eq!(read.owner_id, Some(user.id));

        // Clearing the owner via update is undoable back to the attribution.
        update_impl(
            &mut conn,
            t.id,
            TransactionFields { owner_id: None, ..fields_of(&read) },
        )
        .unwrap();
        assert_eq!(
            list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap()[0]
                .owner_id,
            None
        );
        undo(&mut conn).unwrap();
        assert_eq!(
            list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap()[0]
                .owner_id,
            Some(user.id)
        );

        // Deleting the user clears the attribution in place (FK SET NULL) —
        // documented as not undoable (user deletion itself isn't).
        crate::commands::users::create_impl(&conn, "amy", None, "password123").unwrap();
        crate::commands::users::delete_impl(&conn, user.id).unwrap();
        assert_eq!(
            list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap()[0]
                .owner_id,
            None
        );
    }

    #[test]
    fn opening_balance_cannot_be_deleted() {
        let mut conn = open_in_memory().unwrap();
        let acct = real_account(&mut conn);
        let opening = opening_of(&conn, acct);
        assert!(delete_impl(&mut conn, opening.id).is_err());
        assert!(delete_many_impl(&mut conn, &[opening.id]).is_err());
    }
}
