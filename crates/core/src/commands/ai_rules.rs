//! AI-assisted rule generation. Hands the (deduped) descriptions of a filtered
//! set of transactions to the Anthropic API (see [`crate::commands::anthropic`])
//! and turns the model's suggestions into proposed categorisation rules for the
//! user to review.
//!
//! This module only *proposes*. Accepting a suggestion creates real categories
//! and rules through the existing undoable commands (`create_category` /
//! `create_rule`) from the frontend, so nothing here writes to the ledger.

use std::sync::Mutex;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::commands::transactions;
use crate::commands::{anthropic, categories, categorize};
use crate::error::{AppError, AppResult};
use crate::models::{Category, Transaction};
use crate::rules_tree::{BoolOp, CompareOp, RuleNode, TargetField};

/// Unique normalised patterns per AI request. After dedup the count is usually
/// small enough to fit one call; Haiku handles 150 short descriptions easily, so
/// a larger batch keeps most runs single-shot and makes cross-batch overlap rare.
const BATCH_SIZE: usize = 150;

/// Whether AI features are usable — i.e. an Anthropic API key is configured.
/// Field names are kept stable across the wire/UI: `installed` now means "an API
/// key is present", and `version` is unused (always `None`).
#[derive(Debug, Clone, Serialize)]
pub struct ClaudeStatus {
    pub installed: bool,
    pub version: Option<String>,
}

/// A read-only preview of what a generation run would feed to the AI.
#[derive(Debug, Clone, Serialize)]
pub struct GenerationPreview {
    /// Total transactions that would be processed (after all filtering).
    pub total: usize,
    /// The most recent handful, for display.
    pub sample: Vec<Transaction>,
}

/// A deduped, normalised description pattern standing in for many transactions.
#[derive(Debug, Clone, Serialize)]
pub struct Pattern {
    /// The normalised key used for grouping (dates/reference numbers stripped).
    pub normalised: String,
    /// A representative raw description (what the model actually sees).
    pub example: String,
    /// A representative signed amount (cents) for the example, so rules with
    /// outflow/inflow conditions can be matched against the pattern when
    /// filtering between batches.
    pub amount: i64,
    /// How many transactions collapsed into this pattern.
    pub count: usize,
}

/// One condition in a flat (non-recursive) AI suggestion. Field/op values match
/// the `TargetField`/`CompareOp` snake_case wire format so conversion to a
/// `RuleNode` is a direct map.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlatCondition {
    pub field: TargetField,
    pub op: CompareOp,
    pub value: String,
}

/// A single rule the model proposes. Flat by design: Anthropic structured outputs
/// (and our `RuleNode`) are recursive, so the model emits this shape and we expand
/// it into one `RuleNode::Group` of `Comparison`s.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlatSuggestion {
    pub name: String,
    pub category_name: String,
    pub category_kind: String,
    #[serde(default = "default_and")]
    pub match_mode: BoolOp,
    pub conditions: Vec<FlatCondition>,
    #[serde(default)]
    pub is_new_category: bool,
}

fn default_and() -> BoolOp {
    BoolOp::And
}

// --- description normalisation & dedup --------------------------------------

/// Normalise a description for grouping: lowercase, collapse whitespace, and drop
/// tokens that are mostly digits (reference numbers, embedded dates, card/store
/// numbers) so `SHELL 1234 04/06` and `SHELL 5678 11/06` both become `shell`.
/// Falls back to the lowercased original if every token looked numeric, so we
/// never collapse unrelated rows into one empty key.
pub fn normalise_description(raw: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for token in raw.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| !c.is_alphanumeric());
        if trimmed.is_empty() {
            continue;
        }
        let digits = trimmed.chars().filter(|c| c.is_ascii_digit()).count();
        let alphas = trimmed.chars().filter(|c| c.is_alphabetic()).count();
        // Mostly-digit tokens are references/dates/amounts, not the merchant name.
        if digits > 0 && digits >= alphas {
            continue;
        }
        out.push(trimmed.to_lowercase());
    }
    let joined = out.join(" ");
    if joined.is_empty() {
        raw.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    } else {
        joined
    }
}

/// Whether a transaction should be fed to the AI: it has a usable description,
/// isn't already covered by an enabled rule, and — when `uncategorized_only` —
/// has no category yet. Reuses `categorize::eval` so "covered" means exactly what
/// the rule engine would do.
fn is_processable(t: &Transaction, rules: &[(i64, RuleNode)], uncategorized_only: bool) -> bool {
    if uncategorized_only && t.category_id.is_some() {
        return false;
    }
    let desc = match t.description.as_deref() {
        Some(d) if !d.trim().is_empty() => d,
        _ => return false,
    };
    !rules
        .iter()
        .any(|(_, tree)| categorize::eval(tree, Some(desc), t.amount))
}

/// Collapse transactions into unique, alphabetically-sorted description patterns
/// (with a representative example and an occurrence count) so recurring merchants
/// are sent to the model once.
pub fn dedupe(txns: &[Transaction]) -> Vec<Pattern> {
    use std::collections::HashMap;
    // normalised key -> (example description, example amount, count)
    let mut map: HashMap<String, (String, i64, usize)> = HashMap::new();
    for t in txns {
        let desc = match t.description.as_deref() {
            Some(d) if !d.trim().is_empty() => d,
            _ => continue,
        };
        let key = normalise_description(desc);
        if key.is_empty() {
            continue;
        }
        map.entry(key)
            .and_modify(|e| e.2 += 1)
            .or_insert_with(|| (desc.to_string(), t.amount, 1));
    }
    let mut patterns: Vec<Pattern> = map
        .into_iter()
        .map(|(normalised, (example, amount, count))| Pattern {
            normalised,
            example,
            amount,
            count,
        })
        .collect();
    patterns.sort_by(|a, b| a.normalised.cmp(&b.normalised));
    patterns
}

/// How many transactions a generated rule would actually catch across the
/// analysed set: sum the occurrence `count` of every pattern whose representative
/// the rule matches. Measured on the final rule (not on any single pre-AI
/// pattern) so a recurring merchant the normaliser split into several `count: 1`
/// patterns — e.g. `UBER *TRIP` and `UBER* EATS` under one `contains "uber"`
/// rule — still totals its real frequency. Used to drop one-off suggestions.
fn rule_coverage(tree: &RuleNode, patterns: &[Pattern]) -> usize {
    patterns
        .iter()
        .filter(|p| categorize::eval(tree, Some(p.example.as_str()), p.amount))
        .map(|p| p.count)
        .sum()
}

// --- flat suggestion -> RuleNode --------------------------------------------

/// Expand a flat suggestion into one `RuleNode::Group` of `Comparison`s and run
/// the existing structural validation. Invalid suggestions are rejected.
pub fn to_rule_node(s: &FlatSuggestion) -> Result<RuleNode, String> {
    if s.conditions.is_empty() {
        return Err("suggestion has no conditions".into());
    }
    let children = s
        .conditions
        .iter()
        .map(|c| RuleNode::Comparison {
            field: c.field,
            op: c.op,
            value: c.value.trim().to_string(),
        })
        .collect();
    let node = RuleNode::Group {
        operator: s.match_mode,
        children,
    };
    node.validate()?;
    Ok(node)
}

/// Pull the JSON array out of the model's reply, tolerating code fences / prose.
fn extract_json_array(text: &str) -> &str {
    match (text.find('['), text.rfind(']')) {
        (Some(s), Some(e)) if e >= s => &text[s..=e],
        _ => text.trim(),
    }
}

fn parse_suggestions(text: &str) -> Result<Vec<FlatSuggestion>, serde_json::Error> {
    serde_json::from_str(extract_json_array(text))
}

fn build_prompt(
    categories: &[Category],
    new_categories: &[(String, String)],
    patterns: &[Pattern],
) -> String {
    // Existing categories plus any the AI proposed earlier in this run, so later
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
    let txns = patterns
        .iter()
        .enumerate()
        .map(|(i, p)| format!("{}. \"{}\" (seen {}x)", i + 1, p.example, p.count))
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        r#"You are helping a personal-finance app categorise bank transactions by writing matching rules.

Existing categories (prefer these; only invent a new one when none fits):
{cats}

Transaction descriptions to categorise (each line may stand for many transactions):
{txns}

For each distinct merchant/payee, propose one categorisation rule. Return ONLY a JSON array (no prose, no code fences) matching this schema exactly:
[
  {{
    "name": "short human label, e.g. Groceries — Woolworths",
    "category_name": "the category to assign",
    "category_kind": "expense | income | transfer",
    "match_mode": "and | or",
    "conditions": [
      {{ "field": "description | outflow | inflow", "op": "contains | starts_with | ends_with | equals | gt | gte | lt | lte", "value": "text, or a whole number of cents for outflow/inflow" }}
    ],
    "is_new_category": true | false
  }}
]

Guidelines:
- Prefer a single description/"contains" condition on the distinctive part of the merchant name. Matching is case-insensitive.
- Group descriptions that share a stem under one rule.
- Set "is_new_category": true only when "category_name" is NOT in the existing list, and choose a sensible "category_kind". For an existing category, use that category's kind.
- Only use outflow/inflow conditions when the amount is genuinely part of the rule; their "value" must be an integer number of cents (e.g. 2000 for $20.00).
- Omit any description you cannot confidently categorise."#,
        cats = cats,
        txns = txns
    )
}

/// The transactions a generation run would process, newest first. Shared by the
/// preview and the generate command so the count the user sees matches what runs.
/// Also feeds the AI categorisation flow (`ai_categorize`), which always passes
/// `uncategorized_only = true`.
pub(crate) fn select_for_generation(
    conn: &rusqlite::Connection,
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    search: Option<String>,
    uncategorized_only: bool,
) -> AppResult<Vec<Transaction>> {
    let rules = categorize::load_active_rules(conn)?;
    let mut txns =
        transactions::list_impl(conn, account_id, from, to, None, None, search, None, None, false)?;
    txns.retain(|t| is_processable(t, &rules, uncategorized_only));
    Ok(txns)
}

// --- commands ---------------------------------------------------------------

// `(async)` runs these on a worker thread instead of the main/UI thread — the
// API call can take a while, and a sync command would block the webview (freeze
// the UI) until it returns.

/// Whether AI features can run: an Anthropic API key is configured (env or the
/// `settings` table). Cheap and offline — it doesn't call the API.
pub fn check_claude_status(_conn: &Mutex<Connection>) -> AppResult<ClaudeStatus> {
    Ok(ClaudeStatus {
        installed: anthropic::resolve_api_key().is_some(),
        version: None,
    })
}

/// Read-only preview: how many transactions a run would process, plus a sample.
pub fn preview_rule_generation(
    conn: &Mutex<Connection>,
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    search: Option<String>,
    uncategorized_only: bool,
) -> AppResult<GenerationPreview> {
    let conn = conn.lock().unwrap();
    let txns = select_for_generation(&conn, account_id, from, to, search, uncategorized_only)?;
    let total = txns.len();
    let sample = txns.into_iter().take(10).collect();
    Ok(GenerationPreview { total, sample })
}

/// Read-only: never writes to the ledger. Reads the filtered transactions under
/// the lock, drops it, then calls the CLI in batches. Accepting suggestions
/// happens on the frontend via the existing undoable create commands.
pub fn generate_rule_suggestions(
    conn: &Mutex<Connection>,
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    search: Option<String>,
    uncategorized_only: bool,
    min_matches: Option<usize>,
    emit: impl Fn(usize, usize),
) -> AppResult<Vec<FlatSuggestion>> {
    // A suggested rule must catch at least this many transactions to survive,
    // which filters out one-offs. Defaults to 2; 1 keeps everything.
    let min_matches = min_matches.unwrap_or(2).max(1);
    // Read everything we need under the lock, then release it before any I/O —
    // never hold the SQLite mutex across the API call.
    let (patterns, cats) = {
        let conn = conn.lock().unwrap();
        let txns =
            select_for_generation(&conn, account_id, from, to, search, uncategorized_only)?;
        let cats = categories::list_impl(&conn)?;
        (dedupe(&txns), cats)
    };

    if patterns.is_empty() {
        return Ok(Vec::new());
    }
    let api_key = anthropic::resolve_api_key().ok_or_else(|| {
        AppError::Ai("Add your Anthropic API key in Settings to use AI features.".into())
    })?;

    // Keep the full pattern set (with occurrence counts) to measure each
    // generated rule's coverage after the run — the loop below drains
    // `remaining`, so we couldn't recover it otherwise.
    let all_patterns = patterns.clone();
    // Upper bound — between-batch filtering can finish in fewer batches.
    let total = patterns.len().div_ceil(BATCH_SIZE);
    let mut remaining = patterns;
    let mut suggestions: Vec<FlatSuggestion> = Vec::new();
    // Rules generated so far this run, used to suppress duplicates in later
    // batches; and the new category names proposed so far, fed back into the
    // prompt so the model reuses them instead of inventing near-duplicates.
    let mut generated_rules: Vec<RuleNode> = Vec::new();
    let mut new_categories: Vec<(String, String)> = Vec::new();
    let mut done = 0;

    while !remaining.is_empty() {
        emit(done, total);
        let take = remaining.len().min(BATCH_SIZE);
        let batch: Vec<Pattern> = remaining.drain(..take).collect();

        let prompt = build_prompt(&cats, &new_categories, &batch);
        let text = anthropic::complete(&api_key, &prompt, "haiku")?;
        let parsed = match parse_suggestions(&text) {
            Ok(v) => v,
            Err(_) => {
                // One retry with a stricter reminder before giving up on the batch.
                let retry = format!("{prompt}\n\nReturn ONLY the JSON array — no other text.");
                anthropic::complete(&api_key, &retry, "haiku")
                    .ok()
                    .and_then(|t| parse_suggestions(&t).ok())
                    .unwrap_or_default()
            }
        };

        for s in parsed {
            // Drop anything that doesn't convert to a valid rule tree.
            let Ok(tree) = to_rule_node(&s) else {
                continue;
            };
            if s.is_new_category {
                let name = s.category_name.trim();
                let known = cats.iter().any(|c| c.name.eq_ignore_ascii_case(name))
                    || new_categories.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
                if !name.is_empty() && !known {
                    new_categories.push((name.to_string(), s.category_kind.clone()));
                }
            }
            generated_rules.push(tree);
            suggestions.push(s);
        }

        // Don't ask the AI again for anything a rule we just generated already
        // covers — drop those patterns before the next batch (same idea as
        // skipping transactions an existing rule matches).
        remaining.retain(|p| {
            !generated_rules
                .iter()
                .any(|tree| categorize::eval(tree, Some(p.example.as_str()), p.amount))
        });

        done += 1;
    }

    emit(total, total);

    // Drop one-offs: keep only rules that match at least `min_matches`
    // transactions across the analysed set. `generated_rules[i]` is the rule
    // tree for `suggestions[i]` (pushed together in the loop above), so zipping
    // pairs each suggestion with its tree.
    let suggestions = suggestions
        .into_iter()
        .zip(generated_rules)
        .filter(|(_, tree)| rule_coverage(tree, &all_patterns) >= min_matches)
        .map(|(s, _)| s)
        .collect();
    Ok(suggestions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txn(desc: &str, amount: i64) -> Transaction {
        Transaction {
            id: 0,
            date: "2026-06-01".into(),
            amount,
            account_id: 1,
            category_id: None,
            description: Some(desc.into()),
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
    fn normalise_strips_numbers_and_dates() {
        assert_eq!(normalise_description("SHELL 1234 04/06"), "shell");
        assert_eq!(normalise_description("WOOLWORTHS 5678"), "woolworths");
        assert_eq!(normalise_description("  Uber   *Trip "), "uber trip");
    }

    #[test]
    fn normalise_keeps_mostly_alpha_tokens_that_contain_a_digit() {
        assert_eq!(normalise_description("7-Eleven Fuel"), "7-eleven fuel");
    }

    #[test]
    fn normalise_falls_back_when_all_numeric() {
        assert_eq!(normalise_description("1234 5678"), "1234 5678");
    }

    #[test]
    fn dedupe_collapses_counts_and_sorts() {
        let txns = vec![
            txn("SHELL 111 01/01", -5000),
            txn("SHELL 222 02/02", -4000),
            txn("WOOLWORTHS 9", -2000),
        ];
        let pats = dedupe(&txns);
        assert_eq!(pats.len(), 2);
        assert_eq!(pats[0].normalised, "shell"); // alphabetical
        assert_eq!(pats[0].count, 2);
        assert_eq!(pats[1].normalised, "woolworths");
    }

    #[test]
    fn is_processable_filters_correctly() {
        let rule = RuleNode::Comparison {
            field: TargetField::Description,
            op: CompareOp::Contains,
            value: "shell".into(),
        };
        let rules = vec![(1i64, rule)];

        // Covered by an enabled rule → excluded.
        assert!(!is_processable(&txn("SHELL 111", -5000), &rules, true));
        // Uncovered + uncategorised → included.
        assert!(is_processable(&txn("ALDI 1", -2000), &rules, true));

        // Blank description → excluded.
        let mut blank = txn("ALDI", -1);
        blank.description = Some("   ".into());
        assert!(!is_processable(&blank, &rules, true));

        // Already categorised → excluded only when uncategorized_only is set.
        let mut categorised = txn("ALDI 2", -2000);
        categorised.category_id = Some(7);
        assert!(!is_processable(&categorised, &rules, true));
        assert!(is_processable(&categorised, &rules, false));
    }

    #[test]
    fn generated_rule_covers_a_later_patterns_example() {
        // The between-batch filter relies on a generated rule's tree matching a
        // remaining pattern's representative (example description + amount).
        let s = FlatSuggestion {
            name: "McDonald's".into(),
            category_name: "Eating out".into(),
            category_kind: "expense".into(),
            match_mode: BoolOp::And,
            conditions: vec![FlatCondition {
                field: TargetField::Description,
                op: CompareOp::Contains,
                value: "mcdonald".into(),
            }],
            is_new_category: false,
        };
        let tree = to_rule_node(&s).unwrap();

        let covered = Pattern {
            normalised: "mcdonald's restaurant".into(),
            example: "MCDONALD'S RESTAURANT 12".into(),
            amount: -1500,
            count: 1,
        };
        let unrelated = Pattern {
            normalised: "aldi".into(),
            example: "ALDI STORES".into(),
            amount: -8800,
            count: 1,
        };
        assert!(categorize::eval(&tree, Some(covered.example.as_str()), covered.amount));
        assert!(!categorize::eval(
            &tree,
            Some(unrelated.example.as_str()),
            unrelated.amount
        ));
    }

    #[test]
    fn rule_coverage_sums_counts_across_matched_patterns() {
        // The normaliser splits Uber into two `count: 1` patterns, but the AI
        // groups them under one `contains "uber"` rule — coverage should total
        // both occurrences, so a >=2 gate keeps it.
        let uber = FlatSuggestion {
            name: "Uber".into(),
            category_name: "Transport".into(),
            category_kind: "expense".into(),
            match_mode: BoolOp::And,
            conditions: vec![FlatCondition {
                field: TargetField::Description,
                op: CompareOp::Contains,
                value: "uber".into(),
            }],
            is_new_category: false,
        };
        let tree = to_rule_node(&uber).unwrap();
        let patterns = vec![
            Pattern { normalised: "uber trip".into(), example: "UBER *TRIP".into(), amount: -1500, count: 1 },
            Pattern { normalised: "uber eats".into(), example: "UBER* EATS".into(), amount: -3000, count: 1 },
            Pattern { normalised: "aldi".into(), example: "ALDI".into(), amount: -2000, count: 5 },
        ];
        // Two Uber patterns, one occurrence each; the unrelated Aldi pattern is
        // not counted.
        assert_eq!(rule_coverage(&tree, &patterns), 2);

        // A rule that matches nothing in the set has zero coverage (would be
        // dropped by any threshold).
        let absent = FlatSuggestion {
            name: "Woolies".into(),
            category_name: "Groceries".into(),
            category_kind: "expense".into(),
            match_mode: BoolOp::And,
            conditions: vec![FlatCondition {
                field: TargetField::Description,
                op: CompareOp::Contains,
                value: "woolworths".into(),
            }],
            is_new_category: false,
        };
        assert_eq!(rule_coverage(&to_rule_node(&absent).unwrap(), &patterns), 0);
    }

    #[test]
    fn to_rule_node_builds_validated_group() {
        let s = FlatSuggestion {
            name: "Groceries".into(),
            category_name: "Groceries".into(),
            category_kind: "expense".into(),
            match_mode: BoolOp::And,
            conditions: vec![FlatCondition {
                field: TargetField::Description,
                op: CompareOp::Contains,
                value: "aldi".into(),
            }],
            is_new_category: false,
        };
        assert!(matches!(to_rule_node(&s).unwrap(), RuleNode::Group { .. }));
    }

    #[test]
    fn to_rule_node_rejects_empty_and_bad_numeric() {
        let empty = FlatSuggestion {
            name: "x".into(),
            category_name: "C".into(),
            category_kind: "expense".into(),
            match_mode: BoolOp::And,
            conditions: vec![],
            is_new_category: false,
        };
        assert!(to_rule_node(&empty).is_err());

        let bad_amount = FlatSuggestion {
            name: "x".into(),
            category_name: "C".into(),
            category_kind: "expense".into(),
            match_mode: BoolOp::And,
            conditions: vec![FlatCondition {
                field: TargetField::Outflow,
                op: CompareOp::Gt,
                value: "lots".into(),
            }],
            is_new_category: false,
        };
        assert!(to_rule_node(&bad_amount).is_err());
    }

    #[test]
    fn parse_suggestions_tolerates_code_fences() {
        let text = "```json\n[{\"name\":\"A\",\"category_name\":\"Food\",\"category_kind\":\"expense\",\"match_mode\":\"and\",\"conditions\":[{\"field\":\"description\",\"op\":\"contains\",\"value\":\"aldi\"}],\"is_new_category\":false}]\n```";
        let parsed = parse_suggestions(text).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].category_name, "Food");
    }

    #[test]
    fn parse_suggestions_defaults_missing_fields() {
        // match_mode + is_new_category omitted → defaults applied.
        let text = "[{\"name\":\"A\",\"category_name\":\"Food\",\"category_kind\":\"expense\",\"conditions\":[{\"field\":\"description\",\"op\":\"contains\",\"value\":\"aldi\"}]}]";
        let parsed = parse_suggestions(text).unwrap();
        assert_eq!(parsed[0].match_mode, BoolOp::And);
        assert!(!parsed[0].is_new_category);
    }
}
