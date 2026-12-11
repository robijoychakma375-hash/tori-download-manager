//! FFprobe Verification Contract & Media Inspection (Gate 38.6 Phase 7).
//!
//! Executes bundled FFprobe shell-free to inspect container format, stream counts,
//! codec identities, and duration tolerances. Enforces structural media validity before
//! atomic finalization.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::v2::catalog::{AudioCodecFamily, VideoCodecFamily};
use crate::v2::error::V2Error;
use crate::v2::format::OutputContainer;
use crate::v2::processing::supervisor::ProcessSupervisor;

const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// Stream metadata inspected by FFprobe.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ProbeStream {
    pub index: u32,
    #[serde(default)]
    pub codec_name: Option<String>,
    #[serde(default)]
    pub codec_type: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub channels: Option<u32>,
    #[serde(default)]
    pub sample_rate: Option<String>,
    #[serde(default)]
    pub duration: Option<String>,
}

/// Container format metadata inspected by FFprobe.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ProbeFormat {
    #[serde(default)]
    pub format_name: Option<String>,
    #[serde(default)]
    pub duration: Option<String>,
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub bit_rate: Option<String>,
}

/// Parsed JSON result from FFprobe inspection.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ProbeResult {
    #[serde(default)]
    pub streams: Vec<ProbeStream>,
    pub format: Option<ProbeFormat>,
}

impl ProbeResult {
    pub fn has_video_stream(&self) -> bool {
        self.streams
            .iter()
            .any(|s| s.codec_type.as_deref() == Some("video"))
    }

    pub fn has_audio_stream(&self) -> bool {
        self.streams
            .iter()
            .any(|s| s.codec_type.as_deref() == Some("audio"))
    }

    pub fn video_streams(&self) -> Vec<&ProbeStream> {
        self.streams
            .iter()
            .filter(|s| s.codec_type.as_deref() == Some("video"))
            .collect()
    }

    pub fn audio_streams(&self) -> Vec<&ProbeStream> {
        self.streams
            .iter()
            .filter(|s| s.codec_type.as_deref() == Some("audio"))
            .collect()
    }

    pub fn primary_video_codec(&self) -> Option<&str> {
        self.video_streams()
            .first()
            .and_then(|s| s.codec_name.as_deref())
    }

    pub fn primary_audio_codec(&self) -> Option<&str> {
        self.audio_streams()
            .first()
            .and_then(|s| s.codec_name.as_deref())
    }

    pub fn duration_secs(&self) -> Option<f64> {
        if let Some(ref fmt) = self.format {
            if let Some(ref d) = fmt.duration {
                if let Ok(val) = d.parse::<f64>() {
                    if val > 0.0 {
                        return Some(val);
                    }
                }
            }
        }
        for s in &self.streams {
            if let Some(ref d) = s.duration {
                if let Ok(val) = d.parse::<f64>() {
                    if val > 0.0 {
                        return Some(val);
                    }
                }
            }
        }
        None
    }

    /// Verifies that container format matches expected output container.
    pub fn verify_container(&self, expected: &OutputContainer) -> Result<(), V2Error> {
        let fmt_name = self
            .format
            .as_ref()
            .and_then(|f| f.format_name.as_deref())
            .unwrap_or_default()
            .to_lowercase();

        let matches = match expected {
            OutputContainer::Mp4 => {
                fmt_name.contains("mp4") || fmt_name.contains("mov") || fmt_name.contains("m4a")
            }
            OutputContainer::Mkv => fmt_name.contains("matroska"),
            OutputContainer::Webm => fmt_name.contains("webm") || fmt_name.contains("matroska"),
            OutputContainer::M4a => {
                fmt_name.contains("m4a") || fmt_name.contains("mp4") || fmt_name.contains("ipod")
            }
            OutputContainer::Mp3 => fmt_name.contains("mp3"),
            OutputContainer::Opus => fmt_name.contains("ogg") || fmt_name.contains("opus"),
            OutputContainer::Flac => fmt_name.contains("flac"),
            OutputContainer::Ts => fmt_name.contains("mpegts"),
            OutputContainer::RawDirect(_) => true,
        };

        if !matches {
            return Err(V2Error::VerificationError(format!(
                "Container mismatch: expected {:?}, FFprobe reported format '{}'",
                expected, fmt_name
            )));
        }
        Ok(())
    }

    /// Verifies expected stream composition (video and/or audio presence).
    pub fn verify_streams(&self, expect_video: bool, expect_audio: bool) -> Result<(), V2Error> {
        if expect_video && !self.has_video_stream() {
            return Err(V2Error::VerificationError(
                "Verification failed: expected video stream but none found".to_string(),
            ));
        }
        if !expect_video && self.has_video_stream() {
            return Err(V2Error::VerificationError(
                "Verification failed: unexpected video stream present in audio-only output"
                    .to_string(),
            ));
        }
        if expect_audio && !self.has_audio_stream() {
            return Err(V2Error::VerificationError(
                "Verification failed: expected audio stream but none found".to_string(),
            ));
        }
        if !expect_audio && self.has_audio_stream() {
            return Err(V2Error::VerificationError(
                "Verification failed: unexpected audio stream present in video-only output"
                    .to_string(),
            ));
        }
        Ok(())
    }

    /// Verifies that codecs match the expected families.
    pub fn verify_codecs(
        &self,
        expected_vcodec: Option<VideoCodecFamily>,
        expected_acodec: Option<AudioCodecFamily>,
    ) -> Result<(), V2Error> {
        if let Some(v_fam) = expected_vcodec {
            let actual = self.primary_video_codec().unwrap_or("none");
            let ok = match v_fam {
                VideoCodecFamily::H264 => actual.contains("h264") || actual.contains("avc"),
                VideoCodecFamily::Vp9 => actual.contains("vp9"),
                VideoCodecFamily::Av1 => actual.contains("av1") || actual.contains("av01"),
                VideoCodecFamily::Hevc => actual.contains("hevc") || actual.contains("h265"),
                VideoCodecFamily::Vp8 => actual.contains("vp8"),
                VideoCodecFamily::Mpeg4 => actual.contains("mp4") || actual.contains("mpeg4"),
                VideoCodecFamily::Theora => actual.contains("theora"),
                VideoCodecFamily::Unknown(_) => true,
            };
            if !ok {
                return Err(V2Error::VerificationError(format!(
                    "Video codec mismatch: expected {:?}, actual '{}'",
                    v_fam, actual
                )));
            }
        }

        if let Some(a_fam) = expected_acodec {
            let actual = self.primary_audio_codec().unwrap_or("none");
            let ok = match a_fam {
                AudioCodecFamily::Aac => actual.contains("aac"),
                AudioCodecFamily::Opus => actual.contains("opus"),
                AudioCodecFamily::Mp3 => actual.contains("mp3"),
                AudioCodecFamily::Flac => actual.contains("flac"),
                AudioCodecFamily::Vorbis => actual.contains("vorbis"),
                AudioCodecFamily::Alac => actual.contains("alac"),
                AudioCodecFamily::Pcm => actual.contains("pcm"),
                AudioCodecFamily::Eac3 => actual.contains("eac3"),
                AudioCodecFamily::Ac3 => actual.contains("ac3"),
                AudioCodecFamily::Unknown(_) => true,
            };
            if !ok {
                return Err(V2Error::VerificationError(format!(
                    "Audio codec mismatch: expected {:?}, actual '{}'",
                    a_fam, actual
                )));
            }
        }

        Ok(())
    }

    /// Verifies duration against expected duration within tolerance.
    pub fn verify_duration_tolerance(
        &self,
        expected_secs: Option<f64>,
        tolerance_secs: f64,
    ) -> Result<(), V2Error> {
        if let Some(expected) = expected_secs {
            if let Some(actual) = self.duration_secs() {
                let diff = (actual - expected).abs();
                if diff > tolerance_secs {
                    return Err(V2Error::VerificationError(format!(
                        "Duration tolerance exceeded: expected {:.2}s, actual {:.2}s (diff {:.2}s > max {:.2}s)",
                        expected, actual, diff, tolerance_secs
                    )));
                }
            } else {
                warn!("Could not determine stream duration from FFprobe to verify tolerance");
            }
        }
        Ok(())
    }

    /// Verifies basic structural integrity: non-empty streams and valid format header.
    pub fn verify_structural_integrity(&self) -> Result<(), V2Error> {
        if self.streams.is_empty() {
            return Err(V2Error::VerificationError(
                "Structural verification failed: file has 0 streams".to_string(),
            ));
        }
        if self.format.is_none() {
            return Err(V2Error::VerificationError(
                "Structural verification failed: file has no format header".to_string(),
            ));
        }
        Ok(())
    }
}

/// Shell-free FFprobe runner.
pub struct FFprobeVerifier {
    ffprobe_binary: PathBuf,
}

impl FFprobeVerifier {
    pub fn new(ffprobe_binary: impl Into<PathBuf>) -> Self {
        Self {
            ffprobe_binary: ffprobe_binary.into(),
        }
    }

    /// Probes a media file and parses its JSON output.
    pub async fn probe(
        &self,
        media_path: &Path,
        cancel_token: &CancellationToken,
        timeout: Option<Duration>,
    ) -> Result<ProbeResult, V2Error> {
        if cancel_token.is_cancelled() {
            return Err(V2Error::ProcessingCancelled);
        }

        if !self.ffprobe_binary.exists() {
            return Err(V2Error::VerificationError(format!(
                "FFprobe binary not found at {}",
                self.ffprobe_binary.display()
            )));
        }

        if !media_path.exists() {
            return Err(V2Error::VerificationError(format!(
                "Target media file to probe does not exist: {}",
                media_path.display()
            )));
        }

        let supervisor = ProcessSupervisor::new()?;
        let mut cmd = Command::new(&self.ffprobe_binary);

        let args = vec![
            "-v".to_string(),
            "error".to_string(),
            "-show_entries".to_string(),
            "format=format_name,duration,size,bit_rate:stream=index,codec_name,codec_type,width,height,channels,sample_rate,duration".to_string(),
            "-of".to_string(),
            "json".to_string(),
            media_path.to_string_lossy().to_string(),
        ];

        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        debug!("Running FFprobe on {}", media_path.display());

        let mut child = supervisor.spawn(&mut cmd)?;
        let stdout = child.stdout.take().ok_or_else(|| {
            V2Error::VerificationError("Failed to capture FFprobe stdout".to_string())
        })?;

        let timeout_dur = timeout.unwrap_or(DEFAULT_PROBE_TIMEOUT);
        let deadline = tokio::time::Instant::now() + timeout_dur;

        let mut stdout_buf = Vec::new();
        let mut reader = tokio::io::BufReader::new(stdout);
        use tokio::io::AsyncReadExt;

        tokio::select! {
            biased;

            _ = cancel_token.cancelled() => {
                let _ = supervisor.terminate_tree();
                return Err(V2Error::ProcessingCancelled);
            }

            _ = tokio::time::sleep_until(deadline) => {
                let _ = supervisor.terminate_tree();
                return Err(V2Error::VerificationError("FFprobe execution timed out".to_string()));
            }

            res = reader.read_to_end(&mut stdout_buf) => {
                res.map_err(|e| V2Error::VerificationError(format!("Failed reading FFprobe output: {}", e)))?;
            }
        }

        let status = child.wait().await.map_err(|e| {
            V2Error::VerificationError(format!("Failed awaiting FFprobe exit: {}", e))
        })?;

        if !status.success() {
            return Err(V2Error::VerificationError(format!(
                "FFprobe returned non-zero exit code {:?}",
                status.code()
            )));
        }

        let result: ProbeResult = serde_json::from_slice(&stdout_buf).map_err(|e| {
            V2Error::VerificationError(format!(
                "Failed to deserialize FFprobe JSON output: {}. Raw: {}",
                e,
                String::from_utf8_lossy(&stdout_buf)
            ))
        })?;

        Ok(result)
    }
}
