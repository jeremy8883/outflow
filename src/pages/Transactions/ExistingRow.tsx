import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type { ReactNode } from "react";
import { Checkbox, Group, Table, ThemeIcon, Tooltip } from "@mantine/core";
import {
  ClockIcon,
  DevicePhoneMobileIcon,
  DocumentTextIcon,
  FunnelIcon,
  TrashIcon,
} from "@heroicons/react/24/outline";

import { IconButton } from "../../components/IconButton";
import { ImportDetailsModal } from "../../components/ImportDetailsModal";

import { DateCell, TextCell } from "../../containers/DataTable";
import dtStyles from "../../containers/DataTable/DataTable.module.css";
import { useFormatDate } from "../../contexts/SettingsProvider";
import { decimalsFor, formatAmount } from "../../utils/money";
import { showErrorNotification } from "../../utils/notifications";
import type { User } from "../../api/users";
import type {
  Category,
  CategoryGroup,
  ImportBatch,
  Transaction,
  TransactionFields,
} from "../../types";

import { AmountCells } from "./AmountCells";
import { CategoryCell } from "./CategoryCell";
import { OwnerCell } from "./OwnerCell";
import { txToValues, valuesToFields } from "./schema";
import { useTxRowForm } from "./useTxRowForm";

/** Special system rows that get a tinted background in the ledger. */
export type RowHighlight = "correction" | "opening" | "pending";

const HIGHLIGHT_BG: Record<RowHighlight, string> = {
  correction: "var(--mantine-color-orange-light)",
  opening: "var(--mantine-color-yellow-light)",
  // Pending rows read as "provisional" — a neutral grey, distinct from the
  // yellow opening tint.
  pending: "var(--mantine-color-gray-light)",
};

type Props = {
  tx: Transaction;
  /** Position within the sorted rows — anchors shift-click range selection. */
  index: number;
  selected: boolean;
  onSelect: (index: number, shiftKey: boolean) => void;
  /** Tints system rows (Correction / Opening Balance). Selection still wins. */
  highlight?: RowHighlight;
  /** The opening-balance row: amount and date are editable, but its
   *  category/notes are system-managed (read-only) and it can't be selected or
   *  deleted. */
  locked?: boolean;
  /** Action rendered in the locked row's trailing cell (where the delete button
   *  sits on normal rows) — used for the opening row's "set current balance". */
  openingAction?: ReactNode;
  /** Plays a one-shot green fade — set on rows from a just-completed import. */
  justImported?: boolean;
  /** Account name to show in the all-accounts view; omitted (single-account
   *  view) hides the read-only Account cell so column counts stay aligned. */
  accountName?: string;
  /** Running balance after this transaction. Omitted (all-accounts view) hides
   *  the read-only Balance cell so column counts stay aligned with the header. */
  balance?: number;
  /** The import batch this row came from, when imported — drives the
   *  "Imported from <file>" action and its details modal. */
  batch?: ImportBatch;
  /** Currency of this row's account, for formatting balances in the modal. */
  currency?: string;
  /** Category data + creator, passed once from the grid (not subscribed per
   *  row) and forwarded to the CategoryCell. */
  categories: Category[];
  groups: CategoryGroup[];
  /** The household's users, for the Owner column's picker. */
  users: User[];
  onCreateCategory: (name: string) => Promise<Category>;
  onSave: (id: number, fields: TransactionFields) => Promise<void>;
  onRequestDelete: (tx: Transaction) => void;
  /** Opens the "New rule" modal pre-filled from this transaction. */
  onCreateRule: (tx: Transaction) => void;
  /** Reports which row holds keyboard focus so the virtualizer can keep the
   *  row being edited mounted even when it scrolls out of view — otherwise
   *  unmounting it would blur the cell and trigger a save the user didn't ask
   *  for. Fires the tx id on focus, null when focus leaves the row. */
  onEditingChange?: (txId: number | null) => void;
};

const ExistingRowInner = ({
  tx,
  index,
  selected,
  onSelect,
  highlight,
  locked = false,
  openingAction,
  justImported,
  accountName,
  balance,
  batch,
  currency,
  categories,
  groups,
  users,
  onCreateCategory,
  onSave,
  onRequestDelete,
  onCreateRule,
  onEditingChange,
}: Props) => {
  const formatDate = useFormatDate();
  const [importDetailsOpen, setImportDetailsOpen] = useState(false);
  const isImported = tx.import_batch_id != null;
  // Originated as (or merged) a phone Google Wallet capture — the timestamp
  // survives the pending→posted lifecycle, so a cleared bank row that consumed
  // a capture still carries it (see commands/capture.rs).
  const isCaptured = tx.captured_at != null;
  // Pending rows are read-only except for the category, notes and owner: the
  // bank-supplied fields are replaced wholesale on the next pending import,
  // but those three are carried over — both onto the refreshed pending row and
  // onto the posted row when the transaction clears (see commands/import.rs).
  const isPending = tx.is_pending;

  const decimals = decimalsFor(currency);
  const defaultValues = useMemo(() => txToValues(tx, currency), [tx, currency]);
  const { values, errors, isDirty, setField, reset, validate } =
    useTxRowForm(defaultValues);
  const hasError = Object.values(errors).some(Boolean);

  // A one-shot green pulse confirming a save landed (the grid auto-saves on
  // blur, so there's no toast — this is the only success feedback). Cleared on
  // animationend so the next save re-triggers it.
  const [flashSaved, setFlashSaved] = useState(false);
  // A save that *failed* on the backend (vs. a local validation error). Keeps
  // the row marked until a later save succeeds, so an unsaved edit caused by a
  // server hiccup can't be mistaken for a saved one.
  const [saveFailed, setSaveFailed] = useState(false);

  // Resync when the tx changes from outside (after a mutation patches/refetches
  // this row in the cache).
  useEffect(() => {
    reset(defaultValues);
  }, [defaultValues, reset]);

  // Blurring a cell saves the row — but only if it's dirty and valid. A failed
  // validation surfaces inline (errors) and leaves the row dirty/unsaved; we
  // don't yank focus back, so the cursor goes where the user clicked.
  const commit = useCallback(async () => {
    if (!isDirty) return;
    const valid = validate();
    if (!valid) return;
    try {
      await onSave(tx.id, valuesToFields(valid, tx.account_id, currency));
      // The successful save patches this row in the cache, which updates `tx`
      // and re-syncs the form via the effect above — no manual reset needed.
      setSaveFailed(false);
      setFlashSaved(true);
    } catch (e) {
      // Leave the row dirty (the user's edit is still there to retry) and mark
      // it failed so it stays flagged red until a save finally succeeds.
      setSaveFailed(true);
      showErrorNotification(String(e), "Couldn't update transaction");
    }
  }, [isDirty, validate, onSave, tx.id, tx.account_id, currency]);

  const setDate = useCallback((v: string) => setField("date", v), [setField]);
  const setDescription = useCallback(
    (v: string) => setField("description", v),
    [setField],
  );
  const setCategory = useCallback(
    (v: string | null) => setField("category_id", v),
    [setField],
  );
  const setNotes = useCallback((v: string) => setField("notes", v), [setField]);
  const setOwner = useCallback(
    (v: string | null) => setField("owner_id", v),
    [setField],
  );
  const setAmount = useCallback(
    (field: "outflow" | "inflow", v: string) => setField(field, v),
    [setField],
  );

  // Escape reverts the row to the saved values but keeps the cursor where it is
  // and selects the text, so a mistaken edit can be abandoned and retyped
  // without losing your place. An open dropdown/calendar (data-mantine-stop-
  // propagation) handles its own Escape first, so we leave that case alone.
  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLTableRowElement>) => {
      if (e.key !== "Escape") return;
      const active = document.activeElement as HTMLElement | null;
      if (active?.getAttribute("data-mantine-stop-propagation") === "true") {
        return;
      }
      reset(defaultValues);
      // Reverting abandons the unsaved edit, so a prior save failure no longer
      // applies — clear the red flag.
      setSaveFailed(false);
      // Select after the reset's re-render lands so the selection sticks.
      if (
        active instanceof HTMLInputElement ||
        active instanceof HTMLTextAreaElement
      ) {
        requestAnimationFrame(() => {
          active.focus();
          active.select();
        });
      }
    },
    [reset, defaultValues],
  );

  // Provenance action + its details modal, shown on imported and/or captured
  // rows. An imported row keeps the file icon/label even when it also merged a
  // capture (the modal shows both); a capture-only row gets the phone icon.
  // The modal portals out of the table, so it can live in the row's cell.
  const importButton =
    isImported || isCaptured ? (
      <IconButton
        size="sm"
        label={
          isImported
            ? `Imported from ${batch?.filename ?? "import"}`
            : "Captured from Google Wallet"
        }
        onClick={() => setImportDetailsOpen(true)}
      >
        {isImported ? (
          <DocumentTextIcon style={{ width: 16, height: 16 }} />
        ) : (
          <DevicePhoneMobileIcon style={{ width: 16, height: 16 }} />
        )}
      </IconButton>
    ) : null;
  const importModal =
    isImported || isCaptured ? (
      <ImportDetailsModal
        opened={importDetailsOpen}
        onClose={() => setImportDetailsOpen(false)}
        transaction={tx}
        batch={batch}
        currency={currency}
      />
    ) : null;

  // onClick (a MouseEvent, so it carries shiftKey) fires before the checkbox's
  // onChange; stash the modifier there and read it in onChange for range-select.
  const shiftRef = useRef(false);

  return (
    <Table.Tr
      className={
        [
          justImported ? dtStyles.justImported : "",
          flashSaved ? dtStyles.saveFlash : "",
        ]
          .filter(Boolean)
          .join(" ") || undefined
      }
      bg={
        hasError || saveFailed
          ? "var(--mantine-color-red-light)"
          : selected
            ? "var(--mantine-color-blue-light)"
            : isPending
              ? HIGHLIGHT_BG.pending
              : highlight
                ? HIGHLIGHT_BG[highlight]
                : undefined
      }
      onAnimationEnd={() => setFlashSaved(false)}
      onKeyDown={handleKeyDown}
      onFocus={() => onEditingChange?.(tx.id)}
      onBlur={(e) => {
        // Only clear when focus actually moves to an element outside this row
        // (relatedTarget is the element gaining focus) — not when hopping
        // between cells within it, and not on a blur with NO successor
        // (relatedTarget null): on phones that's the scroll gesture or the
        // keyboard dismissing, and unpinning then would let the virtualizer
        // unmount the row mid-edit and throw away its unsaved cell state.
        // The pin lingering until focus lands elsewhere costs one extra
        // rendered row.
        const next = e.relatedTarget as Node | null;
        if (next !== null && !e.currentTarget.contains(next)) {
          onEditingChange?.(null);
        }
      }}
    >
      <Table.Td>
        <Checkbox
          aria-label="Select transaction"
          checked={selected}
          disabled={locked}
          onClick={(e) => {
            shiftRef.current = e.shiftKey;
          }}
          onChange={() => onSelect(index, shiftRef.current)}
        />
      </Table.Td>
      {accountName !== undefined && (
        <Table.Td c="dimmed">{accountName}</Table.Td>
      )}
      {isPending ? (
        // A pending row's bank-supplied fields render static and dimmed
        // (mirroring the locked branch), the amount included, and the trailing
        // cell carries a "Pending" badge. The category, notes and owner are
        // editable: all three are carried over when the pending set refreshes
        // and when the row clears, so filing early isn't wasted work.
        <>
          <Table.Td c="dimmed">{formatDate(tx.date)}</Table.Td>
          <Table.Td c="dimmed">{tx.description ?? ""}</Table.Td>
          <CategoryCell
            name="category_id"
            value={values.category_id}
            placeholder="Uncategorized"
            onChange={setCategory}
            onBlur={commit}
            categories={categories}
            groups={groups}
            onCreateCategory={onCreateCategory}
          />
          <AmountCells
            readOnly
            outflow={values.outflow}
            inflow={values.inflow}
            decimals={decimals}
            onChange={setAmount}
          />
          {balance !== undefined && (
            <Table.Td ta="right" c="dimmed">
              {formatAmount(balance, currency)}
            </Table.Td>
          )}
          <TextCell
            name="notes"
            value={values.notes}
            onChange={setNotes}
            onBlur={commit}
          />
          <OwnerCell
            name="owner_id"
            value={values.owner_id}
            onChange={setOwner}
            onBlur={commit}
            users={users}
          />
          <Table.Td>
            <Group gap={4} justify="center" wrap="nowrap">
              <Tooltip label="Pending transaction" withArrow>
                <ThemeIcon
                  variant="light"
                  color="yellow"
                  size="sm"
                  radius="xl"
                  role="img"
                  aria-label="Pending transaction"
                >
                  <ClockIcon style={{ width: 14, height: 14 }} />
                </ThemeIcon>
              </Tooltip>
              {importButton}
              <IconButton
                size="sm"
                label="Create rule from this transaction"
                onClick={() => onCreateRule(tx)}
              >
                <FunnelIcon style={{ width: 16, height: 16 }} />
              </IconButton>
              <IconButton
                size="sm"
                color="red"
                label="Delete transaction"
                onClick={() => onRequestDelete(tx)}
              >
                <TrashIcon style={{ width: 16, height: 16 }} />
              </IconButton>
            </Group>
            {importModal}
          </Table.Td>
        </>
      ) : locked ? (
        // The opening balance: its amount and date are editable (move it to align
        // with when the account really opened). Category and notes stay
        // system-managed, and the row has no delete action (the backend rejects
        // it too). The backend keeps the opening chronologically first, so it
        // can't be dated after the first real transaction.
        <>
          <DateCell
            name="date"
            value={values.date}
            error={errors.date}
            onChange={setDate}
            onBlur={commit}
          />
          <Table.Td c="dimmed">{tx.description ?? ""}</Table.Td>
          <Table.Td c="dimmed">—</Table.Td>
          <AmountCells
            outflow={values.outflow}
            inflow={values.inflow}
            outflowError={errors.outflow}
            inflowError={errors.inflow}
            decimals={decimals}
            onChange={setAmount}
            onBlur={commit}
          />
          {balance !== undefined && (
            <Table.Td ta="right" c="dimmed">
              {formatAmount(balance, currency)}
            </Table.Td>
          )}
          <Table.Td c="dimmed">{tx.notes ?? ""}</Table.Td>
          <Table.Td c="dimmed">—</Table.Td>
          <Table.Td>
            <Group gap={4} justify="center" wrap="nowrap">
              {importButton}
              {openingAction}
            </Group>
            {importModal}
          </Table.Td>
        </>
      ) : (
        <>
          <DateCell
            name="date"
            value={values.date}
            error={errors.date}
            onChange={setDate}
            onBlur={commit}
          />
          <TextCell
            name="description"
            value={values.description}
            onChange={setDescription}
            onBlur={commit}
          />
          <CategoryCell
            name="category_id"
            value={values.category_id}
            placeholder="Uncategorized"
            onChange={setCategory}
            onBlur={commit}
            categories={categories}
            groups={groups}
            onCreateCategory={onCreateCategory}
          />
          <AmountCells
            // An imported amount is locked — it came from the bank file and
            // shouldn't be changed by mistake. The rest of the row stays editable.
            readOnly={isImported}
            outflow={values.outflow}
            inflow={values.inflow}
            outflowError={errors.outflow}
            inflowError={errors.inflow}
            decimals={decimals}
            onChange={setAmount}
            onBlur={commit}
          />
          {balance !== undefined && (
            <Table.Td ta="right" c="dimmed">
              {formatAmount(balance, currency)}
            </Table.Td>
          )}
          <TextCell
            name="notes"
            value={values.notes}
            onChange={setNotes}
            onBlur={commit}
          />
          <OwnerCell
            name="owner_id"
            value={values.owner_id}
            onChange={setOwner}
            onBlur={commit}
            users={users}
          />
          <Table.Td>
            <Group gap={4} justify="center" wrap="nowrap">
              {importButton}
              <IconButton
                size="sm"
                label="Create rule from this transaction"
                onClick={() => onCreateRule(tx)}
              >
                <FunnelIcon style={{ width: 16, height: 16 }} />
              </IconButton>
              <IconButton
                size="sm"
                color="red"
                label="Delete transaction"
                onClick={() => onRequestDelete(tx)}
              >
                <TrashIcon style={{ width: 16, height: 16 }} />
              </IconButton>
            </Group>
            {importModal}
          </Table.Td>
        </>
      )}
    </Table.Tr>
  );
};

// Memoised so an in-place cache update (which replaces only the edited tx in the
// list) re-renders just the affected rows, not the whole ledger. Relies on the
// grid passing stable callbacks and category data.
export const ExistingRow = memo(ExistingRowInner);
