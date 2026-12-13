import dayjs from "dayjs";
import { describe, expect, it } from "vitest";

import type { NetWorthHistory, NetWorthSeries } from "../../types";
import {
  accountColorKeys,
  accountShade,
  buildNetWorthRows,
  seriesKey,
} from "./netWorthData";

const series = (
  account_id: number,
  kind: string,
  values: [string, number][],
): NetWorthSeries => ({
  account_id,
  account_name: `Account ${account_id}`,
  kind,
  currency: kind === "crypto" ? "BTC" : "AUD",
  points: values.map(([date, value]) => ({ date, value })),
});

describe("buildNetWorthRows", () => {
  it("transposes aligned series into rows with a pre-computed total", () => {
    const history: NetWorthHistory = {
      quote_currency: "AUD",
      bucket: "day",
      rates_clamped: false,
      series: [
        series(1, "checking", [
          ["2026-01-05", 10_000],
          ["2026-01-10", 8_000],
        ]),
        // A liability: negative values stack below zero.
        series(2, "loan", [
          ["2026-01-05", -50_000],
          ["2026-01-10", -49_000],
        ]),
      ],
    };
    const rows = buildNetWorthRows(history);
    expect(rows).toEqual([
      {
        t: dayjs("2026-01-05").valueOf(),
        a1: 10_000,
        a2: -50_000,
        total: -40_000,
      },
      {
        t: dayjs("2026-01-10").valueOf(),
        a1: 8_000,
        a2: -49_000,
        total: -41_000,
      },
    ]);
  });

  it("returns no rows for an empty history", () => {
    expect(
      buildNetWorthRows({
        quote_currency: "AUD",
        bucket: "day",
        rates_clamped: false,
        series: [],
      }),
    ).toEqual([]);
  });

  it("keys series by account id", () => {
    expect(seriesKey(42)).toBe("a42");
  });
});

describe("account colours", () => {
  it("spreads shades within a kind and anchors a lone account at 6", () => {
    expect(accountShade(0, 1)).toBe(6);
    expect([accountShade(0, 2), accountShade(1, 2)]).toEqual([3, 9]);
    expect([accountShade(0, 3), accountShade(1, 3), accountShade(2, 3)]).toEqual(
      [3, 6, 9],
    );
  });

  it("gives same-kind accounts one hue with distinct shades", () => {
    const keys = accountColorKeys([
      series(1, "loan", []),
      series(2, "loan", []),
      series(3, "crypto", []),
    ]);
    expect(keys.get(1)).toEqual({ hue: "blue", shade: 3 });
    expect(keys.get(2)).toEqual({ hue: "blue", shade: 9 });
    expect(keys.get(3)).toEqual({ hue: "orange", shade: 6 });
    // Unknown kinds fall back to gray rather than crashing the chart.
    expect(accountColorKeys([series(4, "mystery", [])]).get(4)).toEqual({
      hue: "gray",
      shade: 6,
    });
  });
});
