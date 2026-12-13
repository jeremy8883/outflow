-- Non-undoable app configuration as simple key/value pairs. Unlike the ledger
-- state tables (accounts/categories/transactions), settings are config, not
-- user-level mutations, so they're written directly — outside the command_log /
-- apply_in_tx and NOT undoable, the same carve-out schema migrations have.
-- Currently holds the optional path to the `claude` CLI binary (see
-- commands/ai_rules.rs) for installs where a GUI app doesn't inherit the shell
-- PATH and auto-detection misses it.
CREATE TABLE settings (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
