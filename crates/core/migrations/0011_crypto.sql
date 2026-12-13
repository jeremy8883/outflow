-- Public wallet address for kind = 'crypto' accounts. Display-only for now
-- (no on-chain sync); NULL for every other account kind.
ALTER TABLE accounts ADD COLUMN wallet_address TEXT;

-- Daily exchange rates, synced lazily from CoinGecko by
-- commands/exchange_rates.rs. This is a derived, re-fetchable CACHE, not
-- ledger data: rows are written directly, outside apply_in_tx / the
-- command_log — the same non-undoable carve-out as `settings`. `rate` is REAL
-- deliberately: the never-store-float rule covers ledger amounts; a market
-- price has no natural integer minor unit and is only used for display-time
-- conversion.
CREATE TABLE exchange_rates (
  base_currency  TEXT NOT NULL,             -- crypto ticker, e.g. 'BTC'
  quote_currency TEXT NOT NULL,             -- fiat ISO code, e.g. 'AUD'
  date           TEXT NOT NULL,             -- 'YYYY-MM-DD' (UTC)
  rate           REAL NOT NULL,             -- price of 1 base in quote
  fetched_at     TEXT NOT NULL DEFAULT (datetime('now')),
  PRIMARY KEY (base_currency, quote_currency, date)
);
