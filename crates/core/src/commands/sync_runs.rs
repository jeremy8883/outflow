//! Bank-sync run logs: one plain-text file per run in a `sync-logs/` folder,
//! surfaced in the Settings page (list + log modal). This module is the pure
//! filename/filesystem half — the process-spawning runner that *writes* the
//! logs lives in the server crate (`server/src/sync.rs`), which names files
//! through `running_name`/`final_name` so there is exactly one grammar.
//!
//! Filename grammar (strict, the single source of truth in `parse_name`):
//!
//!   sync-YYYYMMDD-HHMMSS-<status>.log      status ∈ running | ok | failed
//!
//! The timestamp is container-local time (SQLite `strftime(…,'localtime')`,
//! the backup-filename trick), and the status suffix encodes the outcome — a
//! run is renamed `-running` → `-ok`/`-failed` when it finishes. A `-running`
//! file left behind by a crashed/stopped server is repaired at startup by
//! `sweep_interrupted_impl`, so after boot a `-running` file on disk IS the
//! in-flight run.
//!
//! Retention mirrors the backup philosophy: `names_to_prune` compares the
//! timestamps embedded in the filenames to the NEWEST such timestamp — never
//! the machine clock — so a wrong system clock can't mass-delete history.
//! Unparseable/foreign names are always kept.

use std::path::Path;

use serde::Serialize;

use crate::dates::days_from_civil;
use crate::error::{AppError, AppResult};

/// Runs older than this many days (vs the newest run) are pruned.
pub const RETENTION_DAYS: i64 = 14;

/// Logs are served whole below this size; larger files return the tail only
/// (a pathological scraper dump shouldn't ship megabytes to the modal).
const MAX_LOG_BYTES: usize = 1024 * 1024;

const FILE_PREFIX: &str = "sync-";
const FILE_SUFFIX: &str = ".log";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Running,
    Ok,
    Failed,
}

impl RunStatus {
    fn as_str(self) -> &'static str {
        match self {
            RunStatus::Running => "running",
            RunStatus::Ok => "ok",
            RunStatus::Failed => "failed",
        }
    }
}

/// One sync run, derived purely from its log filename.
#[derive(Debug, Serialize)]
pub struct SyncRun {
    /// The full filename — the key `get_sync_log` takes back.
    pub name: String,
    /// "YYYYMMDD-HHMMSS", local time. The frontend formats it (no TZ shift).
    pub timestamp: String,
    pub status: RunStatus,
}

/// Parse a log filename into its timestamp and status. `None` = not one of
/// ours (foreign file, or a hostile name — this is the traversal guard for
/// `read_log_impl`, so it must stay strict: fixed layout, digits only, sane
/// month/day, exact status words, no separators beyond the expected dashes).
fn parse_name(name: &str) -> Option<(&str, RunStatus)> {
    let core = name.strip_prefix(FILE_PREFIX)?.strip_suffix(FILE_SUFFIX)?;
    // Fixed layout: 8 date digits, '-', 6 time digits, '-', status word.
    let bytes = core.as_bytes();
    if bytes.len() < 16 || bytes[8] != b'-' || bytes[15] != b'-' {
        return None;
    }
    let ts = &core[0..15];
    if !ts[0..8].bytes().all(|b| b.is_ascii_digit())
        || !ts[9..15].bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let month: i64 = ts[4..6].parse().ok()?;
    let day: i64 = ts[6..8].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let status = match &core[16..] {
        "running" => RunStatus::Running,
        "ok" => RunStatus::Ok,
        "failed" => RunStatus::Failed,
        _ => return None,
    };
    Some((ts, status))
}

/// Day serial (days since 1970) of a parsed timestamp's date part.
fn day_serial(ts: &str) -> i64 {
    let year: i64 = ts[0..4].parse().unwrap_or(1970);
    let month: i64 = ts[4..6].parse().unwrap_or(1);
    let day: i64 = ts[6..8].parse().unwrap_or(1);
    days_from_civil(year, month, day)
}

/// Filename for a run in flight.
pub fn running_name(ts: &str) -> String {
    format!("{FILE_PREFIX}{ts}-running{FILE_SUFFIX}")
}

/// Filename for a finished run.
pub fn final_name(ts: &str, ok: bool) -> String {
    let status = if ok { RunStatus::Ok } else { RunStatus::Failed };
    format!("{FILE_PREFIX}{ts}-{}{FILE_SUFFIX}", status.as_str())
}

/// All recognized runs in the log dir, newest first (the timestamp layout
/// makes lexicographic order chronological). A missing dir is just "no runs".
pub fn list_runs_impl(dir: &Path) -> AppResult<Vec<SyncRun>> {
    let mut runs: Vec<SyncRun> = log_file_names(dir)?
        .into_iter()
        .filter_map(|name| {
            let (ts, status) = parse_name(&name)?;
            Some(SyncRun {
                timestamp: ts.to_string(),
                status,
                name,
            })
        })
        .collect();
    runs.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(runs)
}

/// The plain-text log for one run. `name` must round-trip the grammar — that
/// (plus the fixed layout excluding `/`) is the path-traversal guard. Very
/// large logs return the tail with a truncation note as the first line.
pub fn read_log_impl(dir: &Path, name: &str) -> AppResult<String> {
    if parse_name(name).is_none() {
        return Err(AppError::Invalid(format!("not a sync log name: {name}")));
    }
    let bytes = match std::fs::read(dir.join(name)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::NotFound(format!("sync log {name}")));
        }
        Err(e) => return Err(e.into()),
    };
    if bytes.len() <= MAX_LOG_BYTES {
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    let tail = String::from_utf8_lossy(&bytes[bytes.len() - MAX_LOG_BYTES..]);
    Ok(format!(
        "… (log truncated — showing the last {} of {} bytes)\n{tail}",
        MAX_LOG_BYTES,
        bytes.len()
    ))
}

/// Which of `names` to delete: recognized, finished runs whose date is more
/// than [`RETENTION_DAYS`] older than the newest recognized run. Clock-free —
/// the newest filename is the anchor. `-running` files and anything the
/// grammar doesn't recognize are never returned.
pub fn names_to_prune(names: &[String]) -> Vec<String> {
    let newest = names
        .iter()
        .filter_map(|n| parse_name(n).map(|(ts, _)| day_serial(ts)))
        .max();
    let Some(newest) = newest else {
        return Vec::new();
    };
    names
        .iter()
        .filter(|n| {
            matches!(
                parse_name(n.as_str()),
                Some((ts, status)) if status != RunStatus::Running
                    && newest - day_serial(ts) > RETENTION_DAYS
            )
        })
        .cloned()
        .collect()
}

/// Delete expired run logs. Individual delete failures are skipped (a file
/// racing away is fine); the next prune retries.
pub fn prune_impl(dir: &Path) -> AppResult<()> {
    for name in names_to_prune(&log_file_names(dir)?) {
        let _ = std::fs::remove_file(dir.join(name));
    }
    Ok(())
}

/// Repair `-running` files left by a server that died mid-run: append an
/// explanatory line and rename them `-failed`. Run once at startup, before
/// the scheduler can start a real run. Returns how many were repaired.
pub fn sweep_interrupted_impl(dir: &Path) -> AppResult<usize> {
    let mut swept = 0;
    for name in log_file_names(dir)? {
        let Some((ts, RunStatus::Running)) = parse_name(&name) else {
            continue;
        };
        let path = dir.join(&name);
        append_line(&path, "sync: interrupted — the server was stopped mid-run");
        std::fs::rename(&path, dir.join(final_name(ts, false)))?;
        swept += 1;
    }
    Ok(swept)
}

/// Best-effort append of one line (used for the interrupted note — losing it
/// must not block the rename that actually fixes the status).
fn append_line(path: &Path, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Filenames in the log dir; a missing dir reads as empty, not an error.
fn log_file_names(dir: &Path) -> AppResult<Vec<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut names = Vec::new();
    for entry in entries {
        if let Some(name) = entry?.file_name().to_str() {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn temp_dir() -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "outflow-sync-runs-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn name(ymd: &str, status: &str) -> String {
        format!("sync-{ymd}-120000-{status}.log")
    }

    #[test]
    fn parse_name_accepts_the_grammar_and_rejects_everything_else() {
        assert_eq!(
            parse_name("sync-20260719-093015-ok.log"),
            Some(("20260719-093015", RunStatus::Ok))
        );
        assert_eq!(
            parse_name("sync-20260719-093015-failed.log"),
            Some(("20260719-093015", RunStatus::Failed))
        );
        assert_eq!(
            parse_name("sync-20260719-093015-running.log"),
            Some(("20260719-093015", RunStatus::Running))
        );
        for bad in [
            "sync-20260719-093015.log",         // no status
            "sync-20260719-093015-done.log",    // unknown status
            "sync-20260719-093015-ok.txt",      // wrong suffix
            "outflow-20260719-093015-ok.log",   // wrong prefix
            "sync-2026719-093015-ok.log",       // short date
            "sync-2026a719-093015-ok.log",      // non-digit
            "sync-20261319-093015-ok.log",      // month 13
            "sync-20260700-093015-ok.log",      // day 0
            "sync-../../etc/passwd",            // traversal
            "../sync-20260719-093015-ok.log",   // traversal
            "sync-20260719-093015-ok.log/../x", // traversal via suffix
            "",
        ] {
            assert_eq!(parse_name(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn prune_keeps_the_recent_window_and_never_touches_running_or_foreign() {
        let names = vec![
            name("20260719", "ok"),         // newest — the anchor
            name("20260710", "failed"),     // 9 days old: keep
            name("20260705", "ok"),         // 14 days old: keep (boundary)
            name("20260704", "ok"),         // 15 days old: prune
            name("20260601", "failed"),     // ancient: prune
            name("20260601", "running"),    // ancient but running: keep
            "notes.txt".to_string(),        // foreign: keep
        ];
        let mut pruned = names_to_prune(&names);
        pruned.sort();
        assert_eq!(pruned, vec![name("20260601", "failed"), name("20260704", "ok")]);
    }

    #[test]
    fn prune_of_nothing_parseable_is_empty() {
        assert!(names_to_prune(&[]).is_empty());
        assert!(names_to_prune(&["notes.txt".to_string()]).is_empty());
    }

    #[test]
    fn list_runs_sorts_newest_first_and_skips_foreign_files() {
        let dir = temp_dir();
        for n in [
            name("20260701", "ok"),
            name("20260719", "running"),
            name("20260710", "failed"),
            "README.md".to_string(),
        ] {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        let runs = list_runs_impl(&dir).unwrap();
        assert_eq!(
            runs.iter().map(|r| r.timestamp.as_str()).collect::<Vec<_>>(),
            vec!["20260719-120000", "20260710-120000", "20260701-120000"]
        );
        assert_eq!(runs[0].status, RunStatus::Running);
        assert_eq!(runs[1].status, RunStatus::Failed);
        assert_eq!(runs[0].name, name("20260719", "running"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn list_runs_of_a_missing_dir_is_empty() {
        let dir = temp_dir().join("does-not-exist");
        assert!(list_runs_impl(&dir).unwrap().is_empty());
    }

    #[test]
    fn read_log_round_trips_guards_and_reports_missing() {
        let dir = temp_dir();
        let n = name("20260719", "ok");
        std::fs::write(dir.join(&n), "line one\nline two\n").unwrap();
        assert_eq!(read_log_impl(&dir, &n).unwrap(), "line one\nline two\n");
        assert!(matches!(
            read_log_impl(&dir, "../../etc/passwd"),
            Err(AppError::Invalid(_))
        ));
        assert!(matches!(
            read_log_impl(&dir, &name("20260101", "ok")),
            Err(AppError::NotFound(_))
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sweep_marks_running_files_failed_with_a_note() {
        let dir = temp_dir();
        let stale = name("20260718", "running");
        let finished = name("20260719", "ok");
        std::fs::write(dir.join(&stale), "partial output\n").unwrap();
        std::fs::write(dir.join(&finished), "done\n").unwrap();
        assert_eq!(sweep_interrupted_impl(&dir).unwrap(), 1);
        let repaired = name("20260718", "failed");
        let text = read_log_impl(&dir, &repaired).unwrap();
        assert!(text.starts_with("partial output\n"));
        assert!(text.contains("interrupted"));
        // Untouched finished file; sweep is now a no-op.
        assert_eq!(read_log_impl(&dir, &finished).unwrap(), "done\n");
        assert_eq!(sweep_interrupted_impl(&dir).unwrap(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
