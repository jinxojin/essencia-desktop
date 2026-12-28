-- 0009_local_search_index.sql — ADR-0109 Phase 1: expanded FTS5 +
-- local-only embedding table. Zero synced entity columns and zero
-- sync_events wire-format changes (PRINCIPLES §4).
--
-- Rebuilds `captures_fts` to carry the full searchable capture surface
-- (title, summary, body, transcript, image_caption, aggregated tags and
-- links) with diacritic folding, replacing the six fragile
-- `captures_fts_after_*` triggers with a single AFTER DELETE cleanup
-- trigger: inserts, edits, trash/tombstone transitions are maintained
-- transactionally by `Database::rebuild_fts_row_on` inside
-- `upsert_capture_on` (after capture_tags and capture_links are
-- rewritten), so the row always mirrors the final state.

DROP TRIGGER IF EXISTS captures_fts_after_insert;
DROP TRIGGER IF EXISTS captures_fts_after_update;
DROP TRIGGER IF EXISTS captures_fts_after_delete;
DROP TRIGGER IF EXISTS captures_fts_after_link_insert;
DROP TRIGGER IF EXISTS captures_fts_after_link_delete;
DROP TRIGGER IF EXISTS captures_fts_after_link_update;

DROP TABLE IF EXISTS captures_fts;

CREATE VIRTUAL TABLE captures_fts USING fts5(
    capture_id UNINDEXED,
    title,
    summary,
    body,
    transcript,
    image_caption,
    tags,
    links,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- Backfill active captures only: tombstoned (deleted = 1) and trashed
-- (deleted_at set) rows stay out of the index, mirroring the store's
-- search visibility rule. Re-running the whole batch is idempotent
-- (DROP IF EXISTS + fresh-table backfill).
INSERT INTO captures_fts (capture_id, title, summary, body, transcript, image_caption, tags, links)
SELECT
    c.capture_id,
    c.title,
    c.summary,
    c.body,
    COALESCE(c.transcript, ''),
    COALESCE(c.image_caption, ''),
    (SELECT COALESCE(group_concat(tag, ' '), '')
       FROM capture_tags WHERE capture_id = c.capture_id),
    (SELECT COALESCE(group_concat(url || ' ' || title || ' ' || domain, ' '), '')
       FROM capture_links WHERE capture_id = c.capture_id)
FROM captures c
WHERE c.deleted = 0 AND c.deleted_at IS NULL;

-- Hard deletes (unpair GC / purge cascades) still clean the index; the
-- old trigger set is gone, so ordinary writes are Rust-owned.
CREATE TRIGGER captures_fts_after_delete AFTER DELETE ON captures BEGIN
    DELETE FROM captures_fts WHERE capture_id = OLD.capture_id;
END;

-- Local-only embeddings (ADR-0109 §1): never synced, never exported in
-- backup.json. `vec` holds L2-normalized f32 little-endian bytes
-- (dims * 4); `content_hash` is the BLAKE3 hash of the canonical
-- embedding text, so edits, AI enrichment, or sync arrival mark rows
-- stale for lazy background re-embedding (Phase 2).
CREATE TABLE IF NOT EXISTS capture_embeddings (
    capture_id   TEXT PRIMARY KEY
                 REFERENCES captures(capture_id) ON DELETE CASCADE,
    model_id     TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    dims         INTEGER NOT NULL,
    vec          BLOB NOT NULL,
    updated_at   TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_capture_embeddings_model
    ON capture_embeddings(model_id);