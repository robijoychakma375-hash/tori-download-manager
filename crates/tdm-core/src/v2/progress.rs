use serde::{Deserialize, Serialize};

use crate::v2::error::{FailureInfo, V2Error};
use crate::v2::state::{RunId, StageStatus, TaskStage};

pub const PROGRESS_EVENT_V2_VERSION: u8 = 2;
/// Minimum smoothed throughput (1 KiB/s) required before computing a finite ETA.
pub const MIN_ETA_THROUGHPUT_BPS: u64 = 1024;

/// Typed Download System V2 progress event contract (Gate 38.0 §11 / Gate 38.1 Phase 9).
/// Note: Full lag-safe `ProgressAggregator` and UI resync wiring belong to Gate 38.7.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskProgressEventV2 {
    pub event_version: u8,
    pub task_id: String,
    pub run_id: RunId,
    pub seq: u64,
    pub stage: TaskStage,
    pub stage_status: StageStatus,
    pub stage_label: String,
    pub timestamp_ms: u64,
    pub downloaded_bytes: u64,
    /// `None` represents an unknown total size; NEVER encode unknown totals as `Some(0)`.
    pub total_bytes: Option<u64>,
    pub instantaneous_bps: u64,
    pub smoothed_bps: u64,
    /// Strictly `None` when total is unknown, rate is insufficient, or task is indeterminate.
    pub eta_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_units: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_units: Option<u32>,
    pub retry_count: u32,
    pub max_retries: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processing_percent: Option<f32>,
    /// `None` when indeterminate; strictly `< 100.0` until `stage == TaskStage::Completed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overall_percent: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<FailureInfo>,
}

impl TaskProgressEventV2 {
    /// Computes safe ETA seconds using checked/saturating integer math.
    /// Returns `None` if total is unknown, bytes already met/exceeded total, or rate < 1 KiB/s.
    pub fn compute_safe_eta(
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        smoothed_bps: u64,
    ) -> Option<u64> {
        let total = total_bytes?;
        if total == 0 || downloaded_bytes >= total || smoothed_bps < MIN_ETA_THROUGHPUT_BPS {
            return None;
        }
        let remaining = total.saturating_sub(downloaded_bytes);
        Some(remaining / smoothed_bps)
    }

    /// Computes safe overall percentage:
    /// - Returns `Some(100.0)` ONLY when `stage == TaskStage::Completed`.
    /// - Returns `None` when `total_bytes` is `None` (indeterminate — NEVER `Some(0.0)`!).
    /// - Clamps non-terminal percentages strictly to `<= 99.9` so 100% is never reported
    ///   before verification and atomic finalization succeed.
    pub fn compute_safe_overall_percent(
        stage: TaskStage,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    ) -> Option<f32> {
        if stage == TaskStage::Completed {
            return Some(100.0);
        }
        let total = total_bytes?;
        if total == 0 {
            return None;
        }
        let raw = ((downloaded_bytes.min(total) as f64) / (total as f64)) * 100.0;
        Some((raw as f32).clamp(0.0, 99.9))
    }

    /// Validates all Gate 38.1 Phase 9 progress invariants on a standalone event.
    pub fn validate(&self) -> Result<(), V2Error> {
        if self.event_version != PROGRESS_EVENT_V2_VERSION {
            return Err(V2Error::ProgressInvariant(format!(
                "unsupported event_version {} (expected {})",
                self.event_version, PROGRESS_EVENT_V2_VERSION
            )));
        }
        if self.task_id.trim().is_empty() {
            return Err(V2Error::ProgressInvariant(
                "task_id must not be empty".to_string(),
            ));
        }
        if self.seq == 0 {
            return Err(V2Error::ProgressInvariant(
                "progress sequence number must be >= 1".to_string(),
            ));
        }
        if self.timestamp_ms == 0 {
            return Err(V2Error::ProgressInvariant(
                "timestamp_ms must be non-zero".to_string(),
            ));
        }
        if let Some(total) = self.total_bytes {
            if total == 0 && self.downloaded_bytes > 0 {
                return Err(V2Error::ProgressInvariant(
                    "total_bytes=0 is invalid when downloaded_bytes > 0 (use None for unknown total)"
                        .to_string(),
                ));
            }
        } else {
            // Unknown total MUST NOT fabricate an ETA or a finite download percentage (unless Completed).
            if self.eta_seconds.is_some() {
                return Err(V2Error::ProgressInvariant(
                    "eta_seconds must be None when total_bytes is unknown".to_string(),
                ));
            }
            if self.stage != TaskStage::Completed && self.overall_percent.is_some() {
                return Err(V2Error::ProgressInvariant(
                    "overall_percent must be None for non-terminal unknown-total tasks".to_string(),
                ));
            }
        }
        if self.eta_seconds.is_some() && self.smoothed_bps < MIN_ETA_THROUGHPUT_BPS {
            return Err(V2Error::ProgressInvariant(
                "eta_seconds must be None when smoothed_bps is below minimum threshold".to_string(),
            ));
        }
        if let Some(pct) = self.overall_percent {
            if !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
                return Err(V2Error::ProgressInvariant(format!(
                    "overall_percent {} out of finite [0.0, 100.0] bounds",
                    pct
                )));
            }
            if pct >= 100.0 && self.stage != TaskStage::Completed {
                return Err(V2Error::PrematureCompletion(format!(
                    "cannot report overall_percent={} in non-completed stage {}",
                    pct, self.stage
                )));
            }
        }
        if let Some(pp) = self.processing_percent {
            if !pp.is_finite() || !(0.0..=100.0).contains(&pp) {
                return Err(V2Error::ProgressInvariant(format!(
                    "processing_percent {} out of finite [0.0, 100.0] bounds",
                    pp
                )));
            }
        }
        if let (Some(done), Some(total)) = (self.completed_units, self.total_units) {
            if done > total {
                return Err(V2Error::ProgressInvariant(format!(
                    "completed_units ({}) exceeds total_units ({})",
                    done, total
                )));
            }
        }
        Ok(())
    }
}

/// Stateful per-task sequence and run-ID validator for incoming V2 progress events.
#[derive(Debug, Clone)]
pub struct ProgressStreamGuard {
    task_id: String,
    active_run_id: RunId,
    last_seq: u64,
    last_timestamp_ms: u64,
}

impl ProgressStreamGuard {
    pub fn new(task_id: impl Into<String>, active_run_id: RunId) -> Self {
        Self {
            task_id: task_id.into(),
            active_run_id,
            last_seq: 0,
            last_timestamp_ms: 0,
        }
    }

    pub fn advance_run(&mut self, next_run_id: RunId) -> Result<(), V2Error> {
        if next_run_id.is_stale_compared_to(self.active_run_id) {
            return Err(V2Error::StaleRunRejected {
                incoming: next_run_id.value(),
                active: self.active_run_id.value(),
            });
        }
        self.active_run_id = next_run_id;
        Ok(())
    }

    pub fn active_run_id(&self) -> RunId {
        self.active_run_id
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    /// Validates a new progress event against both standalone invariants and stream monotonicity.
    pub fn accept(&mut self, event: &TaskProgressEventV2) -> Result<(), V2Error> {
        if event.task_id != self.task_id {
            return Err(V2Error::ProgressInvariant(format!(
                "progress event task_id '{}' does not match guard task_id '{}'",
                event.task_id, self.task_id
            )));
        }
        if event.run_id.is_stale_compared_to(self.active_run_id) {
            return Err(V2Error::StaleRunRejected {
                incoming: event.run_id.value(),
                active: self.active_run_id.value(),
            });
        }
        event.validate()?;
        if event.seq <= self.last_seq {
            return Err(V2Error::ProgressInvariant(format!(
                "non-monotonic progress sequence: incoming {} <= last {}",
                event.seq, self.last_seq
            )));
        }
        if event.timestamp_ms < self.last_timestamp_ms {
            return Err(V2Error::ProgressInvariant(format!(
                "non-monotonic timestamp: incoming {} < last {}",
                event.timestamp_ms, self.last_timestamp_ms
            )));
        }
        if event.run_id > self.active_run_id {
            self.active_run_id = event.run_id;
        }
        self.last_seq = event.seq;
        self.last_timestamp_ms = event.timestamp_ms;
        Ok(())
    }
}
