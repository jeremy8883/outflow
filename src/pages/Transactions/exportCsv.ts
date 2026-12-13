import type { User } from "../../api/users";
import type { Account, Category, Transaction } from "../../types";
import { decimalsFor } from "../../utils/money";

// The export mirrors the grid's columns, with headers the CSV importer
// recognises (it lowercases them: "date", "description", "amount", "notes",
// "balance") so an exported file round-trips through Import; the extra columns
// (account, category, currency, owner) are simply ignored there. "Balance" is
// appended only when the view is a single account — rows from different
// accounts (and currencies) interleave in the all-accounts view, so a running
// figure would be meaningless there.
const BASE_HEADERS = [
  "Date",
  "Account",
  "Description",
  "Category",
  "Amount",
  "Currency",
  "Notes",
  "Owner",
] as const;

/** RFC-4180 field quoting: wrap when the value contains a comma or a quote,
 *  doubling internal quotes. Newlines are flattened to spaces instead of quoted
 *  — the app's own importer reads line-by-line and can't parse an embedded
 *  newline, and a multi-line cell is never worth breaking the round-trip for. */
const csvCell = (value: string): string => {
  const flat = value.replace(/[\r\n]+/g, " ");
  return /[",]/.test(flat) ? `"${flat.replace(/"/g, '""')}"` : flat;
};

/** Spreadsheet formula-injection guard for free-text cells: a value starting
 *  with = + - @ (or a tab) would be evaluated as a formula when the file is
 *  opened in Excel/Sheets — and descriptions come from bank files, so they're
 *  not fully ours. A leading apostrophe makes it literal text. Number columns
 *  (Amount, Balance) skip this: their minus sign is the outflow sign. */
const textCell = (value: string): string =>
  /^[=+\-@\t]/.test(value) ? `'${value}` : value;

/** Signed plain decimal at the currency's scale (no symbol, no grouping) so a
 *  spreadsheet — and the importer — reads it as a number. */
const plainAmount = (minor: number, currency: string | undefined): string => {
  const decimals = decimalsFor(currency);
  return (minor / 10 ** decimals).toFixed(decimals);
};

/** Render transactions (already in display order) as CSV text. `balances` maps
 *  tx id → running balance in minor units; pass null to omit the Balance column
 *  (the all-accounts view). */
export const transactionsToCsv = (
  rows: Transaction[],
  categoriesById: Map<number, Category>,
  accountsById: Map<number, Account>,
  usersById: Map<number, User>,
  balances: Map<number, number> | null,
): string => {
  const headers: string[] = balances
    ? [...BASE_HEADERS.slice(0, 6), "Balance", ...BASE_HEADERS.slice(6)]
    : [...BASE_HEADERS];
  const lines = rows.map((t) => {
    const currency = accountsById.get(t.account_id)?.currency;
    const cells = [
      t.date,
      textCell(accountsById.get(t.account_id)?.name ?? ""),
      textCell(t.description ?? ""),
      textCell(
        t.category_id != null
          ? (categoriesById.get(t.category_id)?.name ?? "")
          : "",
      ),
      plainAmount(t.amount, currency),
      currency ?? "",
    ];
    if (balances) {
      const b = balances.get(t.id);
      cells.push(b == null ? "" : plainAmount(b, currency));
    }
    cells.push(
      textCell(t.notes ?? ""),
      textCell(
        t.owner_id != null
          ? (usersById.get(t.owner_id)?.display_name ?? "")
          : "",
      ),
    );
    return cells.map(csvCell).join(",");
  });
  return [headers.join(","), ...lines].join("\n");
};

/** `transactions-<account>-<date>.csv`, account name slugified (all-accounts
 *  view → "all-accounts"). */
export const exportFilename = (
  accountName: string | null,
  dateIso: string,
): string => {
  const slug = (accountName ?? "all accounts")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return `transactions-${slug || "account"}-${dateIso}.csv`;
};

/** Hand the CSV to the browser as a file download. (Note: the Android WebView
 *  shell has no DownloadListener, so this is a browser-only affordance today.) */
export const downloadCsv = (csv: string, filename: string): void => {
  const blob = new Blob([csv], { type: "text/csv;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
};
