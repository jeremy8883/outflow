import { describe, expect, it } from "vitest";

import type { User } from "../../api/users";
import type { Account, Category, Transaction } from "../../types";
import { exportFilename, transactionsToCsv } from "./exportCsv";

const tx = (
  id: number,
  date: string,
  amount: number,
  overrides: Partial<Transaction> = {},
): Transaction => ({
  id,
  date,
  amount,
  account_id: 1,
  category_id: null,
  description: null,
  notes: null,
  created_at: "",
  updated_at: "",
  import_batch_id: null,
  import_hash: null,
  balance: null,
  statement_date: null,
  is_pending: false,
  owner_id: null,
  captured_at: null,
  ...overrides,
});

const account = (id: number, name: string, currency: string): Account => ({
  id,
  name,
  currency,
  kind: "everyday",
  wallet_address: null,
  created_at: "",
});

const category = (id: number, name: string): Category => ({
  id,
  name,
  kind: "expense",
  group_id: null,
  system: false,
  created_at: "",
});

const user = (id: number, display_name: string): User => ({
  id,
  username: display_name.toLowerCase(),
  display_name,
  created_at: "",
});

const accountsById = new Map([
  [1, account(1, "Everyday", "AUD")],
  [2, account(2, "Cold wallet", "BTC")],
]);
const categoriesById = new Map([[7, category(7, "Groceries")]]);
const usersById = new Map([[3, user(3, "Jeremy")]]);

describe("transactionsToCsv", () => {
  it("renders header + one line per row, resolving names and plain amounts", () => {
    const csv = transactionsToCsv(
      [
        tx(1, "2026-01-02", -2550, {
          description: "COLES 123",
          category_id: 7,
          notes: "weekly shop",
          owner_id: 3,
        }),
      ],
      categoriesById,
      accountsById,
      usersById,
      null,
    );
    expect(csv.split("\n")).toEqual([
      "Date,Account,Description,Category,Amount,Currency,Notes,Owner",
      "2026-01-02,Everyday,COLES 123,Groceries,-25.50,AUD,weekly shop,Jeremy",
    ]);
  });

  it("includes a Balance column (after Currency) when balances are given", () => {
    const csv = transactionsToCsv(
      [tx(1, "2026-01-02", -2550)],
      categoriesById,
      accountsById,
      usersById,
      new Map([[1, 7450]]),
    );
    expect(csv.split("\n")).toEqual([
      "Date,Account,Description,Category,Amount,Currency,Balance,Notes,Owner",
      "2026-01-02,Everyday,,,-25.50,AUD,74.50,,",
    ]);
  });

  it("quotes fields containing commas or quotes, doubling inner quotes", () => {
    const csv = transactionsToCsv(
      [tx(1, "2026-01-02", -100, { description: 'ACME, "the" shop' })],
      categoriesById,
      accountsById,
      usersById,
      null,
    );
    expect(csv.split("\n")[1]).toContain('"ACME, ""the"" shop"');
  });

  it("defuses spreadsheet formulas in text cells but not in amounts", () => {
    const csv = transactionsToCsv(
      [
        tx(1, "2026-01-02", -100, {
          description: '=HYPERLINK("http://x","y")',
          notes: "@SUM(A1)",
        }),
      ],
      categoriesById,
      accountsById,
      usersById,
      null,
    );
    const line = csv.split("\n")[1];
    expect(line).toContain(`"'=HYPERLINK(""http://x"",""y"")"`);
    expect(line).toContain("'@SUM(A1)");
    expect(line).toContain(",-1.00,");
  });

  it("flattens newlines in free-text fields instead of quoting them", () => {
    const csv = transactionsToCsv(
      [tx(1, "2026-01-02", -100, { notes: "line one\nline two" })],
      categoriesById,
      accountsById,
      usersById,
      null,
    );
    expect(csv.split("\n")).toHaveLength(2);
    expect(csv).toContain("line one line two");
  });

  it("formats crypto amounts at 8 decimals", () => {
    const csv = transactionsToCsv(
      [tx(1, "2026-01-02", 12345678, { account_id: 2 })],
      categoriesById,
      accountsById,
      usersById,
      null,
    );
    expect(csv.split("\n")[1]).toContain("0.12345678,BTC");
  });

  it("leaves the balance cell empty for a row missing from the map", () => {
    const csv = transactionsToCsv(
      [tx(1, "2026-01-02", -100)],
      categoriesById,
      accountsById,
      usersById,
      new Map(),
    );
    expect(csv.split("\n")[1]).toBe("2026-01-02,Everyday,,,-1.00,AUD,,,");
  });
});

describe("exportFilename", () => {
  it("slugifies the account name", () => {
    expect(exportFilename("Jeremy's Everyday!", "2026-08-20")).toBe(
      "transactions-jeremy-s-everyday-2026-08-20.csv",
    );
  });

  it("falls back to all-accounts when no account is selected", () => {
    expect(exportFilename(null, "2026-08-20")).toBe(
      "transactions-all-accounts-2026-08-20.csv",
    );
  });
});
