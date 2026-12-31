//! Layer 3 — persistence boundary: source-scoped SQLite + FTS5.
//!
//! The [`Database`] wrapper owns an SQLx SQLite connection pool configured for
//! local-first use (WAL journal, `foreign_keys = ON`, 5-second busy timeout,
//! `synchronous = NORMAL`) and runs the migrations embedded from
//! `migrations/` via [`sqlx::migrate!`]. All entity tables carry generic sync
//! metadata columns (`source_id`, `remote_id`, `sync_state`, `remote_updated_at`,
//! `raw_payload_json`) retained for shared schema compatibility with
//! `essencia-mobile` alongside the seeded `'local'` source (see ADR-0002).
//!
//! This layer imports neither `iced`, `ui`, `app`, `services`, nor
//! `integrations` — the 5-layer boundary tests enforce that.

pub mod fts;
pub mod queries;
pub mod speakers;

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};

/// Identifier of the always-present local workspace source, seeded by
/// migration 0001.
pub const LOCAL_SOURCE_ID: &str = "local";

/// Change lives only locally and is not queued for any remote source.
pub const SYNC_STATE_LOCAL_ONLY: &str = "local_only";
/// Record matches the remote source's latest revision.
pub const SYNC_STATE_SYNCED: &str = "synced";
/// Local mutation waiting to be pushed once an MCP source is connected.
pub const SYNC_STATE_PENDING_PUSH: &str = "pending_push";
/// Local and remote revisions diverged; needs resolution.
pub const SYNC_STATE_CONFLICT: &str = "conflict";
/// Deleted locally; tombstone kept until the remote deletion syncs.
pub const SYNC_STATE_DELETED: &str = "deleted";

/// Default AI pipeline status for captures that no AI pass has touched.
pub const AI_STATUS_IDLE: &str = "idle";

/// Busy timeout applied to every pooled connection.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Migration 0001 SQL embedded at compile time from `migrations/`.
const MIGRATION_0001_SQL: sqlx::SqlStr =
    sqlx::SqlStr::from_static(include_str!("../../migrations/0001_initial.sql"));

/// Migration 0002 SQL embedded at compile time from `migrations/`.
const MIGRATION_0002_SQL: sqlx::SqlStr =
    sqlx::SqlStr::from_static(include_str!("../../migrations/0002_timestamps.sql"));

/// Migration 0003 SQL embedded at compile time from `migrations/`.
const MIGRATION_0003_SQL: sqlx::SqlStr = sqlx::SqlStr::from_static(include_str!(
    "../../migrations/0003_capture_media_and_ai.sql"
));

/// Migration 0004 SQL embedded at compile time from `migrations/`.
const MIGRATION_0004_SQL: sqlx::SqlStr =
    sqlx::SqlStr::from_static(include_str!("../../migrations/0004_capture_tags.sql"));

/// Migration 0005 SQL embedded at compile time from `migrations/`.
const MIGRATION_0005_SQL: sqlx::SqlStr = sqlx::SqlStr::from_static(include_str!(
    "../../migrations/0005_drop_seeded_demo_events.sql"
));

/// Migration 0006 SQL embedded at compile time from `migrations/`.
const MIGRATION_0006_SQL: sqlx::SqlStr =
    sqlx::SqlStr::from_static(include_str!("../../migrations/0006_capture_trash.sql"));

/// Migration 0007 SQL embedded at compile time from `migrations/`.
const MIGRATION_0007_SQL: sqlx::SqlStr = sqlx::SqlStr::from_static(include_str!(
    "../../migrations/0007_drop_seeded_smart_collections.sql"
));

/// Migration 0008 SQL — adopted verbatim (ADR-0008 §4) from the mobile
/// core's `0008_sync_columns.sql`: HLC stamp triple + AI-group stamps on
/// every synced table, plus the `sync_events` log, `paired_devices`, and
/// `vault_meta`. Byte-parity against the sibling source is asserted by
/// `migration_0008_matches_mobile_sibling_byte_for_byte` below.
const MIGRATION_0008_SQL: sqlx::SqlStr =
    sqlx::SqlStr::from_static(include_str!("../../migrations/0008_sync_columns.sql"));

/// Migration 0009 SQL — adopted verbatim (ADR-0109 Phase 1) from the mobile
/// core's `0009_local_search_index.sql`: expanded `captures_fts` (transcript,
/// image_caption, aggregated tags/links) with a single AFTER DELETE cleanup
/// trigger replacing the old six-trigger set, plus the local-only
/// `capture_embeddings` table (never synced, never in `backup.json`).
/// Byte-parity against the sibling source is asserted by
/// `migration_0009_matches_mobile_sibling_byte_for_byte` below.
const MIGRATION_0009_SQL: sqlx::SqlStr =
    sqlx::SqlStr::from_static(include_str!("../../migrations/0009_local_search_index.sql"));

/// Migration 0010 SQL — desktop-owned schema (ADR-0011 / Mobile ADR-0112):
/// local Voice ID `speaker_profiles` and per-tape `tape_segments`.
/// Byte-parity against the sibling copy is asserted by
/// `migration_0010_matches_mobile_sibling_byte_for_byte` below.
const MIGRATION_0010_SQL: sqlx::SqlStr =
    sqlx::SqlStr::from_static(include_str!("../../migrations/0010_tape_speakers.sql"));

/// The embedded migration set — equivalent to `sqlx::migrate!("./migrations")`
/// but built without the sqlx `macros` feature. Built once per process.
fn embedded_migrations() -> &'static sqlx::migrate::Migrator {
    static MIGRATOR: std::sync::OnceLock<sqlx::migrate::Migrator> = std::sync::OnceLock::new();
    MIGRATOR.get_or_init(|| {
        sqlx::migrate::Migrator::with_migrations(vec![
            sqlx::migrate::Migration::new(
                1,
                std::borrow::Cow::Borrowed("0001_initial"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0001_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                2,
                std::borrow::Cow::Borrowed("0002_timestamps"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0002_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                3,
                std::borrow::Cow::Borrowed("0003_capture_media_and_ai"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0003_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                4,
                std::borrow::Cow::Borrowed("0004_capture_tags"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0004_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                5,
                std::borrow::Cow::Borrowed("0005_drop_seeded_demo_events"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0005_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                6,
                std::borrow::Cow::Borrowed("0006_capture_trash"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0006_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                7,
                std::borrow::Cow::Borrowed("0007_drop_seeded_smart_collections"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0007_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                8,
                std::borrow::Cow::Borrowed("0008_sync_columns"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0008_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                9,
                std::borrow::Cow::Borrowed("0009_local_search_index"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0009_SQL.clone(),
                false,
            ),
            sqlx::migrate::Migration::new(
                10,
                std::borrow::Cow::Borrowed("0010_tape_speakers"),
                sqlx::migrate::MigrationType::Simple,
                MIGRATION_0010_SQL.clone(),
                false,
            ),
        ])
    })
}

/// Any error surfaced by the persistence layer.
#[derive(Debug)]
pub enum DbError {
    /// An SQLx error (connection, query, or migration failure).
    Sqlx(sqlx::Error),
    /// The on-disk schema is newer than this build's embedded migrations:
    /// opening it would run unknown SQL against tables this build does not
    /// know, so the downgrade is refused instead (mobile `0001..0010`
    /// parity — never silently migrate backwards).
    UnsupportedSchemaVersion {
        /// Schema version found on disk: the higher of `PRAGMA user_version`
        /// (rusqlite-ledger convention) and the `_sqlx_migrations` ledger.
        found: i64,
        /// Highest schema version this build embeds.
        supported: i64,
    },
}

impl DbError {
    /// The underlying SQLx error, when this is one.
    pub fn inner(&self) -> Option<&sqlx::Error> {
        match self {
            Self::Sqlx(err) => Some(err),
            Self::UnsupportedSchemaVersion { .. } => None,
        }
    }

    /// `true` when the error is a SQLite UNIQUE/constraint violation (e.g. a
    /// duplicate `(source_id, remote_id)` pair).
    pub fn is_constraint_violation(&self) -> bool {
        match self {
            Self::Sqlx(sqlx::Error::Database(db)) => {
                db.kind() == sqlx::error::ErrorKind::UniqueViolation
                    || db.try_downcast_ref::<sqlx::sqlite::SqliteError>().is_some()
            }
            _ => false,
        }
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlx(err) => write!(f, "database error: {}", err),
            Self::UnsupportedSchemaVersion { found, supported } => write!(
                f,
                "unsupported database schema version {found} (this build supports up to {supported})"
            ),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlx(err) => Some(err),
            Self::UnsupportedSchemaVersion { .. } => None,
        }
    }
}

impl From<sqlx::Error> for DbError {
    fn from(err: sqlx::Error) -> Self {
        Self::Sqlx(err)
    }
}

impl From<sqlx::migrate::MigrateError> for DbError {
    fn from(err: sqlx::migrate::MigrateError) -> Self {
        Self::Sqlx(sqlx::Error::Migrate(Box::new(err)))
    }
}

impl From<std::io::Error> for DbError {
    fn from(err: std::io::Error) -> Self {
        Self::Sqlx(sqlx::Error::Io(err))
    }
}

/// The highest schema version this build embeds — derived from the embedded
/// migrator, never hardcoded, so a future migration bump moves the guard
/// with it.
pub fn supported_schema_version() -> i64 {
    embedded_migrations()
        .iter()
        .map(|m| m.version)
        .max()
        .unwrap_or(0)
}

/// Refuse to open a database whose schema is NEWER than this build supports.
/// Checks `PRAGMA user_version` (rusqlite-ledger convention, used by the
/// mobile store) and the sqlx `_sqlx_migrations` ledger, taking the higher
/// of the two, BEFORE any migration runs. On refusal the pool is closed so
/// no connection outlives the error and the file is left byte-identical.
async fn check_schema_version(pool: &SqlitePool) -> Result<(), DbError> {
    let user_version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await?;
    let has_ledger: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
    )
    .fetch_one(pool)
    .await?;
    let ledger_version: i64 = if has_ledger == 1 {
        sqlx::query_scalar("SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations")
            .fetch_one(pool)
            .await?
    } else {
        0
    };
    let found = user_version.max(ledger_version);
    let supported = supported_schema_version();
    if found > supported {
        pool.close().await;
        return Err(DbError::UnsupportedSchemaVersion { found, supported });
    }
    Ok(())
}

/// A SQLite connection pool with embedded migrations already applied.
#[derive(Debug, Clone)]
pub struct Database {
    pool: SqlitePool,
    path: Option<PathBuf>,
}

impl Database {
    /// Open (creating if missing) a database file, creating parent
    /// directories, configuring WAL + `foreign_keys = ON` + 5s busy timeout +
    /// `synchronous = NORMAL`, refusing a schema newer than this build
    /// ([`check_schema_version`]), and running the embedded migrations.
    pub async fn connect_file(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let options = SqliteConnectOptions::from_str(&path.to_string_lossy())?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(BUSY_TIMEOUT)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;
        // Downgrade guard: a schema newer than this build is refused before
        // any migration runs (file left byte-identical).
        check_schema_version(&pool).await?;
        embedded_migrations().run(&pool).await?;
        Ok(Self {
            pool,
            path: Some(path.to_path_buf()),
        })
    }

    /// Open a shared in-memory database (single pooled connection so the
    /// in-memory database lives for the pool's lifetime) with foreign keys
    /// enforced and embedded migrations applied.
    pub async fn connect_in_memory() -> Result<Self, DbError> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?
            .in_memory(true)
            .busy_timeout(BUSY_TIMEOUT)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        // Downgrade guard (same contract as `connect_file`; a fresh
        // in-memory database always reads version 0 and passes).
        check_schema_version(&pool).await?;
        embedded_migrations().run(&pool).await?;
        Ok(Self { pool, path: None })
    }

    /// The underlying connection pool (for lower-level queries).
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// The database file path, or `None` for in-memory databases.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Close the pool, flushing WAL sidecars.
    pub async fn close(&self) {
        self.pool.close().await;
    }
}

/// Placeholder for database configuration (kept from Phase 1 so boundary
/// tests continue to compile and pass unchanged).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatabaseConfig {
    /// Default database filename relative to the app-data directory.
    pub filename: &'static str,
}

impl DatabaseConfig {
    /// Phase 1 placeholder configuration.
    pub const PLACEHOLDER: Self = Self {
        filename: "essencia.db",
    };
}

#[cfg(test)]
mod migration_tests {
    // Version ledger assertions read sqlx's `_sqlx_migrations` table: sqlx
    // does not maintain `PRAGMA user_version` (rusqlite's ledger convention,
    // used by the mobile store). See ADR-0008 §4.
    use super::*;
    use sqlx::Row;

    async fn migration_versions(pool: &SqlitePool) -> Vec<i64> {
        sqlx::query_scalar::<_, i64>("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    async fn has_table(pool: &SqlitePool, name: &str) -> bool {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
        )
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
            == 1
    }

    async fn column_names(pool: &SqlitePool, table: &str) -> Vec<String> {
        // `table` only ever comes from the literal lists below — dynamic SQL
        // is safe here, hence the explicit audit marker sqlx requires.
        sqlx::query(sqlx::AssertSqlSafe(format!("PRAGMA table_info({table})")))
            .fetch_all(pool)
            .await
            .unwrap()
            .iter()
            .map(|row| row.get::<String, _>("name"))
            .collect()
    }

    fn migration(version: i64, name: &'static str, sql: sqlx::SqlStr) -> sqlx::migrate::Migration {
        sqlx::migrate::Migration::new(
            version,
            std::borrow::Cow::Borrowed(name),
            sqlx::migrate::MigrationType::Simple,
            sql.clone(),
            false,
        )
    }

    /// Migrations 0001..0007 only — the pre-0008 state an upgraded desktop DB
    /// would be in before this adoption lands.
    fn pre_0008_migrator() -> sqlx::migrate::Migrator {
        sqlx::migrate::Migrator::with_migrations(vec![
            migration(1, "0001_initial", MIGRATION_0001_SQL.clone()),
            migration(2, "0002_timestamps", MIGRATION_0002_SQL.clone()),
            migration(3, "0003_capture_media_and_ai", MIGRATION_0003_SQL.clone()),
            migration(4, "0004_capture_tags", MIGRATION_0004_SQL.clone()),
            migration(
                5,
                "0005_drop_seeded_demo_events",
                MIGRATION_0005_SQL.clone(),
            ),
            migration(6, "0006_capture_trash", MIGRATION_0006_SQL.clone()),
            migration(
                7,
                "0007_drop_seeded_smart_collections",
                MIGRATION_0007_SQL.clone(),
            ),
        ])
    }

    #[tokio::test]
    async fn fresh_database_migrates_through_0010() {
        let db = Database::connect_in_memory().await.unwrap();
        let pool = db.pool();
        assert_eq!(
            migration_versions(pool).await,
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            "fresh DB runs migrations 0001..0010"
        );

        for table in [
            "sync_events",
            "paired_devices",
            "vault_meta",
            "capture_embeddings",
            "speaker_profiles",
            "tape_segments",
        ] {
            assert!(has_table(pool, table).await, "missing table: {table}");
        }
        let capture_cols = column_names(pool, "captures").await;
        for col in [
            "hlc",
            "origin_device",
            "deleted",
            "ai_hlc",
            "ai_origin_device",
            "audio_asset",
        ] {
            assert!(
                capture_cols.contains(&col.to_owned()),
                "captures.{col} missing"
            );
        }
        for table in ["tasks", "events", "collections"] {
            let cols = column_names(pool, table).await;
            for col in ["hlc", "origin_device", "deleted"] {
                assert!(
                    cols.contains(&col.to_owned()),
                    "{table}.{col} missing after 0008"
                );
            }
        }
        db.close().await;
    }

    #[tokio::test]
    async fn upgrade_from_0007_to_0008_preserves_existing_rows() {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .in_memory(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();

        pre_0008_migrator().run(&pool).await.unwrap();
        assert_eq!(
            migration_versions(&pool).await,
            vec![1, 2, 3, 4, 5, 6, 7],
            "pre-upgrade DB sits at migration 0007"
        );

        sqlx::query(
            "INSERT INTO captures (capture_id, source_id, kind, title, body) \
             VALUES ('cap-upg-1', 'local', 'note', 'kept row', 'kept body')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO tasks (task_id, source_id, title) VALUES ('task-upg-1', 'local', 'kept task')")
            .execute(&pool)
            .await
            .unwrap();

        // The embedded full migrator sees 0001..0007 already applied and adds
        // only 0008..0010 — the real desktop upgrade path.
        embedded_migrations().run(&pool).await.unwrap();
        assert_eq!(
            migration_versions(&pool).await,
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            "upgrade lands migration version 10"
        );

        let kept: Option<String> =
            sqlx::query_scalar("SELECT title FROM captures WHERE capture_id = 'cap-upg-1'")
                .fetch_optional(&pool)
                .await
                .unwrap();
        assert_eq!(
            kept.as_deref(),
            Some("kept row"),
            "capture row survived 0008"
        );
        let kept_task: Option<String> =
            sqlx::query_scalar("SELECT title FROM tasks WHERE task_id = 'task-upg-1'")
                .fetch_optional(&pool)
                .await
                .unwrap();
        assert_eq!(
            kept_task.as_deref(),
            Some("kept task"),
            "task row survived 0008"
        );

        // Legacy rows upgrade losslessly: NULL stamps, deleted = 0.
        let row = sqlx::query(
            "SELECT hlc, origin_device, deleted, ai_hlc FROM captures WHERE capture_id = 'cap-upg-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(row.get::<Option<String>, _>("hlc").is_none());
        assert!(row.get::<Option<String>, _>("origin_device").is_none());
        assert_eq!(row.get::<i64, _>("deleted"), 0);
        assert!(row.get::<Option<String>, _>("ai_hlc").is_none());

        assert!(has_table(&pool, "sync_events").await);
        pool.close().await;
    }

    #[test]
    fn migration_0008_matches_mobile_sibling_byte_for_byte() {
        // ADR-0008 §4: 0008 is adopted verbatim from the mobile core; this is
        // the desktop-side tripwire (mobile's desktop_compat is the mirror).
        let sibling = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../essencia-mobile/crates/essencia-core/migrations/0008_sync_columns.sql");
        let Ok(raw) = std::fs::read_to_string(&sibling) else {
            eprintln!("skipping 0008 byte-parity: sibling migration not found at {sibling:?}");
            return;
        };
        let embedded = include_str!("../../migrations/0008_sync_columns.sql");
        assert_eq!(
            embedded.as_bytes(),
            raw.as_bytes(),
            "desktop migrations/0008_sync_columns.sql drifted from the mobile core source"
        );
    }

    #[test]
    fn migration_0009_matches_mobile_sibling_byte_for_byte() {
        // ADR-0109 Phase 1: 0009 is adopted verbatim from the mobile core;
        // this is the desktop-side tripwire for the shared FTS schema.
        let sibling = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../essencia-mobile/crates/essencia-core/migrations/0009_local_search_index.sql");
        let Ok(raw) = std::fs::read_to_string(&sibling) else {
            eprintln!("skipping 0009 byte-parity: sibling migration not found at {sibling:?}");
            return;
        };
        let embedded = include_str!("../../migrations/0009_local_search_index.sql");
        assert_eq!(
            embedded.as_bytes(),
            raw.as_bytes(),
            "desktop migrations/0009_local_search_index.sql drifted from the mobile core source"
        );
    }

    #[test]
    fn migration_0010_matches_mobile_sibling_byte_for_byte() {
        // ADR-0011 / Mobile ADR-0112: 0010 is desktop-owned and copied
        // verbatim to the mobile core.
        let sibling = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../essencia-mobile/crates/essencia-core/migrations/0010_tape_speakers.sql");
        let Ok(raw) = std::fs::read_to_string(&sibling) else {
            eprintln!("skipping 0010 byte-parity: sibling migration not found at {sibling:?}");
            return;
        };
        let embedded = include_str!("../../migrations/0010_tape_speakers.sql");
        assert_eq!(
            embedded.as_bytes(),
            raw.as_bytes(),
            "desktop migrations/0010_tape_speakers.sql drifted from the mobile core copy"
        );
    }

    /// Migrations 0001..0008 only — the pre-0009 state an upgraded desktop DB
    /// would be in before this adoption lands.
    fn pre_0009_migrator() -> sqlx::migrate::Migrator {
        sqlx::migrate::Migrator::with_migrations(vec![
            migration(1, "0001_initial", MIGRATION_0001_SQL.clone()),
            migration(2, "0002_timestamps", MIGRATION_0002_SQL.clone()),
            migration(3, "0003_capture_media_and_ai", MIGRATION_0003_SQL.clone()),
            migration(4, "0004_capture_tags", MIGRATION_0004_SQL.clone()),
            migration(
                5,
                "0005_drop_seeded_demo_events",
                MIGRATION_0005_SQL.clone(),
            ),
            migration(6, "0006_capture_trash", MIGRATION_0006_SQL.clone()),
            migration(
                7,
                "0007_drop_seeded_smart_collections",
                MIGRATION_0007_SQL.clone(),
            ),
            migration(8, "0008_sync_columns", MIGRATION_0008_SQL.clone()),
        ])
    }

    #[tokio::test]
    async fn upgrade_from_0008_to_0009_backfills_expanded_fts() {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .in_memory(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();

        pre_0009_migrator().run(&pool).await.unwrap();
        assert_eq!(
            migration_versions(&pool).await,
            vec![1, 2, 3, 4, 5, 6, 7, 8],
            "pre-upgrade DB sits at migration 0008"
        );

        // One active capture carrying every searchable field, one trashed,
        // one tombstoned — only the active row may enter the new index.
        sqlx::query(
            "INSERT INTO captures (capture_id, source_id, kind, title, summary, body, \
             transcript, image_caption) \
             VALUES ('cap-full', 'local', 'note', 'Full row', 'sum line', 'body text', \
             'spoken words', 'a caption')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO capture_tags (capture_id, tag) VALUES ('cap-full', 'alpha')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO capture_links (capture_id, url, title, domain, position) \
             VALUES ('cap-full', 'https://example.com/p', 'Post', 'example.com', 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO captures (capture_id, source_id, kind, title, summary, body, \
             deleted_at) VALUES ('cap-trash', 'local', 'note', 'Trashed row', '', '', \
             '2026-12-01T10:00:00')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO captures (capture_id, source_id, kind, title, summary, body, \
             deleted) VALUES ('cap-tomb', 'local', 'note', 'Tomb row', '', '', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();

        // The embedded full migrator sees 0001..0008 already applied and adds
        // only 0009/0010 — the real desktop upgrade path.
        embedded_migrations().run(&pool).await.unwrap();
        assert_eq!(
            migration_versions(&pool).await,
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            "upgrade lands migration version 10"
        );

        let indexed: Vec<String> = sqlx::query_scalar::<_, String>(
            "SELECT capture_id FROM captures_fts ORDER BY capture_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            indexed,
            vec!["cap-full".to_owned()],
            "0009 backfills active captures only"
        );

        let row = sqlx::query(
            "SELECT title, summary, body, transcript, image_caption, tags, links \
             FROM captures_fts WHERE capture_id = 'cap-full'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row.get::<String, _>("title"), "Full row");
        assert_eq!(row.get::<String, _>("summary"), "sum line");
        assert_eq!(row.get::<String, _>("body"), "body text");
        assert_eq!(row.get::<String, _>("transcript"), "spoken words");
        assert_eq!(row.get::<String, _>("image_caption"), "a caption");
        assert_eq!(row.get::<String, _>("tags"), "alpha");
        assert_eq!(
            row.get::<String, _>("links"),
            "https://example.com/p Post example.com"
        );

        // The old six-trigger set is gone; only the AFTER DELETE cleanup
        // trigger and the local-only embeddings table remain.
        let triggers: Vec<String> = sqlx::query_scalar::<_, String>(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'captures_fts%' ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(triggers, vec!["captures_fts_after_delete".to_owned()]);
        assert!(has_table(&pool, "capture_embeddings").await);
        pool.close().await;
    }

    fn temp_db_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .subsec_nanos();
        let dir =
            std::env::temp_dir().join(format!("essencia-db-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir.join("essencia.db")
    }

    /// The connection contract (WAL journal, `foreign_keys = ON`, 5s busy
    /// timeout) must hold on every pooled connection, across open/close/
    /// reopen cycles — not just the first one.
    #[tokio::test]
    async fn on_disk_connection_configures_wal_foreign_keys_and_busy_timeout() {
        let path = temp_db_path("pragmas");
        for _ in 0..2 {
            let db = Database::connect_file(&path).await.unwrap();
            let pool = db.pool();
            let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
                .fetch_one(pool)
                .await
                .unwrap();
            assert_eq!(journal.to_lowercase(), "wal", "WAL journal mode");
            let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
                .fetch_one(pool)
                .await
                .unwrap();
            assert_eq!(foreign_keys, 1, "foreign keys enforced");
            let busy_timeout: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
                .fetch_one(pool)
                .await
                .unwrap();
            assert_eq!(busy_timeout, 5000, "5s busy timeout");
            db.close().await;
        }
        let _ = std::fs::remove_dir_all(path.parent().expect("db parent"));
    }

    /// A file stamped with a newer `PRAGMA user_version` (rusqlite-ledger
    /// convention) is refused before any migration runs: no tables created,
    /// the version never silently rewritten.
    #[tokio::test]
    async fn connect_file_refuses_a_newer_pragma_schema_version() {
        let path = temp_db_path("user-version-99");
        {
            let options = SqliteConnectOptions::from_str(path.to_str().unwrap())
                .unwrap()
                .create_if_missing(true);
            let pool = SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(options)
                .await
                .unwrap();
            sqlx::query("PRAGMA user_version = 99")
                .execute(&pool)
                .await
                .unwrap();
            pool.close().await;
        }
        let err = Database::connect_file(&path)
            .await
            .expect_err("a newer schema must be refused");
        assert!(
            matches!(
                err,
                DbError::UnsupportedSchemaVersion {
                    found: 99,
                    supported: 10
                }
            ),
            "unexpected error: {err}"
        );
        // The refusal leaves the file untouched: no captures table, and the
        // version is not rewritten.
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::from_str(path.to_str().unwrap())
                    .unwrap()
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        let has_captures: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'captures'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(has_captures, 0, "no table may be created on refusal");
        let user_version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(user_version, 99, "user_version untouched");
        pool.close().await;
        let _ = std::fs::remove_dir_all(path.parent().expect("db parent"));
    }

    /// A pre-seeded `_sqlx_migrations` ledger at version 99 is refused the
    /// same way, and the ledger itself is never altered by the refusal.
    #[tokio::test]
    async fn connect_file_refuses_a_newer_sqlx_migration_ledger() {
        let path = temp_db_path("ledger-99");
        {
            let options = SqliteConnectOptions::from_str(path.to_str().unwrap())
                .unwrap()
                .create_if_missing(true);
            let pool = SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(options)
                .await
                .unwrap();
            sqlx::query("CREATE TABLE _sqlx_migrations (version INTEGER NOT NULL PRIMARY KEY)")
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO _sqlx_migrations (version) VALUES (99)")
                .execute(&pool)
                .await
                .unwrap();
            pool.close().await;
        }
        let err = Database::connect_file(&path)
            .await
            .expect_err("a newer ledger must be refused");
        assert!(
            matches!(
                err,
                DbError::UnsupportedSchemaVersion {
                    found: 99,
                    supported: 10
                }
            ),
            "unexpected error: {err}"
        );
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::from_str(path.to_str().unwrap())
                    .unwrap()
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        let versions: Vec<i64> =
            sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(versions, vec![99], "ledger untouched by the refusal");
        pool.close().await;
        let _ = std::fs::remove_dir_all(path.parent().expect("db parent"));
    }

    /// Every embedded migration must run inside a transaction (no
    /// `no_tx` flag, no `-- no-transaction` marker, no `VACUUM` — VACUUM
    /// cannot run inside one) and the guard's supported version tracks the
    /// embedded ledger exactly.
    #[test]
    fn every_embedded_migration_is_transactional_and_vacuum_free() {
        for migration in embedded_migrations().iter() {
            assert!(
                !migration.no_tx,
                "migration {} must run inside a transaction",
                migration.version
            );
            let sql = migration.sql.as_str();
            assert!(
                !sql.contains("-- no-transaction"),
                "migration {} carries a no-transaction marker",
                migration.version
            );
            assert!(
                !sql.to_ascii_uppercase().contains("VACUUM"),
                "migration {} must not VACUUM (cannot run inside a transaction)",
                migration.version
            );
        }
        assert_eq!(supported_schema_version(), 10);
    }
}
