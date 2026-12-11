use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::v2::capabilities::{
    CollisionPolicy, ProcessingStepKind, ResourceSize, VerificationMethod,
};
use crate::v2::error::V2Error;
use crate::v2::validation::{validate_safe_destination_root, validate_safe_output_filename};

/// Output container format bound into a `TaskPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputContainer {
    Mp4,
    Mkv,
    Webm,
    Mp3,
    M4a,
    Opus,
    Flac,
    Ts,
    RawDirect(String),
}

impl OutputContainer {
    pub fn extension(&self) -> &str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Webm => "webm",
            Self::Mp3 => "mp3",
            Self::M4a => "m4a",
            Self::Opus => "opus",
            Self::Flac => "flac",
            Self::Ts => "ts",
            Self::RawDirect(ext) => ext.as_str(),
        }
    }

    pub const fn is_audio_only(&self) -> bool {
        matches!(self, Self::Mp3 | Self::M4a | Self::Opus | Self::Flac)
    }

    /// Checks basic container/codec stream-copy compatibility for validated task plans.
    pub fn is_video_codec_compatible(&self, video_codec: &str) -> bool {
        let vc = video_codec.trim().to_ascii_lowercase();
        if vc.is_empty() || vc == "none" {
            return self.is_audio_only();
        }
        match self {
            Self::Mp4 => {
                vc.starts_with("avc")
                    || vc.starts_with("h264")
                    || vc.starts_with("hev")
                    || vc.starts_with("hvc")
                    || vc.starts_with("h265")
                    || vc.starts_with("av01")
                    || vc == "av1"
                    || vc.starts_with("vp9")
                    || vc.starts_with("vp09")
                    || vc.starts_with("mp4v")
                    || vc == "mpeg4"
            }
            Self::Webm => {
                vc.starts_with("vp8")
                    || vc.starts_with("vp9")
                    || vc.starts_with("vp09")
                    || vc.starts_with("av01")
                    || vc == "av1"
            }
            Self::Mkv | Self::Ts | Self::RawDirect(_) => true,
            Self::Mp3 | Self::M4a | Self::Opus | Self::Flac => false,
        }
    }
}

/// High-level output profile selected by the user or Companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputProfile {
    Video,
    AudioExtract,
    DirectFile,
    LiveCapture,
    TorrentPayload,
}

/// Behavior when an explicitly chosen format ID is unavailable at download execution time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FallbackPolicy {
    /// Never silently downgrade an explicit user quality selection.
    #[default]
    StrictPrompt,
    /// Allow controlled preset fallback (used for legacy/quick Companion handoffs).
    ApprovedPreset,
}

/// Validated format binding attached to a `TaskPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatSelection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_format_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_format_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_stream_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_stream_url: Option<String>,
    pub container: OutputContainer,
    pub requires_mux: bool,
    pub requires_transcode: bool,
    pub expected_size: ResourceSize,
    #[serde(default)]
    pub fallback_policy: FallbackPolicy,
}

/// Validates a format identifier against CLI injection, whitespace, control characters,
/// and synthetic UI array-index markers (`idx:*`, `index:*`).
pub fn validate_stable_format_id(format_id: &str) -> Result<(), V2Error> {
    let trimmed = format_id.trim();
    if trimmed.is_empty() {
        return Err(V2Error::InvalidTaskPlan(
            "format_id must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with('-') {
        return Err(V2Error::InvalidTaskPlan(
            "format_id must not start with '-' (CLI flag injection rejected)".to_string(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("idx:") || lower.starts_with("index:") || lower.starts_with("row:") {
        return Err(V2Error::InvalidTaskPlan(format!(
            "format_id '{}' appears to be a UI array index rather than a stable format identifier",
            trimmed
        )));
    }
    if trimmed.len() > 128
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/'))
    {
        return Err(V2Error::InvalidTaskPlan(format!(
            "format_id '{}' contains disallowed characters",
            trimmed
        )));
    }
    Ok(())
}

/// Destination, staging, collision, processing, and integrity plan for a task output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputPlan {
    pub destination_root: PathBuf,
    pub final_filename: String,
    pub temp_path: PathBuf,
    pub container: OutputContainer,
    pub collision_policy: CollisionPolicy,
    pub processing_steps: Vec<ProcessingStepKind>,
    pub verification_method: VerificationMethod,
}

impl OutputPlan {
    /// Validates destination root, sanitized filename, temporary staging path,
    /// and absence of path escape / Windows reserved-name issues.
    pub fn validate(&self) -> Result<(), V2Error> {
        validate_safe_destination_root(&self.destination_root)?;
        validate_safe_output_filename(&self.final_filename)?;
        validate_safe_destination_root(&self.temp_path)?;
        if self.temp_path == self.destination_root.join(&self.final_filename) {
            return Err(V2Error::InvalidTaskPlan(
                "temp_path must be distinct from the final published output path".to_string(),
            ));
        }
        Ok(())
    }

    pub fn final_path(&self) -> PathBuf {
        self.destination_root.join(&self.final_filename)
    }

    pub fn requires_processing(&self) -> bool {
        self.processing_steps.iter().any(|s| s.requires_ffmpeg())
    }
}
