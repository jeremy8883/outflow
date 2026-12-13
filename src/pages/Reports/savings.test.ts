import { describe, expect, it } from "vitest";

import type { MonthlyTotalRow } from "../../types";
import { savingsRate } from "./savings";

const row = (
  month: string,
  income: number,
  expense: number,
): MonthlyTotalRow => ({ currency: "AUD", month, income, expense });

describe("savingsRate", () => {
  it("computes net as a percentage of income", () => {
    expect(savingsRate([row("2026-01", 100000, 60000)])).toEqual([
      { month: "2026-01", rate: 40 },
    ]);
  });

  it("goes negative when spending outruns income", () => {
    expect(savingsRate([row("2026-01", 100000, 150000)])[0].rate).toBe(-50);
  });

  it("exceeds 100% when refunds push net expense negative", () => {
    expect(savingsRate([row("2026-01", 1000, -200)])[0].rate).toBe(120);
  });

  it("drops months with no income (undefined rate)", () => {
    const out = savingsRate([
      row("2026-01", 0, 5000),
      row("2026-02", 200000, 100000),
    ]);
    expect(out).toEqual([{ month: "2026-02", rate: 50 }]);
  });

  it("drops months with negative net income", () => {
    expect(savingsRate([row("2026-01", -100, 500)])).toEqual([]);
  });

  it("preserves the incoming (oldest-first) order", () => {
    const months = savingsRate([
      row("2026-01", 1000, 500),
      row("2026-02", 1000, 500),
      row("2026-03", 1000, 500),
    ]).map((r) => r.month);
    expect(months).toEqual(["2026-01", "2026-02", "2026-03"]);
  });
});
