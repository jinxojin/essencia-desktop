-- 0005_drop_seeded_demo_events.sql — drop the seeded demo events.
--
-- The synthetic workspace used to seed six placeholder events (evt-1 ..
-- evt-6) into SQLite. They now stay mock-only (`mock::sample_events()` for
-- the design showcase), and `SpaceStore::seed_rows_tx` no longer writes
-- them. This migration removes the seeded copies from EXISTING local
-- databases: the predicate keys on the seeded ids AND the `(sample)`
-- location marker, so user-created events are never touched.

DELETE FROM events
WHERE source_id = 'local'
    AND event_id IN ('evt-1', 'evt-2', 'evt-3', 'evt-4', 'evt-5', 'evt-6')
    AND location LIKE '%(sample)%';
