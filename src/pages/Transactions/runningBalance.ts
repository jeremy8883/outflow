import type { Category, Transaction } from "../../types";

// System-category names that get a fixed position within a date. Mirror the Rust
// constants (seed::OPENING_BALANCE_CATEGORY / CORRECTION_CATEGORY) and the
// integrity walk's ORDER BY in commands/balance.rs.
export const OPENING_BALANCE_CATEGORY = "Opening Balance";
const CORRECTION_CATEGORY = "Correction";

/**
 * Tiebreak rank for transactions sharing a date: the Opening Balance row sorts
 * first (it's the ledger's starting point — every other row builds on it), then
 * reconciliation Corrections, then everything else. Matches the backend walk so
 * the displayed running balance agrees with the grounded balance. Falls back to
 * a uniform rank when no category map is supplied (id is then the only tiebreak).
 */
export const chronoRank = (
  tx: Transaction,
  categoriesById?: Map<number, Category>,
): number => {
  if (tx.category_id == null || !categoriesById) return 2;
  const cat = categoriesById.get(tx.category_id);
  if (!cat?.system) return 2;
  if (cat.name === OPENING_BALANCE_CATEGORY) return 0;
  if (cat.name === CORRECTION_CATEGORY) return 1;
  return 2;
};

/**
 * The opening-balance amount that makes an account's ledger total land on
 * `desiredNow`, given it currently totals `ledgerNow`: shift the opening by the
 * same gap the total is off by. All args/result are signed cents. Pure and
 * sign-correct for debt (negative balances) — a credit card sits negative, and
 * back-solving its opening from today's figure is exactly what this is for.
 */
export const solveOpeningAmount = (
  openingAmount: number,
  ledgerNow: number,
  desiredNow: number,
): number => openingAmount + (desiredNow - ledgerNow);

/**
 * Running balance for each transaction: the cumulative sum of `amount` (signed
 * cents) walked in chronological order — `date` ascending, then the system-row
 * rank above, then `id` ascending (the register's natural order, and the same
 * tiebreak the grid sorts by). The result is keyed by transaction id and is
 * independent of however the grid is currently sorted, so a row always shows the
 * balance *as of* that transaction.
 *
 * This is the single seam for balance computation. Today it sums the full,
 * client-held list (correct because the grid loads an account's whole history).
 * When the grid is paginated it won't hold the full history, so swap the body
 * for a backend page-anchored query (a starting balance + a forward sum within
 * the page) — the column and row rendering read the returned map and don't change.
 */
export const runningBalance = (
  transactions: Transaction[],
  categoriesById?: Map<number, Category>,
): Map<number, number> => {
  const chronological = [...transactions].sort((a, b) => {
    if (a.date !== b.date) return a.date < b.date ? -1 : 1;
    const ra = chronoRank(a, categoriesById);
    const rb = chronoRank(b, categoriesById);
    return ra !== rb ? ra - rb : a.id - b.id;
  });
  const balances = new Map<number, number>();
  let total = 0;
  for (const tx of chronological) {
    total += tx.amount;
    balances.set(tx.id, total);
  }
  return balances;
};
