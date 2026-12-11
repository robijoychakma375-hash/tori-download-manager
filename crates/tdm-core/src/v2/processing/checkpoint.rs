//! Processing Checkpoint, Step Auditing & State Persistence (Gate 38.6 Phase 8).
//!
//! Tracks multi-step media processing (`Processing` -> `Verifying` -> `Finalizing`)
//! in the additive SQLite audit table `task_processing_steps`. Supports safe crash recovery,
//! step idempotency, and clean failure rollbacks.

use chrono::Utc;
use rusqlite::params;
use std::sync::Arc;
use tracing::{debug, warn};

use crate::db::Database;
use crate::v2::error::V2Error;

/// Individual recorded processing step status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessingStepRecord {
    pub download_id: String,
    pub step_order: i32,
    pub step_kind: String,
    pub status: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_message: Option<String>,
}

/// Audit recorder for multi-stage media processing.
pub struct ProcessingAuditRecorder {
    db: Arc<Database>,
}

impl ProcessingAuditRecorder {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    /// Records the initiation of a processing step.
    pub fn start_step(
        &self,
        download_id: &str,
        step_order: i32,
        step_kind: &str,
    ) -> Result<(), V2Error> {
        let now = Utc::now().to_rfc3339();
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO task_processing_steps (download_id, step_order, step_kind, status, started_at)
                     VALUES (?1, ?2, ?3, 'running', ?4)
                     ON CONFLICT(download_id, step_order) DO UPDATE SET
                         status = 'running',
                         started_at = ?4,
                         finished_at = NULL,
                         error_message = NULL",
                    params![download_id, step_order, step_kind, now],
                )?;
                Ok(())
            })
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;

        debug!(
            "Recorded processing step {} ({}) started for download {}",
            step_order, step_kind, download_id
        );
        Ok(())
    }

    /// Marks a processing step as completed successfully.
    pub fn complete_step(&self, download_id: &str, step_order: i32) -> Result<(), V2Error> {
        let now = Utc::now().to_rfc3339();
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE task_processing_steps
                     SET status = 'completed', finished_at = ?1
                     WHERE download_id = ?2 AND step_order = ?3",
                    params![now, download_id, step_order],
                )?;
                Ok(())
            })
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;

        debug!(
            "Recorded processing step {} completed for download {}",
            step_order, download_id
        );
        Ok(())
    }

    /// Marks a processing step as failed.
    pub fn fail_step(
        &self,
        download_id: &str,
        step_order: i32,
        error_msg: &str,
    ) -> Result<(), V2Error> {
        let now = Utc::now().to_rfc3339();
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE task_processing_steps
                     SET status = 'failed', finished_at = ?1, error_message = ?2
                     WHERE download_id = ?3 AND step_order = ?4",
                    params![now, error_msg, download_id, step_order],
                )?;
                Ok(())
            })
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;

        warn!(
            "Recorded processing step {} failed for download {}: {}",
            step_order, download_id, error_msg
        );
        Ok(())
    }

    /// Fetches all recorded steps for a download task.
    pub fn get_steps(&self, download_id: &str) -> Result<Vec<ProcessingStepRecord>, V2Error> {
        self.db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT download_id, step_order, step_kind, status, started_at, finished_at, error_message
                     FROM task_processing_steps
                     WHERE download_id = ?1
                     ORDER BY step_order ASC",
                )?;
                let rows = stmt.query_map(params![download_id], |row| {
                    Ok(ProcessingStepRecord {
                        download_id: row.get(0)?,
                        step_order: row.get(1)?,
                        step_kind: row.get(2)?,
                        status: row.get(3)?,
                        started_at: row.get(4)?,
                        finished_at: row.get(5)?,
                        error_message: row.get(6)?,
                    })
                })?;
                let mut results = Vec::new();
                for r in rows {
                    results.push(r?);
                }
                Ok(results)
            })
            .map_err(|e| V2Error::DatabasePersistence(e.to_string()))
    }
}
