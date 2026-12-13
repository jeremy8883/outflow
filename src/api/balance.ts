import { invoke } from "./bridge";
import { useQuery } from "@tanstack/react-query";

import { useApiMutation } from "../hooks/useApiMutation";
import type { AccountBalance, BalanceCheck } from "../types";

const BALANCE_CHECKS_QUERY_KEY = ["balanceChecks"] as const;
const ACCOUNT_BALANCES_QUERY_KEY = ["accountBalances"] as const;

// Read-only check of every account's ledger against its imported statement
// balances. Any mutation invalidates the whole cache (see useApiMutation), so
// this refetches automatically after imports, edits, and undo/redo.
export const useBalanceChecks = () =>
  useQuery({
    queryKey: BALANCE_CHECKS_QUERY_KEY,
    queryFn: () => invoke<BalanceCheck[]>("check_balances"),
    meta: { errorMessage: "Couldn't check account balances" },
  });

// Each account's current ledger balance (sum of its transaction amounts).
// Drives the sidebar's per-currency totals; like the checks above, any
// mutation invalidates the cache so it refetches automatically.
export const useAccountBalances = () =>
  useQuery({
    queryKey: ACCOUNT_BALANCES_QUERY_KEY,
    queryFn: () => invoke<AccountBalance[]>("account_balances"),
    meta: { errorMessage: "Couldn't get the latest account balances" },
  });

// The running ledger balance after a single transaction (signed cents), for the
// import-details view to compare against the captured statement balance. Only
// fetched when a transaction id is provided (the modal is open).
export const useTransactionCalculatedBalance = (
  transactionId: number | null,
) =>
  useQuery({
    queryKey: ["transactionCalculatedBalance", transactionId],
    queryFn: () =>
      invoke<number>("transaction_calculated_balance", { transactionId }),
    enabled: transactionId != null,
    meta: { errorMessage: "Couldn't calculate the ledger balance" },
  });

// Inserts a "Correction" adjustment per discrepancy as one undoable command;
// resolves to the number of corrections made.
export const useReconcileAccount = () =>
  useApiMutation((accountId: number) =>
    invoke<number>("reconcile_account", { accountId }),
  );
