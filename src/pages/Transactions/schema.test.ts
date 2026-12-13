import { describe, expect, it } from "vitest";

import type { Transaction } from "../../types";

import { txToValues, valuesToFields, emptyValues } from "./schema";

const tx = (amount: number): Transaction => ({
  id: 1,
  date: "2026-07-01",
  amount,
  account_id: 3,
  category_id: null,
  description: "Test",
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

describe("txToValues / valuesToFields round-trip", () => {
  it("uses 2 decimals for fiat", () => {
    const values = txToValues(tx(-1234), "AUD");
    expect(values.outflow).toBe("12.34");
    expect(values.inflow).toBe("");

    const fields = valuesToFields(values, 3, "AUD");
    expect(fields.amount).toBe(-1234);
  });

  it("uses 8 decimals for crypto", () => {
    const values = txToValues(tx(5_230_000), "BTC");
    expect(values.inflow).toBe("0.05230000");
    expect(values.outflow).toBe("");

    const fields = valuesToFields(values, 3, "BTC");
    expect(fields.amount).toBe(5_230_000);
  });

  it("round-trips a one-satoshi outflow without loss", () => {
    const values = txToValues(tx(-1), "BTC");
    expect(values.outflow).toBe("0.00000001");
    expect(valuesToFields(values, 3, "BTC").amount).toBe(-1);
  });

  it("defaults to 2 decimals when no currency is passed", () => {
    const values = txToValues(tx(-1234));
    expect(values.outflow).toBe("12.34");
    expect(valuesToFields(values, 3).amount).toBe(-1234);
  });

  it("converts a typed crypto amount at the 8-decimal scale", () => {
    const values = { ...emptyValues(), outflow: "0.0523" };
    expect(valuesToFields(values, 3, "BTC").amount).toBe(-5_230_000);
  });
});
