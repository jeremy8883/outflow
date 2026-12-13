-- User accounts + sessions. Replaces the single shared OUTFLOW_TOKEN: auth is
-- now on whenever at least one user exists (an empty table = first-run setup).
--
-- Auth state, not ledger state: like `settings`, these tables are written
-- directly, outside apply_in_tx / the command_log (logging in is not an
-- undoable ledger mutation).

CREATE TABLE users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  -- Case-insensitive unique so "Jeremy" and "jeremy" can't coexist.
  username TEXT NOT NULL UNIQUE COLLATE NOCASE,
  display_name TEXT NOT NULL,
  -- argon2id PHC string (salt + params embedded).
  password_hash TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- One row per logged-in device/browser. Stores the SHA-256 of the bearer/cookie
-- token, never the token itself: backups (VACUUM INTO) include this table and
-- leave the machine (Dropbox), and a leaked snapshot must not contain working
-- credentials. Deleting a user revokes their sessions via the cascade.
CREATE TABLE sessions (
  token_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  expires_at TEXT NOT NULL
) WITHOUT ROWID;

CREATE INDEX idx_sessions_user ON sessions(user_id);
