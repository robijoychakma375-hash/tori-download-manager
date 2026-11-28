use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::types::{DownloadJob, JobState};
use crate::v2::capabilities::{ProcessingStepKind, ResumeCapability};
use crate::v2::error::{FailureCategory, FailureInfo, V2Error};
use crate::v2::plan::TaskPlan;
use crate::v2::source::{SourceIdentity, SourceKind, UserIntent};
use crate::v2::state::{RunId, TaskStage};
use crate::v2::transition::{
    validate_transition, TransitionGuards, TransitionReceipt, TransitionRequest,
};

pub const CURRENT_TASK_SCHEMA_VERSION: u32 = 2;

/// Strongly typed, stable task identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TaskId(String);

impl TaskId {
    pub fn generate() -> Self {
        Self(Uuid::new_v4().to_string())
    }

    pub fn try_new(raw: impl Into<String>) -> Result<Self, V2Error> {
        let s = raw.into();
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err(V2Error::InputValidation(
                "TaskId must be non-empty and <= 128 characters".to_string(),
            ));
        }
        if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(V2Error::InputValidation(
                "TaskId must not contain whitespace or control characters".to_string(),
            ));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Destination summary retained on `DownloadTaskV2` (supports both V2 planned tasks and legacy v1.0.9 rows).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDestinationSummary {
    pub filename: String,
    pub target_path: PathBuf,
    pub temp_path: PathBuf,
}

/// Core Download System V2 task domain entity (Gate 38.1 Phase 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadTaskV2 {
    pub id: TaskId,
    pub source: SourceIdentity,
    pub source_kind: SourceKind,
    pub user_intent: UserIntent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<TaskPlan>,
    pub destination: TaskDestinationSummary,
    pub stage: TaskStage,
    pub run_id: RunId,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub retry_count: u32,
    pub max_retries: u32,
    pub resume_capability: ResumeCapability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_info: Option<FailureInfo>,
    pub processing_requirements: Vec<ProcessingStepKind>,
    pub compatibility_version: u32,
}

impl DownloadTaskV2 {
    /// Creates a new V2 task bound to an immutable validated `TaskPlan`.
    pub fn from_plan(plan: TaskPlan, user_intent: UserIntent) -> Result<Self, V2Error> {
        let id = TaskId::try_new(plan.task_id())?;
        let now = Utc::now();
        let destination = TaskDestinationSummary {
            filename: plan.output_plan().final_filename.clone(),
            target_path: plan.output_plan().final_path(),
            temp_path: plan.output_plan().temp_path.clone(),
        };
        let source = plan.source().clone();
        let source_kind = plan.source_kind();
        let max_retries = plan.retry_policy().max_retries;
        let resume_capability = plan.resume_capability();
        let processing_requirements = plan.output_plan().processing_steps.clone();

        Ok(Self {
            id,
            source,
            source_kind,
            user_intent,
            plan: Some(plan),
            destination,
            stage: TaskStage::Created,
            run_id: RunId::INITIAL,
            created_at: now,
            updated_at: now,
            retry_count: 0,
            max_retries,
            resume_capability,
            failure_info: None,
            processing_requirements,
            compatibility_version: CURRENT_TASK_SCHEMA_VERSION,
        })
    }

    /// Projects an existing historical `v1.0.9` `DownloadJob` row cleanly into `DownloadTaskV2`
    /// without mutating or reclassifying historical failed tasks as resumable.
    pub fn from_legacy_job(job: &DownloadJob) -> Result<Self, V2Error> {
        let id = TaskId::try_new(&job.id)?;
        let source_kind = SourceKind::from_legacy_job_type(job.job_type);
        let stage = TaskStage::from_legacy_job_state(job.state);
        let resume_capability = if job.state == JobState::Failed {
            // Historical failed tasks are never automatically reclassified as resumable V2 tasks.
            ResumeCapability::RestartOnly
        } else if job.is_resumable && source_kind == SourceKind::DirectHttp {
            ResumeCapability::ByteExactRange
        } else if job.is_resumable {
            ResumeCapability::SegmentCheckpoint
        } else {
            ResumeCapability::RestartOnly
        };

        let user_intent = match source_kind {
            SourceKind::DirectHttp => UserIntent::DirectFile,
            SourceKind::LiveStream => UserIntent::LiveCapture,
            SourceKind::Torrent => UserIntent::TorrentDownload,
            _ => UserIntent::VideoDownload,
        };

        let failure_info = job.error_message.as_ref().map(|msg| {
            FailureInfo::new(FailureCategory::HttpResponseFailure, msg, Some(stage))
                .with_retryable(false)
        });

        Ok(Self {
            id,
            source: SourceIdentity {
                source_url: job.url.clone(),
                canonical_url: job.resolved_url.clone().unwrap_or_else(|| job.url.clone()),
                platform: None,
                external_id: None,
            },
            source_kind,
            user_intent,
            plan: None,
            destination: TaskDestinationSummary {
                filename: job.filename.clone(),
                target_path: PathBuf::from(&job.target_path),
                temp_path: PathBuf::from(&job.temp_path),
            },
            stage,
            run_id: RunId::INITIAL,
            created_at: job.created_at,
            updated_at: job.updated_at,
            retry_count: 0,
            max_retries: 0,
            resume_capability,
            failure_info,
            processing_requirements: Vec::new(),
            compatibility_version: 1,
        })
    }

    /// Applies a validated 14-stage state transition, updating `stage`, `run_id`, `updated_at`,
    /// and orthogonal `failure_info` atomically in memory.
    pub fn transition_to(
        &mut self,
        target: TaskStage,
        incoming_run_id: RunId,
        mut guards: TransitionGuards,
        failure: Option<FailureInfo>,
    ) -> Result<TransitionReceipt, V2Error> {
        if guards.resume_capability.is_none() {
            guards.resume_capability = Some(self.resume_capability);
        }
        if !guards.requires_processing {
            guards.requires_processing = self
                .processing_requirements
                .iter()
                .any(|s| s.requires_ffmpeg());
        }

        let receipt = validate_transition(TransitionRequest {
            from: self.stage,
            to: target,
            active_run_id: self.run_id,
            incoming_run_id,
            guards,
        })?;

        self.stage = receipt.to;
        self.run_id = receipt.run_id;
        self.updated_at = receipt.transitioned_at;

        if target == TaskStage::Failed {
            self.failure_info = failure;
        } else if target == TaskStage::RetryWait {
            self.retry_count = self.retry_count.saturating_add(1);
            if failure.is_some() {
                self.failure_info = failure;
            }
        } else if target == TaskStage::Completed {
            self.failure_info = None;
        }

        Ok(receipt)
    }

    /// Projects this task into a legacy `v1.0.9` `JobState` for Companion `v1.0.11` compatibility.
    pub fn legacy_job_state(&self) -> JobState {
        let is_scheduled_future = self
            .plan
            .as_ref()
            .and_then(TaskPlan::scheduled_at)
            .map(|t| t > Utc::now())
            .unwrap_or(false);
        self.stage.to_legacy_job_state(is_scheduled_future)
    }
}
