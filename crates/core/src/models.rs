use serde::{Deserialize, Serialize};

use crate::rules_tree::RuleNode;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub currency: String,
    /// Public wallet address for `kind = "crypto"` accounts (display-only; no
    /// on-chain sync). `None` for every other kind. `#[serde(default)]` so
    /// command_log entries written before this field existed still deserialize
    /// on undo/redo.
    #[serde(default)]
    pub wallet_address: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountFields {
    pub name: String,
    pub kind: String,
    pub currency: String,
    #[serde(default)]
    pub wallet_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub group_id: Option<i64>,
    pub created_at: String,
    /// App-owned categories (e.g. "Correction") the user can't edit, delete, or
    /// pick. Created by the app, never through the normal create command.
    pub system: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryFields {
    pub name: String,
    pub kind: String,
    pub group_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryGroup {
    pub id: i64,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryGroupFields {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub id: i64,
    pub date: String,
    pub amount: i64,
    pub account_id: i64,
    pub category_id: Option<i64>,
    pub description: Option<String>,
    pub notes: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// The import batch this row came from, or `None` for manually-entered rows.
    pub import_batch_id: Option<i64>,
    /// Content hash (with occurrence ordinal) used to dedup re-uploads. `None`
    /// for manually-entered rows. See commands/import.rs.
    pub import_hash: Option<String>,
    /// Running balance reported by the imported file (signed cents). `None` for
    /// manual rows or files without a balance column.
    pub balance: Option<i64>,
    /// The date the statement reported for an imported row (set on every posted
    /// imported row; pre-existing rows are backfilled by migration 0010).
    /// Differs from `date` only when the import matched a pending row and
    /// adopted its earlier actual-purchase date (see commands/import.rs).
    /// `None` for manual and pending rows. `#[serde(default)]` so command_log
    /// entries written before this field existed still deserialize on undo.
    #[serde(default)]
    pub statement_date: Option<String>,
    /// A not-yet-posted row brought in by a pending import (see
    /// commands/import.rs). Pending rows are fully replaced on each pending
    /// import and are excluded from balance grounding. Manual rows and normal
    /// imports are `false`.
    #[serde(default)]
    pub is_pending: bool,
    /// Who made the purchase (`users.id`) — attribution, not audit; distinct
    /// from `command_log.actor` (who *entered* the row). NULL = unattributed
    /// (the default). Carried over when a posted import matches a pending twin,
    /// like `category_id`. `#[serde(default)]` so command_log entries written
    /// before this field existed still deserialize on undo/redo.
    #[serde(default)]
    pub owner_id: Option<i64>,
    /// When a phone-captured payment actually happened (ISO 8601 datetime from
    /// the capturing device — the time of day `date` can't hold). Set only by
    /// `capture_transactions`; carried across the pending lifecycle like
    /// `owner_id`; NULL for everything else. Not on `TransactionFields`, so
    /// ordinary edits preserve it. `#[serde(default)]` for old command_log JSON.
    #[serde(default)]
    pub captured_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportBatch {
    pub id: i64,
    pub account_id: i64,
    pub filename: String,
    pub file_hash: String,
    pub format: String,
    pub date_format: String,
    pub row_count: i64,
    pub imported_count: i64,
    pub created_at: String,
}

/// An auto-categorisation rule: a condition `tree` plus the `category_id` to
/// assign when it matches. Evaluated in `position` order, first match wins. A
/// `None` category_id means the rule is dormant (its category was deleted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: i64,
    pub name: String,
    pub category_id: Option<i64>,
    pub tree: RuleNode,
    pub enabled: bool,
    pub position: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleFields {
    pub name: String,
    pub category_id: Option<i64>,
    pub tree: RuleNode,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransactionFields {
    pub date: String,
    pub amount: i64,
    pub account_id: i64,
    pub category_id: Option<i64>,
    pub description: Option<String>,
    pub notes: Option<String>,
    /// See `Transaction::owner_id`. `#[serde(default)]` keeps pre-existing
    /// command_log JSON deserializable — undoing an update from before this
    /// field existed restores owner to NULL, matching the full-overwrite
    /// update semantics.
    #[serde(default)]
    pub owner_id: Option<i64>,
}
