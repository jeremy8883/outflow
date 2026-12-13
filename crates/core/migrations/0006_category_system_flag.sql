-- Marks app-owned categories the user cannot rename, delete, or pick. Used to
-- back app-generated bookkeeping rows — currently the "Correction" category for
-- balance reconciliation adjustments (see commands/balance.rs). The category
-- itself is created lazily on the first reconcile, not seeded here, so existing
-- installs and tests that assume an empty category table are unaffected.
ALTER TABLE categories ADD COLUMN system INTEGER NOT NULL DEFAULT 0;
