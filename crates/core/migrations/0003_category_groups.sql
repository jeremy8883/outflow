CREATE TABLE category_groups (
  id          INTEGER PRIMARY KEY,
  name        TEXT NOT NULL UNIQUE,
  created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

ALTER TABLE categories
  ADD COLUMN group_id INTEGER REFERENCES category_groups(id) ON DELETE SET NULL;

CREATE INDEX idx_categories_group ON categories(group_id);
