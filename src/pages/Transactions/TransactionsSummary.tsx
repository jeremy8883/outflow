import { Group, Text } from "@mantine/core";
import { useMemo } from "react";

import { formatMoney } from "../../utils/money";
import type { Account, Category, Transaction } from "../../types";
import { OPENING_BALANCE_CATEGORY } from "./runningBalance";

type CurrencyTotals = {
  currency: string;
  /** Sum of positive amounts (signed cents, so always ≥ 0). */
  inflow: number;
  /** Sum of negative amounts (signed cents, so always ≤ 0). */
  outflow: number;
};

/**
 * The "Listing N transactions" line, with inflow/outflow totals after it.
 *
 * Opening-balance rows are excluded — they're a ledger starting point, not real
 * income or spending. Corrections are deliberately kept (they're real balance
 * movements). Totals are grouped by the account's currency and never summed
 * across currencies, so the "All accounts" view shows one in/out pair per
 * currency rather than a meaningless cross-currency sum.
 */
export const TransactionsSummary = ({
  transactions,
  accounts,
  categories,
}: {
  transactions: Transaction[];
  accounts: Account[];
  categories: Category[];
}) => {
  const totals = useMemo<CurrencyTotals[]>(() => {
    const openingIds = new Set(
      categories
        .filter((c) => c.system && c.name === OPENING_BALANCE_CATEGORY)
        .map((c) => c.id),
    );
    const currencyByAccount = new Map(accounts.map((a) => [a.id, a.currency]));
    const byCurrency = new Map<string, CurrencyTotals>();
    for (const t of transactions) {
      if (t.category_id != null && openingIds.has(t.category_id)) continue;
      const currency = currencyByAccount.get(t.account_id);
      if (!currency) continue;
      const entry = byCurrency.get(currency) ?? {
        currency,
        inflow: 0,
        outflow: 0,
      };
      if (t.amount >= 0) entry.inflow += t.amount;
      else entry.outflow += t.amount;
      byCurrency.set(currency, entry);
    }
    // Stable, predictable order across renders.
    return [...byCurrency.values()].sort((a, b) =>
      a.currency.localeCompare(b.currency),
    );
  }, [transactions, accounts, categories]);

  return (
    <Group justify="center" gap="xs" wrap="wrap">
      <Text size="sm" c="dimmed">
        Listing {transactions.length} transaction
        {transactions.length === 1 ? "" : "s"}
      </Text>
      {totals.map((t) => (
        <Text key={t.currency} size="sm" c="dimmed">
          ·{" "}
          <Text span c="teal.7" fw={500}>
            {formatMoney(t.inflow, t.currency)} in
          </Text>{" "}
          <Text span c="red.7" fw={500}>
            {formatMoney(t.outflow, t.currency)} out
          </Text>
        </Text>
      ))}
    </Group>
  );
};
