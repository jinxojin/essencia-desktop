-- Migration 0006 — 30-day Trash soft delete for captures.
--
-- Adds nullable `deleted_at` to captures: NULL means active, a non-null
-- floating-local `YYYY-MM-DDTHH:MM:SS` stamp means the capture (and every
-- task linked to it via `capture_id`) is hidden from active lists and
-- search until restored or permanently purged.

ALTER TABLE captures ADD COLUMN deleted_at TEXT;

CREATE INDEX IF NOT EXISTS idx_captures_deleted_at ON captures(source_id, deleted_at);
