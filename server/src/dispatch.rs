//! HTTP → core dispatch: a single `POST /api/cmd/{name}` endpoint whose JSON body holds the same argument
//! object the frontend already builds for `invoke`. Each arm deserializes the
//! args, locks the shared connection, and calls the matching `outflow_core`
//! `*_impl` — the real logic is never duplicated here.
//!
//! The frontend sends camelCase arg keys, so every args struct uses `#[serde(rename_all = "camelCase")]`.

use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

use outflow_core::commands::transactions::CategoryAssignment;
use outflow_core::commands::{
    accounts, ai_categorize, ai_rules, backup, balance, capture, categories, category_groups,
    daily_summary, exchange_rates, import, log, overview, projections, recurring, reports, rules,
    secrets, settings, sync_runs, transactions, users, wallet_sync,
};
use outflow_core::error::{AppError, AppResult};
use outflow_core::models::{
    AccountFields, CategoryFields, CategoryGroupFields, RuleFields, TransactionFields,
};

/// Shared SQLite connection. `progress` fans out AI progress to any connected
/// `/api/events` SSE clients.
#[derive(Clone)]
pub struct AppState {
    pub conn: Arc<Mutex<Connection>>,
    pub progress: broadcast::Sender<ProgressEvent>,
    /// The bank-sync runner (see sync.rs) — the running flag, the log dir,
    /// and its own handle on the connection for filename timestamps.
    pub sync: Arc<crate::sync::SyncService>,
    /// Failed-login budgets for `POST /api/login` (see login_throttle.rs).
    pub login_throttle: Arc<crate::login_throttle::LoginThrottle>,
}

/// One progress tick for a long-running AI command. `event` matches the name the
/// frontend listens for (e.g. "ai_rules_progress").
#[derive(Clone, Serialize)]
pub struct ProgressEvent {
    pub event: String,
    pub done: usize,
    pub total: usize,
}

/// SSE stream of progress events. The browser `listen()` shim subscribes here
/// and dispatches each event to handlers by name; `{done,total}` is the payload.
pub async fn events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.progress.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|msg| {
        let p = msg.ok()?;
        let data = json!({ "done": p.done, "total": p.total }).to_string();
        Some(Ok(Event::default().event(p.event).data(data)))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// Whether verbose request logging is on (`OUTFLOW_DEBUG=1`): every command is
/// logged with its args and timing. Command *errors* are logged regardless —
/// without that, a failure whose client swallows the response (the phone's
/// capture flush retries silently) leaves no trace anywhere.
pub fn debug_logging() -> bool {
    std::env::var("OUTFLOW_DEBUG").map_or(false, |v| v == "1")
}

/// Commands whose bodies carry passwords or secrets — never logged, even in
/// debug mode.
const REDACTED_COMMANDS: &[&str] = &[
    "create_user",
    "change_password",
    "reset_password",
    "set_anthropic_key",
    "set_coingecko_key",
    "set_dropbox",
];

/// Cap logged bodies so an import file or backup upload doesn't flood the log.
const BODY_LOG_MAX_CHARS: usize = 600;

fn body_for_log(name: &str, body: &[u8]) -> String {
    if REDACTED_COMMANDS.contains(&name) {
        return "[redacted]".into();
    }
    let text = String::from_utf8_lossy(body);
    let text = text.trim();
    if text.is_empty() {
        return "{}".into();
    }
    if text.chars().count() > BODY_LOG_MAX_CHARS {
        let head: String = text.chars().take(BODY_LOG_MAX_CHARS).collect();
        format!("{head}… ({} bytes)", body.len())
    } else {
        text.to_string()
    }
}

/// Axum entry point. Runs the (synchronous, blocking) command on a blocking
/// worker so it never stalls the async runtime, then maps the result to JSON.
/// `user` is attached by the auth middleware (`require_auth`) — every route
/// that reaches here is authenticated.
pub async fn handle(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    // CSRF guard: a cross-site page can only send JSON after a CORS preflight,
    // which this server never approves — so a non-JSON body (an HTML form, a
    // `text/plain` fetch, both preflight-free) is refused outright rather than
    // parsed as a command riding the victim's session cookie.
    let is_json = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|ct| ct.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        eprintln!("api: {name} refused — Content-Type isn't application/json");
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Json(serde_json::json!({ "error": "expected application/json" })),
        )
            .into_response();
    }
    if debug_logging() {
        println!("api: {name} <- {}", body_for_log(&name, &body));
    }
    let started = std::time::Instant::now();
    let cmd = name.clone();
    // with_actor: every command_log row this request writes is attributed to
    // the session user (scoped to this blocking thread for the command's whole
    // synchronous run — see `log::with_actor`).
    let res = tokio::task::spawn_blocking(move || {
        log::with_actor(Some(user.0.id), || run_command(&state, &name, &body, &user))
    })
    .await;
    let ms = started.elapsed().as_millis();
    match res {
        Ok(Ok(value)) => {
            if debug_logging() {
                println!("api: {cmd} -> ok ({ms}ms)");
            }
            Json(value).into_response()
        }
        Ok(Err(e)) => {
            eprintln!("api: {cmd} -> {} ({ms}ms): {e}", error_status(&e).as_u16());
            error_response(e)
        }
        Err(join) => {
            eprintln!("api: {cmd} -> 500 ({ms}ms): internal task error: {join}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("internal task error: {join}") })),
            )
                .into_response()
        }
    }
}

fn error_status(e: &AppError) -> StatusCode {
    match e {
        AppError::Invalid(_) => StatusCode::BAD_REQUEST,
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        AppError::Auth(_) => StatusCode::UNAUTHORIZED,
        AppError::NothingToUndo | AppError::NothingToRedo => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// Map an `AppError` to a status code + `{ "error": "<message>" }` — the
/// frontend's `invoke` rejects with that message string. Shared with the
/// auth routes in `auth.rs`.
pub fn error_response(e: AppError) -> Response {
    (error_status(&e), Json(json!({ "error": e.to_string() }))).into_response()
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> AppResult<T> {
    serde_json::from_slice(body).map_err(|e| AppError::Invalid(format!("bad request body: {e}")))
}

// --- argument shapes (must match the `invoke(..., { ... })` calls in src/api) ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdArgs {
    id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fields<F> {
    fields: F,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdFields<F> {
    id: i64,
    fields: F,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdsArgs {
    ids: Vec<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignmentsArgs {
    assignments: Vec<CategoryAssignment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListTxArgs {
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    category_id: Option<i64>,
    uncategorized: Option<bool>,
    search: Option<String>,
    min_amount: Option<i64>,
    max_amount: Option<i64>,
    /// Drop investment-account rows. The Transactions page sets this for the
    /// "All accounts" view so it stays cash-flow only (a specific investment
    /// account is still viewable — the page only excludes when no account is
    /// selected). Absent = include everything.
    #[serde(default)]
    exclude_investment: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListPageArgs {
    account_id: Option<i64>,
    #[serde(default)]
    account_ids: Vec<i64>,
    from: Option<String>,
    to: Option<String>,
    category_id: Option<i64>,
    uncategorized: Option<bool>,
    search: Option<String>,
    min_amount: Option<i64>,
    max_amount: Option<i64>,
    /// Drop investment-account rows (the Reports drill-down preview, which must
    /// match the cash-flow aggregations). Absent = include everything.
    #[serde(default)]
    exclude_investment: bool,
    sort: Option<String>,
    dir: Option<String>,
    limit: i64,
    offset: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewImportArgs {
    account_id: i64,
    filename: String,
    content: String,
    date_format: Option<String>,
    liability_balance: Option<bool>,
    is_pending: Option<bool>,
    format_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitImportArgs {
    account_id: i64,
    filename: String,
    content: String,
    date_format: String,
    approved_line_nos: Option<Vec<usize>>,
    liability_balance: Option<bool>,
    is_pending: Option<bool>,
    format_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountIdArgs {
    account_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TxIdArgs {
    transaction_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportArgs {
    #[serde(default)]
    account_ids: Vec<i64>,
    /// Category groups to keep (empty = all). Ignored by `balance_history`
    /// (the actual ledger — category filters don't apply).
    #[serde(default)]
    group_ids: Vec<i64>,
    from: Option<String>,
    to: Option<String>,
    /// Cash-flow view: count loan_payment outflows as spending and drop
    /// loan-kind accounts. Ignored by `balance_history` (never filtered).
    #[serde(default)]
    cash_flow: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecurringArgs {
    #[serde(default)]
    account_ids: Vec<i64>,
    /// Override "today" (validated ISO) for reproducible runs; None = now.
    today: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectionArgs {
    #[serde(default)]
    account_ids: Vec<i64>,
    /// Trailing run-rate window; None = projections::DEFAULT_WINDOW_DAYS.
    window_days: Option<i64>,
    today: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverviewArgs {
    today: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateRuleArgs {
    fields: RuleFields,
    apply_to_existing: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateRuleArgs {
    id: i64,
    fields: RuleFields,
    apply_to_existing: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrderedIdsArgs {
    ordered_ids: Vec<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverwriteArgs {
    overwrite_all: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewRuleChangesArgs {
    fields: RuleFields,
    overwrite_all: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyArgs {
    key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyValueArgs {
    key: String,
    value: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetDropboxArgs {
    app_key: String,
    app_secret: String,
    refresh_token: String,
    folder: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadArgs {
    data_base64: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NameArgs {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WidgetStatItem {
    /// Absent → the "All cash-flow accounts" card (default-currency,
    /// non-investment accounts summed).
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WidgetStatsArgs {
    items: Vec<WidgetStatItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DailySummaryArgs {
    /// The phone's local calendar date (YYYY-MM-DD) — the server's clock may
    /// sit in another timezone.
    date: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerateArgs {
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    search: Option<String>,
    uncategorized_only: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerateRuleArgs {
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    search: Option<String>,
    uncategorized_only: bool,
    min_matches: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateUserArgs {
    username: String,
    display_name: Option<String>,
    password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordArgs {
    current_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResetPasswordArgs {
    user_id: i64,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CaptureArgs {
    account_id: i64,
    items: Vec<capture::CaptureItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuggestArgs {
    #[serde(default)]
    transaction_ids: Vec<i64>,
    context: Option<String>,
    model: Option<String>,
    #[serde(default)]
    match_individually: bool,
    #[serde(default)]
    update_notes: bool,
    notes_instructions: Option<String>,
}

fn run_command(
    state: &AppState,
    name: &str,
    body: &[u8],
    user: &crate::auth::CurrentUser,
) -> AppResult<Value> {
    let v = match name {
        // --- users (login/logout/setup are dedicated routes in auth.rs) ------
        "list_users" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(users::list_impl(&conn)?)?
        }
        "create_user" => {
            let a: CreateUserArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(users::create_impl(
                &conn,
                &a.username,
                a.display_name.as_deref(),
                &a.password,
            )?)?
        }
        "delete_user" => {
            let a: IdArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(users::delete_impl(&conn, a.id)?)?
        }
        // Household recovery: reset ANOTHER member's password (no current-password
        // check — that's the point). Your own account must go through
        // change_password, otherwise its current-password check would be
        // sidestepped by anyone at an unlocked browser.
        "reset_password" => {
            let a: ResetPasswordArgs = parse(body)?;
            if a.user_id == user.0.id {
                return Err(AppError::Invalid(
                    "use \"Change my password\" for your own account".into(),
                ));
            }
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(users::reset_password_impl(
                &conn,
                a.user_id,
                &a.new_password,
            )?)?
        }
        // Always your own password — the target is the session user, not an arg.
        "change_password" => {
            let a: ChangePasswordArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(users::change_password_impl(
                &conn,
                user.0.id,
                &a.current_password,
                &a.new_password,
            )?)?
        }

        // --- accounts -------------------------------------------------------
        "list_accounts" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(accounts::list_impl(&conn)?)?
        }
        "create_account" => {
            let a: Fields<AccountFields> = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(accounts::create_impl(&mut conn, a.fields)?)?
        }
        "update_account" => {
            let a: IdFields<AccountFields> = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(accounts::update_impl(&mut conn, a.id, a.fields)?)?
        }
        "delete_account" => {
            let a: IdArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(accounts::delete_impl(&mut conn, a.id)?)?
        }

        // --- categories -----------------------------------------------------
        "list_categories" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(categories::list_impl(&conn)?)?
        }
        "list_categories_with_groups" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(categories::list_with_groups_impl(&conn)?)?
        }
        "create_category" => {
            let a: Fields<CategoryFields> = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(categories::create_impl(&mut conn, a.fields)?)?
        }
        "update_category" => {
            let a: IdFields<CategoryFields> = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(categories::update_impl(&mut conn, a.id, a.fields)?)?
        }
        "delete_category" => {
            let a: IdArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(categories::delete_impl(&mut conn, a.id)?)?
        }

        // --- category groups ------------------------------------------------
        "list_category_groups" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(category_groups::list_impl(&conn)?)?
        }
        "create_category_group" => {
            let a: Fields<CategoryGroupFields> = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(category_groups::create_impl(&mut conn, a.fields)?)?
        }
        "update_category_group" => {
            let a: IdFields<CategoryGroupFields> = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(category_groups::update_impl(&mut conn, a.id, a.fields)?)?
        }
        "delete_category_group" => {
            let a: IdArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(category_groups::delete_impl(&mut conn, a.id)?)?
        }

        // --- transactions ---------------------------------------------------
        "list_transactions" => {
            let a: ListTxArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(transactions::list_impl(
                &conn,
                a.account_id,
                a.from,
                a.to,
                a.category_id,
                a.uncategorized,
                a.search,
                a.min_amount,
                a.max_amount,
                a.exclude_investment,
            )?)?
        }
        "list_transactions_page" => {
            let a: ListPageArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(transactions::list_page_impl(
                &conn,
                a.account_id,
                &a.account_ids,
                a.from,
                a.to,
                a.category_id,
                a.uncategorized,
                a.search,
                a.min_amount,
                a.max_amount,
                a.exclude_investment,
                a.sort,
                a.dir,
                a.limit,
                a.offset,
            )?)?
        }
        "create_transaction" => {
            let a: Fields<TransactionFields> = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(transactions::create_impl(&mut conn, a.fields)?)?
        }
        "update_transaction" => {
            let a: IdFields<TransactionFields> = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(transactions::update_impl(&mut conn, a.id, a.fields)?)?
        }
        "delete_transaction" => {
            let a: IdArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(transactions::delete_impl(&mut conn, a.id)?)?
        }
        "delete_transactions" => {
            let a: IdsArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(transactions::delete_many_impl(&mut conn, &a.ids)?)?
        }
        "categorize_transactions" => {
            let a: AssignmentsArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(transactions::set_category_many_impl(&mut conn, &a.assignments)?)?
        }

        // --- phone capture (Google Wallet notifications) ----------------------
        // Owner = the session user: whoever's phone captured the tap made the
        // purchase. Items are pending rows; retries dedup on capture_id.
        "capture_transactions" => {
            let a: CaptureArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(capture::capture_impl(
                &mut conn,
                a.account_id,
                Some(user.0.id),
                &a.items,
            )?)?
        }

        // --- import ---------------------------------------------------------
        "preview_import" => {
            let a: PreviewImportArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(import::preview_impl(
                &conn,
                a.account_id,
                a.filename,
                a.content,
                a.date_format,
                a.liability_balance,
                a.is_pending.unwrap_or(false),
                a.format_type,
            )?)?
        }
        "commit_import" => {
            let a: CommitImportArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(import::commit_impl(
                &mut conn,
                a.account_id,
                a.filename,
                a.content,
                a.date_format,
                a.approved_line_nos,
                a.liability_balance,
                a.is_pending.unwrap_or(false),
                a.format_type,
            )?)?
        }
        "list_import_batches" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(import::list_batches_impl(&conn)?)?
        }

        // --- balance --------------------------------------------------------
        "check_account_balance" => {
            let a: AccountIdArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(balance::check_impl(&conn, a.account_id)?)?
        }
        "check_balances" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(balance::check_all_impl(&conn)?)?
        }
        "account_balances" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(balance::account_balances_impl(&conn)?)?
        }
        "reconcile_account" => {
            let a: AccountIdArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(balance::reconcile_impl(&mut conn, a.account_id)?)?
        }
        "transaction_calculated_balance" => {
            let a: TxIdArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(balance::calculated_balance_at_impl(&conn, a.transaction_id)?)?
        }

        // --- reports --------------------------------------------------------
        "category_breakdown" => {
            let a: ReportArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(reports::category_breakdown_impl(
                &conn,
                a.account_ids,
                a.group_ids,
                a.from,
                a.to,
                a.cash_flow,
            )?)?
        }
        "monthly_totals" => {
            let a: ReportArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(reports::monthly_totals_impl(
                &conn,
                a.account_ids,
                a.group_ids,
                a.from,
                a.to,
                a.cash_flow,
            )?)?
        }
        "balance_history" => {
            let a: ReportArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(reports::balance_history_impl(&conn, a.account_ids, a.from, a.to)?)?
        }
        // group_ids / cash_flow don't apply (net worth is the actual ledger,
        // valued — not a spending aggregation); ignored if sent.
        "net_worth_history" => {
            let a: ReportArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(reports::net_worth_history_impl(
                &conn,
                a.account_ids,
                a.from,
                a.to,
            )?)?
        }
        // group_ids doesn't apply to these two (they don't group by category);
        // it's simply ignored if sent.
        "account_breakdown" => {
            let a: ReportArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(reports::account_breakdown_impl(
                &conn,
                a.account_ids,
                a.from,
                a.to,
                a.cash_flow,
            )?)?
        }
        "payee_breakdown" => {
            let a: ReportArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(reports::payee_breakdown_impl(
                &conn,
                a.account_ids,
                a.from,
                a.to,
                a.cash_flow,
            )?)?
        }

        // --- analytics (recurring / projections / overview) ------------------
        "recurring" => {
            let a: RecurringArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(recurring::recurring_impl(&conn, &a.account_ids, a.today)?)?
        }
        "projections" => {
            let a: ProjectionArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(projections::projection_impl(
                &conn,
                &a.account_ids,
                a.window_days.unwrap_or(projections::DEFAULT_WINDOW_DAYS),
                a.today,
            )?)?
        }
        "overview" => {
            let a: OverviewArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(overview::overview_impl(&conn, a.today)?)?
        }
        // Batched account stats for the Android home-screen widget. Resilient:
        // a deleted account yields a zeroed entry rather than failing the call.
        "widget_stats" => {
            let a: WidgetStatsArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            let out: Vec<reports::AccountPeriodStats> = a
                .items
                .iter()
                .map(|it| {
                    match it.account_id {
                        Some(id) => reports::account_period_stats_impl(
                            &conn,
                            id,
                            it.from.clone(),
                            it.to.clone(),
                        ),
                        None => reports::all_accounts_period_stats_impl(
                            &conn,
                            it.from.clone(),
                            it.to.clone(),
                        ),
                    }
                    .unwrap_or(reports::AccountPeriodStats {
                        account_id: it.account_id,
                        account_name: String::new(),
                        currency: String::new(),
                        inflow: 0,
                        outflow: 0,
                        net: 0,
                        balance: 0,
                    })
                })
                .collect();
            serde_json::to_value(out)?
        }
        // The phone's nightly spend notification. Takes &state.conn unlocked —
        // the optional AI note does HTTP with the lock released (the AI-command
        // shape).
        "daily_summary" => {
            let a: DailySummaryArgs = parse(body)?;
            serde_json::to_value(daily_summary::daily_summary_impl(&state.conn, &a.date)?)?
        }

        // --- rules ----------------------------------------------------------
        "list_rules" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(rules::list_impl(&conn)?)?
        }
        "create_rule" => {
            let a: CreateRuleArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(rules::create_impl(&mut conn, a.fields, a.apply_to_existing)?)?
        }
        "update_rule" => {
            let a: UpdateRuleArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(rules::update_impl(&mut conn, a.id, a.fields, a.apply_to_existing)?)?
        }
        "delete_rule" => {
            let a: IdArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(rules::delete_impl(&mut conn, a.id)?)?
        }
        "reorder_rules" => {
            let a: OrderedIdsArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(rules::reorder_impl(&mut conn, a.ordered_ids)?)?
        }
        "apply_rules" => {
            let a: OverwriteArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(rules::apply_to_existing_impl(&mut conn, a.overwrite_all)?)?
        }
        "preview_apply_rules" => {
            let a: OverwriteArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(rules::preview_apply_impl(&conn, a.overwrite_all)?)?
        }
        "preview_rule_changes" => {
            let a: PreviewRuleChangesArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(rules::preview_rule_changes_impl(
                &conn,
                a.fields,
                a.overwrite_all,
            )?)?
        }

        // --- undo / redo ----------------------------------------------------
        "undo_cmd" => {
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(log::undo(&mut conn)?)?
        }
        "redo_cmd" => {
            let mut conn = state.conn.lock().unwrap();
            serde_json::to_value(log::redo(&mut conn)?)?
        }
        "can_undo_cmd" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(log::can_undo(&conn)?)?
        }
        "can_redo_cmd" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(log::can_redo(&conn)?)?
        }
        "undo_status_cmd" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(log::status(&conn)?)?
        }

        // --- settings -------------------------------------------------------
        "get_setting" => {
            let a: KeyArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(settings::get_impl(&conn, &a.key)?)?
        }
        "set_setting" => {
            let a: KeyValueArgs = parse(body)?;
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(settings::set_from_client_impl(&conn, &a.key, a.value.as_deref())?)?
        }

        // --- exchange rates (crypto valuation) --------------------------------
        // Never on the accounts/transactions read path: the frontend calls this
        // as a second, non-blocking query once accounts have loaded. The fn does
        // its HTTP with the DB lock released (and skips HTTP entirely when
        // today's rates are already stored), so it can't stall other commands.
        "sync_exchange_rates" => {
            serde_json::to_value(exchange_rates::sync_exchange_rates(&state.conn)?)?
        }

        // --- wallet sync (BTC on-chain transactions) --------------------------
        // Takes the Mutex, not a guard: the paginated explorer fetch runs with
        // the lock released; only validation and the final insert hold it.
        "sync_wallet_transactions" => {
            let a: AccountIdArgs = parse(body)?;
            serde_json::to_value(wallet_sync::sync_wallet_transactions(
                &state.conn,
                a.account_id,
            )?)?
        }

        // --- backups --------------------------------------------------------
        // No command takes a server filesystem path: the browser is a remote
        // client, so local-folder backup/restore stays CLI-only (`outflow`).
        "backup_status" => {
            let conn = state.conn.lock().unwrap();
            serde_json::to_value(backup::status_impl(&conn)?)?
        }
        // Restore a browser-uploaded backup file (base64 in the body). Validated
        // against the current schema before it overwrites the ledger.
        "restore_from_upload" => {
            let a: UploadArgs = parse(body)?;
            let mut conn = state.conn.lock().unwrap();
            backup::restore_from_base64(&mut conn, &a.data_base64)?;
            Value::Null
        }
        // List the snapshots in Dropbox (newest first), or [] if not configured.
        "list_dropbox_backups" => match crate::dropbox::DropboxStore::from_secrets() {
            Some(store) => {
                let mut names = store.list()?;
                names.retain(|n| backup::is_snapshot_name(n));
                names.sort();
                names.reverse();
                serde_json::to_value(names)?
            }
            None => serde_json::to_value(Vec::<String>::new())?,
        },
        // Manual "Back up now" to Dropbox; returns the uploaded name, or null if
        // nothing changed since the last backup.
        "dropbox_backup_now" => {
            let store = crate::dropbox::DropboxStore::from_secrets()
                .ok_or_else(|| AppError::Backup("Dropbox isn't configured".into()))?;
            // Manual button: always snapshot, even if the ledger is unchanged.
            serde_json::to_value(crate::dropbox::backup(&store, &state.conn, true)?)?
        }
        // Download a Dropbox snapshot by name and restore it (schema-validated).
        "restore_dropbox_backup" => {
            let a: NameArgs = parse(body)?;
            // Only snapshot names `list_dropbox_backups` would show — no `../`
            // or other paths into the rest of the Dropbox app folder.
            if !backup::is_snapshot_name(&a.name) {
                return Err(AppError::Invalid(format!("not a backup snapshot: {:?}", a.name)));
            }
            let store = crate::dropbox::DropboxStore::from_secrets()
                .ok_or_else(|| AppError::Backup("Dropbox isn't configured".into()))?;
            let bytes = store.get(&a.name)?;
            let mut conn = state.conn.lock().unwrap();
            backup::restore_from_bytes(&mut conn, &bytes)?;
            Value::Null
        }

        // --- bank sync (env-var-configured script; see sync.rs) -------------
        // None of these touch the DB lock here: `start()` takes its own brief
        // lock for the filename timestamp, and the log reads are file-only.
        "sync_status" => {
            #[derive(Serialize)]
            struct SyncStatus {
                configured: bool,
                script: Option<String>,
                schedule: Option<String>,
                running: bool,
            }
            let script = crate::sync::configured_script();
            serde_json::to_value(SyncStatus {
                configured: script.is_some(),
                script,
                schedule: crate::sync::configured_schedule(),
                running: state.sync.is_running(),
            })?
        }
        // Past runs, newest first, from the log-file names.
        "list_sync_runs" => serde_json::to_value(sync_runs::list_runs_impl(&state.sync.log_dir)?)?,
        // One run's plain-text log; `name` comes from list_sync_runs.
        "get_sync_log" => {
            let a: NameArgs = parse(body)?;
            serde_json::to_value(sync_runs::read_log_impl(&state.sync.log_dir, &a.name)?)?
        }
        // Fire-and-forget: the run continues on its own thread; the frontend
        // polls sync_status/list_sync_runs while `running` is true.
        "run_sync" => match crate::sync::start(&state.sync, crate::sync::Trigger::Manual) {
            crate::sync::StartOutcome::Started => Value::Null,
            crate::sync::StartOutcome::AlreadyRunning => {
                return Err(AppError::Invalid("A sync is already running.".into()))
            }
            crate::sync::StartOutcome::NotConfigured => {
                return Err(AppError::Invalid(
                    "No sync script is configured (set OUTFLOW_SYNC_SCRIPT).".into(),
                ))
            }
            crate::sync::StartOutcome::Failed(msg) => return Err(AppError::Invalid(msg)),
        },

        // --- secrets (file-only; never in the DB / backups) -----------------
        "secrets_status" => serde_json::to_value(secrets::status())?,
        "set_anthropic_key" => {
            let a: KeyArgs = parse(body)?;
            secrets::set_anthropic_key(&a.key)?;
            Value::Null
        }
        "clear_anthropic_key" => {
            secrets::clear_anthropic_key()?;
            Value::Null
        }
        "set_coingecko_key" => {
            let a: KeyArgs = parse(body)?;
            secrets::set_coingecko_key(&a.key)?;
            Value::Null
        }
        "clear_coingecko_key" => {
            secrets::clear_coingecko_key()?;
            Value::Null
        }
        "set_dropbox" => {
            let a: SetDropboxArgs = parse(body)?;
            secrets::set_dropbox(&a.app_key, &a.app_secret, &a.refresh_token, a.folder.as_deref())?;
            Value::Null
        }
        "clear_dropbox" => {
            secrets::clear_dropbox()?;
            Value::Null
        }
        // --- AI (no live progress over HTTP yet; emit is a no-op) -----------
        "check_claude_status" => serde_json::to_value(ai_rules::check_claude_status(&state.conn)?)?,
        "preview_rule_generation" => {
            let a: GenerateArgs = parse(body)?;
            serde_json::to_value(ai_rules::preview_rule_generation(
                &state.conn,
                a.account_id,
                a.from,
                a.to,
                a.search,
                a.uncategorized_only,
            )?)?
        }
        "generate_rule_suggestions" => {
            let a: GenerateRuleArgs = parse(body)?;
            let tx = state.progress.clone();
            serde_json::to_value(ai_rules::generate_rule_suggestions(
                &state.conn,
                a.account_id,
                a.from,
                a.to,
                a.search,
                a.uncategorized_only,
                a.min_matches,
                move |done, total| {
                    let _ = tx.send(ProgressEvent {
                        event: "ai_rules_progress".to_string(),
                        done,
                        total,
                    });
                },
            )?)?
        }
        "suggest_categories" => {
            let a: SuggestArgs = parse(body)?;
            let tx = state.progress.clone();
            serde_json::to_value(ai_categorize::suggest_categories(
                &state.conn,
                a.transaction_ids,
                a.context,
                a.model,
                a.match_individually,
                a.update_notes,
                a.notes_instructions,
                move |done, total| {
                    let _ = tx.send(ProgressEvent {
                        event: "ai_categorize_progress".to_string(),
                        done,
                        total,
                    });
                },
            )?)?
        }

        _ => return Err(AppError::NotFound(format!("unknown command: {name}"))),
    };
    Ok(v)
}
