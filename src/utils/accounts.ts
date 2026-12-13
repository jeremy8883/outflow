// The single frontend source of truth for account kinds — one row per kind.
// Adding a kind = one row here (+ the Rust side: ACCOUNT_KINDS and, if it's an
// investment, INVESTMENT_KINDS in crates/core/src/commands/validate.rs). The
// row order is the account-form dropdown order.
//
// - `label` — the account-form dropdown text.
// - `hue` — the net-worth chart colour family (a Mantine theme colour name);
//   accounts of the same kind share the family and are told apart by shade
//   (see accountShade in src/pages/Reports/netWorthData.ts).
// - `investment` — excluded from cash-flow reports and grouped under the
//   sidebar's Investments section, but still counted in net worth. Mirrors
//   push_investment_exclusion on the Rust side.
export const ACCOUNT_KIND_META = [
  { value: "checking", label: "Checking", hue: "violet", investment: false },
  { value: "savings", label: "Savings", hue: "grape", investment: false },
  { value: "credit", label: "Credit card", hue: "pink", investment: false },
  { value: "loan", label: "Loan", hue: "blue", investment: false },
  { value: "cash", label: "Cash", hue: "indigo", investment: false },
  { value: "crypto", label: "Crypto", hue: "orange", investment: true },
  { value: "super", label: "Superannuation", hue: "teal", investment: true },
  { value: "property", label: "Property", hue: "green", investment: true },
  { value: "investment", label: "Other investment", hue: "cyan", investment: true },
  { value: "other", label: "Other", hue: "gray", investment: false },
] as const;

/** `{ value, label }` pairs for the account-form kind dropdown. */
export const ACCOUNT_KIND_OPTIONS = ACCOUNT_KIND_META.map(
  ({ value, label }) => ({ value, label }),
);

export const INVESTMENT_KINDS: readonly string[] = ACCOUNT_KIND_META.filter(
  (k) => k.investment,
).map((k) => k.value);

export const isInvestmentKind = (kind: string): boolean =>
  INVESTMENT_KINDS.includes(kind);

/** Kind → net-worth chart colour family. Unknown kinds fall back to gray at
 *  the call site. */
export const KIND_HUE: Record<string, string> = Object.fromEntries(
  ACCOUNT_KIND_META.map((k) => [k.value, k.hue]),
);
