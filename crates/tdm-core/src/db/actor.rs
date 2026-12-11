use std::sync::Arc;

use tokio::sync::Semaphore;

use crate::db::repo::{
    CacheV3LookupRequest, CacheV3LookupResult, CacheV3Record, Database, ProcessingStepRecord,
    TaskV2PersistencePatch,
};
use crate::error::{EngineError, Result};
use crate::types::{DownloadJob, JobState};
use crate::v2::task::DownloadTaskV2;

/// Maximum queued async SQLite operations before backpressure applies.
pub const DEFAULT_MAX_QUEUED_DB_OPS: usize = 256;

/// Non-competing async concurrency facade over the existing `Database` connection manager
/// (Gate 38.1 Phase 10).
///
/// Guarantees:
/// - Blocking SQLite operations never run directly on Tokio async worker threads
///   (every operation executes inside `tokio::task::spawn_blocking`).
/// - No synchronous `std::sync::MutexGuard` is ever held across an `.await`.
/// - Bounded backpressure via a permit semaphore (`DEFAULT_MAX_QUEUED_DB_OPS`) and serialized
///   multi-statement write/transaction admission (`write_gate`).
/// - Lock-poisoning and task-join failures propagate cleanly as `EngineError` instead of panicking.
#[derive(Clone)]
pub struct AsyncDatabase {
    inner: Database,
    queue_permits: Arc<Semaphore>,
    write_gate: Arc<Semaphore>,
}

impl AsyncDatabase {
    pub fn new(db: Database) -> Self {
        Self::with_queue_limit(db, DEFAULT_MAX_QUEUED_DB_OPS)
    }

    pub fn with_queue_limit(db: Database, max_queued_ops: usize) -> Self {
        let cap = max_queued_ops.max(1);
        Self {
            inner: db,
            queue_permits: Arc::new(Semaphore::new(cap)),
            write_gate: Arc::new(Semaphore::new(1)),
        }
    }

    pub fn inner(&self) -> &Database {
        &self.inner
    }

    /// Runs a read-only database closure off the Tokio worker pool.
    pub async fn read<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&Database) -> Result<R> + Send + 'static,
        R: Send + 'static,
    {
        let _permit = self
            .queue_permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| EngineError::Other("AsyncDatabase queue closed".to_string()))?;
        let db = self.inner.clone();
        tokio::task::spawn_blocking(move || f(&db))
            .await
            .map_err(|e| EngineError::Other(format!("Database worker task failed: {}", e)))?
    }

    /// Runs a serialized write or transaction closure off the Tokio worker pool.
    /// Ensures writes queue deterministically without starving or holding mutexes across `.await`.
    pub async fn write<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&Database) -> Result<R> + Send + 'static,
        R: Send + 'static,
    {
        let _queue_permit = self
            .queue_permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| EngineError::Other("AsyncDatabase queue closed".to_string()))?;
        let _write_permit = self
            .write_gate
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| EngineError::Other("AsyncDatabase write gate closed".to_string()))?;
        let db = self.inner.clone();
        tokio::task::spawn_blocking(move || f(&db))
            .await
            .map_err(|e| EngineError::Other(format!("Database write task failed: {}", e)))?
    }

    pub async fn get_job(&self, id: String) -> Result<Option<DownloadJob>> {
        self.read(move |db| db.get_job(&id)).await
    }

    pub async fn list_jobs(&self) -> Result<Vec<DownloadJob>> {
        self.read(|db| db.list_jobs()).await
    }

    pub async fn insert_job(&self, job: DownloadJob) -> Result<()> {
        self.write(move |db| db.insert_job(&job)).await
    }

    pub async fn update_job_state(
        &self,
        id: String,
        state: JobState,
        error_message: Option<String>,
    ) -> Result<()> {
        self.write(move |db| db.update_job_state(&id, state, error_message.as_deref()))
            .await
    }

    pub async fn delete_job(&self, id: String) -> Result<()> {
        self.write(move |db| db.delete_job(&id)).await
    }

    pub async fn get_setting(&self, key: String) -> Result<Option<String>> {
        self.read(move |db| db.get_setting(&key)).await
    }

    pub async fn set_setting(&self, key: String, value: String) -> Result<()> {
        self.write(move |db| db.set_setting(&key, &value)).await
    }

    pub async fn get_task_v2(&self, id: String) -> Result<Option<DownloadTaskV2>> {
        self.read(move |db| db.get_task_v2(&id)).await
    }

    pub async fn list_tasks_v2(&self) -> Result<Vec<DownloadTaskV2>> {
        self.read(|db| db.list_tasks_v2()).await
    }

    pub async fn apply_task_v2_patch(
        &self,
        id: String,
        patch: TaskV2PersistencePatch,
    ) -> Result<()> {
        self.write(move |db| db.apply_task_v2_patch(&id, &patch))
            .await
    }

    pub async fn upsert_processing_step(&self, step: ProcessingStepRecord) -> Result<()> {
        self.write(move |db| db.upsert_processing_step(&step)).await
    }

    pub async fn get_processing_steps(
        &self,
        download_id: String,
    ) -> Result<Vec<ProcessingStepRecord>> {
        self.read(move |db| db.get_processing_steps(&download_id))
            .await
    }

    pub async fn schema_version(&self) -> Result<i32> {
        self.read(|db| db.schema_version()).await
    }

    pub async fn get_format_cache_v3(
        &self,
        req: CacheV3LookupRequest,
    ) -> Result<CacheV3LookupResult> {
        self.read(move |db| db.get_format_cache_v3(&req)).await
    }

    pub async fn set_format_cache_v3(&self, record: CacheV3Record, ttl_secs: u64) -> Result<bool> {
        self.write(move |db| db.set_format_cache_v3(&record, ttl_secs))
            .await
    }

    pub async fn invalidate_format_cache(&self, cache_key: String) -> Result<()> {
        self.write(move |db| db.invalidate_format_cache(&cache_key))
            .await
    }
}
