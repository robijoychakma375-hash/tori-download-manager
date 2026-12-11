use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::actor::AsyncDatabase;
use crate::db::repo::{CacheV3LookupRequest, CacheV3LookupResult, CacheV3Record};
use crate::resolver::extractor::{
    execute_yt_dlp_dump_cancellable, execute_yt_dlp_playlist_dump_cancellable,
    MAX_PLAYLIST_DISCOVERY_ITEMS,
};
use crate::v2::bounded_http::{
    probe_direct_http_with_client, read_bounded_response_text, BoundedHttpError,
    DirectProbeMetadata, ResponseCategory,
};
use crate::v2::capabilities::{ExternalToolRequirement, ResourceSize, ResumeCapability};
use crate::v2::error::{FailureCategory, FailureInfo};
use crate::v2::input::{
    DownloadInputController, InputAmbiguity, InputValidationError, RecommendedInputAction,
    ValidatedDownloadInput,
};
use crate::v2::security::{
    build_secure_http_client, redact_sensitive_text, validate_http_url_strict,
    validate_url_with_policy, UrlSecurityPolicy,
};
use crate::v2::source::{SourceIdentity, SourceKind};
use crate::v2::streaming::{
    classify_ytdlp_live_status, inspect_dash_manifest, inspect_hls_manifest, HlsPlaylistKind,
    LiveClassification, LiveStatus, ManifestInspectError, NormalizedMediaFormat, SubtitleTrackInfo,
    MAX_MANIFEST_NESTED_DEPTH,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Typed resource classification returned in `DiscoveryResult` (Gate 38.2 Phase 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaResourceKind {
    DirectFile,
    SingleVideo,
    AudioResource,
    Playlist,
    DynamicMixRadio,
    HlsStream,
    DashStream,
    LiveStream,
    Unsupported,
}

impl MediaResourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DirectFile => "direct_file",
            Self::SingleVideo => "single_video",
            Self::AudioResource => "audio_resource",
            Self::Playlist => "playlist",
            Self::DynamicMixRadio => "dynamic_mix_radio",
            Self::HlsStream => "hls_stream",
            Self::DashStream => "dash_stream",
            Self::LiveStream => "live_stream",
            Self::Unsupported => "unsupported",
        }
    }

    pub const fn from_source_kind(kind: SourceKind) -> Self {
        match kind {
            SourceKind::DirectHttp => Self::DirectFile,
            SourceKind::SingleMedia => Self::SingleVideo,
            SourceKind::Playlist => Self::Playlist,
            SourceKind::DynamicMixRadio => Self::DynamicMixRadio,
            SourceKind::Hls => Self::HlsStream,
            SourceKind::Dash => Self::DashStream,
            SourceKind::LiveStream => Self::LiveStream,
            SourceKind::Torrent | SourceKind::Unsupported => Self::Unsupported,
        }
    }
}

/// High-level outcome of a discovery request (Gate 38.2 Phase 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryStatus {
    Ready,
    RequiresDisambiguation,
    Cancelled,
    Failed,
    Unsupported,
}

/// Explicit conceptual stages traversed by `MediaDiscoveryCoordinator` (Gate 38.2 Phase 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiscoveryStage {
    InputValidation,
    SourceClassification,
    CacheLookup,
    ExtractorSelection,
    MetadataExtraction,
    ResultNormalization,
    CacheStore,
    Ready,
}

/// Metadata cache status reported on `DiscoveryResult`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryCacheStatus {
    Hit,
    Miss,
    Stored,
    Bypassed,
    NotCacheable,
    VersionInvalidated,
    CorruptEvicted,
}

/// Controls how ambiguous video+playlist URLs are handled (never auto-expands under `AutoSafe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistSelectionMode {
    /// Safe default: NEVER expands video+playlist or Mix/Radio automatically.
    #[default]
    AutoSafe,
    /// Explicitly extract ONLY the current single video.
    SingleVideoOnly,
    /// Explicitly inspect bounded playlist preview (`<= MAX_PLAYLIST_DISCOVERY_ITEMS`).
    ExplicitPlaylistPreview,
}

/// Authorization scope attached to discovery & cache lookups (NEVER holds raw cookies/tokens).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(tag = "scope", content = "hash", rename_all = "snake_case")]
pub enum AuthScope {
    #[default]
    Public,
    /// Opaque caller-hashed scope identifier; never persisted into global public SQLite cache.
    ScopedHash(String),
}

impl AuthScope {
    pub fn as_db_str(&self) -> String {
        match self {
            Self::Public => "public".to_string(),
            Self::ScopedHash(h) => {
                let mut hasher = Sha256::new();
                hasher.update(h.as_bytes());
                format!("scoped:{}", &hex::encode(hasher.finalize())[..16])
            }
        }
    }

    pub fn is_public(&self) -> bool {
        matches!(self, Self::Public)
    }
}

/// Options controlling discovery bounds, timeouts, caching, and session supersession.
#[derive(Debug, Clone)]
pub struct DiscoveryOptions {
    pub timeout: Duration,
    pub probe_timeout: Duration,
    pub force_refresh: bool,
    pub max_playlist_items: usize,
    pub strict_playlist_limit: bool,
    pub playlist_mode: PlaylistSelectionMode,
    pub allow_cache: bool,
    pub auth_scope: AuthScope,
    pub policy: UrlSecurityPolicy,
    pub expected_extractor_version: Option<String>,
    pub session_key: Option<String>,
    pub max_nested_manifest_depth: u8,
}

impl Default for DiscoveryOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            probe_timeout: Duration::from_secs(10),
            force_refresh: false,
            max_playlist_items: 50,
            strict_playlist_limit: false,
            playlist_mode: PlaylistSelectionMode::AutoSafe,
            allow_cache: true,
            auth_scope: AuthScope::Public,
            policy: UrlSecurityPolicy::Production,
            expected_extractor_version: None,
            session_key: None,
            max_nested_manifest_depth: MAX_MANIFEST_NESTED_DEPTH,
        }
    }
}

impl DiscoveryOptions {
    /// Deterministic short hash of discovery options that influence the returned metadata.
    pub fn options_hash(&self) -> String {
        let canonical = format!(
            "mode={:?}|pl={}|depth={}",
            self.playlist_mode,
            self.max_playlist_items.min(MAX_PLAYLIST_DISCOVERY_ITEMS),
            self.max_nested_manifest_depth
                .min(MAX_MANIFEST_NESTED_DEPTH)
        );
        let mut h = Sha256::new();
        h.update(canonical.as_bytes());
        hex::encode(h.finalize())[..16].to_string()
    }
}

/// Typed discovery request contract (Gate 38.2 Phase 2).
#[derive(Debug, Clone)]
pub struct DiscoveryRequest {
    pub request_id: String,
    pub generation_id: u64,
    pub raw_url: String,
    pub options: DiscoveryOptions,
}

/// Cancellation handle issued to callers for cooperative cancellation (Gate 38.2 Phase 3).
#[derive(Debug, Clone)]
pub struct DiscoveryCancellation {
    pub request_id: String,
    pub generation_id: u64,
    token: CancellationToken,
}

impl DiscoveryCancellation {
    pub fn cancel(&self) {
        self.token.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    pub fn token(&self) -> &CancellationToken {
        &self.token
    }
}

/// Active request handle combining identity, monotonic generation, and cancellation token.
#[derive(Debug, Clone)]
pub struct DiscoveryHandle {
    pub request_id: String,
    pub generation_id: u64,
    pub session_key: Option<String>,
    pub cancellation: DiscoveryCancellation,
}

/// All 20 required stable typed discovery error codes (Gate 38.2 Phase 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryErrorCode {
    InvalidUrl,
    UnsupportedProtocol,
    UnsupportedWebsite,
    UnsupportedMediaType,
    VideoUnavailable,
    PrivateContent,
    AuthenticationRequired,
    ExtractorMissing,
    ExtractorOutdatedOrIncompatible,
    ExtractorTimeout,
    UserCancellation,
    NetworkTimeout,
    DnsFailure,
    SsrfPolicyRejection,
    RedirectBlocked,
    ManifestOversized,
    MalformedManifest,
    PlaylistExpansionLimit,
    CacheCorruption,
    ToolExecutionFailure,
}

impl DiscoveryErrorCode {
    pub const fn default_retryable(self) -> bool {
        matches!(
            self,
            Self::ExtractorTimeout
                | Self::NetworkTimeout
                | Self::DnsFailure
                | Self::CacheCorruption
                | Self::ToolExecutionFailure
        )
    }

    pub const fn default_recovery_action(self) -> &'static str {
        match self {
            Self::InvalidUrl => "Verify the URL syntax and try again.",
            Self::UnsupportedProtocol => "Provide an http:// or https:// media or file URL.",
            Self::UnsupportedWebsite => "This website is not supported by the installed extractors.",
            Self::UnsupportedMediaType => "Provide a direct downloadable file, stream manifest, or supported video URL.",
            Self::VideoUnavailable => "Confirm the media is still publicly available on the host platform.",
            Self::PrivateContent => "This media is private or restricted and cannot be accessed.",
            Self::AuthenticationRequired => "This resource requires platform sign-in; TORI does not bypass authentication.",
            Self::ExtractorMissing => "Install or repair yt-dlp via External Tools settings.",
            Self::ExtractorOutdatedOrIncompatible => "Update yt-dlp via External Tools settings and retry.",
            Self::ExtractorTimeout => "Retry metadata discovery or check network stability.",
            Self::UserCancellation => "No action required; request was cancelled.",
            Self::NetworkTimeout => "Check your network connection and retry.",
            Self::DnsFailure => "Verify the hostname and DNS connectivity, then retry.",
            Self::SsrfPolicyRejection => "Local, loopback, private-network, and metadata endpoints are blocked by security policy.",
            Self::RedirectBlocked => "The server attempted an unsafe or excessive redirect chain.",
            Self::ManifestOversized => "The remote manifest exceeded TORI's safe memory bound.",
            Self::MalformedManifest => "The remote HLS/DASH manifest is invalid or violates safe parsing bounds.",
            Self::PlaylistExpansionLimit => "Reduce the playlist preview limit or select specific items.",
            Self::CacheCorruption => "Corrupt cache entry was evicted automatically; retry discovery.",
            Self::ToolExecutionFailure => "Inspect External Tools status and retry discovery.",
        }
    }

    pub const fn to_failure_category(self) -> FailureCategory {
        match self {
            Self::InvalidUrl => FailureCategory::InputValidation,
            Self::UnsupportedProtocol | Self::SsrfPolicyRejection | Self::RedirectBlocked => {
                FailureCategory::SecurityPolicyRejection
            }
            Self::UnsupportedWebsite
            | Self::UnsupportedMediaType
            | Self::VideoUnavailable
            | Self::PlaylistExpansionLimit => FailureCategory::UnsupportedResource,
            Self::PrivateContent => FailureCategory::PermissionDenied,
            Self::AuthenticationRequired => FailureCategory::AuthenticationRequired,
            Self::ExtractorMissing => FailureCategory::ExternalToolMissing,
            Self::ExtractorOutdatedOrIncompatible | Self::ToolExecutionFailure => {
                FailureCategory::ExternalToolFailure
            }
            Self::ExtractorTimeout | Self::NetworkTimeout => FailureCategory::NetworkTimeout,
            Self::UserCancellation => FailureCategory::Cancellation,
            Self::DnsFailure
            | Self::ManifestOversized
            | Self::MalformedManifest
            | Self::CacheCorruption => FailureCategory::DiscoveryFailure,
        }
    }
}

/// UI-safe, secret-redacted discovery error (Gate 38.2 Phase 13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryError {
    pub code: DiscoveryErrorCode,
    pub user_message: String,
    pub retryable: bool,
    pub recovery_action: String,
    pub stage: DiscoveryStage,
}

impl DiscoveryError {
    pub fn new(code: DiscoveryErrorCode, message: impl AsRef<str>, stage: DiscoveryStage) -> Self {
        Self {
            code,
            user_message: redact_sensitive_text(message.as_ref()),
            retryable: code.default_retryable(),
            recovery_action: code.default_recovery_action().to_string(),
            stage,
        }
    }

    pub fn to_failure_info(&self) -> FailureInfo {
        FailureInfo::new(
            self.code.to_failure_category(),
            &self.user_message,
            Some(crate::v2::state::TaskStage::Discovering),
        )
        .with_retryable(self.retryable)
    }
}

/// Bounded playlist preview entry returned during playlist discovery.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistPreviewItem {
    pub index: usize,
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploader: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    pub available: bool,
}

/// Structured playlist or Mix/Radio context attached to `DiscoveryResult`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistContextMetadata {
    pub playlist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_title: Option<String>,
    pub is_dynamic_mix_radio: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_item_count: Option<usize>,
    pub returned_item_count: usize,
    pub max_items_limit: usize,
    pub truncated: bool,
    pub recommended_action: RecommendedInputAction,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<PlaylistPreviewItem>,
}

/// Capability flags surfaced to future Gate 38.3 format selector & Gate 38.4 UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryCapabilities {
    pub resume_capability: ResumeCapability,
    pub supports_format_selection: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires_external_tools: Vec<ExternalToolRequirement>,
    pub can_download_directly: bool,
    pub can_download_current_video_only: bool,
    pub requires_user_disambiguation: bool,
    pub drm_protected: bool,
}

impl Default for DiscoveryCapabilities {
    fn default() -> Self {
        Self {
            resume_capability: ResumeCapability::NotSupported,
            supports_format_selection: false,
            requires_external_tools: Vec::new(),
            can_download_directly: false,
            can_download_current_video_only: false,
            requires_user_disambiguation: false,
            drm_protected: false,
        }
    }
}

/// Normalized media metadata contract (Gate 38.2 Phase 5 — all 19 fields optional when absent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveryMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_id: Option<String>,
    pub source_url: String,
    pub canonical_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator_uploader: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    pub resource_kind: MediaResourceKind,
    pub live_status: LiveStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_recording_available: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_context: Option<PlaylistContextMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_item_count: Option<usize>,
    #[serde(default)]
    pub formats: Vec<NormalizedMediaFormat>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<SubtitleTrackInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_languages: Vec<String>,
    pub estimated_size: ResourceSize,
    pub extracted_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_probe: Option<DirectProbeMetadata>,
}

/// Full typed discovery result returned by `MediaDiscoveryCoordinator` (Gate 38.2 Phase 12).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveryResult {
    pub request_id: String,
    pub generation_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_key: Option<String>,
    pub is_stale: bool,
    pub status: DiscoveryStatus,
    pub source: SourceIdentity,
    pub resource_kind: MediaResourceKind,
    pub recommended_action: RecommendedInputAction,
    pub ambiguity: InputAmbiguity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<DiscoveryMetadata>,
    #[serde(default)]
    pub formats: Vec<NormalizedMediaFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_context: Option<PlaylistContextMetadata>,
    pub live_status: LiveStatus,
    pub cache_status: DiscoveryCacheStatus,
    pub capabilities: DiscoveryCapabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<DiscoveryError>,
    pub stages_completed: Vec<DiscoveryStage>,
    pub elapsed_ms: u64,
}

/// Computes Metadata Cache v3 TTL in seconds by resource kind, live status, and auth scope
/// (Gate 38.2 Phase 10). Returns `0` when caching MUST NOT occur.
pub fn cache_ttl_secs(
    kind: MediaResourceKind,
    live_status: LiveStatus,
    auth_scope: &AuthScope,
) -> u64 {
    if !auth_scope.is_public() {
        return 0;
    }
    if matches!(live_status, LiveStatus::LiveNow | LiveStatus::Upcoming) {
        return 0;
    }
    match kind {
        MediaResourceKind::LiveStream
        | MediaResourceKind::DynamicMixRadio
        | MediaResourceKind::Unsupported => 0,
        MediaResourceKind::DirectFile => 300,
        MediaResourceKind::SingleVideo | MediaResourceKind::AudioResource => 900,
        MediaResourceKind::Playlist => 300,
        MediaResourceKind::HlsStream | MediaResourceKind::DashStream => 180,
    }
}

/// Builds a canonical collision-resistant Metadata Cache v3 key incorporating
/// source identity, resource kind, discovery options hash, and auth scope (never raw secrets).
pub fn compute_cache_key_v3(
    input: &ValidatedDownloadInput,
    kind: MediaResourceKind,
    options_hash: &str,
    auth_scope: &AuthScope,
) -> String {
    let base_id = match (&input.identity.platform, &input.identity.external_id) {
        (Some(p), Some(id)) => format!("{}:{}", p, id),
        _ => {
            let mut h = Sha256::new();
            h.update(input.canonical_url.as_bytes());
            format!("url:{}", &hex::encode(h.finalize())[..24])
        }
    };
    format!(
        "v3:{}:{}:{}:{}",
        kind.as_str(),
        base_id,
        options_hash,
        auth_scope.as_db_str()
    )
}

/// Abstraction over yt-dlp metadata extraction so production uses validated tool leases and
/// deterministic QA tests can verify cancellation, timeouts, live states, and normalization offline.
pub trait ExtractorBackend: Send + Sync {
    fn extractor_name(&self) -> &'static str;

    fn extractor_version<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<String>>;

    fn extract_single_json<'a>(
        &'a self,
        url: &'a str,
        cancel: &'a CancellationToken,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>>;

    fn extract_playlist_json<'a>(
        &'a self,
        url: &'a str,
        limit: usize,
        cancel: &'a CancellationToken,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>>;
}

/// Production `yt-dlp` backend wrapping Gate 38.2 cancellable bounded subprocess execution
/// and existing `ExternalToolsManager` global tool leases (preserves all signing/trust boundaries).
#[derive(Debug, Default)]
pub struct YtDlpExtractorBackend;

impl ExtractorBackend for YtDlpExtractorBackend {
    fn extractor_name(&self) -> &'static str {
        "yt-dlp"
    }

    fn extractor_version<'a>(
        &'a self,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move {
            crate::tools::acquire_global_tool_lease(crate::tools::ToolId::YtDlp).map(|lease| {
                format!(
                    "yt-dlp@{}",
                    lease
                        .path()
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("bundled")
                )
            })
        })
    }

    fn extract_single_json<'a>(
        &'a self,
        url: &'a str,
        cancel: &'a CancellationToken,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        Box::pin(async move {
            execute_yt_dlp_dump_cancellable(url, cancel, Some(timeout))
                .await
                .map_err(|e| classify_extractor_engine_error(&e.to_string()))
        })
    }

    fn extract_playlist_json<'a>(
        &'a self,
        url: &'a str,
        limit: usize,
        cancel: &'a CancellationToken,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        Box::pin(async move {
            execute_yt_dlp_playlist_dump_cancellable(url, Some(limit), cancel, Some(timeout))
                .await
                .map_err(|e| classify_extractor_engine_error(&e.to_string()))
        })
    }
}

/// Maps raw `yt-dlp` / tool errors into the stable Phase 13 `DiscoveryErrorCode` taxonomy.
pub fn classify_extractor_engine_error(raw: &str) -> DiscoveryError {
    let lower = raw.to_ascii_lowercase();
    let code = if lower.contains("was cancelled") || lower.contains("cancelled") {
        DiscoveryErrorCode::UserCancellation
    } else if lower.contains("timed out") || lower.contains("timeout") {
        DiscoveryErrorCode::ExtractorTimeout
    } else if lower.contains("not found") && lower.contains("yt-dlp") {
        DiscoveryErrorCode::ExtractorMissing
    } else if lower.contains("private video") || lower.contains("is private") {
        DiscoveryErrorCode::PrivateContent
    } else if lower.contains("authentication required")
        || lower.contains("login required")
        || lower.contains("sign in")
        || lower.contains("age verification")
        || lower.contains("members-only")
    {
        DiscoveryErrorCode::AuthenticationRequired
    } else if lower.contains("unavailable") || lower.contains("removed") {
        DiscoveryErrorCode::VideoUnavailable
    } else if lower.contains("no supported media extractor")
        || lower.contains("unsupported url")
        || lower.contains("no suitable extractor")
    {
        DiscoveryErrorCode::UnsupportedWebsite
    } else if lower.contains("drm") {
        DiscoveryErrorCode::UnsupportedMediaType
    } else if lower.contains("exceeded maximum memory") {
        DiscoveryErrorCode::ManifestOversized
    } else if lower.contains("outdated") || lower.contains("incompatible") {
        DiscoveryErrorCode::ExtractorOutdatedOrIncompatible
    } else {
        DiscoveryErrorCode::ToolExecutionFailure
    };
    DiscoveryError::new(code, raw, DiscoveryStage::MetadataExtraction)
}

struct InFlightSlot {
    tx: watch::Sender<Option<DiscoveryResult>>,
    shared_cancel: CancellationToken,
    waiters: usize,
}

/// Central Download System V2 media discovery coordinator (Gate 38.2 Phases 2, 3, 5, 10, 12, 13).
///
/// Guarantees:
/// - Read-only metadata inspection (NEVER creates persistent download tasks).
/// - Monotonic generation IDs + per-session supersession (stale responses rejected in backend).
/// - Per-request isolated cancellation (`CAN-08`: cancelling request A never affects request B or downloads).
/// - Coalescing of concurrent duplicate public discovery requests without leaking cancellation across waiters.
pub struct MediaDiscoveryCoordinator {
    extractor: Arc<dyn ExtractorBackend>,
    cache_db: Option<AsyncDatabase>,
    generation_counter: AtomicU64,
    active_requests: Mutex<HashMap<String, CancellationToken>>,
    session_generations: Mutex<HashMap<String, (u64, String)>>,
    in_flight: Mutex<HashMap<String, InFlightSlot>>,
}

impl MediaDiscoveryCoordinator {
    pub fn new(cache_db: Option<AsyncDatabase>) -> Self {
        Self::with_backend(Arc::new(YtDlpExtractorBackend), cache_db)
    }

    pub fn with_backend(
        extractor: Arc<dyn ExtractorBackend>,
        cache_db: Option<AsyncDatabase>,
    ) -> Self {
        Self {
            extractor,
            cache_db,
            generation_counter: AtomicU64::new(0),
            active_requests: Mutex::new(HashMap::new()),
            session_generations: Mutex::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
        }
    }

    /// Allocates a new monotonic discovery handle. If `session_key` is provided, supersedes
    /// and cooperatively cancels any prior active request belonging to the same session.
    pub fn allocate_handle(&self, session_key: Option<&str>) -> DiscoveryHandle {
        let generation_id = self.generation_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let request_id = format!(
            "disc-{}-{}",
            generation_id,
            &Uuid::new_v4().to_string()[..8]
        );
        let token = CancellationToken::new();

        if let Ok(mut active) = self.active_requests.lock() {
            active.insert(request_id.clone(), token.clone());
        }

        let mut superseded_req_id: Option<String> = None;
        if let Some(sk) = session_key {
            if let Ok(mut sessions) = self.session_generations.lock() {
                if let Some((_old_gen, old_req)) =
                    sessions.insert(sk.to_string(), (generation_id, request_id.clone()))
                {
                    superseded_req_id = Some(old_req);
                }
            }
        }

        if let Some(old_req) = superseded_req_id {
            self.cancel_request(&old_req);
        }

        DiscoveryHandle {
            request_id: request_id.clone(),
            generation_id,
            session_key: session_key.map(ToString::to_string),
            cancellation: DiscoveryCancellation {
                request_id,
                generation_id,
                token,
            },
        }
    }

    /// Cancels a single active discovery request by ID. Never affects unrelated requests or downloads.
    pub fn cancel_request(&self, request_id: &str) -> bool {
        if let Ok(active) = self.active_requests.lock() {
            if let Some(tok) = active.get(request_id) {
                tok.cancel();
                return true;
            }
        }
        false
    }

    /// Cancels the active request associated with a UI dialog session (e.g., dialog closed).
    pub fn cancel_session(&self, session_key: &str) -> bool {
        let req_id = self
            .session_generations
            .lock()
            .ok()
            .and_then(|map| map.get(session_key).map(|(_, id)| id.clone()));
        if let Some(id) = req_id {
            self.cancel_request(&id)
        } else {
            false
        }
    }

    /// Backend stale-result guard: returns true iff `generation_id` is still the newest generation
    /// for `session_key` (or if `session_key` is `None`).
    pub fn is_generation_current(&self, session_key: Option<&str>, generation_id: u64) -> bool {
        let Some(sk) = session_key else {
            return true;
        };
        self.session_generations
            .lock()
            .ok()
            .and_then(|map| map.get(sk).map(|(g, _)| *g == generation_id))
            .unwrap_or(true)
    }

    /// Convenience entrypoint that allocates a fresh handle and runs bounded discovery.
    pub async fn discover(&self, raw_url: &str, options: DiscoveryOptions) -> DiscoveryResult {
        let handle = self.allocate_handle(options.session_key.as_deref());
        self.discover_with_handle(handle, raw_url, options).await
    }

    /// Executes full discovery lifecycle with an externally retained `DiscoveryHandle`
    /// (allowing caller cancellation before or during execution).
    pub async fn discover_with_handle(
        &self,
        handle: DiscoveryHandle,
        raw_url: &str,
        options: DiscoveryOptions,
    ) -> DiscoveryResult {
        let result = self
            .execute_discovery_inner(&handle, raw_url, options)
            .await;

        if let Ok(mut active) = self.active_requests.lock() {
            active.remove(&handle.request_id);
        }

        result
    }

    async fn execute_discovery_inner(
        &self,
        handle: &DiscoveryHandle,
        raw_url: &str,
        options: DiscoveryOptions,
    ) -> DiscoveryResult {
        let start = Instant::now();
        let cancel = handle.cancellation.token();
        let mut stages = Vec::with_capacity(8);

        // Pre-flight cancellation check (CAN-01).
        if cancel.is_cancelled() {
            return self.build_cancelled_result(
                handle,
                raw_url,
                DiscoveryStage::InputValidation,
                stages,
                start,
            );
        }

        // Stage 1: INPUT_VALIDATION & Stage 2: SOURCE_CLASSIFICATION (local < 1ms).
        stages.push(DiscoveryStage::InputValidation);
        let validated =
            match DownloadInputController::validate_and_classify(raw_url, options.policy) {
                Ok(v) => v,
                Err(e) => {
                    let err = map_input_validation_error(&e);
                    return self.build_error_result(
                        handle,
                        SourceIdentity {
                            source_url: redact_sensitive_text(raw_url.trim()),
                            canonical_url: redact_sensitive_text(raw_url.trim()),
                            platform: None,
                            external_id: None,
                        },
                        MediaResourceKind::Unsupported,
                        RecommendedInputAction::Unsupported,
                        InputAmbiguity::None,
                        DiscoveryCacheStatus::Bypassed,
                        err,
                        stages,
                        start,
                    );
                }
            };
        stages.push(DiscoveryStage::SourceClassification);

        if cancel.is_cancelled() {
            return self.build_cancelled_result(
                handle,
                &validated.canonical_url,
                DiscoveryStage::SourceClassification,
                stages,
                start,
            );
        }

        // Playlist expansion strict limit check if caller requested strict enforcement.
        if options.strict_playlist_limit
            && options.max_playlist_items > MAX_PLAYLIST_DISCOVERY_ITEMS
        {
            let err = DiscoveryError::new(
                DiscoveryErrorCode::PlaylistExpansionLimit,
                format!(
                    "Requested playlist preview limit {} exceeds maximum allowed {}",
                    options.max_playlist_items, MAX_PLAYLIST_DISCOVERY_ITEMS
                ),
                DiscoveryStage::SourceClassification,
            );
            return self.build_error_result(
                handle,
                validated.identity.clone(),
                MediaResourceKind::Playlist,
                validated.recommended_action,
                validated.ambiguity.clone(),
                DiscoveryCacheStatus::Bypassed,
                err,
                stages,
                start,
            );
        }

        // Handle unsupported input early (e.g. YouTube homepage or Mix without video ID).
        if validated.preliminary_kind == SourceKind::Unsupported
            || (validated.preliminary_kind == SourceKind::DynamicMixRadio
                && validated
                    .youtube
                    .as_ref()
                    .and_then(|y| y.video_id.as_ref())
                    .is_none())
        {
            let err = DiscoveryError::new(
                DiscoveryErrorCode::UnsupportedMediaType,
                if validated.preliminary_kind == SourceKind::DynamicMixRadio {
                    "YouTube Mix/Radio without a specific video ID cannot be expanded as a finite playlist."
                } else {
                    "URL does not identify a supported downloadable media resource."
                },
                DiscoveryStage::SourceClassification,
            );
            return DiscoveryResult {
                request_id: handle.request_id.clone(),
                generation_id: handle.generation_id,
                session_key: handle.session_key.clone(),
                is_stale: !self
                    .is_generation_current(handle.session_key.as_deref(), handle.generation_id),
                status: DiscoveryStatus::Unsupported,
                source: validated.identity,
                resource_kind: MediaResourceKind::from_source_kind(validated.preliminary_kind),
                recommended_action: validated.recommended_action,
                ambiguity: validated.ambiguity,
                metadata: None,
                formats: Vec::new(),
                playlist_context: None,
                live_status: LiveStatus::Unknown,
                cache_status: DiscoveryCacheStatus::NotCacheable,
                capabilities: DiscoveryCapabilities::default(),
                error: Some(err),
                stages_completed: stages,
                elapsed_ms: start.elapsed().as_millis() as u64,
            };
        }

        // Determine preliminary target resource kind for cache key & coalescing.
        let target_kind = determine_target_kind(&validated, options.playlist_mode);
        let opts_hash = options.options_hash();
        let cache_key =
            compute_cache_key_v3(&validated, target_kind, &opts_hash, &options.auth_scope);

        // Stage 3: CACHE_LOOKUP (Metadata Cache v3).
        stages.push(DiscoveryStage::CacheLookup);
        let mut cache_status = DiscoveryCacheStatus::Bypassed;
        let can_use_cache = options.allow_cache
            && !options.force_refresh
            && options.auth_scope.is_public()
            && !matches!(
                target_kind,
                MediaResourceKind::LiveStream | MediaResourceKind::DynamicMixRadio
            );

        if can_use_cache {
            if let Some(ref db) = self.cache_db {
                let lookup_req = CacheV3LookupRequest {
                    cache_key: cache_key.clone(),
                    expected_resource_kind: Some(target_kind.as_str().to_string()),
                    expected_extractor_version: options.expected_extractor_version.clone(),
                    expected_options_hash: Some(opts_hash.clone()),
                    auth_scope: options.auth_scope.as_db_str(),
                };
                let lookup_res = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        return self.build_cancelled_result(
                            handle,
                            &validated.canonical_url,
                            DiscoveryStage::CacheLookup,
                            stages,
                            start,
                        );
                    }
                    r = db.get_format_cache_v3(lookup_req) => r,
                };

                match lookup_res {
                    Ok(CacheV3LookupResult::Hit(rec)) => {
                        match serde_json::from_str::<DiscoveryMetadata>(&rec.metadata_json) {
                            Ok(meta) => {
                                stages.push(DiscoveryStage::Ready);
                                return self.finalize_ready_result(
                                    handle,
                                    &validated,
                                    meta,
                                    DiscoveryCacheStatus::Hit,
                                    options.playlist_mode,
                                    stages,
                                    start,
                                );
                            }
                            Err(_) => {
                                let _ = db.invalidate_format_cache(cache_key.clone()).await;
                                cache_status = DiscoveryCacheStatus::CorruptEvicted;
                            }
                        }
                    }
                    Ok(CacheV3LookupResult::Miss) | Ok(CacheV3LookupResult::ExpiredEvicted) => {
                        cache_status = DiscoveryCacheStatus::Miss;
                    }
                    Ok(CacheV3LookupResult::VersionInvalidated) => {
                        cache_status = DiscoveryCacheStatus::VersionInvalidated;
                    }
                    Ok(CacheV3LookupResult::CorruptEvicted) => {
                        cache_status = DiscoveryCacheStatus::CorruptEvicted;
                    }
                    Err(_) => {
                        cache_status = DiscoveryCacheStatus::Miss;
                    }
                }
            }
        } else {
            cache_status = if options.force_refresh {
                DiscoveryCacheStatus::Bypassed
            } else {
                DiscoveryCacheStatus::NotCacheable
            };
        }

        // Concurrent duplicate discovery coalescing (only for public non-force-refresh calls).
        let coalescing_key = if can_use_cache {
            Some(cache_key.clone())
        } else {
            None
        };

        if let Some(ref ckey) = coalescing_key {
            let maybe_rx = {
                let mut guard = self.in_flight.lock().unwrap();
                if let Some(slot) = guard.get_mut(ckey) {
                    slot.waiters += 1;
                    Some(slot.tx.subscribe())
                } else {
                    let (tx, _rx) = watch::channel(None);
                    guard.insert(
                        ckey.clone(),
                        InFlightSlot {
                            tx,
                            shared_cancel: CancellationToken::new(),
                            waiters: 1,
                        },
                    );
                    None
                }
            };

            if let Some(mut rx) = maybe_rx {
                // Coalesced waiter: races OWN `cancel` against leader's completion (`CAN-08` safe!).
                let awaited = loop {
                    if let Some(res) = rx.borrow().clone() {
                        break Ok(res);
                    }
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {
                            self.decrement_in_flight_waiter(ckey);
                            return self.build_cancelled_result(
                                handle,
                                &validated.canonical_url,
                                DiscoveryStage::MetadataExtraction,
                                stages,
                                start,
                            );
                        }
                        changed = rx.changed() => {
                            if changed.is_err() {
                                break Err(());
                            }
                        }
                    }
                };
                self.decrement_in_flight_waiter(ckey);

                if let Ok(mut shared_res) = awaited {
                    // Rebind to THIS caller's handle & check staleness for THIS caller's session!
                    shared_res.request_id = handle.request_id.clone();
                    shared_res.generation_id = handle.generation_id;
                    shared_res.session_key = handle.session_key.clone();
                    shared_res.elapsed_ms = start.elapsed().as_millis() as u64;
                    if !self
                        .is_generation_current(handle.session_key.as_deref(), handle.generation_id)
                    {
                        shared_res.is_stale = true;
                        shared_res.status = DiscoveryStatus::Cancelled;
                        shared_res.error = Some(DiscoveryError::new(
                            DiscoveryErrorCode::UserCancellation,
                            "Discovery result superseded by a newer URL request",
                            DiscoveryStage::Ready,
                        ));
                    }
                    return shared_res;
                }
            }
        }

        // Leader executes extraction using a child token that cancels if leader cancels AND no other waiters exist.
        let leader_res = self
            .run_extraction_pipeline(
                handle,
                &validated,
                target_kind,
                &cache_key,
                &opts_hash,
                cache_status,
                &options,
                stages,
                start,
            )
            .await;

        if let Some(ref ckey) = coalescing_key {
            if let Ok(mut guard) = self.in_flight.lock() {
                if let Some(slot) = guard.remove(ckey) {
                    let _ = slot.tx.send(Some(leader_res.clone()));
                }
            }
        }

        leader_res
    }

    fn decrement_in_flight_waiter(&self, ckey: &str) {
        if let Ok(mut guard) = self.in_flight.lock() {
            if let Some(slot) = guard.get_mut(ckey) {
                slot.waiters = slot.waiters.saturating_sub(1);
                if slot.waiters == 0 {
                    slot.shared_cancel.cancel();
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_extraction_pipeline(
        &self,
        handle: &DiscoveryHandle,
        validated: &ValidatedDownloadInput,
        target_kind: MediaResourceKind,
        cache_key: &str,
        opts_hash: &str,
        initial_cache_status: DiscoveryCacheStatus,
        options: &DiscoveryOptions,
        mut stages: Vec<DiscoveryStage>,
        start: Instant,
    ) -> DiscoveryResult {
        let cancel = handle.cancellation.token();

        // Stage 4: EXTRACTOR_SELECTION
        stages.push(DiscoveryStage::ExtractorSelection);
        if cancel.is_cancelled() {
            return self.build_cancelled_result(
                handle,
                &validated.canonical_url,
                DiscoveryStage::ExtractorSelection,
                stages,
                start,
            );
        }

        // Stage 5: METADATA_EXTRACTION & Stage 6: RESULT_NORMALIZATION
        stages.push(DiscoveryStage::MetadataExtraction);
        let extracted = match target_kind {
            MediaResourceKind::DirectFile => {
                self.extract_direct_or_sniffed(validated, options, cancel)
                    .await
            }
            MediaResourceKind::HlsStream => {
                self.extract_hls_manifest(validated, options, cancel, 0)
                    .await
            }
            MediaResourceKind::DashStream => {
                self.extract_dash_manifest(validated, options, cancel).await
            }
            MediaResourceKind::Playlist => {
                self.extract_playlist_preview(validated, options, cancel)
                    .await
            }
            MediaResourceKind::DynamicMixRadio => {
                self.extract_mix_current_video(validated, options, cancel)
                    .await
            }
            MediaResourceKind::SingleVideo
            | MediaResourceKind::AudioResource
            | MediaResourceKind::LiveStream => {
                self.extract_single_media(validated, options, cancel).await
            }
            MediaResourceKind::Unsupported => Err(DiscoveryError::new(
                DiscoveryErrorCode::UnsupportedMediaType,
                "Unsupported media resource",
                DiscoveryStage::ExtractorSelection,
            )),
        };

        let meta = match extracted {
            Ok(m) => m,
            Err(err) => {
                if err.code == DiscoveryErrorCode::UserCancellation || cancel.is_cancelled() {
                    return self.build_cancelled_result(
                        handle,
                        &validated.canonical_url,
                        err.stage,
                        stages,
                        start,
                    );
                }
                return self.build_error_result(
                    handle,
                    validated.identity.clone(),
                    target_kind,
                    validated.recommended_action,
                    validated.ambiguity.clone(),
                    initial_cache_status,
                    err,
                    stages,
                    start,
                );
            }
        };

        stages.push(DiscoveryStage::ResultNormalization);

        if cancel.is_cancelled()
            || !self.is_generation_current(handle.session_key.as_deref(), handle.generation_id)
        {
            return self.build_cancelled_result(
                handle,
                &validated.canonical_url,
                DiscoveryStage::ResultNormalization,
                stages,
                start,
            );
        }

        // Stage 7: CACHE_STORE (respects TTL, live/mix non-cacheable, and auth_scope isolation).
        stages.push(DiscoveryStage::CacheStore);
        let mut final_cache_status = initial_cache_status;
        let ttl = cache_ttl_secs(meta.resource_kind, meta.live_status, &options.auth_scope);

        if options.allow_cache && ttl > 0 {
            if let Some(ref db) = self.cache_db {
                if let Ok(json_str) = serde_json::to_string(&meta) {
                    let record = CacheV3Record {
                        cache_key: cache_key.to_string(),
                        platform: meta
                            .source_platform
                            .clone()
                            .unwrap_or_else(|| "generic".to_string()),
                        video_id: meta
                            .media_id
                            .clone()
                            .unwrap_or_else(|| short_sha256_16(&validated.canonical_url)),
                        canonical_url: meta.canonical_url.clone(),
                        metadata_json: json_str,
                        created_at: Utc::now().timestamp(),
                        expires_at: Utc::now().timestamp() + ttl as i64,
                        last_accessed_at: Utc::now().timestamp(),
                        extractor_version: options
                            .expected_extractor_version
                            .clone()
                            .or_else(|| meta.extractor_version.clone()),
                        resource_kind: Some(meta.resource_kind.as_str().to_string()),
                        auth_scope: options.auth_scope.as_db_str(),
                        discovery_options_hash: Some(opts_hash.to_string()),
                    };
                    if let Ok(true) = db.set_format_cache_v3(record, ttl).await {
                        final_cache_status = DiscoveryCacheStatus::Stored;
                    }
                }
            }
        } else if ttl == 0 {
            final_cache_status = DiscoveryCacheStatus::NotCacheable;
        }

        stages.push(DiscoveryStage::Ready);
        self.finalize_ready_result(
            handle,
            validated,
            meta,
            final_cache_status,
            options.playlist_mode,
            stages,
            start,
        )
    }

    async fn extract_direct_or_sniffed(
        &self,
        validated: &ValidatedDownloadInput,
        options: &DiscoveryOptions,
        cancel: &CancellationToken,
    ) -> Result<DiscoveryMetadata, DiscoveryError> {
        let client = build_secure_http_client(options.policy).map_err(|e| {
            DiscoveryError::new(
                DiscoveryErrorCode::ToolExecutionFailure,
                e.to_string(),
                DiscoveryStage::MetadataExtraction,
            )
        })?;

        let probe = probe_direct_http_with_client(
            &client,
            &validated.source_url,
            options.policy,
            cancel,
            options.probe_timeout,
        )
        .await
        .map_err(map_bounded_http_error)?;

        if probe.sniffed_hls_manifest {
            let mut hls_input = validated.clone();
            hls_input.source_url = probe.resolved_url.clone();
            return self
                .extract_hls_manifest(&hls_input, options, cancel, 0)
                .await;
        }

        if probe.sniffed_dash_manifest {
            let mut dash_input = validated.clone();
            dash_input.source_url = probe.resolved_url.clone();
            return self
                .extract_dash_manifest(&dash_input, options, cancel)
                .await;
        }

        if probe.sniffed_html_webpage && !probe.filename_from_content_disposition {
            // Webpage URL — attempt extractor fallback if available; otherwise report unsupported.
            return self.extract_single_media(validated, options, cancel).await;
        }

        let is_audio = probe
            .content_type
            .as_deref()
            .map(|ct| ct.starts_with("audio/"))
            .unwrap_or(false);
        let is_video = probe
            .content_type
            .as_deref()
            .map(|ct| ct.starts_with("video/"))
            .unwrap_or(false);
        let container = infer_container_from_probe(&probe);
        let resource_kind = if is_audio {
            MediaResourceKind::AudioResource
        } else {
            MediaResourceKind::DirectFile
        };

        let fmt = NormalizedMediaFormat {
            format_id: format!("direct_{}", container),
            format_note: Some("Direct HTTP Resource".to_string()),
            has_video: is_video,
            has_audio: is_audio || is_video,
            width: None,
            height: None,
            resolution_label: if is_audio {
                "Audio".to_string()
            } else {
                "Direct".to_string()
            },
            fps: None,
            vcodec: None,
            acodec: None,
            bitrate_kbps: None,
            container,
            protocol: "https".to_string(),
            size: probe.size,
            audio_language: None,
            audio_group_id: None,
            available: probe.is_direct_download_plausible,
            unavailable_reason: None,
            tool_dependencies: Vec::new(),
            requires_mux: false,
            resolved_uri: Some(probe.resolved_url.clone()),
        };

        Ok(DiscoveryMetadata {
            title: Some(probe.filename.clone()),
            media_id: Some(short_sha256_16(&probe.resolved_url)),
            source_url: validated.source_url.clone(),
            canonical_url: probe.resolved_url.clone(),
            source_platform: Some("direct".to_string()),
            extractor_identity: Some("direct_http_probe".to_string()),
            creator_uploader: None,
            channel: None,
            thumbnail_url: None,
            duration_secs: None,
            resource_kind,
            live_status: LiveStatus::Vod,
            live_recording_available: Some(true),
            playlist_context: None,
            playlist_item_count: None,
            formats: vec![fmt],
            subtitles: Vec::new(),
            audio_languages: Vec::new(),
            estimated_size: probe.size,
            extracted_at: Utc::now(),
            extractor_version: Some("direct_probe_v2".to_string()),
            direct_probe: Some(probe),
        })
    }

    async fn extract_hls_manifest(
        &self,
        validated: &ValidatedDownloadInput,
        options: &DiscoveryOptions,
        cancel: &CancellationToken,
        depth: u8,
    ) -> Result<DiscoveryMetadata, DiscoveryError> {
        let max_depth = options
            .max_nested_manifest_depth
            .min(MAX_MANIFEST_NESTED_DEPTH);
        if depth > max_depth {
            return Err(DiscoveryError::new(
                DiscoveryErrorCode::MalformedManifest,
                format!(
                    "Nested HLS manifest depth {} exceeds maximum allowed {}",
                    depth, max_depth
                ),
                DiscoveryStage::MetadataExtraction,
            ));
        }

        let body = self
            .fetch_bounded_manifest_text(
                &validated.source_url,
                ResponseCategory::HlsManifest,
                options.policy,
                cancel,
                options.probe_timeout,
            )
            .await?;

        let mut inspection =
            inspect_hls_manifest(&body, &validated.source_url, options.policy, depth)
                .map_err(map_manifest_error)?;

        // If this is a Master playlist and nested depth allows, inspect the first variant media
        // playlist strictly once (depth + 1) to distinguish VOD vs Event vs Live honestly.
        if inspection.kind == HlsPlaylistKind::Master && depth < max_depth {
            if let Some(first_variant_uri) = inspection.nested_playlist_uris.first().cloned() {
                if let Ok(nested_body) = self
                    .fetch_bounded_manifest_text(
                        &first_variant_uri,
                        ResponseCategory::HlsManifest,
                        options.policy,
                        cancel,
                        options.probe_timeout,
                    )
                    .await
                {
                    match inspect_hls_manifest(
                        &nested_body,
                        &first_variant_uri,
                        options.policy,
                        depth + 1,
                    ) {
                        Ok(nested) => {
                            if nested.kind == HlsPlaylistKind::Master {
                                // Master pointing to another Master: enforce depth guard!
                                if depth + 1 >= max_depth {
                                    return Err(DiscoveryError::new(
                                        DiscoveryErrorCode::MalformedManifest,
                                        "Excessive nested HLS master playlists rejected",
                                        DiscoveryStage::MetadataExtraction,
                                    ));
                                }
                            } else {
                                inspection.live_status = nested.live_status;
                                inspection.resume_capability = nested.resume_capability;
                                inspection.total_duration_secs = nested.total_duration_secs;
                            }
                        }
                        Err(ManifestInspectError::UnsafeExternalUri(msg)) => {
                            return Err(DiscoveryError::new(
                                DiscoveryErrorCode::SsrfPolicyRejection,
                                msg,
                                DiscoveryStage::MetadataExtraction,
                            ));
                        }
                        Err(ManifestInspectError::DrmProtected(msg)) => {
                            return Err(DiscoveryError::new(
                                DiscoveryErrorCode::UnsupportedMediaType,
                                msg,
                                DiscoveryStage::MetadataExtraction,
                            ));
                        }
                        Err(_) => {}
                    }
                }
            }
        }

        let audio_languages: Vec<String> = inspection
            .formats
            .iter()
            .filter_map(|f| f.audio_language.clone())
            .collect();

        let resource_kind = if inspection.live_status == LiveStatus::LiveNow {
            MediaResourceKind::LiveStream
        } else {
            MediaResourceKind::HlsStream
        };

        Ok(DiscoveryMetadata {
            title: Some(infer_title_from_url(&validated.source_url, "HLS Stream")),
            media_id: Some(short_sha256_16(&validated.canonical_url)),
            source_url: validated.source_url.clone(),
            canonical_url: validated.canonical_url.clone(),
            source_platform: Some("hls".to_string()),
            extractor_identity: Some("hls_manifest_v2".to_string()),
            creator_uploader: None,
            channel: None,
            thumbnail_url: None,
            duration_secs: inspection.total_duration_secs,
            resource_kind,
            live_status: inspection.live_status,
            live_recording_available: if inspection.live_status == LiveStatus::Vod {
                Some(true)
            } else {
                None
            },
            playlist_context: None,
            playlist_item_count: None,
            formats: inspection.formats,
            subtitles: inspection.subtitles,
            audio_languages,
            estimated_size: ResourceSize::Unknown,
            extracted_at: Utc::now(),
            extractor_version: Some("hls_parser_v2".to_string()),
            direct_probe: None,
        })
    }

    async fn extract_dash_manifest(
        &self,
        validated: &ValidatedDownloadInput,
        options: &DiscoveryOptions,
        cancel: &CancellationToken,
    ) -> Result<DiscoveryMetadata, DiscoveryError> {
        let body = self
            .fetch_bounded_manifest_text(
                &validated.source_url,
                ResponseCategory::DashManifest,
                options.policy,
                cancel,
                options.probe_timeout,
            )
            .await?;

        let inspection = inspect_dash_manifest(&body, &validated.source_url, options.policy)
            .map_err(map_manifest_error)?;

        let audio_languages: Vec<String> = inspection
            .formats
            .iter()
            .filter_map(|f| f.audio_language.clone())
            .collect();

        let resource_kind = if inspection.live_status == LiveStatus::LiveNow {
            MediaResourceKind::LiveStream
        } else {
            MediaResourceKind::DashStream
        };

        Ok(DiscoveryMetadata {
            title: Some(infer_title_from_url(&validated.source_url, "DASH Stream")),
            media_id: Some(short_sha256_16(&validated.canonical_url)),
            source_url: validated.source_url.clone(),
            canonical_url: validated.canonical_url.clone(),
            source_platform: Some("dash".to_string()),
            extractor_identity: Some("dash_manifest_v2".to_string()),
            creator_uploader: None,
            channel: None,
            thumbnail_url: None,
            duration_secs: inspection.duration_secs,
            resource_kind,
            live_status: inspection.live_status,
            live_recording_available: if inspection.live_status == LiveStatus::Vod {
                Some(true)
            } else {
                None
            },
            playlist_context: None,
            playlist_item_count: None,
            formats: inspection.formats,
            subtitles: inspection.subtitles,
            audio_languages,
            estimated_size: ResourceSize::Unknown,
            extracted_at: Utc::now(),
            extractor_version: Some("dash_parser_v2".to_string()),
            direct_probe: None,
        })
    }

    async fn fetch_bounded_manifest_text(
        &self,
        url: &str,
        category: ResponseCategory,
        policy: UrlSecurityPolicy,
        cancel: &CancellationToken,
        timeout: Duration,
    ) -> Result<String, DiscoveryError> {
        let validated = validate_url_with_policy(url, policy).await.map_err(|e| {
            DiscoveryError::new(
                DiscoveryErrorCode::SsrfPolicyRejection,
                e.to_string(),
                DiscoveryStage::MetadataExtraction,
            )
        })?;

        let client = build_secure_http_client(policy).map_err(|e| {
            DiscoveryError::new(
                DiscoveryErrorCode::ToolExecutionFailure,
                e.to_string(),
                DiscoveryStage::MetadataExtraction,
            )
        })?;

        let start = Instant::now();
        let deadline = tokio::time::Instant::now() + timeout;
        let send_fut = client
            .get(validated.url.as_str())
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .send();

        let resp = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                return Err(DiscoveryError::new(
                    DiscoveryErrorCode::UserCancellation,
                    "Manifest fetch cancelled",
                    DiscoveryStage::MetadataExtraction,
                ));
            }
            _ = tokio::time::sleep_until(deadline) => {
                return Err(DiscoveryError::new(
                    DiscoveryErrorCode::NetworkTimeout,
                    format!("Manifest fetch timed out after {} ms", start.elapsed().as_millis()),
                    DiscoveryStage::MetadataExtraction,
                ));
            }
            res = send_fut => res.map_err(|e| map_reqwest_err(e, start))?,
        };

        if !resp.status().is_success() {
            return Err(DiscoveryError::new(
                DiscoveryErrorCode::VideoUnavailable,
                format!("Manifest endpoint returned HTTP {}", resp.status().as_u16()),
                DiscoveryStage::MetadataExtraction,
            ));
        }

        let remaining = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .unwrap_or_else(|| Duration::from_millis(1));
        read_bounded_response_text(resp, category, cancel, remaining)
            .await
            .map_err(map_bounded_http_error)
    }

    async fn extract_single_media(
        &self,
        validated: &ValidatedDownloadInput,
        options: &DiscoveryOptions,
        cancel: &CancellationToken,
    ) -> Result<DiscoveryMetadata, DiscoveryError> {
        let target_url = validated
            .youtube
            .as_ref()
            .and_then(|y| y.single_video_canonical_url.as_deref())
            .unwrap_or(&validated.source_url);

        let json = self
            .extractor
            .extract_single_json(target_url, cancel, options.timeout)
            .await?;
        let ext_ver = options
            .expected_extractor_version
            .clone()
            .or_else(|| {
                json.get("_version")
                    .and_then(|v| v.get("version"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
            })
            .or(self.extractor.extractor_version(cancel).await);

        normalize_ytdlp_single_json(&json, validated, ext_ver, options.policy, false)
    }

    async fn extract_mix_current_video(
        &self,
        validated: &ValidatedDownloadInput,
        options: &DiscoveryOptions,
        cancel: &CancellationToken,
    ) -> Result<DiscoveryMetadata, DiscoveryError> {
        // NEVER invoke `extract_playlist_json` for a Dynamic Mix/Radio (`YT-06`, `YT-07`).
        let video_url = validated
            .youtube
            .as_ref()
            .and_then(|y| y.single_video_canonical_url.as_deref())
            .ok_or_else(|| {
                DiscoveryError::new(
                    DiscoveryErrorCode::UnsupportedMediaType,
                    "Dynamic Mix/Radio URL has no current video ID",
                    DiscoveryStage::MetadataExtraction,
                )
            })?;

        let json = self
            .extractor
            .extract_single_json(video_url, cancel, options.timeout)
            .await?;
        let ext_ver = options
            .expected_extractor_version
            .clone()
            .or(self.extractor.extractor_version(cancel).await);

        normalize_ytdlp_single_json(&json, validated, ext_ver, options.policy, true)
    }

    async fn extract_playlist_preview(
        &self,
        validated: &ValidatedDownloadInput,
        options: &DiscoveryOptions,
        cancel: &CancellationToken,
    ) -> Result<DiscoveryMetadata, DiscoveryError> {
        let pl_url = validated
            .youtube
            .as_ref()
            .and_then(|y| y.playlist_canonical_url.as_deref())
            .unwrap_or(&validated.canonical_url);

        let effective_limit = options
            .max_playlist_items
            .clamp(1, MAX_PLAYLIST_DISCOVERY_ITEMS);

        let json = self
            .extractor
            .extract_playlist_json(pl_url, effective_limit, cancel, options.timeout)
            .await?;
        let ext_ver = options
            .expected_extractor_version
            .clone()
            .or(self.extractor.extractor_version(cancel).await);

        let entries = json
            .get("entries")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let reported_count = json
            .get("playlist_count")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .or(Some(entries.len()));

        let mut items = Vec::with_capacity(entries.len().min(effective_limit));
        for (idx, entry) in entries.iter().take(effective_limit).enumerate() {
            let id = entry
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let title = entry
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Untitled")
                .to_string();
            let item_url = entry
                .get("url")
                .and_then(|v| v.as_str())
                .or_else(|| entry.get("webpage_url").and_then(|v| v.as_str()))
                .map(|u| {
                    if u.starts_with("http://") || u.starts_with("https://") {
                        u.to_string()
                    } else if !id.is_empty() {
                        format!("https://www.youtube.com/watch?v={}", id)
                    } else {
                        u.to_string()
                    }
                })
                .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={}", id));

            let avail = entry
                .get("availability")
                .and_then(|v| v.as_str())
                .map(|a| {
                    !a.eq_ignore_ascii_case("private") && !a.eq_ignore_ascii_case("unavailable")
                })
                .unwrap_or_else(|| {
                    !title.eq_ignore_ascii_case("[Deleted video]")
                        && !title.eq_ignore_ascii_case("[Private video]")
                });

            items.push(PlaylistPreviewItem {
                index: idx + 1,
                id,
                title,
                url: item_url,
                duration_secs: entry.get("duration").and_then(|v| v.as_f64()),
                uploader: entry
                    .get("uploader")
                    .or_else(|| entry.get("channel"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                thumbnail_url: sanitize_thumbnail_url(
                    entry.get("thumbnail").and_then(|v| v.as_str()),
                    options.policy,
                ),
                available: avail,
            });
        }

        let truncated = reported_count
            .map(|c| c > items.len())
            .unwrap_or(entries.len() > items.len());

        let pl_title = json
            .get("title")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let pl_id = json
            .get("id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .or_else(|| {
                validated
                    .youtube
                    .as_ref()
                    .and_then(|y| y.playlist_id.clone())
            });

        let pl_ctx = PlaylistContextMetadata {
            playlist_id: pl_id.clone(),
            playlist_title: pl_title.clone(),
            is_dynamic_mix_radio: false,
            reported_item_count: reported_count,
            returned_item_count: items.len(),
            max_items_limit: effective_limit,
            truncated,
            recommended_action: RecommendedInputAction::InspectPlaylist,
            items,
        };

        Ok(DiscoveryMetadata {
            title: pl_title,
            media_id: pl_id,
            source_url: validated.source_url.clone(),
            canonical_url: pl_url.to_string(),
            source_platform: validated.identity.platform.clone(),
            extractor_identity: json
                .get("extractor")
                .and_then(|v| v.as_str())
                .map(ToString::to_string)
                .or_else(|| Some(self.extractor.extractor_name().to_string())),
            creator_uploader: json
                .get("uploader")
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
            channel: json
                .get("channel")
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
            thumbnail_url: sanitize_thumbnail_url(
                json.get("thumbnail").and_then(|v| v.as_str()),
                options.policy,
            ),
            duration_secs: None,
            resource_kind: MediaResourceKind::Playlist,
            live_status: LiveStatus::Vod,
            live_recording_available: None,
            playlist_item_count: reported_count,
            playlist_context: Some(pl_ctx),
            formats: Vec::new(),
            subtitles: Vec::new(),
            audio_languages: Vec::new(),
            estimated_size: ResourceSize::Unknown,
            extracted_at: Utc::now(),
            extractor_version: ext_ver,
            direct_probe: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_ready_result(
        &self,
        handle: &DiscoveryHandle,
        validated: &ValidatedDownloadInput,
        meta: DiscoveryMetadata,
        cache_status: DiscoveryCacheStatus,
        playlist_mode: PlaylistSelectionMode,
        stages: Vec<DiscoveryStage>,
        start: Instant,
    ) -> DiscoveryResult {
        let is_stale =
            !self.is_generation_current(handle.session_key.as_deref(), handle.generation_id);
        if is_stale {
            return DiscoveryResult {
                request_id: handle.request_id.clone(),
                generation_id: handle.generation_id,
                session_key: handle.session_key.clone(),
                is_stale: true,
                status: DiscoveryStatus::Cancelled,
                source: validated.identity.clone(),
                resource_kind: meta.resource_kind,
                recommended_action: validated.recommended_action,
                ambiguity: validated.ambiguity.clone(),
                metadata: None,
                formats: Vec::new(),
                playlist_context: None,
                live_status: meta.live_status,
                cache_status,
                capabilities: DiscoveryCapabilities::default(),
                error: Some(DiscoveryError::new(
                    DiscoveryErrorCode::UserCancellation,
                    "Discovery result superseded by a newer URL request",
                    DiscoveryStage::Ready,
                )),
                stages_completed: stages,
                elapsed_ms: start.elapsed().as_millis() as u64,
            };
        }

        let requires_disambiguation =
            matches!(validated.ambiguity, InputAmbiguity::VideoAndPlaylist { .. })
                && playlist_mode == PlaylistSelectionMode::AutoSafe;

        let resume_capability = if let Some(ref probe) = meta.direct_probe {
            probe.resume_capability
        } else {
            meta.live_status.resume_capability(
                true,
                meta.live_recording_available.unwrap_or(false),
                false,
            )
        };

        let mut req_tools = Vec::new();
        for f in &meta.formats {
            for t in &f.tool_dependencies {
                if !req_tools.contains(t) {
                    req_tools.push(*t);
                }
            }
        }
        let drm_protected = !meta.formats.is_empty()
            && meta.formats.iter().all(|f| {
                !f.available
                    && f.unavailable_reason
                        .as_deref()
                        .map(|r| r.to_ascii_lowercase().contains("drm"))
                        .unwrap_or(false)
            });

        let capabilities = DiscoveryCapabilities {
            resume_capability,
            supports_format_selection: !meta.formats.is_empty(),
            requires_external_tools: req_tools,
            can_download_directly: !drm_protected
                && !matches!(
                    meta.resource_kind,
                    MediaResourceKind::Playlist | MediaResourceKind::Unsupported
                )
                && meta.live_status != LiveStatus::Upcoming,
            can_download_current_video_only: meta.resource_kind
                == MediaResourceKind::DynamicMixRadio
                || requires_disambiguation,
            requires_user_disambiguation: requires_disambiguation,
            drm_protected,
        };

        let status = if requires_disambiguation {
            DiscoveryStatus::RequiresDisambiguation
        } else {
            DiscoveryStatus::Ready
        };

        let formats = meta.formats.clone();
        let playlist_context = meta.playlist_context.clone();
        let live_status = meta.live_status;
        let resource_kind = meta.resource_kind;

        DiscoveryResult {
            request_id: handle.request_id.clone(),
            generation_id: handle.generation_id,
            session_key: handle.session_key.clone(),
            is_stale: false,
            status,
            source: validated.identity.clone(),
            resource_kind,
            recommended_action: validated.recommended_action,
            ambiguity: validated.ambiguity.clone(),
            metadata: Some(meta),
            formats,
            playlist_context,
            live_status,
            cache_status,
            capabilities,
            error: None,
            stages_completed: stages,
            elapsed_ms: start.elapsed().as_millis() as u64,
        }
    }

    fn build_cancelled_result(
        &self,
        handle: &DiscoveryHandle,
        url_for_id: &str,
        stage: DiscoveryStage,
        stages: Vec<DiscoveryStage>,
        start: Instant,
    ) -> DiscoveryResult {
        let is_stale =
            !self.is_generation_current(handle.session_key.as_deref(), handle.generation_id);
        let safe_url = redact_sensitive_text(url_for_id);
        DiscoveryResult {
            request_id: handle.request_id.clone(),
            generation_id: handle.generation_id,
            session_key: handle.session_key.clone(),
            is_stale,
            status: DiscoveryStatus::Cancelled,
            source: SourceIdentity {
                source_url: safe_url.clone(),
                canonical_url: safe_url,
                platform: None,
                external_id: None,
            },
            resource_kind: MediaResourceKind::Unsupported,
            recommended_action: RecommendedInputAction::Unsupported,
            ambiguity: InputAmbiguity::None,
            metadata: None,
            formats: Vec::new(),
            playlist_context: None,
            live_status: LiveStatus::Unknown,
            cache_status: DiscoveryCacheStatus::Bypassed,
            capabilities: DiscoveryCapabilities::default(),
            error: Some(DiscoveryError::new(
                DiscoveryErrorCode::UserCancellation,
                if is_stale {
                    "Discovery request superseded by a newer input"
                } else {
                    "Discovery request was cancelled"
                },
                stage,
            )),
            stages_completed: stages,
            elapsed_ms: start.elapsed().as_millis() as u64,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_error_result(
        &self,
        handle: &DiscoveryHandle,
        source: SourceIdentity,
        resource_kind: MediaResourceKind,
        recommended_action: RecommendedInputAction,
        ambiguity: InputAmbiguity,
        cache_status: DiscoveryCacheStatus,
        error: DiscoveryError,
        stages: Vec<DiscoveryStage>,
        start: Instant,
    ) -> DiscoveryResult {
        DiscoveryResult {
            request_id: handle.request_id.clone(),
            generation_id: handle.generation_id,
            session_key: handle.session_key.clone(),
            is_stale: !self
                .is_generation_current(handle.session_key.as_deref(), handle.generation_id),
            status: DiscoveryStatus::Failed,
            source,
            resource_kind,
            recommended_action,
            ambiguity,
            metadata: None,
            formats: Vec::new(),
            playlist_context: None,
            live_status: LiveStatus::Unknown,
            cache_status,
            capabilities: DiscoveryCapabilities::default(),
            error: Some(error),
            stages_completed: stages,
            elapsed_ms: start.elapsed().as_millis() as u64,
        }
    }
}

/// Normalizes a `yt-dlp --dump-single-json` object into the typed Gate 38.2 `DiscoveryMetadata`.
/// Never fabricates missing fields, never sets unknown sizes to `Exact(0)`, preserves exact
/// extractor `format_id`s, and classifies live status strictly from extractor evidence.
pub fn normalize_ytdlp_single_json(
    json: &serde_json::Value,
    validated: &ValidatedDownloadInput,
    extractor_version: Option<String>,
    policy: UrlSecurityPolicy,
    is_dynamic_mix_radio: bool,
) -> Result<DiscoveryMetadata, DiscoveryError> {
    let live: LiveClassification = classify_ytdlp_live_status(json);

    let raw_formats = json
        .get("formats")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut formats = Vec::with_capacity(raw_formats.len());
    let mut audio_languages: Vec<String> = Vec::new();
    let mut any_video = false;
    let mut any_audio = false;

    for rf in &raw_formats {
        let Some(format_id) = rf
            .get("format_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        let vcodec = rf
            .get("vcodec")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && *s != "none")
            .map(ToString::to_string);
        let acodec = rf
            .get("acodec")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && *s != "none")
            .map(ToString::to_string);

        let width = rf.get("width").and_then(|v| v.as_u64()).map(|v| v as u32);
        let height = rf.get("height").and_then(|v| v.as_u64()).map(|v| v as u32);
        let has_video = vcodec.is_some() || height.is_some();
        let has_audio = acodec.is_some()
            || rf.get("abr").and_then(|v| v.as_f64()).unwrap_or(0.0) > 0.0
            || rf
                .get("audio_channels")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                > 0;

        if !has_video && !has_audio {
            continue;
        }
        any_video |= has_video;
        any_audio |= has_audio;

        let container = rf
            .get("ext")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("mp4")
            .to_ascii_lowercase();
        let protocol = rf
            .get("protocol")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("https")
            .to_ascii_lowercase();

        // Honest size representation (NEVER Exact(0) when absent!).
        let size = if let Some(exact) = rf
            .get("filesize")
            .and_then(|v| v.as_u64())
            .filter(|&n| n > 0)
        {
            ResourceSize::Exact(exact)
        } else if let Some(approx) = rf
            .get("filesize_approx")
            .and_then(|v| v.as_u64())
            .filter(|&n| n > 0)
        {
            ResourceSize::Estimated(approx)
        } else {
            ResourceSize::Unknown
        };

        let lang = rf
            .get("language")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if let Some(ref l) = lang {
            if !audio_languages.contains(l) {
                audio_languages.push(l.clone());
            }
        }

        let res_label = if has_video {
            height
                .map(|h| format!("{}p", h))
                .or_else(|| {
                    rf.get("format_note")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string)
                })
                .unwrap_or_else(|| format_id.to_string())
        } else {
            rf.get("abr")
                .and_then(|v| v.as_f64())
                .map(|abr| format!("Audio {}kbps", abr.round() as u32))
                .unwrap_or_else(|| "Audio".to_string())
        };

        let requires_mux = has_video && !has_audio;
        let mut tool_deps = vec![ExternalToolRequirement::YtDlp];
        if requires_mux || protocol.contains("m3u8") || protocol.contains("dash") {
            tool_deps.push(ExternalToolRequirement::Ffmpeg);
        }

        let drm_flag = rf.get("has_drm").and_then(|v| v.as_bool()).unwrap_or(false);

        formats.push(NormalizedMediaFormat {
            // Preserve exact extractor format_id verbatim (Phase 5 rule!).
            format_id: format_id.to_string(),
            format_note: rf
                .get("format_note")
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
            has_video,
            has_audio,
            width,
            height,
            resolution_label: res_label,
            fps: rf.get("fps").and_then(|v| v.as_f64()),
            vcodec,
            acodec,
            bitrate_kbps: rf
                .get("tbr")
                .or_else(|| rf.get("vbr"))
                .or_else(|| rf.get("abr"))
                .and_then(|v| v.as_f64()),
            container,
            protocol,
            size,
            audio_language: lang,
            audio_group_id: None,
            available: !drm_flag,
            unavailable_reason: if drm_flag {
                Some("DRM-protected format".to_string())
            } else {
                None
            },
            tool_dependencies: tool_deps,
            requires_mux,
            // Never cache or expose signed raw stream URLs in normalized cacheable metadata.
            resolved_uri: None,
        });
    }

    // Parse manual subtitles & automatic captions.
    let mut subtitles = Vec::new();
    collect_ytdlp_subtitles(json.get("subtitles"), false, &mut subtitles);
    collect_ytdlp_subtitles(json.get("automatic_captions"), true, &mut subtitles);

    let resource_kind = if is_dynamic_mix_radio {
        MediaResourceKind::DynamicMixRadio
    } else if matches!(live.status, LiveStatus::LiveNow | LiveStatus::Upcoming) {
        MediaResourceKind::LiveStream
    } else if !any_video && any_audio {
        MediaResourceKind::AudioResource
    } else {
        MediaResourceKind::SingleVideo
    };

    let estimated_size = formats
        .iter()
        .filter_map(|f| match f.size {
            ResourceSize::Exact(b) => Some((2u8, ResourceSize::Exact(b))),
            ResourceSize::Estimated(b) => Some((1u8, ResourceSize::Estimated(b))),
            ResourceSize::Unknown => None,
        })
        .max_by_key(|(prio, sz)| (*prio, sz.bytes().unwrap_or(0)))
        .map(|(_, sz)| sz)
        .unwrap_or(ResourceSize::Unknown);

    let playlist_context = if is_dynamic_mix_radio {
        Some(PlaylistContextMetadata {
            playlist_id: validated
                .youtube
                .as_ref()
                .and_then(|y| y.playlist_id.clone()),
            playlist_title: None,
            is_dynamic_mix_radio: true,
            reported_item_count: None,
            returned_item_count: 0,
            max_items_limit: 0,
            truncated: true,
            recommended_action: RecommendedInputAction::DownloadCurrentVideo,
            items: Vec::new(),
        })
    } else {
        None
    };

    let canonical_url = validated
        .youtube
        .as_ref()
        .and_then(|y| y.single_video_canonical_url.clone())
        .unwrap_or_else(|| validated.canonical_url.clone());

    Ok(DiscoveryMetadata {
        title: json
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        media_id: json
            .get("id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .or_else(|| validated.identity.external_id.clone()),
        source_url: validated.source_url.clone(),
        canonical_url,
        source_platform: validated.identity.platform.clone().or_else(|| {
            json.get("extractor_key")
                .and_then(|v| v.as_str())
                .map(|s| s.to_ascii_lowercase())
        }),
        extractor_identity: json
            .get("extractor")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        creator_uploader: json
            .get("uploader")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        channel: json
            .get("channel")
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        thumbnail_url: sanitize_thumbnail_url(
            json.get("thumbnail").and_then(|v| v.as_str()),
            policy,
        ),
        duration_secs: json.get("duration").and_then(|v| v.as_f64()),
        resource_kind,
        live_status: live.status,
        live_recording_available: live.recording_available,
        playlist_context,
        playlist_item_count: None,
        formats,
        subtitles,
        audio_languages,
        estimated_size,
        extracted_at: Utc::now(),
        extractor_version,
        direct_probe: None,
    })
}

fn collect_ytdlp_subtitles(
    val: Option<&serde_json::Value>,
    is_auto: bool,
    out: &mut Vec<SubtitleTrackInfo>,
) {
    let Some(map) = val.and_then(|v| v.as_object()) else {
        return;
    };
    for (lang, tracks) in map {
        let first_track = tracks.as_array().and_then(|arr| arr.first());
        let name = first_track
            .and_then(|t| t.get("name"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let fmt = first_track
            .and_then(|t| t.get("ext"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        out.push(SubtitleTrackInfo {
            language: lang.clone(),
            name,
            format: fmt,
            is_auto_generated: is_auto,
            is_default: false,
            uri: None,
        });
    }
}

fn sanitize_thumbnail_url(raw: Option<&str>, policy: UrlSecurityPolicy) -> Option<String> {
    let url_str = raw?.trim();
    let parsed = validate_http_url_strict(url_str).ok()?;
    let host = parsed.host_str()?;
    if !policy.is_hostname_allowed(host) {
        return None;
    }
    if let Ok(ip) = crate::v2::security::normalize_hostname(host).parse::<std::net::IpAddr>() {
        if !policy.is_ip_allowed(&ip) {
            return None;
        }
    }
    Some(parsed.to_string())
}

fn determine_target_kind(
    validated: &ValidatedDownloadInput,
    mode: PlaylistSelectionMode,
) -> MediaResourceKind {
    match validated.preliminary_kind {
        SourceKind::DynamicMixRadio => MediaResourceKind::DynamicMixRadio,
        SourceKind::Playlist => MediaResourceKind::Playlist,
        SourceKind::SingleMedia => {
            if matches!(validated.ambiguity, InputAmbiguity::VideoAndPlaylist { .. })
                && mode == PlaylistSelectionMode::ExplicitPlaylistPreview
            {
                MediaResourceKind::Playlist
            } else {
                MediaResourceKind::SingleVideo
            }
        }
        SourceKind::DirectHttp => MediaResourceKind::DirectFile,
        SourceKind::Hls => MediaResourceKind::HlsStream,
        SourceKind::Dash => MediaResourceKind::DashStream,
        SourceKind::LiveStream => MediaResourceKind::LiveStream,
        SourceKind::Torrent | SourceKind::Unsupported => MediaResourceKind::Unsupported,
    }
}

fn map_input_validation_error(err: &InputValidationError) -> DiscoveryError {
    let code = match err {
        InputValidationError::EmptyInput
        | InputValidationError::InvalidUrlSyntax(_)
        | InputValidationError::InvalidYoutubeVideoId(_)
        | InputValidationError::UnsupportedYoutubeList(_)
        | InputValidationError::EmbeddedCredentialsNotAllowed
        | InputValidationError::ArgumentOrShellInjection(_) => DiscoveryErrorCode::InvalidUrl,
        InputValidationError::UnsupportedProtocol { .. } => DiscoveryErrorCode::UnsupportedProtocol,
        InputValidationError::UnsafeLocalOrPrivateTarget(_) => {
            DiscoveryErrorCode::SsrfPolicyRejection
        }
    };
    DiscoveryError::new(code, err.to_string(), DiscoveryStage::InputValidation)
}

fn map_bounded_http_error(err: BoundedHttpError) -> DiscoveryError {
    let code = match &err {
        BoundedHttpError::ResponseTooLarge { .. }
        | BoundedHttpError::DecompressionLimitExceeded { .. } => {
            DiscoveryErrorCode::ManifestOversized
        }
        BoundedHttpError::UnsupportedContentEncoding(_)
        | BoundedHttpError::UnexpectedBinaryContentType(_) => {
            DiscoveryErrorCode::UnsupportedMediaType
        }
        BoundedHttpError::InvalidUtf8(_) | BoundedHttpError::MalformedCompressedBody(_) => {
            DiscoveryErrorCode::MalformedManifest
        }
        BoundedHttpError::Timeout { .. } => DiscoveryErrorCode::NetworkTimeout,
        BoundedHttpError::Cancelled => DiscoveryErrorCode::UserCancellation,
        BoundedHttpError::MidStreamDisconnect(_) | BoundedHttpError::NetworkError(_) => {
            let lower = err.to_string().to_ascii_lowercase();
            if lower.contains("dns") {
                DiscoveryErrorCode::DnsFailure
            } else {
                DiscoveryErrorCode::NetworkTimeout
            }
        }
        BoundedHttpError::HttpStatus(401) => DiscoveryErrorCode::AuthenticationRequired,
        BoundedHttpError::HttpStatus(403) => DiscoveryErrorCode::PrivateContent,
        BoundedHttpError::HttpStatus(_) => DiscoveryErrorCode::VideoUnavailable,
        BoundedHttpError::SsrfOrRedirectBlocked(msg) => {
            if msg.to_ascii_lowercase().contains("redirect") {
                DiscoveryErrorCode::RedirectBlocked
            } else {
                DiscoveryErrorCode::SsrfPolicyRejection
            }
        }
    };
    DiscoveryError::new(code, err.to_string(), DiscoveryStage::MetadataExtraction)
}

fn map_manifest_error(err: ManifestInspectError) -> DiscoveryError {
    let code = match err {
        ManifestInspectError::Malformed(_)
        | ManifestInspectError::LimitExceeded(_)
        | ManifestInspectError::NestedDepthExceeded { .. }
        | ManifestInspectError::XmlEntityAttackRejected => DiscoveryErrorCode::MalformedManifest,
        ManifestInspectError::UnsafeExternalUri(_) => DiscoveryErrorCode::SsrfPolicyRejection,
        ManifestInspectError::DrmProtected(_) => DiscoveryErrorCode::UnsupportedMediaType,
    };
    DiscoveryError::new(code, err.to_string(), DiscoveryStage::MetadataExtraction)
}

fn map_reqwest_err(err: reqwest::Error, start: Instant) -> DiscoveryError {
    let msg = redact_sensitive_text(&err.to_string());
    let lower = msg.to_ascii_lowercase();
    let code = if err.is_timeout() {
        DiscoveryErrorCode::NetworkTimeout
    } else if lower.contains("redirect") {
        DiscoveryErrorCode::RedirectBlocked
    } else if lower.contains("ssrf") || lower.contains("restricted") {
        DiscoveryErrorCode::SsrfPolicyRejection
    } else if lower.contains("dns") {
        DiscoveryErrorCode::DnsFailure
    } else {
        DiscoveryErrorCode::NetworkTimeout
    };
    DiscoveryError::new(
        code,
        format!("{} ({} ms)", msg, start.elapsed().as_millis()),
        DiscoveryStage::MetadataExtraction,
    )
}

fn infer_container_from_probe(probe: &DirectProbeMetadata) -> String {
    if let Some(ext) = probe.filename.rsplit('.').next() {
        let lower = ext.to_ascii_lowercase();
        if !lower.is_empty() && lower.len() <= 8 && lower.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return lower;
        }
    }
    match probe.content_type.as_deref() {
        Some("video/mp4") => "mp4".to_string(),
        Some("video/webm") => "webm".to_string(),
        Some("audio/mpeg") => "mp3".to_string(),
        Some("audio/mp4") => "m4a".to_string(),
        Some("application/pdf") => "pdf".to_string(),
        Some("application/zip") => "zip".to_string(),
        _ => "bin".to_string(),
    }
}

fn infer_title_from_url(url_str: &str, fallback: &str) -> String {
    if let Ok(u) = url::Url::parse(url_str) {
        if let Some(mut segs) = u.path_segments() {
            if let Some(last) = segs.rfind(|s| !s.is_empty()) {
                return crate::engine::probe::sanitize_filename(last);
            }
        }
    }
    fallback.to_string()
}

fn short_sha256_16(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())[..16].to_string()
}
