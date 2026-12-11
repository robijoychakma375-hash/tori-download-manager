use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::resolver::models::{DownloadCapability, FilesizeType, MediaMetadata};
use crate::v2::capabilities::{
    CollisionPolicy, ExternalToolRequirement, ProcessingStepKind, ResourceSize, ResumeCapability,
    TransferStrategy, VerificationMethod,
};
use crate::v2::catalog::{
    compute_resource_identity, AudioCodecFamily, CatalogFormatEntry, FormatSourceKind,
    NormalizedFormatCatalog, RawFormatInput, VideoCodecFamily, FORMAT_CATALOG_SCHEMA_VERSION,
};
use crate::v2::discovery::MediaResourceKind;
use crate::v2::error::V2Error;
use crate::v2::format::{
    validate_stable_format_id, FormatSelection, OutputContainer, OutputPlan, OutputProfile,
};
use crate::v2::output::{
    AudioExtractionPlan, AudioExtractionProfile, MediaProcessingPlan,
    OutputContainerDecisionEngine, OutputDecision, ToolCapabilitiesSnapshot,
};
use crate::v2::plan::{
    PlanRevision, RetryPolicy, TaskPlan, TaskPlanDraft, CURRENT_TASK_PLAN_VERSION,
};
use crate::v2::selection::{
    AlternativeOption, AudioQualitySelectionEngine, AudioSelectionIntent, AudioSelectionOutcome,
    ExactSelectionUnavailable, FormatSelectionPolicy, SelectionExplanation, StreamPair,
    StreamPairingEngine, VideoQualitySelectionEngine, VideoSelectionIntent, VideoSelectionOutcome,
};
use crate::v2::source::{SourceIdentity, SourceKind};
use crate::v2::streaming::LiveStatus;

/// Distinguishes explicit user format selections from policy defaults or approved fallbacks (Phase 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionOrigin {
    UserExplicit,
    PolicyRecommended,
    ApprovedFallback,
}

/// High-level request mode for `FormatSelectionRequest` (Phase 9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum FormatSelectionMode {
    Video {
        video_intent: VideoSelectionIntent,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        explicit_audio_format_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        requested_container: Option<OutputContainer>,
        #[serde(default)]
        video_only: bool,
        #[serde(default)]
        allow_transcode: bool,
    },
    AudioExtract {
        audio_intent: AudioSelectionIntent,
        profile: AudioExtractionProfile,
        #[serde(default = "default_true")]
        allow_transcode: bool,
    },
    DirectFile,
}

const fn default_true() -> bool {
    true
}

/// Typed format-selection & TaskPlan creation request (Phase 9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormatSelectionRequest {
    pub task_id: String,
    pub mode: FormatSelectionMode,
    pub policy: FormatSelectionPolicy,
    pub destination_root: PathBuf,
    pub staging_root: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_filename: Option<String>,
    #[serde(default)]
    pub collision_policy: CollisionPolicy,
    #[serde(default)]
    pub existing_destination_filenames: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_connections: Option<u8>,
    #[serde(default)]
    pub retry_policy: RetryPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_at: Option<DateTime<Utc>>,
    /// Explicit user consent to download ONLY the current single video of a `DynamicMixRadio` URL (Phase 10).
    #[serde(default)]
    pub allow_current_video_for_mix: bool,
}

/// Immutable stream characteristics captured at plan creation time for stale-metadata detection (`PLAN-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamFingerprint {
    pub source_format_id: String,
    pub composite_key: String,
    pub resource_identity: String,
    pub container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcodec: Option<VideoCodecFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acodec: Option<AudioCodecFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_language: Option<String>,
    pub size: ResourceSize,
}

impl StreamFingerprint {
    pub fn from_entry(entry: &CatalogFormatEntry) -> Self {
        Self {
            source_format_id: entry.source_format_id.clone(),
            composite_key: entry.composite_key.clone(),
            resource_identity: entry.resource_identity.clone(),
            container: entry.container.clone(),
            width: entry.video_width(),
            height: entry.video_height(),
            fps: entry.video_fps(),
            vcodec: entry.video_codec_family().cloned(),
            acodec: entry.audio_codec_family().cloned(),
            audio_language: entry.audio_language().map(ToString::to_string),
            size: entry.size,
        }
    }
}

/// Snapshot of selected streams bound into a `ValidatedSelectionPlan` for stale-metadata verification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamSelectionFingerprint {
    pub resource_identity: String,
    pub captured_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<StreamFingerprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<StreamFingerprint>,
}

/// Immutable, validated format-selection plan integrating Gate 38.1 `TaskPlan` (Phase 9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedSelectionPlan {
    selection_schema_version: u32,
    task_plan: TaskPlan,
    selection_origin: SelectionOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stream_pair: Option<StreamPair>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_decision: Option<OutputDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio_extraction: Option<AudioExtractionPlan>,
    processing_plan: MediaProcessingPlan,
    explanation: SelectionExplanation,
    fingerprint: StreamSelectionFingerprint,
    will_overwrite_existing: bool,
}

impl ValidatedSelectionPlan {
    pub fn selection_schema_version(&self) -> u32 {
        self.selection_schema_version
    }
    pub fn task_plan(&self) -> &TaskPlan {
        &self.task_plan
    }
    pub fn selection_origin(&self) -> SelectionOrigin {
        self.selection_origin
    }
    pub fn stream_pair(&self) -> Option<&StreamPair> {
        self.stream_pair.as_ref()
    }
    pub fn output_decision(&self) -> Option<&OutputDecision> {
        self.output_decision.as_ref()
    }
    pub fn audio_extraction(&self) -> Option<&AudioExtractionPlan> {
        self.audio_extraction.as_ref()
    }
    pub fn processing_plan(&self) -> &MediaProcessingPlan {
        &self.processing_plan
    }
    pub fn explanation(&self) -> &SelectionExplanation {
        &self.explanation
    }
    pub fn fingerprint(&self) -> &StreamSelectionFingerprint {
        &self.fingerprint
    }
    pub fn will_overwrite_existing(&self) -> bool {
        self.will_overwrite_existing
    }

    /// Creates a brand-new immutable `ValidatedSelectionPlan` with updated non-quality parameters
    /// (destination/collision/connections/retry/schedule), leaving `self` completely unchanged (`PLAN-08`).
    pub fn revise_safely(&self, revision: PlanRevision) -> Result<Self, V2Error> {
        let revised_task_plan = self.task_plan.revise(revision)?;
        Ok(Self {
            selection_schema_version: self.selection_schema_version,
            task_plan: revised_task_plan,
            selection_origin: self.selection_origin,
            stream_pair: self.stream_pair.clone(),
            output_decision: self.output_decision.clone(),
            audio_extraction: self.audio_extraction.clone(),
            processing_plan: self.processing_plan.clone(),
            explanation: self.explanation.clone(),
            fingerprint: self.fingerprint.clone(),
            will_overwrite_existing: self.will_overwrite_existing,
        })
    }
}

/// Top-level outcome returned by `DownloadTaskPlanner::plan` (Phase 9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum FormatSelectionResult {
    Selected(Box<ValidatedSelectionPlan>),
    SelectionUnavailable(ExactSelectionUnavailable),
    Unsupported { reason: String },
}

/// Authoritative backend-derived runtime execution readiness classification (Gate 38.4 Phase 14).
/// The frontend MUST consume this enum from Rust and MUST NOT invent or override execution support.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuntimeExecutionCapability {
    /// Plan can be immediately submitted and executed by the current verified runtime.
    ExecutableNow,
    /// Plan can be persisted cleanly into the supported runtime queue/scheduler (e.g. scheduled direct HTTP).
    QueueableForSupportedRuntime,
    /// Planning succeeded, but execution requires a future Download System V2 gate (e.g. Gate 38.5/38.6).
    RequiresFutureEngine,
    /// Plan requires one or more missing or untrusted external tools.
    RequiresTool,
    /// Plan or selection cannot be executed (e.g. DRM, upcoming live, invalid/unavailable format).
    Unsupported,
}

/// Structured runtime execution assessment attached to a planned or rejected V2 selection (Gate 38.4 Phase 14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeExecutionAssessment {
    pub capability: RuntimeExecutionCapability,
    pub can_start_now: bool,
    pub can_queue: bool,
    pub can_schedule: bool,
    pub supports_custom_connections: bool,
    pub max_supported_connections: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_adapter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_gate: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_tools: Vec<ExternalToolRequirement>,
    pub reason: String,
}

/// Combined atomic planning + authoritative runtime execution assessment payload for Gate 38.4 IPC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormatPlanWithCapability {
    pub result: FormatSelectionResult,
    pub execution: RuntimeExecutionAssessment,
}

/// Structured stale-metadata evaluation status (Phase 9 / `PLAN-07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum MetadataStalenessStatus {
    StillAvailable,
    CharacteristicsChanged { changes: Vec<String> },
    FormatRemoved { missing_format_ids: Vec<String> },
    PairIncompatible { reason: String },
}

/// Report produced when comparing an existing immutable plan against a freshly refreshed catalog (`PLAN-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetadataStalenessReport {
    pub status: MetadataStalenessStatus,
    pub reselection_required: bool,
    pub exact_user_selection_preserved: bool,
    pub available_alternatives: Vec<AlternativeOption>,
}

/// Per-item planning outcome for standard playlists (Phase 10 — NEVER applies one fixed ID pair across items!).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistItemPlanOutcome {
    pub item_index: usize,
    pub resource_identity: String,
    pub result: FormatSelectionResult,
}

/// Aggregated playlist policy planning result (Phase 10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistSelectionPlan {
    pub item_count: usize,
    pub selected_count: usize,
    pub unavailable_count: usize,
    pub unsupported_count: usize,
    pub items: Vec<PlaylistItemPlanOutcome>,
}

/// Download System V2 Format-to-TaskPlan Planner (Phases 9, 10, 11).
pub struct DownloadTaskPlanner;

impl DownloadTaskPlanner {
    /// Atomically runs deterministic format planning and evaluates authoritative runtime execution
    /// capability so the UI receives both the immutable `TaskPlan` and truthful execution gating
    /// in a single round trip (Gate 38.4 Phase 14 & Phase 15).
    pub fn plan_with_capability(
        catalog: &NormalizedFormatCatalog,
        request: &FormatSelectionRequest,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<FormatPlanWithCapability, V2Error> {
        let result = Self::plan(catalog, request, tools)?;
        let execution = Self::assess_selection_result_capability(&result, tools);
        Ok(FormatPlanWithCapability { result, execution })
    }

    /// Evaluates authoritative runtime execution capability for any `FormatSelectionResult`.
    pub fn assess_selection_result_capability(
        result: &FormatSelectionResult,
        tools: &ToolCapabilitiesSnapshot,
    ) -> RuntimeExecutionAssessment {
        match result {
            FormatSelectionResult::Selected(plan) => {
                Self::assess_runtime_execution_capability(plan, tools)
            }
            FormatSelectionResult::SelectionUnavailable(unavail) => RuntimeExecutionAssessment {
                capability: RuntimeExecutionCapability::Unsupported,
                can_start_now: false,
                can_queue: false,
                can_schedule: false,
                supports_custom_connections: false,
                max_supported_connections: 1,
                runtime_adapter: None,
                target_gate: None,
                missing_tools: Vec::new(),
                reason: format!(
                    "Requested selection '{}' is unavailable: {}. Choose an available option before downloading.",
                    unavail.requested, unavail.reason
                ),
            },
            FormatSelectionResult::Unsupported { reason } => RuntimeExecutionAssessment {
                capability: RuntimeExecutionCapability::Unsupported,
                can_start_now: false,
                can_queue: false,
                can_schedule: false,
                supports_custom_connections: false,
                max_supported_connections: 1,
                runtime_adapter: None,
                target_gate: None,
                missing_tools: Vec::new(),
                reason: reason.clone(),
            },
        }
    }

    /// Authoritatively determines whether a `ValidatedSelectionPlan` can be executed by the
    /// currently implemented runtime (Gate 38.4 Phase 14).
    ///
    /// Honesty guarantees:
    /// - Direct HTTP plans (`OutputProfile::DirectFile`) are backed by the verified HTTP
    ///   `DownloadManager` engine (`ExecutableNow` or `QueueableForSupportedRuntime` when scheduled).
    /// - Missing or untrusted external tools always return `RequiresTool`.
    /// - V2 media transfer (exact variant-bound yt-dlp / native HLS / native DASH / Live) and V2
    ///   FFmpeg post-processing (`MuxStreamCopy`, `RemuxStreamCopy`, `ExtractAudio`,
    ///   `TranscodeRequired`) return `RequiresFutureEngine` pointing explicitly to Gate 38.5 / 38.6
    ///   rather than blindly forwarding into an incompatible legacy downloader or silently downgrading.
    pub fn assess_runtime_execution_capability(
        plan: &ValidatedSelectionPlan,
        tools: &ToolCapabilitiesSnapshot,
    ) -> RuntimeExecutionAssessment {
        let task = plan.task_plan();
        let processing = plan.processing_plan();

        let missing_tools: Vec<ExternalToolRequirement> = task
            .required_tools()
            .iter()
            .copied()
            .filter(|req| !tools.is_tool_trusted_and_available(*req))
            .collect();

        if !missing_tools.is_empty() {
            let names: Vec<&str> = missing_tools
                .iter()
                .map(|t| match t {
                    ExternalToolRequirement::YtDlp => "yt-dlp",
                    ExternalToolRequirement::Ffmpeg => "FFmpeg",
                    ExternalToolRequirement::Ffprobe => "FFprobe",
                })
                .collect();
            return RuntimeExecutionAssessment {
                capability: RuntimeExecutionCapability::RequiresTool,
                can_start_now: false,
                can_queue: false,
                can_schedule: false,
                supports_custom_connections: false,
                max_supported_connections: 1,
                runtime_adapter: None,
                target_gate: None,
                missing_tools,
                reason: format!(
                    "Required trusted external tool(s) unavailable: {}. Verify External Tools before executing this plan.",
                    names.join(", ")
                ),
            };
        }

        if !processing.decision.is_executable() || !processing.executable_with_current_tools {
            return RuntimeExecutionAssessment {
                capability: RuntimeExecutionCapability::Unsupported,
                can_start_now: false,
                can_queue: false,
                can_schedule: false,
                supports_custom_connections: false,
                max_supported_connections: 1,
                runtime_adapter: None,
                target_gate: None,
                missing_tools: Vec::new(),
                reason: "Selected format/output plan is marked unsupported by the backend planner."
                    .to_string(),
            };
        }

        match task.output_profile() {
            OutputProfile::DirectFile
                if matches!(
                    task.transfer_strategy(),
                    TransferStrategy::HttpMultiChunk | TransferStrategy::HttpSingleStream
                ) =>
            {
                let supports_multi = task.transfer_strategy() == TransferStrategy::HttpMultiChunk;
                let max_conns = task.transfer_strategy().max_supported_connections();
                let is_scheduled = task.scheduled_at().is_some();
                RuntimeExecutionAssessment {
                    capability: if is_scheduled {
                        RuntimeExecutionCapability::QueueableForSupportedRuntime
                    } else {
                        RuntimeExecutionCapability::ExecutableNow
                    },
                    can_start_now: !is_scheduled,
                    can_queue: true,
                    can_schedule: true,
                    supports_custom_connections: supports_multi,
                    max_supported_connections: max_conns,
                    runtime_adapter: Some("direct_http_engine_v1".to_string()),
                    target_gate: None,
                    missing_tools: Vec::new(),
                    reason: if is_scheduled {
                        "Validated Direct HTTP file plan is ready to be scheduled on the supported HTTP download engine."
                            .to_string()
                    } else if supports_multi {
                        "Validated Direct HTTP file plan is executable now with HTTP Range multi-connection support."
                            .to_string()
                    } else {
                        "Validated Direct HTTP file plan is executable now as a single-stream transfer (server does not advertise HTTP Range support)."
                            .to_string()
                    },
                }
            }
            OutputProfile::AudioExtract => {
                let is_scheduled = task.scheduled_at().is_some();
                RuntimeExecutionAssessment {
                    capability: if is_scheduled {
                        RuntimeExecutionCapability::QueueableForSupportedRuntime
                    } else {
                        RuntimeExecutionCapability::ExecutableNow
                    },
                    can_start_now: !is_scheduled,
                    can_queue: true,
                    can_schedule: true,
                    supports_custom_connections: false,
                    max_supported_connections: 1,
                    runtime_adapter: Some("v2_media_processing_engine".to_string()),
                    target_gate: None,
                    missing_tools: Vec::new(),
                    reason: if is_scheduled {
                        "Validated audio extraction plan is ready to be scheduled on the V2 media processing engine."
                            .to_string()
                    } else {
                        "Validated audio extraction plan is executable now with verified FFmpeg audio conversion."
                            .to_string()
                    },
                }
            }
            OutputProfile::LiveCapture => RuntimeExecutionAssessment {
                capability: RuntimeExecutionCapability::RequiresFutureEngine,
                can_start_now: false,
                can_queue: false,
                can_schedule: false,
                supports_custom_connections: false,
                max_supported_connections: 1,
                runtime_adapter: None,
                target_gate: Some("Gate 38.7".to_string()),
                missing_tools: Vec::new(),
                reason: "V2 live stream capture execution is gated until Gate 38.7."
                    .to_string(),
            },
            OutputProfile::Video => {
                let is_scheduled = task.scheduled_at().is_some();
                let supports_multi = task.transfer_strategy() == TransferStrategy::HttpMultiChunk;
                let max_conns = task.transfer_strategy().max_supported_connections();
                RuntimeExecutionAssessment {
                    capability: if is_scheduled {
                        RuntimeExecutionCapability::QueueableForSupportedRuntime
                    } else {
                        RuntimeExecutionCapability::ExecutableNow
                    },
                    can_start_now: !is_scheduled,
                    can_queue: true,
                    can_schedule: true,
                    supports_custom_connections: supports_multi,
                    max_supported_connections: max_conns,
                    runtime_adapter: Some("v2_media_processing_engine".to_string()),
                    target_gate: None,
                    missing_tools: Vec::new(),
                    reason: if is_scheduled {
                        "Validated video plan is ready to be scheduled on the V2 media processing engine."
                            .to_string()
                    } else {
                        "Validated video format plan is executable now with verified stream remuxing and FFprobe integrity check."
                            .to_string()
                    },
                }
            }
            _ => RuntimeExecutionAssessment {
                capability: RuntimeExecutionCapability::Unsupported,
                can_start_now: false,
                can_queue: false,
                can_schedule: false,
                supports_custom_connections: false,
                max_supported_connections: 1,
                runtime_adapter: None,
                target_gate: None,
                missing_tools: Vec::new(),
                reason: format!(
                    "Output profile {:?} with transfer strategy {:?} is not supported by the current runtime.",
                    task.output_profile(),
                    task.transfer_strategy()
                ),
            },
        }
    }

    /// Plans a validated, immutable `TaskPlan` from a `NormalizedFormatCatalog` + `FormatSelectionRequest`.
    pub fn plan(
        catalog: &NormalizedFormatCatalog,
        request: &FormatSelectionRequest,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<FormatSelectionResult, V2Error> {
        if request.task_id.trim().is_empty() || request.task_id.len() > 128 {
            return Err(V2Error::InvalidTaskPlan(
                "task_id must be non-empty and <= 128 characters".to_string(),
            ));
        }

        // Enforce Phase 10 DRM, Live Upcoming, Playlist, and DynamicMixRadio rules upfront!
        if catalog.drm_protected {
            return Ok(FormatSelectionResult::Unsupported {
                reason: "Resource is DRM-protected; TORI does not bypass DRM or access controls."
                    .to_string(),
            });
        }

        if catalog.live_status == LiveStatus::Upcoming {
            return Ok(FormatSelectionResult::Unsupported {
                reason: "Scheduled upcoming live stream has not started; cannot plan download."
                    .to_string(),
            });
        }

        if catalog.resource_kind == MediaResourceKind::Playlist {
            return Ok(FormatSelectionResult::Unsupported {
                reason: "Playlists cannot be bound into a single TaskPlan; use DownloadTaskPlanner::plan_playlist_items."
                    .to_string(),
            });
        }

        if catalog.resource_kind == MediaResourceKind::Unsupported {
            return Ok(FormatSelectionResult::Unsupported {
                reason: "Resource kind is unsupported and cannot be planned.".to_string(),
            });
        }

        if catalog.resource_kind == MediaResourceKind::DynamicMixRadio
            && !request.allow_current_video_for_mix
        {
            return Ok(FormatSelectionResult::Unsupported {
                reason: "DynamicMixRadio cannot be auto-expanded; explicitly set allow_current_video_for_mix=true to plan only the current video."
                    .to_string(),
            });
        }

        match &request.mode {
            FormatSelectionMode::DirectFile => Self::plan_direct_file(catalog, request),
            FormatSelectionMode::AudioExtract {
                audio_intent,
                profile,
                allow_transcode,
            } => Self::plan_audio_extract(
                catalog,
                request,
                audio_intent,
                profile,
                *allow_transcode,
                tools,
            ),
            FormatSelectionMode::Video {
                video_intent,
                explicit_audio_format_id,
                requested_container,
                video_only,
                allow_transcode,
            } => Self::plan_video(
                catalog,
                request,
                video_intent,
                explicit_audio_format_id.as_deref(),
                requested_container.as_ref(),
                *video_only,
                *allow_transcode,
                tools,
            ),
        }
    }

    /// Evaluates a standard playlist item-by-item against a shared policy template (Phase 10).
    /// Each item is resolved independently against its own catalog (NEVER reuses one fixed format ID pair!).
    pub fn plan_playlist_items(
        item_catalogs: &[NormalizedFormatCatalog],
        request_template: &FormatSelectionRequest,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<PlaylistSelectionPlan, V2Error> {
        let mut items = Vec::with_capacity(item_catalogs.len());
        let mut selected_count = 0usize;
        let mut unavailable_count = 0usize;
        let mut unsupported_count = 0usize;

        for (idx, cat) in item_catalogs.iter().enumerate() {
            let mut item_req = request_template.clone();
            item_req.task_id = format!("{}-item-{}", request_template.task_id, idx + 1);
            // Prevent one fixed format ID pair from being blindly forced across heterogeneous playlist items.
            if matches!(
                item_req.mode,
                FormatSelectionMode::Video {
                    video_intent: VideoSelectionIntent::ExactFormat { .. },
                    ..
                }
            ) {
                return Err(V2Error::InvalidTaskPlan(
                    "playlist policy planning forbids binding a single ExactFormat ID across all playlist items; use a policy intent (BestQuality / PreferredResolution / etc.)".to_string(),
                ));
            }
            let result = Self::plan(cat, &item_req, tools)?;
            match &result {
                FormatSelectionResult::Selected(_) => selected_count += 1,
                FormatSelectionResult::SelectionUnavailable(_) => unavailable_count += 1,
                FormatSelectionResult::Unsupported { .. } => unsupported_count += 1,
            }
            items.push(PlaylistItemPlanOutcome {
                item_index: idx + 1,
                resource_identity: cat.resource_identity.clone(),
                result,
            });
        }

        Ok(PlaylistSelectionPlan {
            item_count: items.len(),
            selected_count,
            unavailable_count,
            unsupported_count,
            items,
        })
    }

    /// Compares an existing immutable `ValidatedSelectionPlan` against a refreshed
    /// `NormalizedFormatCatalog` (Phase 9 / `PLAN-07`).
    /// Never mutates the plan or silently substitutes another format for an exact user selection.
    pub fn evaluate_metadata_staleness(
        existing: &ValidatedSelectionPlan,
        refreshed: &NormalizedFormatCatalog,
        tools: &ToolCapabilitiesSnapshot,
    ) -> MetadataStalenessReport {
        let alts: Vec<AlternativeOption> = refreshed
            .formats
            .iter()
            .filter(|f| f.availability.is_available() && !f.drm_protected)
            .map(AlternativeOption::from_entry)
            .collect();

        if refreshed.resource_identity != existing.fingerprint.resource_identity {
            return MetadataStalenessReport {
                status: MetadataStalenessStatus::PairIncompatible {
                    reason: format!(
                        "refreshed catalog resource '{}' does not match planned resource '{}'",
                        refreshed.resource_identity, existing.fingerprint.resource_identity
                    ),
                },
                reselection_required: true,
                exact_user_selection_preserved: true,
                available_alternatives: alts,
            };
        }

        let mut missing = Vec::new();
        let mut changes = Vec::new();

        let refreshed_video = match &existing.fingerprint.video {
            Some(v_fp) => match refreshed.find_by_source_id(&v_fp.source_format_id) {
                Some(entry) if entry.availability.is_available() && !entry.drm_protected => {
                    diff_stream_fingerprint("video", v_fp, entry, &mut changes);
                    Some(entry)
                }
                _ => {
                    missing.push(v_fp.source_format_id.clone());
                    None
                }
            },
            None => None,
        };

        let refreshed_audio = match &existing.fingerprint.audio {
            Some(a_fp) => match refreshed.find_by_source_id(&a_fp.source_format_id) {
                Some(entry) if entry.availability.is_available() && !entry.drm_protected => {
                    diff_stream_fingerprint("audio", a_fp, entry, &mut changes);
                    Some(entry)
                }
                _ => {
                    missing.push(a_fp.source_format_id.clone());
                    None
                }
            },
            None => None,
        };

        if !missing.is_empty() {
            return MetadataStalenessReport {
                status: MetadataStalenessStatus::FormatRemoved {
                    missing_format_ids: missing,
                },
                reselection_required: true,
                exact_user_selection_preserved: true,
                available_alternatives: alts,
            };
        }

        // Verify paired compatibility still holds after refresh!
        if let (Some(v), Some(a)) = (refreshed_video, refreshed_audio) {
            let allow_transcode = existing.task_plan.format_selection().requires_transcode;
            let container = &existing.task_plan.format_selection().container;
            if let Err(err) = StreamPairingEngine::pair_explicit_entries(
                v,
                Some(a),
                Some(container),
                allow_transcode,
                tools,
            ) {
                return MetadataStalenessReport {
                    status: MetadataStalenessStatus::PairIncompatible {
                        reason: err.to_string(),
                    },
                    reselection_required: true,
                    exact_user_selection_preserved: true,
                    available_alternatives: alts,
                };
            }
        }

        if !changes.is_empty() {
            return MetadataStalenessReport {
                status: MetadataStalenessStatus::CharacteristicsChanged { changes },
                reselection_required: true,
                exact_user_selection_preserved: true,
                available_alternatives: alts,
            };
        }

        MetadataStalenessReport {
            status: MetadataStalenessStatus::StillAvailable,
            reselection_required: false,
            exact_user_selection_preserved: true,
            available_alternatives: alts,
        }
    }

    /// Legacy compatibility bridge converting a `v1.0.9` `MediaMetadata` into a `NormalizedFormatCatalog`
    /// without altering legacy `MediaMetadata` or `ResolvedMediaFormat` structures (`PLAN-10`, Phase 11).
    pub fn catalog_from_legacy_metadata(
        legacy: &MediaMetadata,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<NormalizedFormatCatalog, V2Error> {
        let source = SourceIdentity {
            source_url: legacy.source_url.clone(),
            canonical_url: legacy.webpage_url.clone(),
            platform: Some(legacy.site_name.to_ascii_lowercase()),
            external_id: (!legacy.media_id.trim().is_empty()).then(|| legacy.media_id.clone()),
        };
        let resource_identity = compute_resource_identity(&source, None);

        let resource_kind = if legacy.is_direct_media && legacy.extractor == "direct_http" {
            MediaResourceKind::DirectFile
        } else if legacy.extractor == "hls" {
            MediaResourceKind::HlsStream
        } else if legacy.extractor == "dash" {
            MediaResourceKind::DashStream
        } else {
            MediaResourceKind::SingleVideo
        };

        let mut inputs = Vec::with_capacity(legacy.formats.len());
        for f in &legacy.formats {
            let source_kind = match f.download_capability {
                DownloadCapability::NativeHttp => FormatSourceKind::DirectHttp,
                DownloadCapability::NativeHls => FormatSourceKind::HlsVariant,
                DownloadCapability::NativeDash => FormatSourceKind::DashRepresentation,
                DownloadCapability::ManagedExtractor => FormatSourceKind::YtDlp,
            };
            let size = match f.filesize_type {
                FilesizeType::Exact => f
                    .filesize
                    .filter(|&b| b > 0)
                    .map(ResourceSize::Exact)
                    .unwrap_or(ResourceSize::Unknown),
                FilesizeType::Estimated => f
                    .filesize_approx
                    .or(f.filesize)
                    .filter(|&b| b > 0)
                    .map(ResourceSize::Estimated)
                    .unwrap_or(ResourceSize::Unknown),
                FilesizeType::Unknown => ResourceSize::Unknown,
            };

            let mut deps = Vec::new();
            if f.download_capability == DownloadCapability::ManagedExtractor {
                deps.push(ExternalToolRequirement::YtDlp);
            }
            if f.requires_merge
                || matches!(
                    f.download_capability,
                    DownloadCapability::NativeHls | DownloadCapability::NativeDash
                )
            {
                deps.push(ExternalToolRequirement::Ffmpeg);
            }

            inputs.push(RawFormatInput {
                format_id: f.format_id.clone(),
                source_kind,
                extractor: legacy.extractor.clone(),
                has_video: f.has_video,
                has_audio: f.has_audio,
                width: f.width,
                height: f.height,
                fps: f.fps,
                vcodec: f.vcodec.clone(),
                acodec: f.acodec.clone(),
                pixel_format: None,
                dynamic_range: None,
                video_bitrate_kbps: if f.has_video && !f.has_audio {
                    f.bitrate_kbps
                } else {
                    None
                },
                audio_bitrate_kbps: if f.has_audio && !f.has_video {
                    f.bitrate_kbps
                } else {
                    None
                },
                total_bitrate_kbps: f.bitrate_kbps,
                sample_rate_hz: f.sample_rate,
                channels: f.audio_channels.and_then(|c| u8::try_from(c).ok()),
                channel_layout: None,
                language: None,
                is_descriptive_commentary: false,
                is_default_audio: false,
                container: f.container.clone(),
                protocol: f.protocol.clone(),
                size,
                audio_group_id: None,
                available: f.unavailable_reason.is_none(),
                unavailable_reason: f.unavailable_reason.clone(),
                drm_protected: false,
                auth_required: false,
                expired: false,
                resume_capability: None,
                tool_dependencies: deps,
                format_note: f.format_note.clone(),
            });
        }

        NormalizedFormatCatalog::build(
            resource_identity,
            source,
            resource_kind,
            LiveStatus::Vod,
            Some(legacy.title.clone()),
            legacy.duration_seconds,
            Utc::now(),
            Some("legacy_v1_bridge".to_string()),
            false,
            Vec::new(),
            &inputs,
            tools,
        )
    }

    fn plan_direct_file(
        catalog: &NormalizedFormatCatalog,
        request: &FormatSelectionRequest,
    ) -> Result<FormatSelectionResult, V2Error> {
        let Some(entry) = catalog
            .formats
            .iter()
            .find(|f| f.availability.is_available() && !f.drm_protected)
        else {
            return Ok(FormatSelectionResult::Unsupported {
                reason: "No available direct file format in catalog.".to_string(),
            });
        };

        let container = crate::v2::output::parse_output_container_strict(&entry.container)
            .unwrap_or_else(|_| OutputContainer::RawDirect(entry.container.clone()));
        let filename = OutputContainerDecisionEngine::build_safe_output_filename(
            request.preferred_filename.as_deref(),
            catalog.title.as_deref(),
            &container,
        )?;
        let (resolved_name, _final_path, will_overwrite) =
            OutputContainerDecisionEngine::resolve_output_path_with_collision(
                &request.destination_root,
                &filename,
                request.collision_policy,
                &request.existing_destination_filenames,
            )?;

        let transfer_strategy = if entry.resume_capability == ResumeCapability::ByteExactRange {
            TransferStrategy::HttpMultiChunk
        } else {
            TransferStrategy::HttpSingleStream
        };
        let max_conns = request
            .max_connections
            .unwrap_or(if transfer_strategy == TransferStrategy::HttpMultiChunk {
                8
            } else {
                1
            })
            .clamp(1, transfer_strategy.max_supported_connections());

        let temp_path = request
            .staging_root
            .join(format!("{}.tdm-part", request.task_id));

        let output_plan = OutputPlan {
            destination_root: request.destination_root.clone(),
            final_filename: resolved_name,
            temp_path,
            container: container.clone(),
            collision_policy: request.collision_policy,
            processing_steps: vec![ProcessingStepKind::AtomicPublish],
            verification_method: VerificationMethod::ContiguousChunks,
        };

        let draft = TaskPlanDraft {
            plan_version: CURRENT_TASK_PLAN_VERSION,
            task_id: request.task_id.clone(),
            source: catalog.source.clone(),
            source_kind: SourceKind::DirectHttp,
            output_profile: OutputProfile::DirectFile,
            format_selection: FormatSelection {
                video_format_id: Some(entry.source_format_id.clone()),
                audio_format_id: None,
                video_codec: entry
                    .video_codec_family()
                    .map(|c| c.canonical_name().to_string()),
                audio_codec: entry
                    .audio_codec_family()
                    .map(|c| c.canonical_name().to_string()),
                video_stream_url: None,
                audio_stream_url: None,
                container: container.clone(),
                requires_mux: false,
                requires_transcode: false,
                expected_size: entry.size,
                fallback_policy: request.policy.fallback_policy,
            },
            required_tools: Vec::new(),
            transfer_strategy,
            output_plan,
            max_connections: max_conns,
            retry_policy: request.retry_policy,
            resume_capability: entry.resume_capability,
            created_at: Utc::now(),
            scheduled_at: request.scheduled_at,
        };

        let task_plan = TaskPlan::try_new(draft)?;
        let processing_plan = MediaProcessingPlan {
            selected_video_format_id: Some(entry.source_format_id.clone()),
            selected_audio_format_id: None,
            output_container: container,
            decision: crate::v2::output::ProcessingDecisionKind::DirectCopy,
            required_tools: Vec::new(),
            required_muxer: None,
            required_video_encoder: None,
            required_audio_encoder: None,
            expected_stages: vec![ProcessingStepKind::AtomicPublish],
            ffmpeg_arg_template: Vec::new(),
            failure_conditions: vec!["http_transfer_failed".to_string()],
            verification_method: VerificationMethod::ContiguousChunks,
            executable_with_current_tools: true,
        };

        Ok(FormatSelectionResult::Selected(Box::new(
            ValidatedSelectionPlan {
                selection_schema_version: FORMAT_CATALOG_SCHEMA_VERSION,
                task_plan,
                selection_origin: SelectionOrigin::PolicyRecommended,
                stream_pair: None,
                output_decision: None,
                audio_extraction: None,
                processing_plan,
                explanation: SelectionExplanation {
                    policy_summary: "Direct HTTP file download".to_string(),
                    user_requested: "DirectFile".to_string(),
                    used_approved_fallback: false,
                    decision_steps: vec![format!(
                        "Bound direct file format '{}' with resume capability {:?}.",
                        entry.source_format_id, entry.resume_capability
                    )],
                    tie_breaker_applied: "first_available_direct".to_string(),
                },
                fingerprint: StreamSelectionFingerprint {
                    resource_identity: catalog.resource_identity.clone(),
                    captured_at: Utc::now(),
                    video: Some(StreamFingerprint::from_entry(entry)),
                    audio: None,
                },
                will_overwrite_existing: will_overwrite,
            },
        )))
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_video(
        catalog: &NormalizedFormatCatalog,
        request: &FormatSelectionRequest,
        video_intent: &VideoSelectionIntent,
        explicit_audio_id: Option<&str>,
        requested_container: Option<&OutputContainer>,
        video_only: bool,
        allow_transcode: bool,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<FormatSelectionResult, V2Error> {
        if let Some(aid) = explicit_audio_id {
            validate_stable_format_id(aid)?;
        }

        let mut policy = request.policy.clone();
        if let Some(c) = requested_container {
            policy.best_video.preferred_container = Some(c.clone());
        }
        policy.best_video.allow_transcode = allow_transcode;
        policy.best_video.allow_video_only = video_only;

        let video_outcome = VideoQualitySelectionEngine::select(catalog, video_intent, &policy)?;
        let (video_entry, mut explanation) = match video_outcome {
            VideoSelectionOutcome::Selected { entry, explanation } => (entry, explanation),
            VideoSelectionOutcome::Unavailable(unavail) => {
                return Ok(FormatSelectionResult::SelectionUnavailable(unavail));
            }
        };

        let (pair, audio_entry_opt) = if let Some(aid) = explicit_audio_id {
            let pair = StreamPairingEngine::pair_explicit_ids(
                catalog,
                &video_entry.source_format_id,
                Some(aid),
                requested_container,
                allow_transcode,
                tools,
            )?;
            let audio_entry = catalog.find_by_source_id(aid).cloned();
            (pair, audio_entry)
        } else {
            let pair = StreamPairingEngine::pair_for_video(
                catalog,
                &video_entry,
                &policy.best_audio,
                requested_container,
                video_only,
                allow_transcode,
                tools,
            )?;
            let audio_entry = pair
                .audio_format_id
                .as_deref()
                .and_then(|aid| catalog.find_by_source_id(aid))
                .cloned();
            (pair, audio_entry)
        };

        let output_decision = OutputContainerDecisionEngine::evaluate_video_output(
            &video_entry,
            audio_entry_opt.as_ref(),
            &pair.output_container_candidate,
            allow_transcode,
            tools,
        )?;
        if !output_decision.decision.is_executable() {
            return Ok(FormatSelectionResult::Unsupported {
                reason: output_decision.explanation,
            });
        }

        let filename = OutputContainerDecisionEngine::build_safe_output_filename(
            request.preferred_filename.as_deref(),
            catalog.title.as_deref(),
            &output_decision.final_container,
        )?;
        let (resolved_name, _final_path, will_overwrite) =
            OutputContainerDecisionEngine::resolve_output_path_with_collision(
                &request.destination_root,
                &filename,
                request.collision_policy,
                &request.existing_destination_filenames,
            )?;

        let (source_kind, transfer_strategy, output_profile, resume_capability) =
            resolve_transport_contract(catalog, &video_entry, false);

        let mut required_tools = output_decision.processing_plan.required_tools.clone();
        if transfer_strategy == TransferStrategy::YtDlpManaged
            && !required_tools.contains(&ExternalToolRequirement::YtDlp)
        {
            required_tools.push(ExternalToolRequirement::YtDlp);
        }
        if transfer_strategy == TransferStrategy::LiveCapture
            && !required_tools.contains(&ExternalToolRequirement::Ffmpeg)
        {
            required_tools.push(ExternalToolRequirement::Ffmpeg);
        }

        if catalog.resource_kind == MediaResourceKind::DynamicMixRadio {
            explanation.decision_steps.push(
                "DynamicMixRadio preserved: planned current single video only without expanding Mix queue."
                    .to_string(),
            );
        }

        let max_conns = request
            .max_connections
            .unwrap_or(1)
            .clamp(1, transfer_strategy.max_supported_connections());
        let temp_path = request.staging_root.join(&request.task_id);

        let output_plan = OutputPlan {
            destination_root: request.destination_root.clone(),
            final_filename: resolved_name,
            temp_path,
            container: output_decision.final_container.clone(),
            collision_policy: request.collision_policy,
            processing_steps: output_decision.processing_plan.expected_stages.clone(),
            verification_method: output_decision.processing_plan.verification_method.clone(),
        };

        let draft = TaskPlanDraft {
            plan_version: CURRENT_TASK_PLAN_VERSION,
            task_id: request.task_id.clone(),
            source: catalog.source.clone(),
            source_kind,
            output_profile,
            format_selection: FormatSelection {
                video_format_id: Some(pair.video_format_id.clone()),
                audio_format_id: pair.audio_format_id.clone(),
                video_codec: video_entry
                    .video_codec_family()
                    .map(|c| c.canonical_name().to_string()),
                audio_codec: audio_entry_opt
                    .as_ref()
                    .and_then(|a| a.audio_codec_family())
                    .or_else(|| video_entry.audio_codec_family())
                    .map(|c| c.canonical_name().to_string()),
                video_stream_url: None,
                audio_stream_url: None,
                container: output_decision.final_container.clone(),
                requires_mux: output_decision.requires_mux,
                requires_transcode: output_decision.requires_transcode,
                expected_size: pair.combined_size,
                fallback_policy: policy.fallback_policy,
            },
            required_tools,
            transfer_strategy,
            output_plan,
            max_connections: max_conns,
            retry_policy: request.retry_policy,
            resume_capability,
            created_at: Utc::now(),
            scheduled_at: request.scheduled_at,
        };

        let task_plan = TaskPlan::try_new(draft)?;

        let selection_origin = if explanation.used_approved_fallback {
            SelectionOrigin::ApprovedFallback
        } else if matches!(
            video_intent,
            VideoSelectionIntent::ExactFormat { .. }
                | VideoSelectionIntent::PreferredResolution { exact: true, .. }
                | VideoSelectionIntent::PreferredFps { exact: true, .. }
                | VideoSelectionIntent::PreferredCodec { exact: true, .. }
        ) {
            SelectionOrigin::UserExplicit
        } else {
            SelectionOrigin::PolicyRecommended
        };

        let fingerprint = StreamSelectionFingerprint {
            resource_identity: catalog.resource_identity.clone(),
            captured_at: Utc::now(),
            video: Some(StreamFingerprint::from_entry(&video_entry)),
            audio: audio_entry_opt.as_ref().map(StreamFingerprint::from_entry),
        };

        Ok(FormatSelectionResult::Selected(Box::new(
            ValidatedSelectionPlan {
                selection_schema_version: FORMAT_CATALOG_SCHEMA_VERSION,
                task_plan,
                selection_origin,
                stream_pair: Some(pair),
                processing_plan: output_decision.processing_plan.clone(),
                output_decision: Some(output_decision),
                audio_extraction: None,
                explanation,
                fingerprint,
                will_overwrite_existing: will_overwrite,
            },
        )))
    }

    fn plan_audio_extract(
        catalog: &NormalizedFormatCatalog,
        request: &FormatSelectionRequest,
        audio_intent: &AudioSelectionIntent,
        profile: &AudioExtractionProfile,
        allow_transcode: bool,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<FormatSelectionResult, V2Error> {
        let audio_outcome =
            AudioQualitySelectionEngine::select(catalog, audio_intent, &request.policy, true)?;
        let (audio_entry, explanation) = match audio_outcome {
            AudioSelectionOutcome::Selected { entry, explanation } => (entry, explanation),
            AudioSelectionOutcome::Unavailable(unavail) => {
                return Ok(FormatSelectionResult::SelectionUnavailable(unavail));
            }
        };

        let extract_plan = OutputContainerDecisionEngine::evaluate_audio_extraction(
            &audio_entry,
            profile,
            catalog.duration_secs,
            allow_transcode,
            tools,
        )?;
        if !extract_plan.decision.is_executable() {
            return Ok(FormatSelectionResult::Unsupported {
                reason: extract_plan.explanation,
            });
        }

        let filename = OutputContainerDecisionEngine::build_safe_output_filename(
            request.preferred_filename.as_deref(),
            catalog.title.as_deref(),
            &extract_plan.output_container,
        )?;
        let (resolved_name, _final_path, will_overwrite) =
            OutputContainerDecisionEngine::resolve_output_path_with_collision(
                &request.destination_root,
                &filename,
                request.collision_policy,
                &request.existing_destination_filenames,
            )?;

        let (source_kind, transfer_strategy, _default_profile, resume_capability) =
            resolve_transport_contract(catalog, &audio_entry, true);

        let output_profile = if extract_plan.output_container.is_audio_only() {
            OutputProfile::AudioExtract
        } else {
            OutputProfile::DirectFile
        };

        let mut required_tools = extract_plan.processing_plan.required_tools.clone();
        if transfer_strategy == TransferStrategy::YtDlpManaged
            && !required_tools.contains(&ExternalToolRequirement::YtDlp)
        {
            required_tools.push(ExternalToolRequirement::YtDlp);
        }
        if transfer_strategy == TransferStrategy::LiveCapture
            && !required_tools.contains(&ExternalToolRequirement::Ffmpeg)
        {
            required_tools.push(ExternalToolRequirement::Ffmpeg);
        }

        let max_conns = request
            .max_connections
            .unwrap_or(1)
            .clamp(1, transfer_strategy.max_supported_connections());
        let temp_path = request.staging_root.join(&request.task_id);

        let output_plan = OutputPlan {
            destination_root: request.destination_root.clone(),
            final_filename: resolved_name,
            temp_path,
            container: extract_plan.output_container.clone(),
            collision_policy: request.collision_policy,
            processing_steps: extract_plan.processing_plan.expected_stages.clone(),
            verification_method: extract_plan.processing_plan.verification_method.clone(),
        };

        let draft = TaskPlanDraft {
            plan_version: CURRENT_TASK_PLAN_VERSION,
            task_id: request.task_id.clone(),
            source: catalog.source.clone(),
            source_kind,
            output_profile,
            format_selection: FormatSelection {
                video_format_id: None,
                audio_format_id: Some(audio_entry.source_format_id.clone()),
                video_codec: None,
                audio_codec: audio_entry
                    .audio_codec_family()
                    .map(|c| c.canonical_name().to_string()),
                video_stream_url: None,
                audio_stream_url: None,
                container: extract_plan.output_container.clone(),
                requires_mux: false,
                requires_transcode: extract_plan.decision.requires_transcode(),
                expected_size: extract_plan.estimated_output_size,
                fallback_policy: request.policy.fallback_policy,
            },
            required_tools,
            transfer_strategy,
            output_plan,
            max_connections: max_conns,
            retry_policy: request.retry_policy,
            resume_capability,
            created_at: Utc::now(),
            scheduled_at: request.scheduled_at,
        };

        let task_plan = TaskPlan::try_new(draft)?;

        let selection_origin = if explanation.used_approved_fallback {
            SelectionOrigin::ApprovedFallback
        } else if matches!(audio_intent, AudioSelectionIntent::ExactFormat { .. }) {
            SelectionOrigin::UserExplicit
        } else {
            SelectionOrigin::PolicyRecommended
        };

        let fingerprint = StreamSelectionFingerprint {
            resource_identity: catalog.resource_identity.clone(),
            captured_at: Utc::now(),
            video: None,
            audio: Some(StreamFingerprint::from_entry(&audio_entry)),
        };

        Ok(FormatSelectionResult::Selected(Box::new(
            ValidatedSelectionPlan {
                selection_schema_version: FORMAT_CATALOG_SCHEMA_VERSION,
                task_plan,
                selection_origin,
                stream_pair: None,
                output_decision: None,
                processing_plan: extract_plan.processing_plan.clone(),
                audio_extraction: Some(extract_plan),
                explanation,
                fingerprint,
                will_overwrite_existing: will_overwrite,
            },
        )))
    }
}

fn resolve_transport_contract(
    catalog: &NormalizedFormatCatalog,
    primary_entry: &CatalogFormatEntry,
    is_audio_extract: bool,
) -> (
    SourceKind,
    TransferStrategy,
    OutputProfile,
    ResumeCapability,
) {
    if catalog.live_status == LiveStatus::LiveNow
        || catalog.resource_kind == MediaResourceKind::LiveStream
        || primary_entry.source_kind == FormatSourceKind::LiveStream
    {
        // Live streams NEVER claim ByteExactRange (`Phase 10`!).
        let resume = match primary_entry.resume_capability {
            ResumeCapability::RestartOnly => ResumeCapability::RestartOnly,
            _ => ResumeCapability::NotSupported,
        };
        return (
            SourceKind::LiveStream,
            TransferStrategy::LiveCapture,
            OutputProfile::LiveCapture,
            resume,
        );
    }

    match primary_entry.source_kind {
        FormatSourceKind::DirectHttp => {
            let strategy = if primary_entry.resume_capability == ResumeCapability::ByteExactRange {
                TransferStrategy::HttpMultiChunk
            } else {
                TransferStrategy::HttpSingleStream
            };
            let resume = match strategy {
                TransferStrategy::HttpMultiChunk => ResumeCapability::ByteExactRange,
                _ => ResumeCapability::RestartOnly,
            };
            (
                SourceKind::DirectHttp,
                strategy,
                if is_audio_extract {
                    OutputProfile::AudioExtract
                } else {
                    OutputProfile::DirectFile
                },
                resume,
            )
        }
        FormatSourceKind::HlsVariant | FormatSourceKind::HlsAudioRendition => (
            SourceKind::Hls,
            TransferStrategy::HlsSegmented,
            if is_audio_extract {
                OutputProfile::AudioExtract
            } else {
                OutputProfile::Video
            },
            ResumeCapability::SegmentCheckpoint,
        ),
        FormatSourceKind::DashRepresentation => (
            SourceKind::Dash,
            TransferStrategy::DashSegmented,
            if is_audio_extract {
                OutputProfile::AudioExtract
            } else {
                OutputProfile::Video
            },
            ResumeCapability::SegmentCheckpoint,
        ),
        FormatSourceKind::YtDlp | FormatSourceKind::LiveStream => (
            SourceKind::SingleMedia,
            TransferStrategy::YtDlpManaged,
            if is_audio_extract {
                OutputProfile::AudioExtract
            } else {
                OutputProfile::Video
            },
            ResumeCapability::SegmentCheckpoint,
        ),
    }
}

fn diff_stream_fingerprint(
    role: &str,
    expected: &StreamFingerprint,
    actual: &CatalogFormatEntry,
    changes: &mut Vec<String>,
) {
    if expected.height != actual.video_height() {
        changes.push(format!(
            "{} '{}' height changed from {:?} to {:?}",
            role,
            expected.source_format_id,
            expected.height,
            actual.video_height()
        ));
    }
    if expected.fps != actual.video_fps() {
        changes.push(format!(
            "{} '{}' fps changed from {:?} to {:?}",
            role,
            expected.source_format_id,
            expected.fps,
            actual.video_fps()
        ));
    }
    if expected.vcodec.as_ref() != actual.video_codec_family() {
        changes.push(format!(
            "{} '{}' vcodec changed from {:?} to {:?}",
            role,
            expected.source_format_id,
            expected.vcodec,
            actual.video_codec_family()
        ));
    }
    if expected.acodec.as_ref() != actual.audio_codec_family() {
        changes.push(format!(
            "{} '{}' acodec changed from {:?} to {:?}",
            role,
            expected.source_format_id,
            expected.acodec,
            actual.audio_codec_family()
        ));
    }
    if !expected.container.eq_ignore_ascii_case(&actual.container) {
        changes.push(format!(
            "{} '{}' container changed from '{}' to '{}'",
            role, expected.source_format_id, expected.container, actual.container
        ));
    }
    if expected.audio_language.as_deref() != actual.audio_language() {
        changes.push(format!(
            "{} '{}' audio_language changed from {:?} to {:?}",
            role,
            expected.source_format_id,
            expected.audio_language,
            actual.audio_language()
        ));
    }
}
