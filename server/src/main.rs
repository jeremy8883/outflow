//! Outflow web server. A thin Axum adapter over `outflow-core`: it serves the
//! built React frontend and exposes the app's commands over
//! `POST /api/cmd/{name}`.
//!
//! Configuration via env vars:
//!   OUTFLOW_PORT  HTTP port (default 3847)
//!   OUTFLOW_DB    SQLite path (default: `outflow.db` in the OS data dir)
//!   OUTFLOW_DIST  built frontend dir (default: ./dist)
//!   OUTFLOW_INSECURE_COOKIE  =1 drops `Secure` from the session cookie, for
//!                 LAN-device dev over plain HTTP (see `auth::cookie_secure`)
//!   OUTFLOW_DEBUG  =1 logs every API request (command, args, timing). Command
//!                 errors and auth 401s are logged regardless of this flag.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::routing::{get, post};
use axum::Router;
use outflow_core::commands::backup;
use tower_http::services::{ServeDir, ServeFile};

mod auth;
mod cron;
mod dispatch;
mod dropbox;
mod login_throttle;
mod sync;

use dispatch::AppState;

/// Data-directory name for the default DB location (shared with the CLI).
const APP_IDENTIFIER: &str = "net.jeremycasey.outflow";

#[tokio::main]
async fn main() {
    let db_path = resolve_db_path();
    let mut conn = outflow_core::db::open(&db_path).expect("failed to open database");
    outflow_core::commands::seed::run(&mut conn).expect("failed to seed database");
    let conn = Arc::new(Mutex::new(conn));
    // Fan-out channel for AI progress; SSE clients subscribe via /api/events.
    let (progress, _) = tokio::sync::broadcast::channel(64);
    // Auth is DB-backed user accounts (see auth.rs): with no users yet the app
    // is in first-run setup — /api/setup creates the owner. Dev == prod here.
    {
        let guard = conn.lock().unwrap();
        match outflow_core::commands::users::has_users_impl(&guard) {
            Ok(true) => println!("Outflow server: auth enabled (user accounts)"),
            Ok(false) => {
                println!("Outflow server: no users yet — first-run setup will run in the browser")
            }
            Err(e) => eprintln!("Outflow server: couldn't check users: {e}"),
        }
    }
    // Bank sync (see sync.rs): per-run logs live in a folder next to the DB.
    // Repair any `-running` logs a previous crash/stop left behind and prune
    // expired ones before anything can start a new run.
    let sync_log_dir = sync::resolve_log_dir(&db_path);
    match outflow_core::commands::sync_runs::sweep_interrupted_impl(&sync_log_dir) {
        Ok(n) if n > 0 => println!("sync: marked {n} interrupted run(s) as failed"),
        Err(e) => eprintln!("sync: startup log sweep failed: {e}"),
        _ => {}
    }
    if let Err(e) = outflow_core::commands::sync_runs::prune_impl(&sync_log_dir) {
        eprintln!("sync: startup log prune failed: {e}");
    }
    sync::startup_report();
    let sync_service = sync::SyncService::new(Arc::clone(&conn), sync_log_dir);
    // Scheduled trigger: the OUTFLOW_SYNC_SCHEDULE time, checked once a minute.
    // The manual trigger is the `run_sync` command (Settings → Bank sync).
    sync::spawn_scheduler(Arc::clone(&sync_service));

    let state = AppState {
        conn: Arc::clone(&conn),
        progress,
        sync: sync_service,
        login_throttle: Arc::default(),
    };

    if dispatch::debug_logging() {
        println!("Outflow server: debug request logging ON (OUTFLOW_DEBUG=1)");
    }

    // Backup destination: Dropbox when configured in the secrets file (the
    // hosted server has no local folder), else the folder backup (local dev /
    // desktop parity). Resolved fresh on each backup so a change saved in the UI
    // takes effect without a restart.
    if dropbox::DropboxStore::from_secrets().is_some() {
        println!("Outflow server: backups → Dropbox");
    } else {
        println!("Outflow server: backups → local folder (configure Dropbox in Settings)");
    }

    // Periodic backup: every 5 minutes, snapshot if the ledger changed — a no-op
    // otherwise. Runs on a blocking worker.
    spawn_backup_timer(Arc::clone(&conn));

    let dist = std::env::var("OUTFLOW_DIST").unwrap_or_else(|_| "dist".to_string());
    let index = format!("{dist}/index.html");
    // Serve static assets; fall back to index.html so client-side routes work.
    let static_service = ServeDir::new(&dist).fallback(ServeFile::new(index));

    // Protected API: the actual command surface + the SSE stream. Everything
    // here requires a valid session (see auth.rs).
    let protected = Router::new()
        .route("/api/cmd/:name", post(dispatch::handle))
        .route("/api/events", get(dispatch::events))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::require_auth,
        ))
        // Backup uploads (base64 in the body) can exceed axum's 2MB default.
        .layer(axum::extract::DefaultBodyLimit::max(128 * 1024 * 1024));

    // Open endpoints (must stay un-gated): login/logout, first-run setup (which
    // self-locks once a user exists), and the status probe the SPA uses to pick
    // between the setup, login, and app screens.
    let app = Router::new()
        .route("/api/login", post(auth::login))
        .route("/api/logout", post(auth::logout))
        .route("/api/setup", post(auth::setup))
        .route("/api/auth/status", get(auth::status))
        .merge(protected)
        .fallback_service(static_service)
        // No CORS layer on purpose: every client is same-origin (the SPA) or
        // native (the phone apps, which CORS doesn't apply to), so cross-origin
        // pages get no preflight approval — the other half of dispatch's
        // JSON-only CSRF guard.
        .layer(axum::middleware::map_response(security_headers))
        .with_state(state);

    let port: u16 = std::env::var("OUTFLOW_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3847);
    // Bind host: default localhost so `cargo run` / dev stays exactly as before.
    // The container sets OUTFLOW_HOST=0.0.0.0 so other devices can reach it.
    let host: IpAddr = std::env::var("OUTFLOW_HOST")
        .ok()
        .and_then(|h| h.parse().ok())
        .unwrap_or(IpAddr::from([127, 0, 0, 1]));
    let addr = SocketAddr::new(host, port);

    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!(
                "Outflow server: couldn't bind {addr}: {e}\n\
                 Port {port} is already in use. Free it with:\n  \
                 lsof -ti tcp:{port} | xargs kill\n\
                 or run on a different port:\n  \
                 OUTFLOW_PORT=<port> cargo run -p outflow-server"
            );
            std::process::exit(1);
        }
    };
    println!(
        "Outflow server running at http://{addr}\n  db:   {}\n  dist: {dist}",
        db_path.display()
    );
    // Serve until Ctrl+C (SIGINT) or SIGTERM, then take one final snapshot on
    // the way out. SIGTERM is how Docker / the Home Assistant supervisor stop
    // the container, so it must be handled or the on-exit backup never runs.
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");

    run_backup(&conn);
}

/// Resolve when the process should shut down: Ctrl+C (SIGINT) in a terminal, or
/// SIGTERM — the signal Docker and the Home Assistant supervisor send to stop a
/// container (they SIGKILL only after a grace period). Without the SIGTERM arm
/// the final on-exit backup is skipped on every container stop/restart/update.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            // If we can't install the handler, just never fire this arm.
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

/// Snapshot-if-changed, logging any error. Shared by the periodic timer and the
/// shutdown path. When a Dropbox store is configured the snapshot is uploaded
/// there (the hosted server has no local folder); otherwise it falls back to the
/// folder backup (local dev / desktop parity).
fn run_backup(conn: &Arc<Mutex<rusqlite::Connection>>) {
    let result = match dropbox::DropboxStore::from_secrets() {
        Some(store) => dropbox::backup(&store, conn, false).map(|name| {
            if let Some(name) = name {
                println!("backup: uploaded {name} to Dropbox");
            }
        }),
        None => match conn.lock() {
            Ok(guard) => backup::maybe_backup_impl(&guard).map(|_| ()),
            Err(e) => {
                eprintln!("backup skipped (lock poisoned): {e}");
                return;
            }
        },
    };
    if let Err(e) = result {
        eprintln!("backup failed: {e}");
    }
}

/// Every 5 minutes, run a backup on a blocking worker (the DB call is sync and
/// holds the `Mutex`, so it must not run on an async executor thread).
fn spawn_backup_timer(conn: Arc<Mutex<rusqlite::Connection>>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(300));
        ticker.tick().await; // consume the immediate first tick
        loop {
            ticker.tick().await;
            let conn = Arc::clone(&conn);
            let _ = tokio::task::spawn_blocking(move || run_backup(&conn)).await;
        }
    });
}

fn resolve_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("OUTFLOW_DB") {
        return PathBuf::from(p);
    }
    dirs::data_dir()
        .expect("could not determine the OS data directory")
        .join(APP_IDENTIFIER)
        .join("outflow.db")
}

/// Content-Security-Policy for every response. Scripts only from our own
/// origin (no inline/eval), no framing by other sites (clickjacking), API calls
/// only back to this server. `style-src 'unsafe-inline'` because Mantine sets
/// inline styles and injects its CSS-variable `<style>` tags at runtime.
const CSP: &str = "default-src 'self'; script-src 'self'; \
    style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
    font-src 'self' data:; connect-src 'self'; object-src 'none'; \
    base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

async fn security_headers(mut res: axum::response::Response) -> axum::response::Response {
    use axum::http::{header, HeaderValue};
    let h = res.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::REFERRER_POLICY, "same-origin"),
    ] {
        h.entry(name).or_insert(HeaderValue::from_static(value));
    }
    res
}
