-- The date the bank's statement reported for an imported row (ISO). Normally
-- equal to `date`, but when a posted import matches one of the account's
-- pending rows (same amount, dated up to 3 days earlier), `date` adopts the
-- pending row's actual-purchase date and this column keeps the cleared/
-- statement date. Balance grounding (commands/balance.rs) orders its walk by
-- COALESCE(statement_date, date) so statement balances keep chaining in the
-- bank's clearing order regardless of the adopted display date. NULL for
-- manual rows and pending rows.
ALTER TABLE transactions ADD COLUMN statement_date TEXT;

-- Backfill: every already-imported posted row predates pending matching, so
-- its ledger date is exactly what the statement reported.
UPDATE transactions SET statement_date = date
 WHERE import_batch_id IS NOT NULL AND is_pending = 0;
