//! Download System V2 Core Foundation (Gate 38.1).
//!
//! Establishes reusable, strongly typed domain models, immutable validated `TaskPlan`,
//! explicit 14-stage task state machine, structured failures, typed progress event contract,
//! Windows destination path validation, and SSRF / DNS-rebinding security foundations without
//! replacing or breaking the functioning `v1.0.9` legacy engine.

pub mod capabilities;
pub mod error;
pub mod format;
pub mod plan;
pub mod progress;
pub mod security;
pub mod source;
pub mod state;
pub mod task;
pub mod transition;
pub mod validation;

pub use capabilities::{
    CollisionPolicy, ExternalToolRequirement, ProcessingStepKind, ResourceSize, ResumeCapability,
    SizeAccuracy, TransferStrategy, VerificationMethod,
};
pub use error::{FailureCategory, FailureInfo, V2Error};
pub use format::{
    validate_stable_format_id, FallbackPolicy, FormatSelection, OutputContainer, OutputPlan,
    OutputProfile,
};
pub use plan::{PlanRevision, RetryPolicy, TaskPlan, TaskPlanDraft, CURRENT_TASK_PLAN_VERSION};
pub use progress::{
    ProgressStreamGuard, TaskProgressEventV2, MIN_ETA_THROUGHPUT_BPS, PROGRESS_EVENT_V2_VERSION,
};
pub use security::{
    build_secure_http_client, is_canonical_loopback_ip, is_restricted_hostname_v2,
    is_restricted_ip_v2, normalize_hostname, redact_sensitive_text, redact_url_for_log,
    ssrf_safe_redirect_policy_with, validate_http_url_strict, validate_redirect_target,
    validate_url_with_policy, CustomDnsLookupFn, PinnedSsrfDnsResolver, UrlSecurityPolicy,
    ValidatedUrlTarget, DEFAULT_DNS_TIMEOUT, DEFAULT_MAX_REDIRECT_HOPS,
};
pub use source::{SourceIdentity, SourceKind, UserIntent};
pub use state::{RunId, StageStatus, TaskStage};
pub use task::{DownloadTaskV2, TaskDestinationSummary, CURRENT_TASK_SCHEMA_VERSION};
pub use transition::{
    is_edge_allowed, validate_transition, TransitionGuards, TransitionReceipt, TransitionRequest,
};
pub use validation::{
    is_reparse_point_or_symlink, validate_confined_output_path, validate_safe_destination_root,
    validate_safe_output_filename, validate_supported_scheme, SUPPORTED_DOWNLOAD_SCHEMES,
};
