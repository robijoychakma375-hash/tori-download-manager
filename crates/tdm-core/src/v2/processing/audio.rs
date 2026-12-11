//! Audio Extraction & Transcoding Engine (Gate 38.6 Phase 6).
//!
//! Implements strict shell-free FFmpeg audio stream extraction and profile-driven conversion:
//! - Original: lossless direct stream copy (`-vn -c:a copy`)
//! - M4A: AAC copy or high-quality AAC encoding (`-c:a aac -b:a 192k`)
//! - MP3: LAME VBR/CBR encoding (`-c:a libmp3lame -q:a 2` / `-b:a 320k`)
//! - Opus: libopus encoding (`-c:a libopus -b:a 160k`)
//! - FLAC: lossless conversion (`-c:a flac`)

use std::path::PathBuf;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::v2::catalog::AudioCodecFamily;
use crate::v2::error::V2Error;
use crate::v2::output::AudioExtractionProfile;
use crate::v2::processing::executor::{
    FFmpegExecutor, ProcessingProgress, DEFAULT_PROCESSING_TIMEOUT,
};

/// Specification for audio extraction.
#[derive(Debug, Clone)]
pub struct AudioExtractSpec {
    pub input_path: PathBuf,
    pub profile: AudioExtractionProfile,
    pub output_path: PathBuf,
    pub source_codec: Option<AudioCodecFamily>,
    pub allow_transcode: bool,
    pub custom_bitrate_kbps: Option<u32>,
}

/// Orchestrator for audio stream extraction and conversion.
pub struct AudioExtractor {
    executor: FFmpegExecutor,
}

impl AudioExtractor {
    pub fn new(ffmpeg_binary: impl Into<PathBuf>) -> Self {
        Self {
            executor: FFmpegExecutor::new(ffmpeg_binary),
        }
    }

    /// Builds FFmpeg argument list for audio extraction.
    pub fn build_arguments(spec: &AudioExtractSpec) -> Result<Vec<String>, V2Error> {
        let mut args = vec![
            "-i".to_string(),
            spec.input_path.to_string_lossy().to_string(),
            "-vn".to_string(),
            "-map".to_string(),
            "0:a:0".to_string(),
        ];

        match spec.profile {
            AudioExtractionProfile::OriginalAudio => {
                args.push("-c:a".to_string());
                args.push("copy".to_string());
            }
            AudioExtractionProfile::M4a {
                target_bitrate_kbps,
            } => {
                if spec.source_codec == Some(AudioCodecFamily::Aac) {
                    // Lossless stream copy if source is already AAC
                    args.push("-c:a".to_string());
                    args.push("copy".to_string());
                } else if spec.allow_transcode {
                    args.push("-c:a".to_string());
                    args.push("aac".to_string());
                    let kbps = spec
                        .custom_bitrate_kbps
                        .or(target_bitrate_kbps)
                        .unwrap_or(192);
                    args.push("-b:a".to_string());
                    args.push(format!("{}k", kbps));
                } else {
                    return Err(V2Error::ProcessingError(
                        "Source is not AAC and transcoding is disabled".to_string(),
                    ));
                }
            }
            AudioExtractionProfile::Mp3 {
                target_bitrate_kbps,
            } => {
                if spec.source_codec == Some(AudioCodecFamily::Mp3) {
                    args.push("-c:a".to_string());
                    args.push("copy".to_string());
                } else if spec.allow_transcode {
                    args.push("-c:a".to_string());
                    args.push("libmp3lame".to_string());
                    let kbps = spec.custom_bitrate_kbps.unwrap_or(target_bitrate_kbps);
                    args.push("-b:a".to_string());
                    args.push(format!("{}k", kbps));
                } else {
                    return Err(V2Error::ProcessingError(
                        "Source is not MP3 and transcoding is disabled".to_string(),
                    ));
                }
            }
            AudioExtractionProfile::Opus {
                target_bitrate_kbps,
            } => {
                if spec.source_codec == Some(AudioCodecFamily::Opus) {
                    args.push("-c:a".to_string());
                    args.push("copy".to_string());
                } else if spec.allow_transcode {
                    args.push("-c:a".to_string());
                    args.push("libopus".to_string());
                    let kbps = spec.custom_bitrate_kbps.unwrap_or(target_bitrate_kbps);
                    args.push("-b:a".to_string());
                    args.push(format!("{}k", kbps));
                } else {
                    return Err(V2Error::ProcessingError(
                        "Source is not Opus and transcoding is disabled".to_string(),
                    ));
                }
            }
            AudioExtractionProfile::Flac => {
                if spec.source_codec == Some(AudioCodecFamily::Flac) {
                    args.push("-c:a".to_string());
                    args.push("copy".to_string());
                } else if spec.allow_transcode {
                    args.push("-c:a".to_string());
                    args.push("flac".to_string());
                } else {
                    return Err(V2Error::ProcessingError(
                        "Source is not FLAC and transcoding is disabled".to_string(),
                    ));
                }
            }
        }

        // Output file
        args.push(spec.output_path.to_string_lossy().to_string());

        Ok(args)
    }

    /// Executes the audio extraction.
    pub async fn extract<F>(
        &self,
        spec: &AudioExtractSpec,
        cancel_token: &CancellationToken,
        timeout: Option<Duration>,
        on_progress: F,
    ) -> Result<PathBuf, V2Error>
    where
        F: FnMut(&ProcessingProgress) + Send,
    {
        if !spec.input_path.exists() {
            return Err(V2Error::ProcessingError(format!(
                "Input audio/media file not found: {}",
                spec.input_path.display()
            )));
        }

        if let Some(parent) = spec.output_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                V2Error::ProcessingError(format!("Failed to create output directory: {}", e))
            })?;
        }

        let args = Self::build_arguments(spec)?;
        let timeout_dur = timeout.unwrap_or(DEFAULT_PROCESSING_TIMEOUT);

        info!(
            "Starting audio extraction -> {} (profile: {:?})",
            spec.output_path.display(),
            spec.profile
        );

        self.executor
            .execute(&args, cancel_token, timeout_dur, on_progress)
            .await?;

        if !spec.output_path.exists() {
            return Err(V2Error::ProcessingError(format!(
                "Audio extraction completed but output file does not exist at {}",
                spec.output_path.display()
            )));
        }

        Ok(spec.output_path.clone())
    }
}
