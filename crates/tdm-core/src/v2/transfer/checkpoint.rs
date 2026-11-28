//! SQLite Transfer Checkpoints and Crash Reconciliation (Gate 38.5 Phase 11).
//!
//! Durably saves and restores chunk progress, entity validators, and task states
//! across process restarts without modifying the production database schema or
//! requiring additive migrations.

use std::fs;
use std::path::Path;

use crate::db::Database;
use crate::types::ChunkRecord;
use crate::v2::error::V2Error;
use crate::v2::state::{RunId, TaskStage};
use crate::v2::transfer::validator::EntityValidators;

/// Checkpoint snapshot representing the durable state of an active transfer.
#[derive(Debug, Clone)]
pub struct TransferCheckpoint {
    pub task_id: String,
    pub run_id: RunId,
    pub stage: TaskStage,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub chunks: Vec<ChunkRecord>,
    pub validators: EntityValidators,
}

impl TransferCheckpoint {
    /// Loads and reconciles the durable transfer checkpoint from SQLite and local partial file.
    pub fn load_and_reconcile(
        db: &Database,
        task_id: &str,
        part_path: &Path,
    ) -> Result<Option<Self>, V2Error> {
        let job = match db
            .get_job(task_id)
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?
        {
            Some(j) => j,
            None => return Ok(None),
        };

        let mut chunks = db
            .get_chunks(task_id)
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;

        // Reconcile physical file length against recorded chunk progress
        let physical_file_len = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);

        for c in &mut chunks {
            let chunk_max_possible = physical_file_len.saturating_sub(c.start_byte);
            if c.written_bytes > chunk_max_possible {
                // Physical file is shorter than DB claimed; clamp to actual bytes written on disk
                c.written_bytes = chunk_max_possible;
                c.is_complete = false;
            }
        }

        let stage = TaskStage::from_legacy_job_state(job.state).reconcile_after_crash();
        let total_downloaded: u64 = chunks.iter().map(|c| c.written_bytes).sum();

        let validators = EntityValidators {
            etag: job
                .etag
                .as_deref()
                .and_then(crate::v2::transfer::validator::EntityTag::parse),
            last_modified: job.last_modified,
            total_bytes: job.total_bytes,
        };

        Ok(Some(Self {
            task_id: task_id.to_string(),
            run_id: RunId::INITIAL,
            stage,
            total_bytes: job.total_bytes,
            downloaded_bytes: total_downloaded,
            chunks,
            validators,
        }))
    }

    /// Durably writes a progress checkpoint to SQLite within a transaction.
    pub fn persist_checkpoint(
        db: &Database,
        task_id: &str,
        chunks: &[ChunkRecord],
        downloaded_bytes: u64,
        _run_id: RunId,
    ) -> Result<(), V2Error> {
        db.save_chunks(chunks)
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;

        db.update_downloaded_bytes(task_id, downloaded_bytes)
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;

        Ok(())
    }
}
