import dayjs from "dayjs";

import { KIND_HUE } from "../../utils/accounts";
import type { NetWorthHistory, NetWorthSeries } from "../../types";

/** One chart row: a bucket date (epoch ms for the time axis), the net-worth
 *  total, and one `a<accountId>` key per account series. */
export type NetWorthRow = {
  t: number;
  total: number;
} & Record<string, number>;

/** The recharts dataKey for an account's series. */
export const seriesKey = (accountId: number): string => `a${accountId}`;

/** Transpose the per-account series into chart rows. The backend guarantees
 *  every series carries a point for every union bucket date, so this is a
 *  straight transpose: one row per date, one key per account, plus the total
 *  (pre-computed here so the tooltip never re-sums recharts' payload). */
export const buildNetWorthRows = (history: NetWorthHistory): NetWorthRow[] => {
  const first = history.series[0];
  if (!first) return [];
  return first.points.map((p, i) => {
    const row = { t: dayjs(p.date).valueOf(), total: 0 } as NetWorthRow;
    for (const s of history.series) {
      const value = s.points[i]?.value ?? 0;
      row[seriesKey(s.account_id)] = value;
      row.total += value;
    }
    return row;
  });
};

// Accounts of the same kind share a colour family (KIND_HUE, from the account
// kind table in src/utils/accounts.ts); the shades within a family tell them
// apart (two loans → light blue and dark blue).

/** Shade index (into a Mantine 10-step colour) for the i-th of n accounts of a
 *  kind: a lone account gets the anchor shade 6; siblings spread over 3–9 so
 *  they stay distinguishable without washing out. */
export const accountShade = (index: number, count: number): number =>
  count <= 1 ? 6 : 3 + Math.round((index * 6) / (count - 1));

/** `(hue, shade)` per account id, grouping the series by kind in render
 *  order. Look the colour up as `theme.colors[hue][shade]`. */
export const accountColorKeys = (
  series: NetWorthSeries[],
): Map<number, { hue: string; shade: number }> => {
  const byKind = new Map<string, NetWorthSeries[]>();
  for (const s of series) {
    const list = byKind.get(s.kind) ?? [];
    list.push(s);
    byKind.set(s.kind, list);
  }
  const out = new Map<number, { hue: string; shade: number }>();
  for (const [kind, list] of byKind) {
    const hue = KIND_HUE[kind] ?? "gray";
    list.forEach((s, i) => {
      out.set(s.account_id, { hue, shade: accountShade(i, list.length) });
    });
  }
  return out;
};
