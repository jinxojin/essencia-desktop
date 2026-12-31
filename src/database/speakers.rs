//! Local Voice ID speaker profiles and per-tape attributed segments
//! (migration `0010_tape_speakers.sql`, Desktop ADR-0011).
//!
//! Pure Layer 3 persistence: zero `essencia_core` imports (boundary rule).
//! Orchestration that combines `rename_speaker_in_segments` + transcript
//! materialization lives in `crate::services::store`.

use sqlx::Row;
use sqlx::sqlite::SqliteTransaction;

use super::{Database, DbError};

/// Raw `speaker_profiles` row.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DbSpeakerProfile {
    pub id: String,
    pub display_name: String,
    pub is_self: bool,
    pub embedding_blob: Vec<u8>,
    pub sample_count: u32,
    pub hlc: String,
    pub device_id: String,
    pub deleted: bool,
    pub updated_at: String,
}

/// Raw `tape_segments` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbTapeSegment {
    pub seq: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub cluster_id: u32,
    pub speaker_profile_id: Option<String>,
    pub speaker_label: String,
    pub text: String,
}

fn protocol_err(msg: &str) -> DbError {
    DbError::Sqlx(sqlx::Error::Protocol(msg.to_owned()))
}

impl Database {
    /// Lists active (`deleted = 0`) speaker profiles ordered by `is_self DESC`,
    /// then `display_name COLLATE NOCASE`.
    pub async fn list_speaker_profiles(&self) -> Result<Vec<DbSpeakerProfile>, DbError> {
        let rows = sqlx::query(
            "SELECT id, display_name, is_self, embedding_blob, sample_count, \
             hlc, device_id, deleted, updated_at \
             FROM speaker_profiles \
             WHERE deleted = 0 \
             ORDER BY is_self DESC, display_name COLLATE NOCASE",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(DbSpeakerProfile {
                    id: row.try_get("id")?,
                    display_name: row.try_get("display_name")?,
                    is_self: row.try_get::<i64, _>("is_self")? != 0,
                    embedding_blob: row.try_get("embedding_blob")?,
                    sample_count: u32::try_from(row.try_get::<i64, _>("sample_count")?.max(0))
                        .unwrap_or(1),
                    hlc: row.try_get("hlc")?,
                    device_id: row.try_get("device_id")?,
                    deleted: row.try_get::<i64, _>("deleted")? != 0,
                    updated_at: row.try_get("updated_at")?,
                })
            })
            .collect()
    }

    /// Inserts or updates a speaker profile. When `is_self` is true, clears
    /// `is_self = 0` on any prior self profile in the same transaction.
    pub async fn upsert_speaker_profile(
        &self,
        id: &str,
        display_name: &str,
        is_self: bool,
        embedding_bytes: &[u8],
        sample_count: u32,
        now: &str,
    ) -> Result<(), DbError> {
        let id = id.trim();
        let display_name = display_name.trim();
        if id.is_empty() {
            return Err(protocol_err("speaker id is blank"));
        }
        if display_name.is_empty() {
            return Err(protocol_err("speaker display name is blank"));
        }
        let mut tx = self.pool.begin().await?;
        if is_self {
            sqlx::query("UPDATE speaker_profiles SET is_self = 0 WHERE is_self = 1 AND id != ?")
                .bind(id)
                .execute(tx.as_mut())
                .await?;
        }
        sqlx::query(
            "INSERT INTO speaker_profiles \
             (id, display_name, is_self, embedding_blob, sample_count, deleted, updated_at) \
             VALUES (?, ?, ?, ?, ?, 0, ?) \
             ON CONFLICT(id) DO UPDATE SET \
             display_name = excluded.display_name, \
             is_self = excluded.is_self, \
             embedding_blob = excluded.embedding_blob, \
             sample_count = excluded.sample_count, \
             deleted = 0, \
             updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(display_name)
        .bind(i64::from(is_self))
        .bind(embedding_bytes)
        .bind(i64::from(sample_count.max(1)))
        .bind(now)
        .execute(tx.as_mut())
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Trims and renames an active speaker profile, rejecting blank names.
    pub async fn rename_speaker_profile(
        &self,
        id: &str,
        new_display_name: &str,
        now: &str,
    ) -> Result<bool, DbError> {
        let trimmed = new_display_name.trim();
        if trimmed.is_empty() {
            return Err(protocol_err("speaker display name is blank"));
        }
        let result = sqlx::query(
            "UPDATE speaker_profiles SET display_name = ?, updated_at = ? \
             WHERE id = ? AND deleted = 0",
        )
        .bind(trimmed)
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Soft-deletes a speaker profile and zeroes its voiceprint bytes (`X''`)
    /// immediately.
    pub async fn delete_speaker_profile(&self, id: &str, now: &str) -> Result<bool, DbError> {
        let result = sqlx::query(
            "UPDATE speaker_profiles \
             SET deleted = 1, is_self = 0, embedding_blob = X'', updated_at = ? \
             WHERE id = ? AND deleted = 0",
        )
        .bind(now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Lists attributed segments for one capture inside an open transaction.
    pub async fn list_tape_segments_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
    ) -> Result<Vec<DbTapeSegment>, DbError> {
        let rows = sqlx::query(
            "SELECT seq, start_ms, end_ms, cluster_id, speaker_profile_id, speaker_label, text \
             FROM tape_segments WHERE capture_id = ? ORDER BY seq ASC",
        )
        .bind(capture_id)
        .fetch_all(tx.as_mut())
        .await?;
        rows.iter()
            .map(|row| {
                Ok(DbTapeSegment {
                    seq: row.try_get::<i64, _>("seq")? as u32,
                    start_ms: row.try_get::<i64, _>("start_ms")? as u64,
                    end_ms: row.try_get::<i64, _>("end_ms")? as u64,
                    cluster_id: row.try_get::<i64, _>("cluster_id")? as u32,
                    speaker_profile_id: row.try_get("speaker_profile_id")?,
                    speaker_label: row.try_get("speaker_label")?,
                    text: row.try_get("text")?,
                })
            })
            .collect()
    }

    /// Lists attributed segments for one capture ordered by `seq ASC`.
    pub async fn list_tape_segments(
        &self,
        capture_id: &str,
    ) -> Result<Vec<DbTapeSegment>, DbError> {
        let mut tx = self.pool.begin().await?;
        let out = self.list_tape_segments_tx(&mut tx, capture_id).await?;
        tx.commit().await?;
        Ok(out)
    }

    /// Replaces all attributed segments for one capture inside an open transaction.
    pub async fn replace_tape_segments_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
        segments: &[DbTapeSegment],
    ) -> Result<(), DbError> {
        sqlx::query("DELETE FROM tape_segments WHERE capture_id = ?")
            .bind(capture_id)
            .execute(tx.as_mut())
            .await?;
        for seg in segments {
            sqlx::query(
                "INSERT INTO tape_segments \
                 (capture_id, seq, start_ms, end_ms, cluster_id, speaker_profile_id, \
                  speaker_label, text) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(capture_id)
            .bind(i64::from(seg.seq))
            .bind(seg.start_ms as i64)
            .bind(seg.end_ms as i64)
            .bind(i64::from(seg.cluster_id))
            .bind(seg.speaker_profile_id.as_deref())
            .bind(&seg.speaker_label)
            .bind(&seg.text)
            .execute(tx.as_mut())
            .await?;
        }
        Ok(())
    }

    /// Replaces all attributed segments for one capture transactionally.
    pub async fn replace_tape_segments(
        &self,
        capture_id: &str,
        segments: &[DbTapeSegment],
    ) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        self.replace_tape_segments_tx(&mut tx, capture_id, segments)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Replaces all attributed segments for one capture AND re-materializes
    /// `captures.transcript` (with its `0009` FTS5 row) in one transaction —
    /// the atomic write behind tape speaker rename / merge / link (ADR-0011
    /// Slice 3): segments and transcript can never drift apart.
    pub async fn replace_tape_segments_with_transcript(
        &self,
        capture_id: &str,
        segments: &[DbTapeSegment],
        transcript: &str,
    ) -> Result<(), DbError> {
        let mut tx = self.pool.begin().await?;
        self.replace_tape_segments_tx(&mut tx, capture_id, segments)
            .await?;
        self.set_capture_transcript_tx(&mut tx, capture_id, transcript)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Updates `captures.transcript` and rebuilds its `0009` FTS5 row inside
    /// the caller's open transaction.
    pub async fn set_capture_transcript_tx(
        &self,
        tx: &mut SqliteTransaction<'_>,
        capture_id: &str,
        transcript: &str,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE captures SET transcript = ? WHERE capture_id = ?")
            .bind(transcript)
            .bind(capture_id)
            .execute(tx.as_mut())
            .await?;
        self.refresh_capture_fts_tx(tx, capture_id).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn seed_capture(db: &Database, capture_id: &str) {
        sqlx::query(
            "INSERT INTO captures (capture_id, source_id, kind, title) \
             VALUES (?, 'local', 'voice', 'Tape')",
        )
        .bind(capture_id)
        .execute(db.pool())
        .await
        .unwrap();
    }

    fn segment(seq: u32, cluster_id: u32, label: &str, text: &str) -> DbTapeSegment {
        DbTapeSegment {
            seq,
            start_ms: u64::from(seq) * 5_000,
            end_ms: u64::from(seq) * 5_000 + 4_000,
            cluster_id,
            speaker_profile_id: None,
            speaker_label: label.to_owned(),
            text: text.to_owned(),
        }
    }

    #[tokio::test]
    async fn replace_segments_with_transcript_updates_capture_and_fts() {
        let db = Database::connect_in_memory().await.unwrap();
        seed_capture(&db, "cap-1").await;
        let segments = vec![
            segment(0, 0, "Alice", "hi"),
            segment(1, 1, "Bob", "hello there"),
        ];
        db.replace_tape_segments_with_transcript(
            "cap-1",
            &segments,
            "[00:00] Alice: hi\n[00:05] Bob: hello there",
        )
        .await
        .unwrap();

        let stored = db.list_tape_segments("cap-1").await.unwrap();
        assert_eq!(stored, segments);

        let transcript: (Option<String>,) =
            sqlx::query_as("SELECT transcript FROM captures WHERE capture_id = ?")
                .bind("cap-1")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(
            transcript.0.as_deref(),
            Some("[00:00] Alice: hi\n[00:05] Bob: hello there")
        );

        let hits: (i64,) =
            sqlx::query_as("SELECT count(*) FROM captures_fts WHERE captures_fts MATCH 'hello'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(hits.0, 1, "FTS row rebuilt from the new transcript");
    }

    #[tokio::test]
    async fn replace_segments_with_transcript_replaces_previous_rows() {
        let db = Database::connect_in_memory().await.unwrap();
        seed_capture(&db, "cap-2").await;
        db.replace_tape_segments("cap-2", &[segment(0, 0, "Alice", "old")])
            .await
            .unwrap();
        let renamed = vec![segment(0, 0, "Alicia", "old")];
        db.replace_tape_segments_with_transcript("cap-2", &renamed, "[00:00] Alicia: old")
            .await
            .unwrap();
        let stored = db.list_tape_segments("cap-2").await.unwrap();
        assert_eq!(stored, renamed);
        assert_eq!(stored.len(), 1);
    }
}
