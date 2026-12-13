//! Direct Anthropic Messages API client for Outflow's AI features.
//!
//! Replaces the previous `claude` CLI subprocess. The CLI needed an interactive
//! Claude Code login, which doesn't work headless — and the app now runs as a
//! self-hosted server in a container. A plain API key works everywhere: the
//! server reads it from the `ANTHROPIC_API_KEY` env var (an add-on option), and
//! the desktop app reads it from the `settings` table (the Settings page).
//!
//! Synchronous on purpose (`ureq`): the callers already run on a worker thread
//! and have released the SQLite mutex, mirroring how the old CLI call worked.
//!
//! The key comes from the secrets file (see [`crate::commands::secrets`]), never
//! the DB — so it can't leak into a backup snapshot.

use serde_json::Value;

use crate::commands::secrets;
use crate::error::{AppError, AppResult};

const API_URL: &str = "https://api.anthropic.com/v1/messages";
const API_VERSION: &str = "2023-06-01";
const MAX_TOKENS: u32 = 4096;

/// Resolve the API key from the secrets file. `None` when no key is set.
pub fn resolve_api_key() -> Option<String> {
    secrets::load().anthropic_api_key
}

/// Map the short aliases the app passes (`haiku`/`sonnet`/`opus`) to current
/// Anthropic model IDs. An already-qualified id (one containing `claude-`) is
/// passed through unchanged, so a caller can override with an exact snapshot.
fn model_id(model: &str) -> &str {
    match model.trim() {
        "haiku" => HAIKU,
        "sonnet" => "claude-sonnet-4-6",
        "opus" => "claude-opus-4-8",
        other if other.contains("claude-") => other,
        // Anything unrecognised falls back to the cheap/fast model.
        _ => HAIKU,
    }
}

/// Default fast/cheap model for categorisation. Pinned to the exact snapshot id.
const HAIKU: &str = "claude-haiku-4-5-20251001";

/// One-shot completion: send `prompt` as a single user message and return the
/// model's text (all text blocks concatenated). Maps API/transport failures to
/// `AppError::Ai` with a message suitable for surfacing in the UI.
pub fn complete(api_key: &str, prompt: &str, model: &str) -> AppResult<String> {
    let body = serde_json::json!({
        "model": model_id(model),
        "max_tokens": MAX_TOKENS,
        "messages": [{ "role": "user", "content": prompt }],
    });

    let response = ureq::post(API_URL)
        .set("x-api-key", api_key)
        .set("anthropic-version", API_VERSION)
        .set("content-type", "application/json")
        .send_string(&body.to_string());

    let response = match response {
        Ok(r) => r,
        // Non-2xx: surface the API's own error message when we can parse it.
        Err(ureq::Error::Status(code, r)) => {
            let raw = r.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| {
                    v.get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or(raw);
            let hint = if code == 401 {
                " (check your Anthropic API key)"
            } else {
                ""
            };
            return Err(AppError::Ai(format!(
                "Anthropic API error {code}{hint}: {detail}"
            )));
        }
        Err(e) => {
            return Err(AppError::Ai(format!(
                "couldn't reach the Anthropic API: {e}"
            )))
        }
    };

    let text = response
        .into_string()
        .map_err(|e| AppError::Ai(format!("couldn't read Anthropic response: {e}")))?;
    let envelope: Value = serde_json::from_str(&text)
        .map_err(|e| AppError::Ai(format!("unexpected Anthropic response: {e}")))?;

    let out = envelope
        .get("content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();

    if out.trim().is_empty() {
        return Err(AppError::Ai(
            "the Anthropic API returned no text content".into(),
        ));
    }
    Ok(out)
}
