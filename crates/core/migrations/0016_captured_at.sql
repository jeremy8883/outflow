-- When a phone-captured payment actually happened (ISO 8601 datetime as sent
-- by the capturing device — carries the time of day that the date column
-- can't). Capture provenance, not a user-editable field: set only by the
-- capture_transactions command (Google Wallet notification capture), carried
-- onto the posted row by the pending match (like owner_id), NULL everywhere
-- else. Deliberately NOT on TransactionFields, so ordinary edits preserve it.
ALTER TABLE transactions ADD COLUMN captured_at TEXT;
