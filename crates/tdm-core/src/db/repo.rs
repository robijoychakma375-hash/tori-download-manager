use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::db::migrations::{
    inspect_orphan_parity, migrate_database, MigrationOptions, MigrationReport, OrphanParityReport,
};
use crate::error::{EngineError, Result};
use crate::types::{ChunkRecord, DownloadJob, JobState, JobType, Priority};
use crate::v2::error::FailureInfo;
use crate::v2::plan::TaskPlan;
use crate::v2::state::{RunId, TaskStage};
use crate::v2::task::DownloadTaskV2;

/// Additive V2 metadata update applied to an existing `downloads` row without breaking
/// legacy `v1.0.9` columns.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskV2PersistencePatch {
    pub v2_stage: Option<TaskStage>,
    pub task_plan: Option<TaskPlan>,
    pub failure_info: Option<Option<FailureInfo>>,
    pub resume_policy: Option<String>,
    pub max_connections: Option<u8>,
    pub collision_policy: Option<String>,
    pub temp_dir: Option<String>,
    pub progress_seq: Option<u64>,
    pub run_id: Option<RunId>,
}

/// Persistent audit checkpoint stored in the additive `task_processing_steps` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessingStepRecord {
    pub download_id: String,
    pub step_order: i32,
    pub step_kind: String,
    pub status: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_message: Option<String>,
}

/// Metadata Cache v3 row persisted in `format_metadata_cache` (Gate 38.2 Phase 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheV3Record {
    pub cache_key: String,
    pub platform: String,
    pub video_id: String,
    pub canonical_url: String,
    pub metadata_json: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_accessed_at: i64,
    pub extractor_version: Option<String>,
    pub resource_kind: Option<String>,
    pub auth_scope: String,
    pub discovery_options_hash: Option<String>,
}

/// Parameterized lookup filter for Metadata Cache v3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheV3LookupRequest {
    pub cache_key: String,
    pub expected_resource_kind: Option<String>,
    pub expected_extractor_version: Option<String>,
    pub expected_options_hash: Option<String>,
    pub auth_scope: String,
}

/// Structured outcome of a Metadata Cache v3 lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheV3LookupResult {
    Hit(Box<CacheV3Record>),
    Miss,
    ExpiredEvicted,
    VersionInvalidated,
    CorruptEvicted,
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let (db, _) = Self::open_with_options(path, &MigrationOptions::default())?;
        Ok(db)
    }

    /// Opens an on-disk SQLite database with explicit migration options (pre-migration snapshots,
    /// production directory guard, and deterministic rollback testing).
    pub fn open_with_options<P: AsRef<Path>>(
        path: P,
        options: &MigrationOptions,
    ) -> Result<(Self, MigrationReport)> {
        let mut conn = Connection::open(path.as_ref())?;
        let report = migrate_database(&mut conn, Some(path.as_ref()), options)?;
        Ok((
            Self {
                conn: Arc::new(Mutex::new(conn)),
            },
            report,
        ))
    }

    pub fn open_in_memory() -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        crate::db::schema::initialize_database(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| EngineError::Other("SQLite connection mutex poisoned".to_string()))
    }

    pub fn with_conn<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&Connection) -> rusqlite::Result<R>,
    {
        let conn = self.lock_conn()?;
        Ok(f(&conn)?)
    }

    pub fn schema_version(&self) -> Result<i32> {
        let conn = self.lock_conn()?;
        let v: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Ok(v)
    }

    pub fn recorded_migrations(&self) -> Result<Vec<i32>> {
        let conn = self.lock_conn()?;
        let mut stmt =
            conn.prepare("SELECT version FROM schema_migrations ORDER BY version ASC")?;
        let rows = stmt.query_map([], |r| r.get::<_, i32>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn inspect_orphan_parity(&self) -> Result<OrphanParityReport> {
        let conn = self.lock_conn()?;
        inspect_orphan_parity(&conn)
    }

    /// Runs an arbitrary atomic `BEGIN IMMEDIATE` transaction closure safely.
    pub fn with_immediate_transaction<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&rusqlite::Transaction<'_>) -> Result<R>,
    {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn insert_job(&self, job: &DownloadJob) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO downloads (
                id, url, resolved_url, filename, target_path, temp_path,
                total_bytes, downloaded_bytes, state, job_type, priority, etag,
                last_modified, is_resumable, chunk_count, error_message,
                created_at, updated_at, thumbnail_url, referer, user_agent, scheduled_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
            params![
                job.id,
                job.url,
                job.resolved_url,
                job.filename,
                job.target_path,
                job.temp_path,
                job.total_bytes,
                job.downloaded_bytes,
                job.state.as_str(),
                job.job_type.as_str(),
                job.priority.as_str(),
                job.etag,
                job.last_modified,
                job.is_resumable as i32,
                job.chunk_count,
                job.error_message,
                job.created_at.to_rfc3339(),
                job.updated_at.to_rfc3339(),
                job.thumbnail_url,
                job.referer,
                job.user_agent,
                job.scheduled_at.map(|t| t.to_rfc3339()),
            ],
        )?;
        Ok(())
    }

    pub fn update_job_state(
        &self,
        id: &str,
        state: JobState,
        error_message: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE downloads SET state = ?1, error_message = ?2, updated_at = ?3 WHERE id = ?4",
            params![state.as_str(), error_message, now, id],
        )?;
        Ok(())
    }

    /// Synchronize filename and target_path when post-processing/muxing changes container extension.
    pub fn update_job_location(&self, id: &str, filename: &str, target_path: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE downloads SET filename = ?1, target_path = ?2, updated_at = ?3 WHERE id = ?4",
            params![filename, target_path, now, id],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_probe_metadata(
        &self,
        id: &str,
        resolved_url: Option<&str>,
        total_bytes: Option<u64>,
        etag: Option<&str>,
        last_modified: Option<&str>,
        is_resumable: bool,
        chunk_count: usize,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE downloads SET
                resolved_url = ?1,
                total_bytes = ?2,
                etag = ?3,
                last_modified = ?4,
                is_resumable = ?5,
                chunk_count = ?6,
                updated_at = ?7
             WHERE id = ?8",
            params![
                resolved_url,
                total_bytes,
                etag,
                last_modified,
                is_resumable as i32,
                chunk_count,
                now,
                id,
            ],
        )?;
        Ok(())
    }

    pub fn save_chunks(&self, chunks: &[ChunkRecord]) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        for chunk in chunks {
            let start_byte = (chunk.start_byte.min(i64::MAX as u64)) as i64;
            let end_byte = (chunk.end_byte.min(i64::MAX as u64)) as i64;
            let written_bytes = (chunk.written_bytes.min(i64::MAX as u64)) as i64;
            tx.execute(
                "INSERT INTO download_chunks (
                    download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(download_id, chunk_index) DO UPDATE SET
                    start_byte = excluded.start_byte,
                    end_byte = excluded.end_byte,
                    written_bytes = excluded.written_bytes,
                    is_complete = excluded.is_complete",
                params![
                    chunk.download_id,
                    chunk.chunk_index,
                    start_byte,
                    end_byte,
                    written_bytes,
                    chunk.is_complete as i32,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_chunks(&self, download_id: &str) -> Result<Vec<ChunkRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete
             FROM download_chunks
             WHERE download_id = ?1
             ORDER BY chunk_index ASC",
        )?;

        let rows = stmt.query_map(params![download_id], |row| {
            Ok(ChunkRecord {
                id: Some(row.get(0)?),
                download_id: row.get(1)?,
                chunk_index: row.get(2)?,
                start_byte: row.get(3)?,
                end_byte: row.get(4)?,
                written_bytes: row.get(5)?,
                is_complete: row.get::<_, i32>(6)? != 0,
            })
        })?;

        let mut chunks = Vec::new();
        for r in rows {
            chunks.push(r?);
        }
        Ok(chunks)
    }

    pub fn update_chunk_progress(
        &self,
        download_id: &str,
        chunk_index: usize,
        written_bytes: u64,
        is_complete: bool,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE download_chunks
             SET written_bytes = ?1, is_complete = ?2
             WHERE download_id = ?3 AND chunk_index = ?4",
            params![written_bytes, is_complete as i32, download_id, chunk_index],
        )?;
        Ok(())
    }

    pub fn update_downloaded_bytes(&self, id: &str, downloaded_bytes: u64) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE downloads SET downloaded_bytes = ?1, updated_at = ?2 WHERE id = ?3",
            params![downloaded_bytes, now, id],
        )?;
        Ok(())
    }

    /// Atomically replaces persisted chunk records and updates `downloaded_bytes` inside one
    /// `BEGIN IMMEDIATE` transaction so chunk state and progress counters never diverge.
    pub fn persist_transfer_checkpoint(
        &self,
        download_id: &str,
        chunks: &[ChunkRecord],
        downloaded_bytes: u64,
    ) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = Utc::now().to_rfc3339();

        tx.execute(
            "DELETE FROM download_chunks WHERE download_id = ?1",
            params![download_id],
        )?;
        for chunk in chunks {
            let start_byte = (chunk.start_byte.min(i64::MAX as u64)) as i64;
            let end_byte = (chunk.end_byte.min(i64::MAX as u64)) as i64;
            let written_bytes = (chunk.written_bytes.min(i64::MAX as u64)) as i64;
            tx.execute(
                "INSERT INTO download_chunks (
                    download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    download_id,
                    chunk.chunk_index,
                    start_byte,
                    end_byte,
                    written_bytes,
                    chunk.is_complete as i32,
                ],
            )?;
        }

        let dl_i64 = (downloaded_bytes.min(i64::MAX as u64)) as i64;
        tx.execute(
            "UPDATE downloads SET downloaded_bytes = ?1, updated_at = ?2 WHERE id = ?3",
            params![dl_i64, now, download_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Populates missing HTTP entity validators (`etag` / `last_modified`) captured during
    /// transfer startup without overwriting already-pinned validators.
    pub fn update_entity_validators(
        &self,
        id: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<()> {
        if etag.is_none() && last_modified.is_none() {
            return Ok(());
        }
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE downloads SET
                etag = COALESCE(etag, ?1),
                last_modified = COALESCE(last_modified, ?2),
                updated_at = ?3
             WHERE id = ?4",
            params![etag, last_modified, now, id],
        )?;
        Ok(())
    }

    pub fn update_thumbnail_url(&self, id: &str, thumbnail_url: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE downloads SET thumbnail_url = ?1, updated_at = ?2 WHERE id = ?3",
            params![thumbnail_url, now, id],
        )?;
        Ok(())
    }

    pub fn get_job(&self, id: &str) -> Result<Option<DownloadJob>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT
                id, url, resolved_url, filename, target_path, temp_path,
                total_bytes, downloaded_bytes, state, job_type, priority, etag,
                last_modified, is_resumable, chunk_count, error_message,
                created_at, updated_at, thumbnail_url, referer, user_agent, scheduled_at
             FROM downloads WHERE id = ?1",
        )?;

        let job = stmt
            .query_row(params![id], |row| {
                let state_str: String = row.get(8)?;
                let job_type_str: String = row.get(9)?;
                let priority_str: String = row
                    .get::<_, Option<String>>(10)?
                    .unwrap_or_else(|| "normal".to_string());
                let created_str: String = row.get(16)?;
                let updated_str: String = row.get(17)?;

                Ok(DownloadJob {
                    id: row.get(0)?,
                    url: row.get(1)?,
                    resolved_url: row.get(2)?,
                    filename: row.get(3)?,
                    target_path: row.get(4)?,
                    temp_path: row.get(5)?,
                    total_bytes: row.get(6)?,
                    downloaded_bytes: row.get(7)?,
                    state: state_str.parse().unwrap_or(JobState::Failed),
                    job_type: job_type_str.parse().unwrap_or(JobType::HttpFile),
                    priority: priority_str.parse().unwrap_or(Priority::Normal),
                    etag: row.get(11)?,
                    last_modified: row.get(12)?,
                    is_resumable: row.get::<_, i32>(13)? != 0,
                    chunk_count: row.get(14)?,
                    error_message: row.get(15)?,
                    created_at: chrono::DateTime::parse_from_rfc3339(&created_str)
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now()),
                    updated_at: chrono::DateTime::parse_from_rfc3339(&updated_str)
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now()),
                    thumbnail_url: row.get(18).ok().flatten(),
                    referer: row.get(19).ok().flatten(),
                    user_agent: row.get(20).ok().flatten(),
                    scheduled_at: row
                        .get::<_, Option<String>>(21)
                        .ok()
                        .flatten()
                        .and_then(|s| {
                            chrono::DateTime::parse_from_rfc3339(&s)
                                .ok()
                                .map(|dt| dt.with_timezone(&Utc))
                        }),
                })
            })
            .optional()?;

        Ok(job)
    }

    pub fn get_next_queued_job(&self) -> Result<Option<DownloadJob>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT
                id, url, resolved_url, filename, target_path, temp_path,
                total_bytes, downloaded_bytes, state, job_type, priority, etag,
                last_modified, is_resumable, chunk_count, error_message,
                created_at, updated_at, thumbnail_url, referer, user_agent, scheduled_at
             FROM downloads
             WHERE state = 'queued'
             ORDER BY
                CASE priority
                    WHEN 'high' THEN 1
                    WHEN 'normal' THEN 2
                    WHEN 'low' THEN 3
                    ELSE 4
                END ASC,
                created_at ASC
             LIMIT 1",
        )?;

        let job = stmt
            .query_row([], |row| {
                let state_str: String = row.get(8)?;
                let job_type_str: String = row.get(9)?;
                let priority_str: String = row
                    .get::<_, Option<String>>(10)?
                    .unwrap_or_else(|| "normal".to_string());
                let created_str: String = row.get(16)?;
                let updated_str: String = row.get(17)?;

                Ok(DownloadJob {
                    id: row.get(0)?,
                    url: row.get(1)?,
                    resolved_url: row.get(2)?,
                    filename: row.get(3)?,
                    target_path: row.get(4)?,
                    temp_path: row.get(5)?,
                    total_bytes: row.get(6)?,
                    downloaded_bytes: row.get(7)?,
                    state: state_str.parse().unwrap_or(JobState::Queued),
                    job_type: job_type_str.parse().unwrap_or(JobType::HttpFile),
                    priority: priority_str.parse().unwrap_or(Priority::Normal),
                    etag: row.get(11)?,
                    last_modified: row.get(12)?,
                    is_resumable: row.get(13)?,
                    chunk_count: row.get::<_, i64>(14)? as usize,
                    error_message: row.get(15)?,
                    created_at: chrono::DateTime::parse_from_rfc3339(&created_str)
                        .map(|dt| dt.with_timezone(&chrono::Utc))
                        .unwrap_or_else(|_| chrono::Utc::now()),
                    updated_at: chrono::DateTime::parse_from_rfc3339(&updated_str)
                        .map(|dt| dt.with_timezone(&chrono::Utc))
                        .unwrap_or_else(|_| chrono::Utc::now()),
                    thumbnail_url: row.get(18).ok().flatten(),
                    referer: row.get(19).ok().flatten(),
                    user_agent: row.get(20).ok().flatten(),
                    scheduled_at: row
                        .get::<_, Option<String>>(21)
                        .ok()
                        .flatten()
                        .and_then(|s| {
                            chrono::DateTime::parse_from_rfc3339(&s)
                                .ok()
                                .map(|dt| dt.with_timezone(&Utc))
                        }),
                })
            })
            .optional()?;

        Ok(job)
    }

    pub fn list_jobs(&self) -> Result<Vec<DownloadJob>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT
                id, url, resolved_url, filename, target_path, temp_path,
                total_bytes, downloaded_bytes, state, job_type, priority, etag,
                last_modified, is_resumable, chunk_count, error_message,
                created_at, updated_at, thumbnail_url, referer, user_agent, scheduled_at
             FROM downloads
             ORDER BY created_at DESC",
        )?;

        let rows = stmt.query_map([], |row| {
            let state_str: String = row.get(8)?;
            let job_type_str: String = row.get(9)?;
            let priority_str: String = row
                .get::<_, Option<String>>(10)?
                .unwrap_or_else(|| "normal".to_string());
            let created_str: String = row.get(16)?;
            let updated_str: String = row.get(17)?;

            Ok(DownloadJob {
                id: row.get(0)?,
                url: row.get(1)?,
                resolved_url: row.get(2)?,
                filename: row.get(3)?,
                target_path: row.get(4)?,
                temp_path: row.get(5)?,
                total_bytes: row.get(6)?,
                downloaded_bytes: row.get(7)?,
                state: state_str.parse().unwrap_or(JobState::Failed),
                job_type: job_type_str.parse().unwrap_or(JobType::HttpFile),
                priority: priority_str.parse().unwrap_or(Priority::Normal),
                etag: row.get(11)?,
                last_modified: row.get(12)?,
                is_resumable: row.get::<_, i32>(13)? != 0,
                chunk_count: row.get(14)?,
                error_message: row.get(15)?,
                created_at: chrono::DateTime::parse_from_rfc3339(&created_str)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
                updated_at: chrono::DateTime::parse_from_rfc3339(&updated_str)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
                thumbnail_url: row.get(18).ok().flatten(),
                referer: row.get(19).ok().flatten(),
                user_agent: row.get(20).ok().flatten(),
                scheduled_at: row
                    .get::<_, Option<String>>(21)
                    .ok()
                    .flatten()
                    .and_then(|s| {
                        chrono::DateTime::parse_from_rfc3339(&s)
                            .ok()
                            .map(|dt| dt.with_timezone(&Utc))
                    }),
            })
        })?;

        let mut jobs = Vec::new();
        for r in rows {
            jobs.push(r?);
        }
        Ok(jobs)
    }

    pub fn reset_job_for_restart(&self, download_id: &str) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM download_chunks WHERE download_id = ?1",
            params![download_id],
        )?;
        tx.execute(
            "UPDATE downloads SET downloaded_bytes = 0, state = 'queued', error_message = NULL WHERE id = ?1",
            params![download_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_job(&self, download_id: &str) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM download_chunks WHERE download_id = ?1",
            params![download_id],
        )?;
        tx.execute("DELETE FROM downloads WHERE id = ?1", params![download_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn split_chunk(
        &self,
        download_id: &str,
        original_chunk_index: usize,
        new_chunk_index: usize,
        new_end_for_original: u64,
        split_start: u64,
        original_end: u64,
    ) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        // 1. Truncate the original chunk's end_byte
        tx.execute(
            "UPDATE download_chunks SET end_byte = ?1 WHERE download_id = ?2 AND chunk_index = ?3",
            params![new_end_for_original, download_id, original_chunk_index],
        )?;

        // 2. Insert the new chunk starting after the new end
        tx.execute(
            "INSERT INTO download_chunks (
                download_id, chunk_index, start_byte, end_byte, written_bytes, is_complete
            ) VALUES (?1, ?2, ?3, ?4, 0, 0)",
            params![download_id, new_chunk_index, split_start, original_end],
        )?;

        // 3. Update chunk_count in downloads
        tx.execute(
            "UPDATE downloads SET chunk_count = chunk_count + 1 WHERE id = ?1",
            params![download_id],
        )?;

        tx.commit()?;
        Ok(())
    }

    pub fn update_priority(&self, download_id: &str, priority: Priority) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE downloads SET priority = ?1, updated_at = ?2 WHERE id = ?3",
            params![priority.as_str(), now, download_id],
        )?;
        Ok(())
    }

    pub fn reconcile_on_startup(&self) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();

        // 0. Synchronize downloads.downloaded_bytes from chunk progress so interrupted multi-chunk
        // downloads always reflect their exact persisted byte count after a crash or restart.
        conn.execute(
            "UPDATE downloads
             SET downloaded_bytes = (
                 SELECT COALESCE(SUM(written_bytes), 0)
                 FROM download_chunks
                 WHERE download_chunks.download_id = downloads.id
             )
             WHERE state IN ('downloading', 'probing', 'pausing', 'verifying', 'paused', 'failed')
               AND EXISTS (
                 SELECT 1 FROM download_chunks
                 WHERE download_chunks.download_id = downloads.id AND written_bytes > 0
             )",
            [],
        )?;

        // 1. Any job that was actively downloading, probing or pausing when the process terminated
        // should be safely marked as Paused so the user or scheduler can resume without false completed state.
        conn.execute(
            "UPDATE downloads
             SET state = 'paused'
             WHERE state IN ('downloading', 'probing', 'pausing', 'verifying')",
            [],
        )?;

        // 2. Overdue catch-up policy: any scheduled job whose scheduled time arrived while offline
        // transitions to queued to become immediately eligible for execution.
        conn.execute(
            "UPDATE downloads
             SET state = 'queued', updated_at = ?1
             WHERE state = 'scheduled' AND scheduled_at IS NOT NULL AND scheduled_at <= ?1",
            params![now],
        )?;

        // 3. Gate 38.7 V2 startup crash reconciliation:
        // Interrupted network stages -> PAUSED; interrupted processing/verifying/finalizing -> FAILED (never COMPLETED)
        let _ = crate::v2::reconcile_v2_startup_states(&conn);

        Ok(())
    }

    pub fn update_job_scheduled_at(
        &self,
        id: &str,
        scheduled_at: Option<chrono::DateTime<Utc>>,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        let sched_str = scheduled_at.map(|t| t.to_rfc3339());
        let new_state = if scheduled_at.is_some() {
            JobState::Scheduled.as_str()
        } else {
            JobState::Queued.as_str()
        };

        conn.execute(
            "UPDATE downloads
             SET scheduled_at = ?1, state = ?2, updated_at = ?3
             WHERE id = ?4",
            params![sched_str, new_state, now, id],
        )?;
        Ok(())
    }

    pub fn get_earliest_scheduled_time(&self) -> Result<Option<chrono::DateTime<Utc>>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT scheduled_at FROM downloads
             WHERE state = 'scheduled' AND scheduled_at IS NOT NULL
             ORDER BY scheduled_at ASC
             LIMIT 1",
        )?;

        let res = stmt
            .query_row([], |row| {
                let s: String = row.get(0)?;
                Ok(s)
            })
            .optional()?;

        Ok(res.and_then(|s| {
            chrono::DateTime::parse_from_rfc3339(&s)
                .ok()
                .map(|dt| dt.with_timezone(&Utc))
        }))
    }

    pub fn admit_due_scheduled_jobs(&self, now: chrono::DateTime<Utc>) -> Result<Vec<String>> {
        let conn = self.lock_conn()?;
        let now_str = now.to_rfc3339();

        let mut stmt = conn.prepare(
            "SELECT id FROM downloads
             WHERE state = 'scheduled' AND scheduled_at IS NOT NULL AND scheduled_at <= ?1
             ORDER BY
                CASE priority
                    WHEN 'high' THEN 1
                    WHEN 'normal' THEN 2
                    WHEN 'low' THEN 3
                    ELSE 4
                END ASC,
                scheduled_at ASC,
                created_at ASC",
        )?;

        let rows = stmt.query_map(params![now_str], |row| row.get::<_, String>(0))?;
        let ids: Vec<String> = rows.filter_map(|r| r.ok()).collect();

        if !ids.is_empty() {
            let mut update_stmt = conn.prepare(
                "UPDATE downloads
                 SET state = 'queued', updated_at = ?1
                 WHERE id = ?2 AND state = 'scheduled'",
            )?;
            for id in &ids {
                let _ = update_stmt.execute(params![now_str, id]);
            }
        }

        Ok(ids)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT value FROM engine_settings WHERE key = ?1")?;
        let mut rows = stmt.query(params![key])?;
        if let Some(row) = rows.next()? {
            let val: String = row.get(0)?;
            Ok(Some(val))
        } else {
            Ok(None)
        }
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO engine_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_all_settings(&self) -> Result<std::collections::HashMap<String, String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT key, value FROM engine_settings")?;
        let mut rows = stmt.query([])?;
        let mut map = std::collections::HashMap::new();
        while let Some(row) = rows.next()? {
            let k: String = row.get(0)?;
            let v: String = row.get(1)?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn delete_setting(&self, key: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM engine_settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    // ---------------------------------------------------------------------------
    // Format Metadata Cache
    // ---------------------------------------------------------------------------

    pub fn get_format_cache(
        &self,
        cache_key: &str,
    ) -> Result<Option<crate::resolver::models::MediaMetadata>> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();

        let mut stmt = conn.prepare(
            "SELECT metadata_json, expires_at FROM format_metadata_cache WHERE cache_key = ?1",
        )?;
        let mut rows = stmt.query(params![cache_key])?;

        if let Some(row) = rows.next()? {
            let json_str: String = row.get(0)?;
            let expires_at: i64 = row.get(1)?;

            if now >= expires_at {
                // Expired: prune lazily and return None
                drop(rows);
                drop(stmt);
                let _ = conn.execute(
                    "DELETE FROM format_metadata_cache WHERE cache_key = ?1",
                    params![cache_key],
                );
                return Ok(None);
            }

            // Update last_accessed_at for LRU tracking
            drop(rows);
            drop(stmt);
            let _ = conn.execute(
                "UPDATE format_metadata_cache SET last_accessed_at = ?1 WHERE cache_key = ?2",
                params![now, cache_key],
            );

            // Deserialization with corruption recovery
            match serde_json::from_str::<crate::resolver::models::MediaMetadata>(&json_str) {
                Ok(mut meta) => {
                    meta.is_cached = Some(true);
                    Ok(Some(meta))
                }
                Err(e) => {
                    tracing::warn!(
                        "Corrupt format cache JSON for key {}: {}. Evicting.",
                        cache_key,
                        e
                    );
                    let _ = conn.execute(
                        "DELETE FROM format_metadata_cache WHERE cache_key = ?1",
                        params![cache_key],
                    );
                    Ok(None)
                }
            }
        } else {
            Ok(None)
        }
    }

    pub fn set_format_cache(
        &self,
        cache_key: &str,
        platform: &str,
        video_id: &str,
        canonical_url: &str,
        metadata: &crate::resolver::models::MediaMetadata,
        ttl_secs: u64,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();
        let expires_at = now + (ttl_secs as i64);

        let sanitized = crate::resolver::cache::sanitize_for_cache(metadata);
        let json_str = serde_json::to_string(&sanitized).map_err(|e| {
            crate::error::EngineError::Other(format!("Failed to serialize metadata cache: {}", e))
        })?;

        conn.execute(
            "INSERT INTO format_metadata_cache (
                cache_key, platform, video_id, canonical_url, metadata_json, created_at, expires_at, last_accessed_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(cache_key) DO UPDATE SET
                canonical_url = ?4,
                metadata_json = ?5,
                expires_at = ?7,
                last_accessed_at = ?8",
            params![
                cache_key,
                platform,
                video_id,
                canonical_url,
                json_str,
                now,
                expires_at,
                now,
            ],
        )?;

        // Bounded capacity enforcement: purge expired and excess entries
        let _ = conn.execute(
            "DELETE FROM format_metadata_cache WHERE expires_at <= ?1",
            params![now],
        );

        let count: i64 = conn
            .query_row("SELECT count(*) FROM format_metadata_cache", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);

        if count > crate::resolver::cache::MAX_CACHE_ENTRIES as i64 {
            let excess = count - crate::resolver::cache::MAX_CACHE_ENTRIES as i64;
            let _ = conn.execute(
                "DELETE FROM format_metadata_cache WHERE cache_key IN (
                    SELECT cache_key FROM format_metadata_cache
                    ORDER BY last_accessed_at ASC
                    LIMIT ?1
                )",
                params![excess],
            );
        }

        Ok(())
    }

    pub fn invalidate_format_cache(&self, cache_key: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM format_metadata_cache WHERE cache_key = ?1",
            params![cache_key],
        )?;
        Ok(())
    }

    pub fn purge_expired_format_cache(&self) -> Result<usize> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();
        let n = conn.execute(
            "DELETE FROM format_metadata_cache WHERE expires_at <= ?1",
            params![now],
        )?;
        Ok(n)
    }

    pub fn format_cache_count(&self) -> Result<usize> {
        let conn = self.lock_conn()?;
        let count: usize =
            conn.query_row("SELECT count(*) FROM format_metadata_cache", [], |r| {
                r.get(0)
            })?;
        Ok(count)
    }

    // ---------------------------------------------------------------------------
    // Format Metadata Cache v3 (Gate 38.2 Phase 10)
    // ---------------------------------------------------------------------------

    /// Looks up a Metadata Cache v3 entry with strict TTL, auth-scope, resource-kind,
    /// extractor-version, discovery-options, and JSON integrity enforcement.
    pub fn get_format_cache_v3(&self, req: &CacheV3LookupRequest) -> Result<CacheV3LookupResult> {
        let conn = self.lock_conn()?;
        let now = Utc::now().timestamp();

        type CacheV3Row = (
            String,
            String,
            String,
            String,
            String,
            i64,
            i64,
            i64,
            Option<String>,
            Option<String>,
            String,
            Option<String>,
        );

        let row_opt: Option<CacheV3Row> = conn
            .query_row(
                "SELECT
                    cache_key, platform, video_id, canonical_url, metadata_json,
                    created_at, expires_at, last_accessed_at,
                    extractor_version, resource_kind, auth_scope, discovery_options_hash
                 FROM format_metadata_cache
                 WHERE cache_key = ?1",
                params![req.cache_key],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get::<_, Option<String>>(10)?
                            .unwrap_or_else(|| "public".to_string()),
                        r.get(11)?,
                    ))
                },
            )
            .optional()?;

        let Some((
            cache_key,
            platform,
            video_id,
            canonical_url,
            metadata_json,
            created_at,
            expires_at,
            last_accessed_at,
            extractor_version,
            resource_kind,
            auth_scope,
            discovery_options_hash,
        )) = row_opt
        else {
            return Ok(CacheV3LookupResult::Miss);
        };

        // 1. Strict auth_scope isolation (never leak private scope across callers).
        if auth_scope != req.auth_scope {
            return Ok(CacheV3LookupResult::Miss);
        }

        // 2. Expiration enforcement (lazy eviction).
        if now >= expires_at {
            let _ = conn.execute(
                "DELETE FROM format_metadata_cache WHERE cache_key = ?1",
                params![&cache_key],
            );
            return Ok(CacheV3LookupResult::ExpiredEvicted);
        }

        // 3. Resource-kind mismatch guard (playlist must never masquerade as single video).
        if let Some(ref expected_kind) = req.expected_resource_kind {
            if resource_kind.as_deref() != Some(expected_kind.as_str()) {
                return Ok(CacheV3LookupResult::Miss);
            }
        }

        // 4. Discovery options hash guard.
        if let Some(ref expected_opts) = req.expected_options_hash {
            if discovery_options_hash.as_deref() != Some(expected_opts.as_str()) {
                return Ok(CacheV3LookupResult::Miss);
            }
        }

        // 5. Extractor-version invalidation (DB3-09).
        if let Some(ref expected_ver) = req.expected_extractor_version {
            if extractor_version.as_deref() != Some(expected_ver.as_str()) {
                let _ = conn.execute(
                    "DELETE FROM format_metadata_cache WHERE cache_key = ?1",
                    params![&cache_key],
                );
                return Ok(CacheV3LookupResult::VersionInvalidated);
            }
        }

        // 6. Corrupt JSON detection and eviction (DB3-11).
        if serde_json::from_str::<serde_json::Value>(&metadata_json).is_err() {
            let _ = conn.execute(
                "DELETE FROM format_metadata_cache WHERE cache_key = ?1",
                params![&cache_key],
            );
            return Ok(CacheV3LookupResult::CorruptEvicted);
        }

        let _ = conn.execute(
            "UPDATE format_metadata_cache SET last_accessed_at = ?1 WHERE cache_key = ?2",
            params![now, &cache_key],
        );

        Ok(CacheV3LookupResult::Hit(Box::new(CacheV3Record {
            cache_key,
            platform,
            video_id,
            canonical_url,
            metadata_json,
            created_at,
            expires_at,
            last_accessed_at: now.max(last_accessed_at),
            extractor_version,
            resource_kind,
            auth_scope,
            discovery_options_hash,
        })))
    }

    /// Inserts or updates a Metadata Cache v3 entry atomically with bounded LRU capacity.
    /// Refuses to persist non-cacheable live/mix entries or zero-TTL entries.
    pub fn set_format_cache_v3(&self, record: &CacheV3Record, ttl_secs: u64) -> Result<bool> {
        if ttl_secs == 0 {
            return Ok(false);
        }
        if matches!(
            record.resource_kind.as_deref(),
            Some("live_stream") | Some("dynamic_mix_radio")
        ) {
            return Ok(false);
        }
        if record.auth_scope != "public" {
            // Never persist authenticated/private metadata globally into shared SQLite cache.
            return Ok(false);
        }
        // Reject malformed JSON before persistence.
        serde_json::from_str::<serde_json::Value>(&record.metadata_json).map_err(|e| {
            EngineError::Other(format!("Refusing to persist corrupt cache v3 JSON: {}", e))
        })?;

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = Utc::now().timestamp();
        let expires_at = now.saturating_add(ttl_secs as i64);

        tx.execute(
            "INSERT INTO format_metadata_cache (
                cache_key, platform, video_id, canonical_url, metadata_json,
                created_at, expires_at, last_accessed_at,
                extractor_version, resource_kind, auth_scope, discovery_options_hash
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(cache_key) DO UPDATE SET
                platform = excluded.platform,
                video_id = excluded.video_id,
                canonical_url = excluded.canonical_url,
                metadata_json = excluded.metadata_json,
                expires_at = excluded.expires_at,
                last_accessed_at = excluded.last_accessed_at,
                extractor_version = excluded.extractor_version,
                resource_kind = excluded.resource_kind,
                auth_scope = excluded.auth_scope,
                discovery_options_hash = excluded.discovery_options_hash",
            params![
                record.cache_key,
                record.platform,
                record.video_id,
                record.canonical_url,
                record.metadata_json,
                now,
                expires_at,
                now,
                record.extractor_version,
                record.resource_kind,
                record.auth_scope,
                record.discovery_options_hash,
            ],
        )?;

        let _ = tx.execute(
            "DELETE FROM format_metadata_cache WHERE expires_at <= ?1",
            params![now],
        );

        let count: i64 = tx
            .query_row("SELECT count(*) FROM format_metadata_cache", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);

        if count > crate::resolver::cache::MAX_CACHE_ENTRIES as i64 {
            let excess = count - crate::resolver::cache::MAX_CACHE_ENTRIES as i64;
            let _ = tx.execute(
                "DELETE FROM format_metadata_cache WHERE cache_key IN (
                    SELECT cache_key FROM format_metadata_cache
                    ORDER BY last_accessed_at ASC
                    LIMIT ?1
                )",
                params![excess],
            );
        }

        tx.commit()?;
        Ok(true)
    }

    // ---------------------------------------------------------------------------
    // Download System V2 Persistence & Legacy Compatibility Readers (Gate 38.1)
    // ---------------------------------------------------------------------------

    /// Reads a download row as `DownloadTaskV2`, combining legacy `v1.0.9` columns with
    /// optional V2 additive columns (`v2_stage`, `task_plan_json`, `failure_info_json`, `run_id`).
    pub fn get_task_v2(&self, id: &str) -> Result<Option<DownloadTaskV2>> {
        let Some(job) = self.get_job(id)? else {
            return Ok(None);
        };
        let mut task = DownloadTaskV2::from_legacy_job(&job)?;
        let conn = self.lock_conn()?;
        type TaskV2MetaRow = (Option<String>, Option<String>, Option<String>, Option<i64>);
        let meta: Option<TaskV2MetaRow> = conn
            .query_row(
                "SELECT v2_stage, task_plan_json, failure_info_json, run_id
                 FROM downloads WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        if let Some((stage_opt, plan_opt, fail_opt, run_opt)) = meta {
            if let Some(s) = stage_opt {
                if let Ok(parsed_stage) = s.parse::<TaskStage>() {
                    task.stage = parsed_stage;
                }
            }
            if let Some(plan_json) = plan_opt {
                if let Ok(plan) = serde_json::from_str::<TaskPlan>(&plan_json) {
                    task.compatibility_version = plan.plan_version();
                    task.resume_capability = plan.resume_capability();
                    task.max_retries = plan.retry_policy().max_retries;
                    task.processing_requirements = plan.output_plan().processing_steps.clone();
                    task.plan = Some(plan);
                }
            }
            if let Some(fail_json) = fail_opt {
                if let Ok(info) = serde_json::from_str::<FailureInfo>(&fail_json) {
                    task.failure_info = Some(info);
                }
            }
            if let Some(r_val) = run_opt {
                if r_val > 0 {
                    if let Some(run_id) = RunId::new(r_val as u64) {
                        task.run_id = run_id;
                    }
                }
            }
        }
        Ok(Some(task))
    }

    /// Lists all tasks projected into `DownloadTaskV2`, preserving historical `v1.0.9` rows cleanly.
    pub fn list_tasks_v2(&self) -> Result<Vec<DownloadTaskV2>> {
        let jobs = self.list_jobs()?;
        let mut out = Vec::with_capacity(jobs.len());
        for job in jobs {
            if let Some(task) = self.get_task_v2(&job.id)? {
                out.push(task);
            }
        }
        Ok(out)
    }

    /// Atomically persists V2 additive metadata columns for a task row (`BEGIN IMMEDIATE`).
    pub fn apply_task_v2_patch(&self, id: &str, patch: &TaskV2PersistencePatch) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = Utc::now().to_rfc3339();

        if let Some(stage) = patch.v2_stage {
            tx.execute(
                "UPDATE downloads SET v2_stage = ?1, updated_at = ?2 WHERE id = ?3",
                params![stage.as_str(), now, id],
            )?;
        }
        if let Some(ref plan) = patch.task_plan {
            let plan_json = serde_json::to_string(plan)
                .map_err(|e| EngineError::Other(format!("Failed to serialize TaskPlan: {}", e)))?;
            tx.execute(
                "UPDATE downloads SET task_plan_json = ?1, resume_policy = ?2, max_connections = ?3, collision_policy = ?4, temp_dir = ?5, updated_at = ?6 WHERE id = ?7",
                params![
                    plan_json,
                    plan.resume_capability().as_str(),
                    plan.max_connections() as i64,
                    plan.output_plan().collision_policy.as_str(),
                    plan.output_plan().temp_path.to_string_lossy().to_string(),
                    now,
                    id,
                ],
            )?;
        }
        if let Some(ref fail_opt) = patch.failure_info {
            let fail_json = match fail_opt {
                Some(info) => Some(serde_json::to_string(info).map_err(|e| {
                    EngineError::Other(format!("Failed to serialize FailureInfo: {}", e))
                })?),
                None => None,
            };
            tx.execute(
                "UPDATE downloads SET failure_info_json = ?1, updated_at = ?2 WHERE id = ?3",
                params![fail_json, now, id],
            )?;
        }
        if let Some(ref resume_policy) = patch.resume_policy {
            tx.execute(
                "UPDATE downloads SET resume_policy = ?1, updated_at = ?2 WHERE id = ?3",
                params![resume_policy, now, id],
            )?;
        }
        if let Some(max_conn) = patch.max_connections {
            tx.execute(
                "UPDATE downloads SET max_connections = ?1, updated_at = ?2 WHERE id = ?3",
                params![max_conn as i64, now, id],
            )?;
        }
        if let Some(ref collision) = patch.collision_policy {
            tx.execute(
                "UPDATE downloads SET collision_policy = ?1, updated_at = ?2 WHERE id = ?3",
                params![collision, now, id],
            )?;
        }
        if let Some(ref temp_dir) = patch.temp_dir {
            tx.execute(
                "UPDATE downloads SET temp_dir = ?1, updated_at = ?2 WHERE id = ?3",
                params![temp_dir, now, id],
            )?;
        }
        if let Some(seq) = patch.progress_seq {
            tx.execute(
                "UPDATE downloads SET progress_seq = ?1, updated_at = ?2 WHERE id = ?3",
                params![seq as i64, now, id],
            )?;
        }
        if let Some(run_id) = patch.run_id {
            tx.execute(
                "UPDATE downloads SET run_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![run_id.value() as i64, now, id],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    pub fn upsert_processing_step(&self, step: &ProcessingStepRecord) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO task_processing_steps (
                download_id, step_order, step_kind, status, started_at, finished_at, error_message
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(download_id, step_order) DO UPDATE SET
                step_kind = excluded.step_kind,
                status = excluded.status,
                started_at = excluded.started_at,
                finished_at = excluded.finished_at,
                error_message = excluded.error_message",
            params![
                step.download_id,
                step.step_order,
                step.step_kind,
                step.status,
                step.started_at,
                step.finished_at,
                step.error_message,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_processing_steps(&self, download_id: &str) -> Result<Vec<ProcessingStepRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT download_id, step_order, step_kind, status, started_at, finished_at, error_message
             FROM task_processing_steps
             WHERE download_id = ?1
             ORDER BY step_order ASC",
        )?;
        let rows = stmt.query_map(params![download_id], |r| {
            Ok(ProcessingStepRecord {
                download_id: r.get(0)?,
                step_order: r.get(1)?,
                step_kind: r.get(2)?,
                status: r.get(3)?,
                started_at: r.get(4)?,
                finished_at: r.get(5)?,
                error_message: r.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_task_snapshots_v2(&self) -> Result<Vec<crate::v2::progress::TaskSnapshotV2>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT
                id, filename, state, v2_stage, run_id, progress_seq,
                downloaded_bytes, total_bytes, is_resumable,
                error_message, created_at, updated_at
             FROM downloads
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let task_id: String = row.get(0)?;
            let filename: String = row.get(1)?;
            let legacy_state_str: String = row.get(2)?;
            let v2_stage_str: Option<String> = row.get(3)?;
            let run_id_val: Option<i64> = row.get(4)?;
            let progress_seq: Option<i64> = row.get(5)?;
            let downloaded_bytes: i64 = row.get(6)?;
            let total_bytes: Option<i64> = row.get(7)?;
            let is_resumable: i32 = row.get(8)?;
            let error_message: Option<String> = row.get(9)?;
            let created_at: String = row.get(10)?;
            let updated_at: String = row.get(11)?;

            let stage = if let Some(s) = v2_stage_str {
                s.parse::<crate::v2::state::TaskStage>()
                    .unwrap_or(crate::v2::state::TaskStage::Created)
            } else {
                let legacy_state = legacy_state_str
                    .parse::<crate::types::JobState>()
                    .unwrap_or(crate::types::JobState::Created);
                crate::v2::state::TaskStage::from_legacy_job_state(legacy_state)
            };

            let total_u64 = total_bytes.map(|t| t as u64);
            let down_u64 = downloaded_bytes.max(0) as u64;
            let overall_pct =
                crate::v2::progress::TaskProgressEventV2::compute_safe_overall_percent(
                    stage, down_u64, total_u64,
                );

            Ok(crate::v2::progress::TaskSnapshotV2 {
                task_id,
                filename,
                stage,
                stage_label: stage.default_label().to_string(),
                run_id: run_id_val.unwrap_or(1) as u64,
                seq: progress_seq.unwrap_or(0) as u64,
                downloaded_bytes: down_u64,
                total_bytes: total_u64,
                speed_bps: 0,
                eta_seconds: None,
                is_resumable: is_resumable != 0,
                processing_percent: None,
                overall_percent: overall_pct,
                error_message,
                created_at,
                updated_at,
            })
        })?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}
