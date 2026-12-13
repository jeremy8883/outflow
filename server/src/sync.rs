//! Bank sync: runs a user-supplied script — a bring-your-own bank exporter.
//! Outflow itself stays bank-agnostic: the script path comes from
//! `$OUTFLOW_SYNC_SCRIPT`, its credentials from whatever env vars the host
//! exports alongside it, and the schedule from `$OUTFLOW_SYNC_SCHEDULE` —
//! either a plain "HH:MM" daily time or a 5-field cron expression,
//! auto-detected (see `parse_schedule`; both server-local time). The script
//! imports via the bundled `outflow` CLI against the same WAL-mode DB, so the
//! server never holds the DB lock during a run.
//!
//! Two triggers, one code path (`SyncService::start`): the once-a-minute
//! scheduler, and the `run_sync` command behind the Settings page's "Run now"
//! button. (There used to be a stdin trigger for `hassio.addon_stdin` —
//! removed when the in-app surface landed.)
//!
//! Every run writes a per-run log file (`sync-YYYYMMDD-HHMMSS-<status>.log`
//! in `SyncService::log_dir`) that the Settings page lists and displays; the
//! filename grammar, listing, retention and crash-repair live in
//! `outflow_core::commands::sync_runs`. Output still streams to our stdout
//! with a `sync|` prefix (the add-on Log tab's live view); the log file gets
//! the raw lines plus a header/footer describing the run.
//!
//! The only DB touches here are bookkeeping: the date the schedule last fired
//! (a `settings` key — the usual non-undoable config carve-out) and SQLite's
//! `strftime` as the local clock (keeps this crate date-crate-free, same
//! trick as backup's filename timestamps).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::Connection;

use outflow_core::commands::{settings, sync_runs};

/// Env var naming the script to run (absent/blank = feature off).
const SCRIPT_ENV: &str = "OUTFLOW_SYNC_SCRIPT";

/// Env var holding the schedule: "HH:MM" (24h) for a daily run, or a 5-field
/// cron expression (see cron.rs) — both server-local time. Absent/blank = no
/// scheduled runs.
const SCHEDULE_ENV: &str = "OUTFLOW_SYNC_SCHEDULE";

/// Env var overriding where run logs are written (default: `sync-logs/` next
/// to the database).
const LOG_DIR_ENV: &str = "OUTFLOW_SYNC_LOG_DIR";

/// Settings key: when the schedule last fired, so one due moment can't fire
/// on every minute tick. Holds the local date ("YYYY-MM-DD") for a daily
/// schedule, the local minute ("YYYY-MM-DD HH:MM") for a cron one. Internal
/// bookkeeping only — nothing reads it but the scheduler.
const LAST_SCHEDULED_KEY: &str = "bank_sync_last_scheduled_date";

/// Truncate pathological single output lines (a dumped page/HTML blob) so one
/// line can't flood the log.
const MAX_LINE_CHARS: usize = 2000;

/// Hard cap on a run. Generous because a first run may `npm ci` from cold; a
/// wedged headless browser is the case this exists for.
const TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// How often the runner thread polls the child for exit / timeout.
const POLL: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
pub enum Trigger {
    /// The Settings page's "Run now" button (the `run_sync` command).
    Manual,
    Scheduled,
}

impl Trigger {
    fn as_str(self) -> &'static str {
        match self {
            Trigger::Manual => "manual",
            Trigger::Scheduled => "scheduled",
        }
    }
}

/// What `SyncService::start` did. Refusals carry enough meaning for the
/// dispatch arm to hand the UI a real error; the scheduler just logs them.
pub enum StartOutcome {
    Started,
    AlreadyRunning,
    NotConfigured,
    Failed(String),
}

/// The sync runner: the "a run is in flight" flag (so the scheduler and the
/// Run now button can't start overlapping runs), plus what a run needs — the
/// connection (for the filename timestamp + schedule bookkeeping) and the
/// log directory.
pub struct SyncService {
    running: AtomicBool,
    conn: Arc<Mutex<Connection>>,
    pub log_dir: PathBuf,
}

/// The configured script path, if any.
pub fn configured_script() -> Option<String> {
    non_blank_env(SCRIPT_ENV)
}

/// The configured schedule string, if any — None when unset OR malformed
/// (the startup report warns about the malformed case so it isn't a silent
/// no-op). Surfaced as-is through `sync_status` for the Settings page.
pub fn configured_schedule() -> Option<String> {
    non_blank_env(SCHEDULE_ENV).filter(|s| parse_schedule(s).is_some())
}

/// A parsed `$OUTFLOW_SYNC_SCHEDULE`, auto-detected by shape.
enum Schedule {
    /// "HH:MM" — once a day, with catch-up: a due time missed while the
    /// server was down still fires on the next minute tick that day.
    Daily(String),
    /// Anything else must parse as a 5-field cron expression. Standard cron
    /// semantics: fires only on an exactly matching minute, no catch-up.
    Cron(crate::cron::CronExpr),
}

fn parse_schedule(s: &str) -> Option<Schedule> {
    if is_valid_hm(s) {
        return Some(Schedule::Daily(s.to_string()));
    }
    crate::cron::parse(s).map(Schedule::Cron)
}

fn non_blank_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Where run logs live: `$OUTFLOW_SYNC_LOG_DIR`, else `sync-logs/` next to
/// the database (the secrets-file resolution pattern — lands in the add-on's
/// persistent `/data`).
pub fn resolve_log_dir(db_path: &Path) -> PathBuf {
    log_dir_from(non_blank_env(LOG_DIR_ENV), db_path)
}

fn log_dir_from(env_override: Option<String>, db_path: &Path) -> PathBuf {
    if let Some(dir) = env_override {
        return PathBuf::from(dir);
    }
    match db_path.parent().filter(|d| !d.as_os_str().is_empty()) {
        Some(dir) => dir.join("sync-logs"),
        None => PathBuf::from("sync-logs"),
    }
}

/// One startup summary of the sync configuration, called from main. Logging a
/// malformed schedule here matters: the scheduler silently ignores it.
pub fn startup_report() {
    match configured_script() {
        Some(script) => println!("Outflow server: bank sync script — {script}"),
        None => {
            println!("Outflow server: no bank sync script ({SCRIPT_ENV} unset)");
            return;
        }
    }
    match non_blank_env(SCHEDULE_ENV) {
        None => println!(
            "Outflow server: no bank sync schedule (manual runs only — Settings → Bank sync)"
        ),
        Some(raw) => match parse_schedule(&raw) {
            Some(Schedule::Daily(hm)) => println!("Outflow server: bank sync daily at {hm}"),
            Some(Schedule::Cron(_)) => {
                println!("Outflow server: bank sync on cron schedule {raw:?}")
            }
            None => eprintln!(
                "Outflow server: {SCHEDULE_ENV} {raw:?} is neither HH:MM nor a 5-field cron \
                 expression — scheduled sync is OFF"
            ),
        },
    }
}

impl SyncService {
    pub fn new(conn: Arc<Mutex<Connection>>, log_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            running: AtomicBool::new(false),
            conn,
            log_dir,
        })
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn timestamp(&self) -> Result<String, String> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| "db lock poisoned".to_string())?;
        guard
            .query_row(
                "SELECT strftime('%Y%m%d-%H%M%S','now','localtime')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }
}

/// Start a run on a background thread. Refusals are logged here (per the
/// logging rule) as well as returned — the scheduler ignores the return
/// value, the `run_sync` dispatch arm turns it into an HTTP error.
pub fn start(service: &Arc<SyncService>, trigger: Trigger) -> StartOutcome {
    let Some(script) = configured_script() else {
        eprintln!(
            "sync: {} trigger ignored — no script configured ({SCRIPT_ENV})",
            trigger.as_str()
        );
        return StartOutcome::NotConfigured;
    };
    if service
        .running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        eprintln!(
            "sync: {} trigger ignored — a sync is already running",
            trigger.as_str()
        );
        return StartOutcome::AlreadyRunning;
    }
    // The log filename's timestamp, from SQLite's local clock (brief lock,
    // released before the run). Failing here means the DB is unusable —
    // clear the flag and refuse rather than running with no record.
    let ts = match service.timestamp() {
        Ok(ts) => ts,
        Err(e) => {
            service.running.store(false, Ordering::SeqCst);
            let msg = format!("couldn't start the sync: {e}");
            eprintln!("sync: {msg}");
            return StartOutcome::Failed(msg);
        }
    };
    println!("sync: started ({}) — {script}", trigger.as_str());
    let service = Arc::clone(service);
    std::thread::spawn(move || {
        // Clear the flag even if the run panics, or the runner is wedged
        // "running" forever.
        struct RunningGuard(Arc<SyncService>);
        impl Drop for RunningGuard {
            fn drop(&mut self) {
                self.0.running.store(false, Ordering::SeqCst);
            }
        }
        let _guard = RunningGuard(Arc::clone(&service));
        run_to_completion(&service, &script, trigger, &ts);
    });
    StartOutcome::Started
}

/// The per-run log file, shared between the runner and the output-reader
/// thread (the inner Mutex keeps their lines whole). `None` = creation
/// failed: the run proceeds stdout-only (degrade, don't block the sync) and
/// no runs-list entry appears.
#[derive(Clone)]
struct LogFile(Option<Arc<Mutex<std::fs::File>>>);

impl LogFile {
    fn create(path: &Path) -> Self {
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            Ok(f) => Self(Some(Arc::new(Mutex::new(f)))),
            Err(e) => {
                eprintln!(
                    "sync: couldn't create log file {} — logging to stdout only: {e}",
                    path.display()
                );
                Self(None)
            }
        }
    }

    fn active(&self) -> bool {
        self.0.is_some()
    }

    fn line(&self, s: &str) {
        if let Some(f) = &self.0 {
            if let Ok(mut f) = f.lock() {
                let _ = writeln!(f, "{s}");
            }
        }
    }
}

/// Run the script and record the outcome. Per the logging rule, a failure
/// must leave a server-log line — and now also a `-failed.log` file: every
/// exit path here ends with the log renamed to its final status (a rename
/// failure, or the server dying mid-run, is repaired by the startup sweep).
fn run_to_completion(service: &SyncService, script: &str, trigger: Trigger, ts: &str) {
    if let Err(e) = std::fs::create_dir_all(&service.log_dir) {
        eprintln!(
            "sync: couldn't create log dir {}: {e}",
            service.log_dir.display()
        );
    }
    let running_path = service.log_dir.join(sync_runs::running_name(ts));
    let log = LogFile::create(&running_path);
    log.line(&format!("sync started ({}) — {script}", trigger.as_str()));

    let started = Instant::now();
    let result = run_script(script, log.clone());
    let secs = started.elapsed().as_secs();
    let ok = matches!(&result, Ok(status) if status.success());
    match result {
        Ok(status) if status.success() => {
            println!("sync: finished ok in {secs}s");
            log.line(&format!("sync: finished ok in {secs}s"));
        }
        Ok(status) => {
            eprintln!(
                "sync: FAILED (exit {:?}) in {secs}s — see the sync| lines above",
                status.code()
            );
            log.line(&format!(
                "sync: FAILED (exit {:?}) in {secs}s",
                status.code()
            ));
        }
        Err(e) => {
            eprintln!("sync: FAILED in {secs}s — couldn't run the script: {e}");
            log.line(&format!(
                "sync: FAILED in {secs}s — couldn't run the script: {e}"
            ));
        }
    }

    if log.active() {
        let final_path = service.log_dir.join(sync_runs::final_name(ts, ok));
        if let Err(e) = std::fs::rename(&running_path, &final_path) {
            // Stays `-running` on disk; the next startup sweep marks it failed.
            eprintln!("sync: couldn't finalize log file: {e}");
        }
        if let Err(e) = sync_runs::prune_impl(&service.log_dir) {
            eprintln!("sync: log prune failed: {e}");
        }
    }
}

/// Spawn the script, stream its output to our stdout (`sync|` prefix) and the
/// run's log file (raw), and kill it past `TIMEOUT`. The child inherits the
/// server's environment — including `$OUTFLOW_DB` and whatever credential env
/// vars the host exported for it.
fn run_script(script: &str, log: LogFile) -> std::io::Result<std::process::ExitStatus> {
    let mut cmd = Command::new("sh");
    // `sh <script>` rather than executing it directly: files copied in over
    // Samba routinely lose the exec bit. `2>&1` interleaves stderr into the
    // one streamed pipe so errors land in order with the rest.
    cmd.arg("-c")
        .arg("exec sh \"$1\" 2>&1")
        .arg("outflow-sync")
        .arg(script);
    // cwd = the script's folder, so relative paths (config.json, node_modules)
    // resolve the way they do when run by hand.
    if let Some(dir) = Path::new(script)
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
    {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().expect("stdout was piped");

    let reader_log = log.clone();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if line.chars().count() > MAX_LINE_CHARS {
                let head: String = line.chars().take(MAX_LINE_CHARS).collect();
                println!("sync| {head}…");
                reader_log.line(&format!("{head}…"));
            } else {
                println!("sync| {line}");
                reader_log.line(&line);
            }
        }
    });

    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > TIMEOUT {
            let msg = format!(
                "sync: timed out after {} minutes — killing the script",
                TIMEOUT.as_secs() / 60
            );
            eprintln!("{msg}");
            log.line(&msg);
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(POLL);
    };
    let _ = reader.join();
    Ok(status)
}

/// Once a minute, fire the scheduled run if it's due. The same shape as
/// main.rs's backup timer: a tokio interval whose body runs on a blocking
/// worker (it takes the DB lock briefly for the clock + bookkeeping).
pub fn spawn_scheduler(service: Arc<SyncService>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        ticker.tick().await; // consume the immediate first tick
        loop {
            ticker.tick().await;
            let service = Arc::clone(&service);
            let _ = tokio::task::spawn_blocking(move || check_schedule(&service)).await;
        }
    });
}

fn check_schedule(service: &Arc<SyncService>) {
    let Some(raw) = non_blank_env(SCHEDULE_ENV) else {
        return;
    };
    let Some(schedule) = parse_schedule(&raw) else {
        return;
    };
    if configured_script().is_none() {
        return;
    }
    let (today, now_hm, dom, month, dow, last_fired) = {
        let guard = match service.conn.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        // Local wall clock from SQLite (the container's TZ) — one consistent
        // read of everything either schedule shape needs.
        let now: (String, String, u32, u32, u32) = match guard.query_row(
            "SELECT strftime('%Y-%m-%d','now','localtime'),
                    strftime('%H:%M','now','localtime'),
                    CAST(strftime('%d','now','localtime') AS INTEGER),
                    CAST(strftime('%m','now','localtime') AS INTEGER),
                    CAST(strftime('%w','now','localtime') AS INTEGER)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        ) {
            Ok(v) => v,
            Err(_) => return,
        };
        let last = settings::get_impl(&guard, LAST_SCHEDULED_KEY).ok().flatten();
        (now.0, now.1, now.2, now.3, now.4, last)
        // Guard drops here — `start()` takes its own brief lock.
    };
    let fired_key = match &schedule {
        Schedule::Daily(hm) => {
            if !schedule_due(hm, &today, &now_hm, last_fired.as_deref()) {
                return;
            }
            today.clone()
        }
        Schedule::Cron(expr) => {
            // Exact-minute matching, deduped by the minute stamp (a delayed
            // tick can land twice in one minute). No catch-up — cron.
            let stamp = format!("{today} {now_hm}");
            if last_fired.as_deref() == Some(stamp.as_str()) {
                return;
            }
            let (Ok(hour), Ok(minute)) = (now_hm[0..2].parse(), now_hm[3..5].parse()) else {
                return;
            };
            if !expr.matches(minute, hour, dom, month, dow) {
                return;
            }
            stamp
        }
    };
    // Mark the fired key only when the run actually started — a refusal
    // (manual run in flight) leaves it unset so the next minute's tick
    // retries (for cron: only while still inside the matching minute).
    if matches!(start(service, Trigger::Scheduled), StartOutcome::Started) {
        if let Ok(guard) = service.conn.lock() {
            let _ = settings::set_impl(&guard, LAST_SCHEDULED_KEY, Some(&fired_key));
        }
    }
}

/// Whether a scheduled run should fire: the local clock has passed the
/// schedule and it hasn't already fired today. ">=" rather than "==" gives
/// catch-up semantics — downtime or a restart that skips the exact minute
/// still runs on the next check (systemd `Persistent=true` analogue).
/// Zero-padded "HH:MM" strings compare correctly as strings.
fn schedule_due(schedule: &str, today: &str, now_hm: &str, last_fired_date: Option<&str>) -> bool {
    if !is_valid_hm(schedule) {
        return false;
    }
    now_hm >= schedule && last_fired_date != Some(today)
}

fn is_valid_hm(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && &s[..2] < "24"
        && &s[3..] < "60"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fires_once_when_the_time_has_passed() {
        // Before the scheduled time: no.
        assert!(!schedule_due("02:30", "2026-07-11", "02:29", None));
        // At/after it, not yet fired today: yes.
        assert!(schedule_due("02:30", "2026-07-11", "02:30", None));
        assert!(schedule_due("02:30", "2026-07-11", "23:59", None));
        // Already fired today: no.
        assert!(!schedule_due(
            "02:30",
            "2026-07-11",
            "02:31",
            Some("2026-07-11")
        ));
        // Fired yesterday: yes (catch-up after downtime included).
        assert!(schedule_due(
            "02:30",
            "2026-07-11",
            "22:00",
            Some("2026-07-10")
        ));
    }

    #[test]
    fn invalid_schedules_never_fire() {
        for bad in ["", "2:30", "02.30", "25:00", "12:60", "aa:bb", "02:30:00"] {
            assert!(!schedule_due(bad, "2026-07-11", "23:59", None), "{bad}");
        }
        // Boundary values that ARE valid.
        assert!(is_valid_hm("00:00"));
        assert!(is_valid_hm("23:59"));
    }

    #[test]
    fn schedule_shape_is_auto_detected() {
        assert!(matches!(parse_schedule("02:30"), Some(Schedule::Daily(_))));
        assert!(matches!(
            parse_schedule("30 2 * * *"),
            Some(Schedule::Cron(_))
        ));
        assert!(matches!(
            parse_schedule("*/30 9-17 * * 1-5"),
            Some(Schedule::Cron(_))
        ));
        // Neither shape → no schedule (startup_report warns).
        assert!(parse_schedule("2:30").is_none());
        assert!(parse_schedule("banana").is_none());
        assert!(parse_schedule("25:00").is_none());
    }

    #[test]
    fn log_dir_defaults_next_to_the_db_and_honors_the_override() {
        assert_eq!(
            log_dir_from(None, Path::new("/data/outflow.db")),
            PathBuf::from("/data/sync-logs")
        );
        assert_eq!(
            log_dir_from(
                Some("/var/log/outflow".into()),
                Path::new("/data/outflow.db")
            ),
            PathBuf::from("/var/log/outflow")
        );
        // A bare filename (cwd-relative DB) still gets a usable relative dir.
        assert_eq!(
            log_dir_from(None, Path::new("outflow.db")),
            PathBuf::from("sync-logs")
        );
    }
}
