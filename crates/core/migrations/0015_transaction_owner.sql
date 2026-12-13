-- Who made the purchase (attribution, not audit): nullable FK to users, NULL
-- by default — existing rows and anything unattributed stay NULL. Distinct
-- from command_log.actor (who *entered* the row): a wife's tap-to-pay captured
-- from her phone is owned by her even if the husband types it in later.
-- Carried over when a posted import matches a pending twin, like category.
--
-- ON DELETE SET NULL: deleting a user clears their attributions in place. That
-- happens outside the command log (user deletion isn't undoable), so it is NOT
-- undoable either — the Users UI warns before deleting.
ALTER TABLE transactions ADD COLUMN owner_id INTEGER REFERENCES users(id) ON DELETE SET NULL;
