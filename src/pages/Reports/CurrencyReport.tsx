import { Badge, Group, Stack, Text } from "@mantine/core";
import { useState } from "react";

import type {
  BalanceHistorySeries,
  CategoryBreakdownRow,
  MonthlyTotalRow,
} from "../../types";
import { BalanceChart } from "./BalanceChart";
import { BreakdownChart } from "./BreakdownChart";
import { SavingsRateChart } from "./SavingsRateChart";
import { SummaryCards } from "./SummaryCards";
import { TrendChart } from "./TrendChart";

type Props = {
  currency: string;
  breakdown: CategoryBreakdownRow[];
  monthly: MonthlyTotalRow[];
  /** Combined balance-over-time series for this currency, or null if none. */
  balance: BalanceHistorySeries | null;
  /** Show the currency code as a heading — only when more than one currency is
   *  on screen (the "All accounts" multi-currency case). */
  showHeading: boolean;
};

/** Everything for a single currency: headline cards, balance over time, the
 *  income/expenses trend, savings rate, and the drill-down breakdown. One of
 *  these renders per currency so amounts are never summed across currencies. */
export const CurrencyReport = ({
  currency,
  breakdown,
  monthly,
  balance,
  showHeading,
}: Props) => {
  const income = breakdown.reduce((s, r) => s + r.income, 0);
  const expense = breakdown.reduce((s, r) => s + r.expense, 0);

  // Hovering any of the three time-series charts highlights the same month on the
  // others (a shaded band + synced tooltip). The active month is lifted here so
  // the charts stay in sync. With a single month on screen a band is pointless —
  // there's nothing to compare against — so the tooltips stay but the bands don't.
  const [activeMonth, setActiveMonth] = useState<string | null>(null);
  const showBands = new Set(monthly.map((r) => r.month)).size > 1;

  return (
    <Stack gap="md">
      {showHeading && (
        <Group gap="xs">
          <Badge variant="light" size="lg">
            {currency}
          </Badge>
          <Text c="dimmed" size="sm">
            shown separately — amounts aren't combined across currencies
          </Text>
        </Group>
      )}
      <SummaryCards currency={currency} income={income} expense={expense} />
      <BalanceChart
        currency={currency}
        series={balance}
        activeMonth={showBands ? activeMonth : null}
      />
      <TrendChart
        currency={currency}
        rows={monthly}
        activeMonth={showBands ? activeMonth : null}
        onHoverMonth={setActiveMonth}
      />
      <SavingsRateChart
        currency={currency}
        rows={monthly}
        activeMonth={showBands ? activeMonth : null}
        onHoverMonth={setActiveMonth}
      />
      <BreakdownChart currency={currency} rows={breakdown} />
    </Stack>
  );
};
