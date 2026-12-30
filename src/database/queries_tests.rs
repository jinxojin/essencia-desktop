//! Unit tests for `queries.rs` — extracted verbatim
//! (Tier 3 split; `use super::*` resolves against the parent module).

use super::*;
use crate::database::{
    LOCAL_SOURCE_ID, SYNC_STATE_DELETED, SYNC_STATE_LOCAL_ONLY, SYNC_STATE_SYNCED,
};
use crate::test_support::{cleanup_db_files, unique_temp_path};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;

async fn mem_db() -> Database {
    Database::connect_in_memory().await.expect("in-memory db")
}

async fn fts_row_count(db: &Database, table: &str, entity_id: &str) -> i64 {
    let id_column = if table == "captures_fts" {
        "capture_id"
    } else {
        "task_id"
    };
    sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM {table} WHERE {id_column} = ?"
    )))
    .bind(entity_id)
    .fetch_one(db.pool())
    .await
    .expect("fts row count")
}

#[tokio::test]
async fn migrations_create_expected_schema_and_seed_local_source() {
    let db = mem_db().await;
    let names = sqlx::query_scalar::<_, String>(
        "SELECT name FROM sqlite_master WHERE type IN ('table', 'index', 'trigger')",
    )
    .fetch_all(db.pool())
    .await
    .expect("sqlite_master");
    for required in [
        "workspace_sources",
        "captures",
        "capture_links",
        "capture_relations",
        "capture_tags",
        "tasks",
        "events",
        "collections",
        "collection_captures",
        "settings",
        "captures_fts",
        "tasks_fts",
        "idx_captures_remote",
        "idx_capture_tags_tag",
        "idx_captures_deleted_at",
        "idx_tasks_remote",
        "idx_events_remote",
        "idx_collections_remote",
        // Migration 0009 (ADR-0109 Phase 1) replaced the old six
        // captures_fts_after_* triggers with this single hard-delete cleanup.
        "captures_fts_after_delete",
        "capture_embeddings",
        "tasks_fts_after_insert",
        "tasks_fts_after_update",
        "tasks_fts_after_delete",
    ] {
        assert!(names.iter().any(|n| n == required), "missing: {required}");
    }
    let sources = db.list_workspace_sources().await.expect("sources");
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].source_id, LOCAL_SOURCE_ID);
    assert_eq!(sources[0].kind, "local");
    assert_eq!(
        db.active_workspace_source()
            .await
            .expect("active")
            .map(|s| s.source_id),
        Some(LOCAL_SOURCE_ID.to_owned())
    );
}

#[tokio::test]
async fn capture_roundtrip_preserves_mcp_metadata_and_relations() {
    let db = mem_db().await;
    let mut other = NewCapture::new("cap-b", LOCAL_SOURCE_ID, "web", "Second");
    other.body = "related body".to_owned();
    db.insert_capture(&other).await.expect("insert cap-b");

    let new = NewCapture {
        summary: "a summary".to_owned(),
        body: "a body".to_owned(),
        audio_duration: Some("0:42".to_owned()),
        image_caption: Some("caption".to_owned()),
        image_asset: Some("asset-1".to_owned()),
        created_label: "today".to_owned(),
        remote_id: Some("remote-42".to_owned()),
        sync_state: SYNC_STATE_SYNCED.to_owned(),
        remote_updated_at: Some("2026-12-06 10:00:00".to_owned()),
        raw_payload_json: Some(r#"{"remote":"payload"}"#.to_owned()),
        links: vec![
            NewLink {
                url: "https://example.com/a".to_owned(),
                title: "Alpha".to_owned(),
                domain: "example.com".to_owned(),
            },
            NewLink::new("https://example.com/b"),
        ],
        related_ids: vec!["cap-b".to_owned()],
        tags: vec![
            "#Design".to_owned(),
            " studio ".to_owned(),
            "design".to_owned(),
            "".to_owned(),
        ],
        ..NewCapture::new("cap-a", LOCAL_SOURCE_ID, "note", "First note")
    };
    db.insert_capture(&new).await.expect("insert cap-a");

    let got = db
        .get_capture(LOCAL_SOURCE_ID, "cap-a")
        .await
        .expect("get")
        .expect("present");
    assert_eq!(got.title, "First note");
    assert_eq!(got.sync_state, SYNC_STATE_SYNCED);
    assert_eq!(got.remote_id.as_deref(), Some("remote-42"));
    assert_eq!(
        got.remote_updated_at.as_deref(),
        Some("2026-12-06 10:00:00")
    );
    assert_eq!(
        got.raw_payload_json.as_deref(),
        Some(r#"{"remote":"payload"}"#)
    );
    assert_eq!(got.audio_duration.as_deref(), Some("0:42"));
    assert_eq!(got.image_caption.as_deref(), Some("caption"));
    assert_eq!(got.image_asset.as_deref(), Some("asset-1"));
    assert_eq!(got.links.len(), 2);
    assert_eq!(got.tags, vec!["design".to_owned(), "studio".to_owned()]);
    assert_eq!(got.links[0].domain, "example.com");
    assert_eq!(got.related_ids, vec!["cap-b".to_owned()]);

    assert_eq!(
        db.list_captures(LOCAL_SOURCE_ID).await.expect("list").len(),
        2
    );
    assert_eq!(db.list_captures("mcp:ghost").await.expect("list").len(), 0);

    db.set_capture_sync_meta(
        LOCAL_SOURCE_ID,
        "cap-a",
        SYNC_STATE_DELETED,
        None,
        Some("2026-12-07 09:00:00"),
        None,
    )
    .await
    .expect("sync meta");
    let got = db
        .get_capture(LOCAL_SOURCE_ID, "cap-a")
        .await
        .expect("get")
        .expect("present");
    assert_eq!(got.sync_state, SYNC_STATE_DELETED);
    assert_eq!(got.remote_id, None);
    assert_eq!(got.raw_payload_json, None);
}

#[tokio::test]
async fn capture_crud_is_strictly_scoped_by_source_id() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("p1", "MCP one"))
        .await
        .expect("mcp source");
    let mcp_source = "mcp:p1";

    let mut local = NewCapture::new("cap-shared", LOCAL_SOURCE_ID, "note", "local twin");
    local.remote_id = Some("r-1".to_owned());
    db.insert_capture(&local).await.expect("local capture");
    let mut remote = NewCapture::new("cap-mcp", mcp_source, "voice", "remote twin");
    remote.remote_id = Some("r-1".to_owned());
    db.insert_capture(&remote).await.expect("mcp capture");

    assert!(
        db.get_capture(LOCAL_SOURCE_ID, "cap-mcp")
            .await
            .expect("cross")
            .is_none()
    );
    assert!(
        db.get_capture(mcp_source, "cap-shared")
            .await
            .expect("cross")
            .is_none()
    );
    assert_eq!(
        db.list_captures(LOCAL_SOURCE_ID).await.expect("list").len(),
        1
    );
    assert_eq!(db.list_captures(mcp_source).await.expect("list").len(), 1);

    // Same remote_id in a different source is fine (partial unique index).
    assert!(
        db.list_captures(mcp_source).await.expect("list")[0]
            .remote_id
            .is_some()
    );

    // Updates/deletes do not touch other sources.
    assert!(
        !db.update_capture(mcp_source, "cap-shared", "x", "y", "z")
            .await
            .expect("upd")
    );
    assert!(
        !db.delete_capture(mcp_source, "cap-shared")
            .await
            .expect("del")
    );
    assert!(
        db.delete_capture(LOCAL_SOURCE_ID, "cap-shared")
            .await
            .expect("del")
    );
    assert_eq!(
        db.list_captures(LOCAL_SOURCE_ID).await.expect("list").len(),
        0
    );
    assert_eq!(db.list_captures(mcp_source).await.expect("list").len(), 1);
}

#[tokio::test]
async fn duplicate_remote_id_rejected_within_source_but_allowed_across() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("p1", "MCP one"))
        .await
        .expect("mcp source");
    let mut a = NewCapture::new("cap-a", LOCAL_SOURCE_ID, "note", "A");
    a.remote_id = Some("dup-1".to_owned());
    db.insert_capture(&a).await.expect("first");

    let mut b = NewCapture::new("cap-b", LOCAL_SOURCE_ID, "note", "B");
    b.remote_id = Some("dup-1".to_owned());
    let err = db.insert_capture(&b).await.expect_err("dup remote_id");
    assert!(
        err.is_constraint_violation(),
        "expected constraint error: {err}"
    );

    let mut c = NewCapture::new("cap-c", "mcp:p1", "note", "C");
    c.remote_id = Some("dup-1".to_owned());
    db.insert_capture(&c).await.expect("cross-source dup ok");
}

#[tokio::test]
async fn transactional_fts_maintenance_keeps_captures_fts_in_sync_throughout_lifecycle() {
    let db = mem_db().await;
    let mut capture = NewCapture::new("cap-live", LOCAL_SOURCE_ID, "note", "kaleidoscope alpha");
    capture.links = vec![NewLink {
        url: "https://github.com/essencia".to_owned(),
        title: "repo".to_owned(),
        domain: "github.com".to_owned(),
    }];
    db.insert_capture(&capture).await.expect("insert");

    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "kaleidoscope", 10)
            .await
            .expect("search fts"),
        vec!["cap-live"]
    );
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-live").await, 1);

    // Links feed the indexed links column: searchable via sanitized words.
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "github", 10)
            .await
            .expect("links search")
            .len(),
        1
    );
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "essencia", 10)
            .await
            .expect("link title search")
            .len(),
        1
    );

    // Update re-indexes: old title word gone, new one found, no stale rows.
    db.update_capture(
        LOCAL_SOURCE_ID,
        "cap-live",
        "heliotrope beta",
        "sum",
        "body",
    )
    .await
    .expect("update");
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "kaleidoscope", 10)
            .await
            .expect("old gone")
            .is_empty()
    );
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "heliotrope", 10)
            .await
            .expect("new")
            .len(),
        1
    );
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-live").await, 1);

    // Link-set rewrite through the store write path rebuilds the indexed
    // links column (migration 0009: ordinary writes are Rust-owned, the old
    // capture_links triggers are gone).
    let rewritten = NewCapture::new("cap-live", LOCAL_SOURCE_ID, "note", "heliotrope beta");
    let mut tx = db.pool().begin().await.expect("begin");
    db.update_capture_full_tx(&mut tx, &rewritten)
        .await
        .expect("rewrite links");
    tx.commit().await.expect("commit");
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "github", 10)
            .await
            .expect("link gone")
            .is_empty()
    );
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-live").await, 1);

    // Delete clears the FTS row entirely.
    db.delete_capture(LOCAL_SOURCE_ID, "cap-live")
        .await
        .expect("delete");
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-live").await, 0);
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "heliotrope", 10)
            .await
            .expect("gone")
            .is_empty()
    );
}

#[tokio::test]
async fn capture_search_prefix_bm25_ranking_and_source_scope() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("p9", "MCP nine"))
        .await
        .expect("mcp source");
    let mut strong = NewCapture::new(
        "cap-strong",
        LOCAL_SOURCE_ID,
        "note",
        "zephyrine zephyrine zephyrine",
    );
    strong.body = "short".to_owned();
    let mut weak = NewCapture::new(
        "cap-weak",
        LOCAL_SOURCE_ID,
        "note",
        "a long unrelated body here",
    );
    weak.body = "this document mentions zephyrine exactly once in prose".to_owned();
    let mut mcp = NewCapture::new("cap-mcp", "mcp:p9", "note", "zephyrine from remote");
    mcp.body = "remote".to_owned();
    db.insert_capture(&strong).await.expect("strong");
    db.insert_capture(&weak).await.expect("weak");
    db.insert_capture(&mcp).await.expect("mcp");

    // Prefix matching: one shared prefix matches all local captures.
    let zeph = db
        .search_capture_ids(LOCAL_SOURCE_ID, "zephyri", 10)
        .await
        .expect("prefix");
    assert_eq!(zeph.len(), 2);
    assert_eq!(zeph[0], "cap-strong", "bm25 ranks dense title first");

    // Strict source scoping.
    let remote_only = db
        .search_capture_ids("mcp:p9", "zephyrine", 10)
        .await
        .expect("mcp scope");
    assert_eq!(remote_only, vec!["cap-mcp"]);
    assert!(
        db.search_capture_ids("mcp:none", "zephyrine", 10)
            .await
            .expect("no source")
            .is_empty()
    );

    // Empty / unsanitable queries return no ids without SQL errors.
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "", 10)
            .await
            .expect("empty")
            .is_empty()
    );
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "\"\"!!", 10)
            .await
            .expect("punct")
            .is_empty()
    );
    // Hostile operator-ish input executes cleanly.
    db.search_capture_ids(LOCAL_SOURCE_ID, "NOT \"zephyrine\" NEAR (x, 2) OR *", 10)
        .await
        .expect("sanitized operators must not error");
}

#[tokio::test]
async fn task_roundtrip_update_delete_and_fts_sync() {
    let db = mem_db().await;
    db.insert_capture(&NewCapture::new(
        "cap-x",
        LOCAL_SOURCE_ID,
        "note",
        "Task's capture",
    ))
    .await
    .expect("FK target capture");
    db.insert_task(&NewTask {
        due_label: "tomorrow".to_owned(),
        capture_id: Some("cap-x".to_owned()),
        remote_id: Some("tr-1".to_owned()),
        raw_payload_json: Some("{} ".to_owned()),
        ..NewTask::new("task-a", LOCAL_SOURCE_ID, "quixotic deliverable")
    })
    .await
    .expect("insert task");
    let got = db
        .get_task(LOCAL_SOURCE_ID, "task-a")
        .await
        .expect("get")
        .expect("present");
    assert_eq!(got.status, "upcoming");
    assert_eq!(got.capture_id.as_deref(), Some("cap-x"));
    assert_eq!(got.remote_id.as_deref(), Some("tr-1"));
    assert_eq!(got.sync_state, SYNC_STATE_LOCAL_ONLY);
    assert_eq!(
        db.search_task_ids(LOCAL_SOURCE_ID, "quixotic", 10)
            .await
            .expect("fts")
            .len(),
        1
    );

    db.set_task_status(LOCAL_SOURCE_ID, "task-a", "completed")
        .await
        .expect("status");
    assert_eq!(
        db.list_tasks(LOCAL_SOURCE_ID, Some("completed"))
            .await
            .expect("filter")
            .len(),
        1
    );
    assert!(
        db.list_tasks(LOCAL_SOURCE_ID, Some("overdue"))
            .await
            .expect("filter")
            .is_empty()
    );
    assert_eq!(fts_row_count(&db, "tasks_fts", "task-a").await, 1);

    db.update_task(
        LOCAL_SOURCE_ID,
        "task-a",
        "mordant deliverable",
        "next week",
        "overdue",
    )
    .await
    .expect("update");
    assert!(
        db.search_task_ids(LOCAL_SOURCE_ID, "quixotic", 10)
            .await
            .expect("old gone")
            .is_empty()
    );
    assert_eq!(
        db.search_task_ids(LOCAL_SOURCE_ID, "mordant", 10)
            .await
            .expect("new")
            .len(),
        1
    );

    db.delete_task(LOCAL_SOURCE_ID, "task-a")
        .await
        .expect("delete");
    assert_eq!(fts_row_count(&db, "tasks_fts", "task-a").await, 0);
    assert!(
        db.search_task_ids(LOCAL_SOURCE_ID, "mordant", 10)
            .await
            .expect("gone")
            .is_empty()
    );
    assert!(
        !db.delete_task(LOCAL_SOURCE_ID, "task-a")
            .await
            .expect("second delete")
    );
}

#[tokio::test]
async fn task_search_is_source_scoped() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("p2", "MCP two"))
        .await
        .expect("mcp source");
    db.insert_task(&NewTask::new(
        "task-local",
        LOCAL_SOURCE_ID,
        "umbra planning",
    ))
    .await
    .expect("local task");
    db.insert_task(&NewTask::new("task-mcp", "mcp:p2", "umbra remote planning"))
        .await
        .expect("mcp task");
    assert_eq!(
        db.search_task_ids(LOCAL_SOURCE_ID, "umbra", 10)
            .await
            .expect("local"),
        vec!["task-local"]
    );
    assert_eq!(
        db.search_task_ids("mcp:p2", "umbra", 10)
            .await
            .expect("mcp"),
        vec!["task-mcp"]
    );
}

#[tokio::test]
async fn events_collections_and_memberships_are_source_scoped() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("p3", "MCP three"))
        .await
        .expect("mcp source");

    db.insert_event(&NewEvent {
        time_label: "10:00".to_owned(),
        location: "Aurora hall".to_owned(),
        ..NewEvent::new("ev-a", LOCAL_SOURCE_ID, "Standup")
    })
    .await
    .expect("event");
    db.insert_event(&NewEvent::new("ev-m", "mcp:p3", "Remote sync"))
        .await
        .expect("mcp event");
    let events = db.list_events(LOCAL_SOURCE_ID).await.expect("events");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].location, "Aurora hall");
    assert_eq!(db.list_events("mcp:p3").await.expect("events").len(), 1);
    assert!(
        !db.delete_event(LOCAL_SOURCE_ID, "ev-m")
            .await
            .expect("cross delete"),
        "deleting an event from another source must be a no-op"
    );
    assert!(
        db.delete_event(LOCAL_SOURCE_ID, "ev-a")
            .await
            .expect("delete")
    );
    assert!(
        db.list_events(LOCAL_SOURCE_ID)
            .await
            .expect("events 2")
            .is_empty()
    );
}

#[tokio::test]
async fn collection_memberships_enforce_source_consistency() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("p4", "MCP four"))
        .await
        .expect("mcp source");
    db.insert_capture(&NewCapture::new(
        "cap-l",
        LOCAL_SOURCE_ID,
        "note",
        "Local cap",
    ))
    .await
    .expect("local capture");
    db.insert_capture(&NewCapture::new("cap-m", "mcp:p4", "note", "Remote cap"))
        .await
        .expect("mcp capture");

    db.insert_collection(&NewCollection {
        kind: "smart".to_owned(),
        rule: Some("kind = web".to_owned()),
        capture_ids: vec!["cap-l".to_owned(), "cap-m".to_owned()],
        ..NewCollection::new("col-1", LOCAL_SOURCE_ID, "Reading pile")
    })
    .await
    .expect("collection");
    let cols = db.list_collections(LOCAL_SOURCE_ID).await.expect("cols");
    assert_eq!(cols.len(), 1);
    assert_eq!(
        cols[0].capture_ids,
        vec!["cap-l"],
        "cross-source membership skipped"
    );
    assert_eq!(cols[0].rule.as_deref(), Some("kind = web"));

    assert!(
        db.add_collection_capture(LOCAL_SOURCE_ID, "col-1", "cap-m")
            .await
            .expect("cross add")
            .eq(&false)
    );
    assert!(
        !db.add_collection_capture(LOCAL_SOURCE_ID, "col-ghost", "cap-l")
            .await
            .expect("ghost add")
    );
    assert!(
        !db.add_collection_capture(LOCAL_SOURCE_ID, "col-1", "cap-l")
            .await
            .expect("dup add"),
        "duplicate membership is ignored idempotently"
    );

    db.update_collection(LOCAL_SOURCE_ID, "col-1", "Renamed", "manual", None)
        .await
        .expect("update");
    let cols = db.list_collections(LOCAL_SOURCE_ID).await.expect("cols 2");
    assert_eq!(cols[0].name, "Renamed");
    assert_eq!(cols[0].rule, None);

    assert!(
        db.remove_collection_capture(LOCAL_SOURCE_ID, "col-1", "cap-l")
            .await
            .expect("remove")
    );
    let cols = db.list_collections(LOCAL_SOURCE_ID).await.expect("cols 3");
    assert!(cols[0].capture_ids.is_empty());

    // Deleting a capture cascades its membership away.
    db.add_collection_capture(LOCAL_SOURCE_ID, "col-1", "cap-l")
        .await
        .expect("re-add");
    db.delete_capture(LOCAL_SOURCE_ID, "cap-l")
        .await
        .expect("del capture");
    let cols = db.list_collections(LOCAL_SOURCE_ID).await.expect("cols 4");
    assert!(cols[0].capture_ids.is_empty());

    assert!(
        db.delete_collection(LOCAL_SOURCE_ID, "col-1")
            .await
            .expect("del col")
    );
    assert!(
        db.list_collections(LOCAL_SOURCE_ID)
            .await
            .expect("cols 5")
            .is_empty()
    );
}

#[tokio::test]
async fn settings_roundtrip_upserts_and_deletes() {
    let db = mem_db().await;
    db.set_setting("theme", "dark").await.expect("set");
    db.set_setting("theme", "light").await.expect("upsert");
    assert_eq!(
        db.get_setting("theme").await.expect("get").as_deref(),
        Some("light")
    );
    assert_eq!(db.get_setting("missing").await.expect("get"), None);
    assert_eq!(
        db.list_settings().await.expect("list"),
        vec![("theme".to_owned(), "light".to_owned())]
    );
    assert!(db.delete_setting("theme").await.expect("del"));
    assert!(!db.delete_setting("theme").await.expect("second del"));
}

#[tokio::test]
async fn clear_source_data_keeps_other_sources_sources_and_settings() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("p5", "MCP five"))
        .await
        .expect("mcp source");
    let mcp = "mcp:p5";
    db.insert_capture(&NewCapture::new(
        "cap-l",
        LOCAL_SOURCE_ID,
        "note",
        "Local one",
    ))
    .await
    .expect("cap l");
    db.insert_capture(&NewCapture::new("cap-m", mcp, "note", "Remote one"))
        .await
        .expect("cap m");
    db.insert_task(&NewTask::new("task-l", LOCAL_SOURCE_ID, "Local task"))
        .await
        .expect("task l");
    db.insert_event(&NewEvent::new("ev-l", LOCAL_SOURCE_ID, "Local event"))
        .await
        .expect("event l");
    db.insert_collection(&NewCollection {
        capture_ids: vec!["cap-l".to_owned()],
        ..NewCollection::new("col-l", LOCAL_SOURCE_ID, "Local col")
    })
    .await
    .expect("col l");
    db.set_setting("theme", "dark").await.expect("setting");

    db.clear_source_data(LOCAL_SOURCE_ID).await.expect("clear");

    assert!(
        db.list_captures(LOCAL_SOURCE_ID)
            .await
            .expect("c")
            .is_empty()
    );
    assert!(
        db.list_tasks(LOCAL_SOURCE_ID, None)
            .await
            .expect("t")
            .is_empty()
    );
    assert!(db.list_events(LOCAL_SOURCE_ID).await.expect("e").is_empty());
    assert!(
        db.list_collections(LOCAL_SOURCE_ID)
            .await
            .expect("col")
            .is_empty()
    );
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "Local", 10)
            .await
            .expect("fts cleared")
            .is_empty()
    );
    // Other source untouched; sources and settings survive.
    assert_eq!(db.list_captures(mcp).await.expect("mcp caps").len(), 1);
    assert_eq!(db.list_workspace_sources().await.expect("sources").len(), 2);
    assert_eq!(
        db.get_setting("theme").await.expect("setting").as_deref(),
        Some("dark")
    );
}

#[tokio::test]
async fn restart_persistence_wal_and_busy_timeout() {
    let path = unique_temp_path("restart");
    let nested = path.parent().expect("parent").join("restart-nested");
    let nested_db = nested.join("space.db");
    let db = Database::connect_file(&nested_db)
        .await
        .expect("connect file");
    let journal = sqlx::query_scalar::<_, String>("PRAGMA journal_mode")
        .fetch_one(db.pool())
        .await
        .expect("journal mode");
    assert_eq!(journal.to_lowercase(), "wal");
    let busy = sqlx::query_scalar::<_, i64>("PRAGMA busy_timeout")
        .fetch_one(db.pool())
        .await
        .expect("busy timeout");
    assert_eq!(busy, 5000);

    db.insert_capture(&NewCapture {
        body: "durable content".to_owned(),
        ..NewCapture::new("cap-durable", LOCAL_SOURCE_ID, "note", "Durable note")
    })
    .await
    .expect("insert");
    db.set_setting("last_view", "library")
        .await
        .expect("setting");
    db.close().await;

    // Parent-dir creation happened implicitly; reopen the same file.
    let db2 = Database::connect_file(&nested_db).await.expect("reopen");
    let caps = db2.list_captures(LOCAL_SOURCE_ID).await.expect("list");
    assert_eq!(caps.len(), 1);
    assert_eq!(caps[0].title, "Durable note");
    assert_eq!(caps[0].body, "durable content");
    assert_eq!(
        db2.get_setting("last_view")
            .await
            .expect("setting")
            .as_deref(),
        Some("library")
    );
    assert_eq!(
        db2.search_capture_ids(LOCAL_SOURCE_ID, "durabl", 10)
            .await
            .expect("fts reopen")
            .len(),
        1
    );
    db2.close().await;

    cleanup_db_files(&nested_db);
    let _ = std::fs::remove_dir(nested);
    let _ = path;
}

#[tokio::test]
async fn fts_field_parity_covers_image_caption_body_and_due_label() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("p7", "MCP seven"))
        .await
        .expect("mcp source");
    let mcp = "mcp:p7";

    // image_caption is searchable, scoped by source.
    db.insert_capture(&NewCapture {
        image_caption: Some("lathyrus macro plant".to_owned()),
        ..NewCapture::new("cap-shot", LOCAL_SOURCE_ID, "screenshot", "Desk sketch")
    })
    .await
    .expect("local shot");
    db.insert_capture(&NewCapture {
        image_caption: Some("lathyrus remote macro".to_owned()),
        ..NewCapture::new("cap-mcp-shot", mcp, "screenshot", "Remote sketch")
    })
    .await
    .expect("mcp shot");
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "lathyrus", 10)
            .await
            .expect("caption")
            .len(),
        1
    );
    assert_eq!(
        db.search_capture_ids(mcp, "lathyrus", 10)
            .await
            .expect("caption mcp")
            .len(),
        1
    );

    // Body words are searchable and source-scoped (migration 0009 dropped
    // the old indexed `kind` column from captures_fts).
    db.insert_capture(&NewCapture {
        audio_duration: Some("1:30".to_owned()),
        body: "standup voice memo".to_owned(),
        ..NewCapture::new("cap-voice", LOCAL_SOURCE_ID, "voice", "Standup memo")
    })
    .await
    .expect("voice");
    let voice_hits = db
        .search_capture_ids(LOCAL_SOURCE_ID, "voice", 10)
        .await
        .expect("body");
    assert_eq!(voice_hits, vec!["cap-voice"]);
    assert!(
        db.search_capture_ids(mcp, "voice", 10)
            .await
            .expect("body mcp")
            .is_empty()
    );

    // Capture UPDATE rebuilds the indexed text columns (row stays searchable
    // by its new title; the replaced body word leaves the index).
    db.update_capture(LOCAL_SOURCE_ID, "cap-voice", "Standup memo", "sum", "body")
        .await
        .expect("update");
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "standup", 10)
            .await
            .expect("title after update")
            .len(),
        1
    );
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "voice", 10)
            .await
            .expect("stale body word gone")
            .is_empty()
    );

    // Task due_label is searchable and re-indexed on update, scoped by source.
    db.insert_task(&NewTask {
        due_label: "tomorrow dawn".to_owned(),
        ..NewTask::new("task-due", LOCAL_SOURCE_ID, "Ship release")
    })
    .await
    .expect("local task");
    db.insert_task(&NewTask {
        due_label: "tomorrow dawn".to_owned(),
        ..NewTask::new("task-mcp-due", mcp, "Remote ship")
    })
    .await
    .expect("mcp task");
    assert_eq!(
        db.search_task_ids(LOCAL_SOURCE_ID, "tomorrow", 10)
            .await
            .expect("due")
            .len(),
        1
    );
    assert_eq!(
        db.search_task_ids(mcp, "tomorrow", 10)
            .await
            .expect("due mcp")
            .len(),
        1
    );
    db.update_task(
        LOCAL_SOURCE_ID,
        "task-due",
        "Ship release",
        "next friday",
        "overdue",
    )
    .await
    .expect("update due");
    assert!(
        db.search_task_ids(LOCAL_SOURCE_ID, "tomorrow", 10)
            .await
            .expect("due gone")
            .is_empty(),
        "old due_label must not linger in tasks_fts"
    );
    assert_eq!(
        db.search_task_ids(LOCAL_SOURCE_ID, "friday", 10)
            .await
            .expect("new due")
            .len(),
        1
    );
    assert_eq!(
        db.search_task_ids(mcp, "tomorrow", 10)
            .await
            .expect("mcp due intact")
            .len(),
        1,
        "other source's tasks_fts row is untouched"
    );
}

async fn bare_memory_pool() -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::from_str("sqlite::memory:")
                .expect("sqlite options")
                .in_memory(true)
                .foreign_keys(true),
        )
        .await
        .expect("bare in-memory pool")
}

async fn migration_versions(pool: &SqlitePool) -> Vec<i64> {
    sqlx::query_scalar::<_, i64>("SELECT version FROM _sqlx_migrations ORDER BY version")
        .fetch_all(pool)
        .await
        .expect("migration versions")
}

#[tokio::test]
async fn capture_media_and_ai_fields_round_trip() {
    let db = mem_db().await;
    let mut capture = NewCapture::new("cap-media", LOCAL_SOURCE_ID, "voice", "Standup memo");
    assert_eq!(capture.ai_status, AI_STATUS_IDLE);
    assert!(!capture.ai_discarded_image);
    capture.audio_path = Some("/data/media/standup.wav".to_owned());
    capture.transcript = Some("discussed the roadmap".to_owned());
    capture.ai_status = "transcribed".to_owned();
    capture.ai_discarded_image = true;
    db.insert_capture(&capture)
        .await
        .expect("insert media capture");

    let loaded = db
        .get_capture(LOCAL_SOURCE_ID, "cap-media")
        .await
        .expect("get")
        .expect("present");
    assert_eq!(
        loaded.audio_path.as_deref(),
        Some("/data/media/standup.wav")
    );
    assert_eq!(loaded.transcript.as_deref(), Some("discussed the roadmap"));
    assert_eq!(loaded.ai_status, "transcribed");
    assert!(loaded.ai_discarded_image);

    // The transactional full-update path persists media/AI changes too.
    let mut edited = capture.clone();
    edited.audio_path = None;
    edited.ai_status = "done".to_owned();
    edited.ai_discarded_image = false;
    let mut tx = db.pool().begin().await.expect("tx");
    assert!(
        db.update_capture_full_tx(&mut tx, &edited)
            .await
            .expect("update")
    );
    tx.commit().await.expect("commit");

    let after = db
        .get_capture(LOCAL_SOURCE_ID, "cap-media")
        .await
        .expect("get after update")
        .expect("present after update");
    assert_eq!(after.audio_path, None);
    assert_eq!(after.transcript.as_deref(), Some("discussed the roadmap"));
    assert_eq!(after.ai_status, "done");
    assert!(!after.ai_discarded_image);
}

#[tokio::test]
async fn migration_0007_drops_seeded_smart_collections_only() {
    let pool = bare_memory_pool().await;
    let prior = sqlx::migrate::Migrator::with_migrations(vec![
        sqlx::migrate::Migration::new(
            1,
            std::borrow::Cow::Borrowed("0001_initial"),
            sqlx::migrate::MigrationType::Simple,
            crate::database::MIGRATION_0001_SQL.clone(),
            false,
        ),
        sqlx::migrate::Migration::new(
            2,
            std::borrow::Cow::Borrowed("0002_timestamps"),
            sqlx::migrate::MigrationType::Simple,
            crate::database::MIGRATION_0002_SQL.clone(),
            false,
        ),
        sqlx::migrate::Migration::new(
            3,
            std::borrow::Cow::Borrowed("0003_capture_media_and_ai"),
            sqlx::migrate::MigrationType::Simple,
            crate::database::MIGRATION_0003_SQL.clone(),
            false,
        ),
        sqlx::migrate::Migration::new(
            4,
            std::borrow::Cow::Borrowed("0004_capture_tags"),
            sqlx::migrate::MigrationType::Simple,
            crate::database::MIGRATION_0004_SQL.clone(),
            false,
        ),
        sqlx::migrate::Migration::new(
            5,
            std::borrow::Cow::Borrowed("0005_drop_seeded_demo_events"),
            sqlx::migrate::MigrationType::Simple,
            crate::database::MIGRATION_0005_SQL.clone(),
            false,
        ),
        sqlx::migrate::Migration::new(
            6,
            std::borrow::Cow::Borrowed("0006_capture_trash"),
            sqlx::migrate::MigrationType::Simple,
            crate::database::MIGRATION_0006_SQL.clone(),
            false,
        ),
    ]);
    prior.run(&pool).await.expect("migrations 0001..0006");
    assert_eq!(migration_versions(&pool).await, vec![1, 2, 3, 4, 5, 6]);

    sqlx::query(
        "INSERT INTO captures (capture_id, source_id, kind, title, summary, body, \
             created_label, sync_state) VALUES ('cap-seed', 'local', 'note', 'Seeded note', \
             '', '', 'today', 'local_only')",
    )
    .execute(&pool)
    .await
    .expect("legacy capture");
    for (id, name) in [
        ("col-smart-1", "Sample auto: linked captures"),
        ("col-smart-2", "Sample auto: picture captures"),
    ] {
        sqlx::query(
            "INSERT INTO collections (collection_id, source_id, name, kind, rule) \
                 VALUES (?, 'local', ?, 'smart', 'sample rule')",
        )
        .bind(id)
        .bind(name)
        .execute(&pool)
        .await
        .expect("seeded smart collection");
        sqlx::query(
            "INSERT INTO collection_captures (collection_id, capture_id) \
                 VALUES (?, 'cap-seed')",
        )
        .bind(id)
        .execute(&pool)
        .await
        .expect("seeded membership");
    }
    sqlx::query(
        "INSERT INTO collections (collection_id, source_id, name, kind) \
             VALUES ('col-user-1', 'local', 'My reading pile', 'manual')",
    )
    .execute(&pool)
    .await
    .expect("user collection");
    sqlx::query(
        "INSERT INTO collection_captures (collection_id, capture_id) \
             VALUES ('col-user-1', 'cap-seed')",
    )
    .execute(&pool)
    .await
    .expect("user membership");

    crate::database::embedded_migrations()
        .run(&pool)
        .await
        .expect("0007 upgrades a database that already ran 0006");
    assert_eq!(
        migration_versions(&pool).await,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    );

    let survivors = sqlx::query_scalar::<_, String>(
        "SELECT collection_id FROM collections ORDER BY collection_id",
    )
    .fetch_all(&pool)
    .await
    .expect("surviving collections");
    assert_eq!(survivors, vec!["col-user-1".to_owned()]);
    let memberships = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM collection_captures")
        .fetch_one(&pool)
        .await
        .expect("membership count");
    assert_eq!(
        memberships, 1,
        "seeded memberships leave via FK cascade, user membership survives"
    );
}

#[tokio::test]
async fn migration_0002_applies_on_fresh_database() {
    let db = mem_db().await;
    assert_eq!(
        migration_versions(db.pool()).await,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    );
    for (table, column) in [
        ("captures", "created_at"),
        ("tasks", "due_at"),
        ("captures", "audio_path"),
        ("captures", "transcript"),
        ("captures", "ai_status"),
        ("captures", "ai_discarded_image"),
        ("captures", "deleted_at"),
    ] {
        let cols = sqlx::query_scalar::<_, String>("SELECT name FROM pragma_table_info(?)")
            .bind(table)
            .fetch_all(db.pool())
            .await
            .expect("table columns");
        assert!(cols.iter().any(|c| c == column), "{table}.{column} missing");
    }
    let indexes = sqlx::query_scalar::<_, String>(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_tasks_source_due'",
    )
    .fetch_all(db.pool())
    .await
    .expect("due index");
    assert_eq!(indexes, vec!["idx_tasks_source_due".to_owned()]);
    let media_indexes = sqlx::query_scalar::<_, String>(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_captures_created_at'",
    )
    .fetch_all(db.pool())
    .await
    .expect("created_at index");
    assert_eq!(media_indexes, vec!["idx_captures_created_at".to_owned()]);
}

#[tokio::test]
async fn migration_0002_upgrades_a_database_that_only_ran_0001() {
    let pool = bare_memory_pool().await;
    let m1_only = sqlx::migrate::Migrator::with_migrations(vec![sqlx::migrate::Migration::new(
        1,
        std::borrow::Cow::Borrowed("0001_initial"),
        sqlx::migrate::MigrationType::Simple,
        crate::database::MIGRATION_0001_SQL.clone(),
        false,
    )]);
    m1_only.run(&pool).await.expect("migration 0001 only");
    assert_eq!(migration_versions(&pool).await, vec![1]);

    sqlx::query(
        "INSERT INTO captures (capture_id, source_id, kind, title, summary, body, \
             created_label, sync_state) VALUES ('cap-old', 'local', 'note', 'Legacy note', \
             '', '', 'yesterday', 'local_only')",
    )
    .execute(&pool)
    .await
    .expect("legacy capture");
    sqlx::query(
        "INSERT INTO tasks (task_id, source_id, title, due_label, status, sync_state) \
             VALUES ('task-old', 'local', 'Legacy task', 'soon', 'upcoming', 'local_only')",
    )
    .execute(&pool)
    .await
    .expect("legacy task");

    crate::database::embedded_migrations()
        .run(&pool)
        .await
        .expect("0002 upgrades an already-migrated 0001 database");
    assert_eq!(
        migration_versions(&pool).await,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    );

    let db = crate::database::Database {
        pool: pool.clone(),
        path: None,
    };
    let legacy = db
        .get_capture("local", "cap-old")
        .await
        .expect("legacy get")
        .expect("legacy present");
    assert_eq!(legacy.title, "Legacy note");
    assert_eq!(legacy.created_at, None);
    // Migration 0003 backfills the AI defaults and leaves media NULL.
    assert_eq!(legacy.audio_path, None);
    assert_eq!(legacy.transcript, None);
    assert_eq!(legacy.ai_status, crate::database::AI_STATUS_IDLE);
    assert!(!legacy.ai_discarded_image);
    assert!(
        db.set_capture_created_at("local", "cap-old", Some("2026-12-07T08:00:00"))
            .await
            .expect("backfill created_at")
    );

    let legacy_task = db
        .get_task("local", "task-old")
        .await
        .expect("legacy task get")
        .expect("legacy task present");
    assert_eq!(legacy_task.title, "Legacy task");
    assert_eq!(legacy_task.due_at, None);
    assert!(
        db.set_task_due_at("local", "task-old", Some("2026-12-09T18:00:00"))
            .await
            .expect("backfill due_at")
    );

    let cap = db
        .get_capture("local", "cap-old")
        .await
        .expect("reload cap")
        .expect("present");
    assert_eq!(cap.created_at.as_deref(), Some("2026-12-07T08:00:00"));
    let task = db
        .get_task("local", "task-old")
        .await
        .expect("reload task")
        .expect("present");
    assert_eq!(task.due_at.as_deref(), Some("2026-12-09T18:00:00"));
    assert_eq!(db.list_captures("local").await.expect("list").len(), 1);
    assert_eq!(db.list_tasks("local", None).await.expect("list").len(), 1);
}

#[tokio::test]
async fn capture_created_at_and_task_due_at_roundtrip_and_survive_updates() {
    let db = mem_db().await;

    let mut capture = NewCapture::new("cap-ts", LOCAL_SOURCE_ID, "note", "Timestamped");
    assert_eq!(capture.created_at, None, "builder defaults to None");
    capture.created_at = Some("2026-12-07T09:15:00".to_owned());
    db.insert_capture(&capture).await.expect("insert capture");
    let got = db
        .get_capture(LOCAL_SOURCE_ID, "cap-ts")
        .await
        .expect("get capture")
        .expect("present");
    assert_eq!(got.created_at.as_deref(), Some("2026-12-07T09:15:00"));
    assert_eq!(
        db.list_captures(LOCAL_SOURCE_ID)
            .await
            .expect("list captures")[0]
            .created_at
            .as_deref(),
        Some("2026-12-07T09:15:00")
    );

    assert!(
        db.set_capture_created_at(LOCAL_SOURCE_ID, "cap-ts", Some("2026-12-07T10:30:00"))
            .await
            .expect("set created_at")
    );
    db.update_capture(LOCAL_SOURCE_ID, "cap-ts", "Renamed", "sum", "body")
        .await
        .expect("text update");
    let got = db
        .get_capture(LOCAL_SOURCE_ID, "cap-ts")
        .await
        .expect("get capture 2")
        .expect("present");
    assert_eq!(got.title, "Renamed");
    assert_eq!(got.created_at.as_deref(), Some("2026-12-07T10:30:00"));
    assert!(
        db.set_capture_created_at(LOCAL_SOURCE_ID, "cap-ts", None)
            .await
            .expect("clear created_at")
    );
    let got = db
        .get_capture(LOCAL_SOURCE_ID, "cap-ts")
        .await
        .expect("get capture 3")
        .expect("present");
    assert_eq!(got.created_at, None);

    let mut task = NewTask::new("task-ts", LOCAL_SOURCE_ID, "Due task");
    assert_eq!(task.due_at, None, "builder defaults to None");
    task.due_at = Some("2026-12-08T17:00:00".to_owned());
    db.insert_task(&task).await.expect("insert task");
    let got = db
        .get_task(LOCAL_SOURCE_ID, "task-ts")
        .await
        .expect("get task")
        .expect("present");
    assert_eq!(got.due_at.as_deref(), Some("2026-12-08T17:00:00"));
    assert_eq!(
        db.list_tasks(LOCAL_SOURCE_ID, Some("upcoming"))
            .await
            .expect("list tasks")[0]
            .due_at
            .as_deref(),
        Some("2026-12-08T17:00:00")
    );

    assert!(
        db.set_task_due_at(LOCAL_SOURCE_ID, "task-ts", Some("2026-12-10T09:00:00"))
            .await
            .expect("set due_at")
    );
    db.update_task(
        LOCAL_SOURCE_ID,
        "task-ts",
        "Renamed task",
        "next week",
        "overdue",
    )
    .await
    .expect("task update");
    let got = db
        .get_task(LOCAL_SOURCE_ID, "task-ts")
        .await
        .expect("get task 2")
        .expect("present");
    assert_eq!(got.status, "overdue");
    assert_eq!(got.due_at.as_deref(), Some("2026-12-10T09:00:00"));

    assert!(
        db.set_task_status(LOCAL_SOURCE_ID, "task-ts", "completed")
            .await
            .expect("status toggle")
    );
    let got = db
        .get_task(LOCAL_SOURCE_ID, "task-ts")
        .await
        .expect("get task 3")
        .expect("present");
    assert_eq!(
        got.due_at.as_deref(),
        Some("2026-12-10T09:00:00"),
        "status toggle must preserve due_at"
    );

    assert!(
        db.set_task_due_at(LOCAL_SOURCE_ID, "task-ts", None)
            .await
            .expect("clear due_at")
    );
    let got = db
        .get_task(LOCAL_SOURCE_ID, "task-ts")
        .await
        .expect("get task 4")
        .expect("present");
    assert_eq!(got.due_at, None);
}

#[tokio::test]
async fn placeholder_config_stays_inert() {
    assert_eq!(
        crate::database::DatabaseConfig::PLACEHOLDER.filename,
        "essencia.db"
    );
}

#[test]
fn normalize_tags_canonicalizes_dedups_and_caps() {
    let raw = vec![
        "#Design".to_owned(),
        "  STUDIO  ".to_owned(),
        "design".to_owned(),
        String::new(),
        "   ".to_owned(),
        "#UI".to_owned(),
    ];
    assert_eq!(
        normalize_tags(&raw),
        vec!["design".to_owned(), "studio".to_owned(), "ui".to_owned()],
        "trim + lowercase + strip '#' + drop empty + dedupe, first-seen order"
    );
    let many: Vec<String> = (0..20).map(|i| format!("Tag{i}")).collect();
    let capped = normalize_tags(&many);
    assert_eq!(capped.len(), MAX_CAPTURE_TAGS);
    assert_eq!(capped.first().map(String::as_str), Some("tag0"));
    assert_eq!(capped.last().map(String::as_str), Some("tag11"));
    assert!(normalize_tags(&[]).is_empty());
}

#[tokio::test]
async fn capture_tags_replace_round_trips_through_tx_helpers() {
    let db = mem_db().await;
    db.insert_capture(&NewCapture::new(
        "cap-tags",
        LOCAL_SOURCE_ID,
        "note",
        "Tagged",
    ))
    .await
    .expect("insert");

    let raw = vec![
        "#Alpha".to_owned(),
        "alpha".to_owned(),
        " BETA ".to_owned(),
        "#gamma".to_owned(),
        "".to_owned(),
    ];
    let mut tx = db.pool().begin().await.expect("tx");
    db.replace_capture_tags_tx(&mut tx, "cap-tags", &raw)
        .await
        .expect("replace tx");
    let in_tx = db
        .list_capture_tags_tx(&mut tx, "cap-tags")
        .await
        .expect("list tx");
    tx.commit().await.expect("commit");
    assert_eq!(
        in_tx,
        vec!["alpha".to_owned(), "beta".to_owned(), "gamma".to_owned()],
        "normalized, deduped, insertion-ordered"
    );

    // Replace is a full swap, not an additive merge.
    db.replace_capture_tags("cap-tags", &["delta".to_owned()])
        .await
        .expect("replace");
    let got = db
        .get_capture(LOCAL_SOURCE_ID, "cap-tags")
        .await
        .expect("get")
        .expect("present");
    assert_eq!(got.tags, vec!["delta".to_owned()]);
    assert_eq!(
        db.list_capture_tags("cap-tags").await.expect("list"),
        vec!["delta".to_owned()]
    );
}

#[tokio::test]
async fn capture_tags_cascade_when_the_capture_is_deleted() {
    let db = mem_db().await;
    db.insert_capture(&NewCapture {
        tags: vec!["keep".to_owned(), "me".to_owned()],
        ..NewCapture::new("cap-cascade", LOCAL_SOURCE_ID, "note", "Cascade")
    })
    .await
    .expect("insert");
    assert_eq!(
        db.list_capture_tags("cap-cascade")
            .await
            .expect("tags")
            .len(),
        2
    );
    assert!(
        db.delete_capture(LOCAL_SOURCE_ID, "cap-cascade")
            .await
            .expect("delete")
    );
    let left =
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM capture_tags WHERE capture_id = ?")
            .bind("cap-cascade")
            .fetch_one(db.pool())
            .await
            .expect("cascade count");
    assert_eq!(left, 0, "ON DELETE CASCADE removes the tag rows");
}

#[tokio::test]
async fn trash_hides_capture_and_linked_task_from_lists_and_search() {
    let db = mem_db().await;
    db.insert_capture(&NewCapture {
        body: "heliotrope notes".to_owned(),
        ..NewCapture::new("cap-trash", LOCAL_SOURCE_ID, "note", "Trashable")
    })
    .await
    .expect("insert capture");
    db.insert_capture(&NewCapture::new(
        "cap-keep",
        LOCAL_SOURCE_ID,
        "note",
        "Keeper",
    ))
    .await
    .expect("insert keeper");
    db.insert_task(&NewTask {
        capture_id: Some("cap-trash".to_owned()),
        ..NewTask::new("task-linked", LOCAL_SOURCE_ID, "heliotrope follow-up")
    })
    .await
    .expect("insert linked task");
    db.insert_task(&NewTask::new("task-free", LOCAL_SOURCE_ID, "unlinked todo"))
        .await
        .expect("insert unlinked task");

    assert!(
        db.trash_capture(LOCAL_SOURCE_ID, "cap-trash", "2026-12-01T10:00:00")
            .await
            .expect("trash"),
        "trashing an active capture succeeds"
    );
    assert!(
        !db.trash_capture(LOCAL_SOURCE_ID, "cap-trash", "2026-12-01T11:00:00")
            .await
            .expect("re-trash"),
        "re-trashing an already-trashed capture is a no-op"
    );

    let active = db.list_captures(LOCAL_SOURCE_ID).await.expect("list");
    assert_eq!(
        active
            .iter()
            .map(|c| c.capture_id.as_str())
            .collect::<Vec<_>>(),
        vec!["cap-keep"]
    );
    let trashed = db
        .list_trashed_captures(LOCAL_SOURCE_ID)
        .await
        .expect("trash list");
    assert_eq!(trashed.len(), 1);
    assert_eq!(trashed[0].capture_id, "cap-trash");
    assert_eq!(
        trashed[0].deleted_at.as_deref(),
        Some("2026-12-01T10:00:00")
    );

    let tasks = db.list_tasks(LOCAL_SOURCE_ID, None).await.expect("tasks");
    assert_eq!(
        tasks.iter().map(|t| t.task_id.as_str()).collect::<Vec<_>>(),
        vec!["task-free"]
    );
    assert_eq!(
        db.list_tasks(LOCAL_SOURCE_ID, Some("upcoming"))
            .await
            .expect("tasks status")
            .len(),
        1,
        "status-filtered list hides linked tasks too"
    );

    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "heliotrope", 10)
            .await
            .expect("search captures")
            .is_empty(),
        "trashed capture leaves capture search"
    );
    assert!(
        db.search_task_ids(LOCAL_SOURCE_ID, "heliotrope", 10)
            .await
            .expect("search tasks")
            .is_empty(),
        "task of a trashed capture leaves task search"
    );
    assert_eq!(
        db.search_task_ids(LOCAL_SOURCE_ID, "unlinked", 10)
            .await
            .expect("unlinked stays"),
        vec!["task-free"]
    );

    // Restore brings the capture AND its linked task back everywhere.
    assert!(
        db.restore_capture(LOCAL_SOURCE_ID, "cap-trash")
            .await
            .expect("restore")
    );
    assert_eq!(
        db.list_captures(LOCAL_SOURCE_ID)
            .await
            .expect("list 2")
            .len(),
        2
    );
    assert!(
        db.list_trashed_captures(LOCAL_SOURCE_ID)
            .await
            .expect("empty trash")
            .is_empty()
    );
    assert_eq!(
        db.list_tasks(LOCAL_SOURCE_ID, None)
            .await
            .expect("tasks 2")
            .len(),
        2
    );
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "heliotrope", 10)
            .await
            .expect("search restored")
            .len(),
        1
    );
    assert_eq!(
        db.search_task_ids(LOCAL_SOURCE_ID, "heliotrope", 10)
            .await
            .expect("task search restored")
            .len(),
        1
    );
    assert!(
        !db.restore_capture(LOCAL_SOURCE_ID, "cap-trash")
            .await
            .expect("re-restore"),
        "restoring an active capture is a no-op"
    );
}

#[tokio::test]
async fn trashed_ordering_expired_ids_and_permanent_delete() {
    let db = mem_db().await;
    for (id, stamp) in [
        ("cap-old", "2026-11-01T09:00:00"),
        ("cap-new", "2026-11-20T09:00:00"),
        ("cap-mid", "2026-11-10T09:00:00"),
    ] {
        db.insert_capture(&NewCapture::new(id, LOCAL_SOURCE_ID, "note", id))
            .await
            .expect("insert");
        assert!(
            db.trash_capture(LOCAL_SOURCE_ID, id, stamp)
                .await
                .expect("trash")
        );
    }
    let trashed = db
        .list_trashed_captures(LOCAL_SOURCE_ID)
        .await
        .expect("trash list");
    assert_eq!(
        trashed
            .iter()
            .map(|c| c.capture_id.as_str())
            .collect::<Vec<_>>(),
        vec!["cap-new", "cap-mid", "cap-old"],
        "ORDER BY deleted_at DESC"
    );
    let expired = db
        .list_expired_trash_ids(LOCAL_SOURCE_ID, "2026-11-15T00:00:00")
        .await
        .expect("expired");
    assert_eq!(
        expired,
        vec!["cap-old", "cap-mid"],
        "older-than-cutoff only"
    );
    assert!(
        db.permanently_delete_capture(LOCAL_SOURCE_ID, "cap-old")
            .await
            .expect("purge"),
        "permanent delete removes the row"
    );
    assert!(
        db.get_capture(LOCAL_SOURCE_ID, "cap-old")
            .await
            .expect("get")
            .is_none()
    );
    assert_eq!(
        db.list_trashed_captures(LOCAL_SOURCE_ID)
            .await
            .expect("trash 2")
            .len(),
        2
    );
    assert!(
        !db.permanently_delete_capture(LOCAL_SOURCE_ID, "cap-old")
            .await
            .expect("second purge"),
        "second permanent delete is a no-op"
    );
}

#[tokio::test]
async fn update_capture_content_reindexes_fts_and_scopes_by_source() {
    let db = mem_db().await;
    db.insert_capture(&NewCapture {
        body: "umbra prose".to_owned(),
        ..NewCapture::new("cap-edit", LOCAL_SOURCE_ID, "note", "umbra title")
    })
    .await
    .expect("insert");
    assert!(
        !db.update_capture_content(LOCAL_SOURCE_ID, "cap-ghost", "x", "y")
            .await
            .expect("ghost update"),
        "absent row updates nothing"
    );
    assert!(
        !db.update_capture_content("mcp:none", "cap-edit", "x", "y")
            .await
            .expect("cross-source update"),
        "cross-source update is a no-op"
    );
    assert!(
        db.update_capture_content(
            LOCAL_SOURCE_ID,
            "cap-edit",
            "zephyrine title",
            "zephyrine body"
        )
        .await
        .expect("update")
    );
    let got = db
        .get_capture(LOCAL_SOURCE_ID, "cap-edit")
        .await
        .expect("get")
        .expect("present");
    assert_eq!(got.title, "zephyrine title");
    assert_eq!(got.body, "zephyrine body");
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "umbra", 10)
            .await
            .expect("old gone")
            .is_empty(),
        "FTS row rebuilt: old title/body words are gone"
    );
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "zephyrine", 10)
            .await
            .expect("new")
            .len(),
        1,
        "FTS row rebuilt: new title/body words are found"
    );
}

// -- ADR-0109 Phase 1: expanded captures_fts (migration 0009) --------------

#[tokio::test]
async fn expanded_fts_indexes_transcript_caption_tags_and_links() {
    let db = mem_db().await;
    let mut capture = NewCapture::new("cap-expanded", LOCAL_SOURCE_ID, "note", "Base title");
    capture.summary = "a summary".to_owned();
    capture.body = "body content".to_owned();
    capture.transcript = Some("quantum transcript".to_owned());
    capture.image_caption = Some("screenshot blurb".to_owned());
    capture.tags = vec!["telemetry".to_owned()];
    capture.links = vec![NewLink {
        url: "https://arxiv.org/abs/1".to_owned(),
        title: "Preprint".to_owned(),
        domain: "arxiv.org".to_owned(),
    }];
    db.insert_capture(&capture).await.expect("insert");
    for word in ["quantum", "blurb", "telemetry", "arxiv", "preprint"] {
        assert_eq!(
            db.search_capture_ids(LOCAL_SOURCE_ID, word, 10)
                .await
                .expect("search"),
            vec!["cap-expanded".to_owned()],
            "word '{word}' must match the expanded FTS row"
        );
    }
    // Column parity with the mobile 0009 schema.
    let cols: Vec<String> = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('captures_fts') ORDER BY cid",
    )
    .fetch_all(db.pool())
    .await
    .expect("fts columns");
    assert_eq!(
        cols,
        vec![
            "capture_id",
            "title",
            "summary",
            "body",
            "transcript",
            "image_caption",
            "tags",
            "links"
        ],
        "captures_fts schema must mirror mobile 0009"
    );
}

#[tokio::test]
async fn expanded_fts_is_scoped_per_source() {
    let db = mem_db().await;
    db.upsert_workspace_source(&WorkspaceSource::for_mcp("iso", "Iso source"))
        .await
        .expect("mcp source");
    for (id, source) in [
        ("cap-iso-local", LOCAL_SOURCE_ID),
        ("cap-iso-mcp", "mcp:iso"),
    ] {
        let mut capture = NewCapture::new(id, source, "note", "sharedword title");
        capture.body = "sharedword body".to_owned();
        db.insert_capture(&capture).await.expect("insert");
    }
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "sharedword", 10)
            .await
            .expect("search"),
        vec!["cap-iso-local".to_owned()]
    );
    assert_eq!(
        db.search_capture_ids("mcp:iso", "sharedword", 10)
            .await
            .expect("search"),
        vec!["cap-iso-mcp".to_owned()]
    );
    assert!(
        db.search_capture_ids("mcp:none", "sharedword", 10)
            .await
            .expect("search")
            .is_empty()
    );
}

#[tokio::test]
async fn tag_replacement_refreshes_indexed_tags() {
    let db = mem_db().await;
    let mut capture = NewCapture::new("cap-tagx", LOCAL_SOURCE_ID, "note", "tagged quark");
    capture.tags = vec!["oldtag".to_owned()];
    db.insert_capture(&capture).await.expect("insert");
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "oldtag", 10)
            .await
            .expect("search"),
        vec!["cap-tagx".to_owned()]
    );
    db.replace_capture_tags("cap-tagx", &["newtag".to_owned()])
        .await
        .expect("replace");
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "oldtag", 10)
            .await
            .expect("search")
            .is_empty(),
        "removed tag word is gone from the index"
    );
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "newtag", 10)
            .await
            .expect("search"),
        vec!["cap-tagx".to_owned()]
    );
}

#[tokio::test]
async fn trash_and_restore_toggle_fts_visibility() {
    let db = mem_db().await;
    let mut capture = NewCapture::new("cap-trx", LOCAL_SOURCE_ID, "note", "reversible quark");
    capture.transcript = Some("spoken quark".to_owned());
    db.insert_capture(&capture).await.expect("insert");
    assert!(
        db.trash_capture(LOCAL_SOURCE_ID, "cap-trx", "2026-12-27T10:00:00")
            .await
            .expect("trash")
    );
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-trx").await, 0);
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "quark", 10)
            .await
            .expect("search")
            .is_empty(),
        "trashed capture leaves search"
    );
    assert!(
        db.restore_capture(LOCAL_SOURCE_ID, "cap-trx")
            .await
            .expect("restore")
    );
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-trx").await, 1);
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "quark", 10)
            .await
            .expect("search"),
        vec!["cap-trx".to_owned()],
        "restored capture is re-indexed"
    );
}

#[tokio::test]
async fn tombstone_purge_and_source_clear_drop_fts_rows() {
    let db = mem_db().await;
    db.insert_capture(&NewCapture::new(
        "cap-tomb-x",
        LOCAL_SOURCE_ID,
        "note",
        "tombstone quark",
    ))
    .await
    .expect("insert");
    let mut tx = db.pool().begin().await.expect("tx");
    assert!(
        db.mark_tombstone_tx(
            &mut tx,
            "capture",
            LOCAL_SOURCE_ID,
            "cap-tomb-x",
            "h1",
            "dev"
        )
        .await
        .expect("tombstone")
    );
    tx.commit().await.expect("commit");
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-tomb-x").await, 0);
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "quark", 10)
            .await
            .expect("search")
            .is_empty(),
        "tombstoned capture leaves search"
    );
    let mut tx = db.pool().begin().await.expect("tx");
    assert!(
        db.delete_purged_tx(&mut tx, "capture", LOCAL_SOURCE_ID, "cap-tomb-x")
            .await
            .expect("purge")
    );
    tx.commit().await.expect("commit");
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-tomb-x").await, 0);

    db.insert_capture(&NewCapture::new(
        "cap-clear-x",
        LOCAL_SOURCE_ID,
        "note",
        "clearable quark",
    ))
    .await
    .expect("insert");
    db.clear_source_data(LOCAL_SOURCE_ID).await.expect("clear");
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-clear-x").await, 0);
}

#[tokio::test]
async fn peer_capture_apply_updates_fts_immediately() {
    let db = mem_db().await;
    let tags: Vec<String> = vec!["peertag".to_owned()];
    let links: Vec<(String, String, String)> = vec![(
        "https://peer.example/doc".to_owned(),
        "Peer doc".to_owned(),
        "peer.example".to_owned(),
    )];
    let mut spec = PeerCaptureRow {
        capture_id: "cap-peer-x",
        kind: "note",
        title: "peer quark",
        summary: "peer summary",
        body: "peer body",
        created_at: None,
        audio_duration: None,
        image_caption: None,
        image_asset: None,
        audio_asset: None,
        transcript: Some("zeta transcript quark"),
        ai_status: "done",
        ai_discarded_image: false,
        trashed_at: None,
        hlc: "h-peer",
        origin_device: "dev-peer",
        ai_hlc: None,
        ai_origin_device: None,
        deleted: false,
        tags: &tags,
        links: &links,
        collection_ids: &[],
    };
    let mut tx = db.pool().begin().await.expect("tx");
    db.upsert_peer_capture_tx(&mut tx, &spec, true, true)
        .await
        .expect("peer apply");
    tx.commit().await.expect("commit");
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "quark", 10)
            .await
            .expect("search"),
        vec!["cap-peer-x".to_owned()]
    );
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "peertag", 10)
            .await
            .expect("search"),
        vec!["cap-peer-x".to_owned()]
    );
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "peer.example", 10)
            .await
            .expect("search"),
        vec!["cap-peer-x".to_owned()]
    );
    assert_eq!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "zeta", 10)
            .await
            .expect("search"),
        vec!["cap-peer-x".to_owned()],
        "transcript is indexed on first apply"
    );

    // AI-only arrival (user_wins = false): the indexed transcript group
    // refreshes in the same apply.
    spec.transcript = Some("gluon transcript");
    spec.summary = "ai summary";
    let mut tx = db.pool().begin().await.expect("tx");
    db.upsert_peer_capture_tx(&mut tx, &spec, false, true)
        .await
        .expect("ai apply");
    tx.commit().await.expect("commit");
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "gluon", 10)
            .await
            .expect("search")
            .contains(&"cap-peer-x".to_owned()),
        "AI-enriched transcript is searchable immediately"
    );
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "zeta", 10)
            .await
            .expect("search")
            .is_empty(),
        "stale transcript words are replaced, not appended"
    );

    // Trash arrival: the row leaves the index in the same apply.
    spec.trashed_at = Some("2026-12-27T11:00:00");
    let mut tx = db.pool().begin().await.expect("tx");
    db.upsert_peer_capture_tx(&mut tx, &spec, true, false)
        .await
        .expect("trash apply");
    tx.commit().await.expect("commit");
    assert_eq!(fts_row_count(&db, "captures_fts", "cap-peer-x").await, 0);
    assert!(
        db.search_capture_ids(LOCAL_SOURCE_ID, "gluon", 10)
            .await
            .expect("search")
            .is_empty()
    );
}
