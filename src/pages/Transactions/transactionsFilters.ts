import {
  deserializeRange,
  serializeRange,
} from "../../containers/filters/useDateRangeFilter";
import { last12mRange } from "../../containers/filters/dateRangePresets";
import { deserializeNumberRange } from "../../containers/filters/useNumberRangeFilter";
import type { Account, TransactionFilter } from "../../types";
import { amountToMinor } from "../../utils/money";
import { useSearchParamString } from "../../utils/routing";

/** Query-string keys the transactions filters read/write. Shared by the page
 *  (which reads them to build the query) and {@link TransactionsFilters} (which
 *  renders the controls bound to them) — so both stay in sync through the URL
 *  alone, the selection survives reloads, and it's deep-linkable. */
export const ACCOUNT_KEY = "account";
export const RANGE_KEY = "range";
export const CATEGORY_KEY = "category";
export const SEARCH_KEY = "q";
/** Amount-magnitude window, serialized as dollar values "min_max" (either side
 *  blank = open-ended). The wire/filter form is cents — see `useTransactionFilter`. */
export const AMOUNT_KEY = "amount";

/** Sentinel category-filter value selecting rows with no category. Distinct
 *  from a real (numeric) category id and from the empty string ("any"). */
export const UNCATEGORIZED_VALUE = "none";

/** Keys the Reset button clears — the transaction-specific filters. The account
 *  is deliberately not here: it's navigation (driven by the sidebar and the page
 *  title), not something you'd "reset" along with the filters. */
export const TRANSACTION_FILTER_KEYS = [
  RANGE_KEY,
  CATEGORY_KEY,
  SEARCH_KEY,
  AMOUNT_KEY,
];

/** The transactions query filter, derived entirely from the route. Date range
 *  absent → the last 12 months (the default window; "All time" is a preset);
 *  category/search absent → any/none. `accounts` (optional — may not have
 *  loaded yet) only refines the amount filter: when a single crypto account is
 *  selected, the URL's decimal amounts convert at that currency's 8-decimal
 *  scale instead of cents. */
export const useTransactionFilter = (
  accounts?: Account[],
): TransactionFilter => {
  const accountRaw = useSearchParamString(ACCOUNT_KEY);
  const account_id =
    accountRaw && Number.isFinite(Number(accountRaw)) ? Number(accountRaw) : null;

  // Default to a rolling 12-month window. The default must match the one
  // TransactionsFilters passes to useDateRangeFilter so it's elided from the
  // URL when unchanged (and the displayed range matches what's queried).
  const [from, to] = deserializeRange(
    useSearchParamString(RANGE_KEY, serializeRange(last12mRange())),
  );

  // The sentinel "none" means "uncategorised" (rows with no category); any
  // numeric value is a real category id. Both share the one CATEGORY_KEY param.
  const categoryRaw = useSearchParamString(CATEGORY_KEY);
  const uncategorized = categoryRaw === UNCATEGORIZED_VALUE;
  const category_id =
    !uncategorized && categoryRaw && Number.isFinite(Number(categoryRaw))
      ? Number(categoryRaw)
      : null;

  const search = useSearchParamString(SEARCH_KEY) || null;

  // The URL carries decimal amounts (user-facing); the filter is integer minor
  // units (the wire form) — cents, or the selected crypto account's 8-decimal
  // scale. The all-accounts view keeps 2 dp (a cross-currency amount filter is
  // already approximate).
  const [minAmount, maxAmount] = deserializeNumberRange(
    useSearchParamString(AMOUNT_KEY),
  );
  const selectedCurrency =
    account_id != null
      ? accounts?.find((a) => a.id === account_id)?.currency
      : undefined;
  const min_amount =
    minAmount == null ? null : amountToMinor(minAmount, selectedCurrency);
  const max_amount =
    maxAmount == null ? null : amountToMinor(maxAmount, selectedCurrency);

  return {
    account_id,
    from,
    to,
    category_id,
    uncategorized,
    search,
    min_amount,
    max_amount,
    // "All accounts" (no specific account selected) is a cash-flow view: drop
    // investment-kind accounts server-side. A specific investment account is
    // still viewable — the exclusion only kicks in when nothing is selected.
    exclude_investment: account_id == null,
  };
};
