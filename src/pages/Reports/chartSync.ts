import dayjs from "dayjs";

/** The three time-series charts (balance, income vs expenses, savings rate) share
 *  a `syncId` so hovering one shows the matching month's tooltip on all three.
 *  Scope the id per currency so the separate multi-currency reports don't
 *  cross-sync. (The hover *band* is drawn separately — see the ReferenceArea in
 *  each chart, driven by a lifted active-month — because recharts' own cursor
 *  renders above line charts and can't be month-aligned.) */
export const reportsSyncId = (currency: string) => `reports-${currency}`;

/** Reduce any of the charts' x-axis values to a `YYYY-MM` month key. The balance
 *  chart's axis is epoch-ms numbers; the trend/savings charts key their axes on
 *  the `YYYY-MM` string directly. */
const monthKey = (value: unknown): string | undefined => {
  if (value == null) return undefined;
  if (typeof value === "number") return dayjs(value).format("YYYY-MM");
  return String(value);
};

/** Custom recharts `syncMethod`: match the hovered month across charts whose axes
 *  aren't index- or value-comparable (the balance chart's daily time axis vs. the
 *  others' categorical months). Returns the *last* tick index for that month — so
 *  the balance chart (many daily ticks per month) highlights the end-of-month
 *  balance, which is what the monthly income/expense and savings figures describe;
 *  the categorical charts have one tick per month, so first and last coincide.
 *  Returns -1 when the receiving chart has no datum that month, which recharts
 *  handles by leaving that chart's tooltip idle rather than clearing the others. */
export const monthSyncMethod = (
  ticks: ReadonlyArray<{ value?: unknown }>,
  data: { activeLabel?: string | number | undefined },
): number => {
  const target = monthKey(data.activeLabel);
  if (target == null) return -1;
  for (let i = ticks.length - 1; i >= 0; i--) {
    if (monthKey(ticks[i].value) === target) return i;
  }
  return -1;
};

/** Epoch-ms bounds `[start, end]` of a `YYYY-MM` month — for the balance chart's
 *  numeric time axis, whose highlight band spans the whole calendar month rather
 *  than a fixed width centred on a point. */
export const monthBoundsMs = (month: string): [number, number] => {
  const start = dayjs(`${month}-01`, "YYYY-MM-DD", true);
  return [start.startOf("month").valueOf(), start.endOf("month").valueOf()];
};
