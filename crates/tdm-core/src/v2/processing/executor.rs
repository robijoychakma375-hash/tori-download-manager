//! Shell-Free FFmpeg Process Runner, Bounded I/O & Progress Protocol (Gate 38.6 Phase 4).
//!
//! Executes bundled FFmpeg with Windows Job Object supervision, concurrent non-blocking
//! pipe draining (preventing 4 KiB pipe deadlocks), bounded circular stderr diagnostics,
//! and real-time `-progress pipe:1` parsing.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, warn};

use crate::v2::error::V2Error;
use crate::v2::processing::supervisor::ProcessSupervisor;

/// Maximum number of diagnostic stderr lines retained for failure reporting.
pub const MAX_STDERR_DIAGNOSTIC_LINES: usize = 1000;
/// Maximum diagnostic stderr bytes retained (64 KiB).
pub const MAX_STDERR_DIAGNOSTIC_BYTES: usize = 64 * 1024;
/// Default timeout for processing operations (15 minutes).
pub const DEFAULT_PROCESSING_TIMEOUT: Duration = Duration::from_secs(900);

/// Parsed progress snapshot from FFmpeg's `-progress pipe:1` protocol.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProcessingProgress {
    pub frame: Option<u64>,
    pub fps: Option<f64>,
    pub out_time_us: Option<u64>,
    pub speed: Option<String>,
    pub total_size_bytes: Option<u64>,
    pub progress_status: String,
}

impl ProcessingProgress {
    /// Returns the processed duration in seconds, if available.
    pub fn processed_duration_secs(&self) -> Option<f64> {
        self.out_time_us.map(|us| us as f64 / 1_000_000.0)
    }

    /// Parses a single key-value line from `-progress pipe:1` output.
    pub fn update_from_line(&mut self, line: &str) -> bool {
        let trimmed = line.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            match key {
                "frame" => {
                    self.frame = val.parse::<u64>().ok();
                }
                "fps" => {
                    self.fps = val.parse::<f64>().ok();
                }
                "out_time_us" => {
                    self.out_time_us = val.parse::<u64>().ok();
                }
                "speed" => {
                    self.speed = Some(val.to_string());
                }
                "total_size" => {
                    self.total_size_bytes = val.parse::<u64>().ok();
                }
                "progress" => {
                    self.progress_status = val.to_string();
                    return true; // "progress=continue" or "progress=end" marks a complete snapshot
                }
                _ => {}
            }
        }
        false
    }
}

/// Bounded circular buffer for capturing stderr diagnostic lines.
#[derive(Debug, Default)]
pub struct DiagnosticBuffer {
    lines: VecDeque<String>,
    current_bytes: usize,
}

impl DiagnosticBuffer {
    pub fn new() -> Self {
        Self {
            lines: VecDeque::with_capacity(MAX_STDERR_DIAGNOSTIC_LINES),
            current_bytes: 0,
        }
    }

    pub fn push_line(&mut self, line: String) {
        let line_len = line.len();
        while self.lines.len() >= MAX_STDERR_DIAGNOSTIC_LINES
            || (self.current_bytes + line_len > MAX_STDERR_DIAGNOSTIC_BYTES
                && !self.lines.is_empty())
        {
            if let Some(removed) = self.lines.pop_front() {
                self.current_bytes = self.current_bytes.saturating_sub(removed.len());
            }
        }
        self.current_bytes += line_len;
        self.lines.push_back(line);
    }

    pub fn into_summary(self) -> String {
        self.lines.into_iter().collect::<Vec<_>>().join("\n")
    }
}

/// Shell-free FFmpeg execution engine.
pub struct FFmpegExecutor {
    ffmpeg_binary: PathBuf,
}

impl FFmpegExecutor {
    pub fn new(ffmpeg_binary: impl Into<PathBuf>) -> Self {
        Self {
            ffmpeg_binary: ffmpeg_binary.into(),
        }
    }

    /// Executes an FFmpeg command with bounded I/O, progress callbacks, and process supervision.
    pub async fn execute<F>(
        &self,
        args: &[String],
        cancel_token: &CancellationToken,
        timeout: Duration,
        mut on_progress: F,
    ) -> Result<(), V2Error>
    where
        F: FnMut(&ProcessingProgress) + Send,
    {
        if cancel_token.is_cancelled() {
            return Err(V2Error::ProcessingCancelled);
        }

        if !self.ffmpeg_binary.exists() {
            return Err(V2Error::ProcessingError(format!(
                "FFmpeg executable not found at {}",
                self.ffmpeg_binary.display()
            )));
        }

        let supervisor = ProcessSupervisor::new()?;
        let mut cmd = Command::new(&self.ffmpeg_binary);

        // Prepend common safety and non-interactive flags
        let mut full_args = vec![
            "-nostdin".to_string(),
            "-y".to_string(), // Overwrite staging outputs if re-running step
            "-progress".to_string(),
            "pipe:1".to_string(),
        ];
        full_args.extend_from_slice(args);

        cmd.args(&full_args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        debug!(
            "Spawning FFmpeg: {:?} with {} arguments",
            self.ffmpeg_binary,
            full_args.len()
        );

        let mut child = supervisor.spawn(&mut cmd)?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| V2Error::ProcessingError("Failed to open child stdout".to_string()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| V2Error::ProcessingError("Failed to open child stderr".to_string()))?;

        let mut stdout_reader = BufReader::new(stdout).lines();
        let mut stderr_reader = BufReader::new(stderr).lines();

        let mut current_progress = ProcessingProgress::default();
        let mut diag_buffer = DiagnosticBuffer::new();
        let start_time = Instant::now();
        let deadline = tokio::time::Instant::now() + timeout;

        let mut stdout_done = false;
        let mut stderr_done = false;

        loop {
            if stdout_done && stderr_done {
                break;
            }

            tokio::select! {
                biased;

                _ = cancel_token.cancelled() => {
                    warn!("Processing cancelled by user, terminating process tree");
                    let _ = supervisor.terminate_tree();
                    return Err(V2Error::ProcessingCancelled);
                }

                _ = tokio::time::sleep_until(deadline) => {
                    warn!("Processing timed out after {:?}, terminating process tree", timeout);
                    let _ = supervisor.terminate_tree();
                    return Err(V2Error::ProcessingError(format!(
                        "FFmpeg processing timed out after {:?}",
                        timeout
                    )));
                }

                line_res = stdout_reader.next_line(), if !stdout_done => {
                    match line_res {
                        Ok(Some(line)) => {
                            if current_progress.update_from_line(&line) {
                                on_progress(&current_progress);
                            }
                        }
                        Ok(None) => {
                            stdout_done = true;
                        }
                        Err(e) => {
                            debug!("Error reading FFmpeg stdout: {}", e);
                            stdout_done = true;
                        }
                    }
                }

                line_res = stderr_reader.next_line(), if !stderr_done => {
                    match line_res {
                        Ok(Some(line)) => {
                            diag_buffer.push_line(line);
                        }
                        Ok(None) => {
                            stderr_done = true;
                        }
                        Err(e) => {
                            debug!("Error reading FFmpeg stderr: {}", e);
                            stderr_done = true;
                        }
                    }
                }
            }
        }

        let status = child.wait().await.map_err(|e| {
            V2Error::ProcessingError(format!("Failed to await FFmpeg exit status: {}", e))
        })?;

        if !status.success() {
            let code = status.code().unwrap_or(-1);
            let stderr_tail = diag_buffer.into_summary();
            error!(
                "FFmpeg exited with error code {}. Stderr tail:\n{}",
                code, stderr_tail
            );
            return Err(V2Error::ProcessingError(format!(
                "FFmpeg failed with exit code {}: {}",
                code,
                if stderr_tail.is_empty() {
                    "No diagnostic output captured".to_string()
                } else {
                    stderr_tail
                }
            )));
        }

        debug!(
            "FFmpeg completed successfully in {:?}",
            start_time.elapsed()
        );
        Ok(())
    }
}
