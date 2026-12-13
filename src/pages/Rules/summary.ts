import type { CompareOp, RuleNode, TargetField } from "../../types";
import { centsToDollars } from "../../utils/money";

export const FIELD_LABELS: Record<TargetField, string> = {
  description: "Description",
  outflow: "Outflow",
  inflow: "Inflow",
};

export const TARGET_FIELDS: TargetField[] = ["description", "outflow", "inflow"];

export const isNumericField = (field: TargetField): boolean =>
  field === "outflow" || field === "inflow";

export const OP_LABELS: Record<CompareOp, string> = {
  contains: "contains",
  starts_with: "starts with",
  ends_with: "ends with",
  equals: "is",
  gt: ">",
  gte: "≥",
  lt: "<",
  lte: "≤",
};

export const TEXT_OPS: CompareOp[] = [
  "contains",
  "starts_with",
  "ends_with",
  "equals",
];

export const NUMERIC_OPS: CompareOp[] = ["gt", "gte", "lt", "lte", "equals"];

/** Operators valid for a field, in display order. */
export const opsForField = (field: TargetField): CompareOp[] =>
  isNumericField(field) ? NUMERIC_OPS : TEXT_OPS;

export const newComparison = (): RuleNode => ({
  type: "comparison",
  field: "description",
  op: "contains",
  value: "",
});

export const newGroup = (): RuleNode => ({
  type: "group",
  operator: "and",
  children: [],
});

/** The empty tree a brand-new rule starts from: an AND group, no conditions. */
export const emptyTree = (): RuleNode => newGroup();

const formatValue = (
  field: TargetField,
  value: string,
): string => {
  if (isNumericField(field)) {
    const cents = Number(value);
    const dollars = Number.isFinite(cents) ? centsToDollars(cents) : 0;
    return `$${dollars.toFixed(2)}`;
  }
  return `"${value}"`;
};

/** A one-line, human-readable summary of a condition tree, e.g.
 *  `Outflow > $20.00 AND Description contains "BP"`. */
export const summarizeNode = (node: RuleNode): string => {
  if (node.type === "comparison") {
    return `${FIELD_LABELS[node.field]} ${OP_LABELS[node.op]} ${formatValue(
      node.field,
      node.value,
    )}`;
  }
  if (node.children.length === 0) return "(no conditions)";
  const joiner = node.operator === "and" ? " AND " : " OR ";
  return node.children
    .map((child) =>
      child.type === "group" ? `(${summarizeNode(child)})` : summarizeNode(child),
    )
    .join(joiner);
};

/** Structural validation mirroring the backend; returns a message or `null`. */
export const validateTree = (node: RuleNode, depth = 0): string | null => {
  if (depth > 6) return "Conditions are nested too deeply.";
  if (node.type === "group") {
    if (node.children.length === 0) {
      return "Every condition group needs at least one condition.";
    }
    for (const child of node.children) {
      const err = validateTree(child, depth + 1);
      if (err) return err;
    }
    return null;
  }
  if (isNumericField(node.field)) {
    if (!Number.isFinite(Number(node.value)) || node.value === "") {
      return "Enter an amount for every amount condition.";
    }
  } else if (node.value.trim() === "") {
    return "Enter text for every text condition.";
  }
  return null;
};
