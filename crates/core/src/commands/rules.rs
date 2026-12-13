//! Auto-categorisation rules: full CRUD plus reorder, "apply to existing", and
//! read-only change previews. Follows the entity template (`categories.rs`) —
//! pure `*_impl` functions (the HTTP/CLI adapters wrap these), every mutation
//! routed through `commands::log::apply_in_tx` so undo/redo just works.

use std::collections::HashMap;

use rusqlite::{params, Connection, Row};
use serde::Serialize;

use crate::commands::categorize;
use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::commands::validate;
use crate::error::{AppError, AppResult};
use crate::models::{Rule, RuleFields};
use crate::rules_tree::RuleNode;

const SELECT_COLS: &str = "id, name, category_id, tree, enabled, position, created_at";

/// One transaction an apply would recategorise. Only emitted when the new
/// category actually differs from the current one (so previews list real
/// changes, before → after).
#[derive(Debug, Clone, Serialize)]
pub struct RuleChange {
    pub transaction_id: i64,
    pub date: String,
    pub description: Option<String>,
    pub amount: i64,
    pub from_category_id: Option<i64>,
    pub to_category_id: i64,
}

fn parse_tree(json: String, col: usize) -> rusqlite::Result<RuleNode> {
    serde_json::from_str::<RuleNode>(&json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(col, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn row_to_rule(r: &Row) -> rusqlite::Result<Rule> {
    Ok(Rule {
        id: r.get(0)?,
        name: r.get(1)?,
        category_id: r.get(2)?,
        tree: parse_tree(r.get(3)?, 3)?,
        enabled: r.get(4)?,
        position: r.get(5)?,
        created_at: r.get(6)?,
    })
}

pub fn list_impl(conn: &Connection) -> AppResult<Vec<Rule>> {
    let sql = format!("SELECT {SELECT_COLS} FROM rules ORDER BY position, id");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_rule)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// The transactions a set of rules (first match wins) would recategorise.
/// `overwrite_all` false ⇒ only uncategorised rows; true ⇒ any row except those
/// in a `system` category. Read-only — used by both the previews and the apply.
fn compute_changes(
    conn: &Connection,
    rules: &[(i64, RuleNode)],
    overwrite_all: bool,
) -> AppResult<Vec<RuleChange>> {
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    let sql = if overwrite_all {
        "SELECT t.id, t.date, t.description, t.amount, t.category_id
           FROM transactions t
           LEFT JOIN categories c ON c.id = t.category_id
          WHERE c.system IS NULL OR c.system = 0
          ORDER BY t.date, t.id"
    } else {
        "SELECT t.id, t.date, t.description, t.amount, t.category_id
           FROM transactions t
          WHERE t.category_id IS NULL
          ORDER BY t.date, t.id"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<i64>>(4)?,
        ))
    })?;
    let mut changes = Vec::new();
    for row in rows {
        let (id, date, description, amount, from_category_id) = row?;
        if let Some(to_category_id) =
            categorize::match_category(rules, description.as_deref(), amount)
        {
            if Some(to_category_id) != from_category_id {
                changes.push(RuleChange {
                    transaction_id: id,
                    date,
                    description,
                    amount,
                    from_category_id,
                    to_category_id,
                });
            }
        }
    }
    Ok(changes)
}

/// Forward/inverse `SetTransactionCategory` ops for a set of changes.
fn change_ops(changes: &[RuleChange]) -> (Vec<Op>, Vec<Op>) {
    let forward = changes
        .iter()
        .map(|ch| Op::SetTransactionCategory {
            id: ch.transaction_id,
            category_id: Some(ch.to_category_id),
        })
        .collect();
    let inverse = changes
        .iter()
        .rev()
        .map(|ch| Op::SetTransactionCategory {
            id: ch.transaction_id,
            category_id: ch.from_category_id,
        })
        .collect();
    (forward, inverse)
}

/// A single (unsaved) rule as the slice `compute_changes` expects, or empty when
/// the rule has no category to assign.
fn single_rule(fields: &RuleFields) -> Vec<(i64, RuleNode)> {
    match fields.category_id {
        Some(cat) => vec![(cat, fields.tree.clone())],
        None => Vec::new(),
    }
}

pub fn create_impl(
    conn: &mut Connection,
    fields: RuleFields,
    apply_to_existing: Option<bool>,
) -> AppResult<Rule> {
    validate::rule_fields(&fields)?;
    // When asked, fold "apply this rule to existing transactions" into the same
    // command so it's one undo. Computed read-only before opening the tx.
    let changes = match apply_to_existing {
        Some(overwrite_all) => {
            compute_changes(conn, &single_rule(&fields), overwrite_all)?
        }
        None => Vec::new(),
    };
    let tx = conn.transaction()?;
    let id = next_id_in(&tx, "rules")?;
    let created_at = now_in(&tx)?;
    let position: i64 =
        tx.query_row("SELECT COALESCE(MAX(position), 0) + 1 FROM rules", [], |r| r.get(0))?;
    let row = Rule {
        id,
        name: fields.name.trim().to_string(),
        category_id: fields.category_id,
        tree: fields.tree,
        enabled: fields.enabled,
        position,
        created_at,
    };
    let (cat_forward, cat_inverse) = change_ops(&changes);
    let mut forward = vec![Op::CreateRule { row: row.clone() }];
    forward.extend(cat_forward);
    let mut inverse = cat_inverse;
    inverse.push(Op::DeleteRule { id });
    apply_in_tx(&tx, "rule.create", &forward, &inverse)?;
    tx.commit()?;
    Ok(row)
}

pub fn update_impl(
    conn: &mut Connection,
    id: i64,
    fields: RuleFields,
    apply_to_existing: Option<bool>,
) -> AppResult<Rule> {
    validate::rule_fields(&fields)?;
    let fields = RuleFields {
        name: fields.name.trim().to_string(),
        ..fields
    };
    let changes = match apply_to_existing {
        Some(overwrite_all) => {
            compute_changes(conn, &single_rule(&fields), overwrite_all)?
        }
        None => Vec::new(),
    };
    let tx = conn.transaction()?;
    // Position is managed separately (reorder), so the update inverse only needs
    // the editable fields.
    let old: RuleFields = tx.query_row(
        "SELECT name, category_id, tree, enabled FROM rules WHERE id = ?1",
        params![id],
        |r| {
            Ok(RuleFields {
                name: r.get(0)?,
                category_id: r.get(1)?,
                tree: parse_tree(r.get(2)?, 2)?,
                enabled: r.get(3)?,
            })
        },
    )?;
    let (cat_forward, cat_inverse) = change_ops(&changes);
    let mut forward = vec![Op::UpdateRule {
        id,
        fields: fields.clone(),
    }];
    forward.extend(cat_forward);
    let mut inverse = cat_inverse;
    inverse.push(Op::UpdateRule { id, fields: old });
    apply_in_tx(&tx, "rule.update", &forward, &inverse)?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM rules WHERE id = ?1"),
        params![id],
        row_to_rule,
    )?;
    tx.commit()?;
    Ok(row)
}

pub fn delete_impl(conn: &mut Connection, id: i64) -> AppResult<()> {
    let tx = conn.transaction()?;
    let row = tx.query_row(
        &format!("SELECT {SELECT_COLS} FROM rules WHERE id = ?1"),
        params![id],
        row_to_rule,
    )?;
    apply_in_tx(
        &tx,
        "rule.delete",
        &vec![Op::DeleteRule { id }],
        &vec![Op::CreateRule { row }],
    )?;
    tx.commit()?;
    Ok(())
}

/// Reassigns evaluation positions to `1..=n` in the given order. `ordered_ids`
/// must list every rule id exactly once. A no-op (order unchanged) writes no
/// command.
pub fn reorder_impl(conn: &mut Connection, ordered_ids: Vec<i64>) -> AppResult<()> {
    let tx = conn.transaction()?;
    let mut old_positions: HashMap<i64, i64> = HashMap::new();
    {
        let mut stmt = tx.prepare("SELECT id, position FROM rules")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (id, pos) = row?;
            old_positions.insert(id, pos);
        }
    }
    let mut forward: Vec<Op> = Vec::new();
    let mut inverse: Vec<Op> = Vec::new();
    for (i, id) in ordered_ids.iter().enumerate() {
        let new_position = i as i64 + 1;
        let old = *old_positions
            .get(id)
            .ok_or_else(|| AppError::NotFound(format!("rule {id}")))?;
        if old != new_position {
            forward.push(Op::SetRulePosition {
                id: *id,
                position: new_position,
            });
            inverse.push(Op::SetRulePosition {
                id: *id,
                position: old,
            });
        }
    }
    if forward.is_empty() {
        return Ok(());
    }
    apply_in_tx(&tx, "rule.reorder", &forward, &inverse)?;
    tx.commit()?;
    Ok(())
}

/// Runs every active rule over existing transactions, first match wins. Returns
/// the number changed. See [`compute_changes`] for the candidate set.
pub fn apply_to_existing_impl(conn: &mut Connection, overwrite_all: bool) -> AppResult<usize> {
    let rules = categorize::load_active_rules(conn)?;
    let changes = compute_changes(conn, &rules, overwrite_all)?;
    if changes.is_empty() {
        return Ok(0);
    }
    let (forward, inverse) = change_ops(&changes);
    let tx = conn.transaction()?;
    apply_in_tx(&tx, "rule.apply", &forward, &inverse)?;
    tx.commit()?;
    Ok(changes.len())
}

/// Preview (read-only) what "apply all rules" would change.
pub fn preview_apply_impl(conn: &Connection, overwrite_all: bool) -> AppResult<Vec<RuleChange>> {
    let rules = categorize::load_active_rules(conn)?;
    compute_changes(conn, &rules, overwrite_all)
}

/// Preview (read-only) what applying a single (possibly unsaved) rule would
/// change. Empty when the rule has no category assigned.
pub fn preview_rule_changes_impl(
    conn: &Connection,
    fields: RuleFields,
    overwrite_all: bool,
) -> AppResult<Vec<RuleChange>> {
    compute_changes(conn, &single_rule(&fields), overwrite_all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::categories;
    use crate::commands::log::{redo, undo};
    use crate::commands::transactions;
    use crate::db::open_in_memory;
    use crate::models::{CategoryFields, TransactionFields};
    use crate::rules_tree::{BoolOp, CompareOp, TargetField};

    fn contains_rule(name: &str, category_id: i64, needle: &str) -> RuleFields {
        RuleFields {
            name: name.into(),
            category_id: Some(category_id),
            tree: RuleNode::Group {
                operator: BoolOp::And,
                children: vec![RuleNode::Comparison {
                    field: TargetField::Description,
                    op: CompareOp::Contains,
                    value: needle.into(),
                }],
            },
            enabled: true,
        }
    }

    fn seed_category(conn: &mut Connection, name: &str) -> i64 {
        categories::create_impl(
            conn,
            CategoryFields {
                name: name.into(),
                kind: "expense".into(),
                group_id: None,
            },
        )
        .unwrap()
        .id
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

    fn seed_txn(
        conn: &mut Connection,
        account_id: i64,
        description: &str,
        amount: i64,
        category_id: Option<i64>,
    ) -> i64 {
        transactions::create_impl(
            conn,
            TransactionFields {
                date: "2026-06-01".into(),
                amount,
                account_id,
                category_id,
                description: Some(description.into()),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap()
        .id
    }

    fn category_of(conn: &Connection, txn_id: i64) -> Option<i64> {
        conn.query_row(
            "SELECT category_id FROM transactions WHERE id = ?1",
            params![txn_id],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn create_assigns_incrementing_positions() {
        let mut conn = open_in_memory().unwrap();
        let cat = seed_category(&mut conn, "Coffee");
        let a = create_impl(&mut conn, contains_rule("a", cat, "bp"), None).unwrap();
        let b = create_impl(&mut conn, contains_rule("b", cat, "shell"), None).unwrap();
        assert_eq!(a.position, 1);
        assert_eq!(b.position, 2);
        assert_eq!(list_impl(&conn).unwrap().len(), 2);
    }

    #[test]
    fn create_rejects_invalid_tree() {
        let mut conn = open_in_memory().unwrap();
        let cat = seed_category(&mut conn, "Coffee");
        let mut bad = contains_rule("bad", cat, "bp");
        bad.tree = RuleNode::Group {
            operator: BoolOp::And,
            children: vec![],
        };
        assert!(matches!(
            create_impl(&mut conn, bad, None),
            Err(AppError::Invalid(_))
        ));
    }

    #[test]
    fn update_round_trip_with_undo_redo() {
        let mut conn = open_in_memory().unwrap();
        let cat = seed_category(&mut conn, "Coffee");
        let r = create_impl(&mut conn, contains_rule("orig", cat, "bp"), None).unwrap();
        update_impl(&mut conn, r.id, contains_rule("renamed", cat, "shell"), None).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].name, "renamed");

        undo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].name, "orig");
        redo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].name, "renamed");
    }

    #[test]
    fn delete_then_undo_restores_rule() {
        let mut conn = open_in_memory().unwrap();
        let cat = seed_category(&mut conn, "Coffee");
        let r = create_impl(&mut conn, contains_rule("a", cat, "bp"), None).unwrap();
        delete_impl(&mut conn, r.id).unwrap();
        assert!(list_impl(&conn).unwrap().is_empty());
        undo(&mut conn).unwrap();
        let after = list_impl(&conn).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, r.id);
    }

    #[test]
    fn reorder_swaps_positions_and_undo_restores() {
        let mut conn = open_in_memory().unwrap();
        let cat = seed_category(&mut conn, "Coffee");
        let a = create_impl(&mut conn, contains_rule("a", cat, "x"), None).unwrap();
        let b = create_impl(&mut conn, contains_rule("b", cat, "y"), None).unwrap();
        reorder_impl(&mut conn, vec![b.id, a.id]).unwrap();
        let ids: Vec<i64> = list_impl(&conn).unwrap().iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![b.id, a.id]);

        undo(&mut conn).unwrap();
        let ids: Vec<i64> = list_impl(&conn).unwrap().iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![a.id, b.id]);
    }

    #[test]
    fn deleting_category_nulls_rule_then_undo_relinks() {
        let mut conn = open_in_memory().unwrap();
        let cat = seed_category(&mut conn, "Coffee");
        create_impl(&mut conn, contains_rule("a", cat, "bp"), None).unwrap();

        categories::delete_impl(&mut conn, cat).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].category_id, None);

        undo(&mut conn).unwrap();
        assert_eq!(list_impl(&conn).unwrap()[0].category_id, Some(cat));
    }

    #[test]
    fn apply_to_existing_uncategorised_only() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let coffee = seed_category(&mut conn, "Coffee");
        let groceries = seed_category(&mut conn, "Groceries");
        create_impl(&mut conn, contains_rule("bp", coffee, "bp"), None).unwrap();

        let uncat = seed_txn(&mut conn, acct, "BP CONNECT", -500, None);
        let already = seed_txn(&mut conn, acct, "BP CONNECT", -500, Some(groceries));

        let changed = apply_to_existing_impl(&mut conn, false).unwrap();
        assert_eq!(changed, 1);
        assert_eq!(category_of(&conn, uncat), Some(coffee));
        assert_eq!(category_of(&conn, already), Some(groceries));

        undo(&mut conn).unwrap();
        assert_eq!(category_of(&conn, uncat), None);
    }

    #[test]
    fn apply_to_existing_overwrite_all_skips_system() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let coffee = seed_category(&mut conn, "Coffee");
        let groceries = seed_category(&mut conn, "Groceries");
        create_impl(&mut conn, contains_rule("bp", coffee, "bp"), None).unwrap();

        conn.execute(
            "INSERT INTO categories (id, name, kind, created_at, system) VALUES (999, 'Correction', 'transfer', datetime('now'), 1)",
            [],
        )
        .unwrap();

        let recat = seed_txn(&mut conn, acct, "BP CONNECT", -500, Some(groceries));
        let system_txn = seed_txn(&mut conn, acct, "BP CONNECT", -500, Some(999));

        let changed = apply_to_existing_impl(&mut conn, true).unwrap();
        assert_eq!(changed, 1);
        assert_eq!(category_of(&conn, recat), Some(coffee));
        assert_eq!(category_of(&conn, system_txn), Some(999));
    }

    #[test]
    fn apply_with_no_rules_is_noop() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        seed_txn(&mut conn, acct, "BP", -500, None);
        assert_eq!(apply_to_existing_impl(&mut conn, false).unwrap(), 0);
    }

    #[test]
    fn compute_changes_only_lists_real_changes_with_before_after() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let coffee = seed_category(&mut conn, "Coffee");
        let groceries = seed_category(&mut conn, "Groceries");
        let uncat = seed_txn(&mut conn, acct, "BP CONNECT", -500, None);
        let already_coffee = seed_txn(&mut conn, acct, "BP MINI", -300, Some(coffee));
        let other = seed_txn(&mut conn, acct, "WOOLWORTHS", -8800, Some(groceries));

        let rules = vec![(coffee, contains_rule("bp", coffee, "bp").tree)];
        let changes = compute_changes(&conn, &rules, true).unwrap();

        // Only the uncategorised BP row is a real change; the one already on
        // Coffee (same result) and the non-matching row are omitted.
        assert_eq!(changes.len(), 1);
        let ch = &changes[0];
        assert_eq!(ch.transaction_id, uncat);
        assert_eq!(ch.from_category_id, None);
        assert_eq!(ch.to_category_id, coffee);
        let _ = (already_coffee, other);
    }

    #[test]
    fn create_with_apply_folds_into_one_undo() {
        let mut conn = open_in_memory().unwrap();
        let acct = seed_account(&mut conn);
        let coffee = seed_category(&mut conn, "Coffee");
        let txn = seed_txn(&mut conn, acct, "BP CONNECT", -500, None);

        // Create the rule AND apply it in one step.
        create_impl(&mut conn, contains_rule("bp", coffee, "bp"), Some(false)).unwrap();
        assert_eq!(category_of(&conn, txn), Some(coffee));
        assert_eq!(list_impl(&conn).unwrap().len(), 1);

        // A single undo reverts both the rule and the categorisation.
        undo(&mut conn).unwrap();
        assert!(list_impl(&conn).unwrap().is_empty());
        assert_eq!(category_of(&conn, txn), None);
    }
}
