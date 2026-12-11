use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::db::Database;
use crate::engine::EventBus;
use crate::error::{EngineError, Result};
use crate::resolver::extractor::clean_ytdlp_error;
use crate::types::{DownloadJob, DownloadProgress, JobState};
use crate::DownloadEvent;

/// Executes an external managed media download using yt-dlp and FFmpeg, streaming real-time
/// progress into SQLite and the TORI EventBus.
pub async fn download_managed_media(
    job: &DownloadJob,
    db: &Database,
    event_bus: &EventBus,
    cancel_token: &CancellationToken,
) -> Result<()> {
    let yt_dlp_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::YtDlp)
        .ok_or_else(|| {
            EngineError::Other(
                "yt-dlp executable was not found. Please install yt-dlp or place it in the TORI bin directory."
                    .to_string(),
            )
        })?;
    let yt_dlp_bin = yt_dlp_lease.into_path_buf_ref();
    let ffmpeg_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::Ffmpeg);
    let _ffprobe_lease = crate::tools::acquire_global_tool_lease(crate::tools::ToolId::Ffprobe);

    let mut args: Vec<String> = vec![
        "--ignore-config".to_string(),
        "--no-playlist".to_string(),
        "--continue".to_string(),
        "--newline".to_string(),
        "--no-warnings".to_string(),
        "--no-call-home".to_string(),
        "--no-color".to_string(),
        "--prefer-free-formats".to_string(),
        "--progress-template".to_string(),
        "download:[TORI_PROG]|%(progress._percent_str)s;%(progress.downloaded_bytes)s;%(progress.total_bytes)s;%(progress.speed)s;%(progress.eta)s".to_string(),
        "--progress-template".to_string(),
        "postprocess:[TORI_MERGE]|%(progress.status)s".to_string(),
    ];

    // Format selection
    if let Some(ref fmt) = job.resolved_url {
        if let Some(sel) = build_format_selector(fmt) {
            args.push("-f".to_string());
            args.push(sel);
        }
    }

    // Target media URL: normalize if platform URL and strictly enforce HTTP/HTTPS syntax
    let target_url =
        if let Ok(normalized) = crate::resolver::pipeline::normalize_platform_media_url(&job.url) {
            normalized
        } else {
            job.url.clone()
        };
    let parsed_target_url = crate::resolver::ssrf::validate_http_url_syntax(&target_url)?;
    let target_url = parsed_target_url.to_string();

    // Propagate Referer to prevent hotlink blocks on platform/CDN media streams
    if let Some(ref referer) = job.referer {
        let clean = referer.trim();
        if !clean.is_empty() {
            args.push("--referer".to_string());
            args.push(clean.to_string());
        }
    } else if parsed_target_url
        .host_str()
        .map(|h| {
            h.eq_ignore_ascii_case("player.vimeo.com")
                || h.eq_ignore_ascii_case("vimeo.com")
                || h.to_ascii_lowercase().ends_with(".vimeo.com")
        })
        .unwrap_or(false)
    {
        args.push("--referer".to_string());
        args.push("https://vimeo.com/".to_string());
    }

    // Propagate User-Agent to match the user's browser session
    if let Some(ref ua) = job.user_agent {
        let clean = ua.trim();
        if !clean.is_empty() {
            args.push("--user-agent".to_string());
            args.push(clean.to_string());
        }
    }

    // Configure FFmpeg location if available for stream-copy muxing
    if let Some(ref lease) = ffmpeg_lease {
        if let Some(parent) = lease.path().parent() {
            args.push("--ffmpeg-location".to_string());
            args.push(parent.to_string_lossy().to_string());
        }
    }

    // Prefer standard MP4 output container when stream codecs allow, fallback to MKV or WebM
    args.push("--merge-output-format".to_string());
    args.push("mp4/mkv/webm".to_string());

    // Output file path (escape '%' -> '%%' so yt-dlp does not interpret filenames as output templates)
    args.push("-o".to_string());
    args.push(escape_ytdlp_output_template(&job.target_path));

    // Terminate CLI option parsing before passing the remote URL
    args.push("--".to_string());
    args.push(target_url);

    let mut cmd = Command::new(&yt_dlp_bin);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    tracing::info!(
        "[Managed Resolver] Launching yt-dlp download for job '{}' (url={}, args_count={})",
        job.id,
        crate::v2::security::redact_url_for_log(&job.url),
        args.len()
    );

    let mut child = cmd
        .spawn()
        .map_err(|e| EngineError::Other(format!("Failed to spawn yt-dlp process: {}", e)))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| EngineError::Other("Failed to capture yt-dlp stdout".to_string()))?;
    let stderr = child.stderr.take();

    let stderr_buf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let stderr_c = stderr_buf.clone();

    if let Some(mut err_pipe) = stderr {
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 1024];
            while let Ok(n) = err_pipe.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let s = String::from_utf8_lossy(&buf[..n]);
                let mut guard = stderr_c.lock().unwrap();
                guard.push_str(&s);
                if guard.len() > 10000 {
                    let mut trim = guard.len() - 10000;
                    while trim < guard.len() && !guard.is_char_boundary(trim) {
                        trim += 1;
                    }
                    *guard = guard[trim..].to_string();
                }
            }
        });
    }

    let mut reader = BufReader::new(stdout).lines();
    let mut last_progress_emit = Instant::now();
    let mut total_expected_bytes: Option<u64> = job.total_bytes;
    let mut accumulated_completed_bytes: u64 = 0;
    let mut current_stream_last_bytes: u64 = 0;
    let mut is_merging = false;

    loop {
        tokio::select! {
            _ = cancel_token.cancelled() => {
                tracing::info!("[Managed Resolver] Cancellation or pause requested for job '{}'", job.id);
                let _ = child.kill().await;
                // Preserve .part and .ytdl partial files on disk to allow true pause and resume!
                // Partial files are only removed on explicit job deletion or restart.
                return Err(EngineError::Cancelled);
            }
            line_res = reader.next_line() => {
                match line_res {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.starts_with("[download] Destination:") {
                            // A new stream target has begun. Accumulate previous stream's downloaded bytes.
                            accumulated_completed_bytes += current_stream_last_bytes;
                            current_stream_last_bytes = 0;
                        } else if trimmed.starts_with("[TORI_PROG]|") {
                            if let Some(prog) = parse_progress_template(trimmed) {
                                if prog.downloaded_bytes < current_stream_last_bytes {
                                    accumulated_completed_bytes += current_stream_last_bytes;
                                }
                                current_stream_last_bytes = prog.downloaded_bytes;
                                let current_downloaded = accumulated_completed_bytes + current_stream_last_bytes;

                                if total_expected_bytes.is_none() && prog.total_bytes.is_some() {
                                    total_expected_bytes = prog.total_bytes;
                                }

                                if last_progress_emit.elapsed() >= Duration::from_millis(250) {
                                    last_progress_emit = Instant::now();
                                    let _ = db.update_downloaded_bytes(&job.id, current_downloaded);

                                    let active_state = if is_merging {
                                        JobState::Verifying
                                    } else {
                                        JobState::Downloading
                                    };

                                    event_bus.emit(DownloadEvent::Progress(DownloadProgress {
                                        id: job.id.clone(),
                                        downloaded_bytes: current_downloaded,
                                        total_bytes: total_expected_bytes.or(Some(current_downloaded)),
                                        speed_bps: prog.speed_bps,
                                        eta_seconds: prog.eta_seconds,
                                        state: active_state,
                                        error_message: if is_merging {
                                            Some("Merging video and audio streams...".to_string())
                                        } else {
                                            None
                                        },
                                    }));
                                }
                            }
                        } else if trimmed.starts_with("[TORI_MERGE]|started")
                            || trimmed.contains("[Merger]")
                            || trimmed.contains("[Fixup")
                        {
                            is_merging = true;
                            let total_downloaded =
                                accumulated_completed_bytes + current_stream_last_bytes;
                            let _ = db.update_job_state(&job.id, JobState::Verifying, None);
                            event_bus.emit(DownloadEvent::Progress(DownloadProgress {
                                id: job.id.clone(),
                                downloaded_bytes: total_downloaded,
                                total_bytes: total_expected_bytes.or(Some(total_downloaded)),
                                speed_bps: 0,
                                eta_seconds: Some(0),
                                state: JobState::Verifying,
                                error_message: Some(
                                    "Merging video and audio streams via FFmpeg...".to_string(),
                                ),
                            }));
                            event_bus.emit(DownloadEvent::StateChanged {
                                id: job.id.clone(),
                                state: JobState::Verifying,
                                error: None,
                            });
                        }
                    }
                    Ok(None) => {
                        // EOF on stdout
                        break;
                    }
                    Err(e) => {
                        tracing::warn!("[Managed Resolver] Stdout reading error: {}", e);
                        break;
                    }
                }
            }
        }
    }

    let status = child
        .wait()
        .await
        .map_err(|e| EngineError::Other(format!("Failed waiting for yt-dlp exit: {}", e)))?;

    if !status.success() {
        let raw_err = {
            let guard = stderr_buf.lock().unwrap();
            guard.clone()
        };
        let user_err = clean_ytdlp_error(&raw_err);
        cleanup_partial_files(&job.target_path);
        return Err(EngineError::Other(user_err));
    }

    // Verify output file existence and sync final extension (e.g. .webm.mkv -> .mkv)
    let final_path = locate_actual_output_file(&job.target_path);
    if let Some(found_path) = final_path {
        let meta = fs::metadata(&found_path)?;
        let final_size = meta.len();

        if found_path != Path::new(&job.target_path) {
            if let (Some(fname), Some(fpath)) = (
                found_path.file_name().and_then(|n| n.to_str()),
                found_path.to_str(),
            ) {
                let _ = db.update_job_location(&job.id, fname, fpath);
            }
        }

        let _ = db.update_downloaded_bytes(&job.id, final_size);
        db.update_job_state(&job.id, JobState::Completed, None)?;

        // Ensure local thumbnail is extracted and cached for video output
        let _ = crate::engine::ensure_cached_thumbnail(
            &job.id,
            job.thumbnail_url.as_deref(),
            Some(found_path.to_str().unwrap_or_default()),
            db,
        )
        .await;

        event_bus.emit(DownloadEvent::Progress(DownloadProgress {
            id: job.id.clone(),
            downloaded_bytes: final_size,
            total_bytes: Some(final_size),
            speed_bps: 0,
            eta_seconds: Some(0),
            state: JobState::Completed,
            error_message: None,
        }));

        event_bus.emit(DownloadEvent::StateChanged {
            id: job.id.clone(),
            state: JobState::Completed,
            error: None,
        });

        tracing::info!(
            "[Managed Resolver] Job '{}' completed successfully ({} bytes) -> {:?}",
            job.id,
            final_size,
            found_path
        );
        Ok(())
    } else {
        Err(EngineError::Other(
            "Download finished but output file was not found on disk.".to_string(),
        ))
    }
}

struct ParsedProgress {
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    speed_bps: u64,
    eta_seconds: Option<u64>,
}

/// Escapes `%` as `%%` so `yt-dlp -o` treats target filesystem paths literally rather than
/// evaluating output template tokens such as `%(title)s` or `%(id)s`.
pub fn escape_ytdlp_output_template(path: &str) -> String {
    path.replace('%', "%%")
}

/// Validates a yt-dlp format selector identifier, rejecting option injection (`-`) and control chars.
pub fn validate_format_id(fmt: &str) -> Result<String> {
    let trimmed = fmt.trim();
    if trimmed.is_empty() {
        return Err(EngineError::Other(
            "Format selector must not be empty".into(),
        ));
    }
    if trimmed.starts_with('-') {
        return Err(EngineError::Other(
            "Invalid format selector: leading '-' rejected".into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(EngineError::Other(
            "Invalid format selector: control characters rejected".into(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Constructs the strict yt-dlp format selection expression.
/// For explicit single video format IDs, pairs with best compatible audio,
/// falling back strictly to the selected video alone (without unrelated /best/ fallback).
pub fn build_format_selector(fmt: &str) -> Option<String> {
    let trimmed = fmt.trim();
    if trimmed.is_empty() || trimmed == "default" || trimmed == "auto" {
        return None;
    }
    if trimmed.starts_with('-') || trimmed.chars().any(|c| c.is_control()) {
        return None;
    }
    let format_arg = if trimmed.starts_with("format:") {
        trimmed.strip_prefix("format:").unwrap_or(trimmed).trim()
    } else {
        trimmed
    };
    if format_arg.is_empty()
        || format_arg.starts_with('-')
        || format_arg.chars().any(|c| c.is_control())
    {
        return None;
    }

    // Map user-friendly quality presets to standard yt-dlp format expressions
    match format_arg.to_lowercase().as_str() {
        "best" | "direct" => return Some("bestvideo+bestaudio/best".to_string()),
        "1080p" | "fhd" => {
            return Some("bestvideo[height<=1080]+bestaudio/best[height<=1080]/best".to_string())
        }
        "720p" | "hd" => {
            return Some("bestvideo[height<=720]+bestaudio/best[height<=720]/best".to_string())
        }
        "480p" | "sd" => {
            return Some("bestvideo[height<=480]+bestaudio/best[height<=480]/best".to_string())
        }
        "audio_only" | "audio" | "audio-best" | "bestaudio" | "ba" => {
            return Some("bestaudio/best".to_string())
        }
        "audio_mp3" => return Some("bestaudio[ext=mp3]/bestaudio/best".to_string()),
        "audio_m4a" => return Some("bestaudio[ext=m4a]/bestaudio/best".to_string()),
        _ => {}
    }

    let is_audio = format_arg.contains("audio")
        || format_arg.contains("ba")
        || is_common_audio_format(format_arg);
    if format_arg.starts_with("hls_") || format_arg.starts_with("dash_") {
        Some("bestvideo+bestaudio/best".to_string())
    } else if format_arg.contains('+') || format_arg.contains('/') || is_audio {
        Some(format_arg.to_string())
    } else {
        // If single video format is specified, ensure it pairs with best audio so it's not silent;
        // fallback strictly to selected video alone without unrelated /best/ substitution
        Some(format!("{format_arg}+bestaudio/{format_arg}"))
    }
}

fn is_common_audio_format(fmt: &str) -> bool {
    let lower = fmt.to_lowercase();
    matches!(
        lower.as_str(),
        "139"
            | "140"
            | "249"
            | "250"
            | "251"
            | "233"
            | "234"
            | "m4a"
            | "opus"
            | "mp3"
            | "aac"
            | "flac"
            | "wav"
            | "ogg"
            | "bestaudio"
            | "ba"
    ) || lower.starts_with("audio")
}

fn parse_progress_template(line: &str) -> Option<ParsedProgress> {
    // format: [TORI_PROG]|%(progress._percent_str)s;%(progress.downloaded_bytes)s;%(progress.total_bytes)s;%(progress.speed)s;%(progress.eta)s
    let payload = line.strip_prefix("[TORI_PROG]|")?;
    let parts: Vec<&str> = payload.split(';').collect();
    if parts.len() < 5 {
        return None;
    }

    let downloaded = parts[1].trim().parse::<u64>().unwrap_or(0);
    let total = parts[2].trim().parse::<u64>().ok();
    let speed = parts[3]
        .trim()
        .parse::<f64>()
        .map(|s| s as u64)
        .unwrap_or(0);
    let eta = parts[4].trim().parse::<f64>().map(|e| e as u64).ok();

    Some(ParsedProgress {
        downloaded_bytes: downloaded,
        total_bytes: total,
        speed_bps: speed,
        eta_seconds: eta,
    })
}

fn locate_actual_output_file(target_str: &str) -> Option<PathBuf> {
    let p = Path::new(target_str);
    if p.exists() {
        return Some(p.to_path_buf());
    }

    let parent = p.parent()?;
    let stem = p.file_stem().and_then(|s| s.to_str())?;

    // Normalize double extensions emitted by yt-dlp muxing (e.g. .webm.mkv, .mp4.mkv) before fallback probing
    let orig_name = p.file_name().and_then(|n| n.to_str());
    for ext in ["mp4", "mkv", "webm", "m4a", "opus", "mp3"] {
        let alt = parent.join(format!("{}.{}", stem, ext));
        if let Some(full_name) = orig_name {
            let alt_double = parent.join(format!("{}.{}", full_name, ext));
            if alt_double.exists() && alt_double != alt {
                if !alt.exists() && fs::rename(&alt_double, &alt).is_ok() {
                    return Some(alt);
                }
                return Some(alt_double);
            }
        }
        if alt.exists() {
            return Some(alt);
        }
    }

    // Check sibling files whose name starts with stem and ends with playable extension
    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            let candidate = entry.path();
            if candidate.is_file() {
                if let Some(name) = candidate.file_name().and_then(|n| n.to_str()) {
                    if name.starts_with(stem) {
                        let lower = name.to_lowercase();
                        if !lower.ends_with(".part")
                            && !lower.ends_with(".ytdl")
                            && !lower.contains(".temp.")
                            && (lower.ends_with(".mp4")
                                || lower.ends_with(".mkv")
                                || lower.ends_with(".webm")
                                || lower.ends_with(".m4a")
                                || lower.ends_with(".opus"))
                        {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }

    None
}

/// Checks whether `file_name` is a yt-dlp temporary/stream fragment specifically belonging to
/// `stem` (e.g. `{stem}.part`, `{stem}.ytdl`, `{stem}.temp.mp4`, `{stem}.f140.m4a`, `{stem}.f137.mp4.part`).
/// Unrelated files sharing a prefix such as `{stem}.flac` or `{stem}.final.mkv` are NEVER matched.
pub(crate) fn is_ytdlp_partial_for_stem(stem: &str, file_name: &str) -> bool {
    let Some(rest) = file_name.strip_prefix(stem) else {
        return false;
    };
    if !rest.starts_with('.') {
        return false;
    }
    let lower_rest = rest.to_ascii_lowercase();
    if lower_rest.ends_with(".part")
        || lower_rest.ends_with(".ytdl")
        || lower_rest.contains(".temp.")
    {
        return true;
    }
    // Match yt-dlp intermediate split stream pattern: `.f<digits>[.<ext>]` (e.g. `.f137.mp4`, `.f251.webm`)
    if let Some(after_f) = lower_rest.strip_prefix(".f") {
        let digit_len = after_f.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digit_len > 0 {
            let suffix = &after_f[digit_len..];
            if suffix.starts_with('.') && suffix.len() > 1 {
                return true;
            }
        }
    }
    false
}

pub(crate) fn cleanup_partial_files(target_str: &str) {
    let p = Path::new(target_str);
    let _ = fs::remove_file(p);

    let part1 = format!("{}.part", target_str);
    let _ = fs::remove_file(part1);

    let part2 = format!("{}.ytdl", target_str);
    let _ = fs::remove_file(part2);

    if let (Some(parent), Some(stem)) = (p.parent(), p.file_stem().and_then(|s| s.to_str())) {
        if let Ok(entries) = fs::read_dir(parent) {
            for entry in entries.flatten() {
                let path = entry.path();
                if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
                    if is_ytdlp_partial_for_stem(stem, file_name) {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_selector_single_video_eliminates_best_fallback() {
        // Single video formats must pair with best audio, falling back only to the video itself
        assert_eq!(
            build_format_selector("160").as_deref(),
            Some("160+bestaudio/160")
        );
        assert_eq!(
            build_format_selector("395").as_deref(),
            Some("395+bestaudio/395")
        );
        assert_eq!(
            build_format_selector("230").as_deref(),
            Some("230+bestaudio/230")
        );
        assert_eq!(
            build_format_selector("format:160").as_deref(),
            Some("160+bestaudio/160")
        );

        // Crucial security invariant: never contains /best/ fallback for explicit single video
        let sel = build_format_selector("160").unwrap();
        assert!(
            !sel.contains("/best/"),
            "Single video selector must not contain /best/ fallback"
        );
    }

    #[test]
    fn test_format_selector_audio_only_preserved() {
        assert_eq!(build_format_selector("251").as_deref(), Some("251"));
        assert_eq!(build_format_selector("140").as_deref(), Some("140"));
        assert_eq!(build_format_selector("opus").as_deref(), Some("opus"));
        assert_eq!(build_format_selector("m4a").as_deref(), Some("m4a"));
        assert_eq!(build_format_selector("format:251").as_deref(), Some("251"));
    }

    #[test]
    fn test_format_selector_explicit_combo_preserved() {
        assert_eq!(build_format_selector("230+140").as_deref(), Some("230+140"));
        assert_eq!(build_format_selector("395+251").as_deref(), Some("395+251"));
        assert_eq!(
            build_format_selector("format:230+140").as_deref(),
            Some("230+140")
        );
    }

    #[test]
    fn test_format_selector_best_and_auto_intact() {
        assert_eq!(
            build_format_selector("best").as_deref(),
            Some("bestvideo+bestaudio/best")
        );
        assert_eq!(
            build_format_selector("direct").as_deref(),
            Some("bestvideo+bestaudio/best")
        );
        assert_eq!(
            build_format_selector("hls_1").as_deref(),
            Some("bestvideo+bestaudio/best")
        );
        assert_eq!(
            build_format_selector("dash_1").as_deref(),
            Some("bestvideo+bestaudio/best")
        );

        // Auto / default / empty produces None (yt-dlp default behavior)
        assert_eq!(build_format_selector("auto"), None);
        assert_eq!(build_format_selector("default"), None);
        assert_eq!(build_format_selector(""), None);
        assert_eq!(build_format_selector("   "), None);
    }

    #[test]
    fn test_locate_actual_output_file_normalizes_double_extension_safely() {
        let dir = std::env::temp_dir().join(format!("tori_dl_ext_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let requested = dir.join("Sample Video.webm");
        let double_ext = dir.join("Sample Video.webm.mkv");
        fs::write(&double_ext, b"mkvbytes").unwrap();

        let found = locate_actual_output_file(requested.to_str().unwrap()).unwrap();
        let clean = dir.join("Sample Video.mkv");
        assert_eq!(found, clean);
        assert!(clean.exists());
        assert!(!double_ext.exists());

        // Pre-existing clean target must never be clobbered by rename
        let req2 = dir.join("Occupied.webm");
        let occupied_mkv = dir.join("Occupied.mkv");
        let double2 = dir.join("Occupied.webm.mkv");
        fs::write(&occupied_mkv, b"existing").unwrap();
        fs::write(&double2, b"new_muxed").unwrap();

        let found2 = locate_actual_output_file(req2.to_str().unwrap()).unwrap();
        assert_eq!(found2, double2);
        assert_eq!(fs::read(&occupied_mkv).unwrap(), b"existing");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_sec35_09_cleanup_partial_files_preserves_unrelated_user_files() {
        let dir = std::env::temp_dir().join(format!("tori_cleanup_sec35_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let target = dir.join("song.mp4");
        let part_file = dir.join("song.mp4.part");
        let ytdl_file = dir.join("song.mp4.ytdl");
        let split_video = dir.join("song.f137.mp4");
        let split_audio = dir.join("song.f251.webm");
        let temp_file = dir.join("song.temp.mp4");

        // Unrelated user files sharing prefix or `.f` substring MUST survive!
        let user_flac = dir.join("song.flac");
        let user_final = dir.join("song.final.mkv");
        let user_other = dir.join("song_remastered.flac");

        for p in [
            &target,
            &part_file,
            &ytdl_file,
            &split_video,
            &split_audio,
            &temp_file,
            &user_flac,
            &user_final,
            &user_other,
        ] {
            fs::write(p, b"data").unwrap();
        }

        cleanup_partial_files(target.to_str().unwrap());

        assert!(!target.exists());
        assert!(!part_file.exists());
        assert!(!ytdl_file.exists());
        assert!(!split_video.exists());
        assert!(!split_audio.exists());
        assert!(!temp_file.exists());

        assert!(user_flac.exists(), "song.flac must NOT be deleted");
        assert!(user_final.exists(), "song.final.mkv must NOT be deleted");
        assert!(
            user_other.exists(),
            "song_remastered.flac must NOT be deleted"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
