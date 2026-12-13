import type { CategoryBreakdownRow } from "../../types";

export type Direction = "expense" | "income";

/** The group the user has drilled into, or `null` at the top (group) level.
 *  `id` is the `group_id` (null means the "Ungrouped" bucket). */
export type Drill = { id: number | null; name: string } | null;

export const UNGROUPED = "Ungrouped";
export const UNCATEGORISED = "Uncategorised";

export type ChartBar = {
  key: string;
  label: string;
  value: number;
  /** The group to drill into when this bar is a group-level bar; null otherwise. */
  drillTo: Drill;
  /** Category this bar represents at the drilled-in level (null = uncategorised).
   *  Undefined for group-level bars. */
  categoryId?: number | null;
};

/** The bucket to chart for a row in the given direction. Values are signed
 *  nets — a refund-heavy expense category reads negative, and uncategorised
 *  rows net into expense (a stray deposit shows as negative spending). Only
 *  the Correction row (sign fallback) can appear in both directions. */
export const amount = (row: CategoryBreakdownRow, direction: Direction): number =>
  direction === "expense" ? row.expense : row.income;

/** Bars with nothing in this direction disappear; negative nets stay (they
 *  render as leftward bars) and sink to the bottom of the sort. */
const present = (bars: ChartBar[]): ChartBar[] =>
  bars.filter((b) => b.value !== 0).sort((a, b) => b.value - a.value);

/** Roll the per-category rows up to one bar per group, sorted biggest-first.
 *  Ungrouped categories (and uncategorised rows, which are also ungrouped)
 *  collapse into a single "Ungrouped" bar that drills to its members. */
export const groupBars = (
  rows: CategoryBreakdownRow[],
  direction: Direction,
): ChartBar[] => {
  const groups = new Map<string, ChartBar & { drillTo: Drill }>();
  for (const r of rows) {
    const key = r.group_id === null ? "ungrouped" : String(r.group_id);
    const name = r.group_id === null ? UNGROUPED : r.group_name ?? UNGROUPED;
    const existing = groups.get(key);
    if (existing) {
      existing.value += amount(r, direction);
    } else {
      groups.set(key, {
        key,
        label: name,
        value: amount(r, direction),
        drillTo: { id: r.group_id, name },
      });
    }
  }
  return present([...groups.values()]);
};

/** One bar per category inside the drilled-into group, sorted biggest-first. */
export const categoryBars = (
  rows: CategoryBreakdownRow[],
  drill: NonNullable<Drill>,
  direction: Direction,
): ChartBar[] =>
  present(
    rows
      .filter((r) => r.group_id === drill.id)
      .map((r) => ({
        key: r.category_id === null ? "uncategorised" : String(r.category_id),
        label: r.category_id === null ? UNCATEGORISED : r.category_name ?? UNCATEGORISED,
        value: amount(r, direction),
        drillTo: null,
        categoryId: r.category_id,
      })),
  );
