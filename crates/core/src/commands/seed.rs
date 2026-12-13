//! First-run data seeding: the default category groups + categories a new
//! install starts with, plus the app-owned "Correction" category that balance
//! reconciliation books its adjustments against.
//!
//! Seeding is infrastructure, not a user action — closer to a migration than a
//! command. It writes directly to the state tables and deliberately does NOT go
//! through the command log (`apply_in_tx`): the defaults aren't an undoable step,
//! and the Correction category is permanent rather than appearing/vanishing with
//! a reconcile's undo. Run once from the app setup; `db::open_in_memory` (tests)
//! skips it, so unit tests keep starting from an empty category table.

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppResult;

/// App-owned category that backs reconciliation adjustments. Looked up by name
/// (unique), so seeding and `balance::{check_impl, reconcile_impl}` all agree.
pub const CORRECTION_CATEGORY: &str = "Correction";

/// App-owned category backing the auto-created opening-balance row that anchors
/// an account's ledger. Looked up by name (unique), like [`CORRECTION_CATEGORY`];
/// shared by `import` (which creates/repositions the row) and `balance` (which
/// must sort it first in the integrity walk).
pub const OPENING_BALANCE_CATEGORY: &str = "Opening Balance";

/// The default chart a fresh install starts with: `(group, kind, [categories])`.
/// Every category in a group shares the group's kind.
const DEFAULTS: &[(&str, &str, &[&str])] = &[
    (
        "Income",
        "income",
        &[
            "Salary & Wages",
            "Bonus & Commission",
            "Interest & Dividends",
            "Refunds & Reimbursements",
            "Gifts & Other Income",
        ],
    ),
    (
        "Housing & Utilities",
        "expense",
        &[
            "Rent / Mortgage",
            "Electricity & Gas",
            "Water",
            "Internet & Phone",
            "Home Maintenance",
            "Council Rates & Insurance",
        ],
    ),
    (
        "Everyday",
        "expense",
        &[
            "Groceries",
            "Dining & Takeaway",
            "Coffee & Snacks",
            "Personal Care",
            "Clothing",
        ],
    ),
    (
        "Transport",
        "expense",
        &[
            "Fuel",
            "Public Transport",
            "Car Rego & Insurance",
            "Car Maintenance",
            "Parking & Tolls",
        ],
    ),
    (
        "Health",
        "expense",
        &["Medical & Dental", "Pharmacy", "Health Insurance", "Fitness"],
    ),
    (
        "Lifestyle",
        "expense",
        &[
            "Entertainment & Subscriptions",
            "Hobbies & Recreation",
            "Travel & Holidays",
            "Gifts & Donations",
        ],
    ),
    ("Financial", "expense", &["Bank Fees & Interest", "Taxes"]),
    (
        "Transfers",
        "transfer",
        &[
            "Transfer Between Accounts",
            "Credit Card Payment",
            "Savings & Investments",
            // Manual value adjustments on investment-class accounts (property,
            // super). Kind 'transfer' so a revaluation never reads as real
            // income/expense. Established installs get it from migration 0012.
            "Revaluation",
        ],
    ),
    ("Loan Payments", "loan_payment", &["Mortgage Payment"]),
];

/// Find the "Correction" category id, creating it if absent. Idempotent and
/// writes directly (not through the command log), so the category is never part
/// of an undoable step.
pub fn ensure_correction_category(conn: &Connection) -> AppResult<i64> {
    if let Some(id) = conn
        .query_row(
            "SELECT id FROM categories WHERE name = ?1 LIMIT 1",
            params![CORRECTION_CATEGORY],
            |r| r.get(0),
        )
        .optional()?
    {
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO categories (name, kind, system) VALUES (?1, 'transfer', 1)",
        params![CORRECTION_CATEGORY],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Find the "Opening Balance" category id, creating it if absent. Idempotent and
/// writes directly (not through the command log) — like [`ensure_correction_category`],
/// the category is permanent and never part of an undoable step.
pub fn ensure_opening_balance_category(conn: &Connection) -> AppResult<i64> {
    if let Some(id) = conn
        .query_row(
            "SELECT id FROM categories WHERE name = ?1 LIMIT 1",
            params![OPENING_BALANCE_CATEGORY],
            |r| r.get(0),
        )
        .optional()?
    {
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO categories (name, kind, system) VALUES (?1, 'transfer', 1)",
        params![OPENING_BALANCE_CATEGORY],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Seed first-run defaults: the app-owned Correction and Opening Balance
/// categories always (idempotent), plus the default chart of groups/categories —
/// but only when the user has no categories of their own yet, so existing
/// installs are left untouched.
pub fn run(conn: &mut Connection) -> AppResult<()> {
    ensure_correction_category(conn)?;
    ensure_opening_balance_category(conn)?;

    let user_categories: i64 = conn.query_row(
        "SELECT COUNT(*) FROM categories WHERE system = 0",
        [],
        |r| r.get(0),
    )?;
    if user_categories > 0 {
        return Ok(());
    }

    let tx = conn.transaction()?;
    for (group, kind, names) in DEFAULTS {
        tx.execute("INSERT INTO category_groups (name) VALUES (?1)", params![group])?;
        let group_id = tx.last_insert_rowid();
        for name in *names {
            tx.execute(
                "INSERT INTO categories (name, kind, group_id, system) VALUES (?1, ?2, ?3, 0)",
                params![name, kind, group_id],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_in_memory;

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn run_seeds_groups_categories_and_correction() {
        let mut conn = open_in_memory().unwrap();
        run(&mut conn).unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM category_groups"), 9);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM categories WHERE system = 0"), 36);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM categories"), 38); // + Correction + Opening Balance
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM categories WHERE system = 1"), 2);

        let (kind, system): (String, bool) = conn
            .query_row(
                "SELECT kind, system FROM categories WHERE name = 'Correction'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(kind, "transfer");
        assert!(system);

        // Every seeded category is attached to a group.
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM categories WHERE system = 0 AND group_id IS NULL"),
            0,
        );
    }

    #[test]
    fn run_is_idempotent() {
        let mut conn = open_in_memory().unwrap();
        run(&mut conn).unwrap();
        run(&mut conn).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM category_groups"), 9);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM categories"), 38);
    }

    #[test]
    fn run_leaves_existing_user_categories_alone() {
        let mut conn = open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO categories (name, kind, system) VALUES ('Mine', 'expense', 0)",
            [],
        )
        .unwrap();
        run(&mut conn).unwrap();

        // Bulk defaults skipped, but the system categories are still ensured.
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM category_groups"), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM categories WHERE system = 0"), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM categories WHERE system = 1"), 2);
    }

    #[test]
    fn ensure_correction_is_idempotent() {
        let conn = open_in_memory().unwrap();
        let a = ensure_correction_category(&conn).unwrap();
        let b = ensure_correction_category(&conn).unwrap();
        assert_eq!(a, b);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM categories WHERE name = 'Correction'"), 1);
    }

    #[test]
    fn ensure_opening_balance_is_idempotent() {
        let conn = open_in_memory().unwrap();
        let a = ensure_opening_balance_category(&conn).unwrap();
        let b = ensure_opening_balance_category(&conn).unwrap();
        assert_eq!(a, b);
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM categories WHERE name = 'Opening Balance'"),
            1,
        );
    }
}
