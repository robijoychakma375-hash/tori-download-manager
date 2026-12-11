//! Stream Remuxing & Container Conversion Engine (Gate 38.6 Phase 5).
//!
//! Implements strict shell-free FFmpeg stream copy and remuxing without transcoding,
//! supporting MP4 (`-movflags +faststart`), MKV, WebM, and TS containers,
//! single-stream or dual-stream inputs, and video-only output profiles.

use std::path::PathBuf;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::v2::error::V2Error;
use crate::v2::format::OutputContainer;
use crate::v2::processing::executor::{
    FFmpegExecutor, ProcessingProgress, DEFAULT_PROCESSING_TIMEOUT,
};

/// Specification for a stream remuxing operation.
#[derive(Debug, Clone)]
pub struct RemuxSpec {
    pub video_path: PathBuf,
    pub audio_path: Option<PathBuf>,
    pub output_container: OutputContainer,
    pub output_path: PathBuf,
    pub video_only: bool,
}

/// Orchestrator for stream copy and container remuxing.
pub struct StreamMuxer {
    executor: FFmpegExecutor,
}

impl StreamMuxer {
    pub fn new(ffmpeg_binary: impl Into<PathBuf>) -> Self {
        Self {
            executor: FFmpegExecutor::new(ffmpeg_binary),
        }
    }

    /// Builds the exact command arguments for remuxing.
    pub fn build_arguments(spec: &RemuxSpec) -> Result<Vec<String>, V2Error> {
        let mut args = Vec::new();

        // 1. Add input files
        args.push("-i".to_string());
        args.push(spec.video_path.to_string_lossy().to_string());

        if let Some(ref audio_path) = spec.audio_path {
            if !spec.video_only {
                args.push("-i".to_string());
                args.push(audio_path.to_string_lossy().to_string());
            }
        }

        // 2. Stream mapping & codec copy
        if spec.video_only || spec.audio_path.is_none() {
            args.push("-map".to_string());
            args.push("0:v:0".to_string());
            args.push("-c:v".to_string());
            args.push("copy".to_string());
            if spec.video_only {
                args.push("-an".to_string());
            }
        } else {
            args.push("-map".to_string());
            args.push("0:v:0".to_string());
            args.push("-map".to_string());
            args.push("1:a:0".to_string());
            args.push("-c:v".to_string());
            args.push("copy".to_string());
            args.push("-c:a".to_string());
            args.push("copy".to_string());
        }

        // 3. Container-specific options
        match spec.output_container {
            OutputContainer::Mp4 | OutputContainer::M4a => {
                args.push("-movflags".to_string());
                args.push("+faststart".to_string());
            }
            OutputContainer::Ts => {
                args.push("-mpegts_copyts".to_string());
                args.push("1".to_string());
            }
            OutputContainer::Mkv | OutputContainer::Webm => {
                // Default options
            }
            OutputContainer::RawDirect(_)
            | OutputContainer::Mp3
            | OutputContainer::Opus
            | OutputContainer::Flac => {
                // Direct or audio-only containers
            }
        }

        // 4. Output target
        args.push(spec.output_path.to_string_lossy().to_string());

        Ok(args)
    }

    /// Executes the remuxing operation.
    pub async fn remux<F>(
        &self,
        spec: &RemuxSpec,
        cancel_token: &CancellationToken,
        timeout: Option<Duration>,
        on_progress: F,
    ) -> Result<PathBuf, V2Error>
    where
        F: FnMut(&ProcessingProgress) + Send,
    {
        if !spec.video_path.exists() {
            return Err(V2Error::ProcessingError(format!(
                "Video input file not found: {}",
                spec.video_path.display()
            )));
        }

        if let Some(ref audio_path) = spec.audio_path {
            if !spec.video_only && !audio_path.exists() {
                return Err(V2Error::ProcessingError(format!(
                    "Audio input file not found: {}",
                    audio_path.display()
                )));
            }
        }

        if let Some(parent) = spec.output_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                V2Error::ProcessingError(format!("Failed to create output directory: {}", e))
            })?;
        }

        let args = Self::build_arguments(spec)?;
        let timeout_dur = timeout.unwrap_or(DEFAULT_PROCESSING_TIMEOUT);

        info!(
            "Starting stream remuxing -> {} (container: {:?})",
            spec.output_path.display(),
            spec.output_container
        );

        self.executor
            .execute(&args, cancel_token, timeout_dur, on_progress)
            .await?;

        if !spec.output_path.exists() {
            return Err(V2Error::ProcessingError(format!(
                "Remuxing completed but output file does not exist at {}",
                spec.output_path.display()
            )));
        }

        Ok(spec.output_path.clone())
    }
}
