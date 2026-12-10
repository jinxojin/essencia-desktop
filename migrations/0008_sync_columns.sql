-- 0008_sync_columns.sql — Essencia sync: HLC stamps, tombstones, event log.
-- Renumbered from 0005 pre-release when desktop 0005..0007 landed (ADR-0003
-- follow-up): one shared sequence, desktop owns the numbering.
--
-- Additive migration shared by Essencia Desktop and Essencia Mobile. Every
-- synced table gains the same triple:
--   hlc           24-char sortable hybrid-logical-clock stamp of the last write
--   origin_device 16-hex device id that produced that write
--   deleted       0/1 tombstone (rows are never hard-deleted while syncing)
--
-- `sync_events` is the append-only log that transports sealed entity payloads;
-- it is local to each device and only ever carries ciphertext to peers.
-- `paired_devices` holds the public half of each peer (never vault material).
-- `vault_meta` holds small local settings (device label, sync cursors).
--
-- Existing rows upgrade with NULL hlc/origin_device and deleted = 0, so the
-- upgrade path from 0001..0007 carries zero data loss.

ALTER TABLE captures ADD COLUMN hlc TEXT;
ALTER TABLE captures ADD COLUMN origin_device TEXT;
ALTER TABLE captures ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;
-- AI-group stamp (ADR-0005 dual-stamp): enrichment converges independently
-- of user edits. NULL/legacy = never enriched.
ALTER TABLE captures ADD COLUMN ai_hlc TEXT;
ALTER TABLE captures ADD COLUMN ai_origin_device TEXT;
-- Audio blob content hash (D9), mirroring image_asset. audio_path stays a
-- device-local locator and is stripped from sealed payloads.
ALTER TABLE captures ADD COLUMN audio_asset TEXT;

ALTER TABLE tasks ADD COLUMN hlc TEXT;
ALTER TABLE tasks ADD COLUMN origin_device TEXT;
ALTER TABLE tasks ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;

ALTER TABLE events ADD COLUMN hlc TEXT;
ALTER TABLE events ADD COLUMN origin_device TEXT;
ALTER TABLE events ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;

ALTER TABLE collections ADD COLUMN hlc TEXT;
ALTER TABLE collections ADD COLUMN origin_device TEXT;
ALTER TABLE collections ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_captures_hlc ON captures (hlc);
CREATE INDEX IF NOT EXISTS idx_tasks_hlc ON tasks (hlc);
CREATE INDEX IF NOT EXISTS idx_events_hlc ON events (hlc);
CREATE INDEX IF NOT EXISTS idx_collections_hlc ON collections (hlc);

CREATE TABLE IF NOT EXISTS sync_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT NOT NULL UNIQUE,
    entity_kind TEXT NOT NULL
        CHECK (entity_kind IN ('capture', 'task', 'event', 'collection')),
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('upsert', 'delete')),
    hlc TEXT NOT NULL,
    ai_hlc TEXT,
    ai_device TEXT,
    device_id TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_sync_events_hlc ON sync_events (hlc);
CREATE INDEX IF NOT EXISTS idx_sync_events_entity ON sync_events (entity_kind, entity_id);

CREATE TABLE IF NOT EXISTS paired_devices (
    device_id TEXT PRIMARY KEY,
    label TEXT NOT NULL DEFAULT '',
    x25519_public BLOB NOT NULL,
    node_id TEXT,
    server_url TEXT,
    paired_at TEXT NOT NULL DEFAULT (datetime('now')),
    last_seen_hlc TEXT
);

CREATE TABLE IF NOT EXISTS vault_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
