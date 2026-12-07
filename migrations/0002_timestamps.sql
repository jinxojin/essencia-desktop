-- 0002_timestamps.sql — ADR-0004 structured timestamp columns.
--
-- Additive migration: nullable `created_at` on captures and nullable
-- `due_at` on tasks, holding floating local ISO timestamps
-- (`YYYY-MM-DDTHH:MM:SS`, matching Essential Space MCP's `dueDate` wire
-- format). Existing rows upgrade to NULL and are otherwise untouched, so
-- the upgrade path from 0001 carries zero data loss.
-- `idx_tasks_source_due` backs per-source due-date ordering/filtering.

ALTER TABLE captures ADD COLUMN created_at TEXT;

ALTER TABLE tasks ADD COLUMN due_at TEXT;

CREATE INDEX idx_tasks_source_due ON tasks(source_id, due_at);
