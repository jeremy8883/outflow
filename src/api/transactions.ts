import { invoke } from "./bridge";
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import type {
  Transaction,
  TransactionFields,
  TransactionFilter,
  TransactionPage,
  TransactionSortColumn,
} from "../types";

const TRANSACTIONS_QUERY_KEY = "transactions" as const;

/** One-shot (non-hook) fetch of the filtered flat list. The CSV export uses it
 *  to pull an account's full ledger at click time — outside the query cache,
 *  since the result is consumed once and would only evict the view's entry. */
export const fetchTransactions = (filter: TransactionFilter) =>
  invoke<Transaction[]>("list_transactions", {
    accountId: filter.account_id ?? null,
    from: filter.from ?? null,
    to: filter.to ?? null,
    categoryId: filter.category_id ?? null,
    uncategorized: filter.uncategorized ?? null,
    search: filter.search ?? null,
    minAmount: filter.min_amount ?? null,
    maxAmount: filter.max_amount ?? null,
    excludeInvestment: filter.exclude_investment ?? false,
  });

export const useTransactions = (filter: TransactionFilter) =>
  useQuery({
    queryKey: [TRANSACTIONS_QUERY_KEY, filter],
    meta: { errorMessage: "Couldn't get the latest transactions" },
    queryFn: () => fetchTransactions(filter),
  });

export type TransactionPageParams = TransactionFilter & {
  sort?: TransactionSortColumn;
  dir?: "asc" | "desc";
  limit: number;
  offset: number;
};

/** A single server-paged, sorted slice of the filtered transactions. Keeps the
 *  previous page on screen while the next loads so the pager doesn't flicker. */
export const useTransactionsPage = (params: TransactionPageParams) =>
  useQuery({
    queryKey: [TRANSACTIONS_QUERY_KEY, "page", params],
    meta: { errorMessage: "Couldn't get the latest transactions" },
    placeholderData: keepPreviousData,
    queryFn: () =>
      invoke<TransactionPage>("list_transactions_page", {
        accountId: params.account_id ?? null,
        accountIds: params.account_ids ?? [],
        from: params.from ?? null,
        to: params.to ?? null,
        categoryId: params.category_id ?? null,
        uncategorized: params.uncategorized ?? null,
        search: params.search ?? null,
        minAmount: params.min_amount ?? null,
        maxAmount: params.max_amount ?? null,
        excludeInvestment: params.exclude_investment ?? false,
        sort: params.sort ?? null,
        dir: params.dir ?? null,
        limit: params.limit,
        offset: params.offset,
      }),
  });

export const useCreateTransaction = () =>
  useApiMutation((fields: TransactionFields) =>
    invoke<Transaction>("create_transaction", { fields }),
  );

// Replace a single transaction by id within a cached flat list.
const replaceInList = (list: Transaction[], updated: Transaction) =>
  list.some((t) => t.id === updated.id)
    ? list.map((t) => (t.id === updated.id ? updated : t))
    : list;

// Editing a cell is the grid's hottest path — over a long ledger the default
// "invalidate everything and refetch" re-renders every row (and refetches
// accounts/categories/etc. that an edit can't touch). Instead we patch the
// edited row in place in the flat transactions lists the grid reads, and only
// invalidate the queries an edit genuinely affects:
//   - undo-status (an edit becomes undoable)
//   - backup-status (an edit becomes a pending change since the last backup)
//   - balance grounding + per-account totals (amount/date shift the walk)
//   - the server-paged lists (their sort/paging can't be patched locally)
// An edit never cascades to categories/accounts/groups/rules, so those stay put.
export const useUpdateTransaction = () =>
  useApiMutation(
    ({ id, fields }: { id: number; fields: TransactionFields }) =>
      invoke<Transaction>("update_transaction", { id, fields }),
    {
      onSuccess: (updated, _args, qc) => {
        // Flat lists keyed [ "transactions", filter ] — patch in place.
        qc.setQueriesData<Transaction[]>(
          {
            predicate: (q) =>
              q.queryKey[0] === TRANSACTIONS_QUERY_KEY &&
              q.queryKey[1] !== "page",
          },
          (list) => (list ? replaceInList(list, updated) : list),
        );
        // Paged lists keyed [ "transactions", "page", params ] are server
        // sorted/paged, so a local patch could misorder them — refetch instead.
        qc.invalidateQueries({
          predicate: (q) =>
            q.queryKey[0] === TRANSACTIONS_QUERY_KEY &&
            q.queryKey[1] === "page",
        });
        qc.invalidateQueries({ queryKey: ["undo-status"] });
        qc.invalidateQueries({ queryKey: ["backup-status"] });
        qc.invalidateQueries({ queryKey: ["balanceChecks"] });
        qc.invalidateQueries({ queryKey: ["accountBalances"] });
        qc.invalidateQueries({ queryKey: ["transactionCalculatedBalance"] });
      },
    },
  );

export const useDeleteTransaction = () =>
  useApiMutation((id: number) => invoke<void>("delete_transaction", { id }));

export const useDeleteTransactions = () =>
  useApiMutation((ids: number[]) =>
    invoke<void>("delete_transactions", { ids }),
  );
