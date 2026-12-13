//! The phone's nightly spend-summary notification (server half). The Android
//! app fires an evening alarm (user-set time, default 9 pm), POSTs
//! `daily_summary` with the device-local date,
//! and shows the result as a notification.
//!
//! Numbers come from [`reports::daily_spend_stats_impl`]. When an Anthropic
//! API key is configured, a short haiku-model note rides along (`ai_message`)
//! — an insight against the 30-day norm. The AI is strictly best-effort: no
//! key, or a failed call, still returns the numbers (`ai_message: None`); the
//! nightly notification must never break because the AI did.
//!
//! Same shape as the other AI commands: stats are read with the DB lock held,
//! the HTTP round-trip happens with it released.

use std::sync::Mutex;

use rusqlite::Connection;
use serde::Serialize;

use crate::commands::anthropic;
use crate::commands::reports::{self, DailySpendStats};
use crate::error::AppResult;

#[derive(Debug, Serialize)]
pub struct DailySummaryResult {
    #[serde(flatten)]
    pub stats: DailySpendStats,
    /// One-or-two-sentence AI note, present only when a key is set and the
    /// call succeeded.
    pub ai_message: Option<String>,
}

pub fn daily_summary_impl(
    conn: &Mutex<Connection>,
    date: &str,
) -> AppResult<DailySummaryResult> {
    let stats = {
        let conn = conn.lock().unwrap();
        reports::daily_spend_stats_impl(&conn, date)?
    };
    // Lock released — the AI call can take seconds.
    let ai_message = anthropic::resolve_api_key()
        .and_then(|key| anthropic::complete(&key, &build_prompt(&stats), "haiku").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Ok(DailySummaryResult { stats, ai_message })
}

/// Minor units → a 2-decimal display amount for the prompt (the default
/// currency is fiat; crypto accounts are outside this report's scope).
fn fmt_amount(minor: i64) -> String {
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

fn build_prompt(s: &DailySpendStats) -> String {
    let mut top = String::new();
    for t in &s.top_expenses {
        top.push_str(&format!(
            "\n- {} {} ({})",
            s.currency,
            fmt_amount(t.amount),
            match (&t.description, &t.category_name) {
                (Some(d), Some(c)) => format!("{d}, {c}"),
                (Some(d), None) => d.clone(),
                (None, Some(c)) => c.clone(),
                (None, None) => "no description".to_string(),
            }
        ));
    }
    if top.is_empty() {
        top = "\n(none)".to_string();
    }
    format!(
        "You write the nightly note for a personal-finance app's daily-summary \
         push notification. Today ({date}) the user spent {cur} {spent} across \
         {count} transaction(s). Their average daily spend over the previous 30 \
         days is {cur} {avg}. Today's largest purchases:{top}\n\n\
         Reply with the note only: one or two short sentences of plain text (no \
         markdown, no emoji, no preamble). Be friendly and concrete — e.g. \
         acknowledge a lighter-than-usual day, or point out what drove a heavy \
         one. Never invent numbers beyond those given.",
        date = s.date,
        cur = s.currency,
        spent = fmt_amount(s.spent),
        count = s.tx_count,
        avg = fmt_amount(s.avg_spent_30d),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::reports::DailyTopExpense;

    #[test]
    fn prompt_carries_the_numbers_and_top_purchases() {
        let s = DailySpendStats {
            date: "2026-07-09".into(),
            currency: "AUD".into(),
            spent: 6_550,
            tx_count: 2,
            avg_spent_30d: 12_005,
            top_expenses: vec![
                DailyTopExpense {
                    description: Some("COLES 1234".into()),
                    category_name: Some("Groceries".into()),
                    amount: 5_000,
                },
                DailyTopExpense {
                    description: None,
                    category_name: None,
                    amount: 1_550,
                },
            ],
        };
        let p = build_prompt(&s);
        assert!(p.contains("2026-07-09"));
        assert!(p.contains("AUD 65.50"));
        assert!(p.contains("AUD 120.05"));
        assert!(p.contains("COLES 1234, Groceries"));
        assert!(p.contains("AUD 15.50 (no description)"));

        let quiet = DailySpendStats { top_expenses: vec![], ..s };
        assert!(build_prompt(&quiet).contains("(none)"));
    }
}
