use std::cell::Cell;

use rusqlite::{params, Connection, OptionalExtension, Transaction as SqlTx};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::models::*;

/// A primitive database mutation. Every user-level command (account.create,
/// transaction.update, etc.) is recorded in `command_log` as a forward `OpSeq`
/// and an inverse `OpSeq`. Undo executes the inverse; redo executes the forward.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Op {
    CreateAccount { row: Account },
    UpdateAccount { id: i64, fields: AccountFields },
    DeleteAccount { id: i64 },
    CreateCategory { row: Category },
    UpdateCategory { id: i64, fields: CategoryFields },
    DeleteCategory { id: i64 },
    CreateCategoryGroup { row: CategoryGroup },
    UpdateCategoryGroup { id: i64, fields: CategoryGroupFields },
    DeleteCategoryGroup { id: i64 },
    CreateTransaction { row: Transaction },
    UpdateTransaction { id: i64, fields: TransactionFields },
    DeleteTransaction { id: i64 },
    /// Re-links a transaction's category. Used when undoing a category delete
    /// to restore the `category_id` that the FK SET NULL cleared.
    SetTransactionCategory { id: i64, category_id: Option<i64> },
    /// Sets a transaction's notes without touching its other fields. Used by the
    /// AI categorisation flow when "also suggest notes" is on, so a suggestion
    /// can set the category and the note as one batched, undoable command.
    SetTransactionNotes { id: i64, notes: Option<String> },
    /// Re-links a category's group. Used when undoing a category group delete
    /// to restore the `group_id` that the FK SET NULL cleared.
    SetCategoryGroup { id: i64, group_id: Option<i64> },
    CreateImportBatch { row: ImportBatch },
    DeleteImportBatch { id: i64 },
    CreateRule { row: Rule },
    UpdateRule { id: i64, fields: RuleFields },
    DeleteRule { id: i64 },
    /// Moves a rule to a new evaluation position. Used by reorder and its undo.
    SetRulePosition { id: i64, position: i64 },
    /// Re-links a rule's category. Used when undoing a category delete to restore
    /// the `category_id` that the FK SET NULL cleared (mirrors
    /// `SetTransactionCategory`).
    SetRuleCategory { id: i64, category_id: Option<i64> },
}

pub type OpSeq = Vec<Op>;

/// What undo/redo would do next, so the UI can label its controls ("Undo: Edit
/// transaction") and gray them out. The labels are the raw `command` strings
/// recorded in `command_log` (e.g. "transaction.update"); the frontend maps them
/// to friendly text.
#[derive(Debug, Serialize)]
pub struct UndoStatus {
    pub can_undo: bool,
    pub undo_label: Option<String>,
    pub can_redo: bool,
    pub redo_label: Option<String>,
}

thread_local! {
    /// The user attributed to `command_log` rows written on this thread — the
    /// request context the adapter established via [`with_actor`].
    ///
    /// Ambient on purpose: "who is acting" is adapter/request context, not
    /// domain data, and threading an `actor` parameter through every `*_impl`
    /// signature (and their hundreds of test call sites) would pollute the
    /// whole command surface with an HTTP concern. A thread-local is sound
    /// here because commands are strictly synchronous: dispatch runs each one
    /// start-to-finish on a single blocking thread while holding the
    /// connection `Mutex` (a standing design rule — see "Don't reach for an
    /// async runtime to do DB work" in CLAUDE.md). If commands ever become
    /// async or internally threaded, this must be revisited.
    ///
    /// Unset (`None`) ⇒ `actor` is NULL: the CLI, tests, and any context with
    /// no signed-in user.
    static CURRENT_ACTOR: Cell<Option<i64>> = const { Cell::new(None) };
}

/// Run `f` with `command_log` rows attributed to `actor` (a `users.id`). The
/// previous value is restored when `f` returns — including on panic — so a
/// reused thread-pool thread never leaks one request's actor into the next.
pub fn with_actor<T>(actor: Option<i64>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<i64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT_ACTOR.with(|c| c.set(self.0));
        }
    }
    let prev = CURRENT_ACTOR.with(|c| c.replace(actor));
    let _restore = Restore(prev);
    f()
}

fn current_actor() -> Option<i64> {
    CURRENT_ACTOR.with(|c| c.get())
}

pub fn now_in(tx: &SqlTx) -> AppResult<String> {
    Ok(tx.query_row("SELECT datetime('now')", [], |r| r.get(0))?)
}

pub fn next_id_in(tx: &SqlTx, table: &str) -> AppResult<i64> {
    let sql = format!("SELECT COALESCE(MAX(id), 0) + 1 FROM {table}");
    Ok(tx.query_row(&sql, [], |r| r.get(0))?)
}

/// Building block called by every mutating user command. Runs inside the
/// caller's `SqlTx`: clears the redo future, executes the forward ops on the
/// state tables, records the entry in `command_log`, advances `head_seq`.
pub fn apply_in_tx(
    tx: &SqlTx,
    label: &str,
    forward: &OpSeq,
    inverse: &OpSeq,
) -> AppResult<()> {
    let head: i64 = tx.query_row(
        "SELECT head_seq FROM log_head WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    tx.execute("DELETE FROM command_log WHERE seq > ?1", params![head])?;
    for op in forward {
        execute_op(tx, op)?;
    }
    let forward_json = serde_json::to_string(forward)?;
    let inverse_json = serde_json::to_string(inverse)?;
    tx.execute(
        "INSERT INTO command_log (command, forward, inverse, actor) VALUES (?1, ?2, ?3, ?4)",
        params![label, forward_json, inverse_json, current_actor()],
    )?;
    let new_seq = tx.last_insert_rowid();
    tx.execute(
        "UPDATE log_head SET head_seq = ?1 WHERE id = 1",
        params![new_seq],
    )?;
    Ok(())
}

pub fn undo(conn: &mut Connection) -> AppResult<String> {
    let tx = conn.transaction()?;
    let head: i64 = tx.query_row(
        "SELECT head_seq FROM log_head WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    if head == 0 {
        return Err(AppError::NothingToUndo);
    }
    let (label, inverse_json): (String, String) = tx.query_row(
        "SELECT command, inverse FROM command_log WHERE seq = ?1",
        params![head],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let inverse: OpSeq = serde_json::from_str(&inverse_json)?;
    for op in &inverse {
        execute_op(&tx, op)?;
    }
    let prev: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM command_log WHERE seq < ?1",
        params![head],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE log_head SET head_seq = ?1 WHERE id = 1",
        params![prev],
    )?;
    tx.commit()?;
    Ok(label)
}

pub fn redo(conn: &mut Connection) -> AppResult<String> {
    let tx = conn.transaction()?;
    let head: i64 = tx.query_row(
        "SELECT head_seq FROM log_head WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    let next: Option<i64> = tx.query_row(
        "SELECT MIN(seq) FROM command_log WHERE seq > ?1",
        params![head],
        |r| r.get(0),
    )?;
    let next = next.ok_or(AppError::NothingToRedo)?;
    let (label, forward_json): (String, String) = tx.query_row(
        "SELECT command, forward FROM command_log WHERE seq = ?1",
        params![next],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let forward: OpSeq = serde_json::from_str(&forward_json)?;
    for op in &forward {
        execute_op(&tx, op)?;
    }
    tx.execute(
        "UPDATE log_head SET head_seq = ?1 WHERE id = 1",
        params![next],
    )?;
    tx.commit()?;
    Ok(label)
}

pub fn can_undo(conn: &Connection) -> AppResult<bool> {
    let head: i64 = conn.query_row(
        "SELECT head_seq FROM log_head WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    Ok(head > 0)
}

pub fn can_redo(conn: &Connection) -> AppResult<bool> {
    let head: i64 = conn.query_row(
        "SELECT head_seq FROM log_head WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    let exists: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM command_log WHERE seq > ?1)",
        params![head],
        |r| r.get(0),
    )?;
    Ok(exists == 1)
}

/// Peek at the labels of the commands undo and redo would act on next, without
/// mutating anything. `undo_label` is the command at `head_seq`; `redo_label`
/// is the next command above it.
pub fn status(conn: &Connection) -> AppResult<UndoStatus> {
    let head: i64 = conn.query_row(
        "SELECT head_seq FROM log_head WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    let undo_label: Option<String> = if head > 0 {
        conn.query_row(
            "SELECT command FROM command_log WHERE seq = ?1",
            params![head],
            |r| r.get(0),
        )
        .optional()?
    } else {
        None
    };
    let next: Option<i64> = conn.query_row(
        "SELECT MIN(seq) FROM command_log WHERE seq > ?1",
        params![head],
        |r| r.get(0),
    )?;
    let redo_label: Option<String> = match next {
        Some(seq) => conn
            .query_row(
                "SELECT command FROM command_log WHERE seq = ?1",
                params![seq],
                |r| r.get(0),
            )
            .optional()?,
        None => None,
    };
    Ok(UndoStatus {
        can_undo: undo_label.is_some(),
        undo_label,
        can_redo: redo_label.is_some(),
        redo_label,
    })
}


fn execute_op(tx: &SqlTx, op: &Op) -> AppResult<()> {
    match op {
        Op::CreateAccount { row } => {
            tx.execute(
                "INSERT INTO accounts (id, name, kind, currency, wallet_address, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![row.id, row.name, row.kind, row.currency, row.wallet_address, row.created_at],
            )?;
        }
        Op::UpdateAccount { id, fields } => {
            let changed = tx.execute(
                "UPDATE accounts SET name = ?1, kind = ?2, currency = ?3, wallet_address = ?4 WHERE id = ?5",
                params![fields.name, fields.kind, fields.currency, fields.wallet_address, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("account {id}")));
            }
        }
        Op::DeleteAccount { id } => {
            let changed = tx.execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("account {id}")));
            }
        }
        Op::CreateCategory { row } => {
            tx.execute(
                "INSERT INTO categories (id, name, kind, group_id, created_at, system)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![row.id, row.name, row.kind, row.group_id, row.created_at, row.system],
            )?;
        }
        Op::UpdateCategory { id, fields } => {
            let changed = tx.execute(
                "UPDATE categories SET name = ?1, kind = ?2, group_id = ?3 WHERE id = ?4",
                params![fields.name, fields.kind, fields.group_id, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("category {id}")));
            }
        }
        Op::DeleteCategory { id } => {
            let changed = tx.execute("DELETE FROM categories WHERE id = ?1", params![id])?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("category {id}")));
            }
        }
        Op::CreateCategoryGroup { row } => {
            tx.execute(
                "INSERT INTO category_groups (id, name, created_at) VALUES (?1, ?2, ?3)",
                params![row.id, row.name, row.created_at],
            )?;
        }
        Op::UpdateCategoryGroup { id, fields } => {
            let changed = tx.execute(
                "UPDATE category_groups SET name = ?1 WHERE id = ?2",
                params![fields.name, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("category group {id}")));
            }
        }
        Op::DeleteCategoryGroup { id } => {
            let changed = tx.execute("DELETE FROM category_groups WHERE id = ?1", params![id])?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("category group {id}")));
            }
        }
        Op::CreateTransaction { row } => {
            tx.execute(
                "INSERT INTO transactions
                   (id, date, amount, account_id, category_id, description, notes,
                    created_at, updated_at, import_batch_id, import_hash, balance,
                    statement_date, is_pending, owner_id, captured_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    row.id,
                    row.date,
                    row.amount,
                    row.account_id,
                    row.category_id,
                    row.description,
                    row.notes,
                    row.created_at,
                    row.updated_at,
                    row.import_batch_id,
                    row.import_hash,
                    row.balance,
                    row.statement_date,
                    row.is_pending,
                    row.owner_id,
                    row.captured_at,
                ],
            )?;
        }
        Op::UpdateTransaction { id, fields } => {
            let changed = tx.execute(
                "UPDATE transactions
                   SET date = ?1, amount = ?2, account_id = ?3, category_id = ?4,
                       description = ?5, notes = ?6, owner_id = ?7,
                       updated_at = datetime('now')
                 WHERE id = ?8",
                params![
                    fields.date,
                    fields.amount,
                    fields.account_id,
                    fields.category_id,
                    fields.description,
                    fields.notes,
                    fields.owner_id,
                    id,
                ],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("transaction {id}")));
            }
        }
        Op::DeleteTransaction { id } => {
            let changed = tx.execute("DELETE FROM transactions WHERE id = ?1", params![id])?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("transaction {id}")));
            }
        }
        Op::SetTransactionCategory { id, category_id } => {
            let changed = tx.execute(
                "UPDATE transactions SET category_id = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![category_id, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("transaction {id}")));
            }
        }
        Op::SetTransactionNotes { id, notes } => {
            let changed = tx.execute(
                "UPDATE transactions SET notes = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![notes, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("transaction {id}")));
            }
        }
        Op::SetCategoryGroup { id, group_id } => {
            let changed = tx.execute(
                "UPDATE categories SET group_id = ?1 WHERE id = ?2",
                params![group_id, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("category {id}")));
            }
        }
        Op::CreateImportBatch { row } => {
            tx.execute(
                "INSERT INTO import_batches
                   (id, account_id, filename, file_hash, format, date_format,
                    row_count, imported_count, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    row.id,
                    row.account_id,
                    row.filename,
                    row.file_hash,
                    row.format,
                    row.date_format,
                    row.row_count,
                    row.imported_count,
                    row.created_at,
                ],
            )?;
        }
        Op::DeleteImportBatch { id } => {
            let changed = tx.execute("DELETE FROM import_batches WHERE id = ?1", params![id])?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("import batch {id}")));
            }
        }
        Op::CreateRule { row } => {
            let tree = serde_json::to_string(&row.tree)?;
            tx.execute(
                "INSERT INTO rules (id, name, category_id, tree, enabled, position, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    row.id,
                    row.name,
                    row.category_id,
                    tree,
                    row.enabled,
                    row.position,
                    row.created_at,
                ],
            )?;
        }
        Op::UpdateRule { id, fields } => {
            let tree = serde_json::to_string(&fields.tree)?;
            let changed = tx.execute(
                "UPDATE rules SET name = ?1, category_id = ?2, tree = ?3, enabled = ?4 WHERE id = ?5",
                params![fields.name, fields.category_id, tree, fields.enabled, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("rule {id}")));
            }
        }
        Op::DeleteRule { id } => {
            let changed = tx.execute("DELETE FROM rules WHERE id = ?1", params![id])?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("rule {id}")));
            }
        }
        Op::SetRulePosition { id, position } => {
            let changed = tx.execute(
                "UPDATE rules SET position = ?1 WHERE id = ?2",
                params![position, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("rule {id}")));
            }
        }
        Op::SetRuleCategory { id, category_id } => {
            let changed = tx.execute(
                "UPDATE rules SET category_id = ?1 WHERE id = ?2",
                params![category_id, id],
            )?;
            if changed == 0 {
                return Err(AppError::NotFound(format!("rule {id}")));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_in_memory;

    fn sample_account(id: i64, name: &str) -> Account {
        Account {
            id,
            name: name.to_string(),
            kind: "checking".to_string(),
            currency: "AUD".to_string(),
            wallet_address: None,
            created_at: "2026-06-08 00:00:00".to_string(),
        }
    }

    fn apply<F>(conn: &mut Connection, label: &str, build: F) -> AppResult<()>
    where
        F: FnOnce(&SqlTx) -> AppResult<(OpSeq, OpSeq)>,
    {
        let tx = conn.transaction()?;
        let (forward, inverse) = build(&tx)?;
        apply_in_tx(&tx, label, &forward, &inverse)?;
        tx.commit()?;
        Ok(())
    }

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn head(conn: &Connection) -> i64 {
        conn.query_row("SELECT head_seq FROM log_head WHERE id = 1", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn create_then_undo_then_redo() {
        let mut conn = open_in_memory().unwrap();
        let row = sample_account(1, "Chequing");

        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: row.clone() }],
                vec![Op::DeleteAccount { id: row.id }],
            ))
        })
        .unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM accounts"), 1);
        assert_eq!(head(&conn), 1);

        let label = undo(&mut conn).unwrap();
        assert_eq!(label, "account.create");
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM accounts"), 0);
        assert_eq!(head(&conn), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM command_log"), 1);

        let label = redo(&mut conn).unwrap();
        assert_eq!(label, "account.create");
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM accounts"), 1);
        assert_eq!(head(&conn), 1);
    }

    #[test]
    fn update_undo_restores_old_fields() {
        let mut conn = open_in_memory().unwrap();
        let row = sample_account(1, "Chequing");
        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: row.clone() }],
                vec![Op::DeleteAccount { id: 1 }],
            ))
        })
        .unwrap();

        let new_fields = AccountFields {
            name: "Renamed".to_string(),
            kind: "savings".to_string(),
            currency: "USD".to_string(),
            wallet_address: None,
        };
        let old_fields = AccountFields {
            name: row.name.clone(),
            kind: row.kind.clone(),
            currency: row.currency.clone(),
            wallet_address: row.wallet_address.clone(),
        };
        apply(&mut conn, "account.update", |_| {
            Ok((
                vec![Op::UpdateAccount {
                    id: 1,
                    fields: new_fields.clone(),
                }],
                vec![Op::UpdateAccount {
                    id: 1,
                    fields: old_fields.clone(),
                }],
            ))
        })
        .unwrap();

        let (n, k): (String, String) = conn
            .query_row("SELECT name, kind FROM accounts WHERE id = 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((n.as_str(), k.as_str()), ("Renamed", "savings"));

        undo(&mut conn).unwrap();
        let (n, k): (String, String) = conn
            .query_row("SELECT name, kind FROM accounts WHERE id = 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((n.as_str(), k.as_str()), ("Chequing", "checking"));
    }

    #[test]
    fn new_mutation_after_undo_clears_redo_future() {
        let mut conn = open_in_memory().unwrap();
        let a = sample_account(1, "A");
        let b = sample_account(2, "B");

        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: a.clone() }],
                vec![Op::DeleteAccount { id: 1 }],
            ))
        })
        .unwrap();
        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: b.clone() }],
                vec![Op::DeleteAccount { id: 2 }],
            ))
        })
        .unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM command_log"), 2);

        undo(&mut conn).unwrap();
        assert!(can_redo(&conn).unwrap());

        let c = sample_account(3, "C");
        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: c.clone() }],
                vec![Op::DeleteAccount { id: 3 }],
            ))
        })
        .unwrap();

        assert!(!can_redo(&conn).unwrap());
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM command_log"), 2);
        let names: Vec<String> = conn
            .prepare("SELECT name FROM accounts ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(names, vec!["A".to_string(), "C".to_string()]);
    }

    #[test]
    fn can_undo_redo_flags() {
        let mut conn = open_in_memory().unwrap();
        assert!(!can_undo(&conn).unwrap());
        assert!(!can_redo(&conn).unwrap());

        let a = sample_account(1, "A");
        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: a }],
                vec![Op::DeleteAccount { id: 1 }],
            ))
        })
        .unwrap();
        assert!(can_undo(&conn).unwrap());
        assert!(!can_redo(&conn).unwrap());

        undo(&mut conn).unwrap();
        assert!(!can_undo(&conn).unwrap());
        assert!(can_redo(&conn).unwrap());
    }

    #[test]
    fn status_reports_next_undo_redo_labels() {
        let mut conn = open_in_memory().unwrap();
        let a = sample_account(1, "A");
        let b = sample_account(2, "B");

        // Nothing logged yet.
        let s = status(&conn).unwrap();
        assert!(!s.can_undo && s.undo_label.is_none());
        assert!(!s.can_redo && s.redo_label.is_none());

        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: a.clone() }],
                vec![Op::DeleteAccount { id: 1 }],
            ))
        })
        .unwrap();
        apply(&mut conn, "account.update", |_| {
            Ok((
                vec![Op::CreateAccount { row: b.clone() }],
                vec![Op::DeleteAccount { id: 2 }],
            ))
        })
        .unwrap();

        // Head is at the most recent command; undo would act on it, no redo yet.
        let s = status(&conn).unwrap();
        assert_eq!(s.undo_label.as_deref(), Some("account.update"));
        assert!(s.can_undo);
        assert!(!s.can_redo && s.redo_label.is_none());

        // After one undo, undo points at the older command and redo at the newer.
        undo(&mut conn).unwrap();
        let s = status(&conn).unwrap();
        assert_eq!(s.undo_label.as_deref(), Some("account.create"));
        assert_eq!(s.redo_label.as_deref(), Some("account.update"));
    }

    #[test]
    fn undo_at_zero_errors() {
        let mut conn = open_in_memory().unwrap();
        match undo(&mut conn) {
            Err(AppError::NothingToUndo) => {}
            other => panic!("expected NothingToUndo, got {other:?}"),
        }
    }

    fn logged_actor(conn: &Connection, seq: i64) -> Option<i64> {
        conn.query_row(
            "SELECT actor FROM command_log WHERE seq = ?1",
            params![seq],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn actor_context_attributes_log_rows() {
        let mut conn = open_in_memory().unwrap();
        let user = crate::commands::users::create_impl(&conn, "jeremy", None, "password123")
            .unwrap();

        // No context (CLI / tests) → NULL.
        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: sample_account(1, "A") }],
                vec![Op::DeleteAccount { id: 1 }],
            ))
        })
        .unwrap();
        assert_eq!(logged_actor(&conn, 1), None);

        // Inside with_actor → attributed.
        with_actor(Some(user.id), || {
            apply(&mut conn, "account.create", |_| {
                Ok((
                    vec![Op::CreateAccount { row: sample_account(2, "B") }],
                    vec![Op::DeleteAccount { id: 2 }],
                ))
            })
        })
        .unwrap();
        assert_eq!(logged_actor(&conn, 2), Some(user.id));

        // The context is scoped: restored (to None) after with_actor returns.
        apply(&mut conn, "account.create", |_| {
            Ok((
                vec![Op::CreateAccount { row: sample_account(3, "C") }],
                vec![Op::DeleteAccount { id: 3 }],
            ))
        })
        .unwrap();
        assert_eq!(logged_actor(&conn, 3), None);

        // Deleting the user nulls their attribution rather than orphaning it.
        crate::commands::users::create_impl(&conn, "amy", None, "password123").unwrap();
        crate::commands::users::delete_impl(&conn, user.id).unwrap();
        assert_eq!(logged_actor(&conn, 2), None);
    }

    #[test]
    fn with_actor_restores_previous_context_when_nested() {
        with_actor(Some(1), || {
            with_actor(Some(2), || {
                assert_eq!(current_actor(), Some(2));
            });
            assert_eq!(current_actor(), Some(1));
        });
        assert_eq!(current_actor(), None);
    }
}
