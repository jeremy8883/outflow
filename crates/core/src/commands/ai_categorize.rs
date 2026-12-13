//! AI-assisted *direct* categorisation. A sibling to `ai_rules`: it reuses the
//! same `claude` CLI plumbing, description normalisation and dedup, but instead
//! of proposing reusable rules it picks a category for each distinct merchant and
//! hands the frontend the concrete uncategorised transactions that category
//! should land on. Applying happens in one undoable step via
//! `transactions::categorize_transactions`.
//!
//! Like `ai_rules`, this module only *proposes* — it never writes to the ledger.
//! It categorises exactly the transactions the caller passes (the rows the user
//! checked in the grid), with no filtering or rule/uncategorised skipping — the
//! explicit selection is the user's deliberate choice.

use std::collections::HashMap;
use std::sync::Mutex;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::commands::ai_rules::{dedupe, normalise_description};
use crate::commands::anthropic;
use crate::commands::categories;
use crate::commands::transactions;
use crate::error::{AppError, AppResult};
use crate::models::{Category, Transaction};

/// Distinct merchant patterns per AI request. Matches `ai_rules` — Haiku handles
/// 150 short descriptions in one shot, so most runs are single-batch.
const BATCH_SIZE: usize = 150;

/// What the model returns for one line: which line it refers to and the category
/// it chose. Flat and index-keyed so we can map it straight back to a pattern.
#[derive(Debug, Clone, Deserialize)]
struct CategoryPick {
    /// 1-based line number from the prompt (the n-th pattern in the batch).
    index: usize,
    category_name: String,
    #[serde(default)]
    category_kind: String,
    #[serde(default)]
    is_new_category: bool,
    /// A note the model suggests for the line. Only requested (and populated)
    /// when the run has notes enabled; otherwise absent and ignored.
    #[serde(default)]
    notes: Option<String>,
}

/// One proposed assignment for the review UI: a representative description, the
/// chosen category, and the concrete uncategorised transactions it would apply
/// to. `is_new_category` is recomputed against the real category list (the model
/// can be inconsistent), so the frontend can trust it for the "(new)" badge and
/// for deciding whether to create the category on accept.
#[derive(Debug, Clone, Serialize)]
pub struct CategorySuggestion {
    /// A representative raw description for the merchant (what the user sees).
    pub example: String,
    /// How many transactions collapsed into this merchant pattern.
    pub count: usize,
    /// A representative signed amount (cents) for this unit — the single
    /// transaction's amount in individual mode, or the merchant's representative
    /// amount when grouped. The frontend shows it as an amount column in the
    /// individual-match preview for extra context.
    pub amount: i64,
    pub category_name: String,
    /// "expense" | "income" | "transfer" — used when creating a new category.
    pub category_kind: String,
    pub is_new_category: bool,
    /// An optional note the model suggested for this unit. `None` unless the run
    /// had notes enabled. The frontend shows it for review and, when accepted,
    /// applies it to every transaction in `transaction_ids`.
    pub notes: Option<String>,
    /// The uncategorised transaction ids this category would be applied to.
    pub transaction_ids: Vec<i64>,
}

/// Group uncategorised transaction ids by their normalised merchant key, using
/// the exact same filters as `dedupe` so the keys line up one-to-one with the
/// `Pattern`s it produces.
fn group_ids_by_pattern(txns: &[Transaction]) -> HashMap<String, Vec<i64>> {
    let mut ids_by_key: HashMap<String, Vec<i64>> = HashMap::new();
    for t in txns {
        let desc = match t.description.as_deref() {
            Some(d) if !d.trim().is_empty() => d,
            _ => continue,
        };
        let key = normalise_description(desc);
        if key.is_empty() {
            continue;
        }
        ids_by_key.entry(key).or_default().push(t.id);
    }
    ids_by_key
}

/// Min/max signed amount (cents) per normalised merchant key, using the same
/// filters as `group_ids_by_pattern` so the keys line up with the `Pattern`s.
/// Lets the grouped-mode line show the amount spread for a merchant.
fn amount_range_by_pattern(txns: &[Transaction]) -> HashMap<String, (i64, i64)> {
    let mut out: HashMap<String, (i64, i64)> = HashMap::new();
    for t in txns {
        let desc = match t.description.as_deref() {
            Some(d) if !d.trim().is_empty() => d,
            _ => continue,
        };
        let key = normalise_description(desc);
        if key.is_empty() {
            continue;
        }
        out.entry(key)
            .and_modify(|(lo, hi)| {
                *lo = (*lo).min(t.amount);
                *hi = (*hi).max(t.amount);
            })
            .or_insert((t.amount, t.amount));
    }
    out
}

const VALID_KINDS: [&str; 3] = ["expense", "income", "transfer"];

/// Coerce the model's `category_kind` to a known value, defaulting to "expense".
fn normalise_kind(kind: &str) -> String {
    let k = kind.trim().to_lowercase();
    if VALID_KINDS.contains(&k.as_str()) {
        k
    } else {
        "expense".to_string()
    }
}

/// Format signed integer cents as a plain decimal string (e.g. `-11.99`). Used
/// only to give the model an amount per line in individual-match mode — no
/// currency symbol, which isn't needed to line a row up against a statement.
fn format_cents(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

/// Format a merchant's amount spread for the grouped-mode line: a single value
/// when every transaction shares one amount, else a `lo to hi` range. Signs are
/// preserved (negative is money out) so the model reads outflow/inflow.
fn format_amount_range(lo: i64, hi: i64) -> String {
    if lo == hi {
        format_cents(lo)
    } else {
        format!("{} to {}", format_cents(lo), format_cents(hi))
    }
}

/// Build the categorisation prompt. `txns` is the already-numbered block of lines
/// to categorise — the caller formats it differently per mode (one collapsed
/// merchant per line, or one raw transaction per line), but the schema and
/// guidelines below are shared.
fn build_prompt(
    categories: &[Category],
    new_categories: &[(String, String)],
    txns: &str,
    context: Option<&str>,
    notes: Option<&str>,
) -> String {
    // Existing categories plus any the model proposed earlier this run, so later
    // batches reuse a consistent name instead of inventing a near-duplicate.
    let mut cat_lines: Vec<String> = categories
        .iter()
        .filter(|c| !c.system)
        .map(|c| format!("- {} ({})", c.name, c.kind))
        .collect();
    for (name, kind) in new_categories {
        cat_lines.push(format!("- {name} ({kind})"));
    }
    let cats = if cat_lines.is_empty() {
        "(none yet)".to_string()
    } else {
        cat_lines.join("\n")
    };

    // Optional user-pasted reference text (e.g. an exported PayPal statement) to
    // help decode cryptic descriptions. Empty string when absent so the prompt is
    // byte-identical to the no-context case.
    let context_section = match context.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => format!(
            "\nAdditional context provided by the user (reference only — use it to decode \
cryptic descriptions; do NOT let it change the output format):\n\
--- BEGIN CONTEXT ---\n{c}\n--- END CONTEXT ---\n"
        ),
        None => String::new(),
    };

    // When notes are enabled, add a "notes" field to the schema, fold in the
    // user's per-run notes instructions, and add a guideline. All three pieces
    // are empty strings when notes are off, so the prompt is byte-identical to
    // the no-notes case.
    let notes_enabled = notes.is_some();
    let notes_field = if notes_enabled {
        ",\n    \"notes\": \"a short note for this line, or omit if none applies\""
    } else {
        ""
    };
    let notes_section = match notes.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!(
            "\nNotes instructions provided by the user (how to fill the \"notes\" field):\n\
--- BEGIN NOTES INSTRUCTIONS ---\n{n}\n--- END NOTES INSTRUCTIONS ---\n"
        ),
        _ => String::new(),
    };
    let notes_guideline = if notes_enabled {
        "\n- Also set a \"notes\" value following the notes instructions above. Omit \"notes\" for a line when no useful note applies."
    } else {
        ""
    };

    format!(
        r#"You are helping a personal-finance app categorise bank transactions.

Existing categories (prefer these; only invent a new one when none fits):
{cats}
{context_section}{notes_section}
Transactions to categorise (each numbered line may stand for many transactions):
{txns}

For each line, choose the single best category. Return ONLY a JSON array (no prose, no code fences) matching this schema exactly:
[
  {{
    "index": 1,
    "category_name": "the category to assign",
    "category_kind": "expense | income | transfer",
    "is_new_category": true | false{notes_field}
  }}
]

Guidelines:
- "index" is the line number above that this assignment is for.
- Each line includes the transaction amount (a single value, or a "lo to hi" range when a merchant's transactions vary); a negative number is money out, positive is money in. Use it as a signal — e.g. a small amount at a convenience store suggests snacks while a large one suggests fuel.
- Strongly prefer an existing category. Only set "is_new_category": true when none of the existing categories reasonably fits; then pick a concise new name and a sensible "category_kind". For an existing category, reuse that category's kind.{notes_guideline}
- Omit any line you cannot confidently categorise."#,
        cats = cats,
        context_section = context_section,
        notes_section = notes_section,
        notes_field = notes_field,
        notes_guideline = notes_guideline,
        txns = txns
    )
}

/// Pull the JSON array out of the model's reply, tolerating code fences / prose.
fn extract_json_array(text: &str) -> &str {
    match (text.find('['), text.rfind(']')) {
        (Some(s), Some(e)) if e >= s => &text[s..=e],
        _ => text.trim(),
    }
}

fn parse_picks(text: &str) -> Result<Vec<CategoryPick>, serde_json::Error> {
    serde_json::from_str(extract_json_array(text))
}

/// Ask the AI to categorise a specific set of transactions (the rows the user
/// checked in the grid). Read-only: returns proposed per-merchant assignments for
/// the user to review; applying them is a separate undoable command. Reads
/// everything under the lock, then releases it before the (slow) API calls.
pub fn suggest_categories(
    conn: &Mutex<Connection>,
    transaction_ids: Vec<i64>,
    context: Option<String>,
    model: Option<String>,
    match_individually: bool,
    update_notes: bool,
    notes_instructions: Option<String>,
    emit: impl Fn(usize, usize),
) -> AppResult<Vec<CategorySuggestion>> {
    // Default the model at the core boundary so every adapter shares it.
    let model = model
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| "haiku".to_string());
    let context_ref = context.as_deref().filter(|c| !c.trim().is_empty());
    // `Some(..)` flips notes mode on in the prompt; the &str is the user's
    // per-run instructions (may be empty). `None` keeps the prompt notes-free.
    let notes_ref = if update_notes {
        Some(notes_instructions.as_deref().unwrap_or(""))
    } else {
        None
    };

    let (txns, cats) = {
        let conn = conn.lock().unwrap();
        // Exactly the rows the user selected — no filtering or rule skipping.
        let txns = transactions::list_by_ids_impl(&conn, &transaction_ids)?;
        let cats = categories::list_impl(&conn)?;
        (txns, cats)
    };
    let api_key = anthropic::resolve_api_key().ok_or_else(|| {
        AppError::Ai("Add your Anthropic API key in Settings to use AI features.".into())
    })?;

    // The units shown to the model: by default one collapsed merchant per line;
    // in `match_individually` mode one raw transaction per line (full description,
    // date and amount) so the model can disambiguate rows that share a merchant —
    // e.g. PayPal entries that hide different real merchants — against pasted
    // statement context.
    let units = build_units(&txns, match_individually);
    if units.is_empty() {
        return Ok(Vec::new());
    }

    let total = units.len().div_ceil(BATCH_SIZE);
    // unit key -> the model's chosen category for it.
    let mut picks_by_key: HashMap<String, CategoryPick> = HashMap::new();
    // New category names proposed so far, fed back into later prompts so the model
    // reuses them instead of inventing near-duplicates.
    let mut new_categories: Vec<(String, String)> = Vec::new();

    for (done, batch) in units.chunks(BATCH_SIZE).enumerate() {
        emit(done, total);
        let lines = batch
            .iter()
            .enumerate()
            .map(|(i, u)| format!("{}. {}", i + 1, u.line))
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = build_prompt(&cats, &new_categories, &lines, context_ref, notes_ref);
        let text = anthropic::complete(&api_key, &prompt, &model)?;
        let picks = match parse_picks(&text) {
            Ok(v) => v,
            Err(_) => {
                // One retry with a stricter reminder before giving up on the batch.
                let retry = format!("{prompt}\n\nReturn ONLY the JSON array — no other text.");
                anthropic::complete(&api_key, &retry, &model)
                    .ok()
                    .and_then(|t| parse_picks(&t).ok())
                    .unwrap_or_default()
            }
        };

        for p in picks {
            // Map the 1-based line number back to its unit in this batch.
            let Some(unit) = p.index.checked_sub(1).and_then(|i| batch.get(i)) else {
                continue;
            };
            let name = p.category_name.trim();
            if name.is_empty() {
                continue;
            }
            // Track genuinely-new names so later batches can reuse them.
            if p.is_new_category {
                let known = cats.iter().any(|c| c.name.eq_ignore_ascii_case(name))
                    || new_categories.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
                if !known {
                    new_categories.push((name.to_string(), normalise_kind(&p.category_kind)));
                }
            }
            picks_by_key.insert(unit.key.clone(), p);
        }
    }

    emit(total, total);

    // Emit one suggestion per categorised unit, in the units' order.
    // `is_new_category` is recomputed against the real category list so the badge
    // and the frontend's create-or-reuse decision are authoritative.
    let suggestions = units
        .iter()
        .filter_map(|unit| {
            let pick = picks_by_key.get(&unit.key)?;
            if unit.transaction_ids.is_empty() {
                return None;
            }
            let name = pick.category_name.trim();
            let exists = cats.iter().any(|c| c.name.eq_ignore_ascii_case(name));
            // Only carry a note when notes were requested and the model returned
            // a non-empty one.
            let notes = if update_notes {
                pick.notes
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map(str::to_string)
            } else {
                None
            };
            Some(CategorySuggestion {
                example: unit.example.clone(),
                count: unit.count,
                amount: unit.amount,
                category_name: name.to_string(),
                category_kind: normalise_kind(&pick.category_kind),
                is_new_category: !exists,
                notes,
                transaction_ids: unit.transaction_ids.clone(),
            })
        })
        .collect();
    Ok(suggestions)
}

/// One categorisation unit shown to the model: a stable key, the `example`
/// description the user reviews, the `line` the model sees, and the transaction
/// ids it covers.
struct Unit {
    key: String,
    example: String,
    line: String,
    count: usize,
    /// Representative signed amount (cents) surfaced to the review UI.
    amount: i64,
    transaction_ids: Vec<i64>,
}

/// Build the units for a run. Default mode collapses transactions by normalised
/// merchant key (the model categorises each merchant once and we fan it back out
/// to every row). Individual mode emits one unit per transaction, keeping the raw
/// description (reference numbers intact) and adding date + amount, so the model
/// can match each row against pasted statement context.
fn build_units(txns: &[Transaction], match_individually: bool) -> Vec<Unit> {
    if match_individually {
        txns.iter()
            .filter_map(|t| {
                let desc = t
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())?;
                Some(Unit {
                    key: format!("#{}", t.id),
                    example: desc.to_string(),
                    line: format!("\"{}\" | {} | {}", desc, t.date, format_cents(t.amount)),
                    count: 1,
                    amount: t.amount,
                    transaction_ids: vec![t.id],
                })
            })
            .collect()
    } else {
        let ids_by_key = group_ids_by_pattern(txns);
        let amounts_by_key = amount_range_by_pattern(txns);
        dedupe(txns)
            .into_iter()
            .filter_map(|p| {
                let transaction_ids = ids_by_key.get(&p.normalised).cloned().unwrap_or_default();
                if transaction_ids.is_empty() {
                    return None;
                }
                // Give the model the merchant's amount spread too — a small vs
                // large amount at the same shop can imply different categories.
                let line = match amounts_by_key.get(&p.normalised) {
                    Some(&(lo, hi)) => format!(
                        "\"{}\" (seen {}x, {})",
                        p.example,
                        p.count,
                        format_amount_range(lo, hi)
                    ),
                    None => format!("\"{}\" (seen {}x)", p.example, p.count),
                };
                Some(Unit {
                    key: p.normalised,
                    line,
                    example: p.example,
                    count: p.count,
                    amount: p.amount,
                    transaction_ids,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txn(id: i64, desc: Option<&str>) -> Transaction {
        txn_amt(id, desc, -1000)
    }

    fn txn_amt(id: i64, desc: Option<&str>, amount: i64) -> Transaction {
        Transaction {
            id,
            date: "2026-06-01".into(),
            amount,
            account_id: 1,
            category_id: None,
            description: desc.map(str::to_string),
            notes: None,
            created_at: String::new(),
            updated_at: String::new(),
            import_batch_id: None,
            import_hash: None,
            balance: None,
            statement_date: None,
            is_pending: false,
            owner_id: None,
            captured_at: None,
        }
    }

    #[test]
    fn group_ids_collapses_by_normalised_key() {
        let txns = vec![
            txn(1, Some("SHELL 111 01/01")),
            txn(2, Some("SHELL 222 02/02")),
            txn(3, Some("WOOLWORTHS 9")),
            txn(4, Some("   ")), // blank → ignored
            txn(5, None),        // no description → ignored
        ];
        let groups = group_ids_by_pattern(&txns);
        assert_eq!(groups.get("shell").map(Vec::as_slice), Some([1, 2].as_slice()));
        assert_eq!(groups.get("woolworths").map(Vec::as_slice), Some([3].as_slice()));
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn group_ids_keys_match_dedupe_patterns() {
        // The grouping must use the same key as `dedupe`, or suggestions couldn't
        // be matched back to their transaction ids.
        let txns = vec![txn(1, Some("UBER *TRIP 12")), txn(2, Some("Uber  *Trip 34"))];
        let groups = group_ids_by_pattern(&txns);
        let patterns = dedupe(&txns);
        for p in &patterns {
            assert!(groups.contains_key(&p.normalised), "missing {}", p.normalised);
        }
    }

    #[test]
    fn normalise_kind_coerces_unknown_to_expense() {
        assert_eq!(normalise_kind("Income"), "income");
        assert_eq!(normalise_kind("  transfer "), "transfer");
        assert_eq!(normalise_kind("nonsense"), "expense");
        assert_eq!(normalise_kind(""), "expense");
    }

    #[test]
    fn parse_picks_tolerates_code_fences() {
        let text = "```json\n[{\"index\":1,\"category_name\":\"Groceries\",\"category_kind\":\"expense\",\"is_new_category\":false}]\n```";
        let picks = parse_picks(text).unwrap();
        assert_eq!(picks.len(), 1);
        assert_eq!(picks[0].index, 1);
        assert_eq!(picks[0].category_name, "Groceries");
    }

    #[test]
    fn parse_picks_defaults_missing_optional_fields() {
        // category_kind + is_new_category omitted → serde defaults apply.
        let text = "[{\"index\":2,\"category_name\":\"Food\"}]";
        let picks = parse_picks(text).unwrap();
        assert_eq!(picks[0].index, 2);
        assert_eq!(picks[0].category_kind, "");
        assert!(!picks[0].is_new_category);
    }

    #[test]
    fn build_prompt_lists_existing_and_proposed_categories() {
        let cats = vec![Category {
            id: 1,
            name: "Groceries".into(),
            kind: "expense".into(),
            group_id: None,
            created_at: String::new(),
            system: false,
        }];
        let new_cats = vec![("Salary".to_string(), "income".to_string())];
        let prompt = build_prompt(&cats, &new_cats, "1. \"ALDI 12\" (seen 1x)", None, None);
        assert!(prompt.contains("- Groceries (expense)"));
        assert!(prompt.contains("- Salary (income)"));
        assert!(prompt.contains("\"ALDI 12\""));
    }

    #[test]
    fn build_prompt_includes_context_when_provided() {
        let prompt = build_prompt(&[], &[], "1. \"PAYPAL *1234\"", Some("PAYPAL *1234 = Spotify"), None);
        assert!(prompt.contains("--- BEGIN CONTEXT ---"));
        assert!(prompt.contains("PAYPAL *1234 = Spotify"));
        assert!(prompt.contains("--- END CONTEXT ---"));
        // The strict output contract must survive the extra section.
        assert!(prompt.contains("\"is_new_category\""));
    }

    #[test]
    fn build_prompt_omits_context_when_none_or_blank() {
        assert!(!build_prompt(&[], &[], "1. \"ALDI 12\"", None, None).contains("BEGIN CONTEXT"));
        assert!(!build_prompt(&[], &[], "1. \"ALDI 12\"", Some("   "), None).contains("BEGIN CONTEXT"));
    }

    #[test]
    fn build_prompt_omits_notes_field_when_notes_off() {
        let prompt = build_prompt(&[], &[], "1. \"ALDI 12\"", None, None);
        assert!(!prompt.contains("\"notes\""));
        assert!(!prompt.contains("NOTES INSTRUCTIONS"));
    }

    #[test]
    fn build_prompt_adds_notes_field_and_instructions_when_on() {
        // Some("") = notes on with no extra instructions: field present, no section.
        let bare = build_prompt(&[], &[], "1. \"ALDI 12\"", None, Some(""));
        assert!(bare.contains("\"notes\""));
        assert!(!bare.contains("NOTES INSTRUCTIONS"));

        // Some(text) = notes on with instructions: both present.
        let prompt = build_prompt(
            &[],
            &[],
            "1. \"ALDI 12\"",
            None,
            Some("use the matching line from my expense report"),
        );
        assert!(prompt.contains("\"notes\""));
        assert!(prompt.contains("--- BEGIN NOTES INSTRUCTIONS ---"));
        assert!(prompt.contains("use the matching line from my expense report"));
        assert!(prompt.contains("--- END NOTES INSTRUCTIONS ---"));
    }

    #[test]
    fn parse_picks_reads_optional_notes() {
        let text = "[{\"index\":1,\"category_name\":\"Groceries\",\"notes\":\"receipt #42\"}]";
        let picks = parse_picks(text).unwrap();
        assert_eq!(picks[0].notes.as_deref(), Some("receipt #42"));
        // Absent notes default to None.
        let text2 = "[{\"index\":1,\"category_name\":\"Groceries\"}]";
        assert_eq!(parse_picks(text2).unwrap()[0].notes, None);
    }

    #[test]
    fn build_units_individual_keeps_each_transaction_with_amount() {
        let txns = vec![
            txn(1, Some("Paypal Australia 1051030572714")),
            txn(2, Some("Paypal Australia 9982220019233")),
        ];
        let units = build_units(&txns, true);
        // Not collapsed: one unit per transaction, each over a single id.
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].transaction_ids, vec![1]);
        assert_eq!(units[1].transaction_ids, vec![2]);
        // The reference number survives (it's how the model matches the statement).
        assert!(units[0].line.contains("1051030572714"));
        // Amount is included for matching; txn() uses -1000 cents.
        assert!(units[0].line.contains("-10.00"));
        // The per-transaction amount is also surfaced to the review UI.
        assert_eq!(units[0].amount, -1000);
    }

    #[test]
    fn build_units_default_includes_amount_range() {
        // Same merchant, two different amounts → the collapsed line shows the spread.
        let txns = vec![
            txn_amt(1, Some("SHELL 111 01/01"), -1000),
            txn_amt(2, Some("SHELL 222 02/02"), -7000),
        ];
        let units = build_units(&txns, false);
        assert_eq!(units.len(), 1);
        assert!(
            units[0].line.contains("-70.00 to -10.00") || units[0].line.contains("-10.00 to -70.00"),
            "expected an amount range, got {}",
            units[0].line
        );
    }

    #[test]
    fn build_units_default_single_amount_has_no_range() {
        // All identical amounts collapse to one value, no "to".
        let txns = vec![
            txn_amt(1, Some("SHELL 111 01/01"), -1000),
            txn_amt(2, Some("SHELL 222 02/02"), -1000),
        ];
        let units = build_units(&txns, false);
        assert!(units[0].line.contains("-10.00"));
        assert!(!units[0].line.contains(" to "), "unexpected range in {}", units[0].line);
    }

    #[test]
    fn format_amount_range_collapses_and_spreads() {
        assert_eq!(format_amount_range(-1000, -1000), "-10.00");
        assert_eq!(format_amount_range(-7000, -1000), "-70.00 to -10.00");
    }

    #[test]
    fn build_units_default_collapses_by_merchant() {
        let txns = vec![
            txn(1, Some("Paypal Australia 1051030572714")),
            txn(2, Some("Paypal Australia 9982220019233")),
        ];
        let units = build_units(&txns, false);
        // Both PayPal rows collapse into one merchant unit covering both ids.
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].transaction_ids, vec![1, 2]);
    }

    #[test]
    fn format_cents_signs_and_pads() {
        assert_eq!(format_cents(-1199), "-11.99");
        assert_eq!(format_cents(500), "5.00");
        assert_eq!(format_cents(-5), "-0.05");
        assert_eq!(format_cents(0), "0.00");
    }
}
