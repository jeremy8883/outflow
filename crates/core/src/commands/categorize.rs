//! Evaluates auto-categorisation rules against a transaction. Shared by import
//! preview, import commit, and "apply rules to existing" so all three agree.
//!
//! A transaction is reduced to two inputs — its `description` and signed
//! `amount_cents` — and each rule's condition tree is walked recursively. Rules
//! are matched in caller-supplied order (position), first match wins.

use rusqlite::Connection;

use crate::error::AppResult;
use crate::rules_tree::{BoolOp, CompareOp, RuleNode, TargetField};

/// Active rules as `(category_id, tree)`, ordered by `position`. Only enabled
/// rules with a (non-null) category are returned; dormant rules are skipped.
/// Trees that fail to deserialize are skipped rather than failing the caller.
pub fn load_active_rules(conn: &Connection) -> AppResult<Vec<(i64, RuleNode)>> {
    let mut stmt = conn.prepare(
        "SELECT category_id, tree FROM rules
         WHERE enabled = 1 AND category_id IS NOT NULL
         ORDER BY position, id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (category_id, tree_json) = row?;
        if let Ok(tree) = serde_json::from_str::<RuleNode>(&tree_json) {
            out.push((category_id, tree));
        }
    }
    Ok(out)
}

/// The category of the first rule whose tree matches, or `None`.
pub fn match_category(
    rules: &[(i64, RuleNode)],
    description: Option<&str>,
    amount_cents: i64,
) -> Option<i64> {
    rules
        .iter()
        .find(|(_, tree)| eval(tree, description, amount_cents))
        .map(|(category_id, _)| *category_id)
}

/// Whether a single condition tree matches the transaction.
pub fn eval(node: &RuleNode, description: Option<&str>, amount_cents: i64) -> bool {
    match node {
        RuleNode::Group { operator, children } => match operator {
            BoolOp::And => children.iter().all(|c| eval(c, description, amount_cents)),
            BoolOp::Or => children.iter().any(|c| eval(c, description, amount_cents)),
        },
        RuleNode::Comparison { field, op, value } => match field {
            TargetField::Description => eval_text(*op, description.unwrap_or(""), value),
            // Outflow/Inflow rules only ever consider transactions of that
            // direction. Collapsing the opposite direction to a magnitude of 0
            // (and letting it fall through to eval_numeric) would let an inflow
            // satisfy "outflow < $10" because 0 < 1000 — so guard on the sign
            // first. A zero-amount transaction is neither and matches neither.
            TargetField::Outflow => amount_cents < 0 && eval_numeric(*op, -amount_cents, value),
            TargetField::Inflow => amount_cents > 0 && eval_numeric(*op, amount_cents, value),
        },
    }
}

/// Case-insensitive text comparison. Numeric operators never match text.
fn eval_text(op: CompareOp, haystack: &str, needle: &str) -> bool {
    let haystack = haystack.to_lowercase();
    let needle = needle.to_lowercase();
    match op {
        CompareOp::Contains => haystack.contains(&needle),
        CompareOp::StartsWith => haystack.starts_with(&needle),
        CompareOp::EndsWith => haystack.ends_with(&needle),
        CompareOp::Equals => haystack == needle,
        CompareOp::Gt | CompareOp::Gte | CompareOp::Lt | CompareOp::Lte => false,
    }
}

/// Compare a non-negative cents magnitude against the rule's integer-cents value.
/// Text operators (and an unparseable value) never match.
fn eval_numeric(op: CompareOp, magnitude_cents: i64, value: &str) -> bool {
    let Ok(threshold) = value.parse::<i64>() else {
        return false;
    };
    match op {
        CompareOp::Gt => magnitude_cents > threshold,
        CompareOp::Gte => magnitude_cents >= threshold,
        CompareOp::Lt => magnitude_cents < threshold,
        CompareOp::Lte => magnitude_cents <= threshold,
        CompareOp::Equals => magnitude_cents == threshold,
        CompareOp::Contains | CompareOp::StartsWith | CompareOp::EndsWith => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmp(field: TargetField, op: CompareOp, value: &str) -> RuleNode {
        RuleNode::Comparison {
            field,
            op,
            value: value.into(),
        }
    }

    fn group(operator: BoolOp, children: Vec<RuleNode>) -> RuleNode {
        RuleNode::Group { operator, children }
    }

    #[test]
    fn description_is_case_insensitive_contains() {
        let node = cmp(TargetField::Description, CompareOp::Contains, "bp");
        assert!(eval(&node, Some("BP CONNECT 123"), -4520));
        assert!(!eval(&node, Some("WOOLWORTHS"), -4520));
        // missing description never matches
        assert!(!eval(&node, None, -4520));
    }

    #[test]
    fn description_starts_ends_equals() {
        assert!(eval(
            &cmp(TargetField::Description, CompareOp::StartsWith, "bp "),
            Some("BP Connect"),
            -1,
        ));
        assert!(eval(
            &cmp(TargetField::Description, CompareOp::EndsWith, "cafe"),
            Some("Mollys Cafe"),
            -1,
        ));
        assert!(eval(
            &cmp(TargetField::Description, CompareOp::Equals, "salary"),
            Some("SALARY"),
            1,
        ));
        assert!(!eval(
            &cmp(TargetField::Description, CompareOp::Equals, "salary"),
            Some("SALARY PAYMENT"),
            1,
        ));
    }

    #[test]
    fn outflow_uses_magnitude_and_ignores_inflows() {
        // $20.00 = 2000 cents. Outflow of $45.20 is amount -4520.
        let gt20 = cmp(TargetField::Outflow, CompareOp::Gt, "2000");
        assert!(eval(&gt20, Some("BP"), -4520));
        assert!(!eval(&gt20, Some("BP"), -711)); // $7.11 coffee
        // An inflow has outflow magnitude 0, so an outflow rule never matches it.
        assert!(!eval(&gt20, Some("BP"), 9999));

        // Regression: "outflow < $10" must not match inflows. The opposite
        // direction used to collapse to magnitude 0, and 0 < 1000 wrongly
        // matched every inflow.
        let lt10 = cmp(TargetField::Outflow, CompareOp::Lt, "1000");
        assert!(eval(&lt10, Some("Coffee"), -711)); // $7.11 outflow
        assert!(!eval(&lt10, Some("Salary"), 5000)); // $50 inflow, not an outflow
        assert!(!eval(&lt10, Some("Zero"), 0)); // zero is neither direction
    }

    #[test]
    fn inflow_uses_magnitude_and_ignores_outflows() {
        let gte100 = cmp(TargetField::Inflow, CompareOp::Gte, "10000");
        assert!(eval(&gte100, Some("Salary"), 10000));
        assert!(eval(&gte100, Some("Salary"), 250000));
        assert!(!eval(&gte100, Some("Salary"), 9999));
        // An outflow has inflow magnitude 0.
        assert!(!eval(&gte100, Some("Salary"), -250000));

        // Regression: "inflow < $10" must not match outflows.
        let lt10 = cmp(TargetField::Inflow, CompareOp::Lt, "1000");
        assert!(eval(&lt10, Some("Refund"), 500)); // $5 inflow
        assert!(!eval(&lt10, Some("Coffee"), -711)); // $7.11 outflow, not an inflow
        assert!(!eval(&lt10, Some("Zero"), 0)); // zero is neither direction
    }

    #[test]
    fn numeric_lt_lte_equals() {
        assert!(eval(&cmp(TargetField::Outflow, CompareOp::Lt, "2000"), None, -711));
        assert!(eval(&cmp(TargetField::Outflow, CompareOp::Lte, "711"), None, -711));
        assert!(eval(&cmp(TargetField::Outflow, CompareOp::Equals, "711"), None, -711));
        assert!(!eval(&cmp(TargetField::Outflow, CompareOp::Lt, "700"), None, -711));
    }

    #[test]
    fn and_or_nesting() {
        // outflow > $20 AND description contains "BP"  -> petrol
        let petrol = group(
            BoolOp::And,
            vec![
                cmp(TargetField::Outflow, CompareOp::Gt, "2000"),
                cmp(TargetField::Description, CompareOp::Contains, "bp"),
            ],
        );
        assert!(eval(&petrol, Some("BP Connect"), -4520));
        assert!(!eval(&petrol, Some("BP Connect"), -711)); // under $20
        assert!(!eval(&petrol, Some("Woolworths"), -4520)); // wrong description

        // OR group
        let either = group(
            BoolOp::Or,
            vec![
                cmp(TargetField::Description, CompareOp::Contains, "uber"),
                cmp(TargetField::Description, CompareOp::Contains, "lyft"),
            ],
        );
        assert!(eval(&either, Some("UBER TRIP"), -1500));
        assert!(eval(&either, Some("LYFT RIDE"), -1500));
        assert!(!eval(&either, Some("TAXI"), -1500));
    }

    #[test]
    fn nested_group_within_group() {
        // (outflow > $20) AND (desc contains "bp" OR desc contains "shell")
        let node = group(
            BoolOp::And,
            vec![
                cmp(TargetField::Outflow, CompareOp::Gt, "2000"),
                group(
                    BoolOp::Or,
                    vec![
                        cmp(TargetField::Description, CompareOp::Contains, "bp"),
                        cmp(TargetField::Description, CompareOp::Contains, "shell"),
                    ],
                ),
            ],
        );
        assert!(eval(&node, Some("SHELL COLES EXPRESS"), -6000));
        assert!(!eval(&node, Some("SHELL COLES EXPRESS"), -1000));
        assert!(!eval(&node, Some("CALTEX"), -6000));
    }

    #[test]
    fn match_category_is_first_match_wins() {
        let petrol = group(
            BoolOp::And,
            vec![
                cmp(TargetField::Outflow, CompareOp::Gt, "2000"),
                cmp(TargetField::Description, CompareOp::Contains, "bp"),
            ],
        );
        let coffee = cmp(TargetField::Description, CompareOp::Contains, "bp");
        let rules = vec![(10, petrol), (20, coffee)];

        // > $20 BP -> petrol (rule 10 wins)
        assert_eq!(match_category(&rules, Some("BP Connect"), -4520), Some(10));
        // < $20 BP -> coffee (rule 10 fails, rule 20 matches)
        assert_eq!(match_category(&rules, Some("BP Connect"), -711), Some(20));
        // no match
        assert_eq!(match_category(&rules, Some("Woolworths"), -8800), None);
    }

    #[test]
    fn mismatched_operator_for_field_never_matches() {
        // numeric operator on a text field, or text operator on a numeric field
        assert!(!eval(&cmp(TargetField::Description, CompareOp::Gt, "5"), Some("anything"), -100));
        assert!(!eval(&cmp(TargetField::Outflow, CompareOp::Contains, "20"), None, -2000));
    }
}
