use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::error::{EngineError, Result};

pub const DEFAULT_RESOLVER_TIMEOUT: Duration = Duration::from_secs(30);
pub const GENERIC_RESOLVER_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_JSON_OUTPUT_BYTES: usize = 12 * 1024 * 1024; // 12 MB max
pub const MAX_STDERR_BYTES: usize = 32 * 1024; // 32 KB max
/// Hard upper bound on playlist preview enumeration during discovery (Gate 38.2 Phase 4).
pub const MAX_PLAYLIST_DISCOVERY_ITEMS: usize = 200;

/// Output returned by bounded, cancellable child-process execution.
#[derive(Debug, Clone)]
pub struct BoundedProcessOutput {
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub elapsed_ms: u64,
}

/// Structured error for bounded, cancellable subprocess execution (Gate 38.2 Phase 3).
///
/// Supervision scope (honest engineering boundary):
/// - Immediate child-process termination (`child.kill().await`) and OS reaping (`child.wait().await`)
///   are implemented and verified on cancel, timeout, and output-limit overflow.
/// - Full reusable Windows Job-Object descendant-tree supervision is deferred to Gate 38.6.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProcessExecError {
    #[error("Failed to spawn subprocess: {0}")]
    SpawnFailed(String),
    #[error(
        "Subprocess execution was cancelled (immediate child PID {pid:?} terminated and reaped)"
    )]
    Cancelled { pid: Option<u32> },
    #[error("Subprocess timed out after {elapsed_ms} ms (immediate child PID {pid:?} terminated and reaped)")]
    TimedOut { pid: Option<u32>, elapsed_ms: u64 },
    #[error("Subprocess stdout exceeded maximum limit ({limit_bytes} bytes; immediate child PID {pid:?} terminated)")]
    OutputLimitExceeded {
        pid: Option<u32>,
        limit_bytes: usize,
    },
    #[error("Subprocess I/O failure: {0}")]
    IoFailed(String),
}

/// Executes a program directly via explicit argument array (NEVER through a shell), enforcing:
/// - bounded `stdout` (`max_stdout_bytes`) and `stderr` (`MAX_STDERR_BYTES`),
/// - cooperative cancellation (`cancel`),
/// - hard wall-clock timeout (`timeout`),
/// - deterministic immediate child-process termination (`kill().await`) + reaping (`wait().await`).
pub async fn spawn_bounded_cancellable_command(
    program: &Path,
    args: &[String],
    max_stdout_bytes: usize,
    cancel: &CancellationToken,
    timeout: Duration,
) -> std::result::Result<BoundedProcessOutput, ProcessExecError> {
    if cancel.is_cancelled() {
        return Err(ProcessExecError::Cancelled { pid: None });
    }

    let start = Instant::now();
    let deadline = tokio::time::Instant::now() + timeout;

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| ProcessExecError::SpawnFailed(e.to_string()))?;
    let pid = child.id();

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| ProcessExecError::IoFailed("Failed to capture child stdout".to_string()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| ProcessExecError::IoFailed("Failed to capture child stderr".to_string()))?;

    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();
    let mut out_chunk = [0u8; 8192];
    let mut err_chunk = [0u8; 8192];
    let mut stdout_eof = false;
    let mut stderr_eof = false;

    let termination_reason: Option<ProcessExecError> = loop {
        if stdout_eof && stderr_eof {
            break None;
        }

        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                break Some(ProcessExecError::Cancelled { pid });
            }
            _ = tokio::time::sleep_until(deadline) => {
                break Some(ProcessExecError::TimedOut {
                    pid,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                });
            }
            res = stdout.read(&mut out_chunk), if !stdout_eof => {
                match res {
                    Ok(0) => stdout_eof = true,
                    Ok(n) => {
                        if stdout_buf.len().saturating_add(n) > max_stdout_bytes {
                            stdout_buf.clear();
                            stdout_buf.shrink_to_fit();
                            break Some(ProcessExecError::OutputLimitExceeded {
                                pid,
                                limit_bytes: max_stdout_bytes,
                            });
                        }
                        stdout_buf.extend_from_slice(&out_chunk[..n]);
                    }
                    Err(e) => {
                        break Some(ProcessExecError::IoFailed(format!("Stdout read error: {}", e)));
                    }
                }
            }
            res = stderr.read(&mut err_chunk), if !stderr_eof => {
                match res {
                    Ok(0) => stderr_eof = true,
                    Ok(n) => {
                        if stderr_buf.len() < MAX_STDERR_BYTES {
                            let take = (MAX_STDERR_BYTES - stderr_buf.len()).min(n);
                            stderr_buf.extend_from_slice(&err_chunk[..take]);
                        }
                    }
                    Err(e) => {
                        break Some(ProcessExecError::IoFailed(format!("Stderr read error: {}", e)));
                    }
                }
            }
        }
    };

    if let Some(err) = termination_reason {
        // Drop pipes before kill+reap so the child cannot block on closed pipe writes.
        drop(stdout);
        drop(stderr);
        let _ = child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        return Err(err);
    }

    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            return Err(ProcessExecError::Cancelled { pid });
        }
        _ = tokio::time::sleep_until(deadline) => {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            return Err(ProcessExecError::TimedOut {
                pid,
                elapsed_ms: start.elapsed().as_millis() as u64,
            });
        }
        st = child.wait() => {
            st.map_err(|e| ProcessExecError::IoFailed(format!("Failed waiting for child exit: {}", e)))?
        }
    };

    Ok(BoundedProcessOutput {
        pid,
        exit_code: status.code(),
        success: status.success(),
        stdout: stdout_buf,
        stderr: stderr_buf,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// Invokes `yt-dlp` to dump structured JSON metadata for a media URL.
/// Strictly uses explicit argument arrays, bounded memory capture, and process cancellation.
pub async fn execute_yt_dlp_dump(
    url: &str,
    timeout_dur: Option<Duration>,
) -> Result<serde_json::Value> {
    let cancel = CancellationToken::new();
    execute_yt_dlp_dump_cancellable(url, &cancel, timeout_dur).await
}

/// Cancellable, bounded `yt-dlp --dump-single-json` execution (Gate 38.2 Phase 3 & 5).
pub async fn execute_yt_dlp_dump_cancellable(
    url: &str,
    cancel: &CancellationToken,
    timeout_dur: Option<Duration>,
) -> Result<serde_json::Value> {
    if cancel.is_cancelled() {
        return Err(EngineError::Other(
            "yt-dlp resolution was cancelled".to_string(),
        ));
    }

    let parsed_url = crate::resolver::ssrf::validate_http_url_syntax(url)?;
    let safe_url_str = parsed_url.to_string();

    let yt_dlp_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::YtDlp)
        .ok_or_else(|| {
            EngineError::Other(
                "yt-dlp executable was not found. Please install yt-dlp or place it in the TORI bin folder."
                    .to_string(),
            )
        })?;
    let yt_dlp_bin = yt_dlp_lease.into_path_buf_ref();

    let timeout = timeout_dur.unwrap_or(DEFAULT_RESOLVER_TIMEOUT);

    let mut args: Vec<String> = vec![
        "--ignore-config".to_string(),
        "--dump-single-json".to_string(),
        "--no-playlist".to_string(),
        "--no-warnings".to_string(),
        "--no-call-home".to_string(),
        "--prefer-free-formats".to_string(),
        "--skip-download".to_string(),
        "--no-color".to_string(),
    ];

    // Acquire FFmpeg/FFprobe leases alongside yt-dlp so --ffmpeg-location cannot race an active update
    let ffmpeg_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::Ffmpeg);
    let _ffprobe_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::Ffprobe);
    if let Some(ref lease) = ffmpeg_lease {
        if let Some(parent) = lease.path().parent() {
            args.push("--ffmpeg-location".to_string());
            args.push(parent.to_string_lossy().to_string());
        }
    }

    // Pass referer for player.vimeo.com embeds to satisfy Vimeo public embed requirements
    if parsed_url
        .host_str()
        .map(|h| h.eq_ignore_ascii_case("player.vimeo.com"))
        .unwrap_or(false)
    {
        args.push("--referer".to_string());
        args.push("https://vimeo.com/".to_string());
    }

    // Terminate option parsing before passing the target URL (prevents flag injection).
    args.push("--".to_string());
    args.push(safe_url_str);

    let output = spawn_bounded_cancellable_command(
        &yt_dlp_bin,
        &args,
        MAX_JSON_OUTPUT_BYTES,
        cancel,
        timeout,
    )
    .await
    .map_err(map_process_err)?;

    if !output.success {
        let err_str = String::from_utf8_lossy(&output.stderr);
        let cleaned_err = clean_ytdlp_error(&err_str);
        return Err(EngineError::Other(cleaned_err));
    }

    let parsed_json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| EngineError::Other(format!("Failed to parse yt-dlp JSON output: {}", e)))?;

    Ok(parsed_json)
}

/// Invokes `yt-dlp` to dump fast flat JSON metadata for a playlist URL.
pub async fn execute_yt_dlp_playlist_dump(
    url: &str,
    limit: Option<usize>,
    timeout_dur: Option<Duration>,
) -> Result<serde_json::Value> {
    let cancel = CancellationToken::new();
    execute_yt_dlp_playlist_dump_cancellable(url, limit, &cancel, timeout_dur).await
}

/// Cancellable, upper-bounded `yt-dlp -J --flat-playlist` execution (Gate 38.2 Phase 3 & 4).
/// Always enforces `--playlist-end <= MAX_PLAYLIST_DISCOVERY_ITEMS` to prevent unbounded enumeration.
pub async fn execute_yt_dlp_playlist_dump_cancellable(
    url: &str,
    limit: Option<usize>,
    cancel: &CancellationToken,
    timeout_dur: Option<Duration>,
) -> Result<serde_json::Value> {
    if cancel.is_cancelled() {
        return Err(EngineError::Other(
            "yt-dlp playlist resolution was cancelled".to_string(),
        ));
    }

    let parsed_url = crate::resolver::ssrf::validate_http_url_syntax(url)?;
    let safe_url_str = parsed_url.to_string();

    let yt_dlp_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::YtDlp)
        .ok_or_else(|| {
            EngineError::Other(
                "yt-dlp executable was not found. Please install yt-dlp or place it in the TORI bin folder."
                    .to_string(),
            )
        })?;
    let yt_dlp_bin = yt_dlp_lease.into_path_buf_ref();

    let timeout = timeout_dur.unwrap_or(DEFAULT_RESOLVER_TIMEOUT);
    let effective_limit = limit
        .unwrap_or(MAX_PLAYLIST_DISCOVERY_ITEMS)
        .clamp(1, MAX_PLAYLIST_DISCOVERY_ITEMS);

    let mut args: Vec<String> = vec![
        "--ignore-config".to_string(),
        "-J".to_string(),
        "--flat-playlist".to_string(),
        "--no-warnings".to_string(),
        "--no-call-home".to_string(),
        "--skip-download".to_string(),
        "--no-color".to_string(),
        "--playlist-end".to_string(),
        effective_limit.to_string(),
    ];

    let ffmpeg_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::Ffmpeg);
    let _ffprobe_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::Ffprobe);
    if let Some(ref lease) = ffmpeg_lease {
        if let Some(parent) = lease.path().parent() {
            args.push("--ffmpeg-location".to_string());
            args.push(parent.to_string_lossy().to_string());
        }
    }

    args.push("--".to_string());
    args.push(safe_url_str);

    let output = spawn_bounded_cancellable_command(
        &yt_dlp_bin,
        &args,
        MAX_JSON_OUTPUT_BYTES,
        cancel,
        timeout,
    )
    .await
    .map_err(map_process_err)?;

    if !output.success {
        let err_str = String::from_utf8_lossy(&output.stderr);
        let cleaned_err = clean_ytdlp_error(&err_str);
        return Err(EngineError::Other(cleaned_err));
    }

    let parsed_json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| EngineError::Other(format!("Failed to parse yt-dlp JSON output: {}", e)))?;

    Ok(parsed_json)
}

fn map_process_err(err: ProcessExecError) -> EngineError {
    match err {
        ProcessExecError::Cancelled { .. } => {
            EngineError::Other("yt-dlp resolution was cancelled".to_string())
        }
        ProcessExecError::TimedOut { elapsed_ms, .. } => EngineError::Other(format!(
            "yt-dlp resolution timed out after {} seconds.",
            (elapsed_ms / 1000).max(1)
        )),
        ProcessExecError::OutputLimitExceeded { limit_bytes, .. } => EngineError::Other(format!(
            "yt-dlp output exceeded maximum memory limit ({} bytes)",
            limit_bytes
        )),
        ProcessExecError::SpawnFailed(msg) => {
            EngineError::Other(format!("Failed to spawn yt-dlp process: {}", msg))
        }
        ProcessExecError::IoFailed(msg) => EngineError::Other(msg),
    }
}

/// Categorizes and cleans yt-dlp stderr for user-facing error reporting.
pub fn clean_ytdlp_error(raw_stderr: &str) -> String {
    let lower = raw_stderr.to_lowercase();

    // Specific platform restrictions (Plex, DRM, copy protection)
    if lower.contains("watch.plex.tv") || lower.contains("plex.tv") {
        return "watch.plex.tv content is DRM-protected and not licensed for offline download."
            .to_string();
    }
    if lower.contains("drm protected")
        || lower.contains("this video is drm protected")
        || lower.contains("widevine")
        || lower.contains("playready")
        || lower.contains("fairplay")
    {
        return "This media is protected by Digital Rights Management (DRM) and cannot be downloaded.".to_string();
    }

    // Access control & Authorization
    if lower.contains("private video") || lower.contains("this video is private") {
        return "This media is private and cannot be accessed without authorization.".to_string();
    }
    if lower.contains("sign in to confirm your age") || lower.contains("age-restricted") {
        return "This media requires age verification sign-in on the host platform.".to_string();
    }
    if lower.contains("members-only") || lower.contains("join this channel") {
        return "This media requires a channel membership or paid subscription.".to_string();
    }
    if lower.contains("login required")
        || lower.contains("sign in to facebook")
        || lower.contains("log in to continue")
        || lower.contains("requires authentication")
        || lower.contains("login.php")
    {
        return "Authentication required on the host platform. This media is restricted to logged-in users.".to_string();
    }
    if lower.contains("http error 403")
        || lower.contains("403: forbidden")
        || lower.contains("access denied")
    {
        return "Remote server denied access (HTTP 403 Forbidden).".to_string();
    }

    // Rate limiting & Network connectivity
    if lower.contains("http error 429")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
    {
        return "Rate limited by the host platform (HTTP 429). Please wait before retrying."
            .to_string();
    }
    if lower.contains("connection lost")
        || lower.contains("connection reset")
        || lower.contains("connection timed out")
        || lower.contains("network is unreachable")
        || lower.contains("econnreset")
    {
        return "Connection interrupted. Network or remote server closed the connection."
            .to_string();
    }

    // Expiry & Resource availability
    if lower.contains("signature has expired")
        || lower.contains("url expired")
        || lower.contains("token expired")
        || lower.contains("expired token")
    {
        return "Media URL expired. Please refresh the stream to obtain a new token.".to_string();
    }
    if lower.contains("format not available") || lower.contains("requested format not available") {
        return "Requested media format is unavailable on the host server.".to_string();
    }
    if lower.contains("video unavailable") || lower.contains("media unavailable") {
        return "This media is unavailable or has been removed by the author.".to_string();
    }
    if lower.contains("no video formats") || lower.contains("no formats found") {
        return "No downloadable media found on this page.".to_string();
    }
    if lower.contains("unsupported url") || lower.contains("no suitable extractor") {
        return "No supported media extractor found for this webpage URL.".to_string();
    }

    // Return the last relevant ERROR line if found (redacted for secrets)
    for line in raw_stderr.lines().rev() {
        let l = line.trim();
        if l.starts_with("ERROR:") {
            let cleaned = l.trim_start_matches("ERROR:").trim();
            return crate::v2::security::redact_sensitive_text(cleaned);
        }
    }

    if raw_stderr.trim().is_empty() {
        "Media extraction failed (process returned non-zero exit code).".to_string()
    } else {
        crate::v2::security::redact_sensitive_text(raw_stderr.trim())
    }
}
