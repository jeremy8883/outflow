//! Non-undoable app configuration (key/value). Distinct from the ledger state
//! tables: settings are config, not user-level mutations, so they're written
//! directly and are intentionally NOT routed through `commands::log::apply_in_tx`
//! / the command_log — the same carve-out schema migrations have. See
//! `migrations/0008_settings.sql`.

use rusqlite::{params, Connection, OptionalExtension};

use crate::commands::{exchange_rates, validate};
use crate::error::{AppError, AppResult};

pub fn get_impl(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
}

/// Upsert a setting. A `None`/blank value clears the key (so "unset" and "empty"
/// are the same, which is what the UI wants for the optional CLI path).
pub fn set_impl(conn: &Connection, key: &str, value: Option<&str>) -> AppResult<()> {
    match value.map(str::trim) {
        Some(v) if !v.is_empty() => {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, v],
            )?;
        }
        _ => {
            conn.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        }
    }
    Ok(())
}


/// The only keys a client (the HTTP `set_setting` command) may write. Everything
/// else in `settings` is server-side bookkeeping (backup fingerprints, the
/// local backup folder, sync schedule state) — letting a client set those would
/// e.g. point the backup timer at an arbitrary server directory.
pub const CLIENT_WRITABLE_KEYS: &[&str] = &["date_display_format", "default_currency"];

/// `set_impl` for client-originated writes: allow-listed keys, validated values.
pub fn set_from_client_impl(conn: &Connection, key: &str, value: Option<&str>) -> AppResult<()> {
    if !CLIENT_WRITABLE_KEYS.contains(&key) {
        return Err(AppError::Invalid(format!("setting {key:?} can't be changed from the app")));
    }
    if let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) {
        let ok = match key {
            "default_currency" => {
                validate::is_iso_currency(v) && !exchange_rates::is_crypto_currency(v)
            }
            // A display pattern like "DD-MM-YYYY": short, and only date tokens
            // and separators.
            _ => v.len() <= 32 && v.chars().all(|c| c.is_ascii_alphanumeric() || " -/.,".contains(c)),
        };
        if !ok {
            return Err(AppError::Invalid(format!("invalid value for {key}: {v:?}")));
        }
    }
    set_impl(conn, key, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_in_memory;

    #[test]
    fn set_get_update_clear() {
        let conn = open_in_memory().unwrap();
        assert_eq!(get_impl(&conn, "k").unwrap(), None);

        set_impl(&conn, "k", Some("/usr/local/bin/claude")).unwrap();
        assert_eq!(get_impl(&conn, "k").unwrap().as_deref(), Some("/usr/local/bin/claude"));

        set_impl(&conn, "k", Some("/opt/homebrew/bin/claude")).unwrap();
        assert_eq!(get_impl(&conn, "k").unwrap().as_deref(), Some("/opt/homebrew/bin/claude"));

        // Blank clears the key.
        set_impl(&conn, "k", Some("   ")).unwrap();
        assert_eq!(get_impl(&conn, "k").unwrap(), None);

        set_impl(&conn, "k", Some("x")).unwrap();
        set_impl(&conn, "k", None).unwrap();
        assert_eq!(get_impl(&conn, "k").unwrap(), None);
    }

    #[test]
    fn client_writes_are_allow_listed_and_validated() {
        let conn = crate::db::open_in_memory().unwrap();
        assert!(set_from_client_impl(&conn, "backup_folder", Some("/app/dist")).is_err());
        assert!(set_from_client_impl(&conn, "backup_last_fingerprint", Some("x")).is_err());
        assert!(set_from_client_impl(&conn, "default_currency", Some("aud&x=1")).is_err());
        assert!(set_from_client_impl(&conn, "default_currency", Some("BTC")).is_err());
        assert!(set_from_client_impl(&conn, "date_display_format", Some("<script>")).is_err());
        set_from_client_impl(&conn, "default_currency", Some("USD")).unwrap();
        set_from_client_impl(&conn, "date_display_format", Some("YYYY-MM-DD")).unwrap();
        assert_eq!(get_impl(&conn, "default_currency").unwrap().as_deref(), Some("USD"));
        set_from_client_impl(&conn, "default_currency", None).unwrap();
        assert_eq!(get_impl(&conn, "default_currency").unwrap(), None);
    }
}
