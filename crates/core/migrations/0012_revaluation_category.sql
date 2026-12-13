-- Seed the "Revaluation" category on ESTABLISHED installs only. It backs
-- manual value adjustments on investment-class accounts (property, super) —
-- a plain user category (not system: pickable, renameable), kind 'transfer'
-- so it never reads as real income/expense.
--
-- Fresh installs get it from the seed defaults instead (commands/seed.rs, the
-- Transfers group); inserting it here too would make `seed::run` see a user
-- category on first boot and skip the whole default chart. Hence the guard:
-- only insert when user categories already exist. Attaches to a group named
-- "Transfers" when one exists (NULL group otherwise).
INSERT INTO categories (name, kind, group_id, system)
SELECT 'Revaluation',
       'transfer',
       (SELECT id FROM category_groups WHERE name = 'Transfers'),
       0
WHERE EXISTS (SELECT 1 FROM categories WHERE system = 0)
  AND NOT EXISTS (SELECT 1 FROM categories WHERE name = 'Revaluation');
