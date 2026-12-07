-- 0001_initial.sql — Open Essential Phase 5B initial schema.
--
-- MCP-ready, source-scoped local-first schema: every primary entity table
-- carries generic sync metadata (source_id, remote_id, sync_state,
-- remote_updated_at, raw_payload_json) so a future Essential Space MCP source
-- coexists with the seeded 'local' source. FTS5 tables are regular
-- (contentful) tables kept in sync via DELETE+INSERT triggers; rowid coupling
-- is never relied on, so trigger-maintained search cannot corrupt the index.

PRAGMA foreign_keys = ON;

-- Workspace sources ----------------------------------------------------------

CREATE TABLE workspace_sources (
    source_id TEXT PRIMARY KEY,
    label TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('local', 'mcp')),
    profile_id TEXT,
    active INTEGER NOT NULL DEFAULT 0 CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Seed the always-present local source and mark it active.
INSERT INTO workspace_sources (source_id, label, kind, active)
VALUES ('local', 'Local workspace', 'local', 1);

-- Captures -------------------------------------------------------------------

CREATE TABLE captures (
    capture_id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL REFERENCES workspace_sources(source_id),
    kind TEXT NOT NULL CHECK (kind IN ('note', 'voice', 'screenshot', 'web')),
    title TEXT NOT NULL DEFAULT '',
    summary TEXT NOT NULL DEFAULT '',
    body TEXT NOT NULL DEFAULT '',
    audio_duration TEXT,
    image_caption TEXT,
    image_asset TEXT,
    created_label TEXT NOT NULL DEFAULT '',
    remote_id TEXT,
    sync_state TEXT NOT NULL DEFAULT 'local_only'
        CHECK (sync_state IN ('local_only', 'synced', 'pending_push', 'conflict', 'deleted')),
    remote_updated_at TEXT,
    raw_payload_json TEXT
);

CREATE TABLE capture_links (
    capture_id TEXT NOT NULL REFERENCES captures(capture_id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    domain TEXT NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (capture_id, url)
);

CREATE TABLE capture_relations (
    capture_id TEXT NOT NULL REFERENCES captures(capture_id) ON DELETE CASCADE,
    related_capture_id TEXT NOT NULL REFERENCES captures(capture_id) ON DELETE CASCADE,
    PRIMARY KEY (capture_id, related_capture_id)
);

CREATE INDEX idx_captures_source ON captures(source_id);
CREATE INDEX idx_capture_links_capture ON capture_links(capture_id, position);
CREATE INDEX idx_capture_relations_related ON capture_relations(related_capture_id);
CREATE UNIQUE INDEX idx_captures_remote ON captures(source_id, remote_id) WHERE remote_id IS NOT NULL;

-- Tasks ----------------------------------------------------------------------

CREATE TABLE tasks (
    task_id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL REFERENCES workspace_sources(source_id),
    title TEXT NOT NULL DEFAULT '',
    due_label TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'upcoming'
        CHECK (status IN ('upcoming', 'overdue', 'completed')),
    capture_id TEXT REFERENCES captures(capture_id) ON DELETE SET NULL,
    remote_id TEXT,
    sync_state TEXT NOT NULL DEFAULT 'local_only'
        CHECK (sync_state IN ('local_only', 'synced', 'pending_push', 'conflict', 'deleted')),
    remote_updated_at TEXT,
    raw_payload_json TEXT
);

CREATE INDEX idx_tasks_source ON tasks(source_id, status);
CREATE UNIQUE INDEX idx_tasks_remote ON tasks(source_id, remote_id) WHERE remote_id IS NOT NULL;

-- Events ---------------------------------------------------------------------

CREATE TABLE events (
    event_id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL REFERENCES workspace_sources(source_id),
    title TEXT NOT NULL DEFAULT '',
    time_label TEXT NOT NULL DEFAULT '',
    location TEXT NOT NULL DEFAULT '',
    remote_id TEXT,
    sync_state TEXT NOT NULL DEFAULT 'local_only'
        CHECK (sync_state IN ('local_only', 'synced', 'pending_push', 'conflict', 'deleted')),
    remote_updated_at TEXT,
    raw_payload_json TEXT
);

CREATE INDEX idx_events_source ON events(source_id);
CREATE UNIQUE INDEX idx_events_remote ON events(source_id, remote_id) WHERE remote_id IS NOT NULL;

-- Collections ----------------------------------------------------------------

CREATE TABLE collections (
    collection_id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL REFERENCES workspace_sources(source_id),
    name TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL DEFAULT 'manual' CHECK (kind IN ('manual', 'smart')),
    rule TEXT,
    remote_id TEXT,
    sync_state TEXT NOT NULL DEFAULT 'local_only'
        CHECK (sync_state IN ('local_only', 'synced', 'pending_push', 'conflict', 'deleted')),
    remote_updated_at TEXT,
    raw_payload_json TEXT
);

CREATE TABLE collection_captures (
    collection_id TEXT NOT NULL REFERENCES collections(collection_id) ON DELETE CASCADE,
    capture_id TEXT NOT NULL REFERENCES captures(capture_id) ON DELETE CASCADE,
    PRIMARY KEY (collection_id, capture_id)
);

CREATE INDEX idx_collections_source ON collections(source_id);
CREATE INDEX idx_collection_captures_capture ON collection_captures(capture_id);
CREATE UNIQUE INDEX idx_collections_remote ON collections(source_id, remote_id) WHERE remote_id IS NOT NULL;

-- Pending changes ------------------------------------------------------------

CREATE TABLE pending_changes (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    source_id TEXT NOT NULL REFERENCES workspace_sources(source_id),
    kind TEXT NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX idx_pending_changes_source ON pending_changes(source_id, seq);

-- Settings -------------------------------------------------------------------

CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- FTS5 -----------------------------------------------------------------------

CREATE VIRTUAL TABLE captures_fts USING fts5(
    title,
    summary,
    body,
    image_caption,
    kind,
    links_text,
    capture_id UNINDEXED,
    source_id UNINDEXED
);

CREATE VIRTUAL TABLE tasks_fts USING fts5(
    title,
    due_label,
    task_id UNINDEXED,
    source_id UNINDEXED
);

-- captures_fts sync triggers --------------------------------------------------
-- Every trigger fully rebuilds the capture's FTS row (DELETE + INSERT), so
-- stale rows can never accumulate and rowid coupling is never assumed.
-- INSERT ... SELECT from captures makes rebuilds a no-op once the capture row
-- is gone (e.g. during ON DELETE CASCADE cascades into capture_links).

CREATE TRIGGER captures_fts_after_insert AFTER INSERT ON captures BEGIN
    INSERT INTO captures_fts (capture_id, source_id, title, summary, body, image_caption, kind, links_text)
    VALUES (
        NEW.capture_id,
        NEW.source_id,
        NEW.title,
        NEW.summary,
        NEW.body,
        COALESCE(NEW.image_caption, ''),
        NEW.kind,
        (SELECT COALESCE(group_concat(url || ' ' || title || ' ' || domain, ' '), '')
         FROM capture_links WHERE capture_id = NEW.capture_id)
    );
END;

CREATE TRIGGER captures_fts_after_update AFTER UPDATE ON captures BEGIN
    DELETE FROM captures_fts WHERE capture_id = OLD.capture_id;
    INSERT INTO captures_fts (capture_id, source_id, title, summary, body, image_caption, kind, links_text)
    VALUES (
        NEW.capture_id,
        NEW.source_id,
        NEW.title,
        NEW.summary,
        NEW.body,
        COALESCE(NEW.image_caption, ''),
        NEW.kind,
        (SELECT COALESCE(group_concat(url || ' ' || title || ' ' || domain, ' '), '')
         FROM capture_links WHERE capture_id = NEW.capture_id)
    );
END;

CREATE TRIGGER captures_fts_after_delete AFTER DELETE ON captures BEGIN
    DELETE FROM captures_fts WHERE capture_id = OLD.capture_id;
END;

CREATE TRIGGER captures_fts_after_link_insert AFTER INSERT ON capture_links BEGIN
    DELETE FROM captures_fts WHERE capture_id = NEW.capture_id;
    INSERT INTO captures_fts (capture_id, source_id, title, summary, body, image_caption, kind, links_text)
    SELECT
        NEW.capture_id,
        c.source_id,
        c.title,
        c.summary,
        c.body,
        COALESCE(c.image_caption, ''),
        c.kind,
        (SELECT COALESCE(group_concat(l.url || ' ' || l.title || ' ' || l.domain, ' '), '')
         FROM capture_links l WHERE l.capture_id = NEW.capture_id)
    FROM captures c WHERE c.capture_id = NEW.capture_id;
END;

CREATE TRIGGER captures_fts_after_link_delete AFTER DELETE ON capture_links BEGIN
    DELETE FROM captures_fts WHERE capture_id = OLD.capture_id;
    INSERT INTO captures_fts (capture_id, source_id, title, summary, body, image_caption, kind, links_text)
    SELECT
        OLD.capture_id,
        c.source_id,
        c.title,
        c.summary,
        c.body,
        COALESCE(c.image_caption, ''),
        c.kind,
        (SELECT COALESCE(group_concat(l.url || ' ' || l.title || ' ' || l.domain, ' '), '')
         FROM capture_links l WHERE l.capture_id = OLD.capture_id)
    FROM captures c WHERE c.capture_id = OLD.capture_id;
END;

CREATE TRIGGER captures_fts_after_link_update AFTER UPDATE ON capture_links BEGIN
    DELETE FROM captures_fts WHERE capture_id = OLD.capture_id;
    INSERT INTO captures_fts (capture_id, source_id, title, summary, body, image_caption, kind, links_text)
    SELECT
        NEW.capture_id,
        c.source_id,
        c.title,
        c.summary,
        c.body,
        COALESCE(c.image_caption, ''),
        c.kind,
        (SELECT COALESCE(group_concat(l.url || ' ' || l.title || ' ' || l.domain, ' '), '')
         FROM capture_links l WHERE l.capture_id = NEW.capture_id)
    FROM captures c WHERE c.capture_id = NEW.capture_id;
END;

-- tasks_fts sync triggers -----------------------------------------------------

CREATE TRIGGER tasks_fts_after_insert AFTER INSERT ON tasks BEGIN
    INSERT INTO tasks_fts (title, due_label, task_id, source_id)
    VALUES (NEW.title, NEW.due_label, NEW.task_id, NEW.source_id);
END;

CREATE TRIGGER tasks_fts_after_update AFTER UPDATE ON tasks BEGIN
    DELETE FROM tasks_fts WHERE task_id = OLD.task_id;
    INSERT INTO tasks_fts (title, due_label, task_id, source_id)
    VALUES (NEW.title, NEW.due_label, NEW.task_id, NEW.source_id);
END;

CREATE TRIGGER tasks_fts_after_delete AFTER DELETE ON tasks BEGIN
    DELETE FROM tasks_fts WHERE task_id = OLD.task_id;
END;
