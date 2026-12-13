//! Automated backups + restore.
//!
//! Writes consistent, single-file SQLite snapshots to a user-chosen folder so
//! they can live in Dropbox (or similar). Snapshots are created by the adapters
//! on a 5-minute cadence and at shutdown, but only when the ledger actually
//! changed — see [`fingerprint`]. A snapshot is a `VACUUM INTO` copy: one
//! compact, consistent `.db` file with no `-wal`/`-shm` sidecars.
//!
//! Like [`crate::commands::settings`], the backup folder and bookkeeping are app
//! config — stored in the `settings` table, written directly, deliberately NOT
//! routed through the command_log / `apply_in_tx`.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{backup::Backup, params, Connection};
use serde::Serialize;

use crate::commands::settings;
use crate::dates::days_from_civil;
use crate::error::{AppError, AppResult};

/// Grandfather-father-son retention: keep a dense set of recent snapshots, then
/// thin older ones to one per week, month, and year. A snapshot survives if it's
/// selected by *any* tier. See [`names_to_prune`] for the (clock-free) algorithm.
///
/// Prune decisions read only the timestamps baked into the existing filenames,
/// compared to each other — never the live clock — so a wrong system clock can
/// never trigger a mass deletion. `keep_last` is a count, not a time window, so
/// the N most recent always survive regardless of what their timestamps say.
#[derive(Debug, Clone, Copy)]
pub struct RetentionPolicy {
    /// N most recent snapshots, regardless of how closely spaced.
    pub keep_last: usize,
    /// Newest snapshot in each of the most recent W distinct weeks.
    pub keep_weekly: usize,
    /// Newest snapshot in each of the most recent M distinct months.
    pub keep_monthly: usize,
    /// Newest snapshot in each of the most recent Y distinct years.
    pub keep_yearly: usize,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        // ~40 files worst case (small `.db` snapshots): dense recent history,
        // ~2 months of weekly, a year of monthly, a decade of yearly.
        Self {
            keep_last: 10,
            keep_weekly: 8,
            keep_monthly: 12,
            keep_yearly: 10,
        }
    }
}

/// Absolute path of the folder snapshots are written to. Unset → backups off.
pub const BACKUP_FOLDER_KEY: &str = "backup_folder";
/// The ledger [`fingerprint`] captured at the last successful backup, so the
/// cadence/close hooks can skip when nothing changed since.
pub const BACKUP_LAST_FINGERPRINT_KEY: &str = "backup_last_fingerprint";
/// When the last backup ran (a SQLite `datetime('now')` UTC string), for the UI.
pub const BACKUP_LAST_AT_KEY: &str = "backup_last_at";

const FILE_PREFIX: &str = "outflow-";
const FILE_SUFFIX: &str = ".db";

/// Whether the ledger has drifted from the last backup, for the Settings UI.
#[derive(Debug, Serialize)]
pub struct BackupStatus {
    /// `true` when the ledger changed since the last successful backup (or there
    /// has never been one and there's something to back up).
    pub changed: bool,
    /// When the last backup ran (a SQLite datetime string), if ever.
    pub last_at: Option<String>,
}

/// One snapshot file in the backup folder, for the Settings list.
#[derive(Debug, Serialize)]
pub struct BackupInfo {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    /// File mtime in milliseconds since the Unix epoch (0 if unavailable).
    pub modified_ms: i64,
}

/// A cheap, complete signature of "what state is the ledger in right now".
///
/// Every user mutation routes through `apply_in_tx` and does exactly one of:
/// append a row to `command_log` (which bumps the AUTOINCREMENT counter recorded
/// in `sqlite_sequence`), or move `log_head.head_seq` (undo/redo). So the pair
/// captures every state transition — including undo/redo — in O(1), with no
/// extra bookkeeping on the mutation hot path.
fn fingerprint(conn: &Connection) -> AppResult<(i64, i64)> {
    let max_seq: i64 = conn.query_row(
        "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'command_log'), 0)",
        [],
        |r| r.get(0),
    )?;
    let head: i64 = conn.query_row("SELECT head_seq FROM log_head WHERE id = 1", [], |r| r.get(0))?;
    Ok((max_seq, head))
}

fn fingerprint_str(conn: &Connection) -> AppResult<String> {
    let (max_seq, head) = fingerprint(conn)?;
    Ok(format!("{max_seq}:{head}"))
}

/// `YYYYMMDD-HHMMSS` in local time, straight from SQLite so we need no date
/// crate. The format sorts lexicographically == chronologically.
fn timestamp(conn: &Connection) -> AppResult<String> {
    Ok(conn.query_row(
        "SELECT strftime('%Y%m%d-%H%M%S', 'now', 'localtime')",
        [],
        |r| r.get(0),
    )?)
}

/// All snapshot files in `dir` (returns empty if the folder doesn't exist yet).
fn list_backup_paths(dir: &str) -> AppResult<Vec<PathBuf>> {
    let dir_path = Path::new(dir);
    if !dir_path.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(dir_path)? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name.starts_with(FILE_PREFIX) && name.ends_with(FILE_SUFFIX) {
                out.push(path);
            }
        }
    }
    Ok(out)
}

/// Delete the snapshots the [`RetentionPolicy`] doesn't keep. Selection is by
/// the timestamps in the filenames (see [`names_to_prune`]), never the live
/// clock, so a wrong system clock can't cause a mass deletion.
fn prune(dir: &str) -> AppResult<()> {
    let paths = list_backup_paths(dir)?;
    let names: Vec<String> = paths
        .iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
        .collect();
    let doomed: std::collections::HashSet<String> =
        names_to_prune(names, &RetentionPolicy::default())
            .into_iter()
            .collect();
    for path in paths {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if doomed.contains(name) {
                let _ = fs::remove_file(&path);
            }
        }
    }
    Ok(())
}

/// `VACUUM INTO` an exact file path — one compact, consistent snapshot (WAL-safe).
/// Creates the parent folder if needed. Unlike [`backup_now_impl`] this does no
/// pruning and writes no bookkeeping, so it's the right primitive for an ad-hoc
/// snapshot to a caller-chosen location (e.g. the CLI's `--out <file.db>`).
pub fn backup_to_file_impl(conn: &Connection, file: &Path) -> AppResult<()> {
    if let Some(parent) = file.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    conn.execute("VACUUM INTO ?1", params![file.to_string_lossy().to_string()])?;
    Ok(())
}

/// Write a fresh timestamped snapshot into `dir` and prune per the default
/// [`RetentionPolicy`], **without** touching the backup bookkeeping in
/// `settings`. This is the shared engine; [`backup_now_impl`] layers the
/// fingerprint/time recording on top. Use this directly for an ad-hoc folder
/// snapshot that must not disturb the app's automated-backup state (the CLI does
/// this for an explicit `--out <dir>`).
pub fn snapshot_to_folder_impl(conn: &Connection, dir: &str) -> AppResult<PathBuf> {
    fs::create_dir_all(dir)?;
    let ts = timestamp(conn)?;

    // Avoid clobbering if two backups land in the same second.
    let mut path = Path::new(dir).join(format!("{FILE_PREFIX}{ts}{FILE_SUFFIX}"));
    let mut n = 1;
    while path.exists() {
        path = Path::new(dir).join(format!("{FILE_PREFIX}{ts}-{n}{FILE_SUFFIX}"));
        n += 1;
    }

    backup_to_file_impl(conn, &path)?;
    prune(dir)?;
    Ok(path)
}

/// Force a snapshot now: a fresh timestamped file in `dir`, pruned per the
/// default [`RetentionPolicy`], plus the fingerprint + time recorded so the
/// cadence hook can skip unchanged ticks. This is what the app's timer/close
/// hooks call.
pub fn backup_now_impl(conn: &Connection, dir: &str) -> AppResult<PathBuf> {
    let path = snapshot_to_folder_impl(conn, dir)?;
    settings::set_impl(conn, BACKUP_LAST_FINGERPRINT_KEY, Some(&fingerprint_str(conn)?))?;
    let now: String = conn.query_row("SELECT datetime('now')", [], |r| r.get(0))?;
    settings::set_impl(conn, BACKUP_LAST_AT_KEY, Some(&now))?;
    Ok(path)
}

/// Snapshot only if a folder is configured and the ledger changed since the last
/// backup. This is what the 5-minute timer and the on-close/Ctrl+C hooks call;
/// it's a no-op (returns `None`) otherwise.
pub fn maybe_backup_impl(conn: &Connection) -> AppResult<Option<PathBuf>> {
    let dir = match settings::get_impl(conn, BACKUP_FOLDER_KEY)? {
        Some(d) if !d.trim().is_empty() => d,
        _ => return Ok(None),
    };
    let current = fingerprint_str(conn)?;
    if settings::get_impl(conn, BACKUP_LAST_FINGERPRINT_KEY)?.as_deref() == Some(current.as_str()) {
        return Ok(None);
    }
    Ok(Some(backup_now_impl(conn, &dir)?))
}

// --- remote (off-machine) snapshots, e.g. Dropbox --------------------------
//
// The hosted server has no local backup folder, so it pushes snapshots to a
// remote store. Core stays HTTP-free: it produces the snapshot bytes and owns
// the change-detection bookkeeping (shared with the folder path via the same
// `settings` fingerprint), while the *adapter* does the network I/O. Crucially
// the adapter uploads WITHOUT holding the DB lock — only the snapshot itself
// (below) and the bookkeeping run under the lock, both fast — so a slow upload
// never freezes user commands.

/// A prepared remote snapshot: the bytes to upload, the file name to use, and
/// the ledger fingerprint they correspond to. Produced under the DB lock; the
/// adapter then uploads/prunes lock-free and calls [`record_remote_backup`].
#[derive(Debug)]
pub struct PreparedBackup {
    pub name: String,
    pub bytes: Vec<u8>,
    pub fingerprint: String,
}

/// VACUUM a fresh snapshot and return it as bytes. Uses a temp file because
/// `VACUUM INTO` needs a path (and refuses to overwrite, so we clear any stale
/// temp first). Fast (local disk) — safe to run under the DB lock.
fn snapshot_bytes(conn: &Connection) -> AppResult<Vec<u8>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp =
        std::env::temp_dir().join(format!("outflow-snapshot-{}-{seq}.db", std::process::id()));
    if tmp.exists() {
        let _ = fs::remove_file(&tmp);
    }
    backup_to_file_impl(conn, &tmp)?;
    let bytes = fs::read(&tmp)?;
    let _ = fs::remove_file(&tmp);
    Ok(bytes)
}

/// A timestamped snapshot name that doesn't collide with one already present.
fn remote_snapshot_name(conn: &Connection, existing: &[String]) -> AppResult<String> {
    let ts = timestamp(conn)?;
    let mut name = format!("{FILE_PREFIX}{ts}{FILE_SUFFIX}");
    let mut n = 1;
    while existing.iter().any(|e| e == &name) {
        name = format!("{FILE_PREFIX}{ts}-{n}{FILE_SUFFIX}");
        n += 1;
    }
    Ok(name)
}

/// Prepare a remote snapshot. Unless `force`, skips (returns `None`) when the
/// ledger is unchanged since the last backup — that's the cadence/shutdown
/// behaviour. `force` (the manual "Back up now" button) always snapshots: if the
/// user asks for a backup, give them one regardless of the change fingerprint.
/// `existing` are the snapshot names already in the store (for name-collision
/// avoidance).
pub fn prepare_remote_backup(
    conn: &Connection,
    existing: &[String],
    force: bool,
) -> AppResult<Option<PreparedBackup>> {
    let current = fingerprint_str(conn)?;
    if !force
        && settings::get_impl(conn, BACKUP_LAST_FINGERPRINT_KEY)?.as_deref()
            == Some(current.as_str())
    {
        return Ok(None);
    }
    let name = remote_snapshot_name(conn, existing)?;
    let bytes = snapshot_bytes(conn)?;
    Ok(Some(PreparedBackup {
        name,
        bytes,
        fingerprint: current,
    }))
}

/// Record that a remote backup succeeded (the same skip bookkeeping the folder
/// path writes), so the next cadence tick is a no-op until the ledger changes.
pub fn record_remote_backup(conn: &Connection, fingerprint: &str) -> AppResult<()> {
    settings::set_impl(conn, BACKUP_LAST_FINGERPRINT_KEY, Some(fingerprint))?;
    let now: String = conn.query_row("SELECT datetime('now')", [], |r| r.get(0))?;
    settings::set_impl(conn, BACKUP_LAST_AT_KEY, Some(&now))?;
    Ok(())
}

/// The week/month/year buckets a snapshot falls into, for GFS retention.
/// Derived purely from the timestamp in the filename — never the live clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PeriodKeys {
    weekly: i64,  // 7-day bucket index (serial day / 7)
    monthly: i64, // year*12 + month
    yearly: i64,  // year
}

/// Parse the `YYYYMMDD-HHMMSS` stamp out of a snapshot filename
/// (`outflow-…​.db`, tolerating the `-N` same-second collision suffix) into its
/// period keys. Returns `None` when the name isn't one of ours or the digits
/// don't parse — callers then keep it rather than prune something they can't
/// classify.
fn period_keys(name: &str) -> Option<PeriodKeys> {
    let core = name.strip_prefix(FILE_PREFIX)?.strip_suffix(FILE_SUFFIX)?;
    // Fixed layout: 8 date digits, '-', 6 time digits (then optionally "-N").
    let bytes = core.as_bytes();
    if bytes.len() < 15 || bytes[8] != b'-' {
        return None;
    }
    if !core[0..8].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i64 = core[0..4].parse().ok()?;
    let month: i64 = core[4..6].parse().ok()?;
    let day: i64 = core[6..8].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let serial = days_from_civil(year, month, day);
    Some(PeriodKeys {
        weekly: serial.div_euclid(7),
        monthly: year * 12 + month,
        yearly: year,
    })
}

/// True for a well-formed snapshot file name (`outflow-YYYYMMDD-HHMMSS[-N].db`).
/// The server uses it to refuse anything else as a restore target, so a client
/// can't name `../other-file` in the remote store.
pub fn is_snapshot_name(name: &str) -> bool {
    !name.contains(['/', '\\']) && period_keys(name).is_some()
}

/// Given all snapshot names in the store (including one just written), return
/// the names to delete under a grandfather-father-son [`RetentionPolicy`].
///
/// A snapshot is KEPT if any tier selects it: the `keep_last` most recent, plus
/// the newest snapshot in each of the most recent `keep_weekly` weeks /
/// `keep_monthly` months / `keep_yearly` years. Foreign files and any name whose
/// timestamp won't parse are always kept, never returned for deletion.
///
/// Pure and clock-free: bucketing compares the timestamps embedded in the names
/// to each other only, so the result never depends on the machine's current
/// time — a wrong system clock can't trigger a mass deletion.
pub fn names_to_prune(names: Vec<String>, policy: &RetentionPolicy) -> Vec<String> {
    use std::collections::HashSet;

    // Consider only our snapshots; foreign files are never deleted here.
    let mut snaps: Vec<String> = names
        .into_iter()
        .filter(|n| n.starts_with(FILE_PREFIX) && n.ends_with(FILE_SUFFIX))
        .collect();
    // Newest first (lexicographic == chronological for our timestamp format).
    snaps.sort();
    snaps.reverse();

    let mut keep: HashSet<String> = HashSet::new();
    let mut weeks: HashSet<i64> = HashSet::new();
    let mut months: HashSet<i64> = HashSet::new();
    let mut years: HashSet<i64> = HashSet::new();

    for (i, name) in snaps.iter().enumerate() {
        // Recent tier: the N most recent, whatever their spacing.
        if i < policy.keep_last {
            keep.insert(name.clone());
        }
        match period_keys(name) {
            // Unclassifiable → keep, rather than risk deleting it.
            None => {
                keep.insert(name.clone());
            }
            // First (newest) snapshot seen for a bucket, while that tier still
            // has budget, is the one that tier keeps.
            Some(k) => {
                if weeks.len() < policy.keep_weekly && weeks.insert(k.weekly) {
                    keep.insert(name.clone());
                }
                if months.len() < policy.keep_monthly && months.insert(k.monthly) {
                    keep.insert(name.clone());
                }
                if years.len() < policy.keep_yearly && years.insert(k.yearly) {
                    keep.insert(name.clone());
                }
            }
        }
    }

    snaps.into_iter().filter(|n| !keep.contains(n)).collect()
}

/// Whether there are changes since the last backup, plus when it ran. A fresh,
/// never-backed-up DB compares against the `"0:0"` baseline, so a truly empty
/// ledger reads as unchanged.
pub fn status_impl(conn: &Connection) -> AppResult<BackupStatus> {
    let current = fingerprint_str(conn)?;
    let last_fp = settings::get_impl(conn, BACKUP_LAST_FINGERPRINT_KEY)?;
    Ok(BackupStatus {
        changed: current != last_fp.unwrap_or_else(|| "0:0".to_string()),
        last_at: settings::get_impl(conn, BACKUP_LAST_AT_KEY)?,
    })
}

/// Snapshots in `dir`, newest first.
pub fn list_backups_impl(dir: &str) -> AppResult<Vec<BackupInfo>> {
    let mut paths = list_backup_paths(dir)?;
    paths.sort();
    paths.reverse();
    paths
        .into_iter()
        .map(|path| {
            let meta = fs::metadata(&path)?;
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Ok(BackupInfo {
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
                path: path.to_string_lossy().to_string(),
                size_bytes: meta.len(),
                modified_ms,
            })
        })
        .collect()
}

/// Roll the *ledger* back to a snapshot, preserving app config and auth.
///
/// A snapshot is a full database, so its `settings` table would otherwise
/// overwrite the live config — reverting the backup folder, the date-display
/// preference. Since `settings` is exempt from the ledger (see
/// [`crate::commands::settings`]), we capture it first and re-apply it after
/// copying the snapshot in, then record the post-restore fingerprint so the next
/// cadence tick doesn't immediately re-back-up the just-restored state.
///
/// `users` and `sessions` are kept the same way, for security: restoring must
/// never change who can sign in. Otherwise an uploaded snapshot could plant an
/// account or a session token its author knows, and even an honest old backup
/// would resurrect deleted users, old passwords and revoked sessions (or, with
/// no users in it, reopen first-run setup). Snapshot attributions
/// (`owner_id`, `command_log.actor`) pointing at a user that doesn't exist
/// live are cleared, as deleting that user would have done.
pub fn restore_impl(conn: &mut Connection, path: &str) -> AppResult<()> {
    if !Path::new(path).is_file() {
        return Err(AppError::NotFound(format!("backup file: {path}")));
    }
    // Reject anything that isn't an Outflow DB at the current schema — protects
    // against restoring a foreign / wrong-version file (per design: no migration).
    validate_snapshot(Path::new(path))?;
    let saved = read_all_settings(conn)?;
    // Live auth rows parked in the connection's TEMP schema, which the backup
    // (main → main) doesn't touch.
    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.keep_users;
         DROP TABLE IF EXISTS temp.keep_sessions;
         CREATE TEMP TABLE keep_users AS SELECT * FROM main.users;
         CREATE TEMP TABLE keep_sessions AS SELECT * FROM main.sessions;",
    )?;

    {
        let src = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let backup = Backup::new(&src, conn)?;
        backup.run_to_completion(100_000, std::time::Duration::from_millis(0), None)?;
    }

    restore_live_auth(conn)?;
    write_all_settings(conn, &saved)?;
    settings::set_impl(conn, BACKUP_LAST_FINGERPRINT_KEY, Some(&fingerprint_str(conn)?))?;
    Ok(())
}

/// Restore from a base64-encoded snapshot (a browser upload arrives this way in
/// the JSON command body). Decodes, then [`restore_from_bytes`].
pub fn restore_from_base64(conn: &mut Connection, data: &str) -> AppResult<()> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|e| AppError::Invalid(format!("invalid upload encoding: {e}")))?;
    restore_from_bytes(conn, &bytes)
}

/// Restore from raw snapshot bytes (an uploaded file, or a Dropbox download).
/// Writes them to a temp file because rusqlite's restore needs a path, validates
/// + restores, then cleans up.
pub fn restore_from_bytes(conn: &mut Connection, bytes: &[u8]) -> AppResult<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp =
        std::env::temp_dir().join(format!("outflow-restore-{}-{seq}.db", std::process::id()));
    fs::write(&tmp, bytes)?;
    let result = restore_impl(conn, &tmp.to_string_lossy());
    let _ = fs::remove_file(&tmp);
    result
}

/// Swap the snapshot's `users`/`sessions` for the live ones parked by
/// [`restore_impl`]. Foreign keys are off for the swap so deleting the
/// snapshot's users doesn't cascade-null attributions that the live users
/// (usually the same ids) still own; dangling ones are cleared explicitly.
fn restore_live_auth(conn: &mut Connection) -> AppResult<()> {
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    let result = (|| -> AppResult<()> {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM main.sessions;
             DELETE FROM main.users;
             INSERT INTO main.users SELECT * FROM temp.keep_users;
             INSERT INTO main.sessions SELECT * FROM temp.keep_sessions;
             UPDATE main.transactions SET owner_id = NULL
               WHERE owner_id IS NOT NULL AND owner_id NOT IN (SELECT id FROM main.users);
             UPDATE main.command_log SET actor = NULL
               WHERE actor IS NOT NULL AND actor NOT IN (SELECT id FROM main.users);
             DROP TABLE temp.keep_users;
             DROP TABLE temp.keep_sessions;",
        )?;
        tx.commit()?;
        Ok(())
    })();
    conn.pragma_update(None, "foreign_keys", "ON")?;
    result
}

/// Schema objects of one kind (`table`, `trigger`, …) in a DB, excluding
/// SQLite's own `sqlite_*` internals.
fn schema_names(conn: &Connection, kind: &str) -> rusqlite::Result<std::collections::BTreeSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = ?1 AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'",
    )?;
    let names = stmt.query_map([kind], |r| r.get(0))?;
    names.collect()
}

/// Validate that `path` is an Outflow database at the schema this binary expects.
/// We deliberately do NOT migrate older snapshots — restoring a mismatched
/// schema is rejected with a clear message.
///
/// An uploaded snapshot is untrusted input, so this also refuses anything a
/// genuine Outflow DB wouldn't contain before a single query touches its data:
/// every table the migrations create must be present (extra tables are
/// tolerated — old dev DBs carry a few), and triggers/views must be exactly
/// the migrations' own. A planted trigger would otherwise ride the restore into
/// the live DB and fire on later writes (e.g. re-creating a session on
/// logout); a view named like a table could make validation itself hang.
fn validate_snapshot(path: &Path) -> AppResult<()> {
    let src = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| AppError::Invalid(format!("couldn't open the backup file: {e}")))?;
    let not_outflow = || AppError::Invalid("This file doesn't look like an Outflow backup.".into());
    let reference = crate::db::migrated_in_memory()?;
    let snapshot_tables = schema_names(&src, "table").map_err(|_| not_outflow())?;
    if !schema_names(&reference, "table")?.is_subset(&snapshot_tables) {
        return Err(not_outflow());
    }
    for kind in ["trigger", "view"] {
        if schema_names(&src, kind).map_err(|_| not_outflow())? != schema_names(&reference, kind)? {
            return Err(AppError::Invalid(format!(
                "This backup contains a {kind} Outflow doesn't create, so it won't be restored."
            )));
        }
    }
    let check: String = src
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|_| not_outflow())?;
    if check != "ok" {
        return Err(AppError::Invalid(format!("This backup file is damaged ({check}).")));
    }
    let version: i64 = src
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |r| r.get(0),
        )
        .map_err(|_| not_outflow())?;
    let expected = crate::db::current_schema_version();
    if version != expected {
        return Err(AppError::Invalid(format!(
            "This backup is from a different app version (database schema v{version}, \
             this app expects v{expected}). Restore it with a matching version of Outflow."
        )));
    }
    Ok(())
}

fn read_all_settings(conn: &Connection) -> AppResult<Vec<(String, String)>> {
    let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn write_all_settings(conn: &Connection, items: &[(String, String)]) -> AppResult<()> {
    conn.execute("DELETE FROM settings", [])?;
    for (k, v) in items {
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
            params![k, v],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::log::{apply_in_tx, undo, Op};
    use crate::db::open_in_memory;
    use crate::models::Account;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("outflow_backup_{}_{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Append one undoable mutation so the fingerprint moves.
    fn mutate(conn: &mut Connection, id: i64) {
        let tx = conn.transaction().unwrap();
        let row = Account {
            id,
            name: format!("A{id}"),
            kind: "checking".into(),
            currency: "AUD".into(),
            wallet_address: None,
            created_at: "2026-06-20 00:00:00".into(),
        };
        apply_in_tx(
            &tx,
            "account.create",
            &vec![Op::CreateAccount { row }],
            &vec![Op::DeleteAccount { id }],
        )
        .unwrap();
        tx.commit().unwrap();
    }

    fn count_accounts(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn fingerprint_moves_on_mutation_and_undo() {
        let mut conn = open_in_memory().unwrap();
        let f0 = fingerprint(&conn).unwrap();
        mutate(&mut conn, 1);
        let f1 = fingerprint(&conn).unwrap();
        assert_ne!(f0, f1, "a new mutation must change the fingerprint");
        undo(&mut conn).unwrap();
        let f2 = fingerprint(&conn).unwrap();
        assert_ne!(f1, f2, "an undo must change the fingerprint");
    }

    /// `outflow-YYYYMMDD-HHMMSS.db` for the given date at midnight.
    fn snap(ymd: &str) -> String {
        format!("{FILE_PREFIX}{ymd}-000000{FILE_SUFFIX}")
    }

    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    #[test]
    fn weekly_buckets_step_on_week_boundaries() {
        // Exactly a week apart → weekly buckets one apart.
        let a = days_from_civil(2026, 3, 2);
        let b = days_from_civil(2026, 3, 9);
        assert_eq!(b - a, 7);
        assert_eq!(b.div_euclid(7) - a.div_euclid(7), 1);
    }

    #[test]
    fn period_keys_parses_and_rejects() {
        let k = period_keys("outflow-20260315-123456.db").unwrap();
        assert_eq!(k.yearly, 2026);
        assert_eq!(k.monthly, 2026 * 12 + 3);
        // The same-second collision suffix still parses.
        assert!(period_keys("outflow-20260315-123456-2.db").is_some());
        // Foreign / malformed names don't classify.
        assert!(period_keys("unrelated.txt").is_none());
        assert!(period_keys("outflow-2026xx15-123456.db").is_none());
        assert!(period_keys("outflow-20261315-123456.db").is_none()); // month 13
    }

    #[test]
    fn names_to_prune_keeps_foreign_and_unparseable() {
        let names = vec![
            snap("20200101"),
            "unrelated.txt".to_string(),          // not a snapshot: never touched
            "outflow-nonsense.db".to_string(),    // ours by name, unparseable: kept
        ];
        // Aggressive policy that would prune everything classifiable and old.
        let policy = RetentionPolicy {
            keep_last: 0,
            keep_weekly: 0,
            keep_monthly: 0,
            keep_yearly: 0,
        };
        let pruned = names_to_prune(names, &policy);
        // Foreign file is never returned; the unparseable snapshot is kept.
        assert_eq!(pruned, vec![snap("20200101")]);
    }

    #[test]
    fn keep_last_keeps_most_recent_regardless_of_spacing() {
        let names = vec![
            snap("20260101"),
            snap("20260102"),
            snap("20260103"),
            snap("20260104"),
            snap("20260105"),
        ];
        let policy = RetentionPolicy {
            keep_last: 3,
            keep_weekly: 0,
            keep_monthly: 0,
            keep_yearly: 0,
        };
        let pruned = sorted(names_to_prune(names, &policy));
        assert_eq!(pruned, vec![snap("20260101"), snap("20260102")]);
    }

    #[test]
    fn yearly_tier_keeps_newest_in_recent_years() {
        let names = vec![
            snap("20240301"),
            snap("20240901"),
            snap("20250301"),
            snap("20250901"),
            snap("20260301"),
            snap("20260901"),
        ];
        let policy = RetentionPolicy {
            keep_last: 0,
            keep_weekly: 0,
            keep_monthly: 0,
            keep_yearly: 2,
        };
        let pruned = sorted(names_to_prune(names, &policy));
        // Keep the newest of the two most-recent years (2026, 2025); prune the
        // rest, including all of 2024.
        assert_eq!(
            pruned,
            vec![
                snap("20240301"),
                snap("20240901"),
                snap("20250301"),
                snap("20260301"),
            ],
        );
    }

    #[test]
    fn weekly_tier_keeps_newest_in_recent_weeks() {
        // Each 7 days apart → three distinct weekly buckets.
        let names = vec![snap("20260302"), snap("20260309"), snap("20260316")];
        let policy = RetentionPolicy {
            keep_last: 0,
            keep_weekly: 2,
            keep_monthly: 0,
            keep_yearly: 0,
        };
        let pruned = names_to_prune(names, &policy);
        // Only the oldest of the three weeks falls outside the 2-week budget.
        assert_eq!(pruned, vec![snap("20260302")]);
    }

    #[test]
    fn gfs_burst_collapses_but_older_anchors_survive() {
        // Four backups in one minute (the "busy afternoon"), plus older ones.
        let burst = [
            "outflow-20260630-091500.db",
            "outflow-20260630-091000.db",
            "outflow-20260630-090500.db",
            "outflow-20260630-090000.db",
        ];
        let names = vec![
            burst[0].to_string(),
            burst[1].to_string(),
            burst[2].to_string(),
            burst[3].to_string(),
            snap("20260601"), // earlier June week
            snap("20260501"), // May
            snap("20250101"), // last year
        ];
        let policy = RetentionPolicy {
            keep_last: 2,
            keep_weekly: 2,
            keep_monthly: 3,
            keep_yearly: 2,
        };
        let pruned = sorted(names_to_prune(names, &policy));
        // Only the 3rd/4th-newest of the same-second burst are dropped; the two
        // newest survive (keep_last) and every older anchor (June 1, May, 2025)
        // is preserved by the weekly/monthly/yearly tiers.
        assert_eq!(
            pruned,
            sorted(vec![burst[2].to_string(), burst[3].to_string()]),
        );
    }

    #[test]
    fn prepare_remote_backup_skips_when_unchanged() {
        let mut conn = open_in_memory().unwrap();
        mutate(&mut conn, 1);

        let prepared = prepare_remote_backup(&conn, &[], false)
            .unwrap()
            .expect("changed ledger should prepare a snapshot");
        assert!(prepared.name.starts_with(FILE_PREFIX));
        assert!(!prepared.bytes.is_empty());
        record_remote_backup(&conn, &prepared.fingerprint).unwrap();

        // Nothing changed since the recorded backup → no-op for the cadence path.
        assert!(prepare_remote_backup(&conn, &[], false).unwrap().is_none());
        // ...but `force` (the manual button) snapshots anyway.
        assert!(prepare_remote_backup(&conn, &[], true).unwrap().is_some());

        // A fresh mutation → prepares again even without force.
        mutate(&mut conn, 2);
        assert!(prepare_remote_backup(&conn, &[], false).unwrap().is_some());
    }

    #[test]
    fn maybe_backup_is_a_noop_when_unchanged() {
        let dir = temp_dir();
        let dir_s = dir.to_str().unwrap();
        let mut conn = open_in_memory().unwrap();
        settings::set_impl(&conn, BACKUP_FOLDER_KEY, Some(dir_s)).unwrap();

        // No folder change yet → first call backs up, second is a no-op.
        mutate(&mut conn, 1);
        assert!(maybe_backup_impl(&conn).unwrap().is_some());
        assert!(maybe_backup_impl(&conn).unwrap().is_none());

        // A fresh mutation makes it back up again.
        mutate(&mut conn, 2);
        assert!(maybe_backup_impl(&conn).unwrap().is_some());
    }

    #[test]
    fn maybe_backup_off_without_folder() {
        let conn = open_in_memory().unwrap();
        assert!(maybe_backup_impl(&conn).unwrap().is_none());
    }

    #[test]
    fn status_tracks_changes_since_last_backup() {
        let dir = temp_dir();
        let dir_s = dir.to_str().unwrap();
        let mut conn = open_in_memory().unwrap();

        // Fresh, empty, never-backed-up ledger reads as unchanged.
        assert!(!status_impl(&conn).unwrap().changed);
        assert!(status_impl(&conn).unwrap().last_at.is_none());

        mutate(&mut conn, 1);
        assert!(status_impl(&conn).unwrap().changed, "a mutation is a pending change");

        backup_now_impl(&conn, dir_s).unwrap();
        let s = status_impl(&conn).unwrap();
        assert!(!s.changed, "right after a backup nothing is pending");
        assert!(s.last_at.is_some());

        mutate(&mut conn, 2);
        assert!(status_impl(&conn).unwrap().changed);
    }

    #[test]
    fn backup_to_file_writes_an_openable_snapshot() {
        let dir = temp_dir();
        let mut conn = open_in_memory().unwrap();
        mutate(&mut conn, 1);
        mutate(&mut conn, 2);

        let file = dir.join("nested").join("exact.db");
        backup_to_file_impl(&conn, &file).unwrap();

        // Parent folder was created and the snapshot is a valid DB with the data.
        assert!(file.is_file());
        let snap = Connection::open(&file).unwrap();
        assert_eq!(count_accounts(&snap), 2);
    }

    #[test]
    fn folder_snapshot_does_not_touch_bookkeeping() {
        let dir = temp_dir();
        let dir_s = dir.to_str().unwrap();
        let mut conn = open_in_memory().unwrap();
        mutate(&mut conn, 1);

        // An ad-hoc folder snapshot writes a file but leaves the app's
        // "changed since last backup" state untouched.
        snapshot_to_folder_impl(&conn, dir_s).unwrap();
        assert_eq!(list_backups_impl(dir_s).unwrap().len(), 1);
        assert!(status_impl(&conn).unwrap().changed, "bookkeeping must be unmoved");
        assert!(settings::get_impl(&conn, BACKUP_LAST_FINGERPRINT_KEY).unwrap().is_none());

        // Whereas backup_now_impl records it, clearing the pending change.
        backup_now_impl(&conn, dir_s).unwrap();
        assert!(!status_impl(&conn).unwrap().changed);
    }

    #[test]
    fn prune_burst_keeps_recent_via_keep_last() {
        // 13 backups in a tight loop land in the same second (collision suffixes),
        // so they share every week/month/year bucket. Only `keep_last` (10) of the
        // default policy applies, leaving 10 on disk — the folder path is wired to
        // the GFS `names_to_prune`.
        let dir = temp_dir();
        let dir_s = dir.to_str().unwrap();
        let mut conn = open_in_memory().unwrap();
        for i in 1..=13 {
            mutate(&mut conn, i);
            backup_now_impl(&conn, dir_s).unwrap();
        }
        assert_eq!(
            list_backups_impl(dir_s).unwrap().len(),
            RetentionPolicy::default().keep_last,
        );
    }

    #[test]
    fn backup_restore_roundtrip_preserves_settings() {
        let dir = temp_dir();
        let dir_s = dir.to_str().unwrap();
        let mut conn = open_in_memory().unwrap();
        settings::set_impl(&conn, BACKUP_FOLDER_KEY, Some(dir_s)).unwrap();

        mutate(&mut conn, 1);
        mutate(&mut conn, 2);
        let snapshot = backup_now_impl(&conn, dir_s).unwrap();

        // Change the folder and add more data after the snapshot.
        settings::set_impl(&conn, BACKUP_FOLDER_KEY, Some("/elsewhere/backups")).unwrap();
        mutate(&mut conn, 3);
        assert_eq!(count_accounts(&conn), 3);

        restore_impl(&mut conn, snapshot.to_str().unwrap()).unwrap();

        // Ledger rolled back to the 2-account snapshot...
        assert_eq!(count_accounts(&conn), 2);
        // ...but the *current* backup folder survived (not the snapshot's).
        assert_eq!(
            settings::get_impl(&conn, BACKUP_FOLDER_KEY).unwrap().as_deref(),
            Some("/elsewhere/backups"),
        );
        // And the just-restored state counts as already-backed-up.
        assert!(maybe_backup_impl(&conn).unwrap().is_none());
    }

    #[test]
    fn restore_keeps_live_users_and_sessions() {
        use crate::commands::users;
        let dir = temp_dir();
        let dir_s = dir.to_str().unwrap();
        let mut conn = open_in_memory().unwrap();
        // The snapshot holds an "intruder" account and a live session for it.
        let intruder = users::create_impl(&conn, "intruder", None, "password123").unwrap();
        let planted = users::create_session(&conn, intruder.id, true).unwrap();
        mutate(&mut conn, 1);
        let snapshot = backup_now_impl(&conn, dir_s).unwrap();

        // Live state moves on: the intruder is deleted, a real owner exists.
        let owner = users::create_impl(&conn, "owner", None, "password456").unwrap();
        users::delete_impl(&conn, intruder.id).unwrap();
        let owner_session = users::create_session(&conn, owner.id, true).unwrap();

        restore_impl(&mut conn, snapshot.to_str().unwrap()).unwrap();

        assert_eq!(count_accounts(&conn), 1, "ledger came from the snapshot");
        assert!(users::session_user_impl(&conn, &planted.token).unwrap().is_none());
        assert_eq!(
            users::session_user_impl(&conn, &owner_session.token).unwrap().map(|u| u.id),
            Some(owner.id),
        );
        let names: Vec<String> = conn
            .prepare("SELECT username FROM users")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(names, vec!["owner".to_string()]);
        let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(fk, 1, "foreign keys back on after the swap");
    }

    #[test]
    fn restore_rejects_planted_triggers_and_views() {
        let dir = temp_dir();
        let dir_s = dir.to_str().unwrap();
        let mut conn = open_in_memory().unwrap();
        mutate(&mut conn, 1);
        let snapshot = backup_now_impl(&conn, dir_s).unwrap();
        let path = snapshot.to_str().unwrap();
        {
            let evil = Connection::open(path).unwrap();
            evil.execute_batch(
                "CREATE TRIGGER keep_me AFTER DELETE ON sessions BEGIN
                   INSERT INTO sessions VALUES (old.token_hash, old.user_id, old.created_at, old.expires_at);
                 END;",
            )
            .unwrap();
        }
        let err = restore_impl(&mut conn, path).unwrap_err();
        assert!(err.to_string().contains("trigger"), "{err}");

        let snapshot2 = backup_now_impl(&conn, dir_s).unwrap();
        let path2 = snapshot2.to_str().unwrap();
        {
            let evil = Connection::open(path2).unwrap();
            evil.execute_batch("CREATE VIEW v AS SELECT 1;").unwrap();
        }
        assert!(restore_impl(&mut conn, path2).is_err());

        // A file that isn't an Outflow DB at all.
        let other = dir.join("other.db");
        Connection::open(&other).unwrap().execute_batch("CREATE TABLE schema_version (version INTEGER);").unwrap();
        assert!(restore_impl(&mut conn, other.to_str().unwrap()).is_err());
        assert_eq!(count_accounts(&conn), 1, "live ledger untouched");
    }

    #[test]
    fn snapshot_name_filter() {
        assert!(is_snapshot_name("outflow-20260315-123456.db"));
        assert!(is_snapshot_name("outflow-20260315-123456-2.db"));
        assert!(!is_snapshot_name("../outflow-20260315-123456.db"));
        assert!(!is_snapshot_name("outflow-20260315-123456/../../x.db"));
        assert!(!is_snapshot_name("secrets.json"));
    }
}
