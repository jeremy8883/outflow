//! App-level authentication for the hosted server, backed by real user
//! accounts (`users` / `sessions` in the DB — see `outflow_core::commands::
//! users`). This replaced the old single shared `OUTFLOW_TOKEN`.
//!
//! - **No users yet** → the app is in first-run setup: `/api/setup` is the only
//!   way in (it creates the first user and logs them in). Everything protected
//!   401s, and the SPA shows the setup screen. Dev behaves exactly like prod —
//!   a fresh DB greets you with setup, no env vars involved.
//! - **Users exist** → `/api/cmd/*` and `/api/events` require a valid session
//!   token, presented either as `Authorization: Bearer <token>` (the Android
//!   widget) or as the `outflow_session` cookie (the browser SPA, since
//!   `EventSource` can't send headers). `POST /api/login` checks a
//!   username/password and mints the session.
//!
//! The cookie holds the raw session token; the DB stores only its SHA-256
//! (backups leave the machine). `HttpOnly` so page JS can't read it, `Secure`
//! so it only rides HTTPS — browsers exempt `localhost`, so dev login works.
//! `OUTFLOW_COOKIE_SECURE=auto|never` relaxes that for plain-http LAN access —
//! see [`cookie_secure`].

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use outflow_core::commands::users::{self, Session, User};
use outflow_core::error::{AppError, AppResult};

use crate::dispatch::{error_response, AppState};

/// Name of the session cookie the browser SPA uses (the header path is for
/// non-browser clients).
const COOKIE_NAME: &str = "outflow_session";

/// Max-Age for a "remember me" login — matches the core's remembered-session
/// lifetime, so the cookie and the session row expire together. A
/// non-remembered login gets NO Max-Age (a browser-session cookie, gone on
/// close) and a 7-day server-side session as the backstop.
const REMEMBER_COOKIE_MAX_AGE_SECS: i64 = 365 * 24 * 60 * 60;

/// The authenticated user for this request, inserted by [`require_auth`] and
/// read by handlers via `Extension<CurrentUser>` (dispatch threads it into
/// commands that need to know who's acting).
#[derive(Clone)]
pub struct CurrentUser(pub User);

/// Pull the `outflow_session` value out of a raw `Cookie` header.
fn cookie_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let pair = pair.trim();
        if let Some(val) = pair.strip_prefix(&format!("{COOKIE_NAME}=")) {
            return Some(val.to_string());
        }
    }
    None
}

/// Pull a bearer token out of the `Authorization` header.
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))
        .map(|t| t.trim().to_string())
}

fn presented_token(headers: &HeaderMap) -> Option<String> {
    bearer_token(headers).or_else(|| cookie_token(headers))
}

/// Resolve the request's token to a user. Runs the (sync, lock-taking) DB
/// lookup on a blocking worker so a long-held connection lock can't stall the
/// async executor.
async fn resolve_user(state: &AppState, headers: &HeaderMap) -> Option<User> {
    let token = presented_token(headers)?;
    let conn = state.conn.clone();
    tokio::task::spawn_blocking(move || {
        let conn = conn.lock().unwrap();
        users::session_user_impl(&conn, &token)
    })
    .await
    .ok()?
    .ok()
    .flatten()
}

/// Middleware for the protected `/api/*` routes: a valid session passes through
/// (with `CurrentUser` attached for handlers); anything else is 401.
pub async fn require_auth(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    match resolve_user(&state, req.headers()).await {
        Some(user) => {
            req.extensions_mut().insert(CurrentUser(user));
            next.run(req).await
        }
        None => {
            // The client only gets a generic 401; say here *which* credential
            // failed, so a caller that retries silently (the phone's capture
            // flush, the widget) is visible in the server log.
            let cred = if bearer_token(req.headers()).is_some() {
                "bearer token rejected — stale/expired session?"
            } else if cookie_token(req.headers()).is_some() {
                "session cookie rejected — stale/expired session?"
            } else {
                "no credentials presented"
            };
            eprintln!("auth: 401 {} ({cred})", req.uri().path());
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "authentication required" })),
            )
                .into_response()
        }
    }
}

/// Set-Cookie value carrying the session token. `max_age`: `Some(secs)` for a
/// persistent cookie (`Some(0)` clears it), `None` for a browser-session
/// cookie (no Max-Age attribute — dropped when the browser closes).
fn session_cookie(token: &str, max_age: Option<i64>, secure: bool) -> String {
    let max_age = max_age.map(|s| format!("; Max-Age={s}")).unwrap_or_default();
    let secure = if secure { "; Secure" } else { "" };
    format!("{COOKIE_NAME}={token}; HttpOnly{secure}; SameSite=Lax; Path=/{max_age}")
}

/// Whether this request's session cookie carries `Secure`, per
/// `OUTFLOW_COOKIE_SECURE`:
///
/// - `always` (default): on. Browsers exempt `localhost`, so same-machine dev
///   works over plain HTTP — but on any other plain-http origin the browser
///   silently discards the cookie (login 200s, everything after 401s).
/// - `auto`: on iff the request arrived via https per `X-Forwarded-Proto`.
///   Safe only when the https ingress is a reverse proxy that overwrites that
///   header: then a client lying about its scheme can only weaken its OWN
///   cookie, not anyone else's. Lets plain-http LAN access and the https proxy
///   coexist, each with the right attribute.
/// - `never`: off. For LAN-device dev (a phone at `http://<machine-ip>`);
///   `OUTFLOW_INSECURE_COOKIE=1` is the legacy spelling of this.
fn cookie_secure(headers: &HeaderMap) -> bool {
    let mode = std::env::var("OUTFLOW_COOKIE_SECURE").unwrap_or_default();
    match mode.trim().to_ascii_lowercase().as_str() {
        "never" => false,
        "auto" => forwarded_https(headers),
        _ => std::env::var("OUTFLOW_INSECURE_COOKIE").map_or(true, |v| v != "1"),
    }
}

/// Did this request reach us over https, according to `X-Forwarded-Proto`?
/// First comma-separated element wins (proxies append; the client-most entry
/// is the original scheme). Absent header = direct plain-http connection.
fn forwarded_https(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .is_some_and(|first| first.trim().eq_ignore_ascii_case("https"))
}

/// Session minted → 200 with the cookie set. The raw token is echoed in the
/// body only when the client asks (`want_token`): the phone shells hand it to
/// native (`window.OutflowNative.saveToken`) so the home-screen widget — which
/// makes its own HTTP calls and can't read the HttpOnly cookie — can
/// authenticate. A plain browser never asks, so page JS never sees the token.
/// `remember` picks persistent vs browser-session cookie; `headers` are the
/// request's, for the auto Secure detection.
fn session_response(
    session: Session,
    remember: bool,
    want_token: bool,
    headers: &HeaderMap,
) -> Response {
    let cookie = session_cookie(
        &session.token,
        remember.then_some(REMEMBER_COOKIE_MAX_AGE_SECS),
        cookie_secure(headers),
    );
    let mut body = json!({ "ok": true, "user": session.user });
    if want_token {
        body["token"] = json!(session.token);
    }
    let mut res = Json(body).into_response();
    if let Ok(value) = header::HeaderValue::from_str(&cookie) {
        res.headers_mut().insert(header::SET_COOKIE, value);
    }
    res
}

/// Run a sync, connection-locking closure on a blocking worker and map its
/// `AppResult` through the shared error → HTTP response mapping.
async fn blocking<T, F>(state: &AppState, f: F) -> Result<T, Response>
where
    T: Send + 'static,
    F: FnOnce(&rusqlite::Connection) -> AppResult<T> + Send + 'static,
{
    let conn = state.conn.clone();
    let res = tokio::task::spawn_blocking(move || {
        let conn = conn.lock().unwrap();
        f(&conn)
    })
    .await;
    match res {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(error_response(e)),
        Err(join) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("internal task error: {join}") })),
        )
            .into_response()),
    }
}

#[derive(Deserialize)]
pub struct LoginBody {
    username: String,
    password: String,
    /// Absent (older clients) = not remembered: the conservative default.
    #[serde(default)]
    remember: bool,
    /// Echo the raw token in the response (the phone shells' native bridge).
    #[serde(default, rename = "wantToken")]
    want_token: bool,
}

/// `POST /api/login` — verify credentials, mint a session, set the cookie.
/// Open (un-gated) by definition: it's how you get past the gate.
///
/// Three steps so the slow part never holds the DB lock: look up the stored
/// hash (locked), argon2-verify it on a blocking worker (unlocked), then mint
/// the session (locked). The [`LoginThrottle`](crate::login_throttle) gate runs
/// first and refuses — with no argon2 work — once failures pile up.
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Response {
    let now = std::time::Instant::now();
    if let Some(wait) = state.login_throttle.check(&body.username, now) {
        eprintln!(
            "auth: login throttled for {:?} (retry in {}s)",
            truncate_for_log(&body.username),
            wait.as_secs()
        );
        let mut res = (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Too many failed sign-ins. Try again in a few minutes." })),
        )
            .into_response();
        if let Ok(v) = header::HeaderValue::from_str(&wait.as_secs().max(1).to_string()) {
            res.headers_mut().insert(header::RETRY_AFTER, v);
        }
        return res;
    }

    let username = body.username.clone();
    let found = match blocking(&state, move |conn| users::login_lookup_impl(conn, &username)).await {
        Ok(found) => found,
        Err(res) => return res,
    };
    let password = body.password;
    let verified = tokio::task::spawn_blocking(move || users::verify_login(found.as_ref(), &password))
        .await
        .ok()
        .flatten();
    let Some(user_id) = verified else {
        state.login_throttle.record_failure(&body.username, now);
        eprintln!("auth: failed login for {:?}", truncate_for_log(&body.username));
        return error_response(AppError::Auth("invalid username or password".into()));
    };
    state.login_throttle.record_success(&body.username);

    let remember = body.remember;
    match blocking(&state, move |conn| users::create_session(conn, user_id, remember)).await {
        Ok(session) => session_response(session, remember, body.want_token, &headers),
        Err(res) => res,
    }
}

/// A client-supplied string, bounded for a log line.
fn truncate_for_log(s: &str) -> String {
    s.chars().take(64).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupBody {
    username: String,
    display_name: Option<String>,
    password: String,
    #[serde(default)]
    want_token: bool,
}

/// `POST /api/setup` — first-run: create the initial user and log them in.
/// Open, but `setup_impl` hard-rejects once any user exists.
pub async fn setup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SetupBody>,
) -> Response {
    let want_token = body.want_token;
    match blocking(&state, move |conn| {
        let user = users::setup_impl(
            conn,
            &body.username,
            body.display_name.as_deref(),
            &body.password,
        )?;
        // First-run setup happens on the owner's own device — remember it.
        users::create_session(conn, user.id, true)
    })
    .await
    {
        Ok(session) => session_response(session, true, want_token, &headers),
        Err(res) => res,
    }
}

/// `POST /api/logout` — revoke the presented session and clear the cookie.
pub async fn logout(State(state): State<AppState>, req: Request) -> Response {
    if let Some(token) = presented_token(req.headers()) {
        // Best-effort: an expired/unknown token still gets its cookie cleared.
        let _ = blocking(&state, move |conn| users::logout_impl(conn, &token)).await;
    }
    let mut res = Json(json!({ "ok": true })).into_response();
    let clear = session_cookie("", Some(0), cookie_secure(req.headers()));
    if let Ok(value) = header::HeaderValue::from_str(&clear) {
        res.headers_mut().insert(header::SET_COOKIE, value);
    }
    res
}

/// `GET /api/auth/status` — lets the SPA pick a screen: `setup_required` = no
/// users exist yet (show first-run setup), `authed` = this request carries a
/// live session (`user` says who). Open (un-gated).
pub async fn status(State(state): State<AppState>, req: Request) -> Response {
    let user = resolve_user(&state, req.headers()).await;
    let setup_required = match blocking(&state, users::has_users_impl).await {
        Ok(has) => !has,
        Err(res) => return res,
    };
    Json(json!({
        "setup_required": setup_required,
        "authed": user.is_some(),
        "user": user,
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers_with_proto(value: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(v) = value {
            h.insert("x-forwarded-proto", v.parse().unwrap());
        }
        h
    }

    #[test]
    fn forwarded_https_absent_header_is_http() {
        assert!(!forwarded_https(&headers_with_proto(None)));
    }

    #[test]
    fn forwarded_https_reads_scheme() {
        assert!(forwarded_https(&headers_with_proto(Some("https"))));
        assert!(forwarded_https(&headers_with_proto(Some("HTTPS"))));
        assert!(!forwarded_https(&headers_with_proto(Some("http"))));
    }

    #[test]
    fn forwarded_https_takes_client_most_entry_of_list() {
        // Proxies append; the first element is the original client scheme.
        assert!(forwarded_https(&headers_with_proto(Some("https, http"))));
        assert!(!forwarded_https(&headers_with_proto(Some("http, https"))));
        assert!(forwarded_https(&headers_with_proto(Some(" https ,http"))));
    }

    #[test]
    fn session_cookie_secure_toggle() {
        let secure = session_cookie("tok", None, true);
        assert!(secure.contains("; Secure"));
        let insecure = session_cookie("tok", Some(60), false);
        assert!(!insecure.contains("Secure"));
        assert!(insecure.contains("Max-Age=60"));
    }
}
