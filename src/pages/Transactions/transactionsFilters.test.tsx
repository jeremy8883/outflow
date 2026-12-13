import { renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";

import type { Account } from "../../types";

import { last12mRange } from "../../containers/filters/dateRangePresets";

import { useTransactionFilter } from "./transactionsFilters";

const at =
  (entry: string) =>
  ({ children }: { children: ReactNode }) => (
    <MemoryRouter initialEntries={[entry]}>{children}</MemoryRouter>
  );

describe("useTransactionFilter", () => {
  it("defaults to the last 12 months and cash-flow-only when the URL is bare", () => {
    const [from, to] = last12mRange();
    const { result } = renderHook(() => useTransactionFilter(), {
      wrapper: at("/transactions"),
    });
    expect(result.current).toEqual({
      account_id: null,
      from,
      to,
      category_id: null,
      uncategorized: false,
      search: null,
      min_amount: null,
      max_amount: null,
      // No account selected → the "All accounts" cash-flow view.
      exclude_investment: true,
    });
  });

  it("reads account, date range, category and search from the query", () => {
    const { result } = renderHook(() => useTransactionFilter(), {
      wrapper: at(
        "/transactions?account=3&range=2026-01-01_2026-02-01&category=5&q=coffee",
      ),
    });
    expect(result.current).toEqual({
      account_id: 3,
      from: "2026-01-01",
      to: "2026-02-01",
      category_id: 5,
      uncategorized: false,
      search: "coffee",
      min_amount: null,
      max_amount: null,
      // A specific account is selected → investment accounts aren't excluded.
      exclude_investment: false,
    });
  });

  it("reads an amount range as dollars and converts to cents", () => {
    const { result } = renderHook(() => useTransactionFilter(), {
      wrapper: at("/transactions?amount=10_50.5"),
    });
    expect(result.current.min_amount).toBe(1000);
    expect(result.current.max_amount).toBe(5050);
  });

  it("converts the amount range at 8 decimals for a selected crypto account", () => {
    const accounts = [
      {
        id: 3,
        name: "Wallet",
        kind: "crypto",
        currency: "BTC",
        wallet_address: "bc1qexample",
        created_at: "",
      },
    ] as Account[];
    const { result } = renderHook(() => useTransactionFilter(accounts), {
      wrapper: at("/transactions?account=3&amount=0.05_1"),
    });
    expect(result.current.min_amount).toBe(5_000_000);
    expect(result.current.max_amount).toBe(100_000_000);
  });

  it("keeps 2-decimal conversion in the all-accounts view even with crypto accounts", () => {
    const accounts = [
      {
        id: 3,
        name: "Wallet",
        kind: "crypto",
        currency: "BTC",
        wallet_address: null,
        created_at: "",
      },
    ] as Account[];
    const { result } = renderHook(() => useTransactionFilter(accounts), {
      wrapper: at("/transactions?amount=10_50"),
    });
    expect(result.current.min_amount).toBe(1000);
    expect(result.current.max_amount).toBe(5000);
  });

  it("supports an open-ended amount range (one side only)", () => {
    const { result } = renderHook(() => useTransactionFilter(), {
      wrapper: at("/transactions?amount=_50"),
    });
    expect(result.current.min_amount).toBeNull();
    expect(result.current.max_amount).toBe(5000);
  });

  it("maps the 'none' sentinel to an uncategorized filter", () => {
    const { result } = renderHook(() => useTransactionFilter(), {
      wrapper: at("/transactions?category=none"),
    });
    expect(result.current.uncategorized).toBe(true);
    expect(result.current.category_id).toBeNull();
  });

  it("treats non-numeric account/category as absent", () => {
    const { result } = renderHook(() => useTransactionFilter(), {
      wrapper: at("/transactions?account=abc&category=xyz"),
    });
    expect(result.current.account_id).toBeNull();
    expect(result.current.category_id).toBeNull();
  });

  it("supports an open-ended date range (one side only)", () => {
    const { result } = renderHook(() => useTransactionFilter(), {
      wrapper: at("/transactions?range=2026-01-01_"),
    });
    expect(result.current.from).toBe("2026-01-01");
    expect(result.current.to).toBeNull();
  });
});
