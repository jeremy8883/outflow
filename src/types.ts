export type Account = {
  id: number;
  name: string;
  kind: string;
  currency: string;
  /** Public wallet address for crypto accounts (display-only); null otherwise. */
  wallet_address: string | null;
  created_at: string;
};

export type AccountFields = {
  name: string;
  kind: string;
  currency: string;
  wallet_address: string | null;
};

export type Category = {
  id: number;
  name: string;
  kind: string;
  group_id: number | null;
  created_at: string;
  /** App-owned (e.g. "Correction"): not user-editable and hidden from pickers. */
  system: boolean;
};

export type CategoryFields = {
  name: string;
  kind: string;
  group_id: number | null;
};

export type CategoryGroup = {
  id: number;
  name: string;
  created_at: string;
};

export type CategoryGroupFields = {
  name: string;
};

export type Transaction = {
  id: number;
  date: string;
  amount: number;
  account_id: number;
  category_id: number | null;
  description: string | null;
  notes: string | null;
  created_at: string;
  updated_at: string;
  import_batch_id: number | null;
  import_hash: string | null;
  balance: number | null;
  /** The date the bank's statement reported for an imported row. Differs from
   *  `date` only when the import matched a pending row and adopted its earlier
   *  purchase date. Null for manual and pending rows. */
  statement_date: string | null;
  /** A not-yet-posted row from a pending import. Pending rows are replaced
   *  wholesale on each pending import, shown read-only, and excluded from
   *  balance grounding. See commands/import.rs. */
  is_pending: boolean;
  /** Who made the purchase (a users.id) — attribution, not audit. Null =
   *  unattributed. Carried over when a posted import matches a pending twin,
   *  like the category. */
  owner_id: number | null;
  /** Exact ISO-8601 timestamp of the phone's Google Wallet capture, when the
   *  row originated as (or merged) a tap-to-pay capture. Survives the pending
   *  lifecycle: a posted import that consumes the capture inherits it, as does
   *  a pending refresh. Null for everything else. */
  captured_at: string | null;
};

/** An import run: the file a batch of transactions came from, plus the counts
 *  and parse settings captured at commit. Surfaced on imported rows so the user
 *  can see where a transaction originated. */
export type ImportBatch = {
  id: number;
  account_id: number;
  filename: string;
  file_hash: string;
  format: string;
  date_format: string;
  row_count: number;
  imported_count: number;
  created_at: string;
};

export type TransactionFields = {
  date: string;
  amount: number;
  account_id: number;
  category_id: number | null;
  description: string | null;
  notes: string | null;
  owner_id: number | null;
};

export type TransactionFilter = {
  account_id?: number | null;
  /** Restrict to a set of accounts (used by the Reports drill-down when several
   *  accounts are selected). Independent of `account_id`; empty/absent = all. */
  account_ids?: number[];
  from?: string | null;
  to?: string | null;
  category_id?: number | null;
  /** When true, show only rows with no category (`category_id IS NULL`).
   *  Mutually exclusive with `category_id`. */
  uncategorized?: boolean;
  /** Case-insensitive substring match on the description. */
  search?: string | null;
  /** Inclusive amount-magnitude window in **cents** (the filter matches on
   *  `ABS(amount)`, so it catches inflow and outflow alike). `null`/absent on a
   *  bound means open-ended. */
  min_amount?: number | null;
  max_amount?: number | null;
  /** Drop rows belonging to investment-kind accounts. Set by the Reports
   *  drill-down preview so it matches the cash-flow aggregations (which exclude
   *  the same kinds server-side). Absent = include everything. */
  exclude_investment?: boolean;
};

/** Columns the paged transaction query can sort on (server-side). */
export type TransactionSortColumn = "date" | "description" | "amount" | "category";

/** One server-paged slice of transactions plus the unpaged total count, so the
 *  UI can render a pager without fetching every matching row. */
export type TransactionPage = {
  rows: Transaction[];
  total: number;
};

// Auto-categorisation rules ---------------------------------------------------

export type BoolOp = "and" | "or";

/** The transaction field a comparison targets. `description` is text;
 *  `outflow`/`inflow` are spend/deposit magnitudes (integer cents). */
export type TargetField = "description" | "outflow" | "inflow";

export type CompareOp =
  | "contains"
  | "starts_with"
  | "ends_with"
  | "equals"
  | "gt"
  | "gte"
  | "lt"
  | "lte";

/** A node in a rule's condition tree. Serialised with a `type` discriminator to
 *  match the Rust `RuleNode` enum. For `comparison`, `value` is the literal text
 *  for `description`, or an integer-cents string for `outflow`/`inflow`. */
export type RuleNode =
  | { type: "group"; operator: BoolOp; children: RuleNode[] }
  | { type: "comparison"; field: TargetField; op: CompareOp; value: string };

export type Rule = {
  id: number;
  name: string;
  /** `null` when the rule's category was deleted — the rule is dormant. */
  category_id: number | null;
  tree: RuleNode;
  enabled: boolean;
  position: number;
  created_at: string;
};

export type RuleFields = {
  name: string;
  category_id: number | null;
  tree: RuleNode;
  enabled: boolean;
};

/** One transaction an "apply rules" would recategorise (before → after). Only
 *  real changes are listed (rows whose category would actually differ). */
export type RuleChange = {
  transaction_id: number;
  date: string;
  description: string | null;
  amount: number;
  from_category_id: number | null;
  to_category_id: number;
};

// AI rule generation ---------------------------------------------------------

/** Whether the local `claude` CLI was found and what version it reports. */
export type ClaudeStatus = {
  installed: boolean;
  version: string | null;
};

export type FlatCondition = {
  field: TargetField;
  op: CompareOp;
  value: string;
};

/** A flat (non-recursive) rule the AI proposes. The review UI expands it into a
 *  `RuleNode` group on accept and creates the rule via the normal commands. */
export type FlatSuggestion = {
  name: string;
  /** The category to assign — an existing name, or a new one when `is_new_category`. */
  category_name: string;
  /** "expense" | "income" | "transfer" — used when creating a new category. */
  category_kind: string;
  match_mode: BoolOp;
  conditions: FlatCondition[];
  is_new_category: boolean;
};

/** Read-only preview of what a generation run would process. */
export type GenerationPreview = {
  total: number;
  sample: Transaction[];
};

// AI direct categorisation ---------------------------------------------------

/** One proposed category assignment over a distinct merchant, plus the concrete
 *  uncategorised transactions it would be applied to. Unlike {@link FlatSuggestion}
 *  this assigns a category straight onto rows — no rule is created.
 *  `is_new_category` is authoritative (recomputed against the real category list). */
export type CategorySuggestion = {
  /** A representative raw description for the merchant. */
  example: string;
  /** How many transactions collapsed into this merchant. */
  count: number;
  /** A representative signed amount (cents): the single transaction's amount in
   *  individual-match mode, else the merchant's representative amount. Shown as
   *  an amount column in the individual-match preview. */
  amount: number;
  category_name: string;
  /** "expense" | "income" | "transfer" — used when creating a new category. */
  category_kind: string;
  is_new_category: boolean;
  /** A note the AI suggested for this unit, or null. Only populated when the run
   *  had "also suggest notes" enabled. */
  notes: string | null;
  /** The uncategorised transaction ids this category would be applied to. */
  transaction_ids: number[];
};

// CSV / QIF import -----------------------------------------------------------

export type ImportRowStatus = "new" | "duplicate" | "error" | "skipped";

export type ImportPreviewRow = {
  line_no: number;
  date: string | null;
  date_raw: string;
  amount: number;
  description: string | null;
  notes: string | null;
  balance: number | null;
  import_hash: string | null;
  status: ImportRowStatus;
  error: string | null;
  /** Category an auto-categorisation rule would assign on commit (new rows only). */
  suggested_category_id: number | null;
  /** Pending twin this new row matched (same account/amount, dated 0-3 days
   *  earlier). On commit the row adopts `pending_date` as its date (keeping the
   *  file's date as the statement date) and the pending row is consumed. */
  pending_txn_id: number | null;
  pending_date: string | null;
};

export type ImportPreview = {
  account_id: number;
  filename: string;
  file_hash: string;
  format: string;
  date_format: string;
  date_format_detected: string | null;
  date_format_ambiguous: boolean;
  previous_date_format: string | null;
  rows: ImportPreviewRow[];
  new_count: number;
  duplicate_count: number;
  error_count: number;
  /** Rows ignored as having nothing to import (currently: zero-amount lines). */
  skipped_count: number;
  /** Whether the file has a balance column (the liability toggle is hidden if not). */
  has_balance_column: boolean;
  /** Auto-detection: file uses the "amount owed" convention (a debit raises the balance). */
  liability_balance_detected: boolean;
  /** Convention actually applied to this preview (override or detected). When true,
   *  balances are negated into our convention (negative = you owe). */
  liability_balance: boolean;
};

export type ImportResult = {
  batch_id: number | null;
  imported_count: number;
  duplicate_count: number;
  error_count: number;
};

/** The date-format labels the backend understands (DateFmt::label). */
export const DATE_FORMATS = ["YYYY-MM-DD", "DD/MM/YYYY", "MM/DD/YYYY"] as const;

/** Import layouts the backend can parse. `bank` (the default) picks CSV vs QIF
 *  from the file extension and auto-maps columns by header name;
 *  `australian-super` parses the Australian Super transaction export. */
export const IMPORT_FORMATS = [
  { value: "bank", label: "Bank / generic CSV" },
  { value: "australian-super", label: "Australian Super" },
] as const;

export type ImportFormat = (typeof IMPORT_FORMATS)[number]["value"];

// Balance integrity ----------------------------------------------------------

/** One segment where the ledger disagrees with the imported statement balances.
 *  `difference` is `reported − expected` in signed cents. */
export type BalanceDiscrepancy = {
  from_transaction_id: number | null;
  to_transaction_id: number;
  to_date: string;
  expected_balance: number;
  reported_balance: number;
  difference: number;
};

/** One account's current ledger balance — the sum of its transaction amounts
 *  in signed cents. Always defined (manual-only accounts included), unlike
 *  `BalanceCheck.current_balance` which grounds against imported statements. */
export type AccountBalance = {
  account_id: number;
  balance: number;
};

/** Result of grounding one account's ledger against its imported balances. */
export type BalanceCheck = {
  account_id: number;
  anchored: boolean;
  ok: boolean;
  reported_balance: number | null;
  current_balance: number | null;
  discrepancies: BalanceDiscrepancy[];
};

// Reports --------------------------------------------------------------------

/** Filters shared by the report aggregations. Mirrors `TransactionFilter` so
 *  the Reports page can reuse the account picker and a date range. An empty
 *  `account_ids` means "all accounts". */
export type ReportFilter = {
  account_ids: number[];
  /** Category groups to keep (empty = all). A non-empty set drops ungrouped
   *  categories and uncategorised transactions (their group is null). Ignored
   *  by balance history, like `cash_flow`. */
  group_ids: number[];
  from?: string | null;
  to?: string | null;
  /** Cash-flow view: count loan_payment outflows as spending and drop loan
   *  accounts. Affects the breakdown and monthly totals only — balance history
   *  is the actual ledger and never excludes anything. */
  cash_flow?: boolean;
};

/** One (currency, category) bucket of the ledger. Money is never summed across
 *  currencies, so each row is scoped to one. `group_*` are null for ungrouped
 *  categories; `category_*` are null for uncategorised transactions.
 *  `income`/`expense` are signed net cents, bucketed by the category's kind:
 *  a refund in an expense category reduces `expense` (which can go negative in
 *  a refund-heavy period — never clamped) instead of counting as income.
 *  Uncategorised rows net into `expense` too (they're almost always spending —
 *  a stray uncategorised deposit reads as negative spending until it's
 *  categorised); only the Correction category falls back to the sign of each
 *  amount, so its row can carry both buckets. */
export type CategoryBreakdownRow = {
  currency: string;
  group_id: number | null;
  group_name: string | null;
  category_id: number | null;
  category_name: string | null;
  kind: string | null;
  income: number;
  expense: number;
};

/** One (currency, month) bucket for the income-vs-expenses trend. `month` is
 *  `YYYY-MM`; `income`/`expense` are signed net cents (see
 *  `CategoryBreakdownRow` for the bucketing rules). */
export type MonthlyTotalRow = {
  currency: string;
  month: string;
  income: number;
  expense: number;
};

/** One point on a balance-over-time line: the combined running balance (signed
 *  cents) at a bucket boundary. `date` is the bucket anchor (`YYYY-MM-DD`). */
export type BalanceHistoryPoint = {
  date: string;
  balance: number;
};

/** A balance-over-time line for one currency: the combined running balance of
 *  the selected accounts sharing that currency, bucketed at `bucket` resolution
 *  (`"day" | "week" | "month"`, chosen server-side from the range span). */
export type BalanceHistorySeries = {
  currency: string;
  bucket: "day" | "week" | "month";
  points: BalanceHistoryPoint[];
};

/** One point on an account's net-worth series: the account's carried-forward
 *  balance at a bucket date, valued in the report's quote currency (2-decimal
 *  minor units). */
export type NetWorthPoint = {
  date: string;
  value: number;
};

/** One account's net-worth-over-time series. Every series in a
 *  {@link NetWorthHistory} covers the same bucket dates (the backend
 *  fill-forwards), so the chart can stack them directly. */
export type NetWorthSeries = {
  account_id: number;
  account_name: string;
  /** Account kind (checking/…/crypto) — drives the chart's colour families. */
  kind: string;
  /** The account's native currency, for tooltips/caveats. */
  currency: string;
  points: NetWorthPoint[];
};

/** Net worth over time: every account's running balance (crypto included),
 *  valued in the default currency. Crypto converts at the stored daily rates;
 *  non-default fiat counts 1:1 (no fiat rates stored yet). */
export type NetWorthHistory = {
  quote_currency: string;
  bucket: "day" | "week" | "month";
  series: NetWorthSeries[];
  /** True when a crypto balance was valued from a rate clamped to the earliest
   *  stored price (its date predates the ~1-year coverage) — the chart warns. */
  rates_clamped: boolean;
};
