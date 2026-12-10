-- 0007_drop_seeded_smart_collections.sql — drop the seeded sample smart
-- collections.
--
-- The synthetic workspace used to seed two rule-driven sample collections
-- (col-smart-1, col-smart-2) into SQLite. They now stay mock-only
-- (`mock::sample_collections()` for the design showcase), and
-- `SpaceStore::seed_rows_tx` no longer writes them. This migration removes
-- the seeded copies from EXISTING local databases: the predicate keys on the
-- seeded ids AND the `Sample auto:` name marker under source_id = 'local',
-- so user-created collections are never touched. Their membership rows in
-- `collection_captures` leave with the FK `ON DELETE CASCADE` on
-- collection_id (0001_initial.sql), enforced by `foreign_keys = ON`.

DELETE FROM collections
WHERE source_id = 'local'
    AND collection_id IN ('col-smart-1', 'col-smart-2')
    AND name LIKE 'Sample auto:%';
