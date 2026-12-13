import { useState } from "react";
import { Center, Loader, Stack, Table, Text } from "@mantine/core";

import { useAccounts } from "../../api/accounts";
import { useCategories } from "../../api/categories";
import { useTransactionsPage } from "../../api/transactions";
import {
  SortHeader,
  type SortState,
} from "../../containers/DataTable/SortHeader";
import { useFormatDate } from "../../contexts/SettingsProvider";
import type { TransactionFilter, TransactionSortColumn } from "../../types";
import { formatMoney } from "../../utils/money";
import { ErrorScreen } from "../ErrorScreen";
import { Pager } from "../Pager";

type Props = {
  /** What to show. Account(s) / date-range / category / search are all honoured
   *  server-side. */
  filter: TransactionFilter;
  /** Rows per page (default 10). */
  pageSize?: number;
  /** Shown when the filter matches nothing (and the query has resolved). */
  emptyLabel?: string;
  /** Initial sort column + direction (default newest date first). */
  initialSort?: SortState<TransactionSortColumn>;
};

/** A reusable, read-only, server-paged peek at transactions. Drop it anywhere
 *  with a filter and it owns its own sort + pagination — no editing, no forms,
 *  so it stays cheap to render regardless of how many rows match. Currency is
 *  per-row (looked up via the account), so a multi-currency filter still labels
 *  each amount correctly. */
export const TransactionPreview = ({
  filter,
  pageSize = 10,
  emptyLabel,
  initialSort = { col: "date", direction: "desc" },
}: Props) => {
  const [sort, setSort] = useState<SortState<TransactionSortColumn>>(initialSort);
  const [page, setPage] = useState(0);
  const formatDate = useFormatDate();
  // Accounts + categories drive the per-row currency and category-name lookups.
  // A cold failure of either would silently mislabel every row (no currency
  // symbol, everything "Uncategorised"), so they gate the preview alongside the
  // page query rather than degrading in place. Deliberately no `= []` default:
  // an empty array is indistinguishable from loading/errored, so we read `.data`
  // only after the gates below prove it's present.
  const accountsQuery = useAccounts();
  const categoriesQuery = useCategories();

  // The current offset may not exist in a fresh result set, so jump back to the
  // first page whenever the filter or sort changes. Done during render (rather
  // than in an effect) so the reset and the query fire in the same pass.
  const resetKey = `${JSON.stringify(filter)}|${sort.col}|${sort.direction}`;
  const [prevResetKey, setPrevResetKey] = useState(resetKey);
  if (resetKey !== prevResetKey) {
    setPrevResetKey(resetKey);
    setPage(0);
  }

  const {
    data,
    // Cold-load failure only — a failed background refetch keeps cached data and
    // toasts instead (see main.tsx's QueryCache.onError).
    isLoadingError,
    error,
    refetch,
  } = useTransactionsPage({
    ...filter,
    sort: sort.col,
    dir: sort.direction,
    limit: pageSize,
    offset: page * pageSize,
  });

  // Toggle direction on the active column; new columns default to the most
  // useful direction (newest dates / biggest amounts first, names A→Z).
  const onSort = (col: TransactionSortColumn) =>
    setSort((s) =>
      s.col === col
        ? { col, direction: s.direction === "asc" ? "desc" : "asc" }
        : {
            col,
            direction: col === "date" || col === "amount" ? "desc" : "asc",
          },
    );

  // A failed cold load must never read as "no transactions" — surface the error
  // (and let the user retry) instead of an empty state. Ordered ahead of the
  // pending/empty checks per the read-state convention (CLAUDE.md).
  if (isLoadingError || accountsQuery.isLoadingError || categoriesQuery.isLoadingError) {
    return (
      <ErrorScreen
        error={error ?? accountsQuery.error ?? categoriesQuery.error}
        title="Couldn't load transactions"
        onRetry={() => {
          void refetch();
          void accountsQuery.refetch();
          void categoriesQuery.refetch();
        }}
      />
    );
  }

  // Any read without data yet is still loading (cold load; the page query keeps
  // its previous page across a refetch, so this only trips on a genuine first
  // load). Never fall through to "no transactions" while a read is unresolved.
  if (!data || !accountsQuery.data || !categoriesQuery.data) {
    return (
      <Center py="lg">
        <Loader size="sm" />
      </Center>
    );
  }

  // Every read is now proven present — read `.data` directly, no `[]` fallback.
  const accountsById = new Map(accountsQuery.data.map((a) => [a.id, a]));
  const categoriesById = new Map(categoriesQuery.data.map((c) => [c.id, c]));
  const { rows, total } = data;

  if (total === 0) {
    return (
      <Text size="sm" c="dimmed">
        {emptyLabel ?? "No transactions."}
      </Text>
    );
  }

  return (
    // Pager sits above the table so a short last page doesn't shift it around.
    // Only ~`pageSize` rows render, so no vertical scroll is needed — the
    // container scrolls horizontally if the columns get cramped.
    <Stack gap="xs">
      <Pager
        page={page}
        pageSize={pageSize}
        total={total}
        onPrev={() => setPage((p) => p - 1)}
        onNext={() => setPage((p) => p + 1)}
      />
      <Table.ScrollContainer minWidth={560}>
        <Table highlightOnHover>
          <Table.Thead>
            <Table.Tr>
              <SortHeader label="Date" col="date" sort={sort} onClick={onSort} />
              <SortHeader
                label="Description"
                col="description"
                sort={sort}
                onClick={onSort}
              />
              <SortHeader
                label="Category"
                col="category"
                sort={sort}
                onClick={onSort}
              />
              <SortHeader
                label="Amount"
                col="amount"
                sort={sort}
                onClick={onSort}
                align="right"
              />
              <Table.Th>Notes</Table.Th>
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {rows.map((t) => {
              const currency = accountsById.get(t.account_id)?.currency;
              const category =
                t.category_id != null ? categoriesById.get(t.category_id) : null;
              return (
                <Table.Tr key={t.id}>
                  <Table.Td>
                    <Text size="sm">{formatDate(t.date)}</Text>
                  </Table.Td>
                  <Table.Td>
                    <Text size="sm">{t.description ?? ""}</Text>
                  </Table.Td>
                  <Table.Td>
                    <Text size="sm" c={category ? undefined : "dimmed"}>
                      {category?.name ?? "Uncategorised"}
                    </Text>
                  </Table.Td>
                  <Table.Td ta="right">
                    <Text size="sm">{formatMoney(t.amount, currency)}</Text>
                  </Table.Td>
                  <Table.Td>
                    <Text size="sm" c="dimmed" lineClamp={1}>
                      {t.notes ?? ""}
                    </Text>
                  </Table.Td>
                </Table.Tr>
              );
            })}
          </Table.Tbody>
        </Table>
      </Table.ScrollContainer>
    </Stack>
  );
};
