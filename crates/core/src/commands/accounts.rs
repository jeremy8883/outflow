use rusqlite::{params, Connection, Row};

use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::commands::seed;
use crate::commands::validate;
use crate::error::AppResult;
use crate::models::{Account, AccountFields, Transaction};

fn row_to_account(r: &Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        currency: r.get(3)?,
        wallet_address: r.get(4)?,
        created_at: r.get(5)?,
    })
}

const SELECT_COLS: &str = "id, name, kind, currency, wallet_address, created_at";

/// Blank wallet addresses collapse to NULL, and only crypto accounts keep one
/// at all — a kind change away from crypto drops the stale address.
fn normalize_wallet(kind: &str, wallet_address: Option<String>) -> Option<String> {
    if kind != "crypto" {
        return None;
    }
    wallet_address
        .map(|w| w.trim().to_string())
        .filter(|w| !w.is_empty())
}

pub fn list_impl(conn: &Connection) -> AppResult<Vec<Account>> {
    let sql = format!("SELECT {SELECT_COLS} FROM accounts ORDER BY name");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_account)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

pub fn create_impl(conn: &mut Connection, fields: AccountFields) -> AppResult<Account> {
    validate::account_fields(&fields)?;
    let tx = conn.transaction()?;
    let id = next_id_in(&tx, "accounts")?;
    let created_at = now_in(&tx)?;
    let row = Account {
        id,
        name: fields.name.trim().to_string(),
        wallet_address: normalize_wallet(&fields.kind, fields.wallet_address),
        kind: fields.kind,
        currency: fields.currency,
        created_at: created_at.clone(),
    };

    // Every account gets exactly one Opening Balance row up front. The ledger's
    // balance is SUM(amount), so a starting balance has to be a row — this is the
    // plug that anchors it. It begins at zero on today's date and is then
    // repositioned / re-grounded by imports and backdated entries (see
    // commands/import.rs and transactions::reposition_opening_ops); the user can
    // edit its amount but not delete it or move it. Its backing category is
    // permanent (ensured, not logged), like Correction — so undoing the
    // account-create drops the opening row but leaves the category behind.
    let opening_category_id = seed::ensure_opening_balance_category(&tx)?;
    let opening_id = next_id_in(&tx, "transactions")?;
    let today: String = tx.query_row("SELECT date('now')", [], |r| r.get(0))?;
    let opening = Transaction {
        id: opening_id,
        date: today,
        amount: 0,
        account_id: id,
        category_id: Some(opening_category_id),
        description: Some(seed::OPENING_BALANCE_CATEGORY.into()),
        notes: None,
        created_at: created_at.clone(),
        updated_at: created_at,
        import_batch_id: None,
        import_hash: None,
        balance: None,
        statement_date: None,
        is_pending: false,
        owner_id: None,
        captured_at: None,
    };

    apply_in_tx(
        &tx,
        "account.create",
        &vec![
            Op::CreateAccount { row: row.clone() },
            Op::CreateTransaction { row: opening },
        ],
        // Undo deletes the opening row before the account (FK), and leaves the
        // permanent Opening Balance category in place.
        &vec![
            Op::DeleteTransaction { id: opening_id },
            Op::DeleteAccount { id },
        ],
    )?;
    tx.commit()?;
    Ok(row)
}

pub fn update_impl(
    conn: &mut Connection,
    id: i64,
    fields: AccountFields,
) -> AppResult<Account> {
    validate::account_fields(&fields)?;
    let fields = AccountFields {
        name: fields.name.trim().to_string(),
        wallet_address: normalize_wallet(&fields.kind, fields.wallet_address),
        ..fields
    };
    let tx = conn.transaction()?;
    let old: AccountFields = tx.query_row(
        "SELECT name, kind, currency, wallet_address FROM accounts WHERE id = ?1",
        params![id],
        |r| {
            Ok(AccountFields {
                name: r.get(0)?,
                kind: r.get(1)?,
                currency: r.get(2)?,
                wallet_address: r.get(3)?,
            })
        },
    )?;
    apply_in_tx(
        &tx,
        "account.update",
        &vec![Op::UpdateAccount {
            id,
            fields: fields.clone(),
        }],
        &vec![Op::UpdateAccount { id, fields: old }],
    )?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM accounts WHERE id = ?1"),
        params![id],
        row_to_account,
    )?;
    tx.commit()?;
    Ok(row)
}

pub fn delete_impl(conn: &mut Connection, id: i64) -> AppResult<()> {
    let tx = conn.transaction()?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM accounts WHERE id = ?1"),
        params![id],
        row_to_account,
    )?;

    // Both transactions and import_batches reference the account with
    // ON DELETE RESTRICT, so they must be removed first — and recorded so the
    // whole thing is one undoable command. Delete transactions before batches
    // so removing a batch never SET NULLs a transaction we're about to delete
    // anyway (which would be an unrecorded mutation).
    let txns =
        crate::commands::transactions::list_impl(
            &tx,
            Some(id),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            false,
        )?;
    let batches = crate::commands::import::batches_for_account_in_tx(&tx, id)?;

    let mut forward: Vec<Op> =
        Vec::with_capacity(txns.len() + batches.len() + 1);
    let mut inverse: Vec<Op> =
        Vec::with_capacity(txns.len() + batches.len() + 1);

    for t in &txns {
        forward.push(Op::DeleteTransaction { id: t.id });
    }
    for b in &batches {
        forward.push(Op::DeleteImportBatch { id: b.id });
    }
    forward.push(Op::DeleteAccount { id });

    // Recreate parents before children so the FKs hold while undoing: account,
    // then its batches, then the transactions (which point at both).
    inverse.push(Op::CreateAccount { row });
    for b in batches {
        inverse.push(Op::CreateImportBatch { row: b });
    }
    for t in txns {
        inverse.push(Op::CreateTransaction { row: t });
    }

    apply_in_tx(&tx, "account.delete", &forward, &inverse)?;
    tx.commit()?;
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::log::{redo, undo};
    use crate::commands::transactions;
    use crate::db::open_in_memory;
    use crate::models::TransactionFields;

    fn af(name: &str, kind: &str) -> AccountFields {
        AccountFields {
            name: name.to_string(),
            kind: kind.to_string(),
            currency: "AUD".to_string(),
            wallet_address: None,
        }
    }

    #[test]
    fn create_persists_and_lists_sorted() {
        let mut conn = open_in_memory().unwrap();
        create_impl(&mut conn, af("Zee", "checking")).unwrap();
        create_impl(&mut conn, af("Aardvark", "savings")).unwrap();
        let list = list_impl(&conn).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Aardvark");
        assert_eq!(list[1].name, "Zee");
    }

    #[test]
    fn update_round_trip_with_undo_redo() {
        let mut conn = open_in_memory().unwrap();
        let a = create_impl(&mut conn, af("Original", "checking")).unwrap();
        update_impl(&mut conn, a.id, af("Renamed", "savings")).unwrap();

        let after = list_impl(&conn).unwrap()[0].clone();
        assert_eq!((after.name.as_str(), after.kind.as_str()), ("Renamed", "savings"));

        undo(&mut conn).unwrap();
        let restored = list_impl(&conn).unwrap()[0].clone();
        assert_eq!(
            (restored.name.as_str(), restored.kind.as_str()),
            ("Original", "checking")
        );

        redo(&mut conn).unwrap();
        let redone = list_impl(&conn).unwrap()[0].clone();
        assert_eq!(
            (redone.name.as_str(), redone.kind.as_str()),
            ("Renamed", "savings")
        );
    }

    #[test]
    fn crypto_wallet_address_round_trips_and_survives_undo() {
        let mut conn = open_in_memory().unwrap();
        let a = create_impl(
            &mut conn,
            AccountFields {
                name: "Cold wallet".to_string(),
                kind: "crypto".to_string(),
                currency: "BTC".to_string(),
                wallet_address: Some("  bc1qexample  ".to_string()),
            },
        )
        .unwrap();
        // Stored trimmed, and comes back on a fresh list.
        assert_eq!(a.wallet_address.as_deref(), Some("bc1qexample"));
        assert_eq!(
            list_impl(&conn).unwrap()[0].wallet_address.as_deref(),
            Some("bc1qexample")
        );

        // Delete + undo restores the address (the inverse CreateAccount row
        // carries it through log.rs's INSERT).
        delete_impl(&mut conn, a.id).unwrap();
        undo(&mut conn).unwrap();
        let restored = list_impl(&conn).unwrap()[0].clone();
        assert_eq!(restored.wallet_address.as_deref(), Some("bc1qexample"));
        assert_eq!(restored.kind, "crypto");

        // Updating away from crypto drops the stale address, and undoing that
        // update brings it back.
        update_impl(
            &mut conn,
            a.id,
            AccountFields {
                name: "Cold wallet".to_string(),
                kind: "other".to_string(),
                currency: "AUD".to_string(),
                wallet_address: Some("bc1qexample".to_string()),
            },
        )
        .unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].wallet_address, None);
        undo(&mut conn).unwrap();
        assert_eq!(
            list_impl(&conn).unwrap()[0].wallet_address.as_deref(),
            Some("bc1qexample")
        );
    }

    #[test]
    fn blank_wallet_address_collapses_to_null() {
        let mut conn = open_in_memory().unwrap();
        let a = create_impl(
            &mut conn,
            AccountFields {
                name: "Wallet".to_string(),
                kind: "crypto".to_string(),
                currency: "ETH".to_string(),
                wallet_address: Some("   ".to_string()),
            },
        )
        .unwrap();
        assert_eq!(a.wallet_address, None);
    }

    #[test]
    fn delete_undo_restores_row() {
        let mut conn = open_in_memory().unwrap();
        let a = create_impl(&mut conn, af("Doomed", "checking")).unwrap();
        delete_impl(&mut conn, a.id).unwrap();
        assert!(list_impl(&conn).unwrap().is_empty());

        undo(&mut conn).unwrap();
        let list = list_impl(&conn).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, a.id);
        assert_eq!(list[0].name, "Doomed");
    }

    #[test]
    fn delete_cascades_transactions_and_batches_and_is_undoable() {
        let mut conn = open_in_memory().unwrap();
        let a = create_impl(&mut conn, af("Linked", "checking")).unwrap();

        // An import batch and two transactions, one of them linked to the batch.
        conn.execute(
            "INSERT INTO import_batches
               (id, account_id, filename, file_hash, format, date_format,
                row_count, imported_count, created_at)
             VALUES (1, ?1, 'f.csv', 'h', 'csv', 'YYYY-MM-DD', 2, 2, datetime('now'))",
            params![a.id],
        )
        .unwrap();
        let t1 = transactions::create_impl(
            &mut conn,
            TransactionFields {
                date: "2026-06-01".to_string(),
                amount: -1000,
                account_id: a.id,
                category_id: None,
                description: Some("Store".to_string()),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();
        transactions::create_impl(
            &mut conn,
            TransactionFields {
                date: "2026-06-02".to_string(),
                amount: -2000,
                account_id: a.id,
                category_id: None,
                description: Some("Cafe".to_string()),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();
        conn.execute(
            "UPDATE transactions SET import_batch_id = 1 WHERE id = ?1",
            params![t1.id],
        )
        .unwrap();

        let txn_count = |c: &Connection| -> i64 {
            c.query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
                .unwrap()
        };
        let batch_count = |c: &Connection| -> i64 {
            c.query_row("SELECT COUNT(*) FROM import_batches", [], |r| r.get(0))
                .unwrap()
        };

        // Delete removes the account and all of its dependents at once.
        delete_impl(&mut conn, a.id).unwrap();
        assert!(list_impl(&conn).unwrap().is_empty());
        assert_eq!(txn_count(&conn), 0);
        assert_eq!(batch_count(&conn), 0);

        // One undo brings everything back, including the transaction↔batch link.
        // Three transactions: the two manual rows plus the account's auto-created
        // Opening Balance row, which cascades and restores with the account.
        undo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn).unwrap().len(), 1);
        assert_eq!(txn_count(&conn), 3);
        assert_eq!(batch_count(&conn), 1);
        let linked: Option<i64> = conn
            .query_row(
                "SELECT import_batch_id FROM transactions WHERE id = ?1",
                params![t1.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(linked, Some(1));

        // And a single redo deletes it all again.
        redo(&mut conn).unwrap();
        assert!(list_impl(&conn).unwrap().is_empty());
        assert_eq!(txn_count(&conn), 0);
        assert_eq!(batch_count(&conn), 0);
    }

    #[test]
    fn create_adds_one_undeletable_opening_balance() {
        let mut conn = open_in_memory().unwrap();
        let a = create_impl(&mut conn, af("Fresh", "checking")).unwrap();

        // Exactly one zeroed Opening Balance row exists from the start.
        let txns =
            transactions::list_impl(&conn, Some(a.id), None, None, None, None, None, None, None, false)
                .unwrap();
        assert_eq!(txns.len(), 1);
        assert_eq!(txns[0].amount, 0);
        assert_eq!(txns[0].description.as_deref(), Some("Opening Balance"));

        // It can't be deleted by the user.
        assert!(transactions::delete_impl(&mut conn, txns[0].id).is_err());

        // Undoing the account-create removes the opening row with it, but leaves
        // the permanent category behind.
        undo(&mut conn).unwrap();
        let remaining: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining, 0);
        let cat: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM categories WHERE name = 'Opening Balance'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cat, 1);
    }
}
