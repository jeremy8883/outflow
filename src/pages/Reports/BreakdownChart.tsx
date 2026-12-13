import {
  Anchor,
  Group,
  Paper,
  SegmentedControl,
  Stack,
  Text,
  useMantineTheme,
} from "@mantine/core";
import { ChevronRightIcon } from "@heroicons/react/24/outline";
import { useState } from "react";
import {
  Bar,
  BarChart,
  CartesianGrid,
  LabelList,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import type { MouseHandlerDataParam } from "recharts";

import { TransactionPreview } from "../../components/TransactionPreview";
import type { CategoryBreakdownRow } from "../../types";
import { formatMoney } from "../../utils/money";
import type { Direction, Drill } from "./breakdownBars";
import { categoryBars, groupBars } from "./breakdownBars";
import { compactMoney } from "./chartFormat";
import { useReportFilter } from "./reportFilters";

type Props = {
  currency: string;
  rows: CategoryBreakdownRow[];
};

/** A category the user picked at the drilled-in level to preview its
 *  transactions. `id` is null for the uncategorised bucket. */
type SelectedCategory = { id: number | null; name: string } | null;

/** Expenses/income broken down by category group, with click-to-drill into the
 *  categories inside a group. A segmented control flips between the expense and
 *  income views (driven by category `kind`, not transaction sign — see
 *  `breakdownBars.ts`); values are signed nets, so a refund-heavy category
 *  renders as a leftward bar. */
export const BreakdownChart = ({ currency, rows }: Props) => {
  const theme = useMantineTheme();
  const reportFilter = useReportFilter();
  const [direction, setDirection] = useState<Direction>("expense");
  const [drill, setDrill] = useState<Drill>(null);
  const [selected, setSelected] = useState<SelectedCategory>(null);

  // The selected category only makes sense within the current drill/direction,
  // so clear it whenever either changes (drilling out, switching groups, or
  // flipping spending↔income). Adjusted during render rather than in an effect.
  const drillKey = `${direction}|${drill ? drill.id : "top"}`;
  const [prevDrillKey, setPrevDrillKey] = useState(drillKey);
  if (drillKey !== prevDrillKey) {
    setPrevDrillKey(drillKey);
    setSelected(null);
  }

  const color = direction === "expense" ? theme.colors.red[6] : theme.colors.teal[6];

  const bars = drill ? categoryBars(rows, drill, direction) : groupBars(rows, direction);
  const height = Math.max(160, bars.length * 40 + 48);

  return (
    <Paper withBorder p="md" radius="md">
      <Group justify="space-between" mb="sm" wrap="nowrap">
        <Group gap={4} wrap="nowrap">
          {drill ? (
            <>
              <Anchor size="sm" onClick={() => setDrill(null)}>
                All groups
              </Anchor>
              <ChevronRightIcon style={{ width: 14, height: 14, opacity: 0.5 }} />
              <Text size="sm" fw={600}>
                {drill.name}
              </Text>
            </>
          ) : (
            <Text fw={600}>By category</Text>
          )}
        </Group>
        <SegmentedControl
          size="xs"
          value={direction}
          onChange={(v) => {
            setDirection(v as Direction);
            setDrill(null);
          }}
          data={[
            { label: "Spending", value: "expense" },
            { label: "Income", value: "income" },
          ]}
        />
      </Group>

      {bars.length === 0 ? (
        <Text c="dimmed" size="sm">
          No {direction === "expense" ? "spending" : "income"} in this period.
        </Text>
      ) : (
          <ResponsiveContainer width="100%" height={height}>
            <BarChart
              data={bars}
              layout="vertical"
              margin={{ top: 4, right: 64, left: 8, bottom: 4 }}
              // Both levels are clickable now (drill into a group, or pick a
              // category to preview), so always show the pointer. `style` lands
              // on recharts' wrapper div, overriding its hardcoded
              // `cursor: default`.
              style={{ cursor: "pointer" }}
              // Handle the click at the chart level (not on the <Bar>) so the
              // *whole row* is clickable — small-value bars are otherwise nearly
              // impossible to hit. v3 reports the active row index, which we map
              // back to our bar data.
              onClick={(state: MouseHandlerDataParam) => {
                // v3 reports the active row as a string|number|null. Coerce, but
                // bail on null/NaN so a click in the empty margins doesn't act
                // on row 0.
                const raw = state.activeTooltipIndex;
                if (raw == null) return;
                const idx = Number(raw);
                const payload = Number.isInteger(idx) ? bars[idx] : undefined;
                if (!payload) return;
                if (drill) {
                  // Drilled-in: clicking a category bar previews its rows.
                  setSelected({
                    id: payload.categoryId ?? null,
                    name: payload.label,
                  });
                } else if (payload.drillTo) {
                  setDrill(payload.drillTo);
                }
              }}
            >
              <CartesianGrid strokeDasharray="3 3" horizontal={false} />
              <XAxis
                type="number"
                tick={{ fontSize: 12 }}
                tickFormatter={(v: number) => compactMoney(v, currency)}
              />
              <YAxis
                type="category"
                dataKey="label"
                width={150}
                tick={{ fontSize: 12 }}
              />
              <Tooltip
                formatter={(v: unknown) => formatMoney(Number(v), currency)}
                cursor={{ fill: "var(--mantine-color-default-hover)" }}
              />
              <Bar dataKey="value" fill={color} radius={[0, 4, 4, 0]}>
                <LabelList
                  dataKey="value"
                  position="right"
                  formatter={(v: unknown) => formatMoney(Number(v), currency)}
                  style={{ fontSize: 11, fill: theme.colors.gray[7] }}
                />
              </Bar>
            </BarChart>
          </ResponsiveContainer>
      )}

      {drill && bars.length > 0 && !selected && (
        <Text size="xs" c="dimmed" mt="xs">
          Click a category to preview its transactions.
        </Text>
      )}

      {drill && selected && (
        <Stack gap="xs" mt="md">
          <Group gap="xs" wrap="nowrap">
            <Text size="sm" fw={600}>
              {selected.name}
            </Text>
            <Anchor size="xs" onClick={() => setSelected(null)}>
              Clear
            </Anchor>
          </Group>
          {/* Filter by category + the report's accounts/date range, sorted
              biggest-amount-first. In the rare multi-currency "All accounts" view
              this isn't currency-scoped, so a category spanning currencies would
              list them together — each row is still labelled with its own
              currency. `exclude_investment` keeps the "All accounts" case in
              step with the breakdown itself, which never counts investment
              accounts. */}
          <TransactionPreview
            filter={{
              account_ids: reportFilter.account_ids,
              from: reportFilter.from,
              to: reportFilter.to,
              category_id: selected.id ?? undefined,
              uncategorized: selected.id === null ? true : undefined,
              exclude_investment: true,
            }}
            initialSort={{ col: "amount", direction: "desc" }}
          />
        </Stack>
      )}
    </Paper>
  );
};
