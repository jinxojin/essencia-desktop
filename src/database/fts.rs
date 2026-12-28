//! FTS5 search for the persistence layer: a pure query sanitizer/builder,
//! source-scoped BM25 search over `captures_fts` and `tasks_fts`, and the
//! transactional FTS maintenance helpers ([`Database::refresh_capture_fts_tx`]
//! / [`Database::delete_capture_fts_tx`]) that own the expanded capture index
//! since migration 0009 (ADR-0109 Phase 1) dropped the old trigger set.
//!
//! The sanitizer strips every non-alphanumeric character (quotes, FTS
//! operators such as `AND`/`OR`/`NOT`/`NEAR`, `*`, `^`, `:`, `-`, brackets)
//! and rebuilds each surviving word as a `term*` prefix match joined by
//! implicit AND. Because all operator syntax is removed before binding, the
//! generated MATCH string can never produce an FTS5 syntax error.
//!
//! No `iced`, `ui`, `app`, `services`, or `integrations` imports.

use super::{Database, DbError};
use sqlx::Row;
use sqlx::sqlite::SqliteTransaction;

/// MATCH query for `captures_fts`: prefix words joined by implicit AND, or
/// `None` when the raw query contains no searchable words.
pub fn build_match_query(raw: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in raw.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            current.extend(ch.to_lowercase());
        } else {
            if !current.is_empty() {
                if !terms.contains(&current) {
                    terms.push(current.clone());
                }
                current.clear();
            }
        }
    }
    if !current.is_empty() && !terms.contains(&current) {
        terms.push(current);
    }
    if terms.is_empty() {
        return None;
    }
    Some(
        terms
            .iter()
            .map(|term| format!("{term}*"))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Source-scoped BM25 search over capture FTS rows. The expanded `captures_fts`
/// (migration 0009, ADR-0109 Phase 1) carries no synced columns, so the live
/// `captures` row is joined for `source_id` scoping and visibility: trashed
/// (`deleted_at` set) and tombstoned (`deleted = 1`) captures are excluded.
/// Best matches come first because bm25() scores are inverted (more negative
/// is better).
pub const CAPTURE_SEARCH_SQL: &str = "SELECT c.capture_id FROM captures_fts \
     JOIN captures c ON c.capture_id = captures_fts.capture_id \
     WHERE captures_fts MATCH ? AND c.source_id = ? \
     AND c.deleted_at IS NULL AND c.deleted = 0 \
     ORDER BY bm25(captures_fts) ASC LIMIT ?";

/// Source-scoped BM25 search over task FTS rows. Tasks whose linked capture
/// is trashed (`deleted_at` set) are excluded.
pub const TASK_SEARCH_SQL: &str = "SELECT task_id FROM tasks_fts \
     WHERE tasks_fts MATCH ? AND source_id = ? \
     AND NOT EXISTS (SELECT 1 FROM tasks t JOIN captures c ON c.source_id = t.source_id \
     AND c.capture_id = t.capture_id WHERE t.task_id = tasks_fts.task_id \
     AND t.source_id = tasks_fts.source_id \
     AND (c.deleted_at IS NOT NULL OR c.deleted = 1)) \
     AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.task_id = tasks_fts.task_id \
     AND t.source_id = tasks_fts.source_id AND t.deleted = 1) \
     ORDER BY bm25(tasks_fts) ASC LIMIT ?";

impl Database {
    /// Rebuild one capture's expanded FTS5 row inside the caller's open
    /// transaction (ADR-0109 Phase 1; migration 0009 dropped the old
    /// six-trigger set, so ordinary writes are Rust-owned). The indexed row
    /// always mirrors the final `captures` + `capture_tags` + `capture_links`
    /// state, so callers must invoke it only after those rows are rewritten.
    /// Tombstoned (`deleted = 1`) and trashed (`deleted_at` set) captures get
    /// their row removed — matching the [`CAPTURE_SEARCH_SQL`] visibility
    /// rule — and a restore/edit re-inserts it. Idempotent.
    pub async fn refresh_capture_fts_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
    ) -> Result<(), DbError> {
        sqlx::query("DELETE FROM captures_fts WHERE capture_id = ?")
            .bind(capture_id)
            .execute(tx.as_mut())
            .await?;
        // Mirrors the migration 0009 backfill: aggregate tags and links with
        // the same grouping, fold NULLs, and index active rows only.
        sqlx::query(
            "INSERT INTO captures_fts (capture_id, title, summary, body, transcript, \
             image_caption, tags, links) \
             SELECT c.capture_id, c.title, c.summary, c.body, \
                    COALESCE(c.transcript, ''), COALESCE(c.image_caption, ''), \
                    (SELECT COALESCE(group_concat(tag, ' '), '') \
                       FROM capture_tags WHERE capture_id = c.capture_id), \
                    (SELECT COALESCE(group_concat(url || ' ' || title || ' ' || domain, ' '), '') \
                       FROM capture_links WHERE capture_id = c.capture_id) \
             FROM captures c \
             WHERE c.capture_id = ? AND c.deleted = 0 AND c.deleted_at IS NULL",
        )
        .bind(capture_id)
        .execute(tx.as_mut())
        .await?;
        Ok(())
    }

    /// Remove one capture's FTS5 row inside the caller's open transaction
    /// (ADR-0109 Phase 1). Used by trash/tombstone/purge paths that must
    /// drop the capture from search immediately; the migration's AFTER
    /// DELETE trigger already covers hard deletes, so this is belt-and-
    /// braces and idempotent.
    pub async fn delete_capture_fts_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
    ) -> Result<(), DbError> {
        sqlx::query("DELETE FROM captures_fts WHERE capture_id = ?")
            .bind(capture_id)
            .execute(tx.as_mut())
            .await?;
        Ok(())
    }

    /// Search capture ids in `source_id` matching `query` (prefix words,
    /// BM25-ranked, best first). An unsanitable query returns no ids.
    pub async fn search_capture_ids(
        &self,
        source_id: &str,
        query: &str,
        limit: i64,
    ) -> Result<Vec<String>, DbError> {
        let Some(match_query) = build_match_query(query) else {
            return Ok(Vec::new());
        };
        let rows = sqlx::query(CAPTURE_SEARCH_SQL)
            .bind(match_query)
            .bind(source_id)
            .bind(limit.max(1))
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| Ok(row.try_get::<String, _>("capture_id")?))
            .collect()
    }

    /// Search task ids in `source_id` matching `query` (prefix words,
    /// BM25-ranked, best first). An unsanitable query returns no ids.
    pub async fn search_task_ids(
        &self,
        source_id: &str,
        query: &str,
        limit: i64,
    ) -> Result<Vec<String>, DbError> {
        let Some(match_query) = build_match_query(query) else {
            return Ok(Vec::new());
        };
        let rows = sqlx::query(TASK_SEARCH_SQL)
            .bind(match_query)
            .bind(source_id)
            .bind(limit.max(1))
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| Ok(row.try_get::<String, _>("task_id")?))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::build_match_query;

    #[test]
    fn empty_and_whitespace_queries_build_none() {
        assert_eq!(build_match_query(""), None);
        assert_eq!(build_match_query("   "), None);
    }

    #[test]
    fn punctuation_only_queries_build_none() {
        assert_eq!(build_match_query("!!! ??? ---"), None);
        assert_eq!(build_match_query("\"\" '' () [] {} .. ::"), None);
    }

    #[test]
    fn quotes_and_punctuation_are_stripped_into_prefix_terms() {
        assert_eq!(
            build_match_query("\"essential space\"!"),
            Some("essential* space*".to_owned())
        );
        assert_eq!(
            build_match_query("(rust-lang)"),
            Some("rust* lang*".to_owned())
        );
    }

    #[test]
    fn fts_operators_cannot_produce_syntax_errors() {
        // Operators lose their special characters; surviving words become
        // safe literal prefix terms (`and*` etc. are words, not operators).
        assert_eq!(
            build_match_query("NOT essential OR space NEAR (rust, 3)"),
            Some("not* essential* or* space* near* rust* 3*".to_owned())
        );
        assert_eq!(
            build_match_query("site:example.com"),
            Some("site* example* com*".to_owned())
        );
        assert_eq!(
            build_match_query("^anchor ^term*"),
            Some("anchor* term*".to_owned())
        );
        assert_eq!(build_match_query("a - b"), Some("a* b*".to_owned()));
    }

    #[test]
    fn duplicate_terms_are_deduplicated_and_case_folded() {
        assert_eq!(
            build_match_query("RUST rust Rust_2 rust"),
            Some("rust* rust_2*".to_owned())
        );
    }
}
