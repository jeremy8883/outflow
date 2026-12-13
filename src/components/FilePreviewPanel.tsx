import {
  Alert,
  Badge,
  Checkbox,
  Group,
  Loader,
  ScrollArea,
  Select,
  Stack,
  Table,
  Text,
  Tooltip,
} from "@mantine/core";
import { useEffect, useMemo, useState } from "react";

import { useCategories } from "../api/categories";
import { previewImport } from "../api/import";
import { ResizeHandle } from "../containers/DataTable";
import { useColumnResize } from "../containers/DataTable/useColumnResize";
import { DateInput } from "./DateInput";
import type {
  Account,
  ImportPreview,
  ImportPreviewRow,
  ImportRowStatus,
} from "../types";
import { DATE_FORMATS, IMPORT_FORMATS } from "../types";
import { useFormatDate } from "../contexts/SettingsProvider";
import { formatMoney } from "../utils/money";

/**
 * Everything the parent needs to render this file's status badge and to commit
 * it, lifted out of the panel's internal state. The panel reports a fresh copy
 * via `onStateChange` whenever any of these change, so a master-detail modal
 * can drive its file list + "import all" from the panels without owning the
 * preview/selection machinery itself.
 */
export type FileImportState = {
  accountId: number | null;
  /** Resolved date format the preview was parsed with (null until loaded). */
  dateFormat: string | null;
  approvedLineNos: number[];
  newCount: number;
  duplicateCount: number;
  errorCount: number;
  hasErrors: boolean;
  loading: boolean;
  loadError: string | null;
  /** Balance convention applied to the preview, locked in for commit. */
  liabilityBalance: boolean;
  /** Import as pending: replaces all of the account's existing pending rows. */
  isPending: boolean;
  /** Named import layout ("bank" default, "australian-super", …). */
  formatType: string;
};

const STATUS_COLOR: Record<ImportRowStatus, string> = {
  new: "green",
  duplicate: "gray",
  error: "red",
  skipped: "gray",
};

const CHECK_COL_WIDTH = 36;
const INITIAL_COLUMN_WIDTHS = {
  status: 90,
  date: 120,
  description: 220,
  amount: 120,
  category: 140,
  balance: 120,
  notes: 220,
};

const ResizableTh = ({
  label,
  width,
  onResize,
  align,
}: {
  label: string;
  width: number;
  onResize: (width: number) => void;
  align?: "right";
}) => (
  <Table.Th style={{ width, textAlign: align }}>
    {label}
    <ResizeHandle onResize={onResize} />
  </Table.Th>
);

/** Line numbers of importable (new) rows whose date falls within [from, to]. */
const newLineNosInRange = (
  rows: ImportPreviewRow[],
  from: string | null,
  to: string | null,
): number[] =>
  rows
    .filter(
      (r) =>
        r.status === "new" &&
        !!r.date &&
        (!from || r.date >= from) &&
        (!to || r.date <= to),
    )
    .map((r) => r.line_no);

type Props = {
  filename: string;
  content: string;
  /** Account this file imports into; null until one is chosen. */
  accountId: number | null;
  /** All accounts (for the picker + currency lookup). */
  accounts: Account[];
  /** When set, render an account picker (the multi-file mapping case). */
  onAccountChange?: (accountId: number) => void;
  /** Reports the panel's commit-relevant state up to the parent. */
  onStateChange: (state: FileImportState) => void;
  /** Whether this file is the one on screen. Inactive panels still fetch their
   *  preview and report counts (for the file list badges) but render nothing —
   *  so a batch of files doesn't render every (unvirtualized) table at once. */
  active?: boolean;
};

/**
 * Preview + per-row selection for a single dropped file. Extracted from the
 * single-file import modal so the multi-file modal can mount one per file. Owns
 * its own date-format detection, date-window filter and row selection; the
 * account is controlled by the parent (which may guess it from filename), and
 * the parent commits using the {@link FileImportState} reported back here.
 */
export const FilePreviewPanel = ({
  filename,
  content,
  accountId,
  accounts,
  onAccountChange,
  onStateChange,
  active = true,
}: Props) => {
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  // undefined ⇒ let the backend auto-detect; a string ⇒ user override.
  const [dateFormat, setDateFormat] = useState<string | undefined>(undefined);
  // undefined ⇒ auto-detect the balance convention; a bool ⇒ user override.
  const [liabilityBalance, setLiabilityBalance] = useState<boolean | undefined>(
    undefined,
  );
  // Import these rows as pending: a 100% replace of the account's existing
  // pending rows (see commands/import.rs). Off by default.
  const [isPending, setIsPending] = useState(false);
  // Named import layout: "bank" (default — CSV/QIF by extension) or a specific
  // export format like "australian-super".
  const [formatType, setFormatType] = useState<string>("bank");
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [from, setFrom] = useState<string | null>(null);
  const [to, setTo] = useState<string | null>(null);

  const { widths, setWidth } = useColumnResize(INITIAL_COLUMN_WIDTHS);
  const tableWidth =
    CHECK_COL_WIDTH +
    widths.status +
    widths.date +
    widths.description +
    widths.amount +
    widths.category +
    widths.balance +
    widths.notes;

  // No `= []` default: an empty array is indistinguishable from loading/errored.
  // Categories only feed the per-row suggested-category badge, so an unresolved
  // read must NOT blank this whole preview (the rows stand on their own) — it
  // just leaves that one control un-nameable. Build the id→name map from `.data`
  // only when present; when it isn't, `categoriesUnresolved` makes the badge
  // fall back to a placeholder instead of silently dropping the suggestion.
  const categoriesQuery = useCategories();
  const categoriesUnresolved = !categoriesQuery.data;
  const categoryName = useMemo(() => {
    const m = new Map<number, string>();
    if (categoriesQuery.data) {
      for (const c of categoriesQuery.data) m.set(c.id, c.name);
    }
    return m;
  }, [categoriesQuery.data]);
  const currency = useMemo(
    () => accounts.find((a) => a.id === accountId)?.currency ?? "AUD",
    [accounts, accountId],
  );

  // (Re)load the preview when the file, account or chosen date format changes.
  // The account matters because dedup + suggested categories are per-account.
  useEffect(() => {
    /* eslint-disable react-hooks/set-state-in-effect */
    if (accountId == null) {
      setPreview(null);
      setLoadError(null);
      setLoading(false);
      return;
    }
    let cancelled = false;
    setLoading(true);
    setLoadError(null);
    /* eslint-enable react-hooks/set-state-in-effect */
    previewImport({
      accountId,
      filename,
      content,
      dateFormat,
      liabilityBalance,
      isPending,
      formatType,
    })
      .then((p) => {
        if (cancelled) return;
        setPreview(p);
        const dates = p.rows
          .filter((r) => r.status === "new" && r.date)
          .map((r) => r.date as string);
        const min = dates.length ? dates.reduce((a, b) => (a < b ? a : b)) : null;
        const max = dates.length ? dates.reduce((a, b) => (a > b ? a : b)) : null;
        setFrom(min);
        setTo(max);
        setSelected(new Set(newLineNosInRange(p.rows, min, max)));
      })
      .catch((e) => {
        if (!cancelled) setLoadError(String(e));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [accountId, filename, content, dateFormat, liabilityBalance, isPending, formatType]);

  // Report commit-relevant state up to the parent. Recomputed from the same
  // inputs the parent's file list / "import all" depend on.
  useEffect(() => {
    onStateChange({
      accountId,
      dateFormat: preview?.date_format ?? null,
      approvedLineNos: [...selected],
      newCount: preview?.new_count ?? 0,
      duplicateCount: preview?.duplicate_count ?? 0,
      errorCount: preview?.error_count ?? 0,
      hasErrors: !!preview && preview.error_count > 0,
      loading,
      loadError,
      liabilityBalance: preview?.liability_balance ?? false,
      isPending,
      formatType,
    });
  }, [accountId, preview, selected, loading, loadError, isPending, formatType, onStateChange]);

  const toggle = (lineNo: number) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(lineNo)) next.delete(lineNo);
      else next.add(lineNo);
      return next;
    });

  const dateBounds = useMemo(() => {
    const dates = (preview?.rows ?? [])
      .filter((r) => r.status === "new" && r.date)
      .map((r) => r.date as string);
    if (!dates.length) return null;
    return {
      min: dates.reduce((a, b) => (a < b ? a : b)),
      max: dates.reduce((a, b) => (a > b ? a : b)),
    };
  }, [preview]);

  const applyFrom = (v: string | null) => {
    setFrom(v);
    if (preview) setSelected(new Set(newLineNosInRange(preview.rows, v, to)));
  };
  const applyTo = (v: string | null) => {
    setTo(v);
    if (preview) setSelected(new Set(newLineNosInRange(preview.rows, from, v)));
  };

  const detected = preview?.date_format_detected;
  const previous = preview?.previous_date_format;
  const showDetectedNotice = !!detected && !!previous && detected !== previous;
  const hasErrors = !!preview && preview.error_count > 0;

  const accountOptions = useMemo(
    () => accounts.map((a) => ({ value: String(a.id), label: a.name })),
    [accounts],
  );

  // Hooks above always run (so an off-screen panel still fetches + reports);
  // only the heavy render below is skipped when this file isn't on screen.
  if (!active) return null;

  return (
    <Stack>
      <Group justify="space-between" align="flex-end">
        <Text size="sm" c="dimmed">
          {filename} · {preview?.format?.toUpperCase() ?? ""}
        </Text>
        {onAccountChange && (
          <Select
            label="Account"
            placeholder="Choose an account"
            w={220}
            data={accountOptions}
            value={accountId != null ? String(accountId) : null}
            onChange={(v) => v && onAccountChange(Number(v))}
            allowDeselect={false}
            comboboxProps={{ withinPortal: true }}
          />
        )}
      </Group>

      {/* Rendered above the preview (not inside it) so it stays reachable when
          the default parse fails — e.g. dropping an Australian Super export
          while the format is still "Bank". */}
      <Select
        label="Format"
        w={220}
        data={IMPORT_FORMATS as unknown as { value: string; label: string }[]}
        value={formatType}
        onChange={(v) => v && setFormatType(v)}
        allowDeselect={false}
        comboboxProps={{ withinPortal: true }}
      />

      {accountId == null && (
        <Alert color="blue" variant="light">
          Pick an account to preview and import this file.
        </Alert>
      )}

      {loading && (
        <Group gap="xs">
          <Loader size="sm" />
          <Text size="sm">Reading file…</Text>
        </Group>
      )}

      {loadError && (
        <Alert color="red" title="Couldn't read this file">
          {loadError}
        </Alert>
      )}

      {preview && !loadError && (
        <>
          <Group justify="space-between" align="flex-end">
            <Group gap="xs">
              <Badge color="green" variant="light">
                {preview.new_count} new
              </Badge>
              <Badge color="gray" variant="light">
                {preview.duplicate_count} duplicate
              </Badge>
              {preview.skipped_count > 0 && (
                <Badge color="gray" variant="light">
                  {preview.skipped_count} ignored
                </Badge>
              )}
              {preview.error_count > 0 && (
                <Badge color="red" variant="light">
                  {preview.error_count} error
                </Badge>
              )}
            </Group>
            <Group gap="xs" align="flex-end">
              {dateBounds && (
                <>
                  <DateInput
                    label="From"
                    w={150}
                    value={from}
                    onChange={applyFrom}
                    minDate={dateBounds.min}
                    maxDate={to ?? dateBounds.max}
                    popoverProps={{ withinPortal: true }}
                  />
                  <DateInput
                    label="To"
                    w={150}
                    value={to}
                    onChange={applyTo}
                    minDate={from ?? dateBounds.min}
                    maxDate={dateBounds.max}
                    popoverProps={{ withinPortal: true }}
                  />
                </>
              )}
              <Select
                label="Date format"
                w={150}
                data={DATE_FORMATS as unknown as string[]}
                value={preview.date_format}
                onChange={(v) => v && setDateFormat(v)}
                allowDeselect={false}
                comboboxProps={{ withinPortal: true }}
              />
            </Group>
          </Group>

          {preview.has_balance_column && (
            <Checkbox
              checked={preview.liability_balance}
              onChange={(e) => setLiabilityBalance(e.currentTarget.checked)}
              label="Treat balance as a liability"
              description={
                preview.liability_balance_detected
                  ? "Auto-detected: in this file a debit increases the balance (e.g. a loan or credit card statement that reports the amount owed). Balances are negated so paying it down moves toward zero. Untick if that's wrong."
                  : "Tick if this is a loan/credit statement where a debit increases the balance (the file reports the amount owed). Balances will be negated so paying it down moves toward zero."
              }
            />
          )}

          <Checkbox
            checked={isPending}
            onChange={(e) => setIsPending(e.currentTarget.checked)}
            label="These are pending transactions"
            description="Replaces ALL of this account's existing pending transactions with this file. Pending rows are shown read-only and excluded from balance grounding."
          />

          {hasErrors && (
            <Alert color="red" title="Fix errors before importing">
              {preview.error_count} row(s) couldn't be parsed (see the red rows
              below). Importing is blocked until you fix or remove them from the
              file, then drop it again.
            </Alert>
          )}

          {preview.date_format_ambiguous && (
            <Alert color="yellow" title="Ambiguous dates">
              Couldn't tell DD/MM from MM/DD automatically — using{" "}
              {preview.date_format}. Change the date format above if the dates
              below look wrong.
            </Alert>
          )}
          {!preview.date_format_ambiguous && showDetectedNotice && (
            <Alert color="blue" variant="light">
              Date format auto-detected as {detected} (previous imports used{" "}
              {previous}).
            </Alert>
          )}

          <ScrollArea.Autosize mah={360} type="auto" offsetScrollbars>
            <Table
              stickyHeader
              highlightOnHover
              style={{
                tableLayout: "fixed",
                width: tableWidth,
                minWidth: tableWidth,
              }}
            >
              <colgroup>
                <col style={{ width: CHECK_COL_WIDTH }} />
                <col style={{ width: widths.status }} />
                <col style={{ width: widths.date }} />
                <col style={{ width: widths.description }} />
                <col style={{ width: widths.amount }} />
                <col style={{ width: widths.category }} />
                <col style={{ width: widths.balance }} />
                <col style={{ width: widths.notes }} />
              </colgroup>
              <Table.Thead>
                <Table.Tr>
                  <Table.Th style={{ width: CHECK_COL_WIDTH }} />
                  <ResizableTh
                    label="Status"
                    width={widths.status}
                    onResize={(w) => setWidth("status", w)}
                  />
                  <ResizableTh
                    label="Date"
                    width={widths.date}
                    onResize={(w) => setWidth("date", w)}
                  />
                  <ResizableTh
                    label="Description"
                    width={widths.description}
                    onResize={(w) => setWidth("description", w)}
                  />
                  <ResizableTh
                    label="Amount"
                    align="right"
                    width={widths.amount}
                    onResize={(w) => setWidth("amount", w)}
                  />
                  <ResizableTh
                    label="Category"
                    width={widths.category}
                    onResize={(w) => setWidth("category", w)}
                  />
                  <ResizableTh
                    label="Balance"
                    align="right"
                    width={widths.balance}
                    onResize={(w) => setWidth("balance", w)}
                  />
                  <ResizableTh
                    label="Notes"
                    width={widths.notes}
                    onResize={(w) => setWidth("notes", w)}
                  />
                </Table.Tr>
              </Table.Thead>
              <Table.Tbody>
                {preview.rows.map((row) => (
                  <PreviewRowView
                    key={row.line_no}
                    row={row}
                    currency={currency}
                    categoryName={categoryName}
                    categoriesUnresolved={categoriesUnresolved}
                    checked={selected.has(row.line_no)}
                    onToggle={() => toggle(row.line_no)}
                  />
                ))}
              </Table.Tbody>
            </Table>
          </ScrollArea.Autosize>
        </>
      )}
    </Stack>
  );
};

const PreviewRowView = ({
  row,
  currency,
  categoryName,
  categoriesUnresolved,
  checked,
  onToggle,
}: {
  row: ImportPreviewRow;
  currency: string;
  categoryName: Map<number, string>;
  /** True while the category list is still loading or failed to load — the
   *  suggested-category name can't be resolved, so show a placeholder. */
  categoriesUnresolved: boolean;
  checked: boolean;
  onToggle: () => void;
}) => {
  const formatDate = useFormatDate();
  const selectable = row.status === "new";
  const suggested =
    row.suggested_category_id !== null
      ? categoryName.get(row.suggested_category_id)
      : null;
  return (
    <Table.Tr opacity={row.status === "new" ? 1 : 0.6}>
      <Table.Td>
        {selectable && <Checkbox checked={checked} onChange={onToggle} />}
      </Table.Td>
      <Table.Td>
        <Badge color={STATUS_COLOR[row.status]} variant="light" size="sm">
          {row.status}
        </Badge>
      </Table.Td>
      <Table.Td>
        {row.pending_date ? (
          // The row matched one of the account's pending transactions: it will
          // be imported under the pending (purchase) date, replacing that
          // pending row; the file's own date is kept as the statement date.
          <Tooltip
            label={`Matches a pending transaction from ${formatDate(row.pending_date)} — imported under that date (cleared ${row.date ? formatDate(row.date) : row.date_raw})`}
            withArrow
          >
            <Text size="sm" c="teal" td="underline dotted" component="span">
              {formatDate(row.pending_date)}
            </Text>
          </Tooltip>
        ) : (
          <Text size="sm">{row.date ? formatDate(row.date) : row.date_raw}</Text>
        )}
      </Table.Td>
      <Table.Td>
        <Text size="sm">{row.description ?? ""}</Text>
      </Table.Td>
      <Table.Td ta="right">
        <Text size="sm">{formatMoney(row.amount, currency)}</Text>
      </Table.Td>
      <Table.Td>
        {suggested ? (
          <Badge variant="light" size="sm" color="grape">
            {suggested}
          </Badge>
        ) : (
          // A suggestion exists but its name can't be resolved yet: show a
          // dimmed placeholder rather than a blank cell, so the hint isn't lost
          // to a still-loading/failed category read.
          row.suggested_category_id !== null &&
          categoriesUnresolved && (
            <Badge variant="light" size="sm" color="gray">
              …
            </Badge>
          )
        )}
      </Table.Td>
      <Table.Td ta="right">
        <Text size="sm" c="dimmed">
          {row.balance !== null ? formatMoney(row.balance, currency) : ""}
        </Text>
      </Table.Td>
      <Table.Td>
        {row.error ? (
          <Text size="sm" c="red">
            {row.error}
          </Text>
        ) : (
          <Text size="sm" c="dimmed">
            {row.status === "skipped" ? "ignored — zero amount" : row.notes ?? ""}
          </Text>
        )}
      </Table.Td>
    </Table.Tr>
  );
};
