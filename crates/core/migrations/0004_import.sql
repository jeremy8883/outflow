-- Import provenance. Each CSV/QIF import is one batch; transactions link back
-- to the batch they came from and carry a content hash used for dedup on
-- re-upload. See commands/import.rs for the hashing + dedup algorithm.
CREATE TABLE import_batches (
  id             INTEGER PRIMARY KEY,
  account_id     INTEGER NOT NULL REFERENCES accounts(id) ON DELETE RESTRICT,
  filename       TEXT NOT NULL,
  file_hash      TEXT NOT NULL,
  format         TEXT NOT NULL,   -- 'csv' | 'qif'
  date_format    TEXT NOT NULL,   -- format used to parse dates, e.g. 'DD/MM/YYYY'
  row_count      INTEGER NOT NULL,
  imported_count INTEGER NOT NULL,
  created_at     TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Nullable FK: deleting a batch row (a future feature) must not cascade-delete
-- real transactions. The undo inverse deletes the transactions explicitly, so
-- referential integrity holds regardless of this clause.
ALTER TABLE transactions ADD COLUMN import_batch_id INTEGER
  REFERENCES import_batches(id) ON DELETE SET NULL;
ALTER TABLE transactions ADD COLUMN import_hash TEXT;

CREATE INDEX idx_transactions_import_hash  ON transactions(account_id, import_hash);
CREATE INDEX idx_transactions_import_batch ON transactions(import_batch_id);
