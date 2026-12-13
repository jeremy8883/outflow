CREATE TABLE accounts (
  id          INTEGER PRIMARY KEY,
  name        TEXT NOT NULL UNIQUE,
  kind        TEXT NOT NULL,
  created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE categories (
  id          INTEGER PRIMARY KEY,
  name        TEXT NOT NULL UNIQUE,
  kind        TEXT NOT NULL,
  created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE transactions (
  id          INTEGER PRIMARY KEY,
  date        TEXT NOT NULL,
  amount      INTEGER NOT NULL,
  account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE RESTRICT,
  category_id INTEGER          REFERENCES categories(id) ON DELETE SET NULL,
  description       TEXT,
  notes       TEXT,
  created_at  TEXT NOT NULL DEFAULT (datetime('now')),
  updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX idx_transactions_date    ON transactions(date);
CREATE INDEX idx_transactions_account ON transactions(account_id);
CREATE INDEX idx_transactions_category ON transactions(category_id);

CREATE TABLE command_log (
  seq      INTEGER PRIMARY KEY AUTOINCREMENT,
  ts       TEXT NOT NULL DEFAULT (datetime('now')),
  command  TEXT NOT NULL,
  forward  TEXT NOT NULL,
  inverse  TEXT NOT NULL
);

CREATE TABLE log_head (
  id        INTEGER PRIMARY KEY CHECK (id = 1),
  head_seq  INTEGER NOT NULL DEFAULT 0
);

INSERT INTO log_head (id, head_seq) VALUES (1, 0);
