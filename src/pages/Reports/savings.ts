import type { MonthlyTotalRow } from "../../types";

export type SavingsRatePoint = {
  month: string;
  /** Net as a percentage of income, rounded to whole percent. Can be negative
   *  (spending outran income) and below −100 (spent far more than earned). */
  rate: number;
};

/** Savings rate per month: `(income − expense) / income`, as whole-percent.
 *  Rows arrive oldest-first and stay in that order. Months with non-positive
 *  income are dropped — the rate is undefined at zero income and meaningless
 *  against a negative one. A refund-heavy month (negative net expense) can
 *  push the rate above 100%. */
export const savingsRate = (rows: MonthlyTotalRow[]): SavingsRatePoint[] =>
  rows
    .filter((r) => r.income > 0)
    .map((r) => ({
      month: r.month,
      rate: Math.round(((r.income - r.expense) / r.income) * 100),
    }));
