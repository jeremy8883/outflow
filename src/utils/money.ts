export const DEFAULT_CURRENCY = "AUD";

/** The fiat currencies offered when creating an account (and as the app's
 *  default currency in Settings). */
export const FIAT_CURRENCIES = [
  { value: "AUD", label: "AUD — Australian dollar" },
  { value: "USD", label: "USD — US dollar" },
  { value: "EUR", label: "EUR — Euro" },
  { value: "GBP", label: "GBP — British pound" },
  { value: "NZD", label: "NZD — New Zealand dollar" },
  { value: "CAD", label: "CAD — Canadian dollar" },
  { value: "JPY", label: "JPY — Japanese yen" },
];

/** Curated crypto tickers a crypto account can use. Mirrors the backend's
 *  ticker → CoinGecko id table in crates/core/src/commands/exchange_rates.rs —
 *  keep the two lists in sync. */
export const CRYPTO_CURRENCIES = [
  { value: "BTC", label: "BTC — Bitcoin" },
  { value: "ETH", label: "ETH — Ethereum" },
  { value: "SOL", label: "SOL — Solana" },
  { value: "XRP", label: "XRP — XRP" },
  { value: "ADA", label: "ADA — Cardano" },
  { value: "DOGE", label: "DOGE — Dogecoin" },
  { value: "LTC", label: "LTC — Litecoin" },
  { value: "DOT", label: "DOT — Polkadot" },
  { value: "LINK", label: "LINK — Chainlink" },
  { value: "AVAX", label: "AVAX — Avalanche" },
];

export const isCryptoCurrency = (currency?: string): boolean =>
  currency != null && CRYPTO_CURRENCIES.some((c) => c.value === currency);

/** Minor-unit decimals for a currency: crypto amounts are stored satoshi-style
 *  at 8 decimals (uniform across coins), everything else at the usual 2.
 *  Mirrors `exchange_rates::decimals_for` on the backend. */
export const decimalsFor = (currency?: string): number =>
  isCryptoCurrency(currency) ? 8 : 2;

/** Legacy 2-decimal helpers for fiat-only paths (the rules editor's amount
 *  conditions). Transaction-amount paths must use the currency-aware
 *  minorToAmount/amountToMinor pair instead. */
export const centsToDollars = (cents: number): number => cents / 100;

export const dollarsToCents = (dollars: number): number =>
  Math.round(dollars * 100);

/** Integer minor units → decimal amount at the currency's scale. */
export const minorToAmount = (minor: number, currency?: string): number =>
  minor / 10 ** decimalsFor(currency);

/** Decimal amount → integer minor units at the currency's scale. */
export const amountToMinor = (amount: number, currency?: string): number =>
  Math.round(amount * 10 ** decimalsFor(currency));

/** Minor units of a crypto balance × its rate → rounded minor units of the
 *  quote (fiat) currency, for display-time valuation only. */
export const cryptoToQuoteMinor = (
  balanceMinor: number,
  rate: number,
  quoteCurrency?: string,
): number =>
  Math.round((balanceMinor / 1e8) * rate * 10 ** decimalsFor(quoteCurrency));

export const formatMoney = (
  minor: number,
  currency: string = DEFAULT_CURRENCY,
): string => {
  // Crypto first: Intl's "currency" style throws on 4-letter tickers (DOGE)
  // and silently formats 3-letter ones (BTC) at 2 decimals.
  if (isCryptoCurrency(currency)) {
    const formatted = new Intl.NumberFormat(undefined, {
      minimumFractionDigits: 2,
      maximumFractionDigits: 8,
    }).format(minor / 1e8);
    return `${formatted} ${currency}`;
  }
  return new Intl.NumberFormat(undefined, {
    style: "currency",
    currency,
  }).format(minor / 100);
};

/** Plain decimal amount with no currency symbol, e.g. -12345 → "-123.45".
 *  Used in the transactions grid where the currency lives in the column
 *  header rather than in every cell. Crypto amounts render at up to 8
 *  decimals (trailing zeros trimmed past the second). */
export const formatAmount = (
  minor: number,
  currency: string = DEFAULT_CURRENCY,
): string =>
  new Intl.NumberFormat(undefined, {
    minimumFractionDigits: 2,
    maximumFractionDigits: decimalsFor(currency),
  }).format(minor / 10 ** decimalsFor(currency));

export const currencySymbol = (currency: string = DEFAULT_CURRENCY): string => {
  if (isCryptoCurrency(currency)) return currency;
  try {
    const parts = new Intl.NumberFormat(undefined, {
      style: "currency",
      currency,
    }).formatToParts(0);
    return parts.find((p) => p.type === "currency")?.value ?? currency;
  } catch {
    return currency;
  }
};
