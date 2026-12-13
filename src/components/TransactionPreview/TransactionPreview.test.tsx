import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../api/bridge", async (orig) => ({
  ...(await orig()),
  invoke: vi.fn(),
}));

import { invoke } from "../../api/bridge";

import { TransactionPreview } from "./index";
import type { Account } from "../../types";

const mockedInvoke = vi.mocked(invoke);

const account: Account = {
  id: 1,
  name: "Chequing",
  kind: "checking",
  currency: "AUD",
  wallet_address: null,
  created_at: "",
};

const renderPreview = () => {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <MantineProvider>{children}</MantineProvider>
    </QueryClientProvider>
  );
  render(<TransactionPreview filter={{ category_id: 5 }} />, { wrapper });
};

describe("TransactionPreview read states", () => {
  beforeEach(() => {
    mockedInvoke.mockReset();
  });

  // The bug this guards against: when the page query fails, the preview used to
  // fall through to its resolved-empty "No transactions." message — telling the
  // user there's no data when the read actually errored.
  it("shows an error (not 'No transactions.') when the page read fails", async () => {
    mockedInvoke.mockImplementation((cmd: string) => {
      if (cmd === "list_accounts") return Promise.resolve([account]);
      if (cmd === "list_categories") return Promise.resolve([]);
      if (cmd === "list_transactions_page") {
        return Promise.reject(new Error("server unavailable"));
      }
      return Promise.resolve();
    });

    renderPreview();

    await waitFor(() =>
      expect(screen.getByText("Couldn't load transactions")).toBeTruthy(),
    );
    // Crucially, it must NOT claim the ledger is empty.
    expect(screen.queryByText("No transactions.")).toBeNull();
    // And the error offers a retry.
    expect(
      screen.getByRole("button", { name: /try again/i }),
    ).toBeTruthy();
  });

  it("shows 'No transactions.' only when the read genuinely resolves empty", async () => {
    mockedInvoke.mockImplementation((cmd: string) => {
      if (cmd === "list_accounts") return Promise.resolve([account]);
      if (cmd === "list_categories") return Promise.resolve([]);
      if (cmd === "list_transactions_page") {
        return Promise.resolve({ rows: [], total: 0 });
      }
      return Promise.resolve();
    });

    renderPreview();

    await waitFor(() =>
      expect(screen.getByText("No transactions.")).toBeTruthy(),
    );
    expect(screen.queryByText("Couldn't load transactions")).toBeNull();
  });
});
