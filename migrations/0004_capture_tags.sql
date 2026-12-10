-- 0004_capture_tags.sql — Slice 3A: per-capture AI tag labels.
--
-- `capture_tags` stores one normalized tag per row keyed by
-- `(capture_id, tag)` so duplicate tags are impossible at the storage
-- level. The FK is `ON DELETE CASCADE`: removing a capture removes its
-- tag rows automatically (with `foreign_keys = ON`).
-- `idx_capture_tags_tag` backs tag-driven lookups (smart collections and
-- tag-filtered libraries arrive in Slice 3B).

CREATE TABLE IF NOT EXISTS capture_tags (
    capture_id TEXT NOT NULL REFERENCES captures (capture_id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    PRIMARY KEY (capture_id, tag)
);

CREATE INDEX IF NOT EXISTS idx_capture_tags_tag ON capture_tags (tag);
