import { Group, Paper, Text, useMantineTheme } from "@mantine/core";
import { ExclamationTriangleIcon } from "@heroicons/react/24/outline";
import dayjs from "dayjs";
import { useMemo } from "react";
import {
  Area,
  AreaChart,
  CartesianGrid,
  Legend,
  ReferenceLine,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";

import type { NetWorthHistory } from "../../types";
import { formatMoney } from "../../utils/money";
import { compactMoney } from "./chartFormat";
import {
  accountColorKeys,
  buildNetWorthRows,
  seriesKey,
  type NetWorthRow,
} from "./netWorthData";

type Props = {
  history: NetWorthHistory;
};

/** Format a bucket-anchor date for the time axis, coarsening with the bucket
 *  (mirrors BalanceChart's tickLabel). */
const tickLabel = (t: number, bucket: NetWorthHistory["bucket"]): string =>
  dayjs(t).format(bucket === "month" ? "MMM YY" : "D MMM");

/** Per-account values plus the bolded net-worth total. The total comes from
 *  the pre-computed `total` on the row, never by re-summing recharts' payload
 *  (its order/duplication across stacks is a foot-gun). */
const NetWorthTooltip = ({
  active,
  payload,
  quote,
}: {
  active?: boolean;
  payload?: {
    name?: string | number;
    value?: number | string;
    color?: string;
    payload: NetWorthRow;
  }[];
  quote: string;
}) => {
  if (!active || !payload?.length) return null;
  const row = payload[0].payload;
  return (
    <Paper withBorder shadow="sm" p="xs" radius="sm">
      <Text size="sm" fw={600} mb={4}>
        {dayjs(row.t).format("D MMM YYYY")}
      </Text>
      {payload.map((entry) => (
        <Text size="sm" key={String(entry.name)} c={entry.color}>
          {entry.name}: {formatMoney(Number(entry.value ?? 0), quote)}
        </Text>
      ))}
      <Text size="sm" fw={600} mt={4}>
        Net worth: {formatMoney(row.total, quote)}
      </Text>
    </Paper>
  );
};

/** Net worth over time: every account as a stacked area, valued in the default
 *  currency. `stackOffset="sign"` stacks assets up from zero and liabilities
 *  (negative balances — credit cards, loans) down from it; an account crossing
 *  zero migrates between the stacks. Colours come from the account's kind
 *  (shared hue) with per-account shades — see netWorthData.ts. */
export const NetWorthChart = ({ history }: Props) => {
  const theme = useMantineTheme();
  const quote = history.quote_currency;

  const rows = useMemo(() => buildNetWorthRows(history), [history]);
  const colors = useMemo(
    () => accountColorKeys(history.series),
    [history.series],
  );
  const colorOf = (accountId: number): string => {
    const key = colors.get(accountId);
    return theme.colors[key?.hue ?? "gray"][key?.shade ?? 6];
  };

  return (
    <Paper withBorder p="md" radius="md">
      <Group justify="space-between" mb="sm" wrap="nowrap" align="center">
        <Text fw={600}>Net worth</Text>
        {/* Only shown when a crypto value was actually clamped — i.e. a holding
            predates the stored price history (~1 year on the free tier). Filling
            older rates into exchange_rates clears it. */}
        {history.rates_clamped && (
          <Group gap={4} wrap="nowrap" align="center">
            <ExclamationTriangleIcon
              style={{
                width: 14,
                height: 14,
                color: "var(--mantine-color-yellow-8)",
              }}
            />
            <Text size="xs" c="yellow.8">
              Some crypto predates available price data and is locked to the
              earliest known rate.
            </Text>
          </Group>
        )}
      </Group>
      {rows.length === 0 ? (
        <Text c="dimmed" size="sm">
          No transactions in this period.
        </Text>
      ) : (
        <ResponsiveContainer width="100%" height={340}>
          <AreaChart
            data={rows}
            stackOffset="sign"
            margin={{ top: 8, right: 8, left: 8, bottom: 4 }}
          >
            <CartesianGrid strokeDasharray="3 3" vertical={false} />
            <XAxis
              dataKey="t"
              type="number"
              scale="time"
              domain={["dataMin", "dataMax"]}
              tick={{ fontSize: 12 }}
              tickFormatter={(t: number) => tickLabel(t, history.bucket)}
            />
            <YAxis
              tick={{ fontSize: 12 }}
              tickFormatter={(v: number) => compactMoney(v, quote)}
              width={64}
            />
            {/* Baseline between the asset and liability stacks. */}
            <ReferenceLine y={0} stroke={theme.colors.gray[5]} />
            <Tooltip
              content={<NetWorthTooltip quote={quote} />}
              cursor={false}
            />
            <Legend />
            {history.series.map((s) => (
              <Area
                key={s.account_id}
                name={s.account_name}
                dataKey={seriesKey(s.account_id)}
                stackId="net"
                type="monotone"
                stroke={colorOf(s.account_id)}
                fill={colorOf(s.account_id)}
                fillOpacity={0.55}
                dot={false}
                isAnimationActive={false}
              />
            ))}
          </AreaChart>
        </ResponsiveContainer>
      )}
    </Paper>
  );
};
