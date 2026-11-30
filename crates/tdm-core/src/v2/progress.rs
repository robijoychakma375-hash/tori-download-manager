use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use crate::v2::error::{FailureInfo, V2Error};
use crate::v2::state::{RunId, StageStatus, TaskStage};

pub const PROGRESS_EVENT_V2_VERSION: u8 = 2;
/// Minimum smoothed throughput (1 KiB/s) required before computing a finite ETA.
pub const MIN_ETA_THROUGHPUT_BPS: u64 = 1024;
/// Default EWMA smoothing factor alpha (0.30 weight on latest sample).
pub const DEFAULT_EWMA_ALPHA: f64 = 0.30;
/// Default stall timeout: after 10s of zero byte advancement, speed decays.
pub const DEFAULT_STALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Minimum interval between speed measurement updates (250 ms).
pub const MIN_SPEED_SAMPLE_INTERVAL: Duration = Duration::from_millis(250);

/// Typed Download System V2 progress event contract (Gate 38.0 §11 / Gate 38.1 Phase 9 / Gate 38.7).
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

    /// Validates all Gate 38.1 / Gate 38.7 progress invariants on a standalone event.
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

/// Authoritative snapshot representation of a task's full state for frontend resynchronization.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskSnapshotV2 {
    pub task_id: String,
    pub filename: String,
    pub stage: TaskStage,
    pub stage_label: String,
    pub run_id: u64,
    pub seq: u64,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    pub is_resumable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processing_percent: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overall_percent: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Robust progress aggregator computing EWMA speed, accurate ETA, stall detection,
/// and monotonic sequence-numbered progress events.
#[derive(Debug)]
pub struct ProgressAggregator {
    task_id: String,
    run_id: RunId,
    seq: u64,
    stage: TaskStage,
    stage_status: StageStatus,
    stage_label: String,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    instantaneous_bps: u64,
    smoothed_bps: u64,
    eta_seconds: Option<u64>,
    completed_units: Option<u32>,
    total_units: Option<u32>,
    retry_count: u32,
    max_retries: u32,
    processing_percent: Option<f32>,
    overall_percent: Option<f32>,
    error: Option<FailureInfo>,

    last_sample_instant: Option<Instant>,
    last_sample_bytes: u64,
    last_progress_instant: Option<Instant>,
    alpha: f64,
    stall_timeout: Duration,
}

impl ProgressAggregator {
    /// Creates a new progress aggregator with default EWMA configuration.
    pub fn new(task_id: impl Into<String>, run_id: RunId, total_bytes: Option<u64>) -> Self {
        Self::with_config(
            task_id,
            run_id,
            total_bytes,
            DEFAULT_EWMA_ALPHA,
            DEFAULT_STALL_TIMEOUT,
        )
    }

    /// Creates a new progress aggregator with explicit smoothing parameters.
    pub fn with_config(
        task_id: impl Into<String>,
        run_id: RunId,
        total_bytes: Option<u64>,
        alpha: f64,
        stall_timeout: Duration,
    ) -> Self {
        let stage = TaskStage::Downloading;
        Self {
            task_id: task_id.into(),
            run_id,
            seq: 0,
            stage,
            stage_status: StageStatus::Active,
            stage_label: stage.default_label().to_string(),
            downloaded_bytes: 0,
            total_bytes,
            instantaneous_bps: 0,
            smoothed_bps: 0,
            eta_seconds: None,
            completed_units: None,
            total_units: None,
            retry_count: 0,
            max_retries: 0,
            processing_percent: None,
            overall_percent: None,
            error: None,

            last_sample_instant: None,
            last_sample_bytes: 0,
            last_progress_instant: None,
            alpha: alpha.clamp(0.01, 1.0),
            stall_timeout,
        }
    }

    pub fn task_id(&self) -> &str {
        &self.task_id
    }

    pub fn run_id(&self) -> RunId {
        self.run_id
    }

    pub fn current_seq(&self) -> u64 {
        self.seq
    }

    pub fn stage(&self) -> TaskStage {
        self.stage
    }

    pub fn downloaded_bytes(&self) -> u64 {
        self.downloaded_bytes
    }

    pub fn total_bytes(&self) -> Option<u64> {
        self.total_bytes
    }

    pub fn smoothed_bps(&self) -> u64 {
        self.smoothed_bps
    }

    pub fn eta_seconds(&self) -> Option<u64> {
        self.eta_seconds
    }

    /// Updates transfer progress using committed bytes.
    /// Calculates EWMA speed, handles stalled downloads, and suppresses inflated speed spikes.
    pub fn update_transfer_bytes(&mut self, committed_bytes: u64, now: Instant) {
        if self.stage.is_terminal() || self.stage == TaskStage::Paused {
            return;
        }

        self.downloaded_bytes = committed_bytes;

        match self.last_sample_instant {
            None => {
                self.last_sample_instant = Some(now);
                self.last_sample_bytes = committed_bytes;
                self.last_progress_instant = Some(now);
                self.instantaneous_bps = 0;
                self.smoothed_bps = 0;
            }
            Some(last_instant) => {
                let elapsed = now.saturating_duration_since(last_instant);

                if committed_bytes > self.last_sample_bytes {
                    self.last_progress_instant = Some(now);
                    self.stage_status = StageStatus::Active;
                }

                if elapsed >= MIN_SPEED_SAMPLE_INTERVAL {
                    let delta_bytes = committed_bytes.saturating_sub(self.last_sample_bytes);
                    let elapsed_secs = elapsed.as_secs_f64();
                    let raw_rate = if elapsed_secs > 0.0 {
                        (delta_bytes as f64 / elapsed_secs) as u64
                    } else {
                        0
                    };

                    self.instantaneous_bps = raw_rate;
                    if self.smoothed_bps == 0 {
                        self.smoothed_bps = raw_rate;
                    } else {
                        let smoothed = (self.alpha * raw_rate as f64)
                            + ((1.0 - self.alpha) * self.smoothed_bps as f64);
                        self.smoothed_bps = smoothed.round() as u64;
                    }

                    self.last_sample_instant = Some(now);
                    self.last_sample_bytes = committed_bytes;
                }

                // Check stall condition: if no byte progress occurred within stall_timeout
                if let Some(last_prog) = self.last_progress_instant {
                    if now.saturating_duration_since(last_prog) >= self.stall_timeout {
                        self.stage_status = StageStatus::Stalled;
                        self.instantaneous_bps = 0;
                        // Exponential decay of smoothed speed towards 0
                        self.smoothed_bps = (self.smoothed_bps as f64 * 0.70).floor() as u64;
                    }
                }
            }
        }

        self.eta_seconds = TaskProgressEventV2::compute_safe_eta(
            self.downloaded_bytes,
            self.total_bytes,
            self.smoothed_bps,
        );
        self.overall_percent = TaskProgressEventV2::compute_safe_overall_percent(
            self.stage,
            self.downloaded_bytes,
            self.total_bytes,
        );
    }

    /// Sets explicit units for segmented transfer (e.g. HLS/DASH segments).
    pub fn update_segmented_units(&mut self, completed: u32, total: Option<u32>) {
        self.completed_units = Some(completed);
        self.total_units = total;
    }

    /// Updates media processing stage progress from FFmpeg metrics.
    pub fn update_processing(&mut self, percent: f32, label: Option<&str>) {
        if self.stage.is_terminal() {
            return;
        }
        self.stage = TaskStage::Processing;
        self.stage_status = StageStatus::Active;
        self.stage_label = label
            .map(|s| s.to_string())
            .unwrap_or_else(|| TaskStage::Processing.default_label().to_string());
        self.processing_percent = Some(percent.clamp(0.0, 99.9));
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
        self.overall_percent = TaskProgressEventV2::compute_safe_overall_percent(
            self.stage,
            self.downloaded_bytes,
            self.total_bytes,
        );
    }

    /// Transitions to output verification stage.
    pub fn update_verifying(&mut self) {
        if self.stage.is_terminal() {
            return;
        }
        self.stage = TaskStage::Verifying;
        self.stage_status = StageStatus::Active;
        self.stage_label = TaskStage::Verifying.default_label().to_string();
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
    }

    /// Transitions to atomic finalization stage.
    pub fn update_finalizing(&mut self) {
        if self.stage.is_terminal() {
            return;
        }
        self.stage = TaskStage::Finalizing;
        self.stage_status = StageStatus::Active;
        self.stage_label = TaskStage::Finalizing.default_label().to_string();
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
    }

    /// Transitions task to Paused state, zeroing active speed and resetting measurement window.
    pub fn record_pause(&mut self) {
        self.stage = TaskStage::Paused;
        self.stage_status = StageStatus::Waiting;
        self.stage_label = TaskStage::Paused.default_label().to_string();
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
        self.last_sample_instant = None;
    }

    /// Resumes task under a new run generation, resetting speed history to avoid artificial spikes.
    pub fn record_resume(&mut self, new_run_id: RunId, now: Instant) {
        self.run_id = new_run_id;
        self.stage = TaskStage::Downloading;
        self.stage_status = StageStatus::Active;
        self.stage_label = TaskStage::Downloading.default_label().to_string();
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
        self.last_sample_instant = Some(now);
        self.last_sample_bytes = self.downloaded_bytes;
        self.last_progress_instant = Some(now);
        self.overall_percent = TaskProgressEventV2::compute_safe_overall_percent(
            self.stage,
            self.downloaded_bytes,
            self.total_bytes,
        );
    }

    /// Records retry wait status with attempt counter and error details.
    pub fn record_retry(&mut self, attempt: u32, max_retries: u32, err: Option<FailureInfo>) {
        self.stage = TaskStage::RetryWait;
        self.stage_status = StageStatus::Waiting;
        self.stage_label = TaskStage::RetryWait.default_label().to_string();
        self.retry_count = attempt;
        self.max_retries = max_retries;
        self.error = err;
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
        self.last_sample_instant = None;
    }

    /// Records terminal completion: guarantees overall_percent = Some(100.0) and stage = Completed.
    pub fn record_completed(&mut self) {
        self.stage = TaskStage::Completed;
        self.stage_status = StageStatus::Succeeding;
        self.stage_label = TaskStage::Completed.default_label().to_string();
        self.overall_percent = Some(100.0);
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
        self.last_sample_instant = None;
    }

    /// Records terminal failure: preserves committed bytes, sets error diagnostics.
    pub fn record_failed(&mut self, failure: FailureInfo) {
        self.stage = TaskStage::Failed;
        self.stage_status = StageStatus::Failing;
        self.stage_label = TaskStage::Failed.default_label().to_string();
        self.error = Some(failure);
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
        self.last_sample_instant = None;
    }

    /// Records terminal cancellation.
    pub fn record_canceled(&mut self) {
        self.stage = TaskStage::Canceled;
        self.stage_status = StageStatus::Waiting;
        self.stage_label = TaskStage::Canceled.default_label().to_string();
        self.instantaneous_bps = 0;
        self.smoothed_bps = 0;
        self.eta_seconds = None;
        self.last_sample_instant = None;
    }

    /// Generates a strictly monotonic, validated `TaskProgressEventV2`.
    pub fn generate_event(&mut self) -> TaskProgressEventV2 {
        self.seq = self.seq.saturating_add(1);
        let timestamp_ms = Utc::now().timestamp_millis() as u64;

        let event = TaskProgressEventV2 {
            event_version: PROGRESS_EVENT_V2_VERSION,
            task_id: self.task_id.clone(),
            run_id: self.run_id,
            seq: self.seq,
            stage: self.stage,
            stage_status: self.stage_status,
            stage_label: self.stage_label.clone(),
            timestamp_ms,
            downloaded_bytes: self.downloaded_bytes,
            total_bytes: self.total_bytes,
            instantaneous_bps: self.instantaneous_bps,
            smoothed_bps: self.smoothed_bps,
            eta_seconds: self.eta_seconds,
            completed_units: self.completed_units,
            total_units: self.total_units,
            retry_count: self.retry_count,
            max_retries: self.max_retries,
            processing_percent: self.processing_percent,
            overall_percent: self.overall_percent,
            error: self.error.clone(),
        };

        if let Err(e) = event.validate() {
            panic!(
                "ProgressAggregator produced invalid TaskProgressEventV2: {}",
                e
            );
        }

        event
    }

    /// Materializes an authoritative snapshot for resynchronization.
    pub fn snapshot(&self, filename: String, is_resumable: bool) -> TaskSnapshotV2 {
        let now = Utc::now().to_rfc3339();
        TaskSnapshotV2 {
            task_id: self.task_id.clone(),
            filename,
            stage: self.stage,
            stage_label: self.stage_label.clone(),
            run_id: self.run_id.value(),
            seq: self.seq,
            downloaded_bytes: self.downloaded_bytes,
            total_bytes: self.total_bytes,
            speed_bps: self.smoothed_bps,
            eta_seconds: self.eta_seconds,
            is_resumable,
            processing_percent: self.processing_percent,
            overall_percent: self.overall_percent,
            error_message: self.error.as_ref().map(|e| e.user_message.clone()),
            created_at: now.clone(),
            updated_at: now,
        }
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
