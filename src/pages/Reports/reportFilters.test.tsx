import { renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";

import { useReportFilter } from "./reportFilters";

const at =
  (entry: string) =>
  ({ children }: { children: ReactNode }) => (
    <MemoryRouter initialEntries={[entry]}>{children}</MemoryRouter>
  );

describe("useReportFilter", () => {
  it("defaults to all accounts/groups, this year, cash flow off on a bare URL", () => {
    const { result } = renderHook(() => useReportFilter(), {
      wrapper: at("/reports"),
    });
    expect(result.current.account_ids).toEqual([]);
    expect(result.current.group_ids).toEqual([]);
    expect(result.current.cash_flow).toBe(false);
    // The default range is the current year — just pin its shape, not the year.
    expect(result.current.from).toMatch(/^\d{4}-01-01$/);
    expect(result.current.to).toMatch(/^\d{4}-12-31$/);
  });

  it("reads accounts, groups, range and the cash-flow toggle from the query", () => {
    const { result } = renderHook(() => useReportFilter(), {
      wrapper: at(
        "/reports?account=3,7&groups=2,5&range=2026-01-01_2026-02-01&cashflow=1",
      ),
    });
    expect(result.current).toEqual({
      account_ids: [3, 7],
      group_ids: [2, 5],
      from: "2026-01-01",
      to: "2026-02-01",
      cash_flow: true,
    });
  });

  it("treats any cashflow value other than '1' as off", () => {
    const { result } = renderHook(() => useReportFilter(), {
      wrapper: at("/reports?cashflow=true"),
    });
    expect(result.current.cash_flow).toBe(false);
  });
});
