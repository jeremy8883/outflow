import dayjs from "dayjs";

import type { BalanceHistoryPoint } from "../../types";

export type Projection = {
  /** Two points continuing the trend from the last actual point (a dashed line).
   *  Empty when there isn't enough data to fit a line. */
  points: BalanceHistoryPoint[];
  /** Change in balance per 30 days, signed cents. null if not enough data. */
  ratePerMonth: number | null;
  /** ISO date the trend reaches zero within the horizon, or null if it doesn't
   *  (already past it, flat, or heading away from zero). */
  zeroCrossing: string | null;
};

const EMPTY: Projection = { points: [], ratePerMonth: null, zeroCrossing: null };

// Don't project further than 5 years out — a straight line that far is noise.
const MAX_HORIZON_DAYS = 1825;

/** Fit a least-squares line to the balance points and extend it forward as a
 *  straight-line trend. Answers "if this keeps up, where's the balance heading
 *  and how fast" for any account (savings, spending, or a loan) — no interest
 *  rate needed. The dashed line is anchored at the last *actual* point so it
 *  reads as a continuation, while the slope is fit over the whole series. */
export const projectBalance = (points: BalanceHistoryPoint[]): Projection => {
  if (points.length < 2) return EMPTY;

  const base = dayjs(points[0].date);
  const xs = points.map((p) => dayjs(p.date).diff(base, "day"));
  const ys = points.map((p) => p.balance);
  const n = points.length;

  const sx = xs.reduce((a, b) => a + b, 0);
  const sy = ys.reduce((a, b) => a + b, 0);
  const sxx = xs.reduce((a, x) => a + x * x, 0);
  const sxy = xs.reduce((a, x, i) => a + x * ys[i], 0);
  const denom = n * sxx - sx * sx;
  if (denom === 0) return EMPTY; // all points on the same day — no time axis

  const slope = (n * sxy - sx * sy) / denom; // cents per day
  const ratePerMonth = Math.round(slope * 30);

  const anchorDate = points[n - 1].date;
  const anchorBal = ys[n - 1];
  const spanDays = Math.max(xs[n - 1], 1);

  // Days from the anchor until the trend line crosses zero (if it ever does
  // ahead of us). Surface the crossing whenever it's inside the 5-year cap — the
  // "when do I hit zero" answer is the whole point — even if that's past the
  // visible range. Otherwise just extend by the history's own span. Either way
  // the dashed line stops at the horizon rather than drawing through zero.
  const daysToZero = slope !== 0 ? -anchorBal / slope : Infinity;
  const crosses = daysToZero > 0 && daysToZero <= MAX_HORIZON_DAYS;
  const spanHorizon = Math.min(Math.max(spanDays, 30), MAX_HORIZON_DAYS);
  const endDays = crosses ? daysToZero : spanHorizon;

  const endDate = dayjs(anchorDate).add(endDays, "day").format("YYYY-MM-DD");
  const endBal = Math.round(anchorBal + slope * endDays);

  return {
    points: [
      { date: anchorDate, balance: anchorBal },
      { date: endDate, balance: endBal },
    ],
    ratePerMonth,
    zeroCrossing: crosses
      ? dayjs(anchorDate).add(daysToZero, "day").format("YYYY-MM-DD")
      : null,
  };
};
