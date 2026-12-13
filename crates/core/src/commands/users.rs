//! User accounts + sessions — the auth layer behind every `/api/*` route.
//!
//! Auth state, not ledger state: like `settings`, these tables are written
//! directly and deliberately NOT routed through `commands::log::apply_in_tx` /
//! the command_log (logging in isn't an undoable ledger mutation). See
//! `migrations/0013_users.sql`.
//!
//! Model: passwords are argon2id PHC strings; a login mints a random 32-byte
//! token whose **SHA-256** is stored in `sessions` (backups include the DB and
//! leave the machine, so a leaked snapshot must not contain working
//! credentials — the raw token exists only in the client's cookie / native
//! storage). Auth is ON whenever at least one user exists; an empty `users`
//! table means the app is in first-run setup.

use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};

/// Public shape of a user — never carries the password hash.
#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub created_at: String,
}

/// A freshly minted login: the raw token goes back to the client (cookie +
/// native bridge); only its hash is in the DB.
#[derive(Debug, Clone, Serialize)]
pub struct Session {
    pub token: String,
    pub user: User,
}

/// "Remember me" sessions live this long; matches the 1-year cookie Max-Age
/// the server sets for them.
const REMEMBERED_SESSION_DAYS: i64 = 365;
/// Non-remembered logins ride a browser-session cookie (gone when the browser
/// closes); this server-side expiry is the backstop for browsers that restore
/// session cookies indefinitely.
const SHORT_SESSION_DAYS: i64 = 7;
const MIN_PASSWORD_LEN: usize = 8;
const MAX_USERNAME_LEN: usize = 64;

fn sha256_hex(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    let out = h.finalize();
    let mut s = String::with_capacity(out.len() * 2);
    for b in out {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn hash_password(password: &str) -> AppResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Auth(format!("couldn't hash password: {e}")))
}

fn verify_password(password: &str, phc: &str) -> bool {
    PasswordHash::new(phc)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

fn row_to_user(r: &rusqlite::Row) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        created_at: r.get(3)?,
    })
}

pub fn has_users_impl(conn: &Connection) -> AppResult<bool> {
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
    Ok(n > 0)
}

pub fn list_impl(conn: &Connection) -> AppResult<Vec<User>> {
    let mut stmt = conn.prepare(
        "SELECT id, username, display_name, created_at FROM users ORDER BY username COLLATE NOCASE",
    )?;
    let users = stmt
        .query_map([], row_to_user)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(users)
}

/// Create a user. Any authed user may add another (it's a household app);
/// the very first user goes through `setup_impl` instead.
pub fn create_impl(
    conn: &Connection,
    username: &str,
    display_name: Option<&str>,
    password: &str,
) -> AppResult<User> {
    let username = username.trim();
    if username.is_empty() {
        return Err(AppError::Invalid("username is required".into()));
    }
    if username.len() > MAX_USERNAME_LEN {
        return Err(AppError::Invalid("username is too long".into()));
    }
    if password.len() < MIN_PASSWORD_LEN {
        return Err(AppError::Invalid(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        )));
    }
    let taken: bool = conn
        .query_row(
            "SELECT 1 FROM users WHERE username = ?1 COLLATE NOCASE",
            params![username],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if taken {
        return Err(AppError::Invalid(format!(
            "username \"{username}\" is already taken"
        )));
    }
    let display_name = display_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(username);
    let hash = hash_password(password)?;
    conn.execute(
        "INSERT INTO users (username, display_name, password_hash) VALUES (?1, ?2, ?3)",
        params![username, display_name, hash],
    )?;
    let id = conn.last_insert_rowid();
    conn.query_row(
        "SELECT id, username, display_name, created_at FROM users WHERE id = ?1",
        params![id],
        row_to_user,
    )
    .map_err(Into::into)
}

/// First-run setup: create the very first user. Guarded so the open `/api/setup`
/// endpoint can't be used to add accounts once the app has an owner.
pub fn setup_impl(
    conn: &Connection,
    username: &str,
    display_name: Option<&str>,
    password: &str,
) -> AppResult<User> {
    if has_users_impl(conn)? {
        return Err(AppError::Invalid("the app is already set up".into()));
    }
    create_impl(conn, username, display_name, password)
}

/// The stored credential for a login attempt: `(user id, PHC hash)`, or `None`
/// for an unknown username. Step 1 of a login — the only part that needs the
/// DB; the slow argon2 check ([`verify_login`]) then runs WITHOUT the
/// connection lock, so a burst of logins can't stall every other request.
pub fn login_lookup_impl(conn: &Connection, username: &str) -> AppResult<Option<(i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT id, password_hash FROM users WHERE username = ?1 COLLATE NOCASE",
            params![username.trim()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Step 2 of a login (no DB): the user id if `password` matches. An unknown
/// username still runs exactly one argon2 verify — against a dummy hash
/// computed once per process — so timing doesn't reveal which usernames exist.
pub fn verify_login(found: Option<&(i64, String)>, password: &str) -> Option<i64> {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    match found {
        Some((id, phc)) => verify_password(password, phc).then_some(*id),
        None => {
            let dummy = DUMMY.get_or_init(|| hash_password("!").unwrap_or_default());
            verify_password(password, dummy);
            None
        }
    }
}

/// Verify credentials and mint a session, all on one connection (the CLI and
/// tests; the server splits the steps to release the lock — see
/// [`login_lookup_impl`]). The error is identical for "no such user" and
/// "wrong password". `remember` picks the session lifetime — see the two
/// `*_SESSION_DAYS` consts.
pub fn login_impl(
    conn: &Connection,
    username: &str,
    password: &str,
    remember: bool,
) -> AppResult<Session> {
    let found = login_lookup_impl(conn, username)?;
    let user_id = verify_login(found.as_ref(), password)
        .ok_or_else(|| AppError::Auth("invalid username or password".into()))?;
    create_session(conn, user_id, remember)
}

/// Mint a session for a known-authenticated user (login and first-run setup).
pub fn create_session(conn: &Connection, user_id: i64, remember: bool) -> AppResult<Session> {
    // Opportunistic cleanup — sessions have no other reaper.
    conn.execute(
        "DELETE FROM sessions WHERE expires_at <= datetime('now')",
        [],
    )?;
    // 32 bytes straight from the OS CSPRNG is the session credential.
    let mut raw = [0u8; 32];
    OsRng.fill_bytes(&mut raw);
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let days = if remember { REMEMBERED_SESSION_DAYS } else { SHORT_SESSION_DAYS };
    conn.execute(
        "INSERT INTO sessions (token_hash, user_id, expires_at)
         VALUES (?1, ?2, datetime('now', ?3))",
        params![sha256_hex(&token), user_id, format!("+{days} days")],
    )?;
    let user = conn.query_row(
        "SELECT id, username, display_name, created_at FROM users WHERE id = ?1",
        params![user_id],
        row_to_user,
    )?;
    Ok(Session { token, user })
}

/// Resolve a presented token to its user — the per-request auth check.
/// `None` = unknown or expired.
pub fn session_user_impl(conn: &Connection, token: &str) -> AppResult<Option<User>> {
    Ok(conn
        .query_row(
            "SELECT u.id, u.username, u.display_name, u.created_at
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.expires_at > datetime('now')",
            params![sha256_hex(token)],
            row_to_user,
        )
        .optional()?)
}

/// Revoke one session (sign out). Unknown tokens are a no-op.
pub fn logout_impl(conn: &Connection, token: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM sessions WHERE token_hash = ?1",
        params![sha256_hex(token)],
    )?;
    Ok(())
}

/// Delete a user (their sessions cascade). The last user is protected —
/// deleting them would silently reopen first-run setup on a live ledger.
pub fn delete_impl(conn: &Connection, id: i64) -> AppResult<()> {
    // Existence first, so an unknown id reads as NotFound rather than
    // tripping the last-user guard when only one user remains.
    let exists = conn
        .query_row("SELECT 1 FROM users WHERE id = ?1", params![id], |_| Ok(true))
        .optional()?
        .unwrap_or(false);
    if !exists {
        return Err(AppError::NotFound(format!("user {id}")));
    }
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
    if total <= 1 {
        return Err(AppError::Invalid(
            "can't delete the last user — the app must keep an owner".into(),
        ));
    }
    conn.execute("DELETE FROM users WHERE id = ?1", params![id])?;
    Ok(())
}

/// Change your own password (requires the current one). Existing sessions stay
/// valid — deliberate: this is "I want a better password", not "I've been
/// compromised"; revoking the other devices of a household member every time
/// would just be friction.
pub fn change_password_impl(
    conn: &Connection,
    user_id: i64,
    current_password: &str,
    new_password: &str,
) -> AppResult<()> {
    let phc: String = conn
        .query_row(
            "SELECT password_hash FROM users WHERE id = ?1",
            params![user_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("user {user_id}")))?;
    if !verify_password(current_password, &phc) {
        return Err(AppError::Auth("current password is incorrect".into()));
    }
    if new_password.len() < MIN_PASSWORD_LEN {
        return Err(AppError::Invalid(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        )));
    }
    let hash = hash_password(new_password)?;
    conn.execute(
        "UPDATE users SET password_hash = ?1 WHERE id = ?2",
        params![hash, user_id],
    )?;
    Ok(())
}

/// Reset a user's password without knowing the current one — the household
/// recovery path behind the login screen's "Forgot password" (any signed-in
/// member resets it from Settings → Users) and the CLI escape hatch
/// (`outflow reset-password`). Revokes the target's sessions so the old login
/// is evicted everywhere. Self-service *changes* go through
/// `change_password_impl` (which demands the current password); dispatch
/// forbids targeting yourself here so that check can't be sidestepped from an
/// unlocked browser.
pub fn reset_password_impl(conn: &Connection, user_id: i64, new_password: &str) -> AppResult<()> {
    let exists = conn
        .query_row("SELECT 1 FROM users WHERE id = ?1", params![user_id], |_| Ok(true))
        .optional()?
        .unwrap_or(false);
    if !exists {
        return Err(AppError::NotFound(format!("user {user_id}")));
    }
    if new_password.len() < MIN_PASSWORD_LEN {
        return Err(AppError::Invalid(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        )));
    }
    let hash = hash_password(new_password)?;
    conn.execute(
        "UPDATE users SET password_hash = ?1 WHERE id = ?2",
        params![hash, user_id],
    )?;
    conn.execute("DELETE FROM sessions WHERE user_id = ?1", params![user_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_in_memory;

    fn conn_with_user() -> Connection {
        let conn = open_in_memory().unwrap();
        setup_impl(&conn, "jeremy", Some("Jeremy"), "hunter2hunter2").unwrap();
        conn
    }

    #[test]
    fn setup_creates_first_user_then_locks() {
        let conn = open_in_memory().unwrap();
        assert!(!has_users_impl(&conn).unwrap());

        let u = setup_impl(&conn, "  jeremy ", None, "hunter2hunter2").unwrap();
        assert_eq!(u.username, "jeremy");
        assert_eq!(u.display_name, "jeremy"); // defaults to username
        assert!(has_users_impl(&conn).unwrap());

        // Second setup attempt must be rejected — the endpoint is open.
        let err = setup_impl(&conn, "mallory", None, "password123").unwrap_err();
        assert!(matches!(err, AppError::Invalid(_)));
    }

    #[test]
    fn create_validates() {
        let conn = conn_with_user();
        assert!(matches!(
            create_impl(&conn, "", None, "password123").unwrap_err(),
            AppError::Invalid(_)
        ));
        assert!(matches!(
            create_impl(&conn, "amy", None, "short").unwrap_err(),
            AppError::Invalid(_)
        ));
        // Case-insensitive duplicate.
        assert!(matches!(
            create_impl(&conn, "JEREMY", None, "password123").unwrap_err(),
            AppError::Invalid(_)
        ));
    }

    #[test]
    fn login_mints_session_and_resolves_user() {
        let conn = conn_with_user();
        let s = login_impl(&conn, "Jeremy", "hunter2hunter2", true).unwrap(); // case-insensitive
        assert_eq!(s.user.username, "jeremy");
        assert_eq!(s.token.len(), 64); // 32 bytes hex

        // The raw token is not in the DB — only its hash.
        let stored: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE token_hash = ?1",
                params![s.token],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, 0);

        let resolved = session_user_impl(&conn, &s.token).unwrap().unwrap();
        assert_eq!(resolved.id, s.user.id);
        assert!(session_user_impl(&conn, "not-a-token").unwrap().is_none());
    }

    #[test]
    fn login_rejects_bad_credentials_uniformly() {
        let conn = conn_with_user();
        let wrong_pw = login_impl(&conn, "jeremy", "wrongwrong", true).unwrap_err();
        let no_user = login_impl(&conn, "nobody", "wrongwrong", true).unwrap_err();
        assert_eq!(wrong_pw.to_string(), no_user.to_string());
        assert!(matches!(wrong_pw, AppError::Auth(_)));
    }

    #[test]
    fn expired_sessions_are_dead_and_reaped() {
        let conn = conn_with_user();
        let s = login_impl(&conn, "jeremy", "hunter2hunter2", true).unwrap();
        conn.execute(
            "UPDATE sessions SET expires_at = datetime('now', '-1 day')",
            [],
        )
        .unwrap();
        assert!(session_user_impl(&conn, &s.token).unwrap().is_none());

        // The next login sweeps the expired row.
        login_impl(&conn, "jeremy", "hunter2hunter2", true).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn logout_revokes() {
        let conn = conn_with_user();
        let s = login_impl(&conn, "jeremy", "hunter2hunter2", true).unwrap();
        logout_impl(&conn, &s.token).unwrap();
        assert!(session_user_impl(&conn, &s.token).unwrap().is_none());
    }

    #[test]
    fn delete_cascades_sessions_and_protects_last_user() {
        let conn = conn_with_user();
        // Only user → protected.
        let only = list_impl(&conn).unwrap()[0].id;
        assert!(matches!(
            delete_impl(&conn, only).unwrap_err(),
            AppError::Invalid(_)
        ));

        let amy = create_impl(&conn, "amy", Some("Amy"), "password123").unwrap();
        let s = login_impl(&conn, "amy", "password123", true).unwrap();
        delete_impl(&conn, amy.id).unwrap();
        // Her session died with her (FK cascade).
        assert!(session_user_impl(&conn, &s.token).unwrap().is_none());
        assert!(matches!(
            delete_impl(&conn, amy.id).unwrap_err(),
            AppError::NotFound(_)
        ));
    }

    #[test]
    fn change_password_requires_current() {
        let conn = conn_with_user();
        let id = list_impl(&conn).unwrap()[0].id;
        assert!(matches!(
            change_password_impl(&conn, id, "wrong", "newpassword1").unwrap_err(),
            AppError::Auth(_)
        ));
        assert!(matches!(
            change_password_impl(&conn, id, "hunter2hunter2", "short").unwrap_err(),
            AppError::Invalid(_)
        ));
        change_password_impl(&conn, id, "hunter2hunter2", "newpassword1").unwrap();
        assert!(login_impl(&conn, "jeremy", "hunter2hunter2", true).is_err());
        login_impl(&conn, "jeremy", "newpassword1", true).unwrap();
    }

    #[test]
    fn remember_picks_the_session_lifetime() {
        let conn = conn_with_user();
        // Not remembered → the 7-day backstop, nowhere near a year.
        let s = login_impl(&conn, "jeremy", "hunter2hunter2", false).unwrap();
        let short_ok: bool = conn
            .query_row(
                "SELECT expires_at <= datetime('now', '+8 days') FROM sessions",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(short_ok, "non-remembered session should expire within days");
        logout_impl(&conn, &s.token).unwrap();

        // Remembered → roughly a year out.
        login_impl(&conn, "jeremy", "hunter2hunter2", true).unwrap();
        let long_ok: bool = conn
            .query_row(
                "SELECT expires_at > datetime('now', '+300 days') FROM sessions",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(long_ok, "remembered session should last ~a year");
    }

    #[test]
    fn reset_password_needs_no_current_and_revokes_sessions() {
        let conn = conn_with_user();
        let amy = create_impl(&conn, "amy", None, "password123").unwrap();
        let s = login_impl(&conn, "amy", "password123", true).unwrap();

        // Validation still applies; unknown users are NotFound.
        assert!(matches!(
            reset_password_impl(&conn, amy.id, "short").unwrap_err(),
            AppError::Invalid(_)
        ));
        assert!(matches!(
            reset_password_impl(&conn, 999, "longenough1").unwrap_err(),
            AppError::NotFound(_)
        ));

        reset_password_impl(&conn, amy.id, "brandnewpw1").unwrap();
        // Old credentials and old sessions are both dead...
        assert!(login_impl(&conn, "amy", "password123", true).is_err());
        assert!(session_user_impl(&conn, &s.token).unwrap().is_none());
        // ...and the new password works.
        login_impl(&conn, "amy", "brandnewpw1", true).unwrap();
    }

    #[test]
    fn list_is_sorted_and_hash_free() {
        let conn = conn_with_user();
        create_impl(&conn, "amy", None, "password123").unwrap();
        let names: Vec<String> = list_impl(&conn)
            .unwrap()
            .into_iter()
            .map(|u| u.username)
            .collect();
        assert_eq!(names, vec!["amy", "jeremy"]);
    }
}
