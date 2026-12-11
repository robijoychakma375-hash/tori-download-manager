use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::EngineError;
use crate::v2::security::redact_sensitive_text;
use crate::v2::state::TaskStage;

/// Typed Download System V2 failure categories (Gate 38.1 Phase 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    InputValidation,
    UnsupportedResource,
    DiscoveryFailure,
    AuthenticationRequired,
    PermissionDenied,
    NetworkTimeout,
    HttpResponseFailure,
    ServerRateLimiting,
    IntegrityMismatch,
    ResumeValidatorMismatch,
    DiskFull,
    FilePermissionError,
    ExternalToolMissing,
    ExternalToolFailure,
    ProcessingFailure,
    Cancellation,
    DatabasePersistenceFailure,
    SecurityPolicyRejection,
}

impl FailureCategory {
    /// Stable machine-readable error code prefix for telemetry and UI matching.
    pub fn default_code(self) -> &'static str {
        match self {
            Self::InputValidation => "E_V2_INPUT_VALIDATION",
            Self::UnsupportedResource => "E_V2_UNSUPPORTED_RESOURCE",
            Self::DiscoveryFailure => "E_V2_DISCOVERY_FAILED",
            Self::AuthenticationRequired => "E_V2_AUTH_REQUIRED",
            Self::PermissionDenied => "E_V2_PERMISSION_DENIED",
            Self::NetworkTimeout => "E_V2_NETWORK_TIMEOUT",
            Self::HttpResponseFailure => "E_V2_HTTP_FAILURE",
            Self::ServerRateLimiting => "E_V2_RATE_LIMITED",
            Self::IntegrityMismatch => "E_V2_INTEGRITY_MISMATCH",
            Self::ResumeValidatorMismatch => "E_V2_RESUME_VALIDATOR_MISMATCH",
            Self::DiskFull => "E_V2_DISK_FULL",
            Self::FilePermissionError => "E_V2_FILE_PERMISSION",
            Self::ExternalToolMissing => "E_V2_TOOL_MISSING",
            Self::ExternalToolFailure => "E_V2_TOOL_FAILED",
            Self::ProcessingFailure => "E_V2_PROCESSING_FAILED",
            Self::Cancellation => "E_V2_CANCELED",
            Self::DatabasePersistenceFailure => "E_V2_DB_PERSISTENCE",
            Self::SecurityPolicyRejection => "E_V2_SECURITY_POLICY",
        }
    }

    /// Default retryability guidance for this failure category.
    pub fn default_retryable(self) -> bool {
        matches!(
            self,
            Self::DiscoveryFailure
                | Self::NetworkTimeout
                | Self::HttpResponseFailure
                | Self::ServerRateLimiting
                | Self::ResumeValidatorMismatch
                | Self::ExternalToolFailure
                | Self::ProcessingFailure
        )
    }
}

/// Orthogonal, UI-safe structured failure record persisted independently of `TaskStage`.
/// All user-facing messages and diagnostic context strings are sanitized to prevent
/// leaking tokens, cookies, signed query parameters, or credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureInfo {
    pub category: FailureCategory,
    pub code: String,
    pub user_message: String,
    pub retryable: bool,
    pub failed_in_stage: Option<TaskStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sanitized_context: Option<String>,
    pub occurred_at: DateTime<Utc>,
}

impl FailureInfo {
    pub fn new(
        category: FailureCategory,
        user_message: impl Into<String>,
        failed_in_stage: Option<TaskStage>,
    ) -> Self {
        Self {
            category,
            code: category.default_code().to_string(),
            user_message: redact_sensitive_text(&user_message.into()),
            retryable: category.default_retryable(),
            failed_in_stage,
            sanitized_context: None,
            occurred_at: Utc::now(),
        }
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = code.into();
        self
    }

    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }

    pub fn with_context(mut self, context: impl AsRef<str>) -> Self {
        let clean = redact_sensitive_text(context.as_ref());
        if !clean.is_empty() {
            self.sanitized_context = Some(clean);
        }
        self
    }
}

/// Foundation error enum for Download System V2 domain validation, state transitions,
/// security policy checks, progress invariants, and SQLite migrations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum V2Error {
    #[error("Invalid input: {0}")]
    InputValidation(String),

    #[error("Unsupported resource: {0}")]
    UnsupportedResource(String),

    #[error("Invalid task plan: {0}")]
    InvalidTaskPlan(String),

    #[error("Invalid state transition from {from} to {to}: {reason}")]
    InvalidStateTransition {
        from: TaskStage,
        to: TaskStage,
        reason: String,
    },

    #[error("Stale run rejected: incoming run {incoming}, active run {active}")]
    StaleRunRejected { incoming: u64, active: u64 },

    #[error("Premature completion rejected: {0}")]
    PrematureCompletion(String),

    #[error("Progress invariant violated: {0}")]
    ProgressInvariant(String),

    #[error("Security policy rejected request: {0}")]
    SecurityPolicyRejected(String),

    #[error("Invalid destination path: {0}")]
    InvalidDestinationPath(String),

    #[error("Database schema/migration error: {0}")]
    DatabaseMigration(String),

    #[error("Database concurrency/persistence error: {0}")]
    DatabasePersistence(String),

    #[error("Invalid HTTP byte range: {0}")]
    InvalidRange(String),

    #[error("Resource changed: {field} expected {expected}, actual {actual}")]
    ResourceChanged {
        field: String,
        expected: String,
        actual: String,
    },

    #[error("Transfer was cancelled")]
    TransferCancelled,

    #[error("Transfer execution failure: {0}")]
    TransferError(String),

    #[error("Processing failure: {0}")]
    ProcessingError(String),

    #[error("Processing was cancelled")]
    ProcessingCancelled,

    #[error("Verification failure: {0}")]
    VerificationError(String),
}

impl V2Error {
    pub fn to_failure_info(&self, stage: Option<TaskStage>) -> FailureInfo {
        match self {
            Self::InputValidation(msg) | Self::InvalidTaskPlan(msg) => {
                FailureInfo::new(FailureCategory::InputValidation, msg, stage)
            }
            Self::UnsupportedResource(msg) => {
                FailureInfo::new(FailureCategory::UnsupportedResource, msg, stage)
            }
            Self::InvalidStateTransition { .. }
            | Self::StaleRunRejected { .. }
            | Self::PrematureCompletion(_)
            | Self::ProgressInvariant(_) => {
                FailureInfo::new(FailureCategory::ProcessingFailure, self.to_string(), stage)
                    .with_retryable(false)
            }
            Self::SecurityPolicyRejected(msg) => {
                FailureInfo::new(FailureCategory::SecurityPolicyRejection, msg, stage)
                    .with_retryable(false)
            }
            Self::InvalidDestinationPath(msg) => {
                FailureInfo::new(FailureCategory::FilePermissionError, msg, stage)
                    .with_retryable(false)
            }
            Self::DatabaseMigration(msg) | Self::DatabasePersistence(msg) => {
                FailureInfo::new(FailureCategory::DatabasePersistenceFailure, msg, stage)
                    .with_retryable(false)
            }
            Self::InvalidRange(msg) => {
                FailureInfo::new(FailureCategory::HttpResponseFailure, msg, stage)
            }
            Self::ResourceChanged {
                field,
                expected,
                actual,
            } => FailureInfo::new(
                FailureCategory::ResumeValidatorMismatch,
                format!(
                    "Resource changed on server: {} expected {} but got {}",
                    field, expected, actual
                ),
                stage,
            )
            .with_retryable(false),
            Self::TransferCancelled | Self::ProcessingCancelled => {
                FailureInfo::new(FailureCategory::Cancellation, self.to_string(), stage)
                    .with_retryable(false)
            }
            Self::TransferError(msg) => {
                FailureInfo::new(FailureCategory::HttpResponseFailure, msg, stage)
            }
            Self::ProcessingError(msg) => {
                FailureInfo::new(FailureCategory::ProcessingFailure, msg, stage)
            }
            Self::VerificationError(msg) => {
                FailureInfo::new(FailureCategory::IntegrityMismatch, msg, stage)
                    .with_retryable(false)
            }
        }
    }
}

impl From<V2Error> for EngineError {
    fn from(err: V2Error) -> Self {
        match err {
            V2Error::InputValidation(m) | V2Error::InvalidTaskPlan(m) => EngineError::InvalidUrl(m),
            V2Error::SecurityPolicyRejected(m) => EngineError::InvalidUrl(m),
            V2Error::InvalidDestinationPath(m) => EngineError::InvalidDestination(m),
            V2Error::InvalidRange(m) => EngineError::InvalidRangeHeader(m),
            V2Error::ResourceChanged {
                field: _,
                expected,
                actual,
            } => EngineError::ETagMismatch {
                expected: Some(expected),
                actual: Some(actual),
            },
            V2Error::TransferCancelled | V2Error::ProcessingCancelled => EngineError::Cancelled,
            other => EngineError::Other(other.to_string()),
        }
    }
}
