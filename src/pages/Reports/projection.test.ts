import { describe, expect, it } from "vitest";

import type { BalanceHistoryPoint } from "../../types";
import { projectBalance } from "./projection";

const pt = (date: string, balance: number): BalanceHistoryPoint => ({
  date,
  balance,
});

describe("projectBalance", () => {
  it("needs at least two points", () => {
    expect(projectBalance([])).toEqual({
      points: [],
      ratePerMonth: null,
      zeroCrossing: null,
    });
    expect(projectBalance([pt("2026-01-01", 100)]).ratePerMonth).toBeNull();
  });

  it("fits the slope and reports a monthly rate", () => {
    // −$1/day over 30 days → −$30/mo (−3000 cents).
    const p = projectBalance([pt("2026-01-01", 10000), pt("2026-01-31", 7000)]);
    expect(p.ratePerMonth).toBe(-3000);
  });

  it("anchors the projection at the last actual point", () => {
    const p = projectBalance([pt("2026-01-01", 10000), pt("2026-01-31", 7000)]);
    expect(p.points[0]).toEqual({ date: "2026-01-31", balance: 7000 });
  });

  it("finds a zero crossing when the trend heads to zero", () => {
    // −$100/day from 30000 at the anchor → hits 0 well within the 5-year cap.
    const p = projectBalance([pt("2026-01-01", 30000), pt("2026-04-01", 21000)]);
    expect(p.ratePerMonth).toBe(-3000);
    expect(p.zeroCrossing).not.toBeNull();
    expect(p.points[1].balance).toBe(0);
  });

  it("reports no crossing when the balance is growing", () => {
    const p = projectBalance([pt("2026-01-01", 1000), pt("2026-01-31", 4000)]);
    expect(p.ratePerMonth).toBeGreaterThan(0);
    expect(p.zeroCrossing).toBeNull();
  });

  it("returns nothing when all points share a date", () => {
    expect(projectBalance([pt("2026-01-01", 100), pt("2026-01-01", 200)])).toEqual({
      points: [],
      ratePerMonth: null,
      zeroCrossing: null,
    });
  });
});
