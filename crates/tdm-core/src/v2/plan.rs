use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::v2::capabilities::{ExternalToolRequirement, ResumeCapability, TransferStrategy};
use crate::v2::error::V2Error;
use crate::v2::format::{validate_stable_format_id, FormatSelection, OutputPlan, OutputProfile};
use crate::v2::source::{SourceIdentity, SourceKind};
use crate::v2::validation::validate_supported_scheme;

pub const CURRENT_TASK_PLAN_VERSION: u32 = 2;

/// Bounded retry configuration stored inside a `TaskPlan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub honor_retry_after: bool,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 5,
            initial_backoff_ms: 1_000,
            max_backoff_ms: 60_000,
            honor_retry_after: true,
        }
    }
}

impl RetryPolicy {
    pub fn validate(&self) -> Result<(), V2Error> {
        if self.max_retries > 20 {
            return Err(V2Error::InvalidTaskPlan(format!(
                "max_retries {} exceeds maximum safe limit of 20",
                self.max_retries
            )));
        }
        if self.initial_backoff_ms == 0 || self.max_backoff_ms < self.initial_backoff_ms {
            return Err(V2Error::InvalidTaskPlan(
                "invalid retry backoff bounds: initial_backoff_ms must be > 0 and <= max_backoff_ms"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// Unvalidated draft used to construct or deserialize an immutable `TaskPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanDraft {
    pub plan_version: u32,
    pub task_id: String,
    pub source: SourceIdentity,
    pub source_kind: SourceKind,
    pub output_profile: OutputProfile,
    pub format_selection: FormatSelection,
    pub required_tools: Vec<ExternalToolRequirement>,
    pub transfer_strategy: TransferStrategy,
    pub output_plan: OutputPlan,
    pub max_connections: u8,
    pub retry_policy: RetryPolicy,
    pub resume_capability: ResumeCapability,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_at: Option<DateTime<Utc>>,
}

/// Explicit, auditable revision payload for creating a new validated `TaskPlan`
/// from an existing immutable plan (never mutates a confirmed plan in place).
#[derive(Debug, Clone, Default)]
pub struct PlanRevision {
    pub output_plan: Option<OutputPlan>,
    pub max_connections: Option<u8>,
    pub retry_policy: Option<RetryPolicy>,
    pub scheduled_at: Option<Option<DateTime<Utc>>>,
}

/// Immutable, validated user-approved download plan (Gate 38.1 Phase 3).
/// All fields are private with read-only accessors; deserialization re-runs full validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "TaskPlanDraft", into = "TaskPlanDraft")]
pub struct TaskPlan {
    plan_version: u32,
    task_id: String,
    source: SourceIdentity,
    source_kind: SourceKind,
    output_profile: OutputProfile,
    format_selection: FormatSelection,
    required_tools: Vec<ExternalToolRequirement>,
    transfer_strategy: TransferStrategy,
    output_plan: OutputPlan,
    max_connections: u8,
    retry_policy: RetryPolicy,
    resume_capability: ResumeCapability,
    created_at: DateTime<Utc>,
    scheduled_at: Option<DateTime<Utc>>,
}

impl TaskPlan {
    /// Validates and constructs an immutable `TaskPlan`.
    pub fn try_new(draft: TaskPlanDraft) -> Result<Self, V2Error> {
        validate_draft(&draft)?;
        Ok(Self {
            plan_version: draft.plan_version,
            task_id: draft.task_id,
            source: draft.source,
            source_kind: draft.source_kind,
            output_profile: draft.output_profile,
            format_selection: draft.format_selection,
            required_tools: draft.required_tools,
            transfer_strategy: draft.transfer_strategy,
            output_plan: draft.output_plan,
            max_connections: draft.max_connections,
            retry_policy: draft.retry_policy,
            resume_capability: draft.resume_capability,
            created_at: draft.created_at,
            scheduled_at: draft.scheduled_at,
        })
    }

    /// Produces a newly validated `TaskPlan` via controlled plan-revision semantics,
    /// preserving the original `TaskPlan` untouched and never silently altering quality choices.
    pub fn revise(&self, revision: PlanRevision) -> Result<Self, V2Error> {
        let mut draft = TaskPlanDraft::from(self.clone());
        if let Some(output_plan) = revision.output_plan {
            draft.output_plan = output_plan;
        }
        if let Some(max_connections) = revision.max_connections {
            draft.max_connections = max_connections;
        }
        if let Some(retry_policy) = revision.retry_policy {
            draft.retry_policy = retry_policy;
        }
        if let Some(scheduled_at) = revision.scheduled_at {
            draft.scheduled_at = scheduled_at;
        }
        Self::try_new(draft)
    }

    pub fn plan_version(&self) -> u32 {
        self.plan_version
    }
    pub fn task_id(&self) -> &str {
        &self.task_id
    }
    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }
    pub fn source_kind(&self) -> SourceKind {
        self.source_kind
    }
    pub fn output_profile(&self) -> OutputProfile {
        self.output_profile
    }
    pub fn format_selection(&self) -> &FormatSelection {
        &self.format_selection
    }
    pub fn required_tools(&self) -> &[ExternalToolRequirement] {
        &self.required_tools
    }
    pub fn transfer_strategy(&self) -> TransferStrategy {
        self.transfer_strategy
    }
    pub fn output_plan(&self) -> &OutputPlan {
        &self.output_plan
    }
    pub fn max_connections(&self) -> u8 {
        self.max_connections
    }
    pub fn retry_policy(&self) -> RetryPolicy {
        self.retry_policy
    }
    pub fn resume_capability(&self) -> ResumeCapability {
        self.resume_capability
    }
    pub fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }
    pub fn scheduled_at(&self) -> Option<DateTime<Utc>> {
        self.scheduled_at
    }
}

impl TryFrom<TaskPlanDraft> for TaskPlan {
    type Error = V2Error;

    fn try_from(draft: TaskPlanDraft) -> Result<Self, Self::Error> {
        Self::try_new(draft)
    }
}

impl From<TaskPlan> for TaskPlanDraft {
    fn from(plan: TaskPlan) -> Self {
        Self {
            plan_version: plan.plan_version,
            task_id: plan.task_id,
            source: plan.source,
            source_kind: plan.source_kind,
            output_profile: plan.output_profile,
            format_selection: plan.format_selection,
            required_tools: plan.required_tools,
            transfer_strategy: plan.transfer_strategy,
            output_plan: plan.output_plan,
            max_connections: plan.max_connections,
            retry_policy: plan.retry_policy,
            resume_capability: plan.resume_capability,
            created_at: plan.created_at,
            scheduled_at: plan.scheduled_at,
        }
    }
}

fn validate_url_without_persisted_credentials(raw: &str, field_name: &str) -> Result<Url, V2Error> {
    let parsed = validate_supported_scheme(raw)?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "{} must not contain embedded credentials in persistent task metadata",
            field_name
        )));
    }
    Ok(parsed)
}

fn validate_draft(draft: &TaskPlanDraft) -> Result<(), V2Error> {
    if draft.plan_version != CURRENT_TASK_PLAN_VERSION {
        return Err(V2Error::InvalidTaskPlan(format!(
            "unsupported task plan_version {} (expected {})",
            draft.plan_version, CURRENT_TASK_PLAN_VERSION
        )));
    }

    if draft.task_id.trim().is_empty() || draft.task_id.len() > 128 {
        return Err(V2Error::InvalidTaskPlan(
            "task_id must be non-empty and <= 128 characters".to_string(),
        ));
    }

    // 1. Validate source URLs, schemes, and forbid embedded credentials.
    validate_url_without_persisted_credentials(&draft.source.source_url, "source_url")?;
    validate_url_without_persisted_credentials(&draft.source.canonical_url, "canonical_url")?;

    // 2. Reject unsupported or unexpanded source kinds.
    if !draft.source_kind.is_directly_downloadable() {
        return Err(V2Error::UnsupportedResource(format!(
            "source kind '{:?}' cannot be executed directly in a single TaskPlan",
            draft.source_kind
        )));
    }

    // 3. Validate transfer strategy compatibility with SourceKind.
    let strategy_compatible = matches!(
        (draft.source_kind, draft.transfer_strategy),
        (
            SourceKind::DirectHttp,
            TransferStrategy::HttpMultiChunk | TransferStrategy::HttpSingleStream
        ) | (
            SourceKind::SingleMedia,
            TransferStrategy::YtDlpManaged
                | TransferStrategy::HttpMultiChunk
                | TransferStrategy::HttpSingleStream
                | TransferStrategy::HlsSegmented
                | TransferStrategy::DashSegmented
        ) | (
            SourceKind::Hls,
            TransferStrategy::HlsSegmented | TransferStrategy::YtDlpManaged
        ) | (
            SourceKind::Dash,
            TransferStrategy::DashSegmented | TransferStrategy::YtDlpManaged
        ) | (SourceKind::LiveStream, TransferStrategy::LiveCapture)
            | (SourceKind::Torrent, TransferStrategy::BitTorrent)
    );
    if !strategy_compatible {
        return Err(V2Error::InvalidTaskPlan(format!(
            "transfer strategy '{:?}' is incompatible with source kind '{:?}'",
            draft.transfer_strategy, draft.source_kind
        )));
    }

    // 4. Validate honest resume strategy compatibility.
    let resume_compatible = match draft.transfer_strategy {
        TransferStrategy::HttpMultiChunk => matches!(
            draft.resume_capability,
            ResumeCapability::ByteExactRange | ResumeCapability::RestartOnly
        ),
        TransferStrategy::HttpSingleStream | TransferStrategy::LiveCapture => matches!(
            draft.resume_capability,
            ResumeCapability::RestartOnly | ResumeCapability::NotSupported
        ),
        TransferStrategy::YtDlpManaged
        | TransferStrategy::HlsSegmented
        | TransferStrategy::DashSegmented
        | TransferStrategy::BitTorrent => matches!(
            draft.resume_capability,
            ResumeCapability::SegmentCheckpoint | ResumeCapability::RestartOnly
        ),
    };
    if !resume_compatible {
        return Err(V2Error::InvalidTaskPlan(format!(
            "resume capability '{:?}' is invalid for transfer strategy '{:?}'",
            draft.resume_capability, draft.transfer_strategy
        )));
    }

    // 5. Validate concurrency bounds.
    let max_allowed = draft.transfer_strategy.max_supported_connections();
    if draft.max_connections == 0 || draft.max_connections > max_allowed {
        return Err(V2Error::InvalidTaskPlan(format!(
            "max_connections {} out of valid range 1..={} for {:?}",
            draft.max_connections, max_allowed, draft.transfer_strategy
        )));
    }

    // 6. Validate retry policy & output path plan.
    draft.retry_policy.validate()?;
    draft.output_plan.validate()?;

    // 7. Validate format IDs, container/codec compatibility, and required external tools.
    if let Some(ref vid) = draft.format_selection.video_format_id {
        validate_stable_format_id(vid)?;
    }
    if let Some(ref aid) = draft.format_selection.audio_format_id {
        validate_stable_format_id(aid)?;
    }
    if let Some(ref v_url) = draft.format_selection.video_stream_url {
        validate_url_without_persisted_credentials(v_url, "video_stream_url")?;
    }
    if let Some(ref a_url) = draft.format_selection.audio_stream_url {
        validate_url_without_persisted_credentials(a_url, "audio_stream_url")?;
    }
    if draft.transfer_strategy == TransferStrategy::YtDlpManaged
        && draft.format_selection.video_format_id.is_none()
        && draft.format_selection.audio_format_id.is_none()
    {
        return Err(V2Error::InvalidTaskPlan(
            "YtDlpManaged plans must bind at least one stable video_format_id or audio_format_id"
                .to_string(),
        ));
    }
    if draft.format_selection.container != draft.output_plan.container {
        return Err(V2Error::InvalidTaskPlan(
            "format_selection.container must match output_plan.container".to_string(),
        ));
    }
    if draft.output_profile == OutputProfile::AudioExtract
        && !draft.format_selection.container.is_audio_only()
    {
        return Err(V2Error::InvalidTaskPlan(
            "AudioExtract profile requires an audio-only output container".to_string(),
        ));
    }
    if let Some(ref vc) = draft.format_selection.video_codec {
        if !draft.format_selection.requires_transcode
            && !draft
                .format_selection
                .container
                .is_video_codec_compatible(vc)
        {
            return Err(V2Error::InvalidTaskPlan(format!(
                "video codec '{}' is incompatible with container {:?} without transcoding",
                vc, draft.format_selection.container
            )));
        }
    }

    let needs_ytdlp = draft.transfer_strategy == TransferStrategy::YtDlpManaged;
    let needs_ffmpeg = draft.format_selection.requires_mux
        || draft.format_selection.requires_transcode
        || draft.transfer_strategy == TransferStrategy::LiveCapture
        || draft
            .output_plan
            .processing_steps
            .iter()
            .any(|s| s.requires_ffmpeg());
    let needs_ffprobe = draft
        .output_plan
        .processing_steps
        .iter()
        .any(|s| s.requires_ffprobe());

    if needs_ytdlp
        && !draft
            .required_tools
            .contains(&ExternalToolRequirement::YtDlp)
    {
        return Err(V2Error::InvalidTaskPlan(
            "missing required_tools entry: ExternalToolRequirement::YtDlp".to_string(),
        ));
    }
    if needs_ffmpeg
        && !draft
            .required_tools
            .contains(&ExternalToolRequirement::Ffmpeg)
    {
        return Err(V2Error::InvalidTaskPlan(
            "missing required_tools entry: ExternalToolRequirement::Ffmpeg".to_string(),
        ));
    }
    if needs_ffprobe
        && !draft
            .required_tools
            .contains(&ExternalToolRequirement::Ffprobe)
    {
        return Err(V2Error::InvalidTaskPlan(
            "missing required_tools entry: ExternalToolRequirement::Ffprobe".to_string(),
        ));
    }

    Ok(())
}
