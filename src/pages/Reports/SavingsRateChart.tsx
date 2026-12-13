import { Paper, Text, useMantineTheme } from "@mantine/core";
import {
  CartesianGrid,
  Line,
  LineChart,
  ReferenceArea,
  ReferenceLine,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";

import type { MonthlyTotalRow } from "../../types";
import { monthLabel } from "./chartFormat";
import { monthSyncMethod, reportsSyncId } from "./chartSync";
import { HOVER_BAND } from "./hoverBand";
import { savingsRate } from "./savings";

type Props = {
  currency: string;
  rows: MonthlyTotalRow[];
  /** Month to highlight (`YYYY-MM`), shared across the three charts, or null. */
  activeMonth: string | null;
  /** Report the hovered month up so the other two charts highlight it too. */
  onHoverMonth: (month: string | null) => void;
};

/** Savings rate per month: net (income − spending) as a percentage of income.
 *  Positive means money kept, negative means spending outran income. Months with
 *  no income have an undefined rate: they stay on the axis (so it lines up with
 *  the income-vs-expenses chart above) but plot as a gap in the line. */
export const SavingsRateChart = ({
  currency,
  rows,
  activeMonth,
  onHoverMonth,
}: Props) => {
  const theme = useMantineTheme();
  const rateByMonth = new Map(savingsRate(rows).map((r) => [r.month, r.rate]));
  const data = rows.map((r) => ({
    month: r.month,
    rate: rateByMonth.get(r.month) ?? null,
  }));

  return (
    <Paper withBorder p="md" radius="md">
      <Text fw={600} mb="sm">
        Savings rate
      </Text>
      {rateByMonth.size === 0 ? (
        <Text c="dimmed" size="sm">
          No income in this period to measure against.
        </Text>
      ) : (
        <ResponsiveContainer width="100%" height={240}>
          <LineChart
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
              // Breathing room so the first/last dots aren't jammed against the
              // axis edges.
              padding={{ left: 16, right: 16 }}
            />
            <YAxis
              tick={{ fontSize: 12 }}
              tickFormatter={(v: number) => `${v}%`}
              width={64}
            />
            <Tooltip
              labelFormatter={(m) => monthLabel(String(m))}
              formatter={(v: unknown) => (v == null ? "—" : `${Number(v)}%`)}
              cursor={false}
            />
            <ReferenceLine y={0} stroke="var(--mantine-color-dimmed)" />
            <Line
              name="Savings rate"
              type="monotone"
              dataKey="rate"
              stroke={theme.colors.teal[6]}
              strokeWidth={2}
              dot={{ r: 2 }}
            />
          </LineChart>
        </ResponsiveContainer>
      )}
    </Paper>
  );
};
