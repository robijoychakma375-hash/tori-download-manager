use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::v2::capabilities::{ExternalToolRequirement, ResourceSize, ResumeCapability};
use crate::v2::discovery::{DiscoveryMetadata, DiscoveryResult, MediaResourceKind};
use crate::v2::error::V2Error;
use crate::v2::format::validate_stable_format_id;
use crate::v2::output::ToolCapabilitiesSnapshot;
use crate::v2::security::redact_sensitive_text;
use crate::v2::source::SourceIdentity;
use crate::v2::streaming::{LiveStatus, NormalizedMediaFormat, SubtitleTrackInfo};

/// Schema version for `NormalizedFormatCatalog` and Gate 38.3 selection snapshots.
pub const FORMAT_CATALOG_SCHEMA_VERSION: u32 = 3;

/// Hard upper bound on normalized formats retained in a single catalog (Phase 12 / `FMT-11` / `SEC3-06`).
pub const MAX_CATALOG_FORMATS: usize = 2_048;

/// Maximum safe length for codec, container, language, or note tokens.
pub const MAX_CODEC_TOKEN_LEN: usize = 64;
pub const MAX_CONTAINER_TOKEN_LEN: usize = 32;
pub const MAX_TEXT_FIELD_LEN: usize = 512;

/// Provenance of a format entry within `NormalizedFormatCatalog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatSourceKind {
    YtDlp,
    DirectHttp,
    HlsVariant,
    HlsAudioRendition,
    DashRepresentation,
    LiveStream,
}

impl FormatSourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::YtDlp => "yt_dlp",
            Self::DirectHttp => "direct_http",
            Self::HlsVariant => "hls_variant",
            Self::HlsAudioRendition => "hls_audio_rendition",
            Self::DashRepresentation => "dash_representation",
            Self::LiveStream => "live_stream",
        }
    }
}

/// Explicit stream capability taxonomy (never conflates video-only with progressive A/V).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatMediaKind {
    ProgressiveVideoAudio,
    VideoOnly,
    AudioOnly,
    DirectPayload,
    Unknown,
}

/// Normalized video codec family parsed strictly from explicit source `vcodec` metadata.
/// NEVER inferred from a container file extension alone.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodecFamily {
    Av1,
    Vp9,
    Hevc,
    H264,
    Vp8,
    Mpeg4,
    Theora,
    Unknown(String),
}

impl VideoCodecFamily {
    /// Parses a raw video codec token into a normalized family while rejecting
    /// malicious characters, control characters, CLI flag injection, or oversized strings.
    pub fn parse_validated(raw: &str) -> Result<Option<Self>, V2Error> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        validate_codec_token(trimmed, "vcodec")?;
        let lower = trimmed.to_ascii_lowercase();
        let family = if lower.starts_with("av01") || lower == "av1" {
            Self::Av1
        } else if lower.starts_with("vp9") || lower.starts_with("vp09") {
            Self::Vp9
        } else if lower.starts_with("vp8") || lower.starts_with("vp08") {
            Self::Vp8
        } else if lower.starts_with("hev")
            || lower.starts_with("hvc")
            || lower.starts_with("h265")
            || lower.starts_with("h.265")
            || lower == "hevc"
        {
            Self::Hevc
        } else if lower.starts_with("avc")
            || lower.starts_with("h264")
            || lower.starts_with("h.264")
            || lower == "x264"
        {
            Self::H264
        } else if lower.starts_with("mp4v") || lower == "mpeg4" {
            Self::Mpeg4
        } else if lower.starts_with("theora") {
            Self::Theora
        } else {
            Self::Unknown(lower)
        };
        Ok(Some(family))
    }

    pub fn canonical_name(&self) -> &str {
        match self {
            Self::Av1 => "av1",
            Self::Vp9 => "vp9",
            Self::Hevc => "hevc",
            Self::H264 => "h264",
            Self::Vp8 => "vp8",
            Self::Mpeg4 => "mpeg4",
            Self::Theora => "theora",
            Self::Unknown(s) => s.as_str(),
        }
    }

    pub fn is_known_standard(&self) -> bool {
        !matches!(self, Self::Unknown(_))
    }
}

/// Normalized audio codec family parsed strictly from explicit source `acodec` metadata.
/// NEVER inferred from a container file extension alone.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioCodecFamily {
    Flac,
    Alac,
    Pcm,
    Opus,
    Aac,
    Vorbis,
    Eac3,
    Ac3,
    Mp3,
    Unknown(String),
}

impl AudioCodecFamily {
    /// Parses a raw audio codec token into a normalized family while rejecting
    /// malicious characters, control characters, CLI flag injection, or oversized strings.
    pub fn parse_validated(raw: &str) -> Result<Option<Self>, V2Error> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        validate_codec_token(trimmed, "acodec")?;
        let lower = trimmed.to_ascii_lowercase();
        let family = if lower.starts_with("opus") {
            Self::Opus
        } else if lower.starts_with("mp4a")
            || lower == "aac"
            || lower.starts_with("aac_")
            || lower.starts_with("aac-")
        {
            Self::Aac
        } else if lower == "mp3" || lower.starts_with("mp4a.40.34") || lower == "libmp3lame" {
            Self::Mp3
        } else if lower == "flac" {
            Self::Flac
        } else if lower == "alac" {
            Self::Alac
        } else if lower.starts_with("vorbis") {
            Self::Vorbis
        } else if lower.starts_with("ec-3") || lower == "eac3" || lower == "ec3" {
            Self::Eac3
        } else if lower.starts_with("ac-3") || lower == "ac3" {
            Self::Ac3
        } else if lower.starts_with("pcm_") || lower == "pcm" || lower == "wav" {
            Self::Pcm
        } else {
            Self::Unknown(lower)
        };
        Ok(Some(family))
    }

    pub fn canonical_name(&self) -> &str {
        match self {
            Self::Flac => "flac",
            Self::Alac => "alac",
            Self::Pcm => "pcm",
            Self::Opus => "opus",
            Self::Aac => "aac",
            Self::Vorbis => "vorbis",
            Self::Eac3 => "eac3",
            Self::Ac3 => "ac3",
            Self::Mp3 => "mp3",
            Self::Unknown(s) => s.as_str(),
        }
    }

    pub const fn is_lossless(&self) -> bool {
        matches!(self, Self::Flac | Self::Alac | Self::Pcm)
    }

    pub const fn is_lossy(&self) -> bool {
        matches!(
            self,
            Self::Opus | Self::Aac | Self::Vorbis | Self::Eac3 | Self::Ac3 | Self::Mp3
        )
    }

    pub fn is_known_standard(&self) -> bool {
        !matches!(self, Self::Unknown(_))
    }

    /// Documented perceptual efficiency weight used ONLY for codec-aware lossy ranking
    /// so lower-bitrate modern codecs (e.g. 128 kbps Opus) are not naively outranked
    /// by less-efficient codecs at identical numeric bitrate (e.g. 128 kbps MP3).
    pub const fn perceptual_efficiency_factor(&self) -> f64 {
        match self {
            Self::Flac | Self::Alac | Self::Pcm => 2.50,
            Self::Opus => 1.45,
            Self::Aac => 1.15,
            Self::Vorbis => 1.15,
            Self::Eac3 => 1.05,
            Self::Ac3 => 0.90,
            Self::Mp3 => 0.85,
            Self::Unknown(_) => 0.50,
        }
    }
}

/// HDR/SDR dynamic range metadata. NEVER claimed without explicit source metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DynamicRange {
    Sdr,
    Hdr10,
    Hdr10Plus,
    Hlg,
    DolbyVision,
}

impl DynamicRange {
    pub fn parse_source(raw: &str) -> Option<Self> {
        let upper = raw.trim().to_ascii_uppercase();
        match upper.as_str() {
            "SDR" => Some(Self::Sdr),
            "HDR10" | "HDR" => Some(Self::Hdr10),
            "HDR10+" | "HDR10PLUS" => Some(Self::Hdr10Plus),
            "HLG" => Some(Self::Hlg),
            "DV" | "DOLBYVISION" | "DOLBY VISION" => Some(Self::DolbyVision),
            _ => None,
        }
    }
}

/// Capability-aware availability status for every catalog format entry (Phase 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum FormatAvailability {
    Available,
    RequiresTool {
        missing_tools: Vec<ExternalToolRequirement>,
        reason: String,
    },
    Unavailable {
        reason: String,
    },
    Unsupported {
        reason: String,
    },
}

impl FormatAvailability {
    pub const fn is_available(&self) -> bool {
        matches!(self, Self::Available)
    }

    pub const fn requires_tool(&self) -> bool {
        matches!(self, Self::RequiresTool { .. })
    }
}

/// Optional source video attributes. Missing fields stay `None` — never fabricated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogVideoMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_vcodec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcodec_family: Option<VideoCodecFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_range: Option<DynamicRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_bitrate_kbps: Option<f64>,
}

/// Optional source audio attributes. Missing language stays `None` — never invented.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogAudioMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_acodec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acodec_family: Option<AudioCodecFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_bitrate_kbps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate_hz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub is_descriptive_commentary: bool,
    pub is_default: bool,
}

/// Single normalized, identity-preserving format entry inside `NormalizedFormatCatalog`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogFormatEntry {
    /// Exact original source-specific format ID (NEVER a UI array index or overwritten label).
    pub source_format_id: String,
    /// Stable composite identity distinguishing e.g. DASH vs yt-dlp formats of identical height.
    pub composite_key: String,
    /// Owning resource identity preventing cross-resource stream pairing (`PAIR-05` / `SEC3-05`).
    pub resource_identity: String,
    pub source_kind: FormatSourceKind,
    pub extractor: String,
    pub media_kind: FormatMediaKind,
    pub container: String,
    pub protocol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<CatalogVideoMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<CatalogAudioMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bitrate_kbps: Option<f64>,
    pub size: ResourceSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_group_id: Option<String>,
    pub availability: FormatAvailability,
    pub drm_protected: bool,
    pub auth_required: bool,
    pub expired: bool,
    pub resume_capability: ResumeCapability,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_dependencies: Vec<ExternalToolRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_note: Option<String>,
}

impl CatalogFormatEntry {
    pub const fn has_video(&self) -> bool {
        matches!(
            self.media_kind,
            FormatMediaKind::ProgressiveVideoAudio | FormatMediaKind::VideoOnly
        )
    }

    pub const fn has_audio(&self) -> bool {
        matches!(
            self.media_kind,
            FormatMediaKind::ProgressiveVideoAudio | FormatMediaKind::AudioOnly
        )
    }

    pub const fn is_video_only(&self) -> bool {
        matches!(self.media_kind, FormatMediaKind::VideoOnly)
    }

    pub const fn is_audio_only(&self) -> bool {
        matches!(self.media_kind, FormatMediaKind::AudioOnly)
    }

    pub const fn is_progressive(&self) -> bool {
        matches!(self.media_kind, FormatMediaKind::ProgressiveVideoAudio)
    }

    pub fn video_height(&self) -> Option<u32> {
        self.video.as_ref().and_then(|v| v.height)
    }

    pub fn video_width(&self) -> Option<u32> {
        self.video.as_ref().and_then(|v| v.width)
    }

    pub fn video_fps(&self) -> Option<f64> {
        self.video.as_ref().and_then(|v| v.fps)
    }

    pub fn video_codec_family(&self) -> Option<&VideoCodecFamily> {
        self.video.as_ref().and_then(|v| v.vcodec_family.as_ref())
    }

    pub fn audio_codec_family(&self) -> Option<&AudioCodecFamily> {
        self.audio.as_ref().and_then(|a| a.acodec_family.as_ref())
    }

    pub fn audio_language(&self) -> Option<&str> {
        self.audio.as_ref().and_then(|a| a.language.as_deref())
    }

    pub fn audio_bitrate_kbps(&self) -> Option<f64> {
        self.audio
            .as_ref()
            .and_then(|a| a.audio_bitrate_kbps)
            .or_else(|| {
                if self.is_audio_only() {
                    self.total_bitrate_kbps
                } else {
                    None
                }
            })
    }

    pub fn video_bitrate_kbps(&self) -> Option<f64> {
        self.video
            .as_ref()
            .and_then(|v| v.video_bitrate_kbps)
            .or(self.total_bitrate_kbps)
    }
}

/// Statistics describing normalization hygiene, deduplication, and boundedness.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogNormalizationStats {
    pub input_count: usize,
    pub accepted_count: usize,
    pub rejected_malformed_count: usize,
    pub deduplicated_count: usize,
    pub truncated_by_bound: bool,
    pub drm_count: usize,
    pub unavailable_count: usize,
    pub requires_tool_count: usize,
}

/// Raw format input used to construct a `NormalizedFormatCatalog` cleanly from
/// discovery outputs, yt-dlp JSON, HLS/DASH manifests, or deterministic synthetic fixtures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawFormatInput {
    pub format_id: String,
    pub source_kind: FormatSourceKind,
    pub extractor: String,
    pub has_video: bool,
    pub has_audio: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub pixel_format: Option<String>,
    pub dynamic_range: Option<String>,
    pub video_bitrate_kbps: Option<f64>,
    pub audio_bitrate_kbps: Option<f64>,
    pub total_bitrate_kbps: Option<f64>,
    pub sample_rate_hz: Option<u32>,
    pub channels: Option<u8>,
    pub channel_layout: Option<String>,
    pub language: Option<String>,
    pub is_descriptive_commentary: bool,
    pub is_default_audio: bool,
    pub container: String,
    pub protocol: String,
    pub size: ResourceSize,
    pub audio_group_id: Option<String>,
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub drm_protected: bool,
    pub auth_required: bool,
    pub expired: bool,
    pub resume_capability: Option<ResumeCapability>,
    pub tool_dependencies: Vec<ExternalToolRequirement>,
    pub format_note: Option<String>,
}

/// Deterministic, bounded, capability-aware format catalog for a single media resource (Phases 1 & 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizedFormatCatalog {
    pub schema_version: u32,
    pub resource_identity: String,
    pub source: SourceIdentity,
    pub resource_kind: MediaResourceKind,
    pub live_status: LiveStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    pub extracted_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extractor_version: Option<String>,
    pub drm_protected: bool,
    pub formats: Vec<CatalogFormatEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<SubtitleTrackInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_languages: Vec<String>,
    pub stats: CatalogNormalizationStats,
}

impl NormalizedFormatCatalog {
    /// Builds a normalized catalog directly from a Gate 38.2 `DiscoveryResult`.
    pub fn from_discovery_result(
        discovery: &DiscoveryResult,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<Self, V2Error> {
        let meta = discovery.metadata.as_ref();
        let resource_identity = compute_resource_identity(&discovery.source, meta);
        let extractor = meta
            .and_then(|m| m.extractor_identity.clone())
            .unwrap_or_else(|| "unknown".to_string());
        let raw_inputs: Vec<RawFormatInput> = discovery
            .formats
            .iter()
            .map(|f| {
                raw_input_from_normalized_media_format(
                    f,
                    discovery.resource_kind,
                    &extractor,
                    discovery.capabilities.resume_capability,
                    discovery.capabilities.drm_protected,
                )
            })
            .collect();

        Self::build(
            resource_identity,
            discovery.source.clone(),
            discovery.resource_kind,
            discovery.live_status,
            meta.and_then(|m| m.title.clone()),
            meta.and_then(|m| m.duration_secs),
            meta.map(|m| m.extracted_at).unwrap_or_else(Utc::now),
            meta.and_then(|m| m.extractor_version.clone()),
            discovery.capabilities.drm_protected,
            meta.map(|m| m.subtitles.clone()).unwrap_or_default(),
            &raw_inputs,
            tools,
        )
    }

    /// Builds a normalized catalog directly from raw `yt-dlp --dump-single-json` output,
    /// extracting richer audio/video attributes (`asr`, `audio_channels`, `dynamic_range`,
    /// `language_preference`, commentary indicators, `vbr`/`abr`) without fabricating missing fields.
    pub fn from_ytdlp_json(
        json: &serde_json::Value,
        source: SourceIdentity,
        resource_kind: MediaResourceKind,
        live_status: LiveStatus,
        extractor_version: Option<String>,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<Self, V2Error> {
        let extractor = json
            .get("extractor")
            .and_then(|v| v.as_str())
            .unwrap_or("yt-dlp")
            .to_string();
        let title = json
            .get("title")
            .and_then(|v| v.as_str())
            .map(|s| sanitize_metadata_text(s, MAX_TEXT_FIELD_LEN))
            .filter(|s| !s.is_empty());
        let duration_secs = json
            .get("duration")
            .and_then(|v| v.as_f64())
            .filter(|d| d.is_finite() && *d >= 0.0);
        let media_id = json
            .get("id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .or_else(|| source.external_id.clone());

        let mut source_with_id = source;
        if source_with_id.external_id.is_none() {
            source_with_id.external_id = media_id;
        }
        let resource_identity = compute_resource_identity(&source_with_id, None);

        let raw_formats = json
            .get("formats")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut inputs = Vec::with_capacity(raw_formats.len().min(MAX_CATALOG_FORMATS + 1));
        for rf in &raw_formats {
            let Some(fmt_id) = rf.get("format_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let format_note = rf
                .get("format_note")
                .and_then(|v| v.as_str())
                .map(|s| sanitize_metadata_text(s, MAX_TEXT_FIELD_LEN))
                .filter(|s| !s.is_empty());
            let vcodec = rf
                .get("vcodec")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("none"))
                .map(ToString::to_string);
            let acodec = rf
                .get("acodec")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("none"))
                .map(ToString::to_string);

            let width = rf
                .get("width")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0);
            let height = rf
                .get("height")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0);
            let abr = rf
                .get("abr")
                .and_then(|v| v.as_f64())
                .filter(|b| b.is_finite() && *b > 0.0);
            let vbr = rf
                .get("vbr")
                .and_then(|v| v.as_f64())
                .filter(|b| b.is_finite() && *b > 0.0);
            let tbr = rf
                .get("tbr")
                .and_then(|v| v.as_f64())
                .filter(|b| b.is_finite() && *b > 0.0);
            let channels = rf
                .get("audio_channels")
                .and_then(|v| v.as_u64())
                .and_then(|n| u8::try_from(n).ok())
                .filter(|&n| n > 0);
            let sample_rate_hz = rf
                .get("asr")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0);

            let has_video = vcodec.is_some() || height.is_some();
            let has_audio = acodec.is_some() || abr.is_some() || channels.is_some();
            if !has_video && !has_audio {
                continue;
            }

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

            let container = rf
                .get("ext")
                .and_then(|v| v.as_str())
                .unwrap_or("mp4")
                .to_string();
            let protocol = rf
                .get("protocol")
                .and_then(|v| v.as_str())
                .unwrap_or("https")
                .to_string();

            let language = rf
                .get("language")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let lang_pref = rf
                .get("language_preference")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let is_default_audio = rf
                .get("is_default")
                .and_then(|v| v.as_bool())
                .unwrap_or(lang_pref > 0);
            let is_descriptive_commentary = detect_descriptive_commentary(
                format_note.as_deref(),
                rf.get("format").and_then(|v| v.as_str()),
            );
            let drm_protected = rf.get("has_drm").and_then(|v| v.as_bool()).unwrap_or(false);

            let mut deps = vec![ExternalToolRequirement::YtDlp];
            if (has_video && !has_audio)
                || protocol.to_ascii_lowercase().contains("m3u8")
                || protocol.to_ascii_lowercase().contains("dash")
            {
                deps.push(ExternalToolRequirement::Ffmpeg);
            }

            inputs.push(RawFormatInput {
                format_id: fmt_id.to_string(),
                source_kind: if live_status == LiveStatus::LiveNow {
                    FormatSourceKind::LiveStream
                } else {
                    FormatSourceKind::YtDlp
                },
                extractor: extractor.clone(),
                has_video,
                has_audio,
                width,
                height,
                fps: rf
                    .get("fps")
                    .and_then(|v| v.as_f64())
                    .filter(|f| f.is_finite() && *f > 0.0),
                vcodec,
                acodec,
                pixel_format: rf
                    .get("pix_fmt")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                dynamic_range: rf
                    .get("dynamic_range")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string),
                video_bitrate_kbps: vbr,
                audio_bitrate_kbps: abr,
                total_bitrate_kbps: tbr,
                sample_rate_hz,
                channels,
                channel_layout: infer_channel_layout_from_count(channels),
                language,
                is_descriptive_commentary,
                is_default_audio,
                container,
                protocol,
                size,
                audio_group_id: None,
                available: !drm_protected,
                unavailable_reason: if drm_protected {
                    Some("DRM-protected format".to_string())
                } else {
                    None
                },
                drm_protected,
                auth_required: false,
                expired: false,
                resume_capability: None,
                tool_dependencies: deps,
                format_note,
            });
        }

        let top_drm = json
            .get("has_drm")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || (!inputs.is_empty() && inputs.iter().all(|i| i.drm_protected));

        Self::build(
            resource_identity,
            source_with_id,
            resource_kind,
            live_status,
            title,
            duration_secs,
            Utc::now(),
            extractor_version,
            top_drm,
            Vec::new(),
            &inputs,
            tools,
        )
    }

    /// Builds a bounded, deduplicated, deterministically sorted `NormalizedFormatCatalog`
    /// from typed `RawFormatInput` entries.
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        resource_identity: String,
        source: SourceIdentity,
        resource_kind: MediaResourceKind,
        live_status: LiveStatus,
        title: Option<String>,
        duration_secs: Option<f64>,
        extracted_at: DateTime<Utc>,
        extractor_version: Option<String>,
        catalog_drm_protected: bool,
        subtitles: Vec<SubtitleTrackInfo>,
        inputs: &[RawFormatInput],
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<Self, V2Error> {
        if resource_identity.trim().is_empty() {
            return Err(V2Error::InputValidation(
                "resource_identity must not be empty".to_string(),
            ));
        }

        let mut stats = CatalogNormalizationStats {
            input_count: inputs.len(),
            ..Default::default()
        };

        let mut dedup_map: HashMap<String, CatalogFormatEntry> =
            HashMap::with_capacity(inputs.len().min(MAX_CATALOG_FORMATS));

        for raw in inputs {
            let normalized = match normalize_single_raw_input(
                raw,
                &resource_identity,
                source.platform.as_deref(),
                live_status,
                catalog_drm_protected,
                tools,
            ) {
                Ok(entry) => entry,
                Err(_) => {
                    stats.rejected_malformed_count += 1;
                    continue;
                }
            };

            if let Some(existing) = dedup_map.get(&normalized.composite_key) {
                stats.deduplicated_count += 1;
                if should_replace_duplicate(existing, &normalized) {
                    dedup_map.insert(normalized.composite_key.clone(), normalized);
                }
            } else {
                dedup_map.insert(normalized.composite_key.clone(), normalized);
            }
        }

        let mut entries: Vec<CatalogFormatEntry> = dedup_map.into_values().collect();
        sort_catalog_entries_deterministic(&mut entries);

        if entries.len() > MAX_CATALOG_FORMATS {
            entries.truncate(MAX_CATALOG_FORMATS);
            stats.truncated_by_bound = true;
        }

        let mut audio_lang_set: BTreeMap<String, String> = BTreeMap::new();
        for e in &entries {
            if e.drm_protected {
                stats.drm_count += 1;
            }
            match &e.availability {
                FormatAvailability::RequiresTool { .. } => stats.requires_tool_count += 1,
                FormatAvailability::Unavailable { .. } | FormatAvailability::Unsupported { .. } => {
                    stats.unavailable_count += 1;
                }
                FormatAvailability::Available => {}
            }
            if let Some(lang) = e.audio_language() {
                let norm = lang.trim().to_ascii_lowercase();
                audio_lang_set
                    .entry(norm)
                    .or_insert_with(|| lang.to_string());
            }
        }
        stats.accepted_count = entries.len();

        let drm_protected = catalog_drm_protected
            || (!entries.is_empty() && entries.iter().all(|e| e.drm_protected));

        Ok(Self {
            schema_version: FORMAT_CATALOG_SCHEMA_VERSION,
            resource_identity,
            source,
            resource_kind,
            live_status,
            title: title
                .map(|t| sanitize_metadata_text(&t, MAX_TEXT_FIELD_LEN))
                .filter(|t| !t.is_empty()),
            duration_secs: duration_secs.filter(|d| d.is_finite() && *d >= 0.0),
            extracted_at,
            extractor_version,
            drm_protected,
            formats: entries,
            subtitles,
            audio_languages: audio_lang_set.into_values().collect(),
            stats,
        })
    }

    pub fn find_by_source_id(&self, source_format_id: &str) -> Option<&CatalogFormatEntry> {
        self.formats
            .iter()
            .find(|f| f.source_format_id == source_format_id)
    }

    pub fn find_by_composite_key(&self, composite_key: &str) -> Option<&CatalogFormatEntry> {
        self.formats
            .iter()
            .find(|f| f.composite_key == composite_key)
    }

    pub fn video_entries(&self) -> impl Iterator<Item = &CatalogFormatEntry> {
        self.formats.iter().filter(|f| f.has_video())
    }

    pub fn audio_entries(&self) -> impl Iterator<Item = &CatalogFormatEntry> {
        self.formats.iter().filter(|f| f.has_audio())
    }

    pub fn audio_only_entries(&self) -> impl Iterator<Item = &CatalogFormatEntry> {
        self.formats.iter().filter(|f| f.is_audio_only())
    }

    /// Returns distinct available video heights in descending order (never fabricated).
    pub fn available_video_heights(&self) -> Vec<u32> {
        let mut heights: Vec<u32> = self
            .formats
            .iter()
            .filter(|f| f.has_video() && f.availability.is_available())
            .filter_map(|f| f.video_height())
            .collect();
        heights.sort_unstable_by(|a, b| b.cmp(a));
        heights.dedup();
        heights
    }
}

/// Computes a deterministic, collision-resistant resource identity string.
pub fn compute_resource_identity(
    source: &SourceIdentity,
    meta: Option<&DiscoveryMetadata>,
) -> String {
    let platform = source
        .platform
        .as_deref()
        .or_else(|| meta.and_then(|m| m.source_platform.as_deref()))
        .unwrap_or("generic")
        .trim()
        .to_ascii_lowercase();
    if let Some(ext_id) = source
        .external_id
        .as_deref()
        .or_else(|| meta.and_then(|m| m.media_id.as_deref()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("{}:{}", platform, ext_id);
    }
    let mut h = Sha256::new();
    h.update(source.canonical_url.as_bytes());
    format!("{}:url_{}", platform, &hex::encode(h.finalize())[..20])
}

/// Builds a stable, source-scoped composite key preserving exact `source_format_id`.
pub fn build_format_composite_key(
    platform: Option<&str>,
    extractor: &str,
    source_kind: FormatSourceKind,
    protocol: &str,
    source_format_id: &str,
) -> String {
    let p = sanitize_key_component(platform.unwrap_or("generic"));
    let e = sanitize_key_component(extractor);
    let proto = sanitize_key_component(protocol);
    format!(
        "{}:{}:{}:{}:{}",
        p,
        e,
        source_kind.as_str(),
        proto,
        source_format_id
    )
}

/// Validates codec name tokens against CLI injection, control chars, shell metacharacters, and excessive length.
pub fn validate_codec_token(token: &str, field_name: &str) -> Result<(), V2Error> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err(V2Error::InputValidation(format!(
            "{} must not be empty",
            field_name
        )));
    }
    if trimmed.len() > MAX_CODEC_TOKEN_LEN {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "{} exceeds maximum length of {} characters",
            field_name, MAX_CODEC_TOKEN_LEN
        )));
    }
    if trimmed.starts_with('-') {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "{} must not start with '-' (CLI flag injection rejected)",
            field_name
        )));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | ' '))
    {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "{} '{}' contains disallowed characters",
            field_name,
            redact_sensitive_text(trimmed)
        )));
    }
    Ok(())
}

/// Validates container extension tokens strictly against injection and control chars.
pub fn validate_container_token(token: &str) -> Result<String, V2Error> {
    let trimmed = token.trim().trim_start_matches('.');
    if trimmed.is_empty() || trimmed.len() > MAX_CONTAINER_TOKEN_LEN {
        return Err(V2Error::SecurityPolicyRejected(
            "container token must be 1..=32 ASCII alphanumeric characters".to_string(),
        ));
    }
    if trimmed.starts_with('-')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "container token '{}' contains disallowed characters",
            redact_sensitive_text(trimmed)
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Checked resource size addition that rejects arithmetic overflow (`SEC3-08`) and
/// NEVER claims `ResourceSize::Exact` when muxing or transcode overhead alters final output bytes.
pub fn checked_combine_sizes(
    first: ResourceSize,
    second: ResourceSize,
    has_mux_or_transcode_overhead: bool,
) -> Result<ResourceSize, V2Error> {
    match (first, second) {
        (ResourceSize::Exact(a), ResourceSize::Exact(b)) => {
            let sum = a.checked_add(b).ok_or_else(|| {
                V2Error::InputValidation(
                    "integer overflow while combining stream sizes".to_string(),
                )
            })?;
            if has_mux_or_transcode_overhead {
                Ok(ResourceSize::Estimated(sum))
            } else {
                Ok(ResourceSize::Exact(sum))
            }
        }
        (
            ResourceSize::Exact(a) | ResourceSize::Estimated(a),
            ResourceSize::Exact(b) | ResourceSize::Estimated(b),
        ) => {
            let sum = a.checked_add(b).ok_or_else(|| {
                V2Error::InputValidation(
                    "integer overflow while combining stream sizes".to_string(),
                )
            })?;
            Ok(ResourceSize::Estimated(sum))
        }
        _ => Ok(ResourceSize::Unknown),
    }
}

/// Checked converted output size estimation from duration and target bitrate in kbps.
/// Always returns `ResourceSize::Estimated` or `ResourceSize::Unknown` (NEVER `Exact`!).
pub fn checked_estimate_bitrate_size(
    duration_secs: Option<f64>,
    target_bitrate_kbps: Option<u32>,
) -> Result<ResourceSize, V2Error> {
    let (Some(dur), Some(kbps)) = (duration_secs, target_bitrate_kbps) else {
        return Ok(ResourceSize::Unknown);
    };
    if !dur.is_finite() || dur <= 0.0 || kbps == 0 {
        return Ok(ResourceSize::Unknown);
    }
    let bytes_per_sec = (u64::from(kbps))
        .checked_mul(1_000)
        .map(|bits| bits / 8)
        .ok_or_else(|| {
            V2Error::InputValidation("integer overflow in bitrate size estimation".to_string())
        })?;
    let dur_ceil = dur.ceil();
    if dur_ceil > (u64::MAX as f64) {
        return Err(V2Error::InputValidation(
            "duration overflow in bitrate size estimation".to_string(),
        ));
    }
    let est = bytes_per_sec.checked_mul(dur_ceil as u64).ok_or_else(|| {
        V2Error::InputValidation("integer overflow in estimated output size".to_string())
    })?;
    if est == 0 {
        Ok(ResourceSize::Unknown)
    } else {
        Ok(ResourceSize::Estimated(est))
    }
}

/// Strips control/BiDi characters and redacts potential credential tokens from metadata text.
pub fn sanitize_metadata_text(raw: &str, max_len: usize) -> String {
    let needs_redaction = raw.contains("://")
        || raw.contains('@')
        || raw.contains('=')
        || raw.contains('?')
        || raw.contains(':')
        || raw.len() > 96;
    let source: std::borrow::Cow<'_, str> = if needs_redaction {
        std::borrow::Cow::Owned(redact_sensitive_text(raw))
    } else {
        std::borrow::Cow::Borrowed(raw)
    };
    let mut cleaned = String::with_capacity(source.len().min(max_len));
    let mut count = 0usize;
    for c in source.chars() {
        if count >= max_len {
            break;
        }
        if !c.is_control()
            && !matches!(
                c,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
        {
            cleaned.push(c);
            count += 1;
        }
    }
    let trimmed = cleaned.trim();
    if trimmed.len() == cleaned.len() {
        cleaned
    } else {
        trimmed.to_string()
    }
}

/// Deterministic, input-order-independent catalog sort (`FMT-09`, `FMT-12`, Phase 15 Bench 9).
pub fn sort_catalog_entries_deterministic(entries: &mut [CatalogFormatEntry]) {
    entries.sort_by(compare_catalog_entries);
}

fn compare_catalog_entries(a: &CatalogFormatEntry, b: &CatalogFormatEntry) -> Ordering {
    // 1. Available entries first, then RequiresTool, Unavailable, Unsupported.
    availability_sort_rank(&a.availability)
        .cmp(&availability_sort_rank(&b.availability))
        // 2. Media kind grouping: Progressive -> VideoOnly -> AudioOnly -> Direct -> Unknown.
        .then_with(|| a.media_kind.cmp(&b.media_kind))
        // 3. Higher video height descending.
        .then_with(|| {
            b.video_height()
                .unwrap_or(0)
                .cmp(&a.video_height().unwrap_or(0))
        })
        // 4. Higher FPS descending (quantized to integer hundredths to avoid NaN instability).
        .then_with(|| quantize_f64(b.video_fps()).cmp(&quantize_f64(a.video_fps())))
        // 5. Higher bitrate descending.
        .then_with(|| {
            quantize_f64(b.total_bitrate_kbps.or_else(|| b.audio_bitrate_kbps())).cmp(
                &quantize_f64(a.total_bitrate_kbps.or_else(|| a.audio_bitrate_kbps())),
            )
        })
        // 6. Final deterministic tie-breakers: composite key then exact source_format_id.
        .then_with(|| a.composite_key.cmp(&b.composite_key))
        .then_with(|| a.source_format_id.cmp(&b.source_format_id))
}

fn availability_sort_rank(av: &FormatAvailability) -> u8 {
    match av {
        FormatAvailability::Available => 0,
        FormatAvailability::RequiresTool { .. } => 1,
        FormatAvailability::Unavailable { .. } => 2,
        FormatAvailability::Unsupported { .. } => 3,
    }
}

fn quantize_f64(v: Option<f64>) -> u64 {
    match v {
        Some(n) if n.is_finite() && n > 0.0 => (n * 100.0).round().min(u64::MAX as f64) as u64,
        _ => 0,
    }
}

fn normalize_single_raw_input(
    raw: &RawFormatInput,
    resource_identity: &str,
    platform: Option<&str>,
    live_status: LiveStatus,
    catalog_drm_protected: bool,
    tools: &ToolCapabilitiesSnapshot,
) -> Result<CatalogFormatEntry, V2Error> {
    validate_stable_format_id(&raw.format_id)?;
    let source_format_id = raw.format_id.trim().to_string();
    let container = validate_container_token(&raw.container)?;
    let protocol = validate_container_token(&raw.protocol)?;

    // Validate video/audio codecs strictly when present (never inferred from container!).
    let vcodec_family = match raw.vcodec.as_deref() {
        Some(vc) => VideoCodecFamily::parse_validated(vc)?,
        None => None,
    };
    let acodec_family = match raw.acodec.as_deref() {
        Some(ac) => AudioCodecFamily::parse_validated(ac)?,
        None => None,
    };

    if let Some(ref pf) = raw.pixel_format {
        validate_codec_token(pf, "pixel_format")?;
    }

    // Reject impossible/NaN numeric values without fabricating replacements.
    if let Some(fps) = raw.fps {
        if !fps.is_finite() || fps <= 0.0 || fps > 1000.0 {
            return Err(V2Error::InputValidation(
                "invalid non-finite or out-of-range fps".to_string(),
            ));
        }
    }
    if let Some(br) = raw.total_bitrate_kbps {
        if !br.is_finite() || br < 0.0 {
            return Err(V2Error::InputValidation(
                "invalid negative or non-finite total_bitrate_kbps".to_string(),
            ));
        }
    }
    if let Some(br) = raw.video_bitrate_kbps {
        if !br.is_finite() || br < 0.0 {
            return Err(V2Error::InputValidation(
                "invalid negative or non-finite video_bitrate_kbps".to_string(),
            ));
        }
    }
    if let Some(br) = raw.audio_bitrate_kbps {
        if !br.is_finite() || br < 0.0 {
            return Err(V2Error::InputValidation(
                "invalid negative or non-finite audio_bitrate_kbps".to_string(),
            ));
        }
    }

    // Validate language token if provided (never invent language!).
    let language = match raw
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(lang) => {
            if lang.len() > 32
                || !lang
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            {
                return Err(V2Error::InputValidation(
                    "invalid language tag characters".to_string(),
                ));
            }
            Some(lang.to_string())
        }
        None => None,
    };

    let media_kind = match (raw.has_video, raw.has_audio, raw.source_kind) {
        (true, true, _) => FormatMediaKind::ProgressiveVideoAudio,
        (true, false, _) => FormatMediaKind::VideoOnly,
        (false, true, _) => FormatMediaKind::AudioOnly,
        (false, false, FormatSourceKind::DirectHttp) => FormatMediaKind::DirectPayload,
        (false, false, _) => {
            return Err(V2Error::InputValidation(
                "format entry has neither video nor audio capability".to_string(),
            ));
        }
    };

    let video = if raw.has_video {
        let display_resolution = match (raw.width, raw.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some(format!("{}x{}", w, h)),
            (_, Some(h)) if h > 0 => Some(format!("{}p", h)),
            _ => None,
        };
        Some(CatalogVideoMetadata {
            width: raw.width.filter(|&w| w > 0),
            height: raw.height.filter(|&h| h > 0),
            display_resolution,
            fps: raw.fps,
            raw_vcodec: raw
                .vcodec
                .as_ref()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none")),
            vcodec_family,
            pixel_format: raw
                .pixel_format
                .as_ref()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            dynamic_range: raw
                .dynamic_range
                .as_deref()
                .and_then(DynamicRange::parse_source),
            video_bitrate_kbps: raw.video_bitrate_kbps.filter(|&b| b > 0.0),
        })
    } else {
        None
    };

    let audio = if raw.has_audio {
        Some(CatalogAudioMetadata {
            raw_acodec: raw
                .acodec
                .as_ref()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none")),
            acodec_family,
            audio_bitrate_kbps: raw.audio_bitrate_kbps.filter(|&b| b > 0.0),
            sample_rate_hz: raw.sample_rate_hz.filter(|&s| s > 0),
            channels: raw.channels.filter(|&c| c > 0),
            channel_layout: raw
                .channel_layout
                .as_deref()
                .map(|s| sanitize_metadata_text(s, 32))
                .filter(|s| !s.is_empty())
                .or_else(|| infer_channel_layout_from_count(raw.channels)),
            language,
            is_descriptive_commentary: raw.is_descriptive_commentary,
            is_default: raw.is_default_audio,
        })
    } else {
        None
    };

    // Never turn an unknown size or Exact(0) into a fake exact byte count.
    let size = match raw.size {
        ResourceSize::Exact(0) => ResourceSize::Unknown,
        ResourceSize::Estimated(0) => ResourceSize::Unknown,
        other => other,
    };

    let drm_protected = raw.drm_protected || catalog_drm_protected;
    let resume_capability = raw
        .resume_capability
        .unwrap_or_else(|| infer_honest_resume_capability(raw.source_kind, &protocol, live_status));

    // Evaluate capability-aware availability (Phase 2).
    let availability = evaluate_format_availability(
        raw,
        drm_protected,
        live_status,
        &raw.tool_dependencies,
        tools,
    );

    let composite_key = build_format_composite_key(
        platform,
        &raw.extractor,
        raw.source_kind,
        &protocol,
        &source_format_id,
    );

    Ok(CatalogFormatEntry {
        source_format_id,
        composite_key,
        resource_identity: resource_identity.to_string(),
        source_kind: raw.source_kind,
        extractor: sanitize_metadata_text(&raw.extractor, 64),
        media_kind,
        container,
        protocol,
        video,
        audio,
        total_bitrate_kbps: raw.total_bitrate_kbps.filter(|&b| b > 0.0),
        size,
        audio_group_id: raw
            .audio_group_id
            .as_deref()
            .map(|s| sanitize_metadata_text(s, 128))
            .filter(|s| !s.is_empty()),
        availability,
        drm_protected,
        auth_required: raw.auth_required,
        expired: raw.expired,
        resume_capability,
        tool_dependencies: raw.tool_dependencies.clone(),
        format_note: raw
            .format_note
            .as_deref()
            .map(|s| sanitize_metadata_text(s, MAX_TEXT_FIELD_LEN))
            .filter(|s| !s.is_empty()),
    })
}

fn evaluate_format_availability(
    raw: &RawFormatInput,
    drm_protected: bool,
    live_status: LiveStatus,
    deps: &[ExternalToolRequirement],
    tools: &ToolCapabilitiesSnapshot,
) -> FormatAvailability {
    if drm_protected {
        return FormatAvailability::Unsupported {
            reason: "Stream is DRM-protected; TORI does not bypass DRM or access controls."
                .to_string(),
        };
    }
    if live_status == LiveStatus::Upcoming {
        return FormatAvailability::Unavailable {
            reason: "Scheduled upcoming live stream has not started yet.".to_string(),
        };
    }
    if raw.auth_required {
        return FormatAvailability::Unavailable {
            reason: "Stream requires platform authentication or authorization.".to_string(),
        };
    }
    if raw.expired {
        return FormatAvailability::Unavailable {
            reason: "Format URL or discovery metadata has expired; refresh metadata required."
                .to_string(),
        };
    }
    if !raw.available {
        return FormatAvailability::Unavailable {
            reason: raw
                .unavailable_reason
                .as_deref()
                .map(|r| sanitize_metadata_text(r, MAX_TEXT_FIELD_LEN))
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| "Source marked format unavailable.".to_string()),
        };
    }

    // Check required trusted tools.
    let mut missing = Vec::new();
    for &req in deps {
        if !tools.is_tool_trusted_and_available(req) && !missing.contains(&req) {
            missing.push(req);
        }
    }
    if !missing.is_empty() {
        return FormatAvailability::RequiresTool {
            reason: format!("Missing or untrusted required tool(s): {:?}", missing),
            missing_tools: missing,
        };
    }

    FormatAvailability::Available
}

fn infer_honest_resume_capability(
    source_kind: FormatSourceKind,
    _protocol: &str,
    live_status: LiveStatus,
) -> ResumeCapability {
    if matches!(live_status, LiveStatus::LiveNow | LiveStatus::Upcoming)
        || source_kind == FormatSourceKind::LiveStream
    {
        return live_status.resume_capability(true, false, false);
    }
    match source_kind {
        FormatSourceKind::DirectHttp => ResumeCapability::RestartOnly,
        FormatSourceKind::HlsVariant
        | FormatSourceKind::HlsAudioRendition
        | FormatSourceKind::DashRepresentation
        | FormatSourceKind::YtDlp => ResumeCapability::SegmentCheckpoint,
        FormatSourceKind::LiveStream => ResumeCapability::NotSupported,
    }
}

fn raw_input_from_normalized_media_format(
    f: &NormalizedMediaFormat,
    resource_kind: MediaResourceKind,
    extractor: &str,
    resume_cap: ResumeCapability,
    catalog_drm: bool,
) -> RawFormatInput {
    let source_kind = match resource_kind {
        MediaResourceKind::DirectFile => FormatSourceKind::DirectHttp,
        MediaResourceKind::HlsStream => {
            if f.has_video {
                FormatSourceKind::HlsVariant
            } else {
                FormatSourceKind::HlsAudioRendition
            }
        }
        MediaResourceKind::DashStream => FormatSourceKind::DashRepresentation,
        MediaResourceKind::LiveStream => FormatSourceKind::LiveStream,
        _ => {
            let p = f.protocol.to_ascii_lowercase();
            if p.contains("m3u8") && f.format_id.starts_with("hls_audio_") {
                FormatSourceKind::HlsAudioRendition
            } else if p.contains("m3u8") && f.format_id.starts_with("hls_") {
                FormatSourceKind::HlsVariant
            } else if p == "mpd" && f.format_id.starts_with("dash_rep_") {
                FormatSourceKind::DashRepresentation
            } else {
                FormatSourceKind::YtDlp
            }
        }
    };

    let drm_reason = f
        .unavailable_reason
        .as_deref()
        .map(|r| r.to_ascii_lowercase().contains("drm"))
        .unwrap_or(false);

    RawFormatInput {
        format_id: f.format_id.clone(),
        source_kind,
        extractor: extractor.to_string(),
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
        sample_rate_hz: None,
        channels: None,
        channel_layout: None,
        language: f.audio_language.clone(),
        is_descriptive_commentary: detect_descriptive_commentary(f.format_note.as_deref(), None),
        is_default_audio: false,
        container: f.container.clone(),
        protocol: f.protocol.clone(),
        size: f.size,
        audio_group_id: f.audio_group_id.clone(),
        available: f.available,
        unavailable_reason: f.unavailable_reason.clone(),
        drm_protected: catalog_drm || drm_reason,
        auth_required: false,
        expired: false,
        resume_capability: Some(resume_cap),
        tool_dependencies: f.tool_dependencies.clone(),
        format_note: f.format_note.clone(),
    }
}

fn should_replace_duplicate(existing: &CatalogFormatEntry, candidate: &CatalogFormatEntry) -> bool {
    // Deterministic duplicate tie-breaking: prefer Available, richer metadata, larger known size.
    let existing_score = duplicate_richness_score(existing);
    let candidate_score = duplicate_richness_score(candidate);
    candidate_score > existing_score
}

fn duplicate_richness_score(e: &CatalogFormatEntry) -> (u8, u8, u64) {
    let avail = match e.availability {
        FormatAvailability::Available => 3,
        FormatAvailability::RequiresTool { .. } => 2,
        FormatAvailability::Unavailable { .. } => 1,
        FormatAvailability::Unsupported { .. } => 0,
    };
    let mut richness = 0u8;
    if let Some(ref v) = e.video {
        if v.height.is_some() {
            richness += 2;
        }
        if v.fps.is_some() {
            richness += 1;
        }
        if v.vcodec_family.is_some() {
            richness += 2;
        }
    }
    if let Some(ref a) = e.audio {
        if a.acodec_family.is_some() {
            richness += 2;
        }
        if a.language.is_some() {
            richness += 1;
        }
        if a.channels.is_some() {
            richness += 1;
        }
    }
    if !e.size.is_unknown() {
        richness += 1;
    }
    (avail, richness, quantize_f64(e.total_bitrate_kbps))
}

fn detect_descriptive_commentary(note: Option<&str>, format_desc: Option<&str>) -> bool {
    for text in [note, format_desc].into_iter().flatten() {
        let lower = text.to_ascii_lowercase();
        if lower.contains("descriptive")
            || lower.contains("audio description")
            || lower.contains("commentary")
            || lower.contains("drc") && lower.contains("desc")
        {
            return true;
        }
    }
    false
}

fn infer_channel_layout_from_count(channels: Option<u8>) -> Option<String> {
    match channels {
        Some(1) => Some("mono".to_string()),
        Some(2) => Some("stereo".to_string()),
        Some(6) => Some("5.1".to_string()),
        Some(8) => Some("7.1".to_string()),
        Some(c) if c > 0 => Some(format!("{}ch", c)),
        _ => None,
    }
}

fn sanitize_key_component(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}
