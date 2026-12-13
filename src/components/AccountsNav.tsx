import {
  Button,
  Divider,
  Group,
  Loader,
  NavLink,
  Stack,
  Text,
} from "@mantine/core";
import {
  ExclamationTriangleIcon,
  PencilSquareIcon,
  PlusIcon,
  TrashIcon,
} from "@heroicons/react/24/outline";
import { useState } from "react";
import { Link, useLocation, useSearchParams } from "react-router";

import {
  useAccounts,
  useCreateAccount,
  useDeleteAccount,
  useUpdateAccount,
} from "../api/accounts";
import {
  useAccountBalances,
  useBalanceChecks,
  useReconcileAccount,
} from "../api/balance";
import { useExchangeRates } from "../api/exchangeRates";
import { useDefaultCurrency } from "../api/settings";
import { isInvestmentKind } from "../utils/accounts";
import { cryptoToQuoteMinor, formatMoney } from "../utils/money";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../utils/notifications";
import type { Account, AccountFields, BalanceCheck } from "../types";
import { AccountFormModal } from "./AccountFormModal";
import { BalanceDetailsModal } from "./BalanceDetailsModal";
import { DeleteAccountModal } from "./DeleteAccountModal";
import { IconButton } from "./IconButton";

export const AccountsNav = ({
  // Fired when the user picks an account (or "All accounts"). On mobile the page
  // uses it to close the drawer this nav lives in so the ledger is revealed; on
  // desktop it's unset and this is a no-op.
  onNavigate,
}: {
  onNavigate?: () => void;
} = {}) => {
  // No `= []` defaults: an empty array is indistinguishable from loading/errored.
  // All three reads gate the nav together (they invalidate + reload as a set),
  // so `.data` is read only after the gates below prove each is present.
  const accountsQuery = useAccounts();
  const checksQuery = useBalanceChecks();
  const balancesQuery = useAccountBalances();
  // The crypto-valuation query: a second, non-blocking request that fires only
  // once accounts have resolved with at least one crypto account. It triggers
  // a rate sync server-side (a no-op when today's rates are stored) and never
  // gates the nav — while it's pending/errored the crypto rows just show their
  // native balances. Mounted on both the mobile and desktop nav instances, but
  // they share a query key so TanStack dedupes to one request.
  const ratesQuery = useExchangeRates(
    accountsQuery.data?.some((a) => a.kind === "crypto") ?? false,
  );
  const defaultCurrencyQuery = useDefaultCurrency();
  const [params, setParams] = useSearchParams();
  const selectedAccountId = (() => {
    const raw = params.get("account");
    if (!raw) return null;
    const n = Number(raw);
    return Number.isFinite(n) ? n : null;
  })();

  const select = (id: number | null) => {
    setParams((prev) => {
      const next = new URLSearchParams(prev);
      if (id === null) next.delete("account");
      else next.set("account", String(id));
      return next;
    });
  };

  // Build a real href for each account so the NavLinks are genuine links
  // (middle-click, open-in-new-tab, copy-link, keyboard a11y) rather than
  // onClick-only anchors. Mirrors `select`: same path, just the `account`
  // param swapped.
  const location = useLocation();
  const accountHref = (id: number | null) => {
    const next = new URLSearchParams(params);
    if (id === null) next.delete("account");
    else next.set("account", String(id));
    const qs = next.toString();
    return qs ? `${location.pathname}?${qs}` : location.pathname;
  };

  const [formOpen, setFormOpen] = useState(false);
  const [editing, setEditing] = useState<Account | undefined>();
  const [deleting, setDeleting] = useState<Account | undefined>();
  const [detailsFor, setDetailsFor] = useState<Account | null>(null);

  const createMutation = useCreateAccount();
  const updateMutation = useUpdateAccount();
  const deleteMutation = useDeleteAccount();
  const reconcileMutation = useReconcileAccount();

  const handleReconcile = async (account: Account) => {
    try {
      const n = await reconcileMutation.mutateAsync(account.id);
      showSuccessNotification(
        n === 1 ? "Added 1 correction." : `Added ${n} corrections.`,
        `Reconciled ${account.name}`,
      );
    } catch (e) {
      showErrorNotification(String(e), "Couldn't reconcile");
    }
  };

  const handleSubmit = async (fields: AccountFields) => {
    if (editing) {
      await updateMutation.mutateAsync({ id: editing.id, fields });
    } else {
      // Jump straight to the account you just made — the common next step is
      // entering transactions into it.
      const created = await createMutation.mutateAsync(fields);
      select(created.id);
    }
  };

  const handleDelete = async () => {
    if (!deleting) return;
    await deleteMutation.mutateAsync(deleting.id);
    if (selectedAccountId === deleting.id) {
      select(null);
    }
  };

  // isLoadingError (not isError): a failed *background* refetch keeps the cached
  // nav on screen and toasts instead (see main.tsx's QueryCache.onError). Only a
  // cold failure of one of the three reads reaches this inline error — never a
  // silent "No accounts yet".
  if (
    accountsQuery.isLoadingError ||
    checksQuery.isLoadingError ||
    balancesQuery.isLoadingError
  ) {
    return (
      <Stack gap="xs" py="xs">
        <Group gap="xs" wrap="nowrap">
          <ExclamationTriangleIcon
            style={{ width: 16, height: 16 }}
            color="var(--mantine-color-red-6)"
          />
          <Text size="sm" c="red">
            Couldn't load accounts
          </Text>
        </Group>
        <Button
          size="compact-xs"
          variant="default"
          onClick={() => {
            void accountsQuery.refetch();
            void checksQuery.refetch();
            void balancesQuery.refetch();
          }}
        >
          Try again
        </Button>
      </Stack>
    );
  }
  // Don't claim there are no accounts before the reads resolve.
  if (!accountsQuery.data || !checksQuery.data || !balancesQuery.data) {
    return (
      <Group gap="xs" py="xs">
        <Loader size="xs" />
        <Text size="sm" c="dimmed">
          Loading…
        </Text>
      </Group>
    );
  }
  const accounts = accountsQuery.data;
  const checksByAccount = new Map<number, BalanceCheck>(
    checksQuery.data.map((c) => [c.account_id, c]),
  );

  // Investment accounts (INVESTMENT_KINDS: crypto, super, property, …) live in
  // their own "Investments" section below the divider; everything else is a
  // regular account.
  const regularAccounts = accounts.filter((a) => !isInvestmentKind(a.kind));
  const investmentAccounts = accounts.filter((a) => isInvestmentKind(a.kind));

  // Roll the per-account ledger balances up into one figure per currency, so
  // the "All accounts" item shows a meaningful total even across currencies
  // (which can't be summed into a single number). Collapses to one figure when
  // every account shares a currency. Crypto is deliberately excluded — its
  // valuation lives in the Investments total, not here.
  const balanceByAccount = new Map(
    balancesQuery.data.map((b) => [b.account_id, b.balance]),
  );
  const totalsByCurrency = new Map<string, number>();
  for (const a of regularAccounts) {
    const bal = balanceByAccount.get(a.id);
    if (bal == null) continue;
    totalsByCurrency.set(a.currency, (totalsByCurrency.get(a.currency) ?? 0) + bal);
  }
  const allAccountsTotal = [...totalsByCurrency.entries()]
    .map(([currency, cents]) => formatMoney(cents, currency))
    .join(" · ");

  // Latest rate per held coin (from the non-blocking rates query — may not
  // have resolved yet, in which case crypto rows show native amounts only).
  const defaultCurrency = defaultCurrencyQuery.data;
  const rateByBase = new Map(
    (ratesQuery.data?.latest ?? []).map((r) => [r.base_currency, r.rate]),
  );
  const cryptoValue = (a: Account): number | null => {
    const balance = balanceByAccount.get(a.id);
    const rate = rateByBase.get(a.currency);
    if (balance == null || rate == null) return null;
    return cryptoToQuoteMinor(balance, rate, defaultCurrency);
  };
  // A single investment account's value in the default currency, or null when
  // it can't be expressed there yet. Crypto converts via its stored rate; the
  // fiat investment kinds (super, property, …) contribute their face value only
  // when they share the default currency (there's no FX for fiat→fiat here).
  const investmentValue = (a: Account): number | null => {
    if (a.kind === "crypto") return cryptoValue(a);
    const balance = balanceByAccount.get(a.id);
    if (balance == null || defaultCurrency == null || a.currency !== defaultCurrency) {
      return null;
    }
    return balance;
  };
  const valuedInvestments = investmentAccounts
    .map(investmentValue)
    .filter((v): v is number => v != null);
  // Total ≈ value of the investment holdings we can value in the default
  // currency; omitted until at least one is known.
  const investmentsTotal =
    valuedInvestments.length > 0
      ? valuedInvestments.reduce((sum, v) => sum + v, 0)
      : null;

  const accountRow = (a: Account) => {
    const check = checksByAccount.get(a.id);
    const balance = balanceByAccount.get(a.id);
    const drift =
      check && !check.ok
        ? check.discrepancies.reduce((s, d) => s + d.difference, 0)
        : 0;
    const converted = a.kind === "crypto" ? cryptoValue(a) : null;
    // Same source as the "All accounts" total: the pure ledger sum, so the
    // per-account figure and the rolled-up total always agree. Crypto rows
    // show the native holding plus its ≈ value in the default currency; the
    // fiat investment rows show a plain balance — for all of them the kind
    // is implied by the Investments section they sit under.
    const description =
      balance == null
        ? a.kind
        : a.kind === "crypto"
          ? converted != null
            ? `${formatMoney(balance, a.currency)} · ≈ ${formatMoney(
                converted,
                defaultCurrency,
              )}`
            : formatMoney(balance, a.currency)
          : isInvestmentKind(a.kind)
            ? formatMoney(balance, a.currency)
            : `${a.kind} · ${formatMoney(balance, a.currency)}`;
    return (
      <NavLink
        key={a.id}
        component={Link}
        to={accountHref(a.id)}
        onClick={onNavigate}
        label={a.name}
        description={description}
        leftSection={
          check && !check.ok ? (
            <IconButton
              size="sm"
              color="yellow"
              aria-label={`Balance details for ${a.name}`}
              label={`Doesn't match the imported statement (off by ${formatMoney(
                Math.abs(drift),
                a.currency,
              )}) — click for details`}
              tooltipProps={{ multiline: true, w: 240 }}
              onClick={(e) => {
                // The button sits inside the row's <a>: stopPropagation alone
                // doesn't cancel the anchor's default navigation.
                e.preventDefault();
                e.stopPropagation();
                setDetailsFor(a);
              }}
            >
              <ExclamationTriangleIcon style={{ width: 16, height: 16 }} />
            </IconButton>
          ) : undefined
        }
        active={selectedAccountId === a.id}
        rightSection={
          <Group
            gap={2}
            wrap="nowrap"
            // These buttons live inside the row's <a>. stopPropagation keeps
            // the click from reaching the NavLink's React handlers, but only
            // preventDefault cancels the anchor's built-in navigation — without
            // it, clicking Edit/Delete also selected the account.
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
            }}
          >
            <IconButton
              size="sm"
              label="Edit account"
              aria-label={`Edit ${a.name}`}
              onClick={() => {
                setEditing(a);
                setFormOpen(true);
              }}
            >
              <PencilSquareIcon style={{ width: 16, height: 16 }} />
            </IconButton>
            <IconButton
              size="sm"
              color="red"
              label="Delete account"
              aria-label={`Delete ${a.name}`}
              onClick={() => setDeleting(a)}
            >
              <TrashIcon style={{ width: 16, height: 16 }} />
            </IconButton>
          </Group>
        }
      />
    );
  };

  return (
    <Stack gap="xs">
      <Group justify="space-between" align="center">
        <Text fw={500} size="sm" c="dimmed">
          Accounts
        </Text>
        <Button
          size="compact-xs"
          variant="subtle"
          leftSection={<PlusIcon style={{ width: 14, height: 14 }} />}
          onClick={() => {
            setEditing(undefined);
            setFormOpen(true);
          }}
        >
          Add
        </Button>
      </Group>

      {accounts.length === 0 ? (
        <Text size="sm" c="dimmed">
          No accounts yet.
        </Text>
      ) : (
        <>
          {/* "Cash flow accounts" mirrors the Investments heading below, so the
              "All accounts" item reads clearly as a cash-flow-only roll-up
              (investment accounts are excluded from it, and from the ledger the
              "All accounts" view shows). */}
          <Group justify="space-between" align="center">
            <Text fw={500} size="sm" c="dimmed">
              Cash flow accounts
            </Text>
            {allAccountsTotal && (
              <Text size="sm" c="dimmed">
                {allAccountsTotal}
              </Text>
            )}
          </Group>
          <NavLink
            component={Link}
            to={accountHref(null)}
            label="All accounts"
            active={selectedAccountId === null}
            onClick={onNavigate}
          />
          {regularAccounts.map(accountRow)}
          {investmentAccounts.length > 0 && (
            <>
              <Divider my="xs" />
              <Group justify="space-between" align="center">
                <Text fw={500} size="sm" c="dimmed">
                  Investments
                </Text>
                {investmentsTotal != null && (
                  <Text size="sm" c="dimmed">
                    ≈ {formatMoney(investmentsTotal, defaultCurrency)}
                  </Text>
                )}
              </Group>
              {investmentAccounts.map(accountRow)}
            </>
          )}
        </>
      )}

      <AccountFormModal
        opened={formOpen}
        onClose={() => setFormOpen(false)}
        onSubmit={handleSubmit}
        initial={editing}
      />

      <DeleteAccountModal
        account={deleting ?? null}
        onClose={() => setDeleting(undefined)}
        onConfirm={handleDelete}
      />

      <BalanceDetailsModal
        account={detailsFor}
        check={detailsFor ? checksByAccount.get(detailsFor.id) : undefined}
        onClose={() => setDetailsFor(null)}
        onReconcile={(account) => void handleReconcile(account)}
        reconciling={
          reconcileMutation.isPending &&
          reconcileMutation.variables === detailsFor?.id
        }
      />
    </Stack>
  );
};
