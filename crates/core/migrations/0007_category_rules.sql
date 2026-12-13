-- Auto-categorisation rules. Each rule is a condition tree (and/or groups of
-- field comparisons, stored as JSON in `tree`) plus a target category. Rules are
-- evaluated in `position` order, first match wins, at import time and via the
-- "Apply rules now" action. See commands/rules.rs and commands/categorize.rs.
--
-- `category_id` is ON DELETE SET NULL (mirrors transactions/category_groups): a
-- rule whose category was deleted goes dormant (skipped during evaluation) and is
-- flagged in the UI rather than silently vanishing. The category-delete inverse
-- emits SetRuleCategory ops so undo restores the link. No rules are seeded.
CREATE TABLE rules (
  id          INTEGER PRIMARY KEY,
  name        TEXT NOT NULL,
  category_id INTEGER REFERENCES categories(id) ON DELETE SET NULL,
  tree        TEXT NOT NULL,
  enabled     INTEGER NOT NULL DEFAULT 1,
  position    INTEGER NOT NULL,
  created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX idx_rules_position ON rules(position);
