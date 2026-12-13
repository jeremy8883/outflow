import { describe, expect, it } from "vitest";

import type { Category, Transaction } from "../../types";
import { runningBalance, solveOpeningAmount } from "./runningBalance";

const tx = (id: number, date: string, amount: number): Transaction => ({
  id,
  date,
  amount,
  account_id: 1,
  category_id: null,
  description: null,
  notes: null,
  created_at: "",
  updated_at: "",
  import_batch_id: null,
  import_hash: null,
  balance: null,
  statement_date: null,
  is_pending: false,
  owner_id: null,
  captured_at: null,
});

describe("runningBalance", () => {
  it("accumulates amounts in chronological order", () => {
    const balances = runningBalance([
      tx(1, "2026-01-01", 10000),
      tx(2, "2026-01-02", -2500),
      tx(3, "2026-01-03", -500),
    ]);
    expect(balances.get(1)).toBe(10000);
    expect(balances.get(2)).toBe(7500);
    expect(balances.get(3)).toBe(7000);
  });

  it("is independent of input order — sorts by date then id", () => {
    const balances = runningBalance([
      tx(3, "2026-01-03", -500),
      tx(1, "2026-01-01", 10000),
      tx(2, "2026-01-02", -2500),
    ]);
    expect(balances.get(1)).toBe(10000);
    expect(balances.get(2)).toBe(7500);
    expect(balances.get(3)).toBe(7000);
  });

  it("breaks same-date ties by id so order is deterministic", () => {
    const balances = runningBalance([
      tx(2, "2026-01-01", 300),
      tx(1, "2026-01-01", 100),
    ]);
    expect(balances.get(1)).toBe(100);
    expect(balances.get(2)).toBe(400);
  });

  it("returns an empty map for no transactions", () => {
    expect(runningBalance([]).size).toBe(0);
  });

  it("sorts the opening balance first within a date, even with a higher id", () => {
    const cat = (id: number, name: string): Category => ({
      id,
      name,
      kind: "transfer",
      group_id: null,
      created_at: "",
      system: true,
    });
    const categoriesById = new Map<number, Category>([
      [9, cat(9, "Opening Balance")],
    ]);
    // The opening row (id 2, amount 1000) shares the date with a regular row
    // (id 1) but must be counted first so the regular row reads 1000 - 250 = 750.
    const opening = { ...tx(2, "2026-01-01", 100000), category_id: 9 };
    const regular = tx(1, "2026-01-01", -25000);
    const balances = runningBalance([regular, opening], categoriesById);
    expect(balances.get(2)).toBe(100000); // opening counted first
    expect(balances.get(1)).toBe(75000); // then the regular row
  });
});

describe("solveOpeningAmount", () => {
  it("shifts the opening by the gap between desired and current total", () => {
    // Opening is 0, ledger sits at -$500 of card debt, bank now shows -$600.
    //   opening += -60000 − (-50000) = -10000 (-$100).
    expect(solveOpeningAmount(0, -50000, -60000)).toBe(-10000);
  });

  it("is a no-op when the desired figure equals the current total", () => {
    expect(solveOpeningAmount(2500, 9000, 9000)).toBe(2500);
  });

  it("preserves an existing opening when adjusting toward a new figure", () => {
    // Opening already -200, ledger -45000, bank shows -50000 → opening -5200.
    expect(solveOpeningAmount(-200, -45000, -50000)).toBe(-5200);
  });

  it("crosses zero correctly (debt paid down to a credit balance)", () => {
    // Ledger -$500, bank now shows +$120 → opening jumps by +$620.
    expect(solveOpeningAmount(0, -50000, 12000)).toBe(62000);
  });
});
