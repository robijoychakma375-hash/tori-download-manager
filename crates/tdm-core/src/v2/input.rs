use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::resolver::cache::normalize_cache_key;
use crate::v2::error::V2Error;
use crate::v2::format::OutputContainer;
use crate::v2::security::{
    normalize_hostname, redact_url_for_log, validate_http_url_strict, UrlSecurityPolicy,
};
use crate::v2::source::{SourceIdentity, SourceKind, UserIntent};
use crate::v2::task::DownloadTaskV2;

/// Explicitly rejected dangerous or unsupported URI schemes at input validation time.
pub const REJECTED_INPUT_SCHEMES: &[&str] = &[
    "javascript",
    "file",
    "data",
    "vbscript",
    "about",
    "blob",
    "chrome",
    "edge",
    "moz-extension",
    "chrome-extension",
    "ftp",
    "ftps",
    "sftp",
    "ssh",
    "smb",
    "ldap",
    "gopher",
];

const DIRECT_FILE_EXTENSIONS: &[&str] = &[
    ".zip", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".7z", ".rar", ".iso", ".img", ".exe", ".msi",
    ".dmg", ".pkg", ".deb", ".rpm", ".apk", ".pdf", ".bin", ".mp4", ".m4v", ".mkv", ".webm",
    ".mov", ".avi", ".mp3", ".m4a", ".aac", ".ogg", ".opus", ".flac", ".wav", ".png", ".jpg",
    ".jpeg", ".webp", ".gif", ".csv", ".parquet", ".wasm",
];

/// Classification of a YouTube `list=` parameter (Gate 38.2 Phase 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YoutubeListKind {
    /// Finite user/channel/album playlist (`PL*`, `OLAK*`, `UU*`, `FL*`, etc.).
    StandardPlaylist,
    /// Dynamic endless auto-generated Mix/Radio (`RD*`, `RDAMVM*`, `RDMM*`, `UL*`, `start_radio=1`).
    DynamicMixRadio,
    /// Authenticated personal list (`WL` Watch Later, `LL` Liked Videos) that requires user session.
    PrivateUserList,
    /// Unrecognized `list=` parameter format (never auto-expanded).
    UnknownList,
}

/// Typed action hint surfaced to discovery callers and future Gate 38.4 Add Download UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RecommendedInputAction {
    /// Download or inspect the single resource directly.
    DownloadDirectly,
    /// Dynamic Mix/Radio detected with an active video: recommend downloading ONLY the current video.
    DownloadCurrentVideo,
    /// Input carries both a valid video ID and a finite playlist ID: require explicit user choice.
    PromptVideoOrPlaylist,
    /// Pure finite playlist URL: perform bounded playlist preview inspection.
    InspectPlaylist,
    /// Input cannot be downloaded without further context or is unsupported.
    Unsupported,
}

/// Structured YouTube URL context parsed strictly locally without network or extractor calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YoutubeUrlContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_kind: Option<YoutubeListKind>,
    pub is_shorts: bool,
    /// True only when URL path uses `/live/...`. Does NOT prove the stream is currently `LIVE_NOW`.
    pub is_live_path: bool,
    pub is_mobile: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time_secs: Option<u64>,
    pub start_radio: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_index: Option<u32>,
    pub recommended_action: RecommendedInputAction,
    pub requires_disambiguation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_video_canonical_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_canonical_url: Option<String>,
}

/// Explicit representation of input ambiguity (never silently expanded into batch downloads).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InputAmbiguity {
    None,
    VideoAndPlaylist {
        video_id: String,
        playlist_id: String,
        video_canonical_url: String,
        playlist_canonical_url: String,
    },
}

/// Typed validation errors produced by `DownloadInputController`.
#[derive(Debug, Error, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", content = "detail", rename_all = "snake_case")]
pub enum InputValidationError {
    #[error("URL input must not be empty")]
    EmptyInput,
    #[error("Invalid URL syntax: {0}")]
    InvalidUrlSyntax(String),
    #[error("Unsupported protocol '{scheme}'; only http and https are allowed")]
    UnsupportedProtocol { scheme: String },
    #[error("Unsafe input rejected: {0}")]
    ArgumentOrShellInjection(String),
    #[error("Embedded URL credentials (user:pass@host) are not allowed")]
    EmbeddedCredentialsNotAllowed,
    #[error("Target host or IP rejected by security policy: {0}")]
    UnsafeLocalOrPrivateTarget(String),
    #[error("Invalid YouTube video identifier: {0}")]
    InvalidYoutubeVideoId(String),
    #[error("Unsupported or invalid YouTube playlist context: {0}")]
    UnsupportedYoutubeList(String),
}

impl InputValidationError {
    pub fn to_v2_error(&self) -> V2Error {
        match self {
            Self::UnsupportedProtocol { .. }
            | Self::ArgumentOrShellInjection(_)
            | Self::EmbeddedCredentialsNotAllowed
            | Self::UnsafeLocalOrPrivateTarget(_) => {
                V2Error::SecurityPolicyRejected(self.to_string())
            }
            Self::EmptyInput
            | Self::InvalidUrlSyntax(_)
            | Self::InvalidYoutubeVideoId(_)
            | Self::UnsupportedYoutubeList(_) => V2Error::InputValidation(self.to_string()),
        }
    }
}

/// Validated, normalized, locally classified input passed into `MediaDiscoveryCoordinator`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedDownloadInput {
    /// Original trimmed user/Companion source URL (preserved non-destructively).
    pub source_url: String,
    /// Canonical single-resource or playlist URL derived without losing source provenance.
    pub canonical_url: String,
    /// Credential/token-redacted URL safe for logs and UI error display.
    pub redacted_url: String,
    /// Stable Gate 38.1 `SourceIdentity`.
    pub identity: SourceIdentity,
    /// Preliminary local classification prior to network probe or extractor execution.
    pub preliminary_kind: SourceKind,
    /// Actionable hint for callers / future UI.
    pub recommended_action: RecommendedInputAction,
    /// Explicit ambiguity marker (e.g., YouTube `watch?v=...&list=PL...`).
    pub ambiguity: InputAmbiguity,
    /// Detailed YouTube classification when the host is YouTube.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub youtube: Option<YoutubeUrlContext>,
    /// Non-sensitive parsed query parameters retained for extraction provenance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preserved_query_params: Vec<(String, String)>,
    /// True when URL path ends in a direct-file extension (still verified by probing).
    pub is_direct_extension_hint: bool,
    /// True when URL path suggests `.m3u8` or `.mpd` (manifest content still required to prove type).
    pub is_manifest_hint: bool,
    /// True when URL path hints live (e.g. YouTube `/live/<id>`), awaiting extractor confirmation.
    pub live_hint_unconfirmed: bool,
    /// Whether `identity` is strong enough for reliable duplicate detection.
    pub has_stable_identity: bool,
}

impl ValidatedDownloadInput {
    /// Stable deduplication key combining platform + resource kind + external/canonical ID.
    pub fn stable_resource_key(&self) -> Option<String> {
        if !self.has_stable_identity {
            return None;
        }
        let kind_tag = match self.preliminary_kind {
            SourceKind::Playlist => "playlist",
            SourceKind::DynamicMixRadio => "single_media",
            SourceKind::SingleMedia => "single_media",
            SourceKind::DirectHttp => "direct_http",
            SourceKind::Hls => "hls",
            SourceKind::Dash => "dash",
            SourceKind::LiveStream => "live",
            SourceKind::Torrent => "torrent",
            SourceKind::Unsupported => return None,
        };
        if let (Some(ref platform), Some(ref ext_id)) =
            (&self.identity.platform, &self.identity.external_id)
        {
            Some(format!("{}:{}:{}", platform, kind_tag, ext_id))
        } else {
            Some(format!("url:{}:{}", kind_tag, self.canonical_url))
        }
    }
}

/// Read-only duplicate detection outcome (never deletes or overwrites any existing task).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateMatchKind {
    NoMatch,
    ExactResourceMatch,
    NoConflictDifferentResourceKind,
    NoConflictDifferentIntent,
    NoConflictDifferentOutputFormat,
    NoConflictScheduledTask,
    NoConflictLiveCapture,
    UnreliableIdentitySkipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateCheckResult {
    pub is_duplicate: bool,
    pub matched_task_ids: Vec<String>,
    pub kind: DuplicateMatchKind,
    pub reason: String,
}

/// Optional target download parameters supplied during read-only duplicate checking.
#[derive(Debug, Clone, Default)]
pub struct DuplicateCheckContext {
    pub intent: Option<UserIntent>,
    pub output_container: Option<OutputContainer>,
    pub scheduled_at: Option<DateTime<Utc>>,
    pub is_live_capture: bool,
    pub treat_as_playlist: bool,
}

/// Dedicated Download System V2 input validation, non-destructive canonicalization,
/// YouTube source classification, and read-only duplicate detection controller (Gate 38.2 Phase 1).
pub struct DownloadInputController;

impl DownloadInputController {
    /// Validates, normalizes, and locally classifies a raw user/Companion URL in `< 1 ms`
    /// with zero network I/O and zero subprocess execution.
    pub fn validate_and_classify(
        raw_url: &str,
        policy: UrlSecurityPolicy,
    ) -> Result<ValidatedDownloadInput, InputValidationError> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return Err(InputValidationError::EmptyInput);
        }

        // Prevent CLI option / flag smuggling and control characters before URL parsing.
        if trimmed.starts_with('-') {
            return Err(InputValidationError::ArgumentOrShellInjection(
                "URL must not start with '-' (argument injection rejected)".to_string(),
            ));
        }
        if trimmed
            .chars()
            .any(|c| c.is_control() || c == '\0' || c.is_whitespace())
        {
            return Err(InputValidationError::ArgumentOrShellInjection(
                "URL must not contain control characters, NUL bytes, or embedded whitespace"
                    .to_string(),
            ));
        }

        // Detect scheme upfront so dangerous schemes return `UnsupportedProtocol` explicitly.
        if let Some(colon_idx) = trimmed.find(':') {
            let prefix = &trimmed[..colon_idx];
            if !prefix.is_empty()
                && prefix
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            {
                let scheme_lower = prefix.to_ascii_lowercase();
                if scheme_lower != "http" && scheme_lower != "https" {
                    return Err(InputValidationError::UnsupportedProtocol {
                        scheme: scheme_lower,
                    });
                }
            }
        }

        let parsed = validate_http_url_strict(trimmed).map_err(|e| match e {
            V2Error::SecurityPolicyRejected(msg) => {
                if let Ok(u) = Url::parse(trimmed) {
                    let s = u.scheme().to_ascii_lowercase();
                    if s != "http" && s != "https" {
                        return InputValidationError::UnsupportedProtocol { scheme: s };
                    }
                }
                InputValidationError::ArgumentOrShellInjection(msg)
            }
            V2Error::InputValidation(msg) => InputValidationError::InvalidUrlSyntax(msg),
            other => InputValidationError::InvalidUrlSyntax(other.to_string()),
        })?;

        // Reject embedded credentials (never pass or persist raw user:pass@host).
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(InputValidationError::EmbeddedCredentialsNotAllowed);
        }

        // Enforce Gate 38.1 host and IP literal SSRF policy immediately (no DNS yet).
        let raw_host = parsed.host_str().ok_or_else(|| {
            InputValidationError::InvalidUrlSyntax("URL missing host".to_string())
        })?;
        let norm_host = normalize_hostname(raw_host);
        if norm_host.is_empty() {
            return Err(InputValidationError::InvalidUrlSyntax(
                "URL missing host".to_string(),
            ));
        }
        if !policy.is_hostname_allowed(&norm_host) {
            return Err(InputValidationError::UnsafeLocalOrPrivateTarget(format!(
                "host '{}' is blocked by SSRF policy",
                norm_host
            )));
        }
        if let Ok(ip) = norm_host.parse::<std::net::IpAddr>() {
            if !policy.is_ip_allowed(&ip) {
                return Err(InputValidationError::UnsafeLocalOrPrivateTarget(format!(
                    "IP '{}' is in a restricted network range",
                    ip
                )));
            }
        }

        let source_url = trimmed.to_string();
        let redacted_url = redact_url_for_log(&source_url);
        let preserved_query_params = extract_safe_query_params(&parsed);

        // 1. Deterministic YouTube classification (Gate 38.2 Phase 4).
        if is_youtube_host(&norm_host) {
            return classify_youtube_url(
                &parsed,
                &norm_host,
                source_url,
                redacted_url,
                preserved_query_params,
            );
        }

        // 2. Non-YouTube classification (manifests, direct files, known media platforms, generic HTTP).
        let lower_path = parsed.path().to_ascii_lowercase();
        let is_hls_ext = lower_path.ends_with(".m3u8") || lower_path.ends_with(".m3u");
        let is_dash_ext = lower_path.ends_with(".mpd");
        let is_manifest_hint = is_hls_ext || is_dash_ext;
        let is_direct_extension_hint = DIRECT_FILE_EXTENSIONS
            .iter()
            .any(|ext| lower_path.ends_with(ext));

        let canonical_url = non_destructive_canonical_url(&parsed);

        let (preliminary_kind, platform, external_id, has_stable_identity) = if is_hls_ext {
            (SourceKind::Hls, Some("hls".to_string()), None, true)
        } else if is_dash_ext {
            (SourceKind::Dash, Some("dash".to_string()), None, true)
        } else if let Some(cache_id) = normalize_cache_key(&source_url) {
            if cache_id.platform != "generic" {
                (
                    SourceKind::SingleMedia,
                    Some(cache_id.platform),
                    Some(cache_id.video_id),
                    true,
                )
            } else if is_known_media_host(&norm_host) {
                (
                    SourceKind::SingleMedia,
                    Some(strip_www(&norm_host).to_string()),
                    None,
                    false,
                )
            } else {
                (
                    SourceKind::DirectHttp,
                    Some("direct".to_string()),
                    None,
                    is_direct_extension_hint || parsed.query().is_none(),
                )
            }
        } else if is_known_media_host(&norm_host) && !is_direct_extension_hint {
            (
                SourceKind::SingleMedia,
                Some(strip_www(&norm_host).to_string()),
                None,
                false,
            )
        } else {
            (
                SourceKind::DirectHttp,
                Some("direct".to_string()),
                None,
                is_direct_extension_hint || parsed.query().is_none(),
            )
        };

        let effective_canonical = if let Some(cid) = normalize_cache_key(&source_url) {
            if cid.platform != "generic" {
                cid.canonical_url
            } else {
                canonical_url
            }
        } else {
            canonical_url
        };

        let identity = SourceIdentity {
            source_url: source_url.clone(),
            canonical_url: effective_canonical.clone(),
            platform,
            external_id,
        };

        Ok(ValidatedDownloadInput {
            source_url,
            canonical_url: effective_canonical,
            redacted_url,
            identity,
            preliminary_kind,
            recommended_action: RecommendedInputAction::DownloadDirectly,
            ambiguity: InputAmbiguity::None,
            youtube: None,
            preserved_query_params,
            is_direct_extension_hint,
            is_manifest_hint,
            live_hint_unconfirmed: false,
            has_stable_identity,
        })
    }

    /// Read-only duplicate detector. Never deletes, modifies, or overwrites any existing task.
    ///
    /// Never conflates:
    /// - Single video vs Playlist
    /// - Different `UserIntent` (e.g., `VideoDownload` vs `AudioExtraction`)
    /// - Different output container/format (e.g., `mp4` vs `mkv` or `mp3`)
    /// - Scheduled tasks vs immediate tasks (or different schedule times)
    /// - Live captures (`UserIntent::LiveCapture` / `SourceKind::LiveStream`)
    pub fn check_duplicate(
        input: &ValidatedDownloadInput,
        existing_tasks: &[DownloadTaskV2],
        ctx: &DuplicateCheckContext,
    ) -> DuplicateCheckResult {
        if ctx.is_live_capture
            || matches!(ctx.intent, Some(UserIntent::LiveCapture))
            || input.preliminary_kind == SourceKind::LiveStream
        {
            return DuplicateCheckResult {
                is_duplicate: false,
                matched_task_ids: Vec::new(),
                kind: DuplicateMatchKind::NoConflictLiveCapture,
                reason: "Live stream captures are distinct time-bounded sessions and are never deduplicated as static files".to_string(),
            };
        }

        if !input.has_stable_identity {
            return DuplicateCheckResult {
                is_duplicate: false,
                matched_task_ids: Vec::new(),
                kind: DuplicateMatchKind::UnreliableIdentitySkipped,
                reason: "Resource does not have a sufficiently reliable canonical identity for duplicate matching".to_string(),
            };
        }

        let target_kind = if ctx.treat_as_playlist {
            SourceKind::Playlist
        } else if input.preliminary_kind == SourceKind::DynamicMixRadio {
            SourceKind::SingleMedia
        } else {
            input.preliminary_kind
        };

        let mut matched_ids = Vec::new();
        let mut saw_kind_diff = false;
        let mut saw_intent_diff = false;
        let mut saw_format_diff = false;
        let mut saw_schedule_diff = false;

        for task in existing_tasks {
            if !task_matches_identity(input, task, ctx.treat_as_playlist) {
                continue;
            }

            // Never conflate live capture tasks.
            if task.source_kind == SourceKind::LiveStream
                || task.user_intent == UserIntent::LiveCapture
            {
                continue;
            }

            // Never conflate single video vs playlist.
            let task_is_playlist = task.source_kind == SourceKind::Playlist;
            let input_is_playlist = target_kind == SourceKind::Playlist;
            if task_is_playlist != input_is_playlist {
                saw_kind_diff = true;
                continue;
            }

            // Never conflate scheduled tasks with immediate tasks or distinct schedule times.
            let existing_sched = task.plan.as_ref().and_then(|p| p.scheduled_at());
            if existing_sched.is_some() || ctx.scheduled_at.is_some() {
                saw_schedule_diff = true;
                continue;
            }

            // Never conflate VideoDownload vs AudioExtraction (or other distinct UserIntent).
            if let Some(target_intent) = ctx.intent {
                if task.user_intent != target_intent {
                    saw_intent_diff = true;
                    continue;
                }
            }

            // Never conflate same video with a different output container/format.
            if let Some(ref target_container) = ctx.output_container {
                if let Some(existing_container) = task_output_container(task) {
                    if &existing_container != target_container {
                        saw_format_diff = true;
                        continue;
                    }
                }
            }

            matched_ids.push(task.id.as_str().to_string());
        }

        if !matched_ids.is_empty() {
            return DuplicateCheckResult {
                is_duplicate: true,
                matched_task_ids: matched_ids,
                kind: DuplicateMatchKind::ExactResourceMatch,
                reason: "An existing task with matching canonical identity, intent, and output format was found".to_string(),
            };
        }

        if saw_kind_diff {
            return DuplicateCheckResult {
                is_duplicate: false,
                matched_task_ids: Vec::new(),
                kind: DuplicateMatchKind::NoConflictDifferentResourceKind,
                reason:
                    "Existing task targets a different resource kind (single video vs playlist)"
                        .to_string(),
            };
        }
        if saw_schedule_diff {
            return DuplicateCheckResult {
                is_duplicate: false,
                matched_task_ids: Vec::new(),
                kind: DuplicateMatchKind::NoConflictScheduledTask,
                reason: "Scheduled tasks are preserved independently from immediate downloads"
                    .to_string(),
            };
        }
        if saw_intent_diff {
            return DuplicateCheckResult {
                is_duplicate: false,
                matched_task_ids: Vec::new(),
                kind: DuplicateMatchKind::NoConflictDifferentIntent,
                reason: "Existing task uses a different download intent (e.g. video vs audio extraction)".to_string(),
            };
        }
        if saw_format_diff {
            return DuplicateCheckResult {
                is_duplicate: false,
                matched_task_ids: Vec::new(),
                kind: DuplicateMatchKind::NoConflictDifferentOutputFormat,
                reason: "Existing task targets a different output container/format".to_string(),
            };
        }

        DuplicateCheckResult {
            is_duplicate: false,
            matched_task_ids: Vec::new(),
            kind: DuplicateMatchKind::NoMatch,
            reason: "No matching task found".to_string(),
        }
    }
}

fn task_matches_identity(
    input: &ValidatedDownloadInput,
    task: &DownloadTaskV2,
    treat_as_playlist: bool,
) -> bool {
    if treat_as_playlist {
        if let Some(ref yt) = input.youtube {
            if let Some(ref pl_canon) = yt.playlist_canonical_url {
                if task.source.canonical_url.eq_ignore_ascii_case(pl_canon)
                    || task.source.source_url.eq_ignore_ascii_case(pl_canon)
                {
                    return true;
                }
            }
        }
    }

    if let (Some(p1), Some(id1), Some(p2), Some(id2)) = (
        input.identity.platform.as_deref(),
        input.identity.external_id.as_deref(),
        task.source.platform.as_deref(),
        task.source.external_id.as_deref(),
    ) {
        if p1.eq_ignore_ascii_case(p2) && id1 == id2 {
            return true;
        }
    }

    task.source
        .canonical_url
        .eq_ignore_ascii_case(&input.canonical_url)
}

fn task_output_container(task: &DownloadTaskV2) -> Option<OutputContainer> {
    if let Some(ref plan) = task.plan {
        return Some(plan.output_plan().container.clone());
    }
    let lower = task.destination.filename.to_ascii_lowercase();
    if lower.ends_with(".mp4") {
        Some(OutputContainer::Mp4)
    } else if lower.ends_with(".mkv") {
        Some(OutputContainer::Mkv)
    } else if lower.ends_with(".webm") {
        Some(OutputContainer::Webm)
    } else if lower.ends_with(".mp3") {
        Some(OutputContainer::Mp3)
    } else if lower.ends_with(".m4a") {
        Some(OutputContainer::M4a)
    } else if lower.ends_with(".opus") {
        Some(OutputContainer::Opus)
    } else if lower.ends_with(".flac") {
        Some(OutputContainer::Flac)
    } else if lower.ends_with(".ts") {
        Some(OutputContainer::Ts)
    } else if lower.ends_with(".wav") {
        Some(OutputContainer::RawDirect("wav".to_string()))
    } else {
        None
    }
}

fn is_youtube_host(norm_host: &str) -> bool {
    let h = strip_www(norm_host);
    h == "youtube.com"
        || h == "youtu.be"
        || h == "m.youtube.com"
        || h == "music.youtube.com"
        || h == "youtube-nocookie.com"
        || h.ends_with(".youtube.com")
}

fn strip_www(host: &str) -> &str {
    host.strip_prefix("www.").unwrap_or(host)
}

fn is_known_media_host(norm_host: &str) -> bool {
    let h = strip_www(norm_host);
    [
        "vimeo.com",
        "player.vimeo.com",
        "tiktok.com",
        "instagram.com",
        "facebook.com",
        "fb.watch",
        "twitter.com",
        "x.com",
        "twitch.tv",
        "dailymotion.com",
        "soundcloud.com",
        "reddit.com",
        "v.redd.it",
        "bilibili.com",
        "rumble.com",
    ]
    .iter()
    .any(|d| h == *d || h.ends_with(&format!(".{}", d)))
}

/// Validates standard 11-character YouTube video IDs (`[A-Za-z0-9_-]{11}`).
pub fn is_valid_youtube_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Validates structural characters of a YouTube `list=` parameter.
fn is_valid_youtube_list_id_chars(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Classifies a YouTube `list=` parameter deterministically without network I/O.
pub fn classify_youtube_list_id(list_id: &str, start_radio: bool) -> YoutubeListKind {
    if list_id == "WL" || list_id == "LL" {
        return YoutubeListKind::PrivateUserList;
    }
    if start_radio
        || list_id.starts_with("RD")
        || list_id.starts_with("UL")
        || list_id.starts_with("RDAO")
    {
        return YoutubeListKind::DynamicMixRadio;
    }
    if list_id.starts_with("PL")
        || list_id.starts_with("OLAK")
        || list_id.starts_with("UU")
        || list_id.starts_with("FL")
        || list_id.starts_with("PU")
        || list_id.starts_with("EL")
        || list_id.starts_with("TLGG")
    {
        return YoutubeListKind::StandardPlaylist;
    }
    if list_id.len() >= 10 && is_valid_youtube_list_id_chars(list_id) {
        return YoutubeListKind::StandardPlaylist;
    }
    YoutubeListKind::UnknownList
}

/// Parses YouTube timestamp formats (`90`, `90s`, `1m30s`, `1h2m3s`).
pub fn parse_youtube_timestamp_secs(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(secs);
    }
    let mut total: u64 = 0;
    let mut num = String::new();
    let mut matched_any = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else {
            let val: u64 = num.parse().ok()?;
            num.clear();
            matched_any = true;
            match ch.to_ascii_lowercase() {
                'h' => total = total.checked_add(val.checked_mul(3600)?)?,
                'm' => total = total.checked_add(val.checked_mul(60)?)?,
                's' => total = total.checked_add(val)?,
                _ => return None,
            }
        }
    }
    if !num.is_empty() {
        let val: u64 = num.parse().ok()?;
        total = total.checked_add(val)?;
        matched_any = true;
    }
    if matched_any {
        Some(total)
    } else {
        None
    }
}

fn classify_youtube_url(
    parsed: &Url,
    norm_host: &str,
    source_url: String,
    redacted_url: String,
    preserved_query_params: Vec<(String, String)>,
) -> Result<ValidatedDownloadInput, InputValidationError> {
    let host_no_www = strip_www(norm_host);
    let is_mobile = host_no_www == "m.youtube.com";
    let path = parsed.path();
    let segments: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    let mut raw_video_id: Option<String> = None;
    let mut raw_list_id: Option<String> = None;
    let mut start_time_secs: Option<u64> = None;
    let mut start_radio = false;
    let mut playlist_index: Option<u32> = None;

    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "v" if raw_video_id.is_none() => raw_video_id = Some(v.into_owned()),
            "list" if raw_list_id.is_none() => raw_list_id = Some(v.into_owned()),
            "t" | "time_continue" if start_time_secs.is_none() => {
                start_time_secs = parse_youtube_timestamp_secs(&v);
            }
            "start_radio" => {
                if v == "1" || v.eq_ignore_ascii_case("true") {
                    start_radio = true;
                }
            }
            "index" if playlist_index.is_none() => {
                playlist_index = v.parse::<u32>().ok();
            }
            _ => {}
        }
    }

    let mut is_shorts = false;
    let mut is_live_path = false;
    let mut expects_video_id = false;

    if host_no_www == "youtu.be" {
        if let Some(first) = segments.first() {
            if *first != "watch" && *first != "playlist" {
                raw_video_id = Some((*first).to_string());
                expects_video_id = true;
            }
        }
    } else if let Some(&first) = segments.first() {
        match first {
            "watch" => {
                if parsed.query_pairs().any(|(k, _)| k == "v") {
                    expects_video_id = true;
                }
            }
            "shorts" => {
                is_shorts = true;
                expects_video_id = true;
                if let Some(&id) = segments.get(1) {
                    raw_video_id = Some(id.to_string());
                }
            }
            "live" => {
                is_live_path = true;
                expects_video_id = true;
                if let Some(&id) = segments.get(1) {
                    raw_video_id = Some(id.to_string());
                }
            }
            "embed" | "v" => {
                expects_video_id = true;
                if let Some(&id) = segments.get(1) {
                    raw_video_id = Some(id.to_string());
                }
            }
            _ => {}
        }
    }

    // Strict YouTube video ID check (YT-09): reject malformed IDs explicitly.
    let video_id = match raw_video_id {
        Some(ref candidate) => {
            if !is_valid_youtube_video_id(candidate) {
                return Err(InputValidationError::InvalidYoutubeVideoId(format!(
                    "expected 11-character YouTube video ID, got '{}'",
                    candidate.chars().take(32).collect::<String>()
                )));
            }
            Some(candidate.clone())
        }
        None if expects_video_id => {
            return Err(InputValidationError::InvalidYoutubeVideoId(
                "YouTube video URL is missing a valid 11-character video ID".to_string(),
            ));
        }
        None => None,
    };

    // Validate list parameter if present.
    let playlist_id = match raw_list_id {
        Some(ref lid) => {
            if !is_valid_youtube_list_id_chars(lid) {
                return Err(InputValidationError::UnsupportedYoutubeList(format!(
                    "malformed YouTube list parameter '{}'",
                    lid.chars().take(32).collect::<String>()
                )));
            }
            Some(lid.clone())
        }
        None => None,
    };

    let playlist_kind = playlist_id
        .as_deref()
        .map(|lid| classify_youtube_list_id(lid, start_radio));

    let single_video_canonical_url = video_id
        .as_ref()
        .map(|vid| format!("https://www.youtube.com/watch?v={}", vid));
    let playlist_canonical_url = playlist_id
        .as_ref()
        .map(|lid| format!("https://www.youtube.com/playlist?list={}", lid));

    let (
        preliminary_kind,
        recommended_action,
        requires_disambiguation,
        ambiguity,
        canonical_url,
        external_id,
        has_stable_identity,
    ) = match (&video_id, &playlist_id, playlist_kind) {
        // Video + Dynamic Mix/Radio (YT-06, YT-07): never expand endlessly; recommend single video!
        (Some(vid), Some(_lid), Some(YoutubeListKind::DynamicMixRadio)) => (
            SourceKind::DynamicMixRadio,
            RecommendedInputAction::DownloadCurrentVideo,
            false,
            InputAmbiguity::None,
            single_video_canonical_url
                .clone()
                .unwrap_or_else(|| source_url.clone()),
            Some(vid.clone()),
            true,
        ),
        // Mix/Radio without a specific video ID (YT-06): classified as DynamicMixRadio, not finite playlist.
        (None, Some(lid), Some(YoutubeListKind::DynamicMixRadio)) => (
            SourceKind::DynamicMixRadio,
            RecommendedInputAction::Unsupported,
            false,
            InputAmbiguity::None,
            playlist_canonical_url
                .clone()
                .unwrap_or_else(|| source_url.clone()),
            Some(lid.clone()),
            false,
        ),
        // Video + Standard finite playlist (YT-08, YT-10, INP-06): preserve BOTH, never auto-expand!
        (Some(vid), Some(lid), Some(YoutubeListKind::StandardPlaylist)) => {
            let v_canon = single_video_canonical_url
                .clone()
                .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={}", vid));
            let p_canon = playlist_canonical_url
                .clone()
                .unwrap_or_else(|| format!("https://www.youtube.com/playlist?list={}", lid));
            (
                SourceKind::SingleMedia,
                RecommendedInputAction::PromptVideoOrPlaylist,
                true,
                InputAmbiguity::VideoAndPlaylist {
                    video_id: vid.clone(),
                    playlist_id: lid.clone(),
                    video_canonical_url: v_canon.clone(),
                    playlist_canonical_url: p_canon,
                },
                v_canon,
                Some(vid.clone()),
                true,
            )
        }
        // Pure finite playlist URL (/playlist?list=PL...) (YT-05).
        (None, Some(lid), Some(YoutubeListKind::StandardPlaylist)) => (
            SourceKind::Playlist,
            RecommendedInputAction::InspectPlaylist,
            false,
            InputAmbiguity::None,
            playlist_canonical_url
                .clone()
                .unwrap_or_else(|| source_url.clone()),
            Some(lid.clone()),
            true,
        ),
        // Video + Private list (WL/LL) or unknown list: focus on the single video safely.
        (
            Some(vid),
            Some(_),
            Some(YoutubeListKind::PrivateUserList | YoutubeListKind::UnknownList),
        ) => (
            SourceKind::SingleMedia,
            RecommendedInputAction::DownloadCurrentVideo,
            false,
            InputAmbiguity::None,
            single_video_canonical_url
                .clone()
                .unwrap_or_else(|| source_url.clone()),
            Some(vid.clone()),
            true,
        ),
        // Pure private list (e.g. /playlist?list=WL): requires auth, bounded playlist kind.
        (None, Some(lid), Some(YoutubeListKind::PrivateUserList)) => (
            SourceKind::Playlist,
            RecommendedInputAction::InspectPlaylist,
            false,
            InputAmbiguity::None,
            playlist_canonical_url
                .clone()
                .unwrap_or_else(|| source_url.clone()),
            Some(lid.clone()),
            true,
        ),
        // Standard single video (watch?v=, youtu.be/, /shorts/, /live/, /embed/).
        // Note (YT-04): `/live/<id>` stays `SingleMedia` with `live_hint_unconfirmed = true`
        // until the extractor confirms whether it is LIVE_NOW, UPCOMING, ENDED, or VOD!
        (Some(vid), None, _) => (
            SourceKind::SingleMedia,
            RecommendedInputAction::DownloadDirectly,
            false,
            InputAmbiguity::None,
            single_video_canonical_url
                .clone()
                .unwrap_or_else(|| source_url.clone()),
            Some(vid.clone()),
            true,
        ),
        // Unrecognized YouTube page (e.g. homepage or unsupported path without v or list).
        _ => (
            SourceKind::Unsupported,
            RecommendedInputAction::Unsupported,
            false,
            InputAmbiguity::None,
            non_destructive_canonical_url(parsed),
            None,
            false,
        ),
    };

    let yt_ctx = YoutubeUrlContext {
        video_id,
        playlist_id,
        playlist_kind,
        is_shorts,
        is_live_path,
        is_mobile,
        start_time_secs,
        start_radio,
        playlist_index,
        recommended_action,
        requires_disambiguation,
        single_video_canonical_url,
        playlist_canonical_url,
    };

    let identity = SourceIdentity {
        source_url: source_url.clone(),
        canonical_url: canonical_url.clone(),
        platform: Some("youtube".to_string()),
        external_id,
    };

    Ok(ValidatedDownloadInput {
        source_url,
        canonical_url,
        redacted_url,
        identity,
        preliminary_kind,
        recommended_action,
        ambiguity,
        youtube: Some(yt_ctx),
        preserved_query_params,
        is_direct_extension_hint: false,
        is_manifest_hint: false,
        live_hint_unconfirmed: is_live_path,
        has_stable_identity,
    })
}

fn non_destructive_canonical_url(parsed: &Url) -> String {
    let mut cloned = parsed.clone();
    cloned.set_fragment(None);
    cloned.to_string()
}

fn extract_safe_query_params(parsed: &Url) -> Vec<(String, String)> {
    parsed
        .query_pairs()
        .map(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            let sensitive = lower.contains("token")
                || lower.contains("secret")
                || lower.contains("sig")
                || lower.contains("auth")
                || lower.contains("key")
                || lower.contains("pass")
                || lower.contains("cookie")
                || lower == "expires";
            if sensitive {
                (k.into_owned(), "[redacted]".to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect()
}
