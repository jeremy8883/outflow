-- Pending transactions: scraped, not-yet-posted rows brought in by a
-- "100% replace" import pass (each such import wipes the account's existing
-- pending rows and re-inserts the file). They're display/available-balance only:
-- counted in the sidebar's per-account totals and in reports, but excluded from
-- balance grounding (commands/balance.rs), which reconciles the *posted* ledger
-- against the bank. Manual rows and normal imports are is_pending = 0.
ALTER TABLE transactions ADD COLUMN is_pending INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_transactions_pending ON transactions(account_id, is_pending);
