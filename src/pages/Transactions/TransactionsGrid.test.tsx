import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../api/bridge", async (orig) => ({ ...(await orig()), invoke: vi.fn() }));

import { invoke } from "../../api/bridge";

import { TransactionsGrid } from "./TransactionsGrid";
import {
  ImportContext,
  type ImportContextValue,
} from "../../components/importContext";
import type { Account, Transaction } from "../../types";

const importStub: ImportContextValue = {
  openImportDialog: () => {},
  registerDropZone: () => () => {},
  hoveredZone: null,
  dragging: false,
  recentImportBatchId: null,
  notifyImported: () => {},
};

const mockedInvoke = vi.mocked(invoke);

const account: Account = {
  id: 1,
  name: "Chequing",
  kind: "checking",
  currency: "AUD",
  wallet_address: null,
  created_at: "",
};

const tx = (id: number, date: string, amount: number): Transaction => ({
  id,
  date,
  amount,
  account_id: 1,
  category_id: null,
  description: `P${id}`,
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
});

// +100.00 then -25.00 → running balances of 100.00 and 75.00.
const transactions = [tx(1, "2026-01-01", 10000), tx(2, "2026-01-02", -2500)];

beforeEach(() => {
  mockedInvoke.mockReset();
  mockedInvoke.mockResolvedValue([]);
});

const renderGrid = (
  selectedAccount: Account | null,
  txns: Transaction[] = transactions,
) => {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <MantineProvider>
        <ImportContext.Provider value={importStub}>
          {children}
        </ImportContext.Provider>
      </MantineProvider>
    </QueryClientProvider>
  );
  return render(
    <TransactionsGrid
      transactions={txns}
      categories={[]}
      groups={[]}
      users={[]}
      accounts={[account]}
      selectedAccount={selectedAccount}
    />,
    { wrapper },
  );
};

describe("TransactionsGrid balance column", () => {
  it("shows a Balance column with running totals when an account is selected", () => {
    const { getByText, getAllByRole } = renderGrid(account);
    // Header present, carrying the account's currency code.
    expect(getByText("Balance (AUD)")).toBeTruthy();
    // Each row carries its own chronological running balance, regardless of the
    // default newest-first display order.
    const rowText = getAllByRole("row").map((r) => r.textContent ?? "");
    expect(rowText.some((t) => t.includes("100.00"))).toBe(true);
    expect(rowText.some((t) => t.includes("75.00"))).toBe(true);
  });

  it("hides the Balance column in the all-accounts view", () => {
    const { queryByText } = renderGrid(null);
    expect(queryByText("Balance (AUD)")).toBeNull();
    expect(queryByText("100.00")).toBeNull();
    expect(queryByText("75.00")).toBeNull();
  });

  it("shift-clicking selects the range and batch-deletes in one call", async () => {
    const txns = [
      tx(1, "2026-01-01", -100),
      tx(2, "2026-01-02", -200),
      tx(3, "2026-01-03", -300),
    ];
    // Default sort is date desc, so display order is tx3, tx2, tx1.
    renderGrid(account, txns);
    const boxes = screen.getAllByLabelText(
      "Select transaction",
    ) as HTMLInputElement[];
    expect(boxes).toHaveLength(3);

    // Click the first (tx3), then shift-click the last (tx1) → all three.
    fireEvent.click(boxes[0]);
    fireEvent.click(boxes[2], { shiftKey: true });

    expect(screen.getByText("3 selected")).toBeTruthy();

    fireEvent.click(screen.getByText("Delete selected"));
    // Confirm dialog (portaled) → its red Delete button, not "Delete selected".
    fireEvent.click(await screen.findByRole("button", { name: /^Delete$/ }));

    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith("delete_transactions", {
        ids: expect.arrayContaining([1, 2, 3]),
      }),
    );
  });

  it("drops selection of rows that disappear from the ledger", () => {
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <MantineProvider>
          <ImportContext.Provider value={importStub}>
            {children}
          </ImportContext.Provider>
        </MantineProvider>
      </QueryClientProvider>
    );
    const three = [
      tx(1, "2026-01-01", -100),
      tx(2, "2026-01-02", -200),
      tx(3, "2026-01-03", -300),
    ];
    const { rerender } = render(
      <TransactionsGrid
        transactions={three}
        categories={[]}
        groups={[]}
        users={[]}
        accounts={[account]}
        selectedAccount={account}
      />,
      { wrapper },
    );
    const boxes = screen.getAllByLabelText("Select transaction");
    fireEvent.click(boxes[0]);
    fireEvent.click(boxes[2], { shiftKey: true });
    expect(screen.getByText("3 selected")).toBeTruthy();

    // One row vanishes (e.g. deleted elsewhere). The count reflects only the
    // rows still visible, not the stale id.
    rerender(
      <TransactionsGrid
        transactions={[three[0], three[1]]}
        categories={[]}
        groups={[]}
        users={[]}
        accounts={[account]}
        selectedAccount={account}
      />,
    );
    expect(screen.getByText("2 selected")).toBeTruthy();
  });

  it("moves focus down/up the same column on arrow keys", () => {
    const txns = [
      tx(1, "2026-01-01", -100),
      tx(2, "2026-01-02", -200),
      tx(3, "2026-01-03", -300),
    ];
    // Under the default newest-first sort the draft row sits at the top, then
    // the existing rows date desc: draft (empty), tx3, tx2, tx1 → "", P3, P2, P1.
    renderGrid(account, txns);
    const descriptions = screen.getAllByRole("textbox").filter(
      (el) => el.getAttribute("name") === "description",
    ) as HTMLInputElement[];
    expect(descriptions[0].value).toBe("");
    expect(descriptions[1].value).toBe("P3");

    descriptions[1].focus();
    fireEvent.keyDown(descriptions[1], { key: "ArrowDown" });
    expect((document.activeElement as HTMLInputElement).value).toBe("P2");

    fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
    expect((document.activeElement as HTMLInputElement).value).toBe("P3");
  });

  it("keeps the category editor and its typed filter across a blur with no successor", () => {
    // On phones, starting a scroll (or the keyboard dismissing) blurs the
    // focused input with relatedTarget null. That must NOT tear down the
    // category editor — the typed filter text lives only in its local state.
    const { baseElement } = renderGrid(account);
    const resting = baseElement.querySelector(
      'tbody input[name="category_id"][readonly]',
    ) as HTMLInputElement;
    fireEvent.mouseDown(resting);
    fireEvent.focus(resting);

    const editor = baseElement.querySelector(
      'tbody input[name="category_id"]:not([readonly])',
    ) as HTMLInputElement;
    expect(editor).toBeTruthy();
    editor.focus();
    fireEvent.change(editor, { target: { value: "gro" } });

    // Scroll-style blur: no element gains focus.
    fireEvent.blur(editor, { relatedTarget: null });
    const survivor = baseElement.querySelector(
      'tbody input[name="category_id"]:not([readonly])',
    ) as HTMLInputElement | null;
    expect(survivor).toBe(editor);
    // Tapping back in reopens the dropdown with the typed filter intact.
    fireEvent.click(survivor!);
    expect(survivor!.value).toBe("gro");

    // A real focus move (to another row's input) ends the session: the cell
    // drops back to the cheap resting input.
    const other = baseElement.querySelector(
      'tbody input[name="description"]',
    ) as HTMLInputElement;
    fireEvent.blur(survivor!, { relatedTarget: other });
    expect(
      baseElement.querySelector(
        'tbody input[name="category_id"]:not([readonly])',
      ),
    ).toBeNull();
  });

  it("keeps each row's balance fixed to its own position in the ledger", () => {
    // tx 2 (the later date) shows 75.00 on its own row — the description renders as an
    // input, so identify the row via its balance cell and check the description value.
    const { getByText } = renderGrid(account);
    const row = getByText("75.00").closest("tr") as HTMLElement;
    const description = row.querySelector(
      'input[name="description"]',
    ) as HTMLInputElement | null;
    expect(description?.value).toBe("P2");
  });
});
