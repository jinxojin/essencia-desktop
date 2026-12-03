//! Layer 3 (boundary stub) — persistence (local SQLite, migrations in
//! `migrations/`). No implementation in Phase 1; `ui` and `app` must not
//! depend on this layer directly.

/// Placeholder for future database configuration (no sqlx/tokio yet).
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
