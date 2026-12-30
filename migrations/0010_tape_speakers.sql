-- 0010_tape_speakers.sql
-- Local Voice ID profiles and per-tape speaker-attributed transcript segments.
-- Desktop is the schema owner; Mobile carries an exact byte-for-byte copy.

CREATE TABLE IF NOT EXISTS speaker_profiles (
    id TEXT PRIMARY KEY NOT NULL,
    display_name TEXT NOT NULL,
    is_self INTEGER NOT NULL DEFAULT 0,
    embedding_blob BLOB NOT NULL,
    sample_count INTEGER NOT NULL DEFAULT 1,
    hlc TEXT NOT NULL DEFAULT '',
    device_id TEXT NOT NULL DEFAULT '',
    deleted INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_speaker_profiles_active
    ON speaker_profiles (deleted, is_self DESC, display_name COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS tape_segments (
    capture_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER NOT NULL,
    cluster_id INTEGER NOT NULL,
    speaker_profile_id TEXT,
    speaker_label TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (capture_id, seq),
    FOREIGN KEY (capture_id) REFERENCES captures(capture_id) ON DELETE CASCADE,
    FOREIGN KEY (speaker_profile_id) REFERENCES speaker_profiles(id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS idx_tape_segments_capture_cluster
    ON tape_segments (capture_id, cluster_id);
