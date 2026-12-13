use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

use crate::error::AppResult;

const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (2, include_str!("../migrations/0002_account_currency.sql")),
    (3, include_str!("../migrations/0003_category_groups.sql")),
    (4, include_str!("../migrations/0004_import.sql")),
    (5, include_str!("../migrations/0005_transaction_balance.sql")),
    (6, include_str!("../migrations/0006_category_system_flag.sql")),
    (7, include_str!("../migrations/0007_category_rules.sql")),
    (8, include_str!("../migrations/0008_settings.sql")),
    (9, include_str!("../migrations/0009_transaction_pending.sql")),
    (10, include_str!("../migrations/0010_statement_date.sql")),
    (11, include_str!("../migrations/0011_crypto.sql")),
    (12, include_str!("../migrations/0012_revaluation_category.sql")),
    (13, include_str!("../migrations/0013_users.sql")),
    (14, include_str!("../migrations/0014_command_log_actor.sql")),
    (15, include_str!("../migrations/0015_transaction_owner.sql")),
    (16, include_str!("../migrations/0016_captured_at.sql")),
];

/// The schema version this binary migrates to (the highest migration id). Used
/// to validate a backup before restoring it.
pub fn current_schema_version() -> i64 {
    MIGRATIONS.iter().map(|(v, _)| *v).max().unwrap_or(0)
}

pub fn open(path: &Path) -> AppResult<Connection> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut conn = Connection::open(path)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    // WAL serializes writers, so a write from another process (e.g. the CLI
    // importing while the app is open) can collide with an in-app write. Without
    // this, the loser gets an immediate "database is locked"; with it, SQLite
    // retries for up to 5s — a competing write finishes in milliseconds, so the
    // collision blocks-then-succeeds instead of erroring.
    conn.busy_timeout(Duration::from_secs(5))?;
    run_migrations(&mut conn)?;
    Ok(conn)
}

#[cfg(test)]
pub fn open_in_memory() -> AppResult<Connection> {
    migrated_in_memory()
}

/// A fresh in-memory DB at the current schema. Tests use it (via
/// `open_in_memory`); restore uses it as the reference schema a snapshot is
/// checked against.
pub(crate) fn migrated_in_memory() -> AppResult<Connection> {
    let mut conn = Connection::open_in_memory()?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    run_migrations(&mut conn)?;
    Ok(conn)
}

fn run_migrations(conn: &mut Connection) -> AppResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY)",
    )?;
    let applied: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_version",
        [],
        |row| row.get(0),
    )?;
    for (version, sql) in MIGRATIONS {
        if *version > applied {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [version],
            )?;
            tx.commit()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_db_has_all_tables() {
        let conn = open_in_memory().unwrap();
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        let names: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for required in [
            "accounts",
            "categories",
            "category_groups",
            "command_log",
            "import_batches",
            "log_head",
            "rules",
            "schema_version",
            "sessions",
            "transactions",
            "users",
        ] {
            assert!(names.contains(&required.to_string()), "missing table {required}");
        }
    }

    #[test]
    fn migrations_are_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&mut conn).unwrap();
        run_migrations(&mut conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, MIGRATIONS.len() as i64);
    }

    /// Migration 12 backfills "Revaluation" on established installs (user
    /// categories exist) but stays out of the way on fresh DBs, where the seed
    /// defaults own it — inserting there too would make `seed::run` think the
    /// user already has categories and skip the default chart.
    #[test]
    fn revaluation_migration_backfills_established_installs_only() {
        // Established install: apply everything before 12, create a user
        // category, then let 12 run.
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY)",
        )
        .unwrap();
        for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v < 12) {
            conn.execute_batch(sql).unwrap();
            conn.execute("INSERT INTO schema_version (version) VALUES (?1)", [version])
                .unwrap();
        }
        conn.execute(
            "INSERT INTO category_groups (name) VALUES ('Transfers')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO categories (name, kind, system) VALUES ('Mine', 'expense', 0)",
            [],
        )
        .unwrap();
        run_migrations(&mut conn).unwrap();

        let (kind, group_id): (String, Option<i64>) = conn
            .query_row(
                "SELECT c.kind, c.group_id FROM categories c WHERE c.name = 'Revaluation'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(kind, "transfer");
        assert!(group_id.is_some(), "should attach to the Transfers group");

        // Fresh install: migrations alone must NOT create it.
        let fresh = open_in_memory().unwrap();
        let count: i64 = fresh
            .query_row(
                "SELECT COUNT(*) FROM categories WHERE name = 'Revaluation'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn log_head_seeded_at_zero() {
        let conn = open_in_memory().unwrap();
        let head: i64 = conn
            .query_row("SELECT head_seq FROM log_head WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(head, 0);
    }
}
