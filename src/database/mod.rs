//! Layer 3 — persistence boundary: MCP-ready, source-scoped SQLite + FTS5.
//!
//! The [`Database`] wrapper owns an SQLx SQLite connection pool configured for
//! local-first use (WAL journal, `foreign_keys = ON`, 5-second busy timeout,
//! `synchronous = NORMAL`) and runs the migrations embedded from
//! `migrations/` via [`sqlx::migrate!`]. All entity tables carry generic MCP
//! sync metadata (`source_id`, `remote_id`, `sync_state`, `remote_updated_at`,
//! `raw_payload_json`) so a future Essential Space MCP source coexists with
//! the seeded `'local'` source (see ADR-0002).
//!
//! This layer imports neither `iced`, `ui`, `app`, `services`, nor
//! `integrations` — the 5-layer boundary tests enforce that.

pub mod fts;
pub mod queries;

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
        ])
    })
}

/// Any error surfaced by the persistence layer.
#[derive(Debug)]
pub struct DbError(sqlx::Error);

impl DbError {
    /// The underlying SQLx error.
    pub fn inner(&self) -> &sqlx::Error {
        &self.0
    }

    /// `true` when the error is a SQLite UNIQUE/constraint violation (e.g. a
    /// duplicate `(source_id, remote_id)` pair).
    pub fn is_constraint_violation(&self) -> bool {
        match &self.0 {
            sqlx::Error::Database(db) => {
                db.kind() == sqlx::error::ErrorKind::UniqueViolation
                    || db.try_downcast_ref::<sqlx::sqlite::SqliteError>().is_some()
            }
            _ => false,
        }
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "database error: {}", self.0)
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

impl From<sqlx::Error> for DbError {
    fn from(err: sqlx::Error) -> Self {
        Self(err)
    }
}

impl From<sqlx::migrate::MigrateError> for DbError {
    fn from(err: sqlx::migrate::MigrateError) -> Self {
        Self(sqlx::Error::Migrate(Box::new(err)))
    }
}

impl From<std::io::Error> for DbError {
    fn from(err: std::io::Error) -> Self {
        Self(sqlx::Error::Io(err))
    }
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
    /// `synchronous = NORMAL`, and running the embedded migrations.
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
        filename: "open-essential.db",
    };
}
