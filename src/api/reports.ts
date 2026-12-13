import { invoke } from "./bridge";
import { useQuery } from "@tanstack/react-query";

import type {
  BalanceHistorySeries,
  CategoryBreakdownRow,
  MonthlyTotalRow,
  NetWorthHistory,
  ReportFilter,
} from "../types";

const REPORTS_QUERY_KEY = "reports" as const;

/** The wire args shared by every report command: the selected accounts (empty =
 *  all) and the date range. */
const reportArgs = (
  filter: Pick<ReportFilter, "account_ids" | "from" | "to">,
) => ({
  accountIds: filter.account_ids,
  from: filter.from ?? null,
  to: filter.to ?? null,
});

/** Args for the aggregations that honour the cash-flow toggle and the category
 *  group filter (breakdown and monthly totals — not balance history, which is
 *  the actual ledger and ignores both). */
const cashFlowReportArgs = (filter: ReportFilter) => ({
  ...reportArgs(filter),
  groupIds: filter.group_ids,
  cashFlow: filter.cash_flow ?? false,
});

// The `enabled` flag on each hook gates by the Reports page's view selector —
// only the visible view's queries run. Note a disabled query stays `isPending`
// forever, so the page must branch on the view BEFORE consulting query state.

/** Per-currency, per-category income/expense nets (bucketed by category kind —
 *  see `CategoryBreakdownRow`) for the selected accounts + date range. Rows
 *  carry their category group for client-side drill-down. */
export const useCategoryBreakdown = (filter: ReportFilter, enabled = true) =>
  useQuery({
    queryKey: [REPORTS_QUERY_KEY, "category_breakdown", filter],
    enabled,
    meta: { errorMessage: "Couldn't get the latest report" },
    queryFn: () =>
      invoke<CategoryBreakdownRow[]>(
        "category_breakdown",
        cashFlowReportArgs(filter),
      ),
  });

/** Per-currency, per-month income/expense nets for the trend chart. */
export const useMonthlyTotals = (filter: ReportFilter, enabled = true) =>
  useQuery({
    queryKey: [REPORTS_QUERY_KEY, "monthly_totals", filter],
    enabled,
    meta: { errorMessage: "Couldn't get the latest report" },
    queryFn: () =>
      invoke<MonthlyTotalRow[]>("monthly_totals", cashFlowReportArgs(filter)),
  });

/** Per-currency balance-over-time series (combined running balance of the
 *  selected accounts), bucketed adaptively by the backend from the range span.
 *  Ignores the cash-flow toggle and the group filter (balances are actual), so
 *  it's keyed without them and changing either never refetches this chart. */
export const useBalanceHistory = (
  { cash_flow: _cf, group_ids: _g, ...filter }: ReportFilter,
  enabled = true,
) =>
  useQuery({
    queryKey: [REPORTS_QUERY_KEY, "balance_history", filter],
    enabled,
    meta: { errorMessage: "Couldn't get the balance history" },
    queryFn: () =>
      invoke<BalanceHistorySeries[]>("balance_history", reportArgs(filter)),
  });

/** Net worth over time: one stackable series per account (crypto included),
 *  valued in the default currency. Like balance history it's the actual
 *  ledger, so the cash-flow toggle and group filter are keyed out. */
export const useNetWorthHistory = (
  { cash_flow: _cf, group_ids: _g, ...filter }: ReportFilter,
  enabled = true,
) =>
  useQuery({
    queryKey: [REPORTS_QUERY_KEY, "net_worth_history", filter],
    enabled,
    meta: { errorMessage: "Couldn't get the net worth history" },
    queryFn: () =>
      invoke<NetWorthHistory>("net_worth_history", reportArgs(filter)),
  });
