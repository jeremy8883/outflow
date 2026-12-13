import {
  deserializeRange,
  serializeRange,
} from "../../containers/filters/useDateRangeFilter";
import { thisYearRange } from "../../containers/filters/dateRangePresets";
import type { ReportFilter } from "../../types";
import { useSearchParamString } from "../../utils/routing";

/** Query-string keys the reports filters read/write. Shared by the page (which
 *  reads them to build the query) and {@link ReportsFilters} (which renders the
 *  controls bound to them) — so both stay in sync through the URL alone. */
export const ACCOUNT_KEY = "account";
export const GROUPS_KEY = "groups";
export const RANGE_KEY = "range";
export const CASHFLOW_KEY = "cashflow";
/** The view selector (not a filter — kept out of the Reset button). */
export const VIEW_KEY = "view";

export type ReportView = "cash-flow" | "net-worth";

/** Which report the page shows. Param absent (or junk) = the default cash-flow
 *  view, so the default never appears in the URL. */
export const useReportView = (): ReportView =>
  useSearchParamString(VIEW_KEY) === "net-worth" ? "net-worth" : "cash-flow";

/** A comma-separated id list param → number[] (absent → empty = "all"). */
const parseIds = (raw: string | null) =>
  raw
    ? raw
        .split(",")
        .map(Number)
        .filter((n) => Number.isFinite(n))
    : [];

/** The reports query filter, derived entirely from the route. Accounts/groups
 *  absent → all; date range absent → the current year. `account` and `groups`
 *  each hold a comma-separated list of ids (multi-select). */
export const useReportFilter = (): ReportFilter => {
  const account_ids = parseIds(useSearchParamString(ACCOUNT_KEY));
  const group_ids = parseIds(useSearchParamString(GROUPS_KEY));

  const [from, to] = deserializeRange(
    useSearchParamString(RANGE_KEY, serializeRange(thisYearRange())),
  );

  // Param absent = off = the default true-cost view (see useSetSearchParam:
  // default state never shows up in the URL).
  const cash_flow = useSearchParamString(CASHFLOW_KEY) === "1";

  return { account_ids, group_ids, from, to, cash_flow };
};
