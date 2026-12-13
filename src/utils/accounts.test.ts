import { describe, expect, it } from "vitest";

import { ACCOUNT_KIND_META, INVESTMENT_KINDS, isInvestmentKind } from "./accounts";

describe("ACCOUNT_KIND_META", () => {
  it("matches the backend's ACCOUNT_KINDS", () => {
    // Cross-language tripwire: this list is Rust's validate::ACCOUNT_KINDS.
    // If it fails, a kind was added on one side only — update both (and
    // INVESTMENT_KINDS in validate.rs when it's an investment; its own test
    // mirrors this one).
    const rustAccountKinds = [
      "checking",
      "savings",
      "credit",
      "loan",
      "cash",
      "other",
      "crypto",
      "super",
      "property",
      "investment",
    ];
    expect(ACCOUNT_KIND_META.map((k) => k.value).toSorted()).toEqual(
      rustAccountKinds.toSorted(),
    );
  });

  it("matches the backend's INVESTMENT_KINDS", () => {
    // Rust's validate::INVESTMENT_KINDS (drives push_investment_exclusion).
    expect([...INVESTMENT_KINDS].toSorted()).toEqual(
      ["crypto", "super", "property", "investment"].toSorted(),
    );
  });

  it("classifies investment kinds", () => {
    expect(isInvestmentKind("crypto")).toBe(true);
    expect(isInvestmentKind("property")).toBe(true);
    expect(isInvestmentKind("checking")).toBe(false);
    expect(isInvestmentKind("nonsense")).toBe(false);
  });
});
