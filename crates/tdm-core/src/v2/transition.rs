use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::v2::capabilities::ResumeCapability;
use crate::v2::error::V2Error;
use crate::v2::state::{RunId, TaskStage};

/// Guard conditions verified before permitting a state transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TransitionGuards {
    /// Whether the backend/task has a valid continuation strategy when entering `PAUSED`.
    pub resume_capability: Option<ResumeCapability>,
    /// Whether verification (`VERIFYING`) passed before entering `FINALIZING`/`COMPLETED`.
    pub verification_passed: bool,
    /// Whether atomic output publication succeeded before entering `COMPLETED`.
    pub output_published: bool,
    /// True when the transition is triggered by explicit user retry/restart (required to leave
    /// `FAILED` or `CANCELED`, preventing automatic reactivation).
    pub explicit_user_action: bool,
    /// True when direct-transfer tasks skip `PROCESSING` (no mux/remux/extract needed).
    pub requires_processing: bool,
}

/// Request to transition a task from `from` to `to` under an explicit monotonic `run_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitionRequest {
    pub from: TaskStage,
    pub to: TaskStage,
    pub active_run_id: RunId,
    pub incoming_run_id: RunId,
    pub guards: TransitionGuards,
}

/// Auditable receipt emitted when a state transition is approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionReceipt {
    pub from: TaskStage,
    pub to: TaskStage,
    pub run_id: RunId,
    pub incremented_run: bool,
    pub transitioned_at: DateTime<Utc>,
}

/// Pure transition matrix matching the Gate 38.0 14-stage state diagram.
/// Note: Guard invariants (stale runs, verification/publication before `COMPLETED`,
/// pause capability, and explicit user retry/restart) are checked in `validate_transition`.
pub const fn is_edge_allowed(from: TaskStage, to: TaskStage) -> bool {
    use TaskStage::*;

    match (from, to) {
        // Creation -> discovery or direct enqueue
        (Created, Discovering | Queued | Canceled | Failed) => true,

        // Discovery -> format catalog ready, failure, or cancel
        (Discovering, Ready | Failed | Canceled) => true,

        // Ready -> user confirmed TaskPlan into queue, or dismissed/canceled
        (Ready, Queued | Canceled) => true,

        // Queued -> scheduled/admitted to resolve, paused, or canceled
        (Queued, Resolving | Paused | Canceled) => true,

        // Resolving -> active download, transient retry wait, terminal error, or cancel
        (Resolving, Downloading | RetryWait | Failed | Canceled) => true,

        // Downloading -> paused, retry wait, processing (mux/extract), verifying (direct), failed, canceled
        (Downloading, Paused | RetryWait | Processing | Verifying | Failed | Canceled) => true,

        // Paused -> re-queued, resolving, direct downloading resume (when backend permits), or canceled
        (Paused, Queued | Resolving | Downloading | Canceled) => true,

        // RetryWait -> backoff elapsed (re-resolve or direct download), paused, retries exhausted, or canceled
        (RetryWait, Resolving | Downloading | Paused | Failed | Canceled) => true,

        // Processing -> verifying on FFmpeg exit 0, failed, or canceled
        (Processing, Verifying | Failed | Canceled) => true,

        // Verifying -> finalizing on integrity/FFprobe pass, failed, or canceled
        (Verifying, Finalizing | Failed | Canceled) => true,

        // Finalizing -> completed ONLY after atomic publish, or failed
        (Finalizing, Completed | Failed) => true,

        // Completed is strictly terminal (never transitions out)
        (Completed, _) => false,

        // Failed / Canceled -> Queued ONLY on explicit user retry/restart (new attempt/run_id)
        (Failed, Queued) => true,
        (Canceled, Queued) => true,

        _ => false,
    }
}

/// Validates both the state-transition edge and all Gate 38.0 / 38.1 lifecycle invariants.
pub fn validate_transition(req: TransitionRequest) -> Result<TransitionReceipt, V2Error> {
    use TaskStage::*;

    // 1. Stale async events from older runs MUST NEVER mutate a newer run.
    if req.incoming_run_id.is_stale_compared_to(req.active_run_id) {
        return Err(V2Error::StaleRunRejected {
            incoming: req.incoming_run_id.value(),
            active: req.active_run_id.value(),
        });
    }

    // 2. Reject unknown/illegal edges.
    if !is_edge_allowed(req.from, req.to) {
        return Err(V2Error::InvalidStateTransition {
            from: req.from,
            to: req.to,
            reason: "transition edge is not permitted by the 14-stage state machine".to_string(),
        });
    }

    // 3. No premature COMPLETED: must pass VERIFYING and atomic FINALIZING publication.
    if req.to == Completed && (!req.guards.verification_passed || !req.guards.output_published) {
        return Err(V2Error::PrematureCompletion(
            "COMPLETED requires both verification_passed and atomic output_published".to_string(),
        ));
    }

    // 4. Cannot bypass PROCESSING directly into VERIFYING when processing is required.
    if req.from == Downloading && req.to == Verifying && req.guards.requires_processing {
        return Err(V2Error::InvalidStateTransition {
            from: req.from,
            to: req.to,
            reason: "task requires PROCESSING stage before VERIFYING".to_string(),
        });
    }

    // 5. Paused tasks must have a valid continuation strategy (or be paused while still Queued/RetryWait).
    if req.to == Paused && req.from == Downloading {
        if let Some(cap) = req.guards.resume_capability {
            if !cap.supports_pause_resume() {
                return Err(V2Error::InvalidStateTransition {
                    from: req.from,
                    to: req.to,
                    reason: format!(
                        "resume capability '{:?}' does not support pausing an active download",
                        cap
                    ),
                });
            }
        }
    }

    // 6. Direct Paused -> Downloading shortcut requires ByteExactRange or SegmentCheckpoint.
    if req.from == Paused && req.to == Downloading {
        match req.guards.resume_capability {
            Some(ResumeCapability::ByteExactRange | ResumeCapability::SegmentCheckpoint) => {}
            other => {
                return Err(V2Error::InvalidStateTransition {
                    from: req.from,
                    to: req.to,
                    reason: format!(
                        "direct PAUSED -> DOWNLOADING requires resumable capability, got {:?}",
                        other
                    ),
                });
            }
        }
    }

    // 7. Leaving FAILED or CANCELED requires explicit user action and advances RunId so any
    //    lingering callbacks from the previous attempt are permanently fenced off.
    let mut next_run = req.active_run_id;
    let mut incremented = false;
    if matches!(req.from, Failed | Canceled) && req.to == Queued {
        if !req.guards.explicit_user_action {
            return Err(V2Error::InvalidStateTransition {
                from: req.from,
                to: req.to,
                reason: "terminal FAILED/CANCELED tasks cannot restart automatically without explicit user action".to_string(),
            });
        }
        next_run = req.active_run_id.next();
        incremented = true;
    }

    // 8. Resuming out of PAUSED also advances RunId to eliminate pause->resume cancellation races.
    if req.from == Paused && matches!(req.to, Queued | Resolving | Downloading) {
        next_run = req.active_run_id.next();
        incremented = true;
    }

    Ok(TransitionReceipt {
        from: req.from,
        to: req.to,
        run_id: next_run,
        incremented_run: incremented,
        transitioned_at: Utc::now(),
    })
}
