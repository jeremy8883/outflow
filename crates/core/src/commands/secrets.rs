//! App secrets (Anthropic API key + Dropbox credentials), stored in a JSON file
//! **outside the database** so they never land in a backup snapshot — backups
//! are `VACUUM INTO` of the `.db` only, so a separate file is excluded by
//! construction. File-only by design: not in the DB (would be backed up) and not
//! read from env (the add-on options for these were dropped). Editable from the
//! Settings UI.
//!
//! The file lives next to the DB (`/data/secrets.json` in the container) and is
//! written `0600`. The UI never reads secret *values* back — only a masked
//! [`SecretsStatus`].

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::AppResult;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Secrets {
    #[serde(default)]
    pub anthropic_api_key: Option<String>,
    /// CoinGecko demo API key for the exchange-rate sync. Optional — the sync
    /// works keyless at lower rate limits (see commands/exchange_rates.rs).
    #[serde(default)]
    pub coingecko_api_key: Option<String>,
    #[serde(default)]
    pub dropbox_app_key: Option<String>,
    #[serde(default)]
    pub dropbox_app_secret: Option<String>,
    #[serde(default)]
    pub dropbox_refresh_token: Option<String>,
    #[serde(default)]
    pub dropbox_folder: Option<String>,
}

/// Non-secret status for the UI. Never carries the secret values themselves.
#[derive(Debug, Serialize)]
pub struct SecretsStatus {
    pub anthropic_set: bool,
    pub coingecko_set: bool,
    /// All three Dropbox creds present (so backups can run).
    pub dropbox_configured: bool,
    /// The (non-secret) destination folder, for display.
    pub dropbox_folder: Option<String>,
}

/// Where the secrets file lives: `$OUTFLOW_SECRETS_FILE`, else next to the DB
/// (`$OUTFLOW_DB`'s directory), else `./secrets.json` — so it sits beside the
/// database.
pub fn path() -> PathBuf {
    if let Ok(p) = std::env::var("OUTFLOW_SECRETS_FILE") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(db) = std::env::var("OUTFLOW_DB") {
        if !db.trim().is_empty() {
            if let Some(dir) = PathBuf::from(db).parent() {
                return dir.join("secrets.json");
            }
        }
    }
    PathBuf::from("secrets.json")
}

/// Load the secrets, defaulting to empty when the file is missing or unreadable
/// (a fresh install simply has no secrets yet).
pub fn load() -> Secrets {
    match std::fs::read_to_string(path()) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => Secrets::default(),
    }
}

/// Persist secrets: written to a sibling temp file created `0600` from the
/// start (never briefly readable at the umask), then renamed over the real
/// file — atomic, so a crash mid-write can't leave a truncated file that
/// [`load`] would read as "no secrets" and the next save would make permanent.
pub fn save(secrets: &Secrets) -> AppResult<()> {
    use std::io::Write;
    let p = path();
    if let Some(dir) = p.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let tmp = p.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(serde_json::to_string_pretty(secrets)?.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, &p)?;
    Ok(())
}

fn norm(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

pub fn status() -> SecretsStatus {
    let s = load();
    SecretsStatus {
        anthropic_set: s.anthropic_api_key.is_some(),
        coingecko_set: s.coingecko_api_key.is_some(),
        dropbox_configured: s.dropbox_app_key.is_some()
            && s.dropbox_app_secret.is_some()
            && s.dropbox_refresh_token.is_some(),
        dropbox_folder: s.dropbox_folder,
    }
}

pub fn set_anthropic_key(key: &str) -> AppResult<()> {
    let mut s = load();
    s.anthropic_api_key = norm(key);
    save(&s)
}

pub fn clear_anthropic_key() -> AppResult<()> {
    let mut s = load();
    s.anthropic_api_key = None;
    save(&s)
}

pub fn set_coingecko_key(key: &str) -> AppResult<()> {
    let mut s = load();
    s.coingecko_api_key = norm(key);
    save(&s)
}

pub fn clear_coingecko_key() -> AppResult<()> {
    let mut s = load();
    s.coingecko_api_key = None;
    save(&s)
}

/// Set the Dropbox credentials as a group (all three are needed for backups).
pub fn set_dropbox(
    app_key: &str,
    app_secret: &str,
    refresh_token: &str,
    folder: Option<&str>,
) -> AppResult<()> {
    let mut s = load();
    s.dropbox_app_key = norm(app_key);
    s.dropbox_app_secret = norm(app_secret);
    s.dropbox_refresh_token = norm(refresh_token);
    s.dropbox_folder = folder.and_then(norm);
    save(&s)
}

pub fn clear_dropbox() -> AppResult<()> {
    let mut s = load();
    s.dropbox_app_key = None;
    s.dropbox_app_secret = None;
    s.dropbox_refresh_token = None;
    s.dropbox_folder = None;
    save(&s)
}
