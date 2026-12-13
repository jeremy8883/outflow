import { describe, expect, it } from "vitest";

import type { ImportBatch } from "../types";
import {
  guessAccountForFilename,
  normalizeImportFilename,
} from "./importFilenameMatch";

describe("normalizeImportFilename", () => {
  it.each([
    ["Acme Platinum - 2025-10-10 to 2025-12-31.qif", "acme platinum"],
    ["ING_Savings_01-12-2025_to_31-12-2025.csv", "ing savings"],
    ["amex-20251010-20251231.qif", "amex"],
    ["CommBank Smart Access 2025.10.01-2025.10.31.CSV", "commbank smart access"],
    ["Up Spending (Oct 2025).csv", "up spending"],
    ["statement_2025-10-10.qif", "statement"],
  ])("normalizes %s to %s", (filename, expected) => {
    expect(normalizeImportFilename(filename)).toBe(expected);
  });

  it("strips only .csv/.qif extensions, not the rest of the name", () => {
    // The bare "0" drops as a numeric noise token; "v2" survives, so the .csv
    // extension is the only thing stripped from the tail.
    expect(normalizeImportFilename("Acme v2.0 Account.csv")).toBe(
      "acme v2 account",
    );
  });

  it("returns empty string for an all-date / all-noise name", () => {
    expect(normalizeImportFilename("2025-10-10.csv")).toBe("");
  });
});

const batch = (
  id: number,
  account_id: number,
  filename: string,
  created_at: string,
): ImportBatch => ({
  id,
  account_id,
  filename,
  file_hash: "",
  format: "qif",
  date_format: "YYYY-MM-DD",
  row_count: 0,
  imported_count: 0,
  created_at,
});

describe("guessAccountForFilename", () => {
  const history: ImportBatch[] = [
    batch(1, 7, "Acme Platinum - 2025-08-01 to 2025-08-31.qif", "2025-09-01"),
    batch(2, 7, "Acme Platinum - 2025-09-01 to 2025-09-30.qif", "2025-10-01"),
    batch(3, 3, "ING Savings 2025-09.csv", "2025-10-02"),
  ];

  it("matches a known stem exactly (high confidence)", () => {
    expect(
      guessAccountForFilename(
        "Acme Platinum - 2025-10-01 to 2025-10-31.qif",
        history,
      ),
    ).toEqual({ accountId: 7, confidence: "high" });
  });

  it("returns null when nothing is close", () => {
    expect(
      guessAccountForFilename("Westpac Choice 2025-10.csv", history),
    ).toBeNull();
  });

  it("falls back to a fuzzy token-overlap match", () => {
    expect(
      guessAccountForFilename("ING Savings Account Oct.csv", history),
    ).toEqual({ accountId: 3, confidence: "low" });
  });

  it("prefers the most recent batch when an account was renamed", () => {
    const renamed: ImportBatch[] = [
      batch(1, 7, "Joint - 2025-08.qif", "2025-09-01"),
      batch(2, 9, "Joint - 2025-09.qif", "2025-10-01"),
    ];
    expect(guessAccountForFilename("Joint - 2025-10.qif", renamed)).toEqual({
      accountId: 9,
      confidence: "high",
    });
  });

  it("never guesses an account that no longer exists", () => {
    expect(
      guessAccountForFilename(
        "Acme Platinum - 2025-10.qif",
        history,
        new Set([3]),
      ),
    ).toBeNull();
  });
});
