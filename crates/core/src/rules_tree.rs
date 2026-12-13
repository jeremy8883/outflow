//! The condition tree behind an auto-categorisation rule. A polymorphic node
//! tree — `Group`s of `And`/`Or` combine `Comparison`s against transaction
//! fields — serialised with a `type` discriminator (mirrors the shape on the
//! frontend). Evaluation lives in [`crate::commands::categorize`].

use serde::{Deserialize, Serialize};

/// A node in a rule's condition tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleNode {
    /// Combines child conditions with a boolean operator.
    Group {
        operator: BoolOp,
        children: Vec<RuleNode>,
    },
    /// A single field comparison.
    Comparison {
        field: TargetField,
        op: CompareOp,
        value: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoolOp {
    And,
    Or,
}

/// The transaction field a comparison targets. `Description` is text;
/// `Outflow`/`Inflow` are the spend/deposit magnitude in cents (always >= 0, and
/// 0 for the opposite direction, so an outflow rule never matches income).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetField {
    Description,
    Outflow,
    Inflow,
}

impl TargetField {
    pub fn is_numeric(self) -> bool {
        matches!(self, TargetField::Outflow | TargetField::Inflow)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    // text
    Contains,
    StartsWith,
    EndsWith,
    // both text and numeric
    Equals,
    // numeric
    Gt,
    Gte,
    Lt,
    Lte,
}

impl CompareOp {
    fn allowed_on_text(self) -> bool {
        matches!(
            self,
            CompareOp::Contains | CompareOp::StartsWith | CompareOp::EndsWith | CompareOp::Equals
        )
    }

    fn allowed_on_numeric(self) -> bool {
        matches!(
            self,
            CompareOp::Gt | CompareOp::Gte | CompareOp::Lt | CompareOp::Lte | CompareOp::Equals
        )
    }
}

/// Guard against pathological / hand-crafted trees.
const MAX_DEPTH: usize = 6;

impl RuleNode {
    /// Structural validation. Numeric fields require numeric-capable operators and
    /// an integer-cents value; text fields require text operators and a non-empty
    /// value. Groups must be non-empty. Returns a user-facing message on failure.
    pub fn validate(&self) -> Result<(), String> {
        self.validate_at(0)
    }

    fn validate_at(&self, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("condition is nested too deeply".into());
        }
        match self {
            RuleNode::Group { children, .. } => {
                if children.is_empty() {
                    return Err("a condition group must contain at least one condition".into());
                }
                for child in children {
                    child.validate_at(depth + 1)?;
                }
                Ok(())
            }
            RuleNode::Comparison { field, op, value } => {
                if field.is_numeric() {
                    if !op.allowed_on_numeric() {
                        return Err("that operator can't be used with an amount".into());
                    }
                    value
                        .parse::<i64>()
                        .map_err(|_| "amount must be a whole number of cents".to_string())?;
                } else {
                    if !op.allowed_on_text() {
                        return Err("that operator can't be used with text".into());
                    }
                    if value.trim().is_empty() {
                        return Err("comparison text cannot be empty".into());
                    }
                }
                Ok(())
            }
        }
    }
}
