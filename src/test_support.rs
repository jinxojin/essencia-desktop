//! Shared `#[cfg(test)]` fixtures for temp-filesystem test isolation.
//!
//! Single source of truth for the unique temp-name counter, unique temp
//! paths/dirs, and SQLite file cleanup that used to be duplicated across
//! `services/store`, `database/queries`, `services/peer_sync`,
//! `app/store_runtime`, and `services/ai_supervisor` test modules.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_name(tag: &str) -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("essencia-test-{tag}-{}-{nanos}-{n}", std::process::id())
}

/// A unique path under the OS temp root that does **not** exist yet — for
/// SQLite files the caller creates (WAL/SHM sidecars included).
pub fn unique_temp_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(unique_name(tag))
}

/// A unique directory under the OS temp root, created eagerly. Never touches
/// the user's real data directories (e.g. `~/.local/share/essencia`).
pub fn unique_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(unique_name(tag));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

/// Remove a SQLite database file and its `-wal`/`-shm` sidecars.
/// Never removes the parent directory: it is the shared temp dir.
pub fn cleanup_db_files(path: &Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}
