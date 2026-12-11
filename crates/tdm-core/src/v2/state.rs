use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::types::JobState;

/// Authoritative 14-stage task lifecycle vocabulary (Gate 38.0 §10 / Gate 38.1 Phase 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TaskStage {
    Created,
    Discovering,
    Ready,
    Queued,
    Resolving,
    Downloading,
    Paused,
    RetryWait,
    Processing,
    Verifying,
    Finalizing,
    Completed,
    Failed,
    Canceled,
}

impl TaskStage {
    pub const ALL: [TaskStage; 14] = [
        TaskStage::Created,
        TaskStage::Discovering,
        TaskStage::Ready,
        TaskStage::Queued,
        TaskStage::Resolving,
        TaskStage::Downloading,
        TaskStage::Paused,
        TaskStage::RetryWait,
        TaskStage::Processing,
        TaskStage::Verifying,
        TaskStage::Finalizing,
        TaskStage::Completed,
        TaskStage::Failed,
        TaskStage::Canceled,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Discovering => "DISCOVERING",
            Self::Ready => "READY",
            Self::Queued => "QUEUED",
            Self::Resolving => "RESOLVING",
            Self::Downloading => "DOWNLOADING",
            Self::Paused => "PAUSED",
            Self::RetryWait => "RETRY_WAIT",
            Self::Processing => "PROCESSING",
            Self::Verifying => "VERIFYING",
            Self::Finalizing => "FINALIZING",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Canceled => "CANCELED",
        }
    }

    pub const fn default_label(self) -> &'static str {
        match self {
            Self::Created => "Created",
            Self::Discovering => "Inspecting media source",
            Self::Ready => "Ready to start",
            Self::Queued => "Queued",
            Self::Resolving => "Resolving stream",
            Self::Downloading => "Downloading",
            Self::Paused => "Paused",
            Self::RetryWait => "Waiting to retry",
            Self::Processing => "Processing media",
            Self::Verifying => "Verifying output",
            Self::Finalizing => "Finalizing file",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Canceled => "Canceled",
        }
    }

    /// True if no further automatic progress can occur without explicit user action
    /// (`Completed` is strictly immutable; `Failed` and `Canceled` require explicit retry/restart).
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Canceled)
    }

    /// True when the task is actively consuming discovery, network, processing, or verification work.
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Discovering
                | Self::Resolving
                | Self::Downloading
                | Self::RetryWait
                | Self::Processing
                | Self::Verifying
                | Self::Finalizing
        )
    }

    /// True if cancellation is permitted from this stage.
    pub const fn is_cancelable(self) -> bool {
        !self.is_terminal()
    }

    /// Deterministic projection into legacy `v1.0.9` `JobState` for Companion `v1.0.11` and
    /// existing SQLite `downloads.state` backward compatibility.
    pub const fn to_legacy_job_state(self, is_scheduled_future: bool) -> JobState {
        match self {
            Self::Created | Self::Discovering | Self::Ready | Self::Queued => {
                if is_scheduled_future {
                    JobState::Scheduled
                } else {
                    JobState::Queued
                }
            }
            Self::Resolving => JobState::Probing,
            Self::Downloading | Self::RetryWait => JobState::Downloading,
            Self::Processing | Self::Verifying | Self::Finalizing => JobState::Verifying,
            Self::Paused => JobState::Paused,
            Self::Completed => JobState::Completed,
            Self::Failed => JobState::Failed,
            Self::Canceled => JobState::Cancelled,
        }
    }

    /// Deterministic compatibility reader projecting historical `v1.0.9` `JobState` rows
    /// into V2 stages without reclassifying historical failed tasks as resumable.
    pub const fn from_legacy_job_state(state: JobState) -> Self {
        match state {
            JobState::Created => Self::Created,
            JobState::Probing => Self::Resolving,
            JobState::Queued | JobState::Scheduled => Self::Queued,
            JobState::Downloading => Self::Downloading,
            JobState::Pausing | JobState::Paused => Self::Paused,
            JobState::Verifying => Self::Verifying,
            JobState::Completed => Self::Completed,
            JobState::Failed => Self::Failed,
            JobState::Cancelled => Self::Canceled,
        }
    }

    /// Safe startup crash-reconciliation projection for interrupted V2 stages.
    /// Interrupted `PROCESSING`, `VERIFYING`, or `FINALIZING` NEVER reconcile to `COMPLETED`.
    pub const fn reconcile_after_crash(self) -> Self {
        match self {
            Self::Downloading | Self::Resolving | Self::RetryWait => Self::Paused,
            Self::Processing | Self::Verifying | Self::Finalizing | Self::Discovering => {
                Self::Failed
            }
            Self::Created | Self::Ready => Self::Canceled,
            Self::Queued | Self::Paused | Self::Completed | Self::Failed | Self::Canceled => self,
        }
    }
}

impl fmt::Display for TaskStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskStage {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_uppercase().as_str() {
            "CREATED" => Ok(Self::Created),
            "DISCOVERING" => Ok(Self::Discovering),
            "READY" => Ok(Self::Ready),
            "QUEUED" => Ok(Self::Queued),
            "RESOLVING" => Ok(Self::Resolving),
            "DOWNLOADING" => Ok(Self::Downloading),
            "PAUSED" => Ok(Self::Paused),
            "RETRY_WAIT" => Ok(Self::RetryWait),
            "PROCESSING" => Ok(Self::Processing),
            "VERIFYING" => Ok(Self::Verifying),
            "FINALIZING" => Ok(Self::Finalizing),
            "COMPLETED" => Ok(Self::Completed),
            "FAILED" => Ok(Self::Failed),
            "CANCELED" | "CANCELLED" => Ok(Self::Canceled),
            _ => Err(()),
        }
    }
}

/// Sub-status within the current `TaskStage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    #[default]
    Active,
    Waiting,
    Stalled,
    Succeeding,
    Failing,
}

/// Monotonically increasing execution attempt / run identifier used to reject
/// stale async callbacks across pause/resume, retry, and cancel races.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RunId(u64);

impl RunId {
    pub const INITIAL: Self = Self(1);

    pub const fn new(value: u64) -> Option<Self> {
        if value == 0 {
            None
        } else {
            Some(Self(value))
        }
    }

    pub const fn value(self) -> u64 {
        self.0
    }

    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }

    pub const fn is_stale_compared_to(self, active: Self) -> bool {
        self.0 < active.0
    }
}

impl Default for RunId {
    fn default() -> Self {
        Self::INITIAL
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "run-{}", self.0)
    }
}
