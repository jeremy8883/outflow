import dayjs from "dayjs";

/** Short currency label for chart axis ticks, e.g. `1234500` → "$12.3K".
 *  Falls back to the plain currency code if the runtime can't format it. */
export const compactMoney = (cents: number, currency: string): string => {
  try {
    return new Intl.NumberFormat(undefined, {
      style: "currency",
      currency,
      notation: "compact",
      maximumFractionDigits: 1,
    }).format(cents / 100);
  } catch {
    return `${currency} ${(cents / 100).toFixed(0)}`;
  }
};

/** `2026-01` → "Jan 26" for the trend axis. Leaves unparseable input as-is. */
export const monthLabel = (month: string): string => {
  const d = dayjs(month, "YYYY-MM", true);
  return d.isValid() ? d.format("MMM YY") : month;
};
