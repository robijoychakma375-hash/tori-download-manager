//! SQLite Transfer Checkpoints and Crash Reconciliation (Gate 38.5 Phase 11).
//!
//! Durably saves and restores chunk progress, entity validators, and task states
//! across process restarts without modifying the production database schema or
//! requiring additive migrations.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

use crate::db::Database;
use crate::types::ChunkRecord;
use crate::v2::error::V2Error;
use crate::v2::state::{RunId, TaskStage};
use crate::v2::transfer::chunk::ChunkScheduler;
use crate::v2::transfer::validator::EntityValidators;

/// Sidecar checkpoint metadata used when intermediate sub-streams (e.g., dual-stream raw video/audio)
/// cannot share a single `downloads.id` row in `download_chunks`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarChunkCheckpoint {
    pub task_id: String,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub chunks: Vec<ChunkRecord>,
    pub validators: EntityValidators,
}

impl SidecarChunkCheckpoint {
    pub fn save_atomic(&self, path: &Path) -> Result<(), V2Error> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("cp.tmp");
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        fs::write(&tmp, &json).map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        fs::rename(&tmp, path).map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;
        Ok(())
    }

    pub fn load_and_reconcile(
        cp_path: &Path,
        part_path: &Path,
    ) -> Result<Option<Self>, V2Error> {
        if !cp_path.is_file() || !part_path.is_file() {
            return Ok(None);
        }
        let raw = match fs::read(cp_path) {
            Ok(b) => b,
            Err(_) => return Ok(None),
        };
        let mut parsed: Self = match serde_json::from_slice(&raw) {
            Ok(p) => p,
            Err(_) => return Ok(None),
        };
        let physical_file_len = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
        clamp_chunks_to_physical_len(&mut parsed.chunks, physical_file_len);
        parsed.downloaded_bytes = parsed.chunks.iter().map(|c| c.written_bytes).sum();
        Ok(Some(parsed))
    }
}

/// Clamps each chunk's `written_bytes` strictly within `[0, physical_file_len - start_byte]`
/// so metadata never over-claims bytes missing from disk.
pub fn clamp_chunks_to_physical_len(chunks: &mut [ChunkRecord], physical_file_len: u64) {
    for c in chunks {
        let chunk_max_possible = physical_file_len.saturating_sub(c.start_byte);
        if c.written_bytes > chunk_max_possible {
            c.written_bytes = chunk_max_possible;
            c.is_complete = false;
        }
        let chunk_len = c.end_byte.saturating_sub(c.start_byte).saturating_add(1);
        if c.written_bytes < chunk_len {
            c.is_complete = false;
        }
    }
}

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

        // Reconcile physical file length against recorded chunk progress.
        // Never trust SQLite progress counters when the partial file is missing on disk.
        let physical_file_len = if part_path.is_file() {
            fs::metadata(part_path).map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };

        clamp_chunks_to_physical_len(&mut chunks, physical_file_len);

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

    /// Returns true ONLY when persisted chunk metadata is non-empty, structurally invariant-clean,
    /// matches `expected_total`, and is backed by an existing partial file of compatible physical size.
    pub fn can_resume_chunks(&self, expected_total: Option<u64>, part_path: &Path) -> bool {
        if self.chunks.is_empty() {
            return false;
        }
        if expected_total != Some(0) && !part_path.is_file() {
            return false;
        }
        if let (Some(exp), Some(rec)) = (expected_total, self.total_bytes) {
            if exp != rec {
                return false;
            }
        } else if expected_total.is_none() || self.total_bytes.is_none() {
            // Unknown-size transfers must not blindly resume open-ended offsets.
            return false;
        }

        let physical_file_len = if part_path.is_file() {
            fs::metadata(part_path).map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };
        if self.chunks.iter().any(|c| {
            c.start_byte.saturating_add(c.written_bytes) > physical_file_len
        }) {
            return false;
        }

        ChunkScheduler::validate_chunk_invariants(&self.chunks, expected_total).is_ok()
    }

    /// Durably writes a progress checkpoint to SQLite within a single atomic transaction.
    pub fn persist_checkpoint(
        db: &Database,
        task_id: &str,
        chunks: &[ChunkRecord],
        downloaded_bytes: u64,
        _run_id: RunId,
    ) -> Result<(), V2Error> {
        db.persist_transfer_checkpoint(task_id, chunks, downloaded_bytes)
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))
    }
}
