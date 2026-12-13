import { useState } from "react";
import { Alert, Badge, Group, Loader, Stack, Table, Text } from "@mantine/core";

import { useCategories } from "../api/categories";
import { useFormatDate } from "../contexts/SettingsProvider";
import { formatAmount } from "../utils/money";
import type { RuleChange } from "../types";
import { Pager } from "./Pager";

const PAGE_SIZE = 10;

type Props = {
  changes: RuleChange[];
  loading?: boolean;
  /** Shown when there are no changes (and not loading). */
  emptyLabel?: string;
};

/** A read-only "what would change" table for an apply: date, description, amount, and
 *  the category before → after. Amounts are plain decimals (changes can span
 *  accounts/currencies).
 *
 *  Pagination here is *client-side*, unlike {@link TransactionPreview} which
 *  pages server-side. The reason: a rule preview isn't a SQL filter — the
 *  backend has to evaluate the whole rule tree over every transaction to know
 *  the full set of changes (and the count, and what to apply on save), so it
 *  already returns the complete array. There's nothing for the DB to LIMIT;
 *  paging only trims what we *render*, which we can do just as well in memory. */
export const RuleChangesPreview = ({ changes, loading, emptyLabel }: Props) => {
  // No `= []` default on the categories read: an empty array is
  // indistinguishable from loading/errored, and the change rows are only
  // meaningful with real category names (the before→after badges). Gate the
  // body on this below and read `.data` only once it's present.
  const categoriesQuery = useCategories();
  const formatDate = useFormatDate();

  // Reset to the first page whenever a fresh preview arrives (the array is
  // recomputed and replaced on each re-preview). Adjusted during render rather
  // than in an effect.
  const [page, setPage] = useState(0);
  const [prevChanges, setPrevChanges] = useState(changes);
  if (changes !== prevChanges) {
    setPrevChanges(changes);
    setPage(0);
  }

  if (loading) {
    return (
      <Group gap="xs">
        <Loader size="sm" />
        <Text size="sm" c="dimmed">
          Checking what would change…
        </Text>
      </Group>
    );
  }

  if (changes.length === 0) {
    return (
      <Text size="sm" c="dimmed">
        {emptyLabel ?? "No transactions would change."}
      </Text>
    );
  }

  // The badges name each category by id; without the resolved category list they
  // would all read "?", so gate the table on it. Placed after the genuine-empty
  // branch so an empty preview never waits on categories. isLoadingError (not
  // isError): a failed background refetch keeps cached names and toasts instead.
  if (categoriesQuery.isLoadingError) {
    return (
      <Alert color="red" title="Couldn't load categories">
        Category names couldn't be loaded, so these changes can't be shown.
      </Alert>
    );
  }
  if (!categoriesQuery.data) {
    return (
      <Group gap="xs">
        <Loader size="sm" />
        <Text size="sm" c="dimmed">
          Loading categories…
        </Text>
      </Group>
    );
  }

  // Categories are proven present now — read `.data` directly, no `[]` fallback.
  const name = new Map(categoriesQuery.data.map((c) => [c.id, c.name]));
  const start = page * PAGE_SIZE;
  const pageRows = changes.slice(start, start + PAGE_SIZE);

  return (
    // Pager above the table so a short last page doesn't shift it around. Only
    // PAGE_SIZE rows render at a time, so no vertical scroll — just horizontal
    // if the columns get cramped.
    <Stack gap="xs">
      <Text size="sm" fw={500}>
        {changes.length} transaction{changes.length === 1 ? "" : "s"} would
        change:
      </Text>
      {changes.length > PAGE_SIZE && (
        <Pager
          page={page}
          pageSize={PAGE_SIZE}
          total={changes.length}
          onPrev={() => setPage((p) => p - 1)}
          onNext={() => setPage((p) => p + 1)}
        />
      )}
      <Table.ScrollContainer minWidth={460}>
        <Table highlightOnHover>
          <Table.Thead>
            <Table.Tr>
              <Table.Th>Date</Table.Th>
              <Table.Th>Description</Table.Th>
              <Table.Th ta="right">Amount</Table.Th>
              <Table.Th>Category</Table.Th>
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {pageRows.map((ch) => (
              <Table.Tr key={ch.transaction_id}>
                <Table.Td>
                  <Text size="sm">{formatDate(ch.date)}</Text>
                </Table.Td>
                <Table.Td>
                  <Text size="sm">{ch.description ?? ""}</Text>
                </Table.Td>
                <Table.Td ta="right">
                  <Text size="sm">{formatAmount(ch.amount)}</Text>
                </Table.Td>
                <Table.Td>
                  <Group gap={6} wrap="nowrap">
                    <Badge variant="light" color="gray" size="sm">
                      {ch.from_category_id != null
                        ? name.get(ch.from_category_id) ?? "?"
                        : "Uncategorised"}
                    </Badge>
                    <Text size="sm" c="dimmed">
                      →
                    </Text>
                    <Badge variant="light" color="grape" size="sm">
                      {name.get(ch.to_category_id) ?? "?"}
                    </Badge>
                  </Group>
                </Table.Td>
              </Table.Tr>
            ))}
          </Table.Tbody>
        </Table>
      </Table.ScrollContainer>
    </Stack>
  );
};
