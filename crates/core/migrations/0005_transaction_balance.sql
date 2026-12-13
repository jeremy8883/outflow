-- Running account balance as reported by the imported file, in signed cents.
-- Nullable: only set for imported rows; manual transactions leave it NULL.
-- Captured now so future balance-integrity checks have the data to work with.
ALTER TABLE transactions ADD COLUMN balance INTEGER;
