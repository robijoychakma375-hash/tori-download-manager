use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::resolver::extractor::spawn_bounded_cancellable_command;
use crate::tools::activation::ToolUsageCoordinator;
use crate::tools::ToolId;
use crate::v2::capabilities::{
    CollisionPolicy, ExternalToolRequirement, ProcessingStepKind, ResourceSize, VerificationMethod,
};
use crate::v2::catalog::{
    checked_combine_sizes, checked_estimate_bitrate_size, sanitize_metadata_text,
    validate_container_token, AudioCodecFamily, CatalogFormatEntry, VideoCodecFamily,
};
use crate::v2::error::V2Error;
use crate::v2::format::{validate_stable_format_id, OutputContainer};
use crate::v2::security::redact_sensitive_text;
use crate::v2::validation::{
    validate_confined_output_path, validate_safe_destination_root, validate_safe_output_filename,
};

/// Maximum probe stdout capture when inspecting FFmpeg muxers/encoders (2 MiB).
const MAX_FFMPEG_CAPABILITY_STDOUT_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_TOOL_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Trust provenance of a detected external tool binary (Phase 8 / `SEC3-09`).
/// Only `ManagedVerified`, `BundledVerified`, and `RollbackVerified` are trusted for execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolTrustOrigin {
    ManagedVerified,
    BundledVerified,
    RollbackVerified,
    SystemUntrusted,
    Missing,
}

impl ToolTrustOrigin {
    pub const fn is_trusted(self) -> bool {
        matches!(
            self,
            Self::ManagedVerified | Self::BundledVerified | Self::RollbackVerified
        )
    }

    pub fn from_coordinator_source(source: &str) -> Self {
        match source {
            "managed" => Self::ManagedVerified,
            "bundled" => Self::BundledVerified,
            "rollback" => Self::RollbackVerified,
            _ => Self::SystemUntrusted,
        }
    }
}

/// Verified snapshot of external tool availability and FFmpeg muxer/encoder/decoder capabilities (Phase 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCapabilitiesSnapshot {
    pub yt_dlp_available: bool,
    pub yt_dlp_trust: ToolTrustOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yt_dlp_version: Option<String>,
    pub ffmpeg_available: bool,
    pub ffmpeg_trust: ToolTrustOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ffmpeg_version: Option<String>,
    pub ffprobe_available: bool,
    pub ffprobe_trust: ToolTrustOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ffprobe_version: Option<String>,
    #[serde(default)]
    pub muxers: BTreeSet<String>,
    #[serde(default)]
    pub encoders: BTreeSet<String>,
    #[serde(default)]
    pub decoders: BTreeSet<String>,
}

impl ToolCapabilitiesSnapshot {
    /// Snapshot matching the verified TORI bundled FFmpeg build (`N-126374-g089a48eb36-20260831`),
    /// independently audited against `resources/bin/ffmpeg.exe` (`-muxers` & `-encoders`).
    pub fn verified_bundled_defaults() -> Self {
        let muxers = [
            "mp4", "matroska", "webm", "ipod", "mp3", "opus", "ogg", "flac", "mpegts",
        ]
        .into_iter()
        .map(ToString::to_string)
        .collect();
        let encoders = [
            "libmp3lame",
            "aac",
            "libopus",
            "flac",
            "libx264",
            "libvpx-vp9",
            "libaom-av1",
        ]
        .into_iter()
        .map(ToString::to_string)
        .collect();
        let decoders = [
            "h264", "hevc", "vp8", "vp9", "av1", "aac", "opus", "mp3", "vorbis", "flac", "ac3",
            "eac3",
        ]
        .into_iter()
        .map(ToString::to_string)
        .collect();
        Self {
            yt_dlp_available: true,
            yt_dlp_trust: ToolTrustOrigin::BundledVerified,
            yt_dlp_version: Some("bundled".to_string()),
            ffmpeg_available: true,
            ffmpeg_trust: ToolTrustOrigin::BundledVerified,
            ffmpeg_version: Some("N-126374-g089a48eb36-20260831".to_string()),
            ffprobe_available: true,
            ffprobe_trust: ToolTrustOrigin::BundledVerified,
            ffprobe_version: Some("N-126374-g089a48eb36-20260831".to_string()),
            muxers,
            encoders,
            decoders,
        }
    }

    /// Snapshot representing missing FFmpeg/FFprobe (for testing `OUT-11` and graceful degradation).
    pub fn without_ffmpeg() -> Self {
        Self {
            yt_dlp_available: true,
            yt_dlp_trust: ToolTrustOrigin::BundledVerified,
            yt_dlp_version: Some("bundled".to_string()),
            ffmpeg_available: false,
            ffmpeg_trust: ToolTrustOrigin::Missing,
            ffmpeg_version: None,
            ffprobe_available: false,
            ffprobe_trust: ToolTrustOrigin::Missing,
            ffprobe_version: None,
            muxers: BTreeSet::new(),
            encoders: BTreeSet::new(),
            decoders: BTreeSet::new(),
        }
    }

    /// Snapshot representing an untrusted/unverified external FFmpeg path (`SEC3-09`).
    pub fn untrusted_ffmpeg() -> Self {
        let mut snap = Self::verified_bundled_defaults();
        snap.ffmpeg_trust = ToolTrustOrigin::SystemUntrusted;
        snap.ffprobe_trust = ToolTrustOrigin::SystemUntrusted;
        snap
    }

    /// Probes verified tool capabilities exclusively through `ToolUsageCoordinator`.
    /// NEVER executes untrusted/system paths and NEVER downloads missing tools.
    pub async fn probe_from_trusted_coordinator(
        coordinator: &ToolUsageCoordinator,
        cancel: &CancellationToken,
    ) -> Self {
        let yt = coordinator.resolve_tool(ToolId::YtDlp);
        let ff = coordinator.resolve_tool(ToolId::Ffmpeg);
        let fp = coordinator.resolve_tool(ToolId::Ffprobe);

        let (yt_avail, yt_trust, yt_ver) = match yt {
            Some(r) => {
                let trust = ToolTrustOrigin::from_coordinator_source(r.source);
                (trust.is_trusted(), trust, r.version_hint)
            }
            None => (false, ToolTrustOrigin::Missing, None),
        };

        let (fp_avail, fp_trust, fp_ver) = match fp {
            Some(r) => {
                let trust = ToolTrustOrigin::from_coordinator_source(r.source);
                (trust.is_trusted(), trust, r.version_hint)
            }
            None => (false, ToolTrustOrigin::Missing, None),
        };

        let mut snap = Self {
            yt_dlp_available: yt_avail,
            yt_dlp_trust: yt_trust,
            yt_dlp_version: yt_ver,
            ffmpeg_available: false,
            ffmpeg_trust: ToolTrustOrigin::Missing,
            ffmpeg_version: None,
            ffprobe_available: fp_avail,
            ffprobe_trust: fp_trust,
            ffprobe_version: fp_ver,
            muxers: BTreeSet::new(),
            encoders: BTreeSet::new(),
            decoders: BTreeSet::new(),
        };

        if let Some(resolved_ff) = ff {
            let trust = ToolTrustOrigin::from_coordinator_source(resolved_ff.source);
            snap.ffmpeg_trust = trust;
            // Strict trust gate (SEC3-09): never invoke untrusted executables!
            if !trust.is_trusted() {
                return snap;
            }
            if let Ok(probed) = probe_verified_ffmpeg_binary(&resolved_ff.path, cancel).await {
                snap.ffmpeg_available = true;
                snap.ffmpeg_version = probed.version.or(resolved_ff.version_hint);
                snap.muxers = probed.muxers;
                snap.encoders = probed.encoders;
            }
        }

        snap
    }

    pub fn is_tool_trusted_and_available(&self, req: ExternalToolRequirement) -> bool {
        match req {
            ExternalToolRequirement::YtDlp => {
                self.yt_dlp_available && self.yt_dlp_trust.is_trusted()
            }
            ExternalToolRequirement::Ffmpeg => {
                self.ffmpeg_available && self.ffmpeg_trust.is_trusted()
            }
            ExternalToolRequirement::Ffprobe => {
                self.ffprobe_available && self.ffprobe_trust.is_trusted()
            }
        }
    }

    pub fn has_muxer(&self, muxer: &str) -> bool {
        self.is_tool_trusted_and_available(ExternalToolRequirement::Ffmpeg)
            && self.muxers.contains(muxer)
    }

    pub fn has_encoder(&self, encoder: &str) -> bool {
        self.is_tool_trusted_and_available(ExternalToolRequirement::Ffmpeg)
            && self.encoders.contains(encoder)
    }

    /// Checks whether FFmpeg supports muxing the given target `OutputContainer`.
    pub fn supports_container_muxer(&self, container: &OutputContainer) -> Option<&'static str> {
        if !self.is_tool_trusted_and_available(ExternalToolRequirement::Ffmpeg) {
            return None;
        }
        let candidates: &[&'static str] = match container {
            OutputContainer::Mp4 => &["mp4"],
            OutputContainer::Mkv => &["matroska"],
            OutputContainer::Webm => &["webm"],
            OutputContainer::M4a => &["ipod", "mp4"],
            OutputContainer::Mp3 => &["mp3"],
            OutputContainer::Opus => &["opus", "ogg"],
            OutputContainer::Flac => &["flac"],
            OutputContainer::Ts => &["mpegts"],
            OutputContainer::RawDirect(_) => return None,
        };
        candidates
            .iter()
            .copied()
            .find(|m| self.muxers.contains(*m))
    }
}

struct ProbedFfmpegCapabilities {
    version: Option<String>,
    muxers: BTreeSet<String>,
    encoders: BTreeSet<String>,
}

async fn probe_verified_ffmpeg_binary(
    ffmpeg_path: &Path,
    cancel: &CancellationToken,
) -> Result<ProbedFfmpegCapabilities, V2Error> {
    let ver_out = spawn_bounded_cancellable_command(
        ffmpeg_path,
        &["-version".to_string()],
        64 * 1024,
        cancel,
        DEFAULT_TOOL_PROBE_TIMEOUT,
    )
    .await
    .map_err(|e| V2Error::UnsupportedResource(format!("ffmpeg -version failed: {}", e)))?;

    let version = String::from_utf8_lossy(&ver_out.stdout)
        .lines()
        .next()
        .map(|l| sanitize_metadata_text(l, 128));

    let mux_out = spawn_bounded_cancellable_command(
        ffmpeg_path,
        &["-hide_banner".to_string(), "-muxers".to_string()],
        MAX_FFMPEG_CAPABILITY_STDOUT_BYTES,
        cancel,
        DEFAULT_TOOL_PROBE_TIMEOUT,
    )
    .await
    .map_err(|e| V2Error::UnsupportedResource(format!("ffmpeg -muxers failed: {}", e)))?;

    let enc_out = spawn_bounded_cancellable_command(
        ffmpeg_path,
        &["-hide_banner".to_string(), "-encoders".to_string()],
        MAX_FFMPEG_CAPABILITY_STDOUT_BYTES,
        cancel,
        DEFAULT_TOOL_PROBE_TIMEOUT,
    )
    .await
    .map_err(|e| V2Error::UnsupportedResource(format!("ffmpeg -encoders failed: {}", e)))?;

    let muxers = parse_ffmpeg_table_names(&String::from_utf8_lossy(&mux_out.stdout));
    let encoders = parse_ffmpeg_table_names(&String::from_utf8_lossy(&enc_out.stdout));

    Ok(ProbedFfmpegCapabilities {
        version,
        muxers,
        encoders,
    })
}

/// Parses FFmpeg `-muxers` / `-encoders` tabular output into canonical names.
pub fn parse_ffmpeg_table_names(output: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut in_table = false;
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line == "--" || line == "------" {
            in_table = true;
            continue;
        }
        if !in_table || line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let _flags = parts.next();
        if let Some(name_col) = parts.next() {
            for alias in name_col.split(',') {
                let clean = alias.trim().to_ascii_lowercase();
                if !clean.is_empty()
                    && clean
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                {
                    set.insert(clean);
                }
            }
        }
    }
    set
}

/// Typed processing operation decision emitted by `OutputContainerDecisionEngine` (Phase 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProcessingDecisionKind {
    DirectCopy,
    MuxStreamCopy,
    RemuxStreamCopy,
    ExtractAudio,
    TranscodeRequired,
    Unsupported,
}

impl ProcessingDecisionKind {
    pub const fn requires_ffmpeg(self) -> bool {
        matches!(
            self,
            Self::MuxStreamCopy
                | Self::RemuxStreamCopy
                | Self::ExtractAudio
                | Self::TranscodeRequired
        )
    }

    pub const fn requires_transcode(self) -> bool {
        matches!(self, Self::TranscodeRequired)
    }

    pub const fn is_executable(self) -> bool {
        !matches!(self, Self::Unsupported)
    }
}

/// Explicit audio extraction output profiles (Phase 7).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "profile", rename_all = "snake_case")]
pub enum AudioExtractionProfile {
    /// Preserve original source audio stream copy with native extension/container.
    OriginalAudio,
    /// M4A container (stream-copy for AAC/ALAC; explicit AAC encode otherwise).
    M4a {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_bitrate_kbps: Option<u32>,
    },
    /// MP3 output (stream-copy if already MP3; explicit `libmp3lame` FFmpeg conversion otherwise).
    Mp3 {
        #[serde(default = "default_mp3_bitrate_kbps")]
        target_bitrate_kbps: u32,
    },
    /// Opus output (stream-copy if already Opus; explicit `libopus` FFmpeg conversion otherwise).
    Opus {
        #[serde(default = "default_opus_bitrate_kbps")]
        target_bitrate_kbps: u32,
    },
    /// Lossless FLAC output (stream-copy if already FLAC; explicit `flac` encode with lossy-source honesty warning otherwise).
    Flac,
}

const fn default_mp3_bitrate_kbps() -> u32 {
    192
}

const fn default_opus_bitrate_kbps() -> u32 {
    160
}

impl AudioExtractionProfile {
    pub fn mp3_default() -> Self {
        Self::Mp3 {
            target_bitrate_kbps: 192,
        }
    }

    pub fn opus_default() -> Self {
        Self::Opus {
            target_bitrate_kbps: 160,
        }
    }

    pub fn validate(&self) -> Result<(), V2Error> {
        match self {
            Self::Mp3 {
                target_bitrate_kbps,
            } => {
                if !(64..=320).contains(target_bitrate_kbps) {
                    return Err(V2Error::InputValidation(format!(
                        "MP3 target bitrate {} kbps is outside supported range 64..=320",
                        target_bitrate_kbps
                    )));
                }
            }
            Self::Opus {
                target_bitrate_kbps,
            } => {
                if !(32..=510).contains(target_bitrate_kbps) {
                    return Err(V2Error::InputValidation(format!(
                        "Opus target bitrate {} kbps is outside supported range 32..=510",
                        target_bitrate_kbps
                    )));
                }
            }
            Self::M4a {
                target_bitrate_kbps: Some(kbps),
            } if !(64..=512).contains(kbps) => {
                return Err(V2Error::InputValidation(format!(
                    "M4A AAC target bitrate {} kbps is outside supported range 64..=512",
                    kbps
                )));
            }
            _ => {}
        }
        Ok(())
    }

    /// Returns the target container for this audio extraction profile.
    pub fn target_container(&self) -> OutputContainer {
        match self {
            Self::OriginalAudio => OutputContainer::M4a,
            Self::M4a { .. } => OutputContainer::M4a,
            Self::Mp3 { .. } => OutputContainer::Mp3,
            Self::Opus { .. } => OutputContainer::Opus,
            Self::Flac => OutputContainer::Flac,
        }
    }
}

/// Typed, shell-free processing plan prepared by Gate 38.3 for future Gate 38.6 execution (Phase 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaProcessingPlan {
    pub selected_video_format_id: Option<String>,
    pub selected_audio_format_id: Option<String>,
    pub output_container: OutputContainer,
    pub decision: ProcessingDecisionKind,
    pub required_tools: Vec<ExternalToolRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_muxer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_video_encoder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_audio_encoder: Option<String>,
    pub expected_stages: Vec<ProcessingStepKind>,
    /// Validated FFmpeg argument array template using placeholder tokens (`<INPUT_VIDEO>`, `<INPUT_AUDIO>`, `<OUTPUT>`).
    /// NEVER a shell command string and NEVER contains unvalidated user titles or raw credentials.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ffmpeg_arg_template: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failure_conditions: Vec<String>,
    pub verification_method: VerificationMethod,
    pub executable_with_current_tools: bool,
}

/// Complete output container decision emitted by `OutputContainerDecisionEngine` (Phase 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputDecision {
    pub requested_container: OutputContainer,
    pub final_container: OutputContainer,
    pub decision: ProcessingDecisionKind,
    pub stream_copy_feasible: bool,
    pub requires_mux: bool,
    pub requires_transcode: bool,
    pub expected_size: ResourceSize,
    pub processing_plan: MediaProcessingPlan,
    pub explanation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Complete audio extraction plan emitted for `AudioExtractionProfile` (Phase 7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioExtractionPlan {
    pub profile: AudioExtractionProfile,
    pub source_format_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_codec: Option<AudioCodecFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_bitrate_kbps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_output_bitrate_kbps: Option<u32>,
    pub output_container: OutputContainer,
    pub output_extension: String,
    pub decision: ProcessingDecisionKind,
    pub source_was_lossy: bool,
    pub claims_lossless_source_quality: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lossy_to_lossless_warning: Option<String>,
    pub estimated_output_size: ResourceSize,
    pub processing_plan: MediaProcessingPlan,
    pub explanation: String,
}

/// Parsed & validated container choice (rejects invalid container strings `SEC3-03`).
pub fn parse_output_container_strict(raw: &str) -> Result<OutputContainer, V2Error> {
    let norm = validate_container_token(raw)?;
    match norm.as_str() {
        "mp4" => Ok(OutputContainer::Mp4),
        "mkv" | "matroska" => Ok(OutputContainer::Mkv),
        "webm" => Ok(OutputContainer::Webm),
        "m4a" => Ok(OutputContainer::M4a),
        "mp3" => Ok(OutputContainer::Mp3),
        "opus" | "ogg" => Ok(OutputContainer::Opus),
        "flac" => Ok(OutputContainer::Flac),
        "ts" | "mpegts" => Ok(OutputContainer::Ts),
        other => Err(V2Error::SecurityPolicyRejected(format!(
            "unsupported or unrecognized output container '{}'",
            redact_sensitive_text(other)
        ))),
    }
}

/// Output Container Compatibility & FFmpeg Processing Decision Engine (Phases 6, 7, 8).
pub struct OutputContainerDecisionEngine;

impl OutputContainerDecisionEngine {
    /// Checks strict stream-copy compatibility for a video codec family inside `container`.
    pub fn is_video_stream_copy_compatible(
        container: &OutputContainer,
        codec: &VideoCodecFamily,
    ) -> bool {
        match container {
            OutputContainer::Mp4 => matches!(
                codec,
                VideoCodecFamily::H264
                    | VideoCodecFamily::Hevc
                    | VideoCodecFamily::Av1
                    | VideoCodecFamily::Vp9
                    | VideoCodecFamily::Mpeg4
            ),
            OutputContainer::Mkv => codec.is_known_standard(),
            OutputContainer::Webm => matches!(
                codec,
                VideoCodecFamily::Vp8 | VideoCodecFamily::Vp9 | VideoCodecFamily::Av1
            ),
            OutputContainer::Ts => matches!(
                codec,
                VideoCodecFamily::H264 | VideoCodecFamily::Hevc | VideoCodecFamily::Mpeg4
            ),
            OutputContainer::RawDirect(_) => codec.is_known_standard(),
            OutputContainer::Mp3
            | OutputContainer::M4a
            | OutputContainer::Opus
            | OutputContainer::Flac => false,
        }
    }

    /// Checks strict stream-copy compatibility for an audio codec family inside `container`.
    pub fn is_audio_stream_copy_compatible(
        container: &OutputContainer,
        codec: &AudioCodecFamily,
    ) -> bool {
        match container {
            OutputContainer::Mp4 => matches!(
                codec,
                AudioCodecFamily::Aac
                    | AudioCodecFamily::Mp3
                    | AudioCodecFamily::Ac3
                    | AudioCodecFamily::Eac3
            ),
            OutputContainer::Mkv => codec.is_known_standard(),
            OutputContainer::Webm => {
                matches!(codec, AudioCodecFamily::Opus | AudioCodecFamily::Vorbis)
            }
            // M4A strictly supports AAC/ALAC stream copy — NEVER arbitrary Opus/Vorbis!
            OutputContainer::M4a => {
                matches!(codec, AudioCodecFamily::Aac | AudioCodecFamily::Alac)
            }
            OutputContainer::Mp3 => matches!(codec, AudioCodecFamily::Mp3),
            OutputContainer::Opus => matches!(codec, AudioCodecFamily::Opus),
            OutputContainer::Flac => matches!(codec, AudioCodecFamily::Flac),
            OutputContainer::Ts => matches!(
                codec,
                AudioCodecFamily::Aac
                    | AudioCodecFamily::Mp3
                    | AudioCodecFamily::Ac3
                    | AudioCodecFamily::Eac3
            ),
            OutputContainer::RawDirect(_) => codec.is_known_standard(),
        }
    }

    /// Recommends the best stream-copy container for a given video+audio codec pair without transcoding.
    pub fn recommend_stream_copy_container(
        video_codec: Option<&VideoCodecFamily>,
        audio_codec: Option<&AudioCodecFamily>,
        source_container: &str,
    ) -> OutputContainer {
        match (video_codec, audio_codec) {
            (Some(vc), Some(ac)) => {
                if Self::is_video_stream_copy_compatible(&OutputContainer::Mp4, vc)
                    && Self::is_audio_stream_copy_compatible(&OutputContainer::Mp4, ac)
                {
                    OutputContainer::Mp4
                } else if Self::is_video_stream_copy_compatible(&OutputContainer::Webm, vc)
                    && Self::is_audio_stream_copy_compatible(&OutputContainer::Webm, ac)
                {
                    OutputContainer::Webm
                } else {
                    OutputContainer::Mkv
                }
            }
            (Some(vc), None) => {
                if Self::is_video_stream_copy_compatible(&OutputContainer::Mp4, vc) {
                    OutputContainer::Mp4
                } else if Self::is_video_stream_copy_compatible(&OutputContainer::Webm, vc) {
                    OutputContainer::Webm
                } else {
                    OutputContainer::Mkv
                }
            }
            (None, Some(ac)) => match ac {
                AudioCodecFamily::Aac | AudioCodecFamily::Alac => OutputContainer::M4a,
                AudioCodecFamily::Opus => OutputContainer::Opus,
                AudioCodecFamily::Mp3 => OutputContainer::Mp3,
                AudioCodecFamily::Flac => OutputContainer::Flac,
                AudioCodecFamily::Vorbis => OutputContainer::Webm,
                _ => OutputContainer::Mkv,
            },
            (None, None) => parse_output_container_strict(source_container)
                .unwrap_or_else(|_| OutputContainer::RawDirect(source_container.to_string())),
        }
    }

    /// Evaluates whether `video` (and optional separate `audio`) can be placed into
    /// `requested_container` using verified `tools`. Never silently switches the requested container.
    pub fn evaluate_video_output(
        video: &CatalogFormatEntry,
        separate_audio: Option<&CatalogFormatEntry>,
        requested_container: &OutputContainer,
        allow_transcode: bool,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<OutputDecision, V2Error> {
        validate_stable_format_id(&video.source_format_id)?;
        if let Some(a) = separate_audio {
            validate_stable_format_id(&a.source_format_id)?;
        }

        if video.drm_protected || separate_audio.map(|a| a.drm_protected).unwrap_or(false) {
            return Ok(build_unsupported_decision(
                video,
                separate_audio,
                requested_container,
                "DRM-protected stream cannot be processed or downloaded.",
            ));
        }

        if requested_container.is_audio_only() {
            return Ok(build_unsupported_decision(
                video,
                separate_audio,
                requested_container,
                "Video output cannot target an audio-only container; use AudioExtractionProfile instead.",
            ));
        }

        let Some(vcodec) = video.video_codec_family() else {
            // Direct payload or progressive stream with unknown codec in exact matching container.
            if separate_audio.is_none()
                && video
                    .container
                    .eq_ignore_ascii_case(requested_container.extension())
            {
                return Ok(build_direct_copy_decision(video, requested_container));
            }
            return Ok(build_unsupported_decision(
                video,
                separate_audio,
                requested_container,
                "Source video codec is unknown; cannot verify safe container compatibility.",
            ));
        };

        if !vcodec.is_known_standard() {
            return Ok(build_unsupported_decision(
                video,
                separate_audio,
                requested_container,
                &format!(
                    "Unsupported or unrecognized video codec '{}'.",
                    vcodec.canonical_name()
                ),
            ));
        }

        let effective_audio_codec = match separate_audio {
            Some(a) => a.audio_codec_family(),
            None => video.audio_codec_family(),
        };
        if let Some(ac) = effective_audio_codec {
            if !ac.is_known_standard() {
                return Ok(build_unsupported_decision(
                    video,
                    separate_audio,
                    requested_container,
                    &format!(
                        "Unsupported or unrecognized audio codec '{}'.",
                        ac.canonical_name()
                    ),
                ));
            }
        }

        let video_copy_ok = Self::is_video_stream_copy_compatible(requested_container, vcodec);
        let audio_copy_ok = effective_audio_codec
            .map(|ac| Self::is_audio_stream_copy_compatible(requested_container, ac))
            .unwrap_or(true);

        let needs_separate_mux = separate_audio.is_some();
        let same_container = video
            .container
            .eq_ignore_ascii_case(requested_container.extension());

        // Case 1: Single stream, already in requested container, codecs compatible -> DIRECT_COPY!
        if !needs_separate_mux && same_container && video_copy_ok && audio_copy_ok {
            return Ok(build_direct_copy_decision(video, requested_container));
        }

        // All remaining cases require FFmpeg! Verify trusted tool & muxer availability (`OUT-11`, `OUT-12`, `SEC3-09`).
        if !tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffmpeg) {
            return Ok(build_unsupported_decision(
                video,
                separate_audio,
                requested_container,
                if tools.ffmpeg_trust == ToolTrustOrigin::SystemUntrusted {
                    "FFmpeg binary provenance is untrusted; refusing to plan FFmpeg processing."
                } else {
                    "Trusted FFmpeg binary is missing; muxing, remuxing, or transcoding cannot be executed."
                },
            ));
        }
        let Some(muxer) = tools.supports_container_muxer(requested_container) else {
            return Ok(build_unsupported_decision(
                video,
                separate_audio,
                requested_container,
                &format!(
                    "Installed FFmpeg does not expose required muxer for container '{}'.",
                    requested_container.extension()
                ),
            ));
        };

        let expected_size = match separate_audio {
            Some(a) => checked_combine_sizes(video.size, a.size, true)?,
            None => match video.size {
                ResourceSize::Exact(b) | ResourceSize::Estimated(b) => ResourceSize::Estimated(b),
                ResourceSize::Unknown => ResourceSize::Unknown,
            },
        };

        // Case 2: Stream-copy feasible (prefer stream copy; never unnecessarily transcode `OUT-07`!).
        if video_copy_ok && audio_copy_ok {
            let decision = if needs_separate_mux {
                ProcessingDecisionKind::MuxStreamCopy
            } else {
                ProcessingDecisionKind::RemuxStreamCopy
            };
            let mut args = vec![
                "-y".to_string(),
                "-i".to_string(),
                "<INPUT_VIDEO>".to_string(),
            ];
            if needs_separate_mux {
                args.extend(["-i".to_string(), "<INPUT_AUDIO>".to_string()]);
                args.extend([
                    "-map".to_string(),
                    "0:v:0".to_string(),
                    "-map".to_string(),
                    "1:a:0".to_string(),
                ]);
            }
            args.extend(["-c".to_string(), "copy".to_string()]);
            if matches!(requested_container, OutputContainer::Mp4) {
                args.extend(["-movflags".to_string(), "+faststart".to_string()]);
            }
            args.extend([
                "-f".to_string(),
                muxer.to_string(),
                "--".to_string(),
                "<OUTPUT>".to_string(),
            ]);

            let mut req_tools = collect_required_tools(
                video,
                separate_audio,
                true,
                tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffprobe),
            );
            dedup_tools(&mut req_tools);

            let mut stages = vec![if needs_separate_mux {
                ProcessingStepKind::Mux
            } else {
                ProcessingStepKind::Remux
            }];
            let verification_method =
                if tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffprobe) {
                    stages.push(ProcessingStepKind::FfprobeVerify);
                    VerificationMethod::FfprobeContainer
                } else {
                    VerificationMethod::SizeOnly
                };
            stages.push(ProcessingStepKind::AtomicPublish);

            return Ok(OutputDecision {
                requested_container: requested_container.clone(),
                final_container: requested_container.clone(),
                decision,
                stream_copy_feasible: true,
                requires_mux: needs_separate_mux,
                requires_transcode: false,
                expected_size,
                processing_plan: MediaProcessingPlan {
                    selected_video_format_id: Some(video.source_format_id.clone()),
                    selected_audio_format_id: separate_audio.map(|a| a.source_format_id.clone()),
                    output_container: requested_container.clone(),
                    decision,
                    required_tools: req_tools,
                    required_muxer: Some(muxer.to_string()),
                    required_video_encoder: None,
                    required_audio_encoder: None,
                    expected_stages: stages,
                    ffmpeg_arg_template: args,
                    failure_conditions: vec![
                        "ffmpeg_missing_or_untrusted".to_string(),
                        "stream_copy_timestamp_error".to_string(),
                        "disk_space_exhausted".to_string(),
                    ],
                    verification_method,
                    executable_with_current_tools: true,
                },
                explanation: if needs_separate_mux {
                    format!(
                        "Stream-copy muxing into .{} via FFmpeg ({} muxer) without transcoding.",
                        requested_container.extension(),
                        muxer
                    )
                } else {
                    format!(
                        "Stream-copy remuxing from .{} into .{} via FFmpeg ({} muxer) without transcoding.",
                        video.container,
                        requested_container.extension(),
                        muxer
                    )
                },
                warning: None,
            });
        }

        // Case 3: Incompatible codec/container -> Transcode required (only if allowed AND encoders present!).
        if !allow_transcode {
            return Ok(build_unsupported_decision(
                video,
                separate_audio,
                requested_container,
                &format!(
                    "Stream codecs (video={}, audio={}) are incompatible with .{} stream copy and transcoding was not authorized.",
                    vcodec.canonical_name(),
                    effective_audio_codec
                        .map(|a| a.canonical_name())
                        .unwrap_or("none"),
                    requested_container.extension()
                ),
            ));
        }

        let needed_venc = if !video_copy_ok {
            let enc = required_video_encoder_for_container(requested_container);
            match enc {
                Some(e) if tools.has_encoder(e) => Some(e),
                Some(e) => {
                    return Ok(build_unsupported_decision(
                        video,
                        separate_audio,
                        requested_container,
                        &format!(
                            "Transcoding to .{} requires FFmpeg video encoder '{}', which is unavailable.",
                            requested_container.extension(),
                            e
                        ),
                    ));
                }
                None => {
                    return Ok(build_unsupported_decision(
                        video,
                        separate_audio,
                        requested_container,
                        "No supported video transcode encoder defined for target container.",
                    ));
                }
            }
        } else {
            None
        };

        let needed_aenc = if !audio_copy_ok {
            let enc = required_audio_encoder_for_container(requested_container);
            match enc {
                Some(e) if tools.has_encoder(e) => Some(e),
                Some(e) => {
                    return Ok(build_unsupported_decision(
                        video,
                        separate_audio,
                        requested_container,
                        &format!(
                            "Transcoding audio for .{} requires FFmpeg encoder '{}', which is unavailable.",
                            requested_container.extension(),
                            e
                        ),
                    ));
                }
                None => {
                    return Ok(build_unsupported_decision(
                        video,
                        separate_audio,
                        requested_container,
                        "No supported audio transcode encoder defined for target container.",
                    ));
                }
            }
        } else {
            None
        };

        let mut args = vec![
            "-y".to_string(),
            "-i".to_string(),
            "<INPUT_VIDEO>".to_string(),
        ];
        if needs_separate_mux {
            args.extend(["-i".to_string(), "<INPUT_AUDIO>".to_string()]);
            args.extend([
                "-map".to_string(),
                "0:v:0".to_string(),
                "-map".to_string(),
                "1:a:0".to_string(),
            ]);
        }
        match needed_venc {
            Some(venc) => args.extend(["-c:v".to_string(), venc.to_string()]),
            None => args.extend(["-c:v".to_string(), "copy".to_string()]),
        }
        if effective_audio_codec.is_some() {
            match needed_aenc {
                Some(aenc) => args.extend(["-c:a".to_string(), aenc.to_string()]),
                None => args.extend(["-c:a".to_string(), "copy".to_string()]),
            }
        }
        if matches!(requested_container, OutputContainer::Mp4) {
            args.extend(["-movflags".to_string(), "+faststart".to_string()]);
        }
        args.extend([
            "-f".to_string(),
            muxer.to_string(),
            "--".to_string(),
            "<OUTPUT>".to_string(),
        ]);

        let mut req_tools = collect_required_tools(
            video,
            separate_audio,
            true,
            tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffprobe),
        );
        dedup_tools(&mut req_tools);

        let mut stages = vec![if needs_separate_mux {
            ProcessingStepKind::Mux
        } else {
            ProcessingStepKind::Remux
        }];
        let verification_method =
            if tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffprobe) {
                stages.push(ProcessingStepKind::FfprobeVerify);
                VerificationMethod::FfprobeContainer
            } else {
                VerificationMethod::SizeOnly
            };
        stages.push(ProcessingStepKind::AtomicPublish);

        Ok(OutputDecision {
            requested_container: requested_container.clone(),
            final_container: requested_container.clone(),
            decision: ProcessingDecisionKind::TranscodeRequired,
            stream_copy_feasible: false,
            requires_mux: needs_separate_mux,
            requires_transcode: true,
            // Converted output size cannot be claimed exact!
            expected_size: ResourceSize::Unknown,
            processing_plan: MediaProcessingPlan {
                selected_video_format_id: Some(video.source_format_id.clone()),
                selected_audio_format_id: separate_audio.map(|a| a.source_format_id.clone()),
                output_container: requested_container.clone(),
                decision: ProcessingDecisionKind::TranscodeRequired,
                required_tools: req_tools,
                required_muxer: Some(muxer.to_string()),
                required_video_encoder: needed_venc.map(ToString::to_string),
                required_audio_encoder: needed_aenc.map(ToString::to_string),
                expected_stages: stages,
                ffmpeg_arg_template: args,
                failure_conditions: vec![
                    "ffmpeg_missing_or_untrusted".to_string(),
                    "encoder_initialization_failed".to_string(),
                    "disk_space_exhausted".to_string(),
                ],
                verification_method,
                executable_with_current_tools: true,
            },
            explanation: format!(
                "Transcoding required for .{} output (video_encoder={:?}, audio_encoder={:?}); final size is unknown until conversion completes.",
                requested_container.extension(),
                needed_venc,
                needed_aenc
            ),
            warning: Some(
                "Stream copy is not supported for this codec/container pair; FFmpeg transcoding will be required."
                    .to_string(),
            ),
        })
    }

    /// Evaluates an `AudioExtractionProfile` against an audio-capable source format (Phase 7).
    /// - Original Audio: stream copy in native container (never converts just for cosmetic extension).
    /// - M4A: validates AAC/ALAC stream copy; never copies arbitrary Opus/Vorbis into M4A.
    /// - MP3: provides real FFmpeg `libmp3lame` plan when source isn't already MP3 (`EXT-03`).
    /// - Opus: stream copy when already Opus, honest `libopus` transcode otherwise (`EXT-04`).
    /// - FLAC: explicitly sets `source_was_lossy` + `lossy_to_lossless_warning` and NEVER claims
    ///   lossless source quality when source was lossy (`EXT-06`).
    pub fn evaluate_audio_extraction(
        source_format: &CatalogFormatEntry,
        profile: &AudioExtractionProfile,
        duration_secs: Option<f64>,
        allow_transcode: bool,
        tools: &ToolCapabilitiesSnapshot,
    ) -> Result<AudioExtractionPlan, V2Error> {
        validate_stable_format_id(&source_format.source_format_id)?;
        profile.validate()?;

        let source_codec = source_format.audio_codec_family().cloned();
        let source_bitrate_kbps = source_format.audio_bitrate_kbps();

        if source_format.drm_protected {
            return Ok(build_unsupported_audio_plan(
                source_format,
                profile,
                source_codec,
                source_bitrate_kbps,
                OutputContainer::M4a,
                "DRM-protected audio stream cannot be extracted.",
            ));
        }

        if !source_format.has_audio() {
            return Ok(build_unsupported_audio_plan(
                source_format,
                profile,
                source_codec,
                source_bitrate_kbps,
                OutputContainer::M4a,
                "Selected source format contains no audio stream.",
            ));
        }

        if let Some(ref sc) = source_codec {
            if !sc.is_known_standard() {
                return Ok(build_unsupported_audio_plan(
                    source_format,
                    profile,
                    source_codec.clone(),
                    source_bitrate_kbps,
                    OutputContainer::M4a,
                    &format!(
                        "Unsupported or unrecognized audio codec '{}'.",
                        sc.canonical_name()
                    ),
                ));
            }
        }

        // Resolve target container + desired encoder + requested bitrate.
        let (target_container, required_encoder, requested_bitrate) = match profile {
            AudioExtractionProfile::OriginalAudio => {
                let native = match source_codec.as_ref() {
                    Some(AudioCodecFamily::Aac | AudioCodecFamily::Alac) => OutputContainer::M4a,
                    Some(AudioCodecFamily::Opus) => OutputContainer::Opus,
                    Some(AudioCodecFamily::Mp3) => OutputContainer::Mp3,
                    Some(AudioCodecFamily::Flac) => OutputContainer::Flac,
                    Some(AudioCodecFamily::Vorbis) => OutputContainer::Webm,
                    _ => parse_output_container_strict(&source_format.container).unwrap_or_else(
                        |_| OutputContainer::RawDirect(source_format.container.clone()),
                    ),
                };
                (native, None, None)
            }
            AudioExtractionProfile::M4a {
                target_bitrate_kbps,
            } => (
                OutputContainer::M4a,
                Some("aac"),
                Some(target_bitrate_kbps.unwrap_or(192)),
            ),
            AudioExtractionProfile::Mp3 {
                target_bitrate_kbps,
            } => (
                OutputContainer::Mp3,
                Some("libmp3lame"),
                Some(*target_bitrate_kbps),
            ),
            AudioExtractionProfile::Opus {
                target_bitrate_kbps,
            } => (
                OutputContainer::Opus,
                Some("libopus"),
                Some(*target_bitrate_kbps),
            ),
            AudioExtractionProfile::Flac => (OutputContainer::Flac, Some("flac"), None),
        };

        let source_was_lossy = source_codec.as_ref().map(|c| c.is_lossy()).unwrap_or(true);
        let stream_copy_compatible = source_codec
            .as_ref()
            .map(|c| Self::is_audio_stream_copy_compatible(&target_container, c))
            .unwrap_or(matches!(profile, AudioExtractionProfile::OriginalAudio));

        let same_audio_only_container = source_format.is_audio_only()
            && source_format
                .container
                .eq_ignore_ascii_case(target_container.extension());

        // Case 1: Original audio already isolated in matching container -> DIRECT_COPY (zero FFmpeg!).
        if stream_copy_compatible && same_audio_only_container {
            let mut req_tools = Vec::new();
            if source_format
                .tool_dependencies
                .contains(&ExternalToolRequirement::YtDlp)
            {
                req_tools.push(ExternalToolRequirement::YtDlp);
            }
            return Ok(AudioExtractionPlan {
                profile: profile.clone(),
                source_format_id: source_format.source_format_id.clone(),
                source_codec: source_codec.clone(),
                source_bitrate_kbps,
                requested_output_bitrate_kbps: None,
                output_extension: target_container.extension().to_string(),
                output_container: target_container.clone(),
                decision: ProcessingDecisionKind::DirectCopy,
                source_was_lossy,
                claims_lossless_source_quality: !source_was_lossy,
                lossy_to_lossless_warning: None,
                estimated_output_size: source_format.size,
                processing_plan: MediaProcessingPlan {
                    selected_video_format_id: None,
                    selected_audio_format_id: Some(source_format.source_format_id.clone()),
                    output_container: target_container.clone(),
                    decision: ProcessingDecisionKind::DirectCopy,
                    required_tools: req_tools,
                    required_muxer: None,
                    required_video_encoder: None,
                    required_audio_encoder: None,
                    expected_stages: vec![ProcessingStepKind::AtomicPublish],
                    ffmpeg_arg_template: Vec::new(),
                    failure_conditions: vec!["source_stream_unavailable".to_string()],
                    verification_method: VerificationMethod::SizeOnly,
                    executable_with_current_tools: true,
                },
                explanation: format!(
                    "Direct audio stream copy (.{}) with zero re-encoding.",
                    target_container.extension()
                ),
            });
        }

        // All remaining audio operations require trusted FFmpeg + target muxer.
        if !tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffmpeg) {
            return Ok(build_unsupported_audio_plan(
                source_format,
                profile,
                source_codec,
                source_bitrate_kbps,
                target_container,
                if tools.ffmpeg_trust == ToolTrustOrigin::SystemUntrusted {
                    "FFmpeg binary provenance is untrusted; audio processing rejected."
                } else {
                    "Trusted FFmpeg binary is missing; audio extraction/conversion cannot be executed."
                },
            ));
        }

        let Some(muxer) = tools.supports_container_muxer(&target_container) else {
            return Ok(build_unsupported_audio_plan(
                source_format,
                profile,
                source_codec,
                source_bitrate_kbps,
                target_container.clone(),
                &format!(
                    "Installed FFmpeg does not support required muxer for .{} audio output.",
                    target_container.extension()
                ),
            ));
        };

        // Case 2: Stream-copy audio extraction / remux (`-vn -c:a copy`, zero audio re-encoding!).
        if stream_copy_compatible {
            let decision = if source_format.has_video() {
                ProcessingDecisionKind::ExtractAudio
            } else {
                ProcessingDecisionKind::RemuxStreamCopy
            };
            let args = vec![
                "-y".to_string(),
                "-i".to_string(),
                "<INPUT_AUDIO>".to_string(),
                "-vn".to_string(),
                "-c:a".to_string(),
                "copy".to_string(),
                "-f".to_string(),
                muxer.to_string(),
                "--".to_string(),
                "<OUTPUT>".to_string(),
            ];
            let mut req_tools = collect_required_tools(
                source_format,
                None,
                true,
                tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffprobe),
            );
            dedup_tools(&mut req_tools);

            let mut stages = vec![ProcessingStepKind::AudioExtract];
            let verification_method =
                if tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffprobe) {
                    stages.push(ProcessingStepKind::FfprobeVerify);
                    VerificationMethod::FfprobeContainer
                } else {
                    VerificationMethod::SizeOnly
                };
            stages.push(ProcessingStepKind::AtomicPublish);

            let est_size = match source_format.size {
                ResourceSize::Exact(b) | ResourceSize::Estimated(b)
                    if source_format.is_audio_only() =>
                {
                    ResourceSize::Estimated(b)
                }
                _ => ResourceSize::Unknown,
            };

            return Ok(AudioExtractionPlan {
                profile: profile.clone(),
                source_format_id: source_format.source_format_id.clone(),
                source_codec: source_codec.clone(),
                source_bitrate_kbps,
                requested_output_bitrate_kbps: None,
                output_extension: target_container.extension().to_string(),
                output_container: target_container.clone(),
                decision,
                source_was_lossy,
                claims_lossless_source_quality: !source_was_lossy,
                lossy_to_lossless_warning: None,
                estimated_output_size: est_size,
                processing_plan: MediaProcessingPlan {
                    selected_video_format_id: None,
                    selected_audio_format_id: Some(source_format.source_format_id.clone()),
                    output_container: target_container.clone(),
                    decision,
                    required_tools: req_tools,
                    required_muxer: Some(muxer.to_string()),
                    required_video_encoder: None,
                    required_audio_encoder: None,
                    expected_stages: stages,
                    ffmpeg_arg_template: args,
                    failure_conditions: vec![
                        "ffmpeg_missing_or_untrusted".to_string(),
                        "audio_stream_copy_failed".to_string(),
                    ],
                    verification_method,
                    executable_with_current_tools: true,
                },
                explanation: format!(
                    "Audio stream-copy into .{} via FFmpeg ({} muxer) without re-encoding.",
                    target_container.extension(),
                    muxer
                ),
            });
        }

        // Case 3: Codec conversion required (e.g., AAC/Opus -> MP3, Opus -> M4A, AAC/Opus -> FLAC).
        if !allow_transcode {
            return Ok(build_unsupported_audio_plan(
                source_format,
                profile,
                source_codec,
                source_bitrate_kbps,
                target_container.clone(),
                &format!(
                    "Source audio cannot be stream-copied into .{} and audio transcoding was not authorized.",
                    target_container.extension()
                ),
            ));
        }

        let Some(encoder) = required_encoder else {
            return Ok(build_unsupported_audio_plan(
                source_format,
                profile,
                source_codec,
                source_bitrate_kbps,
                target_container,
                "Original audio profile does not perform unnecessary format conversion.",
            ));
        };

        if !tools.has_encoder(encoder) {
            return Ok(build_unsupported_audio_plan(
                source_format,
                profile,
                source_codec,
                source_bitrate_kbps,
                target_container.clone(),
                &format!(
                    "Conversion to .{} requires FFmpeg encoder '{}', which is unavailable.",
                    target_container.extension(),
                    encoder
                ),
            ));
        }

        let mut args = vec![
            "-y".to_string(),
            "-i".to_string(),
            "<INPUT_AUDIO>".to_string(),
            "-vn".to_string(),
            "-c:a".to_string(),
            encoder.to_string(),
        ];
        if let Some(kbps) = requested_bitrate {
            args.extend(["-b:a".to_string(), format!("{}k", kbps)]);
        }
        args.extend([
            "-f".to_string(),
            muxer.to_string(),
            "--".to_string(),
            "<OUTPUT>".to_string(),
        ]);

        // Lossy-to-FLAC honesty (`EXT-06`): never claim lossless source quality when source was lossy!
        let is_flac_target = matches!(profile, AudioExtractionProfile::Flac);
        let lossy_to_lossless_warning = if is_flac_target && source_was_lossy {
            Some(format!(
                "Source audio ({}) is lossy. Converting to FLAC uses lossless output encoding but does NOT restore audio information lost in the source.",
                source_codec
                    .as_ref()
                    .map(|c| c.canonical_name())
                    .unwrap_or("unknown")
            ))
        } else {
            None
        };

        // Converted output size is NEVER treated as source exact byte count (`EXT-09`).
        // For FLAC (variable lossless compression) or unknown duration, keep Unknown.
        let estimated_output_size = if is_flac_target {
            ResourceSize::Unknown
        } else {
            checked_estimate_bitrate_size(duration_secs, requested_bitrate)?
        };

        let mut req_tools = collect_required_tools(
            source_format,
            None,
            true,
            tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffprobe),
        );
        dedup_tools(&mut req_tools);

        let mut stages = vec![ProcessingStepKind::AudioExtract];
        let verification_method =
            if tools.is_tool_trusted_and_available(ExternalToolRequirement::Ffprobe) {
                stages.push(ProcessingStepKind::FfprobeVerify);
                VerificationMethod::FfprobeContainer
            } else {
                VerificationMethod::SizeOnly
            };
        stages.push(ProcessingStepKind::AtomicPublish);

        Ok(AudioExtractionPlan {
            profile: profile.clone(),
            source_format_id: source_format.source_format_id.clone(),
            source_codec: source_codec.clone(),
            source_bitrate_kbps,
            requested_output_bitrate_kbps: requested_bitrate,
            output_extension: target_container.extension().to_string(),
            output_container: target_container.clone(),
            decision: ProcessingDecisionKind::TranscodeRequired,
            source_was_lossy,
            // Explicitly false whenever source was lossy!
            claims_lossless_source_quality: !source_was_lossy,
            lossy_to_lossless_warning,
            estimated_output_size,
            processing_plan: MediaProcessingPlan {
                selected_video_format_id: None,
                selected_audio_format_id: Some(source_format.source_format_id.clone()),
                output_container: target_container.clone(),
                decision: ProcessingDecisionKind::TranscodeRequired,
                required_tools: req_tools,
                required_muxer: Some(muxer.to_string()),
                required_video_encoder: None,
                required_audio_encoder: Some(encoder.to_string()),
                expected_stages: stages,
                ffmpeg_arg_template: args,
                failure_conditions: vec![
                    "ffmpeg_missing_or_untrusted".to_string(),
                    format!("encoder_{}_failed", encoder),
                    "disk_space_exhausted".to_string(),
                ],
                verification_method,
                executable_with_current_tools: true,
            },
            explanation: format!(
                "FFmpeg audio conversion to .{} using encoder '{}' ({} muxer){}.",
                target_container.extension(),
                encoder,
                muxer,
                requested_bitrate
                    .map(|k| format!(" at {} kbps", k))
                    .unwrap_or_default()
            ),
        })
    }

    /// Materializes a shell-free, validated `Vec<String>` argv from a `MediaProcessingPlan`'s
    /// `ffmpeg_arg_template` (Gate 38.4 Phase 19 defense-in-depth contract).
    ///
    /// Security & correctness invariants:
    /// - Requires `plan.decision.requires_ffmpeg()` and `plan.executable_with_current_tools`.
    /// - Rejects relative paths, NUL/control bytes, UNC/device paths, traversal (`..`), and
    ///   FFmpeg protocol prefixes (e.g. `http:`, `concat:`, `pipe:`, `subfile:`) by requiring
    ///   validated absolute local filesystem paths (`validate_safe_destination_root`).
    /// - Validates the final output filename (`validate_safe_output_filename`) and enforces that
    ///   its extension matches `plan.output_container.extension()` (preventing misleading or
    ///   invalid output extensions even when `-f <muxer>` is supplied).
    /// - Preserves the empirically verified `--` end-of-options separator before `<OUTPUT>`
    ///   (proven valid on bundled FFmpeg `N-126374` and protective against leading-dash names).
    /// - Never performs shell interpolation and guarantees zero unreplaced `<...>` placeholders.
    pub fn materialize_ffmpeg_args(
        plan: &MediaProcessingPlan,
        input_primary: &Path,
        input_secondary: Option<&Path>,
        output_path: &Path,
    ) -> Result<Vec<String>, V2Error> {
        if !plan.decision.requires_ffmpeg() || !plan.executable_with_current_tools {
            return Err(V2Error::UnsupportedResource(format!(
                "processing plan decision {:?} cannot be materialized into an executable FFmpeg argv",
                plan.decision
            )));
        }
        if plan.ffmpeg_arg_template.is_empty() {
            return Err(V2Error::InvalidTaskPlan(
                "processing plan requires FFmpeg but ffmpeg_arg_template is empty".to_string(),
            ));
        }

        let primary_str = validate_ffmpeg_local_path(input_primary, "input_primary")?;
        let secondary_str = match input_secondary {
            Some(p) => Some(validate_ffmpeg_local_path(p, "input_secondary")?),
            None => None,
        };
        let output_str = validate_ffmpeg_local_path(output_path, "output_path")?;

        let out_name = output_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| {
                V2Error::InvalidDestinationPath(
                    "FFmpeg output path must include a valid UTF-8 filename".to_string(),
                )
            })?;
        validate_safe_output_filename(out_name)?;

        let expected_ext = plan.output_container.extension();
        let actual_ext = output_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        if actual_ext.is_empty() || !actual_ext.eq_ignore_ascii_case(expected_ext) {
            return Err(V2Error::InvalidDestinationPath(format!(
                "FFmpeg output extension '.{}' does not match planned container '.{}'",
                actual_ext, expected_ext
            )));
        }

        let has_video_placeholder = plan
            .ffmpeg_arg_template
            .iter()
            .any(|t| t == "<INPUT_VIDEO>");
        let has_audio_placeholder = plan
            .ffmpeg_arg_template
            .iter()
            .any(|t| t == "<INPUT_AUDIO>");

        let mut argv = Vec::with_capacity(plan.ffmpeg_arg_template.len());
        for token in &plan.ffmpeg_arg_template {
            if token == "<INPUT_VIDEO>" {
                argv.push(primary_str.clone());
            } else if token == "<INPUT_AUDIO>" {
                if has_video_placeholder {
                    let sec = secondary_str.as_ref().ok_or_else(|| {
                        V2Error::InvalidTaskPlan(
                            "muxing template requires both primary video and secondary audio input paths"
                                .to_string(),
                        )
                    })?;
                    argv.push(sec.clone());
                } else {
                    argv.push(primary_str.clone());
                }
            } else if token == "<OUTPUT>" {
                argv.push(output_str.clone());
            } else {
                if token.contains('\0') || token.chars().any(|c| c.is_control()) {
                    return Err(V2Error::SecurityPolicyRejected(
                        "FFmpeg argument template contains disallowed control characters"
                            .to_string(),
                    ));
                }
                if token.starts_with('<') && token.ends_with('>') {
                    return Err(V2Error::InvalidTaskPlan(format!(
                        "unrecognized FFmpeg placeholder token '{}'",
                        token
                    )));
                }
                argv.push(token.clone());
            }
        }

        if has_video_placeholder && has_audio_placeholder && secondary_str.is_none() {
            return Err(V2Error::InvalidTaskPlan(
                "missing secondary audio input path for muxing template".to_string(),
            ));
        }

        Ok(argv)
    }

    /// Generates and validates a safe Windows output filename with the exact extension matching
    /// `container`. Rejects invalid explicit filenames (path traversal, reserved device names,
    /// BiDi spoofing, ADS colons) rather than silently normalizing attacks (`OUT-08`, `OUT-09`, `EXT-08`, `SEC3-04`).
    /// For `OutputContainer::RawDirect`, preserves an already-present valid file extension
    /// (preventing double extensions like `ubuntu.iso.iso` or `ubuntu.iso.bin`).
    pub fn build_safe_output_filename(
        preferred_filename: Option<&str>,
        fallback_title: Option<&str>,
        container: &OutputContainer,
    ) -> Result<String, V2Error> {
        let ext = validate_container_token(container.extension())?;
        let is_raw_direct = matches!(container, OutputContainer::RawDirect(_));

        if let Some(explicit) = preferred_filename {
            validate_safe_output_filename(explicit)?;
            if is_raw_direct && has_valid_direct_extension(explicit) {
                return Ok(explicit.to_string());
            }
            let stem = strip_matching_or_known_media_extension(explicit, &ext);
            let candidate = format!("{}.{}", stem, ext);
            validate_safe_output_filename(&candidate)?;
            return Ok(candidate);
        }

        let raw_title = fallback_title.unwrap_or("media_download");
        if is_raw_direct {
            let trimmed_raw = raw_title.trim();
            if !trimmed_raw.is_empty()
                && has_valid_direct_extension(trimmed_raw)
                && validate_safe_output_filename(trimmed_raw).is_ok()
            {
                return Ok(trimmed_raw.to_string());
            }
        }
        let sanitized_stem = sanitize_title_to_windows_stem(raw_title, &ext);
        let candidate = format!("{}.{}", sanitized_stem, ext);
        validate_safe_output_filename(&candidate)?;
        Ok(candidate)
    }

    /// Resolves destination confinement and collision policy deterministically (`OUT-10`, `SEC3-04`).
    pub fn resolve_output_path_with_collision(
        destination_root: &Path,
        filename: &str,
        collision_policy: CollisionPolicy,
        existing_filenames: &[String],
    ) -> Result<(String, PathBuf, bool), V2Error> {
        validate_safe_destination_root(destination_root)?;
        validate_safe_output_filename(filename)?;

        let exists_fn = |name: &str| {
            existing_filenames
                .iter()
                .any(|e| e.eq_ignore_ascii_case(name))
                || destination_root.join(name).exists()
        };

        if !exists_fn(filename) {
            let confined = validate_confined_output_path(destination_root, filename)?;
            return Ok((filename.to_string(), confined, false));
        }

        match collision_policy {
            CollisionPolicy::Overwrite => {
                let confined = validate_confined_output_path(destination_root, filename)?;
                Ok((filename.to_string(), confined, true))
            }
            CollisionPolicy::Fail => Err(V2Error::InvalidDestinationPath(format!(
                "output file '{}' already exists and collision policy is Fail",
                filename
            ))),
            CollisionPolicy::AutoRename => {
                let (stem, ext_opt) = split_stem_ext(filename);
                for idx in 1..=9_999u32 {
                    let candidate = match ext_opt {
                        Some(ext) => format!("{} ({}).{}", stem, idx, ext),
                        None => format!("{} ({})", stem, idx),
                    };
                    if !exists_fn(&candidate) {
                        let confined = validate_confined_output_path(destination_root, &candidate)?;
                        return Ok((candidate, confined, false));
                    }
                }
                Err(V2Error::InvalidDestinationPath(
                    "unable to allocate unique auto-renamed filename after 9999 collisions"
                        .to_string(),
                ))
            }
        }
    }
}

fn build_direct_copy_decision(
    video: &CatalogFormatEntry,
    requested_container: &OutputContainer,
) -> OutputDecision {
    let mut req_tools = Vec::new();
    if video
        .tool_dependencies
        .contains(&ExternalToolRequirement::YtDlp)
    {
        req_tools.push(ExternalToolRequirement::YtDlp);
    }
    OutputDecision {
        requested_container: requested_container.clone(),
        final_container: requested_container.clone(),
        decision: ProcessingDecisionKind::DirectCopy,
        stream_copy_feasible: true,
        requires_mux: false,
        requires_transcode: false,
        expected_size: video.size,
        processing_plan: MediaProcessingPlan {
            selected_video_format_id: Some(video.source_format_id.clone()),
            selected_audio_format_id: None,
            output_container: requested_container.clone(),
            decision: ProcessingDecisionKind::DirectCopy,
            required_tools: req_tools,
            required_muxer: None,
            required_video_encoder: None,
            required_audio_encoder: None,
            expected_stages: vec![ProcessingStepKind::AtomicPublish],
            ffmpeg_arg_template: Vec::new(),
            failure_conditions: vec!["source_stream_unavailable".to_string()],
            verification_method: VerificationMethod::SizeOnly,
            executable_with_current_tools: true,
        },
        explanation: format!(
            "Direct stream copy in native .{} container without FFmpeg processing.",
            requested_container.extension()
        ),
        warning: None,
    }
}

fn build_unsupported_decision(
    video: &CatalogFormatEntry,
    separate_audio: Option<&CatalogFormatEntry>,
    requested_container: &OutputContainer,
    reason: &str,
) -> OutputDecision {
    OutputDecision {
        requested_container: requested_container.clone(),
        final_container: requested_container.clone(),
        decision: ProcessingDecisionKind::Unsupported,
        stream_copy_feasible: false,
        requires_mux: separate_audio.is_some(),
        requires_transcode: false,
        expected_size: ResourceSize::Unknown,
        processing_plan: MediaProcessingPlan {
            selected_video_format_id: Some(video.source_format_id.clone()),
            selected_audio_format_id: separate_audio.map(|a| a.source_format_id.clone()),
            output_container: requested_container.clone(),
            decision: ProcessingDecisionKind::Unsupported,
            required_tools: Vec::new(),
            required_muxer: None,
            required_video_encoder: None,
            required_audio_encoder: None,
            expected_stages: Vec::new(),
            ffmpeg_arg_template: Vec::new(),
            failure_conditions: vec![reason.to_string()],
            verification_method: VerificationMethod::None,
            executable_with_current_tools: false,
        },
        explanation: reason.to_string(),
        warning: Some(reason.to_string()),
    }
}

fn build_unsupported_audio_plan(
    source_format: &CatalogFormatEntry,
    profile: &AudioExtractionProfile,
    source_codec: Option<AudioCodecFamily>,
    source_bitrate_kbps: Option<f64>,
    target_container: OutputContainer,
    reason: &str,
) -> AudioExtractionPlan {
    let source_was_lossy = source_codec.as_ref().map(|c| c.is_lossy()).unwrap_or(true);
    AudioExtractionPlan {
        profile: profile.clone(),
        source_format_id: source_format.source_format_id.clone(),
        source_codec,
        source_bitrate_kbps,
        requested_output_bitrate_kbps: None,
        output_extension: target_container.extension().to_string(),
        output_container: target_container.clone(),
        decision: ProcessingDecisionKind::Unsupported,
        source_was_lossy,
        claims_lossless_source_quality: false,
        lossy_to_lossless_warning: None,
        estimated_output_size: ResourceSize::Unknown,
        processing_plan: MediaProcessingPlan {
            selected_video_format_id: None,
            selected_audio_format_id: Some(source_format.source_format_id.clone()),
            output_container: target_container,
            decision: ProcessingDecisionKind::Unsupported,
            required_tools: Vec::new(),
            required_muxer: None,
            required_video_encoder: None,
            required_audio_encoder: None,
            expected_stages: Vec::new(),
            ffmpeg_arg_template: Vec::new(),
            failure_conditions: vec![reason.to_string()],
            verification_method: VerificationMethod::None,
            executable_with_current_tools: false,
        },
        explanation: reason.to_string(),
    }
}

fn required_video_encoder_for_container(container: &OutputContainer) -> Option<&'static str> {
    match container {
        OutputContainer::Mp4 | OutputContainer::Mkv | OutputContainer::Ts => Some("libx264"),
        OutputContainer::Webm => Some("libvpx-vp9"),
        _ => None,
    }
}

fn required_audio_encoder_for_container(container: &OutputContainer) -> Option<&'static str> {
    match container {
        OutputContainer::Mp4 | OutputContainer::M4a | OutputContainer::Ts => Some("aac"),
        OutputContainer::Webm | OutputContainer::Opus => Some("libopus"),
        OutputContainer::Mp3 => Some("libmp3lame"),
        OutputContainer::Flac => Some("flac"),
        OutputContainer::Mkv => Some("aac"),
        OutputContainer::RawDirect(_) => None,
    }
}

fn collect_required_tools(
    primary: &CatalogFormatEntry,
    secondary: Option<&CatalogFormatEntry>,
    needs_ffmpeg: bool,
    ffprobe_available: bool,
) -> Vec<ExternalToolRequirement> {
    let mut out = Vec::new();
    for t in &primary.tool_dependencies {
        out.push(*t);
    }
    if let Some(sec) = secondary {
        for t in &sec.tool_dependencies {
            out.push(*t);
        }
    }
    if needs_ffmpeg {
        out.push(ExternalToolRequirement::Ffmpeg);
        if ffprobe_available {
            out.push(ExternalToolRequirement::Ffprobe);
        }
    }
    out
}

fn dedup_tools(tools: &mut Vec<ExternalToolRequirement>) {
    let mut seen = Vec::with_capacity(tools.len());
    tools.retain(|t| {
        if seen.contains(t) {
            false
        } else {
            seen.push(*t);
            true
        }
    });
}

fn strip_matching_or_known_media_extension<'a>(filename: &'a str, target_ext: &str) -> &'a str {
    const KNOWN_EXTS: &[&str] = &[
        "mp4", "mkv", "webm", "m4a", "mp3", "opus", "ogg", "flac", "ts", "mov", "avi", "wav",
        "aac", "m4v", "weba", "3gp",
    ];
    if let Some((stem, ext)) = filename.rsplit_once('.') {
        if !stem.is_empty()
            && (ext.eq_ignore_ascii_case(target_ext)
                || KNOWN_EXTS
                    .iter()
                    .any(|known| ext.eq_ignore_ascii_case(known)))
        {
            return stem;
        }
    }
    filename
}

fn validate_ffmpeg_local_path(path: &Path, label: &str) -> Result<String, V2Error> {
    if !path.is_absolute() {
        return Err(V2Error::InvalidDestinationPath(format!(
            "FFmpeg {} must be an absolute local path (relative or option-like paths rejected)",
            label
        )));
    }
    validate_safe_destination_root(path)?;
    let s = path.to_str().ok_or_else(|| {
        V2Error::InvalidDestinationPath(format!("FFmpeg {} is not valid UTF-8", label))
    })?;
    if s.starts_with('-') {
        return Err(V2Error::SecurityPolicyRejected(format!(
            "FFmpeg {} must not start with '-'",
            label
        )));
    }
    // Reject FFmpeg protocol smuggling (e.g. `http:...`, `concat:...`, `file:...`, `pipe:...`)
    // while allowing standard Windows drive letters (`C:\...`).
    if let Some(colon_idx) = s.find(':') {
        let is_windows_drive = colon_idx == 1
            && s.as_bytes()[0].is_ascii_alphabetic()
            && matches!(s.as_bytes().get(2), Some(b'\\') | Some(b'/'));
        if !is_windows_drive {
            return Err(V2Error::SecurityPolicyRejected(format!(
                "FFmpeg {} contains disallowed protocol/colon syntax",
                label
            )));
        }
    }
    Ok(s.to_string())
}

fn has_valid_direct_extension(filename: &str) -> bool {
    matches!(
        filename.rsplit_once('.'),
        Some((stem, ext))
            if !stem.is_empty()
                && !ext.is_empty()
                && ext.len() <= 16
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
    )
}

fn split_stem_ext(filename: &str) -> (&str, Option<&str>) {
    match filename.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, Some(ext)),
        _ => (filename, None),
    }
}

fn sanitize_title_to_windows_stem(raw: &str, target_ext: &str) -> String {
    const FORBIDDEN: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let cleaned = sanitize_metadata_text(raw, 180);
    let mut out = String::with_capacity(cleaned.len());
    for ch in cleaned.chars() {
        if FORBIDDEN.contains(&ch) {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let out = out.replace("..", "_");
    let trimmed = out
        .trim()
        .trim_end_matches(['.', ' '])
        .trim_start_matches(' ');
    let candidate = if trimmed.is_empty() {
        "media_download".to_string()
    } else {
        strip_matching_or_known_media_extension(trimmed, target_ext)
            .trim()
            .trim_end_matches(['.', ' '])
            .to_string()
    };
    let final_stem = if candidate.is_empty() {
        "media_download".to_string()
    } else {
        candidate
    };
    if RESERVED.iter().any(|r| final_stem.eq_ignore_ascii_case(r)) {
        format!("{}_media", final_stem)
    } else {
        final_stem
    }
}
