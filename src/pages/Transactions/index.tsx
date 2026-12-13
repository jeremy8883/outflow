import {
  ArrowDownTrayIcon,
  ArrowPathIcon,
  ArrowUpTrayIcon,
  Bars3Icon,
} from "@heroicons/react/24/outline";
import dayjs from "dayjs";
import {
  Box,
  Button,
  Drawer,
  Flex,
  Group,
  Stack,
  Text,
  Title,
} from "@mantine/core";
import { useDisclosure, useMediaQuery } from "@mantine/hooks";
import type { ReactNode } from "react";
import { useState } from "react";

import { useAccounts } from "../../api/accounts";
import { useCategories } from "../../api/categories";
import { useCategoryGroups } from "../../api/categoryGroups";
import { fetchTransactions, useTransactions } from "../../api/transactions";
import { useUsers } from "../../api/users";
import { useSyncWalletTransactions } from "../../api/walletSync";
import { AccountsNav } from "../../components/AccountsNav";
import { ErrorScreen } from "../../components/ErrorScreen";
import { LoadingScreen } from "../../components/LoadingScreen";
import { useImport } from "../../components/importContext";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../../utils/notifications";
import type { Account } from "../../types";
import { CategorizeModal } from "./CategorizeModal";
import {
  downloadCsv,
  exportFilename,
  transactionsToCsv,
} from "./exportCsv";
import { compareTx, currentGridSort } from "./gridViewState";
import { runningBalance } from "./runningBalance";
import { TransactionsFilters } from "./TransactionsFilters";
import { useTransactionFilter } from "./transactionsFilters";
import { TransactionsGrid } from "./TransactionsGrid";
import { TransactionsSummary } from "./TransactionsSummary";

export const TransactionsPage = () => {
  // No `= []` defaults: an empty array can't be told apart from loading/errored.
  // Each query's `.data` is read only after the gates below prove it present.
  const accountsQuery = useAccounts();
  const filter = useTransactionFilter(accountsQuery.data);
  const categoriesQuery = useCategories();
  const groupsQuery = useCategoryGroups();
  const usersQuery = useUsers();
  const transactionsQuery = useTransactions(filter);

  const selectedAccountId = filter.account_id ?? null;
  // Narrowing filters (anything but the account) leave the grid holding a subset
  // of the ledger, which the running-balance column can't be computed over.
  const filtered = Boolean(
    filter.from ||
      filter.to ||
      filter.category_id ||
      filter.search ||
      filter.min_amount != null ||
      filter.max_amount != null,
  );

  // Below 1280px (the standard desktop breakpoint) the 280px sticky sidebar
  // eats too much of the ledger, so the account list moves into a drawer,
  // reached via a button in the header and closed on selection to reveal the
  // table. `getInitialValueInEffect: false` reads the match on first paint
  // (client-only SPA) to avoid a desktop→mobile flash.
  const navInDrawer = useMediaQuery("(max-width: 1279px)", false, {
    getInitialValueInEffect: false,
  });
  // True phone widths only — drives the drawer's width.
  const isMobile = useMediaQuery("(max-width: 767px)", false, {
    getInitialValueInEffect: false,
  });
  const [navOpened, { open: openNav, close: closeNav }] = useDisclosure(false);

  const { openImportDialog } = useImport();
  const walletSync = useSyncWalletTransactions();
  const handleWalletSync = async (account: Account) => {
    try {
      const r = await walletSync.mutateAsync(account.id);
      const summary =
        r.imported_count === 0
          ? "No new transactions on-chain."
          : `Imported ${r.imported_count} transaction${
              r.imported_count === 1 ? "" : "s"
            } from the chain.`;
      // Truncation is a 1,000+-transaction edge case; a note beats silence.
      const note = r.truncated
        ? " The wallet has more history than one sync fetches — the oldest transactions were left out."
        : "";
      showSuccessNotification(summary + note, `Synced ${account.name}`);
    } catch (e) {
      showErrorNotification(String(e), "Couldn't sync from wallet");
    }
  };
  // The ids to categorise (the rows checked in the grid), or null when the modal
  // is closed. The grid's bulk-action bar opens it via `onCategorizeSelected`.
  const [categorizeIds, setCategorizeIds] = useState<number[] | null>(null);

  // Export the view as CSV: the filtered rows already on screen, in the grid's
  // current sort order, with the columns the importer understands. A Balance
  // (running total) column rides along whenever a single account is selected;
  // it's the balance *as of* each row, so when the view is narrowed (even by
  // the default 12-month window) the account's full ledger is fetched to
  // compute it — a cumulative walk over a subset would be wrong.
  const [exporting, setExporting] = useState(false);
  const handleExport = async () => {
    const transactions = transactionsQuery.data;
    const categories = categoriesQuery.data;
    const users = usersQuery.data;
    const accounts = accountsQuery.data;
    if (!transactions || !categories || !users || !accounts) return;
    setExporting(true);
    try {
      const categoriesById = new Map(categories.map((c) => [c.id, c]));
      const selectedAccount =
        accounts.find((a) => a.id === selectedAccountId) ?? null;
      const sorted = [...transactions].sort((a, b) =>
        compareTx(a, b, currentGridSort(selectedAccount?.id), categoriesById),
      );
      let balances = null;
      if (selectedAccount) {
        const ledger = filtered
          ? await fetchTransactions({ account_id: selectedAccount.id })
          : transactions;
        balances = runningBalance(ledger, categoriesById);
      }
      const csv = transactionsToCsv(
        sorted,
        categoriesById,
        new Map(accounts.map((a) => [a.id, a])),
        new Map(users.map((u) => [u.id, u])),
        balances,
      );
      downloadCsv(
        csv,
        exportFilename(selectedAccount?.name ?? null, dayjs().format("YYYY-MM-DD")),
      );
    } catch (e) {
      showErrorNotification(String(e), "Couldn't export transactions");
    } finally {
      setExporting(false);
    }
  };

  // If the accounts read failed outright we can't render the page frame at all
  // (the nav, the empty-state, the grid all key off accounts) — surface the
  // error instead of guessing "No accounts yet" off an empty fallback.
  // isLoadingError (not isError): a failed *background* refetch keeps the cached
  // view and toasts instead (see main.tsx's QueryCache.onError).
  if (accountsQuery.isLoadingError) {
    return (
      <ErrorScreen
        error={accountsQuery.error}
        title="Couldn't load your accounts"
        onRetry={() => void accountsQuery.refetch()}
      />
    );
  }
  // While the accounts query is still in flight we genuinely don't know whether
  // any exist (or which one a deep link points at). Show a loader rather than
  // guessing — an empty array here would otherwise flash "No accounts yet".
  if (!accountsQuery.data) {
    return <LoadingScreen />;
  }
  const accounts = accountsQuery.data;
  const selectedAccount =
    accounts.find((a) => a.id === selectedAccountId) ?? null;

  // The ledger, its category labels, and the category groups share one gate: a
  // cold failure of any shows the error, an unresolved read shows the loader, and
  // only once all are present do we hand real arrays (never a defaulted []) to
  // the grid/summary.
  let ledgerNode: ReactNode;
  if (
    transactionsQuery.isLoadingError ||
    categoriesQuery.isLoadingError ||
    groupsQuery.isLoadingError ||
    usersQuery.isLoadingError
  ) {
    // Replace the table wholesale rather than tucking the error inside an empty
    // grid body — a failed read isn't "an empty ledger".
    ledgerNode = (
      <ErrorScreen
        error={
          transactionsQuery.error ??
          categoriesQuery.error ??
          groupsQuery.error ??
          usersQuery.error
        }
        title="Couldn't load transactions"
        onRetry={() => {
          void transactionsQuery.refetch();
          void categoriesQuery.refetch();
          void groupsQuery.refetch();
          void usersQuery.refetch();
        }}
      />
    );
  } else if (
    !transactionsQuery.data ||
    !categoriesQuery.data ||
    !groupsQuery.data ||
    !usersQuery.data
  ) {
    // Cold load (no cached rows): show only the loader, never an empty table
    // skeleton. Once rows are cached, a refetch keeps the table on screen and
    // the global top bar signals the background fetch.
    ledgerNode = <LoadingScreen />;
  } else {
    const transactions = transactionsQuery.data;
    const categories = categoriesQuery.data;
    const groups = groupsQuery.data;
    const users = usersQuery.data;
    ledgerNode = (
      <>
        <TransactionsSummary
          transactions={transactions}
          accounts={accounts}
          categories={categories}
        />
        <TransactionsGrid
          transactions={transactions}
          categories={categories}
          groups={groups}
          accounts={accounts}
          users={users}
          selectedAccount={selectedAccount}
          filtered={filtered}
          onCategorizeSelected={setCategorizeIds}
          containHorizontalScroll={navInDrawer}
        />
      </>
    );
  }

  const body =
    accounts.length === 0 ? (
      <EmptyAccountsState />
    ) : (
      <Stack gap="md">
        <Group justify="space-between">
          <Group gap="xs">
            {/* Below 1280px the sidebar is a drawer; this reopens it. */}
            {navInDrawer && (
              <Button
                variant="default"
                size="xs"
                leftSection={<Bars3Icon style={{ width: 14, height: 14 }} />}
                onClick={openNav}
              >
                Accounts
              </Button>
            )}
            <Title order={3}>
              {selectedAccount ? selectedAccount.name : "All transactions"}
            </Title>
          </Group>
          <Group gap="xs">
            {/* On-chain sync exists for BTC only (each chain needs its own
                explorer API); other coins keep CSV import. */}
            {selectedAccount?.kind === "crypto" &&
              selectedAccount.currency === "BTC" &&
              selectedAccount.wallet_address && (
                <Button
                  variant="default"
                  size="xs"
                  leftSection={
                    <ArrowPathIcon style={{ width: 14, height: 14 }} />
                  }
                  loading={walletSync.isPending}
                  onClick={() => void handleWalletSync(selectedAccount)}
                >
                  Sync from wallet
                </Button>
              )}
            <Button
              variant="default"
              size="xs"
              leftSection={
                <ArrowDownTrayIcon style={{ width: 14, height: 14 }} />
              }
              loading={exporting}
              // Nothing to export until the ledger (and its label lookups) have
              // resolved — and an empty view would only produce a header row.
              disabled={
                !transactionsQuery.data ||
                transactionsQuery.data.length === 0 ||
                !categoriesQuery.data ||
                !usersQuery.data
              }
              onClick={() => void handleExport()}
            >
              Export CSV
            </Button>
            <Button
              variant="default"
              size="xs"
              leftSection={
                <ArrowUpTrayIcon style={{ width: 14, height: 14 }} />
              }
              onClick={() => openImportDialog(selectedAccount)}
            >
              Import CSV / QIF
            </Button>
          </Group>
        </Group>
        <TransactionsFilters />
        {ledgerNode}
      </Stack>
    );

  const categorizeModal = (
    <CategorizeModal
      opened={categorizeIds !== null}
      onClose={() => setCategorizeIds(null)}
      transactionIds={categorizeIds ?? []}
      currencyForTx={(id) => {
        const tx = transactionsQuery.data?.find((t) => t.id === id);
        return tx
          ? accounts.find((a) => a.id === tx.account_id)?.currency
          : undefined;
      }}
    />
  );

  // Below 1280px: the account list rides in a drawer so it doesn't crowd the
  // horizontally-scrolling ledger. Opened from the header button, closed on
  // selection to reveal the table.
  if (navInDrawer) {
    return (
      <>
        {/* No drawer title — AccountsNav has its own "Accounts" header (with the
            Add button); the drawer's close button is enough chrome. The slide
            animation gets old fast, so it's disabled (duration: 0). */}
        <Drawer
          opened={navOpened}
          onClose={closeNav}
          // 80% suits a phone; on tablet widths that'd be a huge panel, so it
          // caps at roughly the desktop sidebar's width.
          size={isMobile ? "80%" : 320}
          transitionProps={{ duration: 0 }}
        >
          <AccountsNav onNavigate={closeNav} />
        </Drawer>
        <Box style={{ minWidth: 0 }}>{body}</Box>
        {categorizeModal}
      </>
    );
  }

  return (
    // The account list is part of this page (not a global app sidebar) so it
    // doesn't flash in and out as you move between Transactions / Categories /
    // Rules. The page body is the only scroller; the nav sticks under the fixed
    // app header (top) and pins to the left when a wide ledger scrolls the body
    // horizontally — giving the illusion of a fixed inner frame. The solid
    // background + z-index keep ledger rows from showing through.
    <Flex align="flex-start" gap="md">
      <Box
        w={280}
        style={{
          flexShrink: 0,
          position: "sticky",
          top: "var(--app-shell-header-offset, 56px)",
          left: 0,
          alignSelf: "flex-start",
          zIndex: 5,
          background: "var(--mantine-color-body)",
        }}
      >
        <AccountsNav />
      </Box>
      <Box style={{ flex: 1, minWidth: 0 }}>{body}</Box>
      {categorizeModal}
    </Flex>
  );
};

const EmptyAccountsState = () => (
  <Stack align="center" gap="md" pt={80}>
    <Title order={3}>No accounts yet</Title>
    <Text c="dimmed" maw={400} ta="center">
      Create an account from the Accounts list to start entering transactions.
    </Text>
  </Stack>
);
