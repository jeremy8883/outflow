import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../api/bridge", async (orig) => ({ ...(await orig()), invoke: vi.fn() }));

import { invoke } from "../api/bridge";

import { DeleteAccountModal } from "./DeleteAccountModal";
import type { Account, Transaction } from "../types";

const mockedInvoke = vi.mocked(invoke);

const account: Account = {
  id: 1,
  name: "Chequing",
  kind: "checking",
  currency: "AUD",
  wallet_address: null,
  created_at: "",
};

const tx = (id: number): Transaction => ({
  id,
  date: "2026-01-01",
  amount: -100,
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
});

const renderModal = (onConfirm = vi.fn(async () => {})) => {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <MantineProvider>{children}</MantineProvider>
    </QueryClientProvider>
  );
  render(
    <DeleteAccountModal account={account} onClose={() => {}} onConfirm={onConfirm} />,
    { wrapper },
  );
  return onConfirm;
};

describe("DeleteAccountModal", () => {
  beforeEach(() => {
    mockedInvoke.mockReset();
  });

  it("requires typing the account name when it has transactions", async () => {
    mockedInvoke.mockImplementation((cmd: string) =>
      cmd === "list_transactions"
        ? Promise.resolve([tx(1), tx(2)])
        : Promise.resolve(),
    );
    const onConfirm = renderModal();

    await waitFor(() =>
      expect(screen.getByText("2 transactions will be removed.")).toBeTruthy(),
    );

    const deleteBtn = screen.getByRole("button", {
      name: /^Delete$/,
    }) as HTMLButtonElement;
    expect(deleteBtn.disabled).toBe(true);

    const input = screen.getByPlaceholderText("Chequing");
    fireEvent.change(input, { target: { value: "wrong" } });
    expect(deleteBtn.disabled).toBe(true);

    fireEvent.change(input, { target: { value: "Chequing" } });
    expect(deleteBtn.disabled).toBe(false);

    fireEvent.click(deleteBtn);
    await waitFor(() => expect(onConfirm).toHaveBeenCalled());
  });

  it("allows deletion without the name gate when there are no transactions", async () => {
    mockedInvoke.mockResolvedValue([]);
    renderModal();

    // The count read is gated (a loader shows until it resolves), so wait for
    // the button rather than reading it synchronously off a defaulted-empty list.
    const deleteBtn = (await screen.findByRole("button", {
      name: /^Delete$/,
    })) as HTMLButtonElement;
    // No transactions → no name gate.
    expect(deleteBtn.disabled).toBe(false);
    expect(screen.queryByPlaceholderText("Chequing")).toBeNull();
  });
});
