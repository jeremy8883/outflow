import { describe, expect, it } from "vitest";

import type { CategoryBreakdownRow } from "../../types";
import { categoryBars, groupBars, UNCATEGORISED, UNGROUPED } from "./breakdownBars";

const row = (over: Partial<CategoryBreakdownRow>): CategoryBreakdownRow => ({
  currency: "AUD",
  group_id: null,
  group_name: null,
  category_id: null,
  category_name: null,
  kind: null,
  income: 0,
  expense: 0,
  ...over,
});

const food = row({
  group_id: 1,
  group_name: "Essentials",
  category_id: 10,
  category_name: "Food",
  kind: "expense",
  expense: 1500,
});
const salary = row({
  group_id: 2,
  group_name: "Income",
  category_id: 20,
  category_name: "Salary",
  kind: "income",
  income: 5000,
});
// Uncategorised rows net into expense (a deposit reads as negative spending).
const uncategorised = row({ expense: 100 });
// The Correction category sign-falls-back, so its row can carry both buckets.
const correction = row({
  category_id: 99,
  category_name: "Correction",
  kind: "transfer",
  income: 200,
  expense: 300,
});

describe("groupBars", () => {
  it("shows only rows with something in the direction", () => {
    const spending = groupBars([food, salary], "expense");
    expect(spending.map((b) => b.label)).toEqual(["Essentials"]);
    const income = groupBars([food, salary], "income");
    expect(income.map((b) => b.label)).toEqual(["Income"]);
  });

  it("keeps negative nets visible (refund-heavy category)", () => {
    const refundy = row({
      group_id: 3,
      group_name: "Care",
      category_id: 30,
      category_name: "Childcare",
      kind: "expense",
      expense: -300,
    });
    const bars = groupBars([food, refundy], "expense");
    expect(bars.map((b) => [b.label, b.value])).toEqual([
      ["Essentials", 1500],
      ["Care", -300], // negative, sorted to the bottom, not filtered out
    ]);
  });

  it("shows the uncategorised row under spending only", () => {
    expect(groupBars([uncategorised], "expense")[0]).toMatchObject({
      label: UNGROUPED,
      value: 100,
    });
    expect(groupBars([uncategorised], "income")).toEqual([]);
  });

  it("puts a sign-split row (the Correction) in both directions", () => {
    expect(groupBars([correction], "expense")[0]).toMatchObject({ value: 300 });
    expect(groupBars([correction], "income")[0]).toMatchObject({ value: 200 });
  });

  it("sums signed values when rolling categories into a group", () => {
    const refund = row({
      group_id: 1,
      group_name: "Essentials",
      category_id: 11,
      category_name: "Childcare",
      kind: "expense",
      expense: -400,
    });
    const bars = groupBars([food, refund], "expense");
    expect(bars).toHaveLength(1);
    expect(bars[0].value).toBe(1100);
  });

  it("drops a group whose members net to exactly zero", () => {
    const refund = row({
      group_id: 1,
      group_name: "Essentials",
      category_id: 11,
      category_name: "Childcare",
      kind: "expense",
      expense: -1500,
    });
    expect(groupBars([food, refund], "expense")).toEqual([]);
  });
});

describe("categoryBars", () => {
  it("lists the drilled-into group's categories, negatives included", () => {
    const refund = row({
      group_id: 1,
      group_name: "Essentials",
      category_id: 11,
      category_name: "Childcare",
      kind: "expense",
      expense: -400,
    });
    const bars = categoryBars(
      [food, refund, salary],
      { id: 1, name: "Essentials" },
      "expense",
    );
    expect(bars.map((b) => [b.label, b.value])).toEqual([
      ["Food", 1500],
      ["Childcare", -400],
    ]);
  });

  it("labels the uncategorised bucket inside the ungrouped drill", () => {
    const bars = categoryBars([uncategorised], { id: null, name: UNGROUPED }, "expense");
    expect(bars).toHaveLength(1);
    expect(bars[0].label).toBe(UNCATEGORISED);
    expect(bars[0].categoryId).toBeNull();
  });

  it("hides categories with nothing in the direction", () => {
    const bars = categoryBars([salary], { id: 2, name: "Income" }, "expense");
    expect(bars).toEqual([]);
  });
});
