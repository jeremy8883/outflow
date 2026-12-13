import {
  Box,
  Button,
  Checkbox,
  Group,
  Loader,
  Table,
  Text,
} from "@mantine/core";
import {
  ClipboardIcon,
  SparklesIcon,
  TrashIcon,
} from "@heroicons/react/24/outline";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useWindowVirtualizer } from "@tanstack/react-virtual";

import {
  useCreateTransaction,
  useDeleteTransaction,
  useDeleteTransactions,
  useUpdateTransaction,
} from "../../api/transactions";
import { useImportBatches } from "../../api/import";
import { useCreateCategory } from "../../api/categories";
import { useCreateRule } from "../../api/rules";
import {
  DataTable,
  ResizeHandle,
  SortHeader,
} from "../../containers/DataTable";
import type { SortState } from "../../containers/DataTable/SortHeader";
import { useColumnResize } from "../../containers/DataTable/useColumnResize";
import { ConfirmDeleteModal } from "../../components/ConfirmDeleteModal";
import { RuleFormModal } from "../../components/RuleFormModal";
import { useImport } from "../../components/importContext";
import { decimalsFor, formatMoney } from "../../utils/money";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../../utils/notifications";
import type { User } from "../../api/users";
import type {
  Account,
  Category,
  CategoryGroup,
  RuleFields,
  Transaction,
  TransactionFields,
} from "../../types";

import { DraftRow } from "./DraftRow";
import { ExistingRow, type RowHighlight } from "./ExistingRow";
import { GRID_ROW_HEIGHT } from "./gridConstants";
import {
  compareTx,
  DEFAULT_SORT,
  gridViewStateByAccount,
  viewStateKey,
  type SortCol,
} from "./gridViewState";
import { runningBalance } from "./runningBalance";
import { SetCurrentBalanceAction } from "./SetCurrentBalanceAction";
import styles from "./TransactionsGrid.module.css";

// System categories (created by the backend, never user-pickable) whose rows
// get a tinted background in the ledger. Names mirror the Rust seed/import
// constants (CORRECTION_CATEGORY / OPENING_BALANCE_CATEGORY).
const SYSTEM_CATEGORY_HIGHLIGHT: Record<string, RowHighlight> = {
  Correction: "correction",
  "Opening Balance": "opening",
};

// Starting widths (px) for the resizable columns. The selection and action
// columns are fixed and aren't in here. Widths are session-only — see
// useColumnResize.
const INITIAL_COLUMN_WIDTHS = {
  account: 160,
  date: 140,
  description: 490,
  category: 180,
  outflow: 120,
  inflow: 120,
  balance: 130,
  notes: 220,
  owner: 130,
};
const SELECT_COL_WIDTH = 40;
// Wide enough for the row's action icons without wrapping: up to three on an
// imported row (import details / create rule / delete).
const ACTION_COL_WIDTH = 104;

// Rows rendered beyond the viewport on each side. A larger buffer means a
// flick-scroll is less likely to outrun rendering and flash blank rows before
// the next window mounts — at the cost of a few more mounted rows. Tunable.
const ROW_OVERSCAN = 14;

// Columns copied to the clipboard, in order. Values are kept plain (ISO date,
// signed decimal amount with no currency symbol or grouping) so a paste into
// Sheets / Excel / Calc lands as real dates and numbers, not pre-formatted text.
const CLIPBOARD_HEADERS = [
  "Date",
  "Account",
  "Description",
  "Category",
  "Amount",
  "Currency",
  "Notes",
  "Owner",
] as const;

// TSV has no quoting, so a tab or newline inside a field would shift every
// column after it. Flatten any such whitespace in free-text fields to a space.
const tsvCell = (value: string) => value.replace(/[\t\r\n]+/g, " ");

/** Render the selected rows as tab-delimited text (a header row + one line per
 *  transaction) for pasting into a spreadsheet. */
const selectedToTsv = (
  rows: Transaction[],
  categoriesById: Map<number, Category>,
  accountsById: Map<number, Account>,
  usersById: Map<number, User>,
): string => {
  const lines = rows.map((t) =>
    [
      t.date,
      accountsById.get(t.account_id)?.name ?? "",
      t.description ?? "",
      t.category_id != null
        ? (categoriesById.get(t.category_id)?.name ?? "")
        : "",
      (() => {
        const decimals = decimalsFor(accountsById.get(t.account_id)?.currency);
        return (t.amount / 10 ** decimals).toFixed(decimals);
      })(),
      accountsById.get(t.account_id)?.currency ?? "",
      t.notes ?? "",
      t.owner_id != null ? (usersById.get(t.owner_id)?.display_name ?? "") : "",
    ]
      .map((v) => tsvCell(String(v)))
      .join("\t"),
  );
  return [CLIPBOARD_HEADERS.join("\t"), ...lines].join("\n");
};

type Props = {
  transactions: Transaction[];
  categories: Category[];
  /** Category groups, for grouping the category picker. Passed in (like
   *  `categories`) from the page's gated read rather than queried here, so the
   *  grid never renders off a defaulted-empty list. */
  groups: CategoryGroup[];
  accounts: Account[];
  /** The household's users, for the Owner column — passed from the page's
   *  gated read like `categories`, never a defaulted empty list. */
  users: User[];
  selectedAccount: Account | null;
  /** True while the transactions query is still loading — keeps the grid from
   *  flashing an "empty" message before any rows have arrived. */
  loading?: boolean;
  /** True when a narrowing filter (date / category / search) is in effect, so
   *  `transactions` is a subset of the account's history. The running balance is
   *  a cumulative walk of the held rows, so it's only meaningful over the full
   *  ledger — when filtered, the Balance column is hidden rather than shown wrong. */
  filtered?: boolean;
  /** Open the "Categorise with AI" modal for a set of selected rows. Wired to the
   *  bulk-action bar; the page owns the modal. */
  onCategorizeSelected?: (ids: number[]) => void;
  /** Contain the table's width in its own horizontal scroller instead of
   *  letting it widen the document. On phones a wider-than-viewport document
   *  detaches the fixed app header (and drawers) from the visual viewport, so
   *  the mobile layout turns this on. Costs the sticky column header —
   *  position: sticky can't escape an overflow ancestor. */
  containHorizontalScroll?: boolean;
};

// An empty, off-screen row that stands in for the rows the virtualizer isn't
// rendering, so the table keeps its true scroll height. Inline height overrides
// the fixed per-row height in the CSS; no border so it stays invisible.
const SpacerRow = ({ height, colSpan }: { height: number; colSpan: number }) => (
  <Table.Tr aria-hidden>
    <Table.Td
      colSpan={colSpan}
      style={{ height, padding: 0, border: "none" }}
    />
  </Table.Tr>
);

export const TransactionsGrid = ({
  transactions,
  categories,
  groups,
  accounts,
  users,
  selectedAccount,
  loading = false,
  filtered = false,
  onCategorizeSelected,
  containHorizontalScroll = false,
}: Props) => {
  const [confirmDelete, setConfirmDelete] = useState<Transaction | null>(null);
  const [confirmBatchDelete, setConfirmBatchDelete] = useState(false);
  // The transaction a "Create rule" action was fired from — drives the seeded
  // RuleFormModal. null when closed.
  const [ruleSeedTx, setRuleSeedTx] = useState<Transaction | null>(null);
  // Seed selection + sort from the remembered per-account state, so returning to
  // the page (or this account) restores what the user last had.
  const initialViewState = gridViewStateByAccount.get(
    viewStateKey(selectedAccount?.id),
  );
  const [selectedIds, setSelectedIds] = useState<Set<number>>(
    () => new Set(initialViewState?.selectedIds ?? []),
  );
  // Index (within the sorted rows) of the last checkbox toggled, anchoring
  // shift-click range selection.
  const [anchorIndex, setAnchorIndex] = useState<number | null>(null);
  const [sort, setSort] = useState<SortState<SortCol>>(
    () => initialViewState?.sort ?? DEFAULT_SORT,
  );

  // Alias the stable mutateAsync functions up front. TanStack returns a fresh
  // mutation *result object* each render, but mutateAsync itself is stable —
  // depending on these (not the objects) keeps the row callbacks' identity
  // stable so the memoised rows aren't re-rendered on every grid render.
  const createAsync = useCreateTransaction().mutateAsync;
  const updateAsync = useUpdateTransaction().mutateAsync;
  const deleteAsync = useDeleteTransaction().mutateAsync;
  const deleteManyAsync = useDeleteTransactions().mutateAsync;

  const categoriesById = useMemo(
    () => new Map(categories.map((c) => [c.id, c])),
    [categories],
  );
  const accountsById = useMemo(
    () => new Map(accounts.map((a) => [a.id, a])),
    [accounts],
  );
  const usersById = useMemo(() => new Map(users.map((u) => [u.id, u])), [users]);
  const currencyFor = useCallback(
    (accountId: number) =>
      accountsById.get(accountId)?.currency ?? selectedAccount?.currency,
    [accountsById, selectedAccount],
  );
  const { data: batchesById } = useImportBatches();

  // Category creator is set up once here and threaded down to every row's
  // CategoryCell, rather than each cell subscribing on its own — at hundreds of
  // rows the per-row queries were the dominant render cost. (`categories` and
  // `groups` arrive as gated props for the same reason.)
  const createCategoryMutation = useCreateCategory();
  // Depend on the stable mutateAsync, not the whole mutation object (TanStack
  // returns a fresh result object every render) — otherwise this callback's
  // identity changes each render and breaks the memo on every row.
  const createCategoryAsync = createCategoryMutation.mutateAsync;
  const onCreateCategory = useCallback(
    (name: string) =>
      createCategoryAsync({ name, kind: "expense", group_id: null }),
    [createCategoryAsync],
  );

  // Stable so memoised rows don't re-render when an unrelated row opens the
  // delete confirm.
  const handleRequestDelete = useCallback(
    (tx: Transaction) => setConfirmDelete(tx),
    [],
  );

  // Same idea for "Create rule": just opens the seeded modal, so the callback
  // identity stays stable across renders and rows keep their memo.
  const handleCreateRule = useCallback(
    (tx: Transaction) => setRuleSeedTx(tx),
    [],
  );
  const createRule = useCreateRule();
  const handleSubmitRule = useCallback(
    async (fields: RuleFields, applyToExisting: boolean | null) => {
      await createRule.mutateAsync({ fields, applyToExisting });
    },
    [createRule],
  );

  // The seed for the modal, derived from the clicked transaction: match its
  // description and pre-assign its current category (if any). Recomputed only
  // when the source row changes.
  const ruleSeed = useMemo((): Partial<RuleFields> | undefined => {
    if (!ruleSeedTx) return undefined;
    const description = ruleSeedTx.description?.trim() ?? "";
    return {
      name: description || "New rule",
      category_id: ruleSeedTx.category_id,
      tree: {
        type: "group",
        operator: "and",
        children: [
          {
            type: "comparison",
            field: "description",
            op: "contains",
            value: description,
          },
        ],
      },
    };
  }, [ruleSeedTx]);

  const sortedTransactions = useMemo(() => {
    const copy = [...transactions];
    copy.sort((a, b) => compareTx(a, b, sort, categoriesById));
    return copy;
  }, [transactions, sort, categoriesById]);

  // Keep the "add a transaction" row where new rows actually land: at the top
  // under the default newest-first sort, so it's visible without scrolling to
  // the bottom of a long ledger. Any other sort puts it back at the end.
  const draftAtTop = sort.col === "date" && sort.direction === "desc";

  // --- Row virtualization -------------------------------------------------
  // The page body is the only scroller, so we use the window virtualizer to
  // keep that single scrollbar. Rows are a fixed height (GRID_ROW_HEIGHT), so
  // positions are pure arithmetic — no per-row measurement.
  const tbodyRef = useRef<HTMLTableSectionElement>(null);
  const [scrollMargin, setScrollMargin] = useState(0);
  // scrollMargin = the document offset of the first ledger row, so the
  // virtualizer knows where the list sits relative to window scroll. The draft
  // row (also fixed height) sits above the list when draftAtTop, so add it.
  useLayoutEffect(() => {
    const measure = () => {
      const el = tbodyRef.current;
      if (!el) return;
      const top = el.getBoundingClientRect().top + window.scrollY;
      setScrollMargin(top + (draftAtTop ? GRID_ROW_HEIGHT : 0));
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [draftAtTop, selectedAccount?.id]);

  const rowVirtualizer = useWindowVirtualizer({
    count: sortedTransactions.length,
    estimateSize: () => GRID_ROW_HEIGHT,
    overscan: ROW_OVERSCAN,
    scrollMargin,
  });

  // The row currently holding focus, pinned into the rendered set so editing it
  // and scrolling away never unmounts (and thus never auto-saves) it. Tracked
  // by tx id so it survives re-sorts.
  const [editingTxId, setEditingTxId] = useState<number | null>(null);
  const handleEditingChange = useCallback(
    (txId: number | null) => setEditingTxId(txId),
    [],
  );
  const editingIndex = useMemo(() => {
    if (editingTxId == null) return null;
    const i = sortedTransactions.findIndex((t) => t.id === editingTxId);
    return i < 0 ? null : i;
  }, [editingTxId, sortedTransactions]);
  // ------------------------------------------------------------------------

  const highlightFor = useCallback(
    (tx: Transaction): RowHighlight | undefined => {
      if (tx.category_id == null) return undefined;
      const cat = categoriesById.get(tx.category_id);
      if (!cat?.system) return undefined;
      return SYSTEM_CATEGORY_HIGHLIGHT[cat.name];
    },
    [categoriesById],
  );

  // The opening-balance row is system-managed: editable amount, but not
  // selectable or deletable. Keep it out of bulk selection so "select all" and
  // shift-ranges never try to delete it.
  const isOpeningRow = useCallback(
    (tx: Transaction) => highlightFor(tx) === "opening",
    [highlightFor],
  );
  // The opening row is the only one that can't be selected (it's system-managed
  // and undeletable). Pending rows *are* selectable — they can be checked,
  // copied and deleted; they just can't be edited or AI-categorised.
  const selectableTransactions = useMemo(
    () => sortedTransactions.filter((t) => !isOpeningRow(t)),
    [sortedTransactions, isOpeningRow],
  );

  const { widths, setWidth } = useColumnResize(INITIAL_COLUMN_WIDTHS);

  // Rows from the most recent import get a one-shot green fade. Null outside the
  // brief window after an import, so existing rows never animate.
  const { recentImportBatchId } = useImport();
  const justImportedIds = useMemo(() => {
    if (recentImportBatchId == null) return null;
    return new Set(
      transactions
        .filter((t) => t.import_batch_id === recentImportBatchId)
        .map((t) => t.id),
    );
  }, [transactions, recentImportBatchId]);

  // The grid drops per-cell currency symbols in favour of a code in the column
  // header (e.g. "Outflow (AUD)"). Only meaningful when a single account is
  // selected; the all-accounts view interleaves currencies so the code is
  // omitted there.
  const currencySuffix = selectedAccount ? ` (${selectedAccount.currency})` : "";

  // A running balance only makes sense within a single account's ledger; in the
  // all-accounts view rows from different accounts (and currencies) interleave,
  // so the column is hidden. The balances are keyed by tx id and built in
  // chronological order, so they're stable no matter how the grid is sorted.
  // A narrowing filter leaves us holding only a subset of the ledger, so the
  // cumulative walk would be wrong — hide the column then too.
  const showBalance = selectedAccount != null && !filtered;
  // The all-accounts view interleaves rows from different accounts, so show
  // which account each belongs to. Mutually exclusive with the Balance column
  // (a running balance only makes sense within one account).
  const showAccount = selectedAccount == null;
  const balances = useMemo(
    () => (showBalance ? runningBalance(transactions, categoriesById) : null),
    [showBalance, transactions, categoriesById],
  );

  // "Set current balance" back-solves the opening balance from today's figure:
  //   opening += desiredNow − ledgerNow.
  // ledgerNow is the full sum of the account's transactions, so it's only right
  // when we hold that whole history — the same condition as the Balance column
  // (single account, unfiltered). And there's nothing to solve for until the
  // account has a real transaction beyond its opening row, so gate on that too.
  const currentLedgerBalance = useMemo(
    () => transactions.reduce((sum, t) => sum + t.amount, 0),
    [transactions],
  );
  const canSetCurrentBalance =
    showBalance && selectableTransactions.length > 0;

  // Fixed total so columns keep their dragged widths; the table scrolls
  // horizontally rather than reflowing. Balance/Account only count when shown.
  const totalWidth =
    SELECT_COL_WIDTH +
    ACTION_COL_WIDTH +
    widths.date +
    widths.description +
    widths.category +
    widths.outflow +
    widths.inflow +
    widths.notes +
    widths.owner +
    (showBalance ? widths.balance : 0) +
    (showAccount ? widths.account : 0);
  const colSpan = 9 + (showBalance ? 1 : 0) + (showAccount ? 1 : 0);

  // When the visible ledger changes (switching accounts), swap selection + sort
  // to that account's remembered state — so the bulk bar never counts rows from
  // another account, yet each account keeps its own selection. Done by adjusting
  // state during render — React's recommended alternative to an effect for
  // "reset when a prop changes".
  const [selectionAccountId, setSelectionAccountId] = useState(
    selectedAccount?.id,
  );
  if (selectionAccountId !== selectedAccount?.id) {
    setSelectionAccountId(selectedAccount?.id);
    const cached = gridViewStateByAccount.get(viewStateKey(selectedAccount?.id));
    setSelectedIds(new Set(cached?.selectedIds ?? []));
    setSort(cached?.sort ?? DEFAULT_SORT);
    setAnchorIndex(null);
  }

  // Persist selection + sort for this account so they survive navigation away.
  useEffect(() => {
    gridViewStateByAccount.set(viewStateKey(selectedAccount?.id), {
      selectedIds: [...selectedIds],
      sort,
    });
  }, [selectedAccount?.id, selectedIds, sort]);

  // `onSelect` is passed to every memoised row, so it must keep a stable
  // identity — otherwise it changes whenever the sorted list does (i.e. after
  // any edit) and re-renders the whole ledger. Read the things it needs from
  // latest-value refs instead of closing over them as deps. (Updated in an
  // effect so we never read/write refs during render.)
  const latest = useRef({ sortedTransactions, isOpeningRow, anchorIndex });
  useEffect(() => {
    latest.current = { sortedTransactions, isOpeningRow, anchorIndex };
  });
  const toggleRowSelected = useCallback((index: number, shiftKey: boolean) => {
    const { sortedTransactions: rows, isOpeningRow: isOpening, anchorIndex: anchor } =
      latest.current;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (shiftKey && anchor !== null) {
        const lo = Math.min(anchor, index);
        const hi = Math.max(anchor, index);
        for (let i = lo; i <= hi; i++) {
          const row = rows[i];
          if (!isOpening(row)) next.add(row.id);
        }
      } else {
        const id = rows[index].id;
        if (next.has(id)) next.delete(id);
        else next.add(id);
      }
      return next;
    });
    setAnchorIndex(index);
  }, []);

  // Only count/act on selected rows that are actually on screen, so a stale id
  // (e.g. a row removed by the single-row delete or undo) never inflates the
  // count or gets sent to a batch delete that would 404.
  const selectedVisibleIds = useMemo(
    () =>
      selectableTransactions
        .filter((t) => selectedIds.has(t.id))
        .map((t) => t.id),
    [selectableTransactions, selectedIds],
  );
  const selectedCount = selectedVisibleIds.length;
  const allSelected =
    selectedCount > 0 && selectedCount === selectableTransactions.length;
  const someSelected = selectedCount > 0;

  const toggleSelectAll = useCallback(() => {
    setSelectedIds((prev) => {
      const everySelected =
        selectableTransactions.length > 0 &&
        selectableTransactions.every((t) => prev.has(t.id));
      return everySelected
        ? new Set()
        : new Set(selectableTransactions.map((t) => t.id));
    });
    setAnchorIndex(null);
  }, [selectableTransactions]);

  const handleBatchDelete = useCallback(async () => {
    await deleteManyAsync(selectedVisibleIds);
    setSelectedIds(new Set());
    setAnchorIndex(null);
  }, [deleteManyAsync, selectedVisibleIds]);

  const handleCopySelected = useCallback(async () => {
    // Same set the other bulk actions use: selected rows that are on screen, in
    // display order.
    const rows = selectableTransactions.filter((t) => selectedIds.has(t.id));
    if (rows.length === 0) return;
    try {
      await navigator.clipboard.writeText(
        selectedToTsv(rows, categoriesById, accountsById, usersById),
      );
      showSuccessNotification(
        `Copied ${rows.length} transaction${rows.length === 1 ? "" : "s"} to the clipboard.`,
      );
    } catch (e) {
      showErrorNotification(String(e), "Couldn't copy to the clipboard");
    }
  }, [selectableTransactions, selectedIds, categoriesById, accountsById, usersById]);

  const toggleSort = useCallback((col: SortCol) => {
    setSort((prev) =>
      prev.col === col
        ? { col, direction: prev.direction === "asc" ? "desc" : "asc" }
        : {
            col,
            direction: col === "date" || col === "amount" ? "desc" : "asc",
          },
    );
  }, []);

  const handleSave = useCallback(
    async (id: number, fields: TransactionFields) => {
      await updateAsync({ id, fields });
    },
    [updateAsync],
  );

  // Persist the recomputed opening-balance amount. Reuses the normal update
  // command (so it's undoable) and overwrites only the amount — the opening
  // row's system-managed date/category are sent back unchanged.
  const handleSetOpeningAmount = useCallback(
    async (openingTx: Transaction, newOpeningAmount: number) => {
      await updateAsync({
        id: openingTx.id,
        fields: {
          date: openingTx.date,
          description: openingTx.description,
          category_id: openingTx.category_id,
          amount: newOpeningAmount,
          account_id: openingTx.account_id,
          notes: openingTx.notes,
          owner_id: openingTx.owner_id,
        },
      });
    },
    [updateAsync],
  );

  const handleCreate = useCallback(
    async (fields: TransactionFields) => {
      await createAsync(fields);
    },
    [createAsync],
  );

  const handleDelete = useCallback(async () => {
    if (!confirmDelete) return;
    await deleteAsync(confirmDelete.id);
  }, [confirmDelete, deleteAsync]);

  // Up/Down moves the cursor to the same column of the adjacent row. Handled in
  // the capture phase so it runs before the input's own key handling — that
  // stops a NumberInput from stepping its value on arrows. Open dropdowns (the
  // category combobox, a date calendar) flag themselves with
  // data-mantine-stop-propagation; we leave those alone so arrows still walk
  // their options.
  const handleArrowNav = useCallback((e: React.KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const active = document.activeElement as HTMLElement | null;
    if (!active) return;
    if (active.getAttribute("data-mantine-stop-propagation") === "true") return;
    const cell = active.closest("td, th");
    const row = active.closest("tr");
    if (!cell || !row) return;
    const colIndex = Array.from(row.children).indexOf(cell);
    if (colIndex < 0) return;
    const targetRow = (
      e.key === "ArrowDown" ? row.nextElementSibling : row.previousElementSibling
    ) as HTMLElement | null;
    const input = (
      targetRow?.children[colIndex] as HTMLElement | undefined
    )?.querySelector<HTMLElement>("input, textarea");
    if (!input || !targetRow) return;
    e.preventDefault();
    e.stopPropagation();
    // Scroll the target into view ourselves rather than relying on focus()'s
    // implicit scroll: that advances the window so the virtualizer keeps
    // rendering rows ahead (otherwise arrowing past the viewport runs out of
    // overscan and stops), and lets us account for the sticky header. Moving up,
    // the target must clear the sticky <thead> — its bottom edge is the real top
    // boundary, otherwise the row hides behind the header.
    const thead = row.closest("table")?.querySelector("thead");
    const headerBottom = thead?.getBoundingClientRect().bottom ?? 0;
    const rect = targetRow.getBoundingClientRect();
    if (rect.top < headerBottom) {
      window.scrollBy({ top: rect.top - headerBottom });
    } else if (rect.bottom > window.innerHeight) {
      window.scrollBy({ top: rect.bottom - window.innerHeight });
    }
    input.focus({ preventScroll: true });
    if (
      input instanceof HTMLInputElement &&
      input.type !== "checkbox" &&
      input.type !== "radio"
    ) {
      input.select();
    }
  }, []);

  // Render one existing row by its index in the sorted list. Shared by the
  // visible window and the pinned (being-edited) row.
  const renderRow = (index: number) => {
    const tx = sortedTransactions[index];
    return (
      <ExistingRow
        key={tx.id}
        tx={tx}
        index={index}
        selected={selectedIds.has(tx.id)}
        onSelect={toggleRowSelected}
        highlight={highlightFor(tx)}
        locked={isOpeningRow(tx)}
        openingAction={
          isOpeningRow(tx) && canSetCurrentBalance && selectedAccount ? (
            <SetCurrentBalanceAction
              openingAmount={tx.amount}
              currentBalance={currentLedgerBalance}
              currency={selectedAccount.currency}
              onApply={(newAmount) => handleSetOpeningAmount(tx, newAmount)}
            />
          ) : undefined
        }
        justImported={justImportedIds?.has(tx.id) ?? false}
        accountName={
          showAccount ? (accountsById.get(tx.account_id)?.name ?? "") : undefined
        }
        balance={balances?.get(tx.id)}
        batch={
          tx.import_batch_id != null
            ? batchesById?.get(tx.import_batch_id)
            : undefined
        }
        currency={currencyFor(tx.account_id)}
        categories={categories}
        groups={groups}
        users={users}
        onCreateCategory={onCreateCategory}
        onSave={handleSave}
        onRequestDelete={handleRequestDelete}
        onCreateRule={handleCreateRule}
        onEditingChange={handleEditingChange}
      />
    );
  };

  // The virtualized body: only the on-screen window (plus the pinned editing
  // row) is mounted; everything else is collapsed into spacer rows that hold the
  // table's true scroll height. With a fixed row height, a row's offset is just
  // index * GRID_ROW_HEIGHT, so no measurement is needed.
  const buildVirtualRows = () => {
    const items = rowVirtualizer.getVirtualItems();
    if (items.length === 0) return null;
    let indices = items.map((it) => it.index);
    const first = indices[0];
    const last = indices[indices.length - 1];
    // Keep the focused row rendered even if it scrolled out of the window.
    if (editingIndex != null && (editingIndex < first || editingIndex > last)) {
      indices =
        editingIndex < first
          ? [editingIndex, ...indices]
          : [...indices, editingIndex];
    }
    const nodes: React.ReactNode[] = [];
    let cursor = 0;
    for (const index of indices) {
      if (index > cursor) {
        nodes.push(
          <SpacerRow
            key={`sp-${cursor}`}
            height={(index - cursor) * GRID_ROW_HEIGHT}
            colSpan={colSpan}
          />,
        );
      }
      nodes.push(renderRow(index));
      cursor = index + 1;
    }
    const trailing = sortedTransactions.length - cursor;
    if (trailing > 0) {
      nodes.push(
        <SpacerRow
          key="sp-end"
          height={trailing * GRID_ROW_HEIGHT}
          colSpan={colSpan}
        />,
      );
    }
    return nodes;
  };

  return (
    <Box style={{ position: "relative" }}>
      {/* Floating overlay just above the grid (over the filters / title row) —
          absolutely positioned so showing or hiding it moves nothing. */}
      {someSelected && (
        <Group gap="sm" p="xs" className={styles.bulkBar}>
          <Text size="sm" fw={500}>
            {selectedCount} selected
          </Text>
          {onCategorizeSelected && (
            <Button
              size="xs"
              variant="light"
              leftSection={<SparklesIcon style={{ width: 14, height: 14 }} />}
              onClick={() => onCategorizeSelected(selectedVisibleIds)}
            >
              Categorise with AI
            </Button>
          )}
          <Button
            size="xs"
            variant="light"
            leftSection={<ClipboardIcon style={{ width: 14, height: 14 }} />}
            onClick={() => void handleCopySelected()}
          >
            Copy to clipboard
          </Button>
          <Button
            size="xs"
            color="red"
            variant="light"
            leftSection={<TrashIcon style={{ width: 14, height: 14 }} />}
            onClick={() => setConfirmBatchDelete(true)}
          >
            Delete selected
          </Button>
          <Button
            size="xs"
            variant="subtle"
            onClick={() => {
              setSelectedIds(new Set());
              setAnchorIndex(null);
            }}
          >
            Clear
          </Button>
        </Group>
      )}
      {/* Desktop: no inner scroll container — the page (document body) is the
          only scroller, so there's a single scrollbar. The table simply
          overflows horizontally onto the body when its fixed columns are wider
          than the content area, and the header stays put via stickyHeader,
          offset below the fixed app header. Mobile (containHorizontalScroll):
          the table scrolls inside this Box so the document never widens (see
          the prop doc); sticky is off since it can't cross the overflow
          boundary. table-layout: fixed makes the header widths authoritative
          so column drags stick. */}
      <Box
        style={containHorizontalScroll ? { overflowX: "auto" } : undefined}
      >
        <DataTable
          stickyHeader={!containHorizontalScroll}
          stickyHeaderOffset="var(--app-shell-header-offset, 56px)"
          onKeyDownCapture={handleArrowNav}
          style={
            {
              tableLayout: "fixed",
              width: totalWidth,
              minWidth: totalWidth,
              // Paint the table with the theme background so any region the
              // virtualizer hasn't filled yet during a fast scroll shows the app
              // background instead of the webview's raw white backdrop.
              backgroundColor: "var(--mantine-color-body)",
              "--grid-row-height": `${GRID_ROW_HEIGHT}px`,
            } as React.CSSProperties
          }
        >
          {/* Column widths live on <col>, not the <th>: with a sticky header the
              th's are position: sticky, and fixed-layout ignores a positioned
              cell's width — so without this every column collapses to equal width.
              Order must match the header/body cells exactly. */}
          <colgroup>
            <col style={{ width: SELECT_COL_WIDTH }} />
            {showAccount && <col style={{ width: widths.account }} />}
            <col style={{ width: widths.date }} />
            <col style={{ width: widths.description }} />
            <col style={{ width: widths.category }} />
            <col style={{ width: widths.outflow }} />
            <col style={{ width: widths.inflow }} />
            {showBalance && <col style={{ width: widths.balance }} />}
            <col style={{ width: widths.notes }} />
            <col style={{ width: widths.owner }} />
            <col style={{ width: ACTION_COL_WIDTH }} />
          </colgroup>
          <Table.Thead>
            <Table.Tr>
              <Table.Th style={{ width: SELECT_COL_WIDTH }}>
                <Checkbox
                  aria-label="Select all transactions"
                  checked={allSelected}
                  indeterminate={someSelected && !allSelected}
                  onChange={toggleSelectAll}
                />
              </Table.Th>
              {showAccount && (
                <Table.Th style={{ width: widths.account }}>
                  Account
                  <ResizeHandle onResize={(w) => setWidth("account", w)} />
                </Table.Th>
              )}
              <SortHeader
                label="Date"
                col="date"
                sort={sort}
                onClick={toggleSort}
                width={widths.date}
                onResize={(w) => setWidth("date", w)}
              />
              <SortHeader
                label="Description"
                col="description"
                sort={sort}
                onClick={toggleSort}
                width={widths.description}
                onResize={(w) => setWidth("description", w)}
              />
              <SortHeader
                label="Category"
                col="category"
                sort={sort}
                onClick={toggleSort}
                width={widths.category}
                onResize={(w) => setWidth("category", w)}
              />
              <SortHeader
                label={`Outflow${currencySuffix}`}
                col="amount"
                sort={sort}
                onClick={toggleSort}
                width={widths.outflow}
                align="right"
                onResize={(w) => setWidth("outflow", w)}
              />
              <SortHeader
                label={`Inflow${currencySuffix}`}
                col="amount"
                sort={sort}
                onClick={toggleSort}
                width={widths.inflow}
                align="right"
                onResize={(w) => setWidth("inflow", w)}
              />
              {showBalance && (
                <Table.Th
                  style={{
                    width: widths.balance,
                    textAlign: "right",
                  }}
                >
                  {`Balance${currencySuffix}`}
                  <ResizeHandle onResize={(w) => setWidth("balance", w)} />
                </Table.Th>
              )}
              <Table.Th style={{ width: widths.notes }}>
                Notes
                <ResizeHandle onResize={(w) => setWidth("notes", w)} />
              </Table.Th>
              <Table.Th style={{ width: widths.owner }}>
                Owner
                <ResizeHandle onResize={(w) => setWidth("owner", w)} />
              </Table.Th>
              <Table.Th style={{ width: ACTION_COL_WIDTH }} />
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody ref={tbodyRef}>
            {selectedAccount && draftAtTop && (
              <DraftRow
                key={selectedAccount.id}
                accountId={selectedAccount.id}
                currency={selectedAccount.currency}
                onCreate={handleCreate}
                categories={categories}
                groups={groups}
                users={users}
                onCreateCategory={onCreateCategory}
                showBalance={showBalance}
              />
            )}
            {loading && sortedTransactions.length === 0 && (
              <Table.Tr>
                <Table.Td colSpan={colSpan}>
                  <Group justify="center" py="lg" gap="xs">
                    <Loader size="sm" />
                    <Text c="dimmed">Loading transactions…</Text>
                  </Group>
                </Table.Td>
              </Table.Tr>
            )}
            {!loading && sortedTransactions.length === 0 && (
              <Table.Tr>
                <Table.Td colSpan={colSpan}>
                  <Text c="dimmed" ta="center" py="lg">
                    {selectedAccount
                      ? `No transactions yet — add one in the row ${
                          draftAtTop ? "above" : "below"
                        }.`
                      : "No transactions yet."}
                  </Text>
                </Table.Td>
              </Table.Tr>
            )}
            {sortedTransactions.length > 0 && buildVirtualRows()}
            {selectedAccount && !draftAtTop && (
              <DraftRow
                key={selectedAccount.id}
                accountId={selectedAccount.id}
                currency={selectedAccount.currency}
                onCreate={handleCreate}
                categories={categories}
                groups={groups}
                users={users}
                onCreateCategory={onCreateCategory}
                showBalance={showBalance}
              />
            )}
          </Table.Tbody>
        </DataTable>
      </Box>

      <ConfirmDeleteModal
        opened={!!confirmDelete}
        onClose={() => setConfirmDelete(null)}
        onConfirm={handleDelete}
        title="Delete transaction?"
        message={`Delete this ${
          confirmDelete
            ? formatMoney(
                confirmDelete.amount,
                currencyFor(confirmDelete.account_id),
              )
            : ""
        } transaction?`}
        detail="You can undo this."
      />

      <ConfirmDeleteModal
        opened={confirmBatchDelete}
        onClose={() => setConfirmBatchDelete(false)}
        onConfirm={handleBatchDelete}
        title="Delete transactions?"
        message={`Delete ${selectedCount} selected transaction(s)?`}
        detail="They're removed together and a single undo brings them all back."
      />

      <RuleFormModal
        opened={!!ruleSeedTx}
        onClose={() => setRuleSeedTx(null)}
        onSubmit={handleSubmitRule}
        seed={ruleSeed}
      />
    </Box>
  );
};
