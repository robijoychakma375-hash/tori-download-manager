//! Download System V2 Core Foundation (Gate 38.1).
//!
//! Establishes reusable, strongly typed domain models, immutable validated `TaskPlan`,
//! explicit 14-stage task state machine, structured failures, typed progress event contract,
//! Windows destination path validation, and SSRF / DNS-rebinding security foundations without
//! replacing or breaking the functioning `v1.0.9` legacy engine.

pub mod bounded_http;
pub mod capabilities;
pub mod catalog;
pub mod discovery;
pub mod error;
pub mod format;
pub mod input;
pub mod isolation;
pub mod output;
pub mod plan;
pub mod planner;
pub mod processing;
pub mod progress;
pub mod security;
pub mod selection;
pub mod source;
pub mod state;
pub mod state_machine;
pub mod streaming;
pub mod task;
pub mod transfer;
pub mod transition;
pub mod validation;

pub use bounded_http::{
    probe_direct_http_bounded, probe_direct_http_with_client, read_bounded_response,
    read_bounded_response_text, BoundedHttpError, BoundedResponseBody, DirectProbeMetadata,
    ResponseCategory, DEFAULT_BOUNDED_READ_TIMEOUT, DIRECT_PROBE_RANGE_BYTES,
    MAX_DASH_MANIFEST_BYTES, MAX_DIRECT_PROBE_SNIFF_BYTES, MAX_HLS_MANIFEST_BYTES,
    MAX_HTML_RESPONSE_BYTES, MAX_JSON_METADATA_BYTES,
};
pub use capabilities::{
    CollisionPolicy, ExternalToolRequirement, ProcessingStepKind, ResourceSize, ResumeCapability,
    SizeAccuracy, TransferStrategy, VerificationMethod,
};
pub use catalog::{
    build_format_composite_key, checked_combine_sizes, checked_estimate_bitrate_size,
    compute_resource_identity, sanitize_metadata_text, sort_catalog_entries_deterministic,
    validate_codec_token, validate_container_token, AudioCodecFamily, CatalogAudioMetadata,
    CatalogFormatEntry, CatalogNormalizationStats, CatalogVideoMetadata, DynamicRange,
    FormatAvailability, FormatMediaKind, FormatSourceKind, NormalizedFormatCatalog, RawFormatInput,
    VideoCodecFamily, FORMAT_CATALOG_SCHEMA_VERSION, MAX_CATALOG_FORMATS, MAX_CODEC_TOKEN_LEN,
    MAX_CONTAINER_TOKEN_LEN, MAX_TEXT_FIELD_LEN,
};
pub use discovery::{
    cache_ttl_secs, classify_extractor_engine_error, compute_cache_key_v3,
    normalize_ytdlp_single_json, AuthScope, DiscoveryCacheStatus, DiscoveryCancellation,
    DiscoveryCapabilities, DiscoveryError, DiscoveryErrorCode, DiscoveryHandle, DiscoveryMetadata,
    DiscoveryOptions, DiscoveryRequest, DiscoveryResult, DiscoveryStage, DiscoveryStatus,
    ExtractorBackend, MediaDiscoveryCoordinator, MediaResourceKind, PlaylistContextMetadata,
    PlaylistPreviewItem, PlaylistSelectionMode, YtDlpExtractorBackend,
};
pub use error::{FailureCategory, FailureInfo, V2Error};
pub use format::{
    validate_stable_format_id, FallbackPolicy, FormatSelection, OutputContainer, OutputPlan,
    OutputProfile,
};
pub use input::{
    classify_youtube_list_id, is_valid_youtube_video_id, parse_youtube_timestamp_secs,
    DownloadInputController, DuplicateCheckContext, DuplicateCheckResult, DuplicateMatchKind,
    InputAmbiguity, InputValidationError, RecommendedInputAction, ValidatedDownloadInput,
    YoutubeListKind, YoutubeUrlContext, REJECTED_INPUT_SCHEMES,
};
pub use isolation::*;
pub use output::{
    parse_ffmpeg_table_names, parse_output_container_strict, AudioExtractionPlan,
    AudioExtractionProfile, MediaProcessingPlan, OutputContainerDecisionEngine, OutputDecision,
    ProcessingDecisionKind, ToolCapabilitiesSnapshot, ToolTrustOrigin,
};
pub use plan::{PlanRevision, RetryPolicy, TaskPlan, TaskPlanDraft, CURRENT_TASK_PLAN_VERSION};
pub use planner::{
    DownloadTaskPlanner, FormatPlanWithCapability, FormatSelectionMode, FormatSelectionRequest,
    FormatSelectionResult, MetadataStalenessReport, MetadataStalenessStatus,
    PlaylistItemPlanOutcome, PlaylistSelectionPlan, RuntimeExecutionAssessment,
    RuntimeExecutionCapability, SelectionOrigin, StreamFingerprint, StreamSelectionFingerprint,
    ValidatedSelectionPlan,
};
pub use processing::{
    win_finalize, AudioExtractSpec, AudioExtractor, DiagnosticBuffer, FFmpegExecutor,
    FFprobeVerifier, MediaProcessingPipeline, ProcessSupervisor, ProcessingAuditRecorder,
    ProcessingJobSpec, ProcessingProgress, ProcessingStepRecord, ProbeFormat, ProbeResult,
    ProbeStream, RemuxSpec, SafeFinalizer, StreamMuxer, WinJobObject,
    DEFAULT_PROCESSING_TIMEOUT, MAX_STDERR_DIAGNOSTIC_BYTES, MAX_STDERR_DIAGNOSTIC_LINES,
};
pub use progress::{
    ProgressAggregator, ProgressStreamGuard, TaskProgressEventV2, TaskSnapshotV2,
    DEFAULT_EWMA_ALPHA, DEFAULT_STALL_TIMEOUT, MIN_ETA_THROUGHPUT_BPS, PROGRESS_EVENT_V2_VERSION,
};
pub use security::{
    build_secure_http_client, is_canonical_loopback_ip, is_restricted_hostname_v2,
    is_restricted_ip_v2, normalize_hostname, redact_sensitive_text, redact_url_for_log,
    ssrf_safe_redirect_policy_with, validate_http_url_strict, validate_redirect_target,
    validate_url_with_policy, CustomDnsLookupFn, PinnedSsrfDnsResolver, UrlSecurityPolicy,
    ValidatedUrlTarget, DEFAULT_DNS_TIMEOUT, DEFAULT_MAX_REDIRECT_HOPS,
};
pub use selection::{
    language_match_tier, AlternativeOption, AudioQualitySelectionEngine, AudioSelectionIntent,
    AudioSelectionOutcome, BestAudioPolicy, BestVideoPolicy, ChannelPreference,
    ExactSelectionUnavailable, FormatSelectionPolicy, MissingLanguagePolicy,
    PairCompatibilityStatus, SelectionExplanation, StreamPair, StreamPairingEngine,
    VideoQualitySelectionEngine, VideoSelectionIntent, VideoSelectionOutcome,
};
pub use source::{SourceIdentity, SourceKind, UserIntent};
pub use state::{RunId, StageStatus, TaskStage};
pub use state_machine::reconcile_v2_startup_states;
pub use streaming::{
    classify_ytdlp_live_status, inspect_dash_manifest, inspect_hls_manifest, validate_manifest_uri,
    DashManifestInspection, DashPresentationKind, DashSegmentationMode, HlsManifestInspection,
    HlsPlaylistKind, LiveClassification, LiveStatus, ManifestInspectError, NormalizedMediaFormat,
    SubtitleTrackInfo, MAX_DASH_REPRESENTATIONS, MAX_DASH_SEGMENTS_INSPECT, MAX_HLS_RENDITIONS,
    MAX_HLS_SEGMENTS_INSPECT, MAX_HLS_VARIANTS, MAX_MANIFEST_NESTED_DEPTH,
};
pub use task::{DownloadTaskV2, TaskDestinationSummary, CURRENT_TASK_SCHEMA_VERSION};
pub use transition::{
    is_edge_allowed, validate_transition, TransitionGuards, TransitionReceipt, TransitionRequest,
};
pub use validation::{
    is_reparse_point_or_symlink, validate_confined_output_path, validate_safe_destination_root,
    validate_safe_output_filename, validate_supported_scheme, SUPPORTED_DOWNLOAD_SCHEMES,
};
