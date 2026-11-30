//! State Machine & Startup Crash Reconciliation (Gate 38.7).
//!
//! Provides strict 14-stage state machine transition validation, crash recovery reconciliation,
//! and ensures that tasks interrupted during `PROCESSING`, `VERIFYING`, or `FINALIZING`
//! NEVER falsely reconcile to `COMPLETED`.

use chrono::Utc;
use rusqlite::params;

use crate::v2::error::{FailureCategory, FailureInfo, V2Error};
pub use crate::v2::transition::{
    is_edge_allowed, validate_transition, TransitionGuards, TransitionReceipt, TransitionRequest,
};

/// Reconciles V2 task lifecycle stages on application startup.
/// - Tasks left in active network stages (`DOWNLOADING`, `RESOLVING`, `DISCOVERING`, `RETRY_WAIT`)
///   transition safely to `PAUSED` so they can be resumed.
/// - Tasks left in active media processing stages (`PROCESSING`, `VERIFYING`, `FINALIZING`)
///   transition safely to `FAILED` (recoverable) with diagnostic details; they are NEVER
///   marked as `COMPLETED`.
/// - Tasks in terminal stages (`COMPLETED`, `FAILED`, `CANCELED`) or `QUEUED` remain untouched.
pub fn reconcile_v2_startup_states(conn: &rusqlite::Connection) -> Result<usize, V2Error> {
    let now = Utc::now().to_rfc3339();
    let mut total_reconciled = 0;

    // 1. Reconcile active network stages to PAUSED
    let paused_rows = conn
        .execute(
            "UPDATE downloads
             SET v2_stage = 'PAUSED', state = 'paused', updated_at = ?1
             WHERE v2_stage IN ('DOWNLOADING', 'RESOLVING', 'DISCOVERING', 'RETRY_WAIT')",
            params![now],
        )
        .map_err(|e| {
            V2Error::DatabasePersistence(format!(
                "Failed to reconcile active V2 network tasks: {}",
                e
            ))
        })?;
    total_reconciled += paused_rows;

    // 2. Reconcile interrupted processing stages to FAILED
    let crash_failure = FailureInfo::new(
        FailureCategory::ProcessingFailure,
        "Download processing was interrupted by application shutdown or crash. Please retry.",
        None,
    )
    .with_code("E_V2_PROCESSING_INTERRUPTED")
    .with_retryable(true)
    .with_context(
        "Unfinished media processing/verification step detected during startup reconciliation",
    );

    let crash_json = serde_json::to_string(&crash_failure)
        .map_err(|e| V2Error::DatabasePersistence(e.to_string()))?;

    let failed_rows = conn
        .execute(
            "UPDATE downloads
             SET v2_stage = 'FAILED', state = 'failed', failure_info_json = ?1, updated_at = ?2
             WHERE v2_stage IN ('PROCESSING', 'VERIFYING', 'FINALIZING')",
            params![crash_json, now],
        )
        .map_err(|e| {
            V2Error::DatabasePersistence(format!(
                "Failed to reconcile interrupted V2 processing tasks: {}",
                e
            ))
        })?;
    total_reconciled += failed_rows;

    Ok(total_reconciled)
}
