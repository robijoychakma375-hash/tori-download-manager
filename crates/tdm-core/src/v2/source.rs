use serde::{Deserialize, Serialize};

use crate::types::JobType;

/// Classification of the user-supplied download resource (Gate 38.1 Phase 2).
/// Note: Classifying a resource does NOT automatically mean it is downloadable/supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    DirectHttp,
    SingleMedia,
    Playlist,
    DynamicMixRadio,
    Hls,
    Dash,
    LiveStream,
    Torrent,
    Unsupported,
}

impl SourceKind {
    /// Indicates whether the current TORI engine supports downloading this resource directly
    /// without isolation or user disambiguation.
    pub const fn is_directly_downloadable(self) -> bool {
        matches!(
            self,
            Self::DirectHttp
                | Self::SingleMedia
                | Self::Hls
                | Self::Dash
                | Self::LiveStream
                | Self::Torrent
        )
    }

    /// Maps into legacy `v1.0.9` `JobType` where a direct equivalent exists.
    pub const fn to_legacy_job_type(self) -> Option<JobType> {
        match self {
            Self::DirectHttp => Some(JobType::HttpFile),
            Self::SingleMedia => Some(JobType::ManagedMedia),
            Self::Hls => Some(JobType::HlsVod),
            Self::Dash => Some(JobType::DashVod),
            Self::LiveStream => Some(JobType::LiveStream),
            Self::Torrent => Some(JobType::Torrent),
            Self::Playlist | Self::DynamicMixRadio | Self::Unsupported => None,
        }
    }

    /// Reverse projection from legacy `v1.0.9` `JobType`.
    pub const fn from_legacy_job_type(job_type: JobType) -> Self {
        match job_type {
            JobType::HttpFile => Self::DirectHttp,
            JobType::ManagedMedia => Self::SingleMedia,
            JobType::HlsVod => Self::Hls,
            JobType::DashVod => Self::Dash,
            JobType::LiveStream => Self::LiveStream,
            JobType::Torrent => Self::Torrent,
        }
    }
}

/// Stable provenance identity for a download source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceIdentity {
    /// Original user-provided or Companion-provided URL (credentials stripped on validation).
    pub source_url: String,
    /// Canonicalized single-resource URL (e.g., Mix/tracking params stripped).
    pub canonical_url: String,
    /// Optional platform identifier (e.g., "youtube", "vimeo", "direct").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// Optional platform-stable media ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
}

/// High-level user download intent captured in Add New Download V2 or Companion handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserIntent {
    DirectFile,
    VideoDownload,
    AudioExtraction,
    LiveCapture,
    TorrentDownload,
}
