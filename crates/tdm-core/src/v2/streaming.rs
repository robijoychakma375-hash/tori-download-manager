use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use url::Url;

use crate::dash::parser::{
    parse_mpd_manifest, resolve_dash_url, resolve_effective_base_url, DashManifest,
};
use crate::hls::parser::{parse_attributes, parse_playlist, resolve_url, ParsedPlaylist};
use crate::v2::capabilities::{ExternalToolRequirement, ResourceSize, ResumeCapability};
use crate::v2::security::{normalize_hostname, UrlSecurityPolicy};

/// Bounded HLS/DASH parsing limits (Gate 38.2 Phase 6).
pub const MAX_HLS_VARIANTS: usize = 128;
pub const MAX_HLS_RENDITIONS: usize = 64;
pub const MAX_HLS_SEGMENTS_INSPECT: usize = 50_000;
pub const MAX_DASH_REPRESENTATIONS: usize = 128;
pub const MAX_DASH_SEGMENTS_INSPECT: usize = 50_000;
pub const MAX_MANIFEST_NESTED_DEPTH: u8 = 2;

/// Explicit live-stream lifecycle classification (Gate 38.2 Phase 7).
/// Never inferred solely from a page URL path (e.g., `/live/<id>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    LiveNow,
    Upcoming,
    Ended,
    Vod,
    Unknown,
}

impl LiveStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LiveNow => "live_now",
            Self::Upcoming => "upcoming",
            Self::Ended => "ended",
            Self::Vod => "vod",
            Self::Unknown => "unknown",
        }
    }

    /// Computes an honest Gate 38.1 `ResumeCapability` for this live state.
    /// Live streams are NEVER classified as byte-exact resumable.
    pub const fn resume_capability(
        self,
        is_segmented: bool,
        recording_available: bool,
        is_dvr_capable: bool,
    ) -> ResumeCapability {
        match self {
            Self::LiveNow => {
                if is_dvr_capable {
                    ResumeCapability::RestartOnly
                } else {
                    ResumeCapability::NotSupported
                }
            }
            Self::Upcoming => ResumeCapability::NotSupported,
            Self::Ended => {
                if recording_available {
                    if is_segmented {
                        ResumeCapability::SegmentCheckpoint
                    } else {
                        ResumeCapability::ByteExactRange
                    }
                } else {
                    ResumeCapability::NotSupported
                }
            }
            Self::Vod => {
                if is_segmented {
                    ResumeCapability::SegmentCheckpoint
                } else {
                    ResumeCapability::ByteExactRange
                }
            }
            Self::Unknown => ResumeCapability::RestartOnly,
        }
    }
}

/// Structured live-stream classification result with explicit resume honesty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveClassification {
    pub status: LiveStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_available: Option<bool>,
    pub is_dvr_capable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_start_timestamp: Option<i64>,
    pub resume_capability: ResumeCapability,
    pub reason: String,
}

/// Classifies live status strictly from extractor JSON metadata (never from URL alone).
pub fn classify_ytdlp_live_status(json: &serde_json::Value) -> LiveClassification {
    let live_status_str = json
        .get("live_status")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase());
    let is_live_bool = json.get("is_live").and_then(|v| v.as_bool());
    let was_live_bool = json.get("was_live").and_then(|v| v.as_bool());
    let release_ts = json.get("release_timestamp").and_then(|v| v.as_i64());
    let has_downloadable_formats = json
        .get("formats")
        .and_then(|v| v.as_array())
        .map(|arr| !arr.is_empty())
        .unwrap_or(false)
        || json.get("url").and_then(|v| v.as_str()).is_some();

    match live_status_str.as_deref() {
        Some("is_live") => {
            let status = LiveStatus::LiveNow;
            LiveClassification {
                status,
                recording_available: Some(false),
                is_dvr_capable: false,
                scheduled_start_timestamp: release_ts,
                resume_capability: status.resume_capability(true, false, false),
                reason: "Extractor confirmed active live stream (`live_status=is_live`); full historical capture is not promised".to_string(),
            }
        }
        Some("is_upcoming") => {
            let status = LiveStatus::Upcoming;
            LiveClassification {
                status,
                recording_available: Some(false),
                is_dvr_capable: false,
                scheduled_start_timestamp: release_ts,
                resume_capability: status.resume_capability(false, false, false),
                reason: "Extractor confirmed scheduled upcoming live broadcast (`live_status=is_upcoming`); recording is not auto-started".to_string(),
            }
        }
        Some("was_live") | Some("post_live") => {
            let status = LiveStatus::Ended;
            let rec_avail = has_downloadable_formats;
            LiveClassification {
                status,
                recording_available: Some(rec_avail),
                is_dvr_capable: false,
                scheduled_start_timestamp: release_ts,
                resume_capability: status.resume_capability(true, rec_avail, false),
                reason: if rec_avail {
                    "Live stream has ended and an archived VOD recording is available".to_string()
                } else {
                    "Live stream has ended and no archived recording is currently available"
                        .to_string()
                },
            }
        }
        Some("not_live") => {
            let status = LiveStatus::Vod;
            LiveClassification {
                status,
                recording_available: Some(true),
                is_dvr_capable: false,
                scheduled_start_timestamp: release_ts,
                resume_capability: status.resume_capability(true, true, false),
                reason: "Extractor confirmed standard VOD resource (`live_status=not_live`)"
                    .to_string(),
            }
        }
        _ => {
            if is_live_bool == Some(true) {
                let status = LiveStatus::LiveNow;
                LiveClassification {
                    status,
                    recording_available: Some(false),
                    is_dvr_capable: false,
                    scheduled_start_timestamp: release_ts,
                    resume_capability: status.resume_capability(true, false, false),
                    reason: "Extractor reported `is_live=true`".to_string(),
                }
            } else if was_live_bool == Some(true) {
                let status = LiveStatus::Ended;
                let rec_avail = has_downloadable_formats;
                LiveClassification {
                    status,
                    recording_available: Some(rec_avail),
                    is_dvr_capable: false,
                    scheduled_start_timestamp: release_ts,
                    resume_capability: status.resume_capability(true, rec_avail, false),
                    reason: "Extractor reported `was_live=true`".to_string(),
                }
            } else if is_live_bool == Some(false) {
                let status = LiveStatus::Vod;
                LiveClassification {
                    status,
                    recording_available: Some(true),
                    is_dvr_capable: false,
                    scheduled_start_timestamp: release_ts,
                    resume_capability: status.resume_capability(true, true, false),
                    reason: "Extractor reported `is_live=false`".to_string(),
                }
            } else {
                let status = LiveStatus::Unknown;
                LiveClassification {
                    status,
                    recording_available: None,
                    is_dvr_capable: false,
                    scheduled_start_timestamp: release_ts,
                    resume_capability: status.resume_capability(false, false, false),
                    reason: "Extractor did not report explicit live metadata; preserving LiveStatus::Unknown".to_string(),
                }
            }
        }
    }
}

/// Detailed HLS playlist structural category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HlsPlaylistKind {
    Master,
    MediaVod,
    MediaEvent,
    MediaLive,
}

/// Detailed MPEG-DASH presentation category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DashPresentationKind {
    Static,
    Dynamic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DashSegmentationMode {
    SegmentTemplate,
    SegmentList,
    SegmentBase,
    Unknown,
}

/// Subtitle track discovered in HLS, DASH, or yt-dlp metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleTrackInfo {
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    pub is_auto_generated: bool,
    pub is_default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
}

/// Normalized format entry produced during discovery (prepares data for Gate 38.3 without
/// performing full ranking or codec-preference scoring yet).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizedMediaFormat {
    /// Stable extractor or manifest-derived format identifier (never fragile index-only IDs).
    pub format_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_note: Option<String>,
    pub has_video: bool,
    pub has_audio: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    pub resolution_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcodec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acodec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<f64>,
    pub container: String,
    pub protocol: String,
    pub size: ResourceSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_group_id: Option<String>,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_dependencies: Vec<ExternalToolRequirement>,
    pub requires_mux: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_uri: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsManifestInspection {
    pub kind: HlsPlaylistKind,
    pub live_status: LiveStatus,
    pub resume_capability: ResumeCapability,
    pub variant_count: usize,
    pub audio_rendition_count: usize,
    pub subtitle_rendition_count: usize,
    pub segment_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_duration_secs: Option<f64>,
    pub encrypted_aes128: bool,
    pub formats: Vec<NormalizedMediaFormat>,
    pub subtitles: Vec<SubtitleTrackInfo>,
    pub nested_playlist_uris: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashManifestInspection {
    pub kind: DashPresentationKind,
    pub live_status: LiveStatus,
    pub resume_capability: ResumeCapability,
    pub period_count: usize,
    pub adaptation_set_count: usize,
    pub video_representation_count: usize,
    pub audio_representation_count: usize,
    pub segmentation_modes: Vec<DashSegmentationMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    pub drm_protected: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drm_schemes: Vec<String>,
    pub formats: Vec<NormalizedMediaFormat>,
    pub subtitles: Vec<SubtitleTrackInfo>,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ManifestInspectError {
    #[error("Malformed manifest: {0}")]
    Malformed(String),
    #[error("Manifest exceeds safe limit: {0}")]
    LimitExceeded(String),
    #[error("Nested manifest depth {depth} exceeds maximum {max_depth}")]
    NestedDepthExceeded { depth: u8, max_depth: u8 },
    #[error("Manifest contains unsafe or SSRF-blocked URI: {0}")]
    UnsafeExternalUri(String),
    #[error("Manifest is DRM-protected and cannot be downloaded: {0}")]
    DrmProtected(String),
    #[error("XML external entity / DOCTYPE declaration rejected for security")]
    XmlEntityAttackRejected,
}

/// Validates that a URI embedded inside a manifest (variant, segment, key, subtitle, BaseURL)
/// uses `http`/`https` and obeys `UrlSecurityPolicy`.
pub fn validate_manifest_uri(
    resolved_uri: &str,
    policy: UrlSecurityPolicy,
) -> Result<(), ManifestInspectError> {
    let parsed = Url::parse(resolved_uri).map_err(|e| {
        ManifestInspectError::UnsafeExternalUri(format!("invalid URI '{}': {}", resolved_uri, e))
    })?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(ManifestInspectError::UnsafeExternalUri(format!(
            "disallowed manifest URI scheme '{}'",
            scheme
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ManifestInspectError::UnsafeExternalUri(
            "embedded credentials in manifest URI are rejected".to_string(),
        ));
    }
    let raw_host = parsed.host_str().ok_or_else(|| {
        ManifestInspectError::UnsafeExternalUri("manifest URI missing host".to_string())
    })?;
    let host = normalize_hostname(raw_host);
    if !policy.is_hostname_allowed(&host) {
        return Err(ManifestInspectError::UnsafeExternalUri(format!(
            "manifest URI host '{}' blocked by SSRF policy",
            host
        )));
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if !policy.is_ip_allowed(&ip) {
            return Err(ManifestInspectError::UnsafeExternalUri(format!(
                "manifest URI IP '{}' blocked by SSRF policy",
                ip
            )));
        }
    }
    Ok(())
}

/// Inspects and classifies an HLS manifest (Master, Media VOD, Media Event, or Media Live)
/// with bounded limits, subtitle & audio rendition extraction, and per-URI SSRF validation.
pub fn inspect_hls_manifest(
    content: &str,
    base_url: &str,
    policy: UrlSecurityPolicy,
    nested_depth: u8,
) -> Result<HlsManifestInspection, ManifestInspectError> {
    if nested_depth > MAX_MANIFEST_NESTED_DEPTH {
        return Err(ManifestInspectError::NestedDepthExceeded {
            depth: nested_depth,
            max_depth: MAX_MANIFEST_NESTED_DEPTH,
        });
    }

    let trimmed = content.trim_start_matches('\u{feff}').trim();
    if !trimmed.starts_with("#EXTM3U") {
        return Err(ManifestInspectError::Malformed(
            "HLS manifest must begin with #EXTM3U header".to_string(),
        ));
    }

    // Validate base URL itself against policy.
    validate_manifest_uri(base_url, policy)?;

    let parsed = parse_playlist(trimmed, base_url).map_err(|e| {
        let msg = e.to_string();
        if msg.contains("DRM") || msg.contains("Unsupported protected HLS encryption") {
            ManifestInspectError::DrmProtected(msg)
        } else {
            ManifestInspectError::Malformed(msg)
        }
    })?;

    match parsed {
        ParsedPlaylist::Master(master) => {
            if master.variants.len() > MAX_HLS_VARIANTS {
                return Err(ManifestInspectError::LimitExceeded(format!(
                    "HLS master playlist has {} variants (max {})",
                    master.variants.len(),
                    MAX_HLS_VARIANTS
                )));
            }
            if master.audio_renditions.len() > MAX_HLS_RENDITIONS {
                return Err(ManifestInspectError::LimitExceeded(format!(
                    "HLS master playlist has {} audio renditions (max {})",
                    master.audio_renditions.len(),
                    MAX_HLS_RENDITIONS
                )));
            }

            let mut formats =
                Vec::with_capacity(master.variants.len() + master.audio_renditions.len());
            let mut nested_playlist_uris = Vec::with_capacity(master.variants.len());

            for v in &master.variants {
                validate_manifest_uri(&v.uri, policy)?;
                nested_playlist_uris.push(v.uri.clone());

                let (width, height, res_label) = match v.resolution {
                    Some((w, h)) => (Some(w), Some(h), format!("{}p", h)),
                    None => (None, None, format!("{}kbps", v.bandwidth / 1000)),
                };

                let (vcodec, acodec) = split_hls_codecs(v.codecs.as_deref());
                let has_audio_group = v.audio_group.is_some();
                let format_id = stable_hls_variant_id(v.bandwidth, v.resolution, &v.uri);

                formats.push(NormalizedMediaFormat {
                    format_id,
                    format_note: Some(format!("HLS {}", res_label)),
                    has_video: true,
                    has_audio: acodec.is_some() || !has_audio_group,
                    width,
                    height,
                    resolution_label: res_label,
                    fps: None,
                    vcodec,
                    acodec,
                    bitrate_kbps: Some(v.bandwidth as f64 / 1000.0),
                    container: "mp4".to_string(),
                    protocol: "m3u8".to_string(),
                    size: ResourceSize::Unknown,
                    audio_language: None,
                    audio_group_id: v.audio_group.clone(),
                    available: true,
                    unavailable_reason: None,
                    tool_dependencies: vec![ExternalToolRequirement::Ffmpeg],
                    requires_mux: has_audio_group,
                    resolved_uri: Some(v.uri.clone()),
                });
            }

            for audio in &master.audio_renditions {
                if let Some(ref uri) = audio.uri {
                    validate_manifest_uri(uri, policy)?;
                }
                let lang = audio.language.clone().unwrap_or_else(|| "und".to_string());
                let safe_group = sanitize_id_token(&audio.group_id);
                let safe_lang = sanitize_id_token(&lang);
                let safe_name = sanitize_id_token(&audio.name);
                formats.push(NormalizedMediaFormat {
                    format_id: format!("hls_audio_{}_{}_{}", safe_group, safe_lang, safe_name),
                    format_note: Some(format!("HLS Audio ({})", audio.name)),
                    has_video: false,
                    has_audio: true,
                    width: None,
                    height: None,
                    resolution_label: "Audio".to_string(),
                    fps: None,
                    vcodec: None,
                    acodec: Some("aac".to_string()),
                    bitrate_kbps: None,
                    container: "m4a".to_string(),
                    protocol: "m3u8".to_string(),
                    size: ResourceSize::Unknown,
                    audio_language: audio.language.clone(),
                    audio_group_id: Some(audio.group_id.clone()),
                    available: true,
                    unavailable_reason: None,
                    tool_dependencies: vec![ExternalToolRequirement::Ffmpeg],
                    requires_mux: false,
                    resolved_uri: audio.uri.clone(),
                });
            }

            let subtitles = extract_hls_subtitles(trimmed, base_url, policy)?;
            if subtitles.len() > MAX_HLS_RENDITIONS {
                return Err(ManifestInspectError::LimitExceeded(format!(
                    "HLS master playlist has {} subtitle renditions (max {})",
                    subtitles.len(),
                    MAX_HLS_RENDITIONS
                )));
            }

            Ok(HlsManifestInspection {
                kind: HlsPlaylistKind::Master,
                // Master playlists do not declare ENDLIST themselves; media playlist confirms VOD vs Live.
                live_status: LiveStatus::Unknown,
                resume_capability: ResumeCapability::SegmentCheckpoint,
                variant_count: master.variants.len(),
                audio_rendition_count: master.audio_renditions.len(),
                subtitle_rendition_count: subtitles.len(),
                segment_count: 0,
                target_duration_secs: None,
                total_duration_secs: None,
                encrypted_aes128: false,
                formats,
                subtitles,
                nested_playlist_uris,
            })
        }
        ParsedPlaylist::Media(media) => {
            if media.segments.len() > MAX_HLS_SEGMENTS_INSPECT {
                return Err(ManifestInspectError::LimitExceeded(format!(
                    "HLS media playlist has {} segments (max {})",
                    media.segments.len(),
                    MAX_HLS_SEGMENTS_INSPECT
                )));
            }

            if let Some(ref init) = media.init_segment {
                validate_manifest_uri(&init.uri, policy)?;
            }

            let mut encrypted_aes128 = false;
            for seg in &media.segments {
                validate_manifest_uri(&seg.uri, policy)?;
                if let Some(ref key) = seg.key {
                    encrypted_aes128 = true;
                    validate_manifest_uri(&key.uri, policy)?;
                }
            }

            let has_endlist = trimmed.lines().any(|l| l.trim() == "#EXT-X-ENDLIST");
            let is_event_tag = trimmed
                .lines()
                .any(|l| l.trim().eq_ignore_ascii_case("#EXT-X-PLAYLIST-TYPE:EVENT"));
            let is_vod_tag = trimmed
                .lines()
                .any(|l| l.trim().eq_ignore_ascii_case("#EXT-X-PLAYLIST-TYPE:VOD"));

            let (kind, live_status, resume_capability, note) =
                if has_endlist || is_vod_tag || media.is_vod {
                    (
                        HlsPlaylistKind::MediaVod,
                        LiveStatus::Vod,
                        ResumeCapability::SegmentCheckpoint,
                        "HLS VOD Media Playlist",
                    )
                } else if is_event_tag {
                    (
                        HlsPlaylistKind::MediaEvent,
                        LiveStatus::LiveNow,
                        ResumeCapability::RestartOnly,
                        "HLS Event Playlist (Ongoing)",
                    )
                } else {
                    (
                        HlsPlaylistKind::MediaLive,
                        LiveStatus::LiveNow,
                        ResumeCapability::NotSupported,
                        "HLS Live Sliding-Window Playlist",
                    )
                };

            let format_id = format!("hls_media_{}", short_hash8(base_url));
            let formats = vec![NormalizedMediaFormat {
                format_id,
                format_note: Some(note.to_string()),
                has_video: true,
                has_audio: true,
                width: None,
                height: None,
                resolution_label: "Auto".to_string(),
                fps: None,
                vcodec: None,
                acodec: None,
                bitrate_kbps: None,
                container: "mp4".to_string(),
                protocol: "m3u8".to_string(),
                size: ResourceSize::Unknown,
                audio_language: None,
                audio_group_id: None,
                available: true,
                unavailable_reason: None,
                tool_dependencies: vec![ExternalToolRequirement::Ffmpeg],
                requires_mux: false,
                resolved_uri: Some(base_url.to_string()),
            }];

            Ok(HlsManifestInspection {
                kind,
                live_status,
                resume_capability,
                variant_count: 0,
                audio_rendition_count: 0,
                subtitle_rendition_count: 0,
                segment_count: media.segments.len(),
                target_duration_secs: Some(media.target_duration),
                total_duration_secs: if kind == HlsPlaylistKind::MediaVod {
                    Some(media.total_duration)
                } else {
                    None
                },
                encrypted_aes128,
                formats,
                subtitles: Vec::new(),
                nested_playlist_uris: Vec::new(),
            })
        }
    }
}

/// Inspects and classifies an MPEG-DASH MPD manifest with XXE/DOCTYPE blocking,
/// bounded representation & segment checks, video + audio + subtitle mapping,
/// static vs dynamic classification, and per-URI SSRF validation.
pub fn inspect_dash_manifest(
    xml: &str,
    base_url: &str,
    policy: UrlSecurityPolicy,
) -> Result<DashManifestInspection, ManifestInspectError> {
    let trimmed = xml.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() || !trimmed.contains("<MPD") {
        return Err(ManifestInspectError::Malformed(
            "MPEG-DASH manifest is empty or missing <MPD> root element".to_string(),
        ));
    }

    // Explicit XXE / DTD / Entity Expansion defense-in-depth (Phase 6 & Phase 14).
    let upper_prefix = trimmed.to_ascii_uppercase();
    if upper_prefix.contains("<!DOCTYPE") || upper_prefix.contains("<!ENTITY") {
        return Err(ManifestInspectError::XmlEntityAttackRejected);
    }

    validate_manifest_uri(base_url, policy)?;

    let mpd: DashManifest = parse_mpd_manifest(trimmed, base_url)
        .map_err(|e| ManifestInspectError::Malformed(e.to_string()))?;

    let mut adaptation_set_count = 0usize;
    let mut video_rep_count = 0usize;
    let mut audio_rep_count = 0usize;
    let mut total_reps = 0usize;
    let mut drm_schemes = Vec::new();
    let mut segmentation_modes = Vec::new();
    let mut formats = Vec::new();
    let mut subtitles = Vec::new();

    // Validate root BaseURLs.
    for root_b in &mpd.base_urls {
        let resolved = resolve_dash_url(base_url, root_b)
            .map_err(|e| ManifestInspectError::UnsafeExternalUri(e.to_string()))?;
        validate_manifest_uri(&resolved, policy)?;
    }
    let root_base = mpd
        .base_urls
        .first()
        .cloned()
        .unwrap_or_else(|| base_url.to_string());

    for period in &mpd.periods {
        for adapt in &period.adaptation_sets {
            adaptation_set_count += 1;

            for cp in &adapt.content_protection {
                let lower = cp.scheme_id_uri.to_ascii_lowercase();
                if is_drm_scheme(&lower) && !drm_schemes.contains(&cp.scheme_id_uri) {
                    drm_schemes.push(cp.scheme_id_uri.clone());
                }
            }

            let is_subtitle = adapt.content_type.as_deref() == Some("text")
                || adapt
                    .mime_type
                    .as_deref()
                    .map(|m| m.starts_with("text/") || m.contains("ttml") || m.contains("vtt"))
                    .unwrap_or(false);

            if is_subtitle {
                subtitles.push(SubtitleTrackInfo {
                    language: adapt.lang.clone().unwrap_or_else(|| "und".to_string()),
                    name: adapt.id.clone(),
                    format: adapt.mime_type.clone(),
                    is_auto_generated: false,
                    is_default: false,
                    uri: None,
                });
                continue;
            }

            for rep in &adapt.representations {
                total_reps += 1;
                if total_reps > MAX_DASH_REPRESENTATIONS {
                    return Err(ManifestInspectError::LimitExceeded(format!(
                        "DASH manifest exceeds maximum {} representations",
                        MAX_DASH_REPRESENTATIONS
                    )));
                }

                let eff_base = resolve_effective_base_url(
                    &root_base,
                    &period.base_urls,
                    &adapt.base_urls,
                    &rep.base_urls,
                )
                .map_err(|e| ManifestInspectError::UnsafeExternalUri(e.to_string()))?;
                validate_manifest_uri(&eff_base, policy)?;

                // Validate segmentation bounds and URIs.
                if let Some(ref st) = rep.segment_template {
                    push_unique_mode(
                        &mut segmentation_modes,
                        DashSegmentationMode::SegmentTemplate,
                    );
                    if let Some(ref init_pat) = st.initialization {
                        let sample = init_pat.replace("$RepresentationID$", &rep.id);
                        let init_uri = resolve_dash_url(&eff_base, &sample)
                            .map_err(|e| ManifestInspectError::UnsafeExternalUri(e.to_string()))?;
                        validate_manifest_uri(&init_uri, policy)?;
                    }
                    if let Some(ref tl) = st.timeline {
                        let seg_est: u64 = tl
                            .iter()
                            .map(|s| {
                                if s.r >= 0 {
                                    (s.r as u64).saturating_add(1)
                                } else {
                                    1
                                }
                            })
                            .fold(0u64, |acc, v| acc.saturating_add(v));
                        if seg_est > MAX_DASH_SEGMENTS_INSPECT as u64 {
                            return Err(ManifestInspectError::LimitExceeded(format!(
                                "DASH SegmentTimeline expands to {} segments (max {})",
                                seg_est, MAX_DASH_SEGMENTS_INSPECT
                            )));
                        }
                    }
                } else if let Some(ref sl) = rep.segment_list {
                    push_unique_mode(&mut segmentation_modes, DashSegmentationMode::SegmentList);
                    if sl.segment_urls.len() > MAX_DASH_SEGMENTS_INSPECT {
                        return Err(ManifestInspectError::LimitExceeded(format!(
                            "DASH SegmentList contains {} segments (max {})",
                            sl.segment_urls.len(),
                            MAX_DASH_SEGMENTS_INSPECT
                        )));
                    }
                    if let Some(ref init) = sl.initialization {
                        if let Some(ref src) = init.source_url {
                            let uri = resolve_dash_url(&eff_base, src).map_err(|e| {
                                ManifestInspectError::UnsafeExternalUri(e.to_string())
                            })?;
                            validate_manifest_uri(&uri, policy)?;
                        }
                    }
                    for seg_url in &sl.segment_urls {
                        if let Some(ref m) = seg_url.media {
                            let uri = resolve_dash_url(&eff_base, m).map_err(|e| {
                                ManifestInspectError::UnsafeExternalUri(e.to_string())
                            })?;
                            validate_manifest_uri(&uri, policy)?;
                        }
                    }
                } else if let Some(ref sb) = rep.segment_base {
                    push_unique_mode(&mut segmentation_modes, DashSegmentationMode::SegmentBase);
                    if let Some(ref init) = sb.initialization {
                        if let Some(ref src) = init.source_url {
                            let uri = resolve_dash_url(&eff_base, src).map_err(|e| {
                                ManifestInspectError::UnsafeExternalUri(e.to_string())
                            })?;
                            validate_manifest_uri(&uri, policy)?;
                        }
                    }
                }

                let eff_mime = rep
                    .mime_type
                    .as_deref()
                    .or(adapt.mime_type.as_deref())
                    .unwrap_or("");
                let is_video = adapt.content_type.as_deref() == Some("video")
                    || eff_mime.starts_with("video/")
                    || rep.height.is_some();
                let is_audio = !is_video
                    && (adapt.content_type.as_deref() == Some("audio")
                        || eff_mime.starts_with("audio/"));

                if is_video {
                    video_rep_count += 1;
                } else if is_audio {
                    audio_rep_count += 1;
                }

                let rep_id_clean = if rep.id.trim().is_empty() {
                    format!("bw_{}", rep.bandwidth)
                } else {
                    rep.id.trim().to_string()
                };
                let format_id = format!("dash_rep_{}", sanitize_id_token(&rep_id_clean));
                let res_label = if is_video {
                    rep.height
                        .map(|h| format!("{}p", h))
                        .unwrap_or_else(|| format!("Video {}", rep_id_clean))
                } else if is_audio {
                    format!("Audio {}kbps", rep.bandwidth / 1000)
                } else {
                    format!("Track {}", rep_id_clean)
                };

                let container = if eff_mime.contains("webm") {
                    "webm"
                } else if is_audio {
                    "m4a"
                } else {
                    "mp4"
                };

                let drm_blocked = !drm_schemes.is_empty();
                formats.push(NormalizedMediaFormat {
                    format_id,
                    format_note: Some(format!("DASH {}", res_label)),
                    has_video: is_video,
                    has_audio: is_audio,
                    width: rep.width,
                    height: rep.height,
                    resolution_label: res_label,
                    fps: None,
                    vcodec: if is_video { rep.codecs.clone() } else { None },
                    acodec: if is_audio { rep.codecs.clone() } else { None },
                    bitrate_kbps: Some(rep.bandwidth as f64 / 1000.0),
                    container: container.to_string(),
                    protocol: "mpd".to_string(),
                    size: ResourceSize::Unknown,
                    audio_language: if is_audio { adapt.lang.clone() } else { None },
                    audio_group_id: adapt.id.clone(),
                    available: !drm_blocked,
                    unavailable_reason: if drm_blocked {
                        Some("DRM-protected representation".to_string())
                    } else {
                        None
                    },
                    tool_dependencies: vec![ExternalToolRequirement::Ffmpeg],
                    requires_mux: is_video && audio_rep_count > 0,
                    resolved_uri: Some(eff_base),
                });
            }
        }
    }

    // Backfill requires_mux for video representations if audio AdaptationSet appeared after video.
    if audio_rep_count > 0 {
        for f in &mut formats {
            if f.has_video && !f.has_audio {
                f.requires_mux = true;
            }
        }
    }

    let (kind, live_status, resume_capability) = if mpd.is_dynamic {
        (
            DashPresentationKind::Dynamic,
            LiveStatus::LiveNow,
            ResumeCapability::NotSupported,
        )
    } else {
        (
            DashPresentationKind::Static,
            LiveStatus::Vod,
            ResumeCapability::SegmentCheckpoint,
        )
    };

    Ok(DashManifestInspection {
        kind,
        live_status,
        resume_capability,
        period_count: mpd.periods.len(),
        adaptation_set_count,
        video_representation_count: video_rep_count,
        audio_representation_count: audio_rep_count,
        segmentation_modes,
        duration_secs: mpd.media_presentation_duration,
        drm_protected: !drm_schemes.is_empty(),
        drm_schemes,
        formats,
        subtitles,
    })
}

fn extract_hls_subtitles(
    content: &str,
    base_url: &str,
    policy: UrlSecurityPolicy,
) -> Result<Vec<SubtitleTrackInfo>, ManifestInspectError> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = parse_attributes(rest);
            let media_type = attrs.get("TYPE").map(String::as_str).unwrap_or("");
            if media_type.eq_ignore_ascii_case("SUBTITLES") {
                let uri = match attrs.get("URI") {
                    Some(u) if !u.is_empty() => {
                        let resolved = resolve_url(base_url, u)
                            .map_err(|e| ManifestInspectError::UnsafeExternalUri(e.to_string()))?;
                        validate_manifest_uri(&resolved, policy)?;
                        Some(resolved)
                    }
                    _ => None,
                };
                out.push(SubtitleTrackInfo {
                    language: attrs
                        .get("LANGUAGE")
                        .cloned()
                        .unwrap_or_else(|| "und".to_string()),
                    name: attrs.get("NAME").cloned(),
                    format: Some("vtt".to_string()),
                    is_auto_generated: false,
                    is_default: attrs
                        .get("DEFAULT")
                        .map(|v| v.eq_ignore_ascii_case("YES"))
                        .unwrap_or(false),
                    uri,
                });
            }
        }
    }
    Ok(out)
}

fn split_hls_codecs(codecs: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(raw) = codecs else {
        return (None, None);
    };
    let mut vcodec = None;
    let mut acodec = None;
    for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = part.to_ascii_lowercase();
        if lower.starts_with("mp4a")
            || lower.starts_with("ac-3")
            || lower.starts_with("ec-3")
            || lower.starts_with("opus")
            || lower.starts_with("flac")
        {
            acodec = Some(part.to_string());
        } else {
            vcodec = Some(part.to_string());
        }
    }
    (vcodec, acodec)
}

fn stable_hls_variant_id(bandwidth: u64, resolution: Option<(u32, u32)>, uri: &str) -> String {
    let hash = short_hash8(uri);
    match resolution {
        Some((w, h)) => format!("hls_{}x{}_bw{}_{}", w, h, bandwidth, hash),
        None => format!("hls_bw{}_{}", bandwidth, hash),
    }
}

fn short_hash8(input: &str) -> String {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    let full = hex::encode(h.finalize());
    full[..8].to_string()
}

fn sanitize_id_token(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if clean.is_empty() {
        "track".to_string()
    } else {
        clean
    }
}

fn is_drm_scheme(lower_uri: &str) -> bool {
    lower_uri.contains("edef8ba9-79d6-4ace-a3c8-27dcd51d21ed") // Widevine
        || lower_uri.contains("9a04f079-9840-4286-ab92-e65be0885f95") // PlayReady
        || lower_uri.contains("94ce86fb-07ff-4f43-adb8-93d2fa968ca2") // FairPlay
        || lower_uri.contains("widevine")
        || lower_uri.contains("playready")
        || lower_uri.contains("fairplay")
        || lower_uri.contains("mp4protection")
}

fn push_unique_mode(list: &mut Vec<DashSegmentationMode>, mode: DashSegmentationMode) {
    if !list.contains(&mode) {
        list.push(mode);
    }
}
