import { describe, expect, it } from "vitest";

import { friendlyCommandLabel } from "./commandLabels";

describe("friendlyCommandLabel", () => {
  it("maps plain dotted labels to fixed phrases", () => {
    expect(friendlyCommandLabel("transaction.update")).toBe("Edit transaction");
    expect(friendlyCommandLabel("account.create")).toBe("Create account");
  });

  it("formats count-bearing labels with the count and pluralization", () => {
    expect(friendlyCommandLabel("transaction.import:16")).toBe(
      "Import 16 transactions",
    );
    expect(friendlyCommandLabel("transaction.import:1")).toBe(
      "Import 1 transaction",
    );
    expect(friendlyCommandLabel("transaction.delete_many:3")).toBe(
      "Delete 3 transactions",
    );
    expect(friendlyCommandLabel("balance.reconcile:2")).toBe(
      "Add 2 balance corrections",
    );
    expect(friendlyCommandLabel("transaction.wallet_sync:5")).toBe(
      "Sync 5 transactions from wallet",
    );
    expect(friendlyCommandLabel("transaction.wallet_sync:1")).toBe(
      "Sync 1 transaction from wallet",
    );
  });

  it("falls back to a tidied raw string for unknown labels", () => {
    expect(friendlyCommandLabel("widget.frobnicate")).toBe("Widget frobnicate");
  });
});
