import { Group, Paper, Text, useMantineTheme } from "@mantine/core";
import dayjs from "dayjs";
import { useMemo } from "react";
import {
  CartesianGrid,
  Line,
  LineChart,
  ReferenceArea,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";

import type { BalanceHistorySeries } from "../../types";
import { formatMoney } from "../../utils/money";
import { compactMoney } from "./chartFormat";
import { monthBoundsMs, monthSyncMethod, reportsSyncId } from "./chartSync";
import { HOVER_BAND } from "./hoverBand";
import { projectBalance } from "./projection";

type Props = {
  currency: string;
  series: BalanceHistorySeries | null;
  /** Month to highlight (`YYYY-MM`) when one of the monthly charts is hovered, or
   *  null. This chart doesn't set it — hovering the balance line itself shows no
   *  band (a daily point isn't a clean month), only the synced tooltips. */
  activeMonth: string | null;
};

const DAY_MS = 24 * 60 * 60 * 1000;

/** Format a bucket-anchor date for the time axis, coarsening with the bucket so
 *  the ticks stay legible. */
const tickLabel = (t: number, bucket: BalanceHistorySeries["bucket"]): string =>
  dayjs(t).format(bucket === "month" ? "MMM YY" : "D MMM");

/** Balance over time: the combined running balance of the selected accounts as a
 *  solid line, with a dashed straight-line trend projection continuing from the
 *  last point. Plotted on a real time axis so actual and projected share scale. */
export const BalanceChart = ({ currency, series, activeMonth }: Props) => {
  const theme = useMantineTheme();
  const lineColor = theme.colors.blue[6];
  const projColor = theme.colors.gray[5];

  const bucket = series?.bucket ?? "day";
  const projection = useMemo(
    () => projectBalance(series?.points ?? []),
    [series],
  );

  // Merge actual + projected onto one time axis. The anchor point (last actual)
  // carries both keys so the two lines meet with no visible gap. The projection
  // is drawn *compressed* — capped to about a third of the history's own span —
  // so this chart stays roughly month-aligned with the two below it and its (up
  // to 5-year) trend line doesn't dwarf the actual data. The projection is the
  // deliberate exception to the alignment; the "reaches $0 around…" caption
  // still reports the true, uncapped crossing.
  const data = useMemo(() => {
    const byT = new Map<
      number,
      { t: number; actual?: number; projected?: number }
    >();
    const actualTs: number[] = [];
    for (const p of series?.points ?? []) {
      const t = dayjs(p.date).valueOf();
      actualTs.push(t);
      byT.set(t, { t, actual: p.balance });
    }
    const actualSpan =
      actualTs.length > 1 ? Math.max(...actualTs) - Math.min(...actualTs) : 0;
    const capMs = Math.max(actualSpan / 3, DAY_MS * 14);

    if (projection.points.length >= 2) {
      const [a, b] = projection.points;
      const aT = dayjs(a.date).valueOf();
      const bT = dayjs(b.date).valueOf();
      const endT = Math.min(bT, aT + capMs);
      const frac = bT > aT ? (endT - aT) / (bT - aT) : 0;
      const endBal = Math.round(a.balance + (b.balance - a.balance) * frac);
      for (const pt of [
        { t: aT, balance: a.balance },
        { t: endT, balance: endBal },
      ]) {
        const existing = byT.get(pt.t) ?? { t: pt.t };
        existing.projected = pt.balance;
        byT.set(pt.t, existing);
      }
    }
    return [...byT.values()].sort((a, b) => a.t - b.t);
  }, [series, projection]);

  // The highlight band spans the whole hovered calendar month (start→end), not a
  // fixed width around a point, so it lines up with the month it represents.
  const band = activeMonth ? monthBoundsMs(activeMonth) : null;

  const caption = useMemo(() => {
    if (projection.ratePerMonth == null) return null;
    const rate = projection.ratePerMonth;
    const sign = rate > 0 ? "+" : rate < 0 ? "−" : "";
    const rateStr = `${sign}${formatMoney(Math.abs(rate), currency)}/mo`;
    const cross = projection.zeroCrossing
      ? ` · reaches ${formatMoney(0, currency)} around ${dayjs(
          projection.zeroCrossing,
        ).format("MMM YYYY")}`
      : "";
    return `Trend: ${rateStr}${cross}`;
  }, [projection, currency]);

  return (
    <Paper withBorder p="md" radius="md">
      <Group justify="space-between" mb="sm" wrap="nowrap">
        <Text fw={600}>Balance over time</Text>
        {caption && (
          <Text size="sm" c="dimmed">
            {caption}
          </Text>
        )}
      </Group>
      {data.length === 0 ? (
        <Text c="dimmed" size="sm">
          No transactions in this period.
        </Text>
      ) : (
        <ResponsiveContainer width="100%" height={280}>
          <LineChart
            data={data}
            margin={{ top: 8, right: 8, left: 8, bottom: 4 }}
            syncId={reportsSyncId(currency)}
            syncMethod={monthSyncMethod}
          >
            <CartesianGrid strokeDasharray="3 3" vertical={false} />
            {band && <ReferenceArea x1={band[0]} x2={band[1]} {...HOVER_BAND} />}
            <XAxis
              dataKey="t"
              type="number"
              scale="time"
              domain={["dataMin", "dataMax"]}
              tick={{ fontSize: 12 }}
              tickFormatter={(t: number) => tickLabel(t, bucket)}
            />
            <YAxis
              tick={{ fontSize: 12 }}
              tickFormatter={(v: number) => compactMoney(v, currency)}
              width={64}
            />
            <Tooltip
              labelFormatter={(t) => dayjs(Number(t)).format("D MMM YYYY")}
              formatter={(v: unknown) => formatMoney(Number(v), currency)}
              cursor={false}
            />
            <Line
              name="Balance"
              type="monotone"
              dataKey="actual"
              stroke={lineColor}
              strokeWidth={2}
              dot={false}
              connectNulls
            />
            <Line
              name="Projected"
              type="linear"
              dataKey="projected"
              stroke={projColor}
              strokeWidth={2}
              strokeDasharray="5 4"
              dot={false}
              connectNulls
            />
          </LineChart>
        </ResponsiveContainer>
      )}
    </Paper>
  );
};
