import { describe, expect, it } from "vitest";

import {
  amountToMinor,
  cryptoToQuoteMinor,
  currencySymbol,
  decimalsFor,
  formatAmount,
  formatMoney,
  isCryptoCurrency,
  minorToAmount,
} from "./money";

describe("decimalsFor / isCryptoCurrency", () => {
  it("gives crypto 8 decimals and everything else 2", () => {
    expect(decimalsFor("BTC")).toBe(8);
    expect(decimalsFor("DOGE")).toBe(8);
    expect(decimalsFor("AUD")).toBe(2);
    expect(decimalsFor("USD")).toBe(2);
    expect(decimalsFor(undefined)).toBe(2);
  });

  it("recognises the curated tickers only", () => {
    expect(isCryptoCurrency("ETH")).toBe(true);
    expect(isCryptoCurrency("AUD")).toBe(false);
    expect(isCryptoCurrency(undefined)).toBe(false);
  });
});

describe("minorToAmount / amountToMinor", () => {
  it("converts at the currency's scale", () => {
    expect(amountToMinor(12.34, "AUD")).toBe(1234);
    expect(minorToAmount(1234, "AUD")).toBe(12.34);
    expect(amountToMinor(0.0523, "BTC")).toBe(5_230_000);
    expect(minorToAmount(5_230_000, "BTC")).toBe(0.0523);
  });

  it("rounds floating point noise away", () => {
    expect(amountToMinor(0.1 + 0.2, "AUD")).toBe(30);
    expect(amountToMinor(0.00000001, "BTC")).toBe(1);
  });
});

describe("formatMoney", () => {
  it("formats fiat with the currency symbol at 2 decimals", () => {
    expect(formatMoney(123456, "USD")).toContain("1,234.56");
  });

  it("formats crypto without throwing, ticker-suffixed and trimmed", () => {
    // Intl's currency style would throw on the 4-letter "DOGE".
    expect(formatMoney(5_230_000, "BTC")).toBe("0.0523 BTC");
    expect(formatMoney(150_000_000, "DOGE")).toBe("1.50 DOGE");
    expect(formatMoney(-1, "ETH")).toBe("-0.00000001 ETH");
  });
});

describe("formatAmount", () => {
  it("keeps the 2-decimal fiat behaviour", () => {
    expect(formatAmount(-12345)).toBe("-123.45");
  });

  it("renders crypto at up to 8 decimals, trimming trailing zeros past 2", () => {
    expect(formatAmount(5_230_000, "BTC")).toBe("0.0523");
    expect(formatAmount(150_000_000, "BTC")).toBe("1.50");
  });
});

describe("cryptoToQuoteMinor", () => {
  it("values a crypto balance in the quote currency's minor units", () => {
    // 0.5 BTC at 100,000 AUD/BTC = 50,000 AUD = 5,000,000 cents.
    expect(cryptoToQuoteMinor(50_000_000, 100_000, "AUD")).toBe(5_000_000);
    expect(cryptoToQuoteMinor(0, 100_000, "AUD")).toBe(0);
    // Rounds to whole cents.
    expect(cryptoToQuoteMinor(1, 100_000, "AUD")).toBe(0);
    expect(cryptoToQuoteMinor(1_000, 123_456.78, "AUD")).toBe(123);
  });
});

describe("currencySymbol", () => {
  it("returns the ticker itself for crypto", () => {
    expect(currencySymbol("BTC")).toBe("BTC");
    expect(currencySymbol("DOGE")).toBe("DOGE");
  });
});
