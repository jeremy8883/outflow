-- Attribute each logged command to the user who performed it. Nullable on
-- purpose: rows from before user accounts existed stay NULL (live ledgers
-- predate the users table), as do commands with no request context (the CLI).
-- Every server-dispatched command from here on sets it — see
-- `log::with_actor` and the dispatch adapter.
--
-- (SQLite permits ADD COLUMN with a REFERENCES clause only when the default is
-- NULL, which is exactly what we want here.)
ALTER TABLE command_log ADD COLUMN actor INTEGER REFERENCES users(id) ON DELETE SET NULL;
