use serde::{Deserialize, Serialize};

/// Explicit, honest resume capability taxonomy (Gate 38.0 / Gate 38.1 Phase 2).
/// Never conflates yt-dlp or HLS segment checkpoints with HTTP RFC 9110 byte-exact Range resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeCapability {
    /// RFC 9110 `206 Partial Content` + validator (`If-Range` strong ETag / `Last-Modified`).
    ByteExactRange,
    /// Segment- or part-level continuation (HLS/DASH segment index, yt-dlp `.part`/`.ytdl`, BitTorrent pieces).
    SegmentCheckpoint,
    /// Stream cannot safely resume mid-payload; retry restarts cleanly from byte 0.
    RestartOnly,
    /// Resource cannot be resumed or replayed (e.g., ephemeral live feed without DVR or unsupported source).
    NotSupported,
}

impl ResumeCapability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ByteExactRange => "byte_exact",
            Self::SegmentCheckpoint => "segment_checkpoint",
            Self::RestartOnly => "restart_only",
            Self::NotSupported => "not_supported",
        }
    }

    pub const fn supports_byte_range(self) -> bool {
        matches!(self, Self::ByteExactRange)
    }

    pub const fn supports_pause_resume(self) -> bool {
        matches!(self, Self::ByteExactRange | Self::SegmentCheckpoint)
    }
}

/// Honest representation of known vs estimated vs unknown resource byte sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeAccuracy {
    Exact,
    Estimated,
    Unknown,
}

/// Type-safe resource size that cannot falsely encode an unknown total as `0` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "accuracy", content = "bytes", rename_all = "snake_case")]
pub enum ResourceSize {
    Exact(u64),
    Estimated(u64),
    Unknown,
}

impl ResourceSize {
    pub const fn accuracy(self) -> SizeAccuracy {
        match self {
            Self::Exact(_) => SizeAccuracy::Exact,
            Self::Estimated(_) => SizeAccuracy::Estimated,
            Self::Unknown => SizeAccuracy::Unknown,
        }
    }

    /// Returns `Some(bytes)` only when exact or estimated; returns `None` for `Unknown`.
    pub const fn bytes(self) -> Option<u64> {
        match self {
            Self::Exact(b) | Self::Estimated(b) => Some(b),
            Self::Unknown => None,
        }
    }

    /// Returns `Some(bytes)` strictly when exact (authoritative `Content-Length`).
    pub const fn exact_bytes(self) -> Option<u64> {
        match self {
            Self::Exact(b) => Some(b),
            Self::Estimated(_) | Self::Unknown => None,
        }
    }

    pub const fn is_unknown(self) -> bool {
        matches!(self, Self::Unknown)
    }
}

/// Transfer backend bound inside an immutable `TaskPlan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStrategy {
    HttpMultiChunk,
    HttpSingleStream,
    YtDlpManaged,
    HlsSegmented,
    DashSegmented,
    LiveCapture,
    BitTorrent,
}

impl TransferStrategy {
    pub const fn max_supported_connections(self) -> u8 {
        match self {
            Self::HttpMultiChunk => 32,
            Self::HlsSegmented | Self::DashSegmented => 8,
            Self::HttpSingleStream | Self::YtDlpManaged | Self::LiveCapture => 1,
            Self::BitTorrent => 32,
        }
    }

    pub const fn default_resume_capability(self) -> ResumeCapability {
        match self {
            Self::HttpMultiChunk => ResumeCapability::ByteExactRange,
            Self::HttpSingleStream => ResumeCapability::RestartOnly,
            Self::YtDlpManaged | Self::HlsSegmented | Self::DashSegmented | Self::BitTorrent => {
                ResumeCapability::SegmentCheckpoint
            }
            Self::LiveCapture => ResumeCapability::RestartOnly,
        }
    }
}

/// External tool dependencies required by a task plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalToolRequirement {
    YtDlp,
    Ffmpeg,
    Ffprobe,
}

/// Post-transfer media processing and verification steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingStepKind {
    Mux,
    Remux,
    AudioExtract,
    Subtitles,
    Metadata,
    Thumbnail,
    FfprobeVerify,
    AtomicPublish,
}

impl ProcessingStepKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mux => "mux",
            Self::Remux => "remux",
            Self::AudioExtract => "audio_extract",
            Self::Subtitles => "subtitles",
            Self::Metadata => "metadata",
            Self::Thumbnail => "thumbnail",
            Self::FfprobeVerify => "ffprobe_verify",
            Self::AtomicPublish => "atomic_publish",
        }
    }

    pub const fn requires_ffmpeg(self) -> bool {
        matches!(
            self,
            Self::Mux
                | Self::Remux
                | Self::AudioExtract
                | Self::Subtitles
                | Self::Metadata
                | Self::Thumbnail
        )
    }

    pub const fn requires_ffprobe(self) -> bool {
        matches!(self, Self::FfprobeVerify)
    }
}

/// Expected output verification method before atomic publication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationMethod {
    ContiguousChunks,
    FfprobeContainer,
    Sha256Expected(String),
    SizeOnly,
    None,
}

/// Destination filename collision policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CollisionPolicy {
    #[default]
    AutoRename,
    Overwrite,
    Fail,
}

impl CollisionPolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AutoRename => "auto_rename",
            Self::Overwrite => "overwrite",
            Self::Fail => "fail",
        }
    }
}
