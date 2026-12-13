import dayjs from "dayjs";

import type { RangeValue } from "./useDateRangeFilter";

const ISO = "YYYY-MM-DD";

export type DatePreset = {
  key: string;
  label: string;
  /** Computed fresh each call so rolling windows ("last 3 months") stay anchored
   *  to today. */
  range: () => RangeValue;
};

/** The standard quick-pick windows for finance reports/listings. Reusable across
 *  pages; pass a subset to {@link DateRangePresets} to customise. */
export const DATE_PRESETS: DatePreset[] = [
  {
    key: "this_month",
    label: "This month",
    range: () => [
      dayjs().startOf("month").format(ISO),
      dayjs().endOf("month").format(ISO),
    ],
  },
  {
    key: "last_month",
    label: "Last month",
    range: () => {
      const m = dayjs().subtract(1, "month");
      return [m.startOf("month").format(ISO), m.endOf("month").format(ISO)];
    },
  },
  {
    key: "last_3m",
    label: "Last 3 months",
    range: () => [dayjs().subtract(3, "month").format(ISO), dayjs().format(ISO)],
  },
  {
    key: "last_6m",
    label: "Last 6 months",
    range: () => [dayjs().subtract(6, "month").format(ISO), dayjs().format(ISO)],
  },
  {
    key: "this_year",
    label: "This year",
    range: () => [
      dayjs().startOf("year").format(ISO),
      dayjs().endOf("year").format(ISO),
    ],
  },
  {
    key: "last_12m",
    label: "Last 12 months",
    range: () => [dayjs().subtract(12, "month").format(ISO), dayjs().format(ISO)],
  },
  { key: "all", label: "All time", range: () => [null, null] },
];

/** The default reports window: the current calendar year. */
export const thisYearRange = (): RangeValue => [
  dayjs().startOf("year").format(ISO),
  dayjs().endOf("year").format(ISO),
];

/** The default transactions window: a rolling 12 months up to today. */
export const last12mRange = (): RangeValue => [
  dayjs().subtract(12, "month").format(ISO),
  dayjs().format(ISO),
];
