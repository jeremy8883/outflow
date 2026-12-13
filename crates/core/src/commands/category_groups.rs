use rusqlite::{params, Connection, Row};

use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::commands::validate;
use crate::error::AppResult;
use crate::models::{CategoryGroup, CategoryGroupFields};

fn row_to_group(r: &Row) -> rusqlite::Result<CategoryGroup> {
    Ok(CategoryGroup {
        id: r.get(0)?,
        name: r.get(1)?,
        created_at: r.get(2)?,
    })
}

const SELECT_COLS: &str = "id, name, created_at";

pub fn list_impl(conn: &Connection) -> AppResult<Vec<CategoryGroup>> {
    let sql = format!("SELECT {SELECT_COLS} FROM category_groups ORDER BY name");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_group)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

pub fn create_impl(
    conn: &mut Connection,
    fields: CategoryGroupFields,
) -> AppResult<CategoryGroup> {
    validate::category_group_fields(&fields)?;
    let tx = conn.transaction()?;
    let id = next_id_in(&tx, "category_groups")?;
    let created_at = now_in(&tx)?;
    let row = CategoryGroup {
        id,
        name: fields.name.trim().to_string(),
        created_at,
    };
    apply_in_tx(
        &tx,
        "category_group.create",
        &vec![Op::CreateCategoryGroup { row: row.clone() }],
        &vec![Op::DeleteCategoryGroup { id }],
    )?;
    tx.commit()?;
    Ok(row)
}

pub fn update_impl(
    conn: &mut Connection,
    id: i64,
    fields: CategoryGroupFields,
) -> AppResult<CategoryGroup> {
    validate::category_group_fields(&fields)?;
    let fields = CategoryGroupFields {
        name: fields.name.trim().to_string(),
    };
    let tx = conn.transaction()?;
    let old: CategoryGroupFields = tx.query_row(
        "SELECT name FROM category_groups WHERE id = ?1",
        params![id],
        |r| Ok(CategoryGroupFields { name: r.get(0)? }),
    )?;
    apply_in_tx(
        &tx,
        "category_group.update",
        &vec![Op::UpdateCategoryGroup {
            id,
            fields: fields.clone(),
        }],
        &vec![Op::UpdateCategoryGroup { id, fields: old }],
    )?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM category_groups WHERE id = ?1"),
        params![id],
        row_to_group,
    )?;
    tx.commit()?;
    Ok(row)
}

/// Deletes a category group. The FK on `categories.group_id` is `ON DELETE SET
/// NULL`, so SQLite unlinks any categories pointing at it. We snapshot those
/// ids and emit `SetCategoryGroup` ops in the inverse so undo restores the
/// links.
pub fn delete_impl(conn: &mut Connection, id: i64) -> AppResult<()> {
    let tx = conn.transaction()?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM category_groups WHERE id = ?1"),
        params![id],
        row_to_group,
    )?;
    let affected_ids: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT id FROM categories WHERE group_id = ?1")?;
        let rows = stmt.query_map(params![id], |r| r.get::<_, i64>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut inverse: Vec<Op> = vec![Op::CreateCategoryGroup { row }];
    for cid in &affected_ids {
        inverse.push(Op::SetCategoryGroup {
            id: *cid,
            group_id: Some(id),
        });
    }

    apply_in_tx(
        &tx,
        "category_group.delete",
        &vec![Op::DeleteCategoryGroup { id }],
        &inverse,
    )?;
    tx.commit()?;
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::categories;
    use crate::commands::log::{redo, undo};
    use crate::db::open_in_memory;
    use crate::models::CategoryFields;

    fn gf(name: &str) -> CategoryGroupFields {
        CategoryGroupFields {
            name: name.to_string(),
        }
    }

    fn cf(name: &str, group_id: Option<i64>) -> CategoryFields {
        CategoryFields {
            name: name.to_string(),
            kind: "expense".to_string(),
            group_id,
        }
    }

    #[test]
    fn create_persists_and_lists_sorted() {
        let mut conn = open_in_memory().unwrap();
        create_impl(&mut conn, gf("Zee")).unwrap();
        create_impl(&mut conn, gf("Aardvark")).unwrap();
        let list = list_impl(&conn).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Aardvark");
    }

    #[test]
    fn update_round_trip_with_undo_redo() {
        let mut conn = open_in_memory().unwrap();
        let g = create_impl(&mut conn, gf("Essentials")).unwrap();
        update_impl(&mut conn, g.id, gf("Necessities")).unwrap();

        undo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].name, "Essentials");

        redo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].name, "Necessities");
    }

    #[test]
    fn delete_unlinks_categories_then_undo_relinks() {
        let mut conn = open_in_memory().unwrap();
        let g = create_impl(&mut conn, gf("Essentials")).unwrap();
        let c_a = categories::create_impl(&mut conn, cf("Food", Some(g.id))).unwrap();
        let c_b = categories::create_impl(&mut conn, cf("Rent", Some(g.id))).unwrap();

        delete_impl(&mut conn, g.id).unwrap();

        let after_delete = categories::list_impl(&conn).unwrap();
        for c in &after_delete {
            assert!(
                c.group_id.is_none(),
                "FK SET NULL should have cleared group_id"
            );
        }
        assert!(list_impl(&conn).unwrap().is_empty());

        undo(&mut conn).unwrap();

        let groups = list_impl(&conn).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, g.id);

        let cats = categories::list_impl(&conn).unwrap();
        let by_id: std::collections::HashMap<i64, Option<i64>> =
            cats.iter().map(|c| (c.id, c.group_id)).collect();
        assert_eq!(by_id[&c_a.id], Some(g.id));
        assert_eq!(by_id[&c_b.id], Some(g.id));
    }

    #[test]
    fn redo_of_delete_unlinks_again() {
        let mut conn = open_in_memory().unwrap();
        let g = create_impl(&mut conn, gf("Essentials")).unwrap();
        let c = categories::create_impl(&mut conn, cf("Food", Some(g.id))).unwrap();

        delete_impl(&mut conn, g.id).unwrap();
        undo(&mut conn).unwrap();
        redo(&mut conn).unwrap();

        let cats = categories::list_impl(&conn).unwrap();
        let c = cats.iter().find(|c2| c2.id == c.id).unwrap();
        assert_eq!(c.group_id, None);
        assert!(list_impl(&conn).unwrap().is_empty());
    }
}
