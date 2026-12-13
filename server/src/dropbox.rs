//! Dropbox backup destination for the hosted server.
//!
//! `outflow_core::commands::backup` produces the snapshot bytes and owns
//! change-detection; this module only does the network I/O (OAuth token
//! refresh, upload, list, delete). It runs WITHOUT holding the DB lock — see
//! `run_dropbox_backup` in `main.rs`.
//!
//! Configured from the secrets file (see `outflow_core::commands::secrets`): a
//! long-lived OAuth **refresh token** plus the app key/secret (so short-lived
//! access tokens can be minted on demand), and the destination folder. Editable
//! from the Settings UI; never stored in the DB / a backup.

use std::io::Read;
use std::sync::Mutex;

use outflow_core::commands::backup;
use outflow_core::commands::secrets::Secrets;
use outflow_core::error::{AppError, AppResult};
use rusqlite::Connection;
use serde_json::Value;

const TOKEN_URL: &str = "https://api.dropbox.com/oauth2/token";
const UPLOAD_URL: &str = "https://content.dropboxapi.com/2/files/upload";
const DOWNLOAD_URL: &str = "https://content.dropboxapi.com/2/files/download";
const LIST_URL: &str = "https://api.dropboxapi.com/2/files/list_folder";
const LIST_CONTINUE_URL: &str = "https://api.dropboxapi.com/2/files/list_folder/continue";
const DELETE_URL: &str = "https://api.dropboxapi.com/2/files/delete_v2";

pub struct DropboxStore {
    app_key: String,
    app_secret: String,
    refresh_token: String,
    /// Destination folder, e.g. `/outflow-backups`. Begins with `/`, no trailing
    /// slash; empty string means the app's root folder.
    folder: String,
}

impl DropboxStore {
    /// Build from the current secrets file. Returns `None` unless the refresh
    /// token and app key/secret are all present, so the server cleanly does
    /// nothing when Dropbox isn't configured. Re-read on each backup tick so a
    /// change saved in the UI takes effect without a restart.
    pub fn from_secrets() -> Option<Self> {
        let s = outflow_core::commands::secrets::load();
        Self::from_struct(&s)
    }

    fn from_struct(s: &Secrets) -> Option<Self> {
        let app_key = non_empty(s.dropbox_app_key.as_deref())?;
        let app_secret = non_empty(s.dropbox_app_secret.as_deref())?;
        let refresh_token = non_empty(s.dropbox_refresh_token.as_deref())?;
        let folder = non_empty(s.dropbox_folder.as_deref())
            .unwrap_or_else(|| "/outflow-backups".to_string());
        Some(Self {
            app_key,
            app_secret,
            refresh_token,
            folder: normalize_folder(&folder),
        })
    }

    /// Exchange the long-lived refresh token for a short-lived access token.
    fn access_token(&self) -> AppResult<String> {
        let resp = ureq::post(TOKEN_URL)
            .send_form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", self.refresh_token.as_str()),
                ("client_id", self.app_key.as_str()),
                ("client_secret", self.app_secret.as_str()),
            ])
            .map_err(|e| backup_err("Dropbox token refresh", e))?;
        read_json(resp)?
            .get("access_token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| AppError::Backup("Dropbox token response had no access_token".into()))
    }

    fn path_for(&self, name: &str) -> String {
        format!("{}/{name}", self.folder)
    }

    /// Upload a snapshot's bytes under `name` (overwriting any same-name file).
    pub fn put(&self, name: &str, bytes: &[u8]) -> AppResult<()> {
        let token = self.access_token()?;
        let arg = serde_json::json!({
            "path": self.path_for(name),
            "mode": "overwrite",
            "mute": true,
        })
        .to_string();
        ureq::post(UPLOAD_URL)
            .set("Authorization", &format!("Bearer {token}"))
            .set("Dropbox-API-Arg", &arg)
            .set("Content-Type", "application/octet-stream")
            .send_bytes(bytes)
            .map_err(|e| backup_err("Dropbox upload", e))?;
        Ok(())
    }

    /// List snapshot file names in the folder (handles pagination). A missing
    /// folder is not an error — it just means there are no backups yet.
    pub fn list(&self) -> AppResult<Vec<String>> {
        let token = self.access_token()?;
        let mut names = Vec::new();

        let first = ureq::post(LIST_URL)
            .set("Authorization", &format!("Bearer {token}"))
            .set("Content-Type", "application/json")
            .send_string(&serde_json::json!({ "path": self.folder }).to_string());
        let mut page = match first {
            Ok(r) => read_json(r)?,
            // 409 = path/not_found: the folder hasn't been created yet.
            Err(ureq::Error::Status(409, _)) => return Ok(names),
            Err(e) => return Err(backup_err("Dropbox list", e)),
        };

        loop {
            if let Some(entries) = page.get("entries").and_then(Value::as_array) {
                for entry in entries {
                    if let Some(name) = entry.get("name").and_then(Value::as_str) {
                        names.push(name.to_string());
                    }
                }
            }
            if !page.get("has_more").and_then(Value::as_bool).unwrap_or(false) {
                break;
            }
            let cursor = page
                .get("cursor")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let resp = ureq::post(LIST_CONTINUE_URL)
                .set("Authorization", &format!("Bearer {token}"))
                .set("Content-Type", "application/json")
                .send_string(&serde_json::json!({ "cursor": cursor }).to_string())
                .map_err(|e| backup_err("Dropbox list (continue)", e))?;
            page = read_json(resp)?;
        }
        Ok(names)
    }

    /// Download a snapshot's bytes by name (for restore).
    pub fn get(&self, name: &str) -> AppResult<Vec<u8>> {
        let token = self.access_token()?;
        let arg = serde_json::json!({ "path": self.path_for(name) }).to_string();
        let resp = ureq::post(DOWNLOAD_URL)
            .set("Authorization", &format!("Bearer {token}"))
            .set("Dropbox-API-Arg", &arg)
            .call()
            .map_err(|e| backup_err("Dropbox download", e))?;
        let mut buf = Vec::new();
        resp.into_reader()
            .read_to_end(&mut buf)
            .map_err(|e| AppError::Backup(format!("Dropbox download read failed: {e}")))?;
        Ok(buf)
    }

    /// Delete a snapshot by name.
    pub fn delete(&self, name: &str) -> AppResult<()> {
        let token = self.access_token()?;
        ureq::post(DELETE_URL)
            .set("Authorization", &format!("Bearer {token}"))
            .set("Content-Type", "application/json")
            .send_string(&serde_json::json!({ "path": self.path_for(name) }).to_string())
            .map_err(|e| backup_err("Dropbox delete", e))?;
        Ok(())
    }
}

/// Run a Dropbox backup: snapshot + bookkeeping under the DB lock (fast/local),
/// upload + prune without it (slow network), so a backup never freezes user
/// commands. Returns the uploaded file name, or `None` when it was skipped.
/// Shared by the periodic timer, the shutdown hook, and the manual "Back up now"
/// command. `force` snapshots even when the ledger is unchanged — the timer and
/// shutdown pass `false` (skip no-op ticks), the manual button passes `true`.
pub fn backup(
    store: &DropboxStore,
    conn: &Mutex<Connection>,
    force: bool,
) -> AppResult<Option<String>> {
    let existing = store.list()?;
    let prepared = {
        let guard = conn
            .lock()
            .map_err(|e| AppError::Backup(format!("lock poisoned: {e}")))?;
        backup::prepare_remote_backup(&guard, &existing, force)?
    };
    let Some(prepared) = prepared else {
        return Ok(None);
    };

    store.put(&prepared.name, &prepared.bytes)?;
    let mut all = existing;
    all.push(prepared.name.clone());
    for old in backup::names_to_prune(all, &backup::RetentionPolicy::default()) {
        if let Err(e) = store.delete(&old) {
            eprintln!("backup prune: couldn't delete {old}: {e}");
        }
    }

    {
        let guard = conn
            .lock()
            .map_err(|e| AppError::Backup(format!("lock poisoned: {e}")))?;
        backup::record_remote_backup(&guard, &prepared.fingerprint)?;
    }
    Ok(Some(prepared.name))
}

fn non_empty(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Ensure the folder begins with `/` and has no trailing slash. An empty value
/// means the Dropbox app's root folder (represented as `""`).
fn normalize_folder(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    match trimmed {
        "" => String::new(),
        s if s.starts_with('/') => s.to_string(),
        s => format!("/{s}"),
    }
}

/// Read a `ureq::Response` body as JSON without needing ureq's `json` feature.
fn read_json(resp: ureq::Response) -> AppResult<Value> {
    let text = resp
        .into_string()
        .map_err(|e| AppError::Backup(format!("Dropbox response read failed: {e}")))?;
    serde_json::from_str(&text)
        .map_err(|e| AppError::Backup(format!("Dropbox response parse failed: {e}")))
}

/// Turn a `ureq::Error` into an `AppError::Backup`, including the response body
/// for non-2xx replies (Dropbox puts a useful error summary there).
fn backup_err(ctx: &str, e: ureq::Error) -> AppError {
    let detail = match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            format!("HTTP {code}: {}", body.trim())
        }
        other => other.to_string(),
    };
    AppError::Backup(format!("{ctx} failed: {detail}"))
}
