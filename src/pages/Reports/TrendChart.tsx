import { Paper, Text, useMantineTheme } from "@mantine/core";
import {
  Bar,
  BarChart,
  CartesianGrid,
  Legend,
  ReferenceArea,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";

import type { MonthlyTotalRow } from "../../types";
import { formatMoney } from "../../utils/money";
import { compactMoney, monthLabel } from "./chartFormat";
import { monthSyncMethod, reportsSyncId } from "./chartSync";
import { HOVER_BAND } from "./hoverBand";

type Props = {
  currency: string;
  rows: MonthlyTotalRow[];
  /** Month to highlight (`YYYY-MM`), shared across the three charts, or null. */
  activeMonth: string | null;
  /** Report the hovered month up so the other two charts highlight it too. */
  onHoverMonth: (month: string | null) => void;
};

type TrendDatum = {
  month: string;
  income: number;
  expense: number;
  net: number;
};

/** Tooltip contents: income, expenses, and — the addition — the net between
 *  them, so a month reads as "kept vs. spent" at a glance. `net = income −
 *  expense` matches the savings-rate numerator (expense is a positive spending
 *  magnitude). Colours the net green/red by sign. */
const TrendTooltip = ({
  active,
  payload,
  currency,
}: {
  active?: boolean;
  payload?: { payload: TrendDatum }[];
  currency: string;
}) => {
  const theme = useMantineTheme();
  if (!active || !payload?.length) return null;
  const row = payload[0].payload;
  const netColor =
    row.net > 0 ? theme.colors.teal[6] : row.net < 0 ? theme.colors.red[6] : undefined;
  return (
    <Paper withBorder shadow="sm" p="xs" radius="sm">
      <Text size="sm" fw={600} mb={4}>
        {monthLabel(row.month)}
      </Text>
      <Text size="sm" c={theme.colors.teal[6]}>
        Income: {formatMoney(row.income, currency)}
      </Text>
      <Text size="sm" c={theme.colors.red[6]}>
        Expenses: {formatMoney(row.expense, currency)}
      </Text>
      <Text size="sm" fw={600} c={netColor} mt={4}>
        Net: {formatMoney(row.net, currency)}
      </Text>
    </Paper>
  );
};

/** Income vs expenses over time: one pair of bars per calendar month. Rows
 *  arrive oldest-first from the backend, so the months read left-to-right.
 *  Values are signed nets — a refund-heavy month renders below the axis. */
export const TrendChart = ({
  currency,
  rows,
  activeMonth,
  onHoverMonth,
}: Props) => {
  const theme = useMantineTheme();
  const inColor = theme.colors.teal[6];
  const outColor = theme.colors.red[6];

  const data: TrendDatum[] = rows.map((r) => ({
    month: r.month,
    income: r.income,
    expense: r.expense,
    net: r.income - r.expense,
  }));

  return (
    <Paper withBorder p="md" radius="md">
      <Text fw={600} mb="sm">
        Income vs expenses
      </Text>
      {data.length === 0 ? (
        <Text c="dimmed" size="sm">
          No transactions in this period.
        </Text>
      ) : (
        <ResponsiveContainer width="100%" height={280}>
          <BarChart
            data={data}
            margin={{ top: 8, right: 8, left: 8, bottom: 4 }}
            syncId={reportsSyncId(currency)}
            syncMethod={monthSyncMethod}
            onMouseMove={(s) =>
              onHoverMonth(
                typeof s?.activeLabel === "string" ? s.activeLabel : null,
              )
            }
            onMouseLeave={() => onHoverMonth(null)}
          >
            <CartesianGrid strokeDasharray="3 3" vertical={false} />
            {activeMonth && (
              <ReferenceArea x1={activeMonth} x2={activeMonth} {...HOVER_BAND} />
            )}
            <XAxis
              dataKey="month"
              tickFormatter={monthLabel}
              tick={{ fontSize: 12 }}
            />
            <YAxis
              tick={{ fontSize: 12 }}
              tickFormatter={(v: number) => compactMoney(v, currency)}
              width={64}
            />
            <Tooltip content={<TrendTooltip currency={currency} />} cursor={false} />
            <Legend />
            <Bar name="Income" dataKey="income" fill={inColor} radius={[4, 4, 0, 0]} />
            <Bar name="Expenses" dataKey="expense" fill={outColor} radius={[4, 4, 0, 0]} />
          </BarChart>
        </ResponsiveContainer>
      )}
    </Paper>
  );
};
