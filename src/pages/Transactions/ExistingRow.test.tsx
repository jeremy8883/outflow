import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, waitFor } from "@testing-library/react";
import { MantineProvider, Table } from "@mantine/core";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../api/bridge", async (orig) => ({ ...(await orig()), invoke: vi.fn() }));

import { invoke } from "../../api/bridge";

import { ExistingRow } from "./ExistingRow";
import type { Category, CategoryGroup, Transaction } from "../../types";

const mockedInvoke = vi.mocked(invoke);

const tx: Transaction = {
  id: 1,
  date: "2026-06-09",
  description: "Coffee",
  category_id: 5,
  amount: -599,
  account_id: 1,
  notes: "morning",
  created_at: "2026-06-09T00:00:00Z",
  updated_at: "2026-06-09T00:00:00Z",
  import_batch_id: null,
  import_hash: null,
  balance: null,
  statement_date: null,
  is_pending: false,
  owner_id: null,
  captured_at: null,
};

const categories: Category[] = [
  {
    id: 5,
    name: "Coffee",
    kind: "expense",
    group_id: null,
    created_at: "2026-06-09T00:00:00Z",
    system: false,
  },
  {
    id: 6,
    name: "Lunch",
    kind: "expense",
    group_id: null,
    created_at: "2026-06-09T00:00:00Z",
    system: false,
  },
];
const groups: CategoryGroup[] = [];

beforeEach(() => {
  mockedInvoke.mockReset();
  mockedInvoke.mockImplementation((cmd: string) => {
    switch (cmd) {
      case "list_categories":
        return Promise.resolve(categories);
      case "list_category_groups":
        return Promise.resolve(groups);
      default:
        return Promise.resolve();
    }
  });
});

const renderRow = (balance?: number) => {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <MantineProvider>
        <Table>
          <Table.Tbody>{children}</Table.Tbody>
        </Table>
      </MantineProvider>
    </QueryClientProvider>
  );
  return render(
    <ExistingRow
      tx={tx}
      index={0}
      selected={false}
      onSelect={() => {}}
      balance={balance}
      categories={categories}
      groups={groups}
      users={[]}
      onCreateCategory={async () => categories[0]}
      onSave={async () => {}}
      onRequestDelete={() => {}}
      onCreateRule={() => {}}
    />,
    { wrapper },
  );
};

describe("ExistingRow", () => {
  it("renders tx values into the cells", async () => {
    const { container } = renderRow();
    await waitFor(() => {
      const input = container.querySelector(
        'input[name="category_id"]',
      ) as HTMLInputElement | null;
      expect(input?.value).toBe("Coffee");
    });
    const byName: Record<string, string> = {};
    for (const input of Array.from(container.querySelectorAll("input"))) {
      const name = input.getAttribute("name");
      if (name) byName[name] = input.value;
    }
    expect(byName.description).toBe("Coffee");
    expect(byName.outflow).toBe("5.99");
    expect(byName.inflow).toBe("");
    expect(byName.notes).toBe("morning");
  });

  it("pads amounts to two decimals when not being edited", async () => {
    // -500 cents is a whole $5.00 outflow; the cell should show the cents even
    // though the underlying value is 5, matching values loaded from the DB.
    const wholeDollar = { ...tx, amount: -500 };
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <MantineProvider>
          <Table>
            <Table.Tbody>{children}</Table.Tbody>
          </Table>
        </MantineProvider>
      </QueryClientProvider>
    );
    const { container } = render(
      <ExistingRow
        tx={wholeDollar}
        index={0}
        selected={false}
        onSelect={() => {}}
        categories={categories}
        groups={groups}
        users={[]}
        onCreateCategory={async () => categories[0]}
        onSave={async () => {}}
        onRequestDelete={() => {}}
        onCreateRule={() => {}}
      />,
      { wrapper },
    );
    const outflow = container.querySelector(
      'input[name="outflow"]',
    ) as HTMLInputElement | null;
    expect(outflow?.value).toBe("5.00");
  });

  it("keeps an inflow amount when tabbing through the empty outflow cell", () => {
    // An inflow-only transaction (e.g. an opening balance). Focusing the empty
    // outflow cell must not wipe the inflow and trap the row.
    const inflowTx = { ...tx, amount: 1500 };
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <MantineProvider>
          <Table>
            <Table.Tbody>{children}</Table.Tbody>
          </Table>
        </MantineProvider>
      </QueryClientProvider>
    );
    const { container } = render(
      <ExistingRow
        tx={inflowTx}
        index={0}
        selected={false}
        onSelect={() => {}}
        categories={categories}
        groups={groups}
        users={[]}
        onCreateCategory={async () => categories[0]}
        onSave={async () => {}}
        onRequestDelete={() => {}}
        onCreateRule={() => {}}
      />,
      { wrapper },
    );
    const outflow = container.querySelector(
      'input[name="outflow"]',
    ) as HTMLInputElement;
    const inflow = container.querySelector(
      'input[name="inflow"]',
    ) as HTMLInputElement;
    expect(inflow.value).toBe("15.00");
    fireEvent.focus(outflow);
    fireEvent.blur(outflow);
    expect(inflow.value).toBe("15.00");
  });

  it("reverts an edit and skips saving on Escape", () => {
    const onSave = vi.fn(async () => {});
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <MantineProvider>
          <Table>
            <Table.Tbody>{children}</Table.Tbody>
          </Table>
        </MantineProvider>
      </QueryClientProvider>
    );
    const { container } = render(
      <ExistingRow
        tx={tx}
        index={0}
        selected={false}
        onSelect={() => {}}
        categories={categories}
        groups={groups}
        users={[]}
        onCreateCategory={async () => categories[0]}
        onSave={onSave}
        onRequestDelete={() => {}}
        onCreateRule={() => {}}
      />,
      { wrapper },
    );
    const description = container.querySelector(
      'input[name="description"]',
    ) as HTMLInputElement;
    fireEvent.change(description, { target: { value: "Tea" } });
    expect(description.value).toBe("Tea");
    fireEvent.keyDown(description, { key: "Escape" });
    expect(description.value).toBe("Coffee");
    expect(onSave).not.toHaveBeenCalled();
  });

  it("flags an invalid cell with an icon + message, not inline text", async () => {
    // Clearing both amounts makes the row invalid ("Enter an amount to save…").
    const { container, getByLabelText, queryByText } = renderRow();
    const outflow = container.querySelector(
      'input[name="outflow"]',
    ) as HTMLInputElement;
    fireEvent.change(outflow, { target: { value: "" } });
    fireEvent.blur(outflow);

    const message = "Enter an amount to save the transaction";
    // The affordance is the hover icon (accessible name = the message), not
    // Mantine's inline error text rendered in the cramped cell.
    await waitFor(() => expect(getByLabelText(message)).toBeTruthy());
    // No inline copy of the message sitting in the layout.
    const inline = queryByText(message, { selector: "div" });
    expect(inline).toBeNull();
  });

  it("renders the running balance as a read-only cell when given", () => {
    const { container } = renderRow(-12345);
    const cells = Array.from(container.querySelectorAll("td"));
    const balanceCell = cells.find((c) => c.textContent === "-123.45");
    expect(balanceCell).toBeTruthy();
    // It's display-only — no input inside the balance cell.
    expect(balanceCell?.querySelector("input")).toBeNull();
  });

  it("omits the balance cell when no balance is given (all-accounts view)", () => {
    const { container } = renderRow();
    const texts = Array.from(container.querySelectorAll("td")).map(
      (c) => c.textContent,
    );
    expect(texts.some((t) => t?.includes("A$"))).toBe(false);
  });

  it("opening row: amount + date editable, category/notes read-only and undeletable", () => {
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <MantineProvider>
          <Table>
            <Table.Tbody>{children}</Table.Tbody>
          </Table>
        </MantineProvider>
      </QueryClientProvider>
    );
    const opening = { ...tx, description: "Opening Balance", amount: 100000 };
    const { container } = render(
      <ExistingRow
        tx={opening}
        index={0}
        selected={false}
        locked
        onSelect={() => {}}
        categories={categories}
        groups={groups}
        users={[]}
        onCreateCategory={async () => categories[0]}
        onSave={async () => {}}
        onRequestDelete={() => {}}
        onCreateRule={() => {}}
      />,
      { wrapper },
    );
    // The amount and date stay editable (move it to when the account opened)...
    expect(container.querySelector('input[name="inflow"]')).not.toBeNull();
    expect(container.querySelector('input[name="date"]')).not.toBeNull();
    // ...but description / notes are static read-only cells (no inputs)...
    expect(container.querySelector('input[name="description"]')).toBeNull();
    expect(container.querySelector('input[name="notes"]')).toBeNull();
    // ...and there's no delete action (the row has no buttons at all).
    expect(container.querySelectorAll("button").length).toBe(0);
  });

  it("locks the amount of an imported row but keeps the rest editable", () => {
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <MantineProvider>
          <Table>
            <Table.Tbody>{children}</Table.Tbody>
          </Table>
        </MantineProvider>
      </QueryClientProvider>
    );
    const imported = { ...tx, import_batch_id: 3, import_hash: "abc" };
    const { container } = render(
      <ExistingRow
        tx={imported}
        index={0}
        selected={false}
        onSelect={() => {}}
        categories={categories}
        groups={groups}
        users={[]}
        onCreateCategory={async () => categories[0]}
        onSave={async () => {}}
        onRequestDelete={() => {}}
        onCreateRule={() => {}}
      />,
      { wrapper },
    );
    // The amount is read-only — it came from the bank file.
    const outflow = container.querySelector(
      'input[name="outflow"]',
    ) as HTMLInputElement;
    expect(outflow.readOnly).toBe(true);
    // ...but description / notes stay editable.
    const description = container.querySelector(
      'input[name="description"]',
    ) as HTMLInputElement;
    expect(description).not.toBeNull();
    expect(description.readOnly).toBe(false);
  });

  it("renders a pending row read-only except category/notes/owner, still selectable and deletable", () => {
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <MantineProvider>
          <Table>
            <Table.Tbody>{children}</Table.Tbody>
          </Table>
        </MantineProvider>
      </QueryClientProvider>
    );
    const pending = { ...tx, is_pending: true, import_batch_id: 3 };
    const onRequestDelete = vi.fn();
    const { container, getByLabelText } = render(
      <ExistingRow
        tx={pending}
        index={0}
        selected={false}
        onSelect={() => {}}
        categories={categories}
        groups={groups}
        users={[]}
        onCreateCategory={async () => categories[0]}
        onSave={async () => {}}
        onRequestDelete={onRequestDelete}
        onCreateRule={() => {}}
      />,
      { wrapper },
    );
    // The bank-supplied fields are static read-only cells (no editable inputs)…
    expect(container.querySelector('input[name="date"]')).toBeNull();
    expect(container.querySelector('input[name="description"]')).toBeNull();
    // …but the category and notes stay editable: both are carried over when
    // the pending set refreshes and when the row clears (see
    // commands/import.rs).
    expect(container.querySelector('input[name="category_id"]')).not.toBeNull();
    expect(container.querySelector('input[name="notes"]')).not.toBeNull();
    // The amount is present but locked.
    const outflow = container.querySelector(
      'input[name="outflow"]',
    ) as HTMLInputElement;
    expect(outflow.readOnly).toBe(true);
    // It's flagged with a pending indicator (an icon, not a column-hogging badge).
    expect(getByLabelText("Pending transaction")).toBeTruthy();
    // The selection checkbox stays enabled (pending rows can be checked/copied).
    const checkbox = getByLabelText("Select transaction") as HTMLInputElement;
    expect(checkbox.disabled).toBe(false);
    // ...and it can still be deleted.
    const del = getByLabelText("Delete transaction");
    fireEvent.click(del);
    expect(onRequestDelete).toHaveBeenCalledWith(pending);
  });

  it("shows Wallet provenance on a capture-only pending row and in its modal", async () => {
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <MantineProvider>
          <Table>
            <Table.Tbody>{children}</Table.Tbody>
          </Table>
        </MantineProvider>
      </QueryClientProvider>
    );
    // A phone capture: pending, never touched a bank file (no batch), but
    // stamped with the tap timestamp (see commands/capture.rs).
    const captured = {
      ...tx,
      is_pending: true,
      import_hash: "capture:n1",
      captured_at: "2026-06-09T14:32:05+10:00",
    };
    const { getByLabelText, getByText, queryByText } = render(
      <ExistingRow
        tx={captured}
        index={0}
        selected={false}
        onSelect={() => {}}
        categories={categories}
        groups={groups}
        users={[]}
        onCreateCategory={async () => categories[0]}
        onSave={async () => {}}
        onRequestDelete={() => {}}
        onCreateRule={() => {}}
      />,
      { wrapper },
    );
    // The provenance button reads as a capture, not a file import...
    const button = getByLabelText("Captured from Google Wallet");
    fireEvent.click(button);
    // ...and its modal shows the capture timestamp with none of the
    // file/statement-balance sections an imported row would get.
    await waitFor(() => expect(getByText("Captured payment")).toBeTruthy());
    expect(getByText("Captured (Google Wallet)")).toBeTruthy();
    expect(queryByText("File")).toBeNull();
    expect(queryByText("Statement balance (from import)")).toBeNull();
  });

  it("keeps the tr as a direct child of tbody (no form wrapper in tree)", () => {
    // Regression: an earlier attempt wrapped the row in a <form> element,
    // which made browsers refuse to render the tr inside <tbody>.
    const { container } = renderRow();
    const tr = container.querySelector("tr");
    expect(tr?.parentElement?.tagName).toBe("TBODY");
  });
});
