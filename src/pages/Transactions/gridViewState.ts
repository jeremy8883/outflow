import type { SortState } from "../../containers/DataTable/SortHeader";
import type { Category, Transaction } from "../../types";

import { chronoRank } from "./runningBalance";

export type SortCol = "date" | "description" | "category" | "amount";

export const DEFAULT_SORT: SortState<SortCol> = { col: "date", direction: "desc" };

// The bulk selection and sort are transient view state, not URL state, but the
// user expects them to survive leaving the page and coming back. Remember them
// per account (module-level, so it outlives the grid's mount; resets on a full
// reload). Keyed by account id — "all" for the all-accounts view — so switching
// accounts restores that account's own selection rather than clearing it.
export type GridViewState = { selectedIds: number[]; sort: SortState<SortCol> };
export const gridViewStateByAccount = new Map<string, GridViewState>();
export const viewStateKey = (accountId: number | undefined): string =>
  accountId == null ? "all" : String(accountId);

/** The sort the grid is showing (or would show) for an account — the remembered
 *  per-account state, or the default. Read at click time by the CSV export so
 *  the file's row order matches the view without threading grid state up. */
export const currentGridSort = (
  accountId: number | undefined,
): SortState<SortCol> =>
  gridViewStateByAccount.get(viewStateKey(accountId))?.sort ?? DEFAULT_SORT;

const sortValue = (
  tx: Transaction,
  col: SortCol,
  categoriesById: Map<number, Category>,
): string | number => {
  switch (col) {
    case "date":
      return tx.date;
    case "description":
      return (tx.description ?? "").toLowerCase();
    case "category":
      return tx.category_id != null
        ? (categoriesById.get(tx.category_id)?.name ?? "").toLowerCase()
        : "";
    case "amount":
      return tx.amount;
  }
};

export const compareTx = (
  a: Transaction,
  b: Transaction,
  sort: SortState<SortCol>,
  categoriesById: Map<number, Category>,
): number => {
  const av = sortValue(a, sort.col, categoriesById);
  const bv = sortValue(b, sort.col, categoriesById);
  let cmp: number;
  if (av < bv) cmp = -1;
  else if (av > bv) cmp = 1;
  else {
    // Ties keep the register's order: the opening balance first, then
    // corrections, then by id — matching runningBalance and the backend walk.
    const ra = chronoRank(a, categoriesById);
    const rb = chronoRank(b, categoriesById);
    cmp = ra !== rb ? ra - rb : a.id - b.id;
  }
  return sort.direction === "asc" ? cmp : -cmp;
};
