use rusqlite::{params, Connection, Row};
use serde::Serialize;

use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::commands::validate;
use crate::error::{AppError, AppResult};
use crate::models::{Category, CategoryFields};

fn row_to_category(r: &Row) -> rusqlite::Result<Category> {
    Ok(Category {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        group_id: r.get(3)?,
        created_at: r.get(4)?,
        system: r.get(5)?,
    })
}

const SELECT_COLS: &str = "id, name, kind, group_id, created_at, system";

/// App-owned categories can't be renamed or deleted by the user. Called before
/// mutating an existing category.
fn ensure_not_system(conn: &Connection, id: i64) -> AppResult<()> {
    let system: bool = conn
        .query_row("SELECT system FROM categories WHERE id = ?1", params![id], |r| r.get(0))
        .map_err(|_| AppError::NotFound(format!("category {id}")))?;
    if system {
        return Err(AppError::Invalid(
            "this category is managed by the app and can't be changed".into(),
        ));
    }
    Ok(())
}

pub fn list_impl(conn: &Connection) -> AppResult<Vec<Category>> {
    let sql = format!("SELECT {SELECT_COLS} FROM categories ORDER BY name");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_category)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// A category with its group's name joined in, so a single read is enough to
/// decode the `category_id`s that appear on transactions. `group_id`/`group_name`
/// are `None` for ungrouped categories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CategoryWithGroup {
    pub id: i64,
    pub name: String,
    /// `expense` | `income` | `transfer` | `loan_payment`.
    pub kind: String,
    pub group_id: Option<i64>,
    pub group_name: Option<String>,
    pub system: bool,
}

/// The flat category list joined with its groups, ordered by group name (grouped
/// first, ungrouped last) then category name.
pub fn list_with_groups_impl(conn: &Connection) -> AppResult<Vec<CategoryWithGroup>> {
    let mut stmt = conn.prepare(
        "SELECT c.id, c.name, c.kind, c.group_id, g.name, c.system
         FROM categories c
         LEFT JOIN category_groups g ON g.id = c.group_id
         ORDER BY g.name IS NULL, g.name, c.name",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(CategoryWithGroup {
            id: r.get(0)?,
            name: r.get(1)?,
            kind: r.get(2)?,
            group_id: r.get(3)?,
            group_name: r.get(4)?,
            system: r.get(5)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

pub fn create_impl(conn: &mut Connection, fields: CategoryFields) -> AppResult<Category> {
    validate::category_fields(&fields)?;
    let tx = conn.transaction()?;
    let id = next_id_in(&tx, "categories")?;
    let created_at = now_in(&tx)?;
    let row = Category {
        id,
        name: fields.name.trim().to_string(),
        kind: fields.kind,
        group_id: fields.group_id,
        created_at,
        system: false,
    };
    apply_in_tx(
        &tx,
        "category.create",
        &vec![Op::CreateCategory { row: row.clone() }],
        &vec![Op::DeleteCategory { id }],
    )?;
    tx.commit()?;
    Ok(row)
}

pub fn update_impl(
    conn: &mut Connection,
    id: i64,
    fields: CategoryFields,
) -> AppResult<Category> {
    validate::category_fields(&fields)?;
    ensure_not_system(conn, id)?;
    let fields = CategoryFields {
        name: fields.name.trim().to_string(),
        ..fields
    };
    let tx = conn.transaction()?;
    let old: CategoryFields = tx.query_row(
        "SELECT name, kind, group_id FROM categories WHERE id = ?1",
        params![id],
        |r| {
            Ok(CategoryFields {
                name: r.get(0)?,
                kind: r.get(1)?,
                group_id: r.get(2)?,
            })
        },
    )?;
    apply_in_tx(
        &tx,
        "category.update",
        &vec![Op::UpdateCategory {
            id,
            fields: fields.clone(),
        }],
        &vec![Op::UpdateCategory { id, fields: old }],
    )?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM categories WHERE id = ?1"),
        params![id],
        row_to_category,
    )?;
    tx.commit()?;
    Ok(row)
}

/// Deletes a category. The FKs on `transactions.category_id` and
/// `rules.category_id` are both `ON DELETE SET NULL`, so SQLite unlinks any
/// transactions and rules currently pointing at this category. We snapshot those
/// ids first and emit `SetTransactionCategory` / `SetRuleCategory` ops in the
/// inverse so undo restores the links.
pub fn delete_impl(conn: &mut Connection, id: i64) -> AppResult<()> {
    ensure_not_system(conn, id)?;
    let tx = conn.transaction()?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM categories WHERE id = ?1"),
        params![id],
        row_to_category,
    )?;
    let affected_ids: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT id FROM transactions WHERE category_id = ?1")?;
        let rows = stmt.query_map(params![id], |r| r.get::<_, i64>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let affected_rule_ids: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT id FROM rules WHERE category_id = ?1")?;
        let rows = stmt.query_map(params![id], |r| r.get::<_, i64>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut inverse: Vec<Op> = vec![Op::CreateCategory { row }];
    for tid in &affected_ids {
        inverse.push(Op::SetTransactionCategory {
            id: *tid,
            category_id: Some(id),
        });
    }
    for rid in &affected_rule_ids {
        inverse.push(Op::SetRuleCategory {
            id: *rid,
            category_id: Some(id),
        });
    }

    apply_in_tx(
        &tx,
        "category.delete",
        &vec![Op::DeleteCategory { id }],
        &inverse,
    )?;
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

    fn cf(name: &str, kind: &str) -> CategoryFields {
        CategoryFields {
            name: name.to_string(),
            kind: kind.to_string(),
            group_id: None,
        }
    }

    // Bare account (no Opening Balance row) so these tests see only the rows they
    // create; opening behaviour lives in the accounts/balance/transactions tests.
    fn seed_account(conn: &mut Connection) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES ('Acct', 'checking', 'AUD', datetime('now'))",
            [],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn linked_transaction(conn: &mut Connection, account_id: i64, category_id: i64) -> i64 {
        transactions::create_impl(
            conn,
            TransactionFields {
                date: "2026-06-01".to_string(),
                amount: -1000,
                account_id,
                category_id: Some(category_id),
                description: Some("Cafe".to_string()),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap()
        .id
    }

    #[test]
    fn create_persists_and_lists_sorted() {
        let mut conn = open_in_memory().unwrap();
        create_impl(&mut conn, cf("Zee", "expense")).unwrap();
        create_impl(&mut conn, cf("Aardvark", "income")).unwrap();
        let list = list_impl(&conn).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Aardvark");
    }

    #[test]
    fn list_with_groups_joins_names_and_orders_ungrouped_last() {
        use crate::commands::category_groups;
        use crate::models::CategoryGroupFields;

        let mut conn = open_in_memory().unwrap();
        let essentials = category_groups::create_impl(
            &mut conn,
            CategoryGroupFields { name: "Essentials".into() },
        )
        .unwrap()
        .id;
        create_impl(
            &mut conn,
            CategoryFields {
                name: "Groceries".into(),
                kind: "expense".into(),
                group_id: Some(essentials),
            },
        )
        .unwrap();
        create_impl(&mut conn, cf("Hobby", "expense")).unwrap(); // ungrouped

        let rows = list_with_groups_impl(&conn).unwrap();
        assert_eq!(rows.len(), 2);

        // Grouped categories come first, carrying the group's name.
        assert_eq!(rows[0].name, "Groceries");
        assert_eq!(rows[0].group_id, Some(essentials));
        assert_eq!(rows[0].group_name.as_deref(), Some("Essentials"));
        assert_eq!(rows[0].kind, "expense");
        assert!(!rows[0].system);

        // Ungrouped ones sort after, with both group fields None.
        assert_eq!(rows[1].name, "Hobby");
        assert_eq!(rows[1].group_id, None);
        assert_eq!(rows[1].group_name, None);
    }

    #[test]
    fn update_round_trip_with_undo_redo() {
        let mut conn = open_in_memory().unwrap();
        let c = create_impl(&mut conn, cf("Food", "expense")).unwrap();
        update_impl(&mut conn, c.id, cf("Groceries", "expense")).unwrap();

        undo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].name, "Food");

        redo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].name, "Groceries");
    }

    #[test]
    fn delete_unlinks_transactions_then_undo_relinks() {
        let mut conn = open_in_memory().unwrap();
        let account_id = seed_account(&mut conn);
        let cat = create_impl(&mut conn, cf("Coffee", "expense")).unwrap();
        let tid_a = linked_transaction(&mut conn, account_id, cat.id);
        let tid_b = linked_transaction(&mut conn, account_id, cat.id);

        delete_impl(&mut conn, cat.id).unwrap();

        let after_delete = transactions::list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap();
        for tx in &after_delete {
            assert!(
                tx.category_id.is_none(),
                "FK SET NULL should have cleared category_id"
            );
        }
        assert!(list_impl(&conn).unwrap().is_empty());

        undo(&mut conn).unwrap();

        let cats = list_impl(&conn).unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].id, cat.id);

        let txs = transactions::list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap();
        let by_id: std::collections::HashMap<i64, Option<i64>> =
            txs.iter().map(|t| (t.id, t.category_id)).collect();
        assert_eq!(by_id[&tid_a], Some(cat.id));
        assert_eq!(by_id[&tid_b], Some(cat.id));
    }

    #[test]
    fn redo_of_delete_unlinks_again() {
        let mut conn = open_in_memory().unwrap();
        let account_id = seed_account(&mut conn);
        let cat = create_impl(&mut conn, cf("Coffee", "expense")).unwrap();
        let tid = linked_transaction(&mut conn, account_id, cat.id);

        delete_impl(&mut conn, cat.id).unwrap();
        undo(&mut conn).unwrap();
        redo(&mut conn).unwrap();

        let txs = transactions::list_impl(&conn, None, None, None, None, None, None, None, None, false).unwrap();
        let tx = txs.iter().find(|t| t.id == tid).unwrap();
        assert_eq!(tx.category_id, None);
        assert!(list_impl(&conn).unwrap().is_empty());
    }
}
