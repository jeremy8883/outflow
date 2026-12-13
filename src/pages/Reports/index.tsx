import {
  Center,
  Loader,
  SegmentedControl,
  Stack,
  Text,
  Title,
} from "@mantine/core";
import type { ReactNode } from "react";

import { useAccounts } from "../../api/accounts";
import {
  useBalanceHistory,
  useCategoryBreakdown,
  useMonthlyTotals,
  useNetWorthHistory,
} from "../../api/reports";
import { ErrorScreen } from "../../components/ErrorScreen";
import { LoadingScreen } from "../../components/LoadingScreen";
import { useSetSearchParam } from "../../utils/routing";
import { CurrencyReport } from "./CurrencyReport";
import { NetWorthChart } from "./NetWorthChart";
import { ReportsFilters } from "./ReportsFilters";
import { useReportFilter, useReportView, VIEW_KEY } from "./reportFilters";

export const ReportsPage = () => {
  const filter = useReportFilter();
  const view = useReportView();
  const setParam = useSetSearchParam();
  // No `= []` defaults: an empty array is indistinguishable from loading/errored.
  // We read each query's `.data` only after the gates below prove it's present.
  // Only the visible view's queries are enabled; a disabled query sits in
  // `isPending` forever, so each branch below consults only its own queries.
  const accountsQuery = useAccounts();
  const breakdownQuery = useCategoryBreakdown(filter, view === "cash-flow");
  const monthlyQuery = useMonthlyTotals(filter, view === "cash-flow");
  const balanceQuery = useBalanceHistory(filter, view === "cash-flow");
  const netWorthQuery = useNetWorthHistory(filter, view === "net-worth");

  // Accounts anchor the whole page (heading, empty-state, filters) — a cold
  // failure surfaces the error; while it's loading we don't yet know whether any
  // exist, so a loader rather than a flashed "no accounts". isLoadingError (not
  // isError): a failed *background* refetch keeps the cached view and toasts
  // instead (see main.tsx's QueryCache.onError).
  if (accountsQuery.isLoadingError) {
    return (
      <ErrorScreen
        error={accountsQuery.error}
        title="Couldn't load your accounts"
        onRetry={() => void accountsQuery.refetch()}
      />
    );
  }
  if (!accountsQuery.data) {
    return <LoadingScreen />;
  }
  const accounts = accountsQuery.data;

  // The heading: "All accounts" (none selected), the account's own name (exactly
  // one), or "N accounts" otherwise.
  const ids = filter.account_ids;
  const heading =
    ids.length === 0
      ? "All accounts"
      : ids.length === 1
        ? (accounts.find((a) => a.id === ids[0])?.name ?? "1 account")
        : `${ids.length} accounts`;

  let reportsNode: ReactNode;
  if (view === "net-worth") {
    // The net-worth view gates on its one query.
    if (netWorthQuery.isLoadingError) {
      reportsNode = (
        <ErrorScreen
          error={netWorthQuery.error}
          title="Couldn't load the net worth report"
          onRetry={() => void netWorthQuery.refetch()}
        />
      );
    } else if (!netWorthQuery.data) {
      reportsNode = (
        <Center pt={60}>
          <Loader />
        </Center>
      );
    } else if (netWorthQuery.data.series.length === 0) {
      reportsNode = (
        <Text c="dimmed" pt="md">
          No transactions in this period.
        </Text>
      );
    } else {
      reportsNode = <NetWorthChart history={netWorthQuery.data} />;
    }
  } else if (
    // The three cash-flow datasets share one gate: any cold failure shows the
    // error, any unresolved read shows the loader, and only once all three are
    // present do we derive the currency list (never from a defaulted empty
    // array).
    breakdownQuery.isLoadingError ||
    monthlyQuery.isLoadingError ||
    balanceQuery.isLoadingError
  ) {
    reportsNode = (
      <ErrorScreen
        error={breakdownQuery.error ?? monthlyQuery.error ?? balanceQuery.error}
        title="Couldn't load this report"
        onRetry={() => {
          void breakdownQuery.refetch();
          void monthlyQuery.refetch();
          void balanceQuery.refetch();
        }}
      />
    );
  } else if (
    !breakdownQuery.data ||
    !monthlyQuery.data ||
    !balanceQuery.data
  ) {
    reportsNode = (
      <Center pt={60}>
        <Loader />
      </Center>
    );
  } else {
    const breakdown = breakdownQuery.data;
    const monthly = monthlyQuery.data;
    const balanceHistory = balanceQuery.data;

    // Currencies present across any dataset, sorted for stable ordering. With a
    // single account this is one currency; "All accounts" can surface several.
    const currencies = [
      ...new Set([
        ...breakdown.map((r) => r.currency),
        ...monthly.map((r) => r.currency),
        ...balanceHistory.map((s) => s.currency),
      ]),
    ].sort();

    reportsNode =
      currencies.length === 0 ? (
        <Text c="dimmed" pt="md">
          No transactions in this period.
        </Text>
      ) : (
        <Stack gap="xl">
          {currencies.map((currency) => (
            <CurrencyReport
              key={currency}
              currency={currency}
              breakdown={breakdown.filter((r) => r.currency === currency)}
              monthly={monthly.filter((r) => r.currency === currency)}
              balance={
                balanceHistory.find((s) => s.currency === currency) ?? null
              }
              showHeading={currencies.length > 1}
            />
          ))}
        </Stack>
      );
  }

  return (
    <Stack gap="lg">
      <Title order={3}>{heading}</Title>

      {accounts.length === 0 ? (
        <EmptyAccountsState />
      ) : (
        <>
          <ReportsFilters view={view} />
          <SegmentedControl
            value={view}
            onChange={(v) =>
              // Cash flow is the default view, so it never appears in the URL.
              setParam(VIEW_KEY, v === "cash-flow" ? null : v)
            }
            data={[
              { value: "cash-flow", label: "Cash flow" },
              { value: "net-worth", label: "Net worth" },
            ]}
            w="fit-content"
          />
          {reportsNode}
        </>
      )}
    </Stack>
  );
};

const EmptyAccountsState = () => (
  <Stack align="center" gap="md" pt={80}>
    <Title order={3}>No accounts yet</Title>
    <Text c="dimmed" maw={420} ta="center">
      Add an account on the Transactions page, then import or enter transactions
      to see where your money goes.
    </Text>
  </Stack>
);
