-- 0003_capture_media_and_ai.sql — Milestone B: capture media & AI capture fields.
--
-- Additive migration: `audio_path` (disk path of recorded WAV media),
-- `transcript` (optional ASR/vision text), `ai_status` (pipeline status
-- label, default 'idle'), and `ai_discarded_image` (flag marking an AI
-- pass that discarded its image input) extend the existing `captures`
-- table. Legacy rows upgrade with NULL media fields and the backfilled
-- defaults 'idle'/0, so the upgrade path from 0001/0002 carries zero data
-- loss. `idx_captures_created_at` backs per-source time-ordered library
-- queries.

ALTER TABLE captures ADD COLUMN audio_path TEXT;

ALTER TABLE captures ADD COLUMN transcript TEXT;

ALTER TABLE captures ADD COLUMN ai_status TEXT NOT NULL DEFAULT 'idle';

ALTER TABLE captures ADD COLUMN ai_discarded_image INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_captures_created_at ON captures(source_id, created_at);
