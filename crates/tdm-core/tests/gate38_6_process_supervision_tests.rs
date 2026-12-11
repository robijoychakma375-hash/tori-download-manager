//! Gate 38.6 Process Supervision & Bounded I/O Test Matrix.
//!
//! Tests:
//! - PROC-01..12: WinJobObject, ProcessSupervisor lifecycle, tree termination, timeouts, stderr buffers.
//! - PRC-01..06: FFmpeg progress parsing (`frame`, `fps`, `out_time_us`, `speed`).

mod support;

use std::time::Duration;
use tokio_util::sync::CancellationToken;

use support::media_fixtures::find_bundled_ffmpeg;
use tdm_core::v2::processing::executor::{
    DiagnosticBuffer, FFmpegExecutor, ProcessingProgress, MAX_STDERR_DIAGNOSTIC_BYTES,
    MAX_STDERR_DIAGNOSTIC_LINES,
};
use tdm_core::v2::processing::supervisor::{ProcessSupervisor, WinJobObject};

#[test]
fn test_proc_01_win_job_object_creation() {
    let job = WinJobObject::new();
    assert!(
        job.is_ok(),
        "WinJobObject must create successfully with kill-on-close limit flags"
    );
}

#[tokio::test]
async fn test_proc_02_supervisor_spawn_child() {
    let supervisor = ProcessSupervisor::new().expect("Supervisor creation failed");
    let ffmpeg = find_bundled_ffmpeg();

    let mut cmd = tokio::process::Command::new(&ffmpeg);
    cmd.arg("-version");

    let child = supervisor.spawn(&mut cmd);
    assert!(child.is_ok(), "Supervisor must assign child to Job Object");
    let mut child = child.unwrap();
    let status = child.wait().await.expect("Child wait failed");
    assert!(status.success());
}

#[tokio::test]
async fn test_proc_03_supervisor_cancellation_tree_termination() {
    let supervisor = ProcessSupervisor::new().expect("Supervisor creation failed");
    let ffmpeg = find_bundled_ffmpeg();

    // Run an indefinite test source command
    let mut cmd = tokio::process::Command::new(&ffmpeg);
    cmd.args([
        "-re",
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=60:rate=10",
        "-f",
        "null",
        "-",
    ]);

    let child = supervisor.spawn(&mut cmd).expect("Spawn failed");
    let pid = child.id();
    assert!(pid.is_some());

    // Explicitly terminate process tree
    let term_res = supervisor.terminate_tree();
    assert!(term_res.is_ok());
}

#[tokio::test]
async fn test_proc_04_executor_timeout_kills_runaway_process() {
    let ffmpeg = find_bundled_ffmpeg();
    let executor = FFmpegExecutor::new(ffmpeg);
    let cancel = CancellationToken::new();

    // Command runs at native frame rate for 60 seconds, but timeout is 200ms
    let args = vec![
        "-re".to_string(),
        "-f".to_string(),
        "lavfi".to_string(),
        "-i".to_string(),
        "testsrc=duration=60:rate=10".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];

    let res = executor
        .execute(&args, &cancel, Duration::from_millis(200), |_| {})
        .await;

    assert!(res.is_err());
    let err_msg = res.unwrap_err().to_string();
    assert!(
        err_msg.contains("timed out"),
        "Error message should mention timeout: {}",
        err_msg
    );
}

#[tokio::test]
async fn test_proc_05_executor_cancellation_kills_process() {
    let ffmpeg = find_bundled_ffmpeg();
    let executor = FFmpegExecutor::new(ffmpeg);
    let cancel = CancellationToken::new();

    let cancel_clone = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        cancel_clone.cancel();
    });

    let args = vec![
        "-re".to_string(),
        "-f".to_string(),
        "lavfi".to_string(),
        "-i".to_string(),
        "testsrc=duration=60:rate=10".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];

    let res = executor
        .execute(&args, &cancel, Duration::from_secs(30), |_| {})
        .await;

    assert!(res.is_err());
    assert_eq!(res.unwrap_err(), tdm_core::v2::V2Error::ProcessingCancelled);
}

#[test]
fn test_proc_06_diagnostic_buffer_bounded_lines() {
    let mut buf = DiagnosticBuffer::new();
    for i in 0..(MAX_STDERR_DIAGNOSTIC_LINES + 500) {
        buf.push_line(format!("Error line {}", i));
    }
    let summary = buf.into_summary();
    let line_count = summary.lines().count();
    assert_eq!(line_count, MAX_STDERR_DIAGNOSTIC_LINES);
    assert!(!summary.contains("Error line 0\n"));
    assert!(summary.contains(&format!("Error line {}", MAX_STDERR_DIAGNOSTIC_LINES + 499)));
}

#[test]
fn test_proc_07_diagnostic_buffer_bounded_bytes() {
    let mut buf = DiagnosticBuffer::new();
    // Push lines with 1024 bytes each
    let large_line = "A".repeat(1024);
    for _ in 0..100 {
        buf.push_line(large_line.clone());
    }
    let summary = buf.into_summary();
    assert!(summary.len() <= MAX_STDERR_DIAGNOSTIC_BYTES + 2048);
}

#[tokio::test]
async fn test_proc_08_stderr_tail_included_in_failure() {
    let ffmpeg = find_bundled_ffmpeg();
    let executor = FFmpegExecutor::new(ffmpeg);
    let cancel = CancellationToken::new();

    // Invalid arguments to trigger FFmpeg stderr failure
    let args = vec!["-invalid_flag_xyz_12345".to_string()];

    let res = executor
        .execute(&args, &cancel, Duration::from_secs(5), |_| {})
        .await;

    assert!(res.is_err());
    let err = res.unwrap_err().to_string();
    assert!(
        err.contains("Unrecognized option")
            || err.contains("invalid_flag_xyz_12345")
            || err.contains("exit code"),
        "Error must contain diagnostic tail: {}",
        err
    );
}

#[tokio::test]
async fn test_proc_09_concurrent_pipe_draining_no_deadlock() {
    let ffmpeg = find_bundled_ffmpeg();
    let executor = FFmpegExecutor::new(ffmpeg);
    let cancel = CancellationToken::new();

    // Generates a large amount of progress and log lines to test pipe throughput without 4KB deadlock
    let args = vec![
        "-f".to_string(),
        "lavfi".to_string(),
        "-i".to_string(),
        "testsrc=duration=3:rate=50".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];

    let mut progress_count = 0;
    let res = executor
        .execute(&args, &cancel, Duration::from_secs(10), |_prog| {
            progress_count += 1;
        })
        .await;

    assert!(
        res.is_ok(),
        "Large pipe output must drain without deadlocking: {:?}",
        res
    );
    assert!(
        progress_count > 0,
        "Progress callback should have received updates"
    );
}

#[test]
fn test_proc_10_progress_parsing_key_values() {
    let mut prog = ProcessingProgress::default();

    assert!(!prog.update_from_line("frame=145"));
    assert_eq!(prog.frame, Some(145));

    assert!(!prog.update_from_line("fps=29.97"));
    assert_eq!(prog.fps, Some(29.97));

    assert!(!prog.update_from_line("out_time_us=3500000"));
    assert_eq!(prog.out_time_us, Some(3500000));
    assert_eq!(prog.processed_duration_secs(), Some(3.5));

    assert!(!prog.update_from_line("speed=1.75x"));
    assert_eq!(prog.speed, Some("1.75x".to_string()));

    assert!(!prog.update_from_line("total_size=1048576"));
    assert_eq!(prog.total_size_bytes, Some(1048576));

    // "progress=continue" signals snapshot completion
    assert!(prog.update_from_line("progress=continue"));
    assert_eq!(prog.progress_status, "continue");
}

#[tokio::test]
async fn test_proc_11_rapid_consecutive_launches_no_leak() {
    let ffmpeg = find_bundled_ffmpeg();
    let executor = FFmpegExecutor::new(ffmpeg);
    let cancel = CancellationToken::new();

    for _ in 0..5 {
        let args = vec!["-version".to_string()];
        let res = executor
            .execute(&args, &cancel, Duration::from_secs(5), |_| {})
            .await;
        assert!(res.is_ok());
    }
}

#[test]
fn test_proc_12_supervisor_drop_releases_job() {
    {
        let _supervisor = ProcessSupervisor::new().expect("Supervisor creation failed");
    }
    // Clean drop without panic or resource leak
}

#[test]
fn test_prc_01_progress_empty_default() {
    let prog = ProcessingProgress::default();
    assert_eq!(prog.frame, None);
    assert_eq!(prog.fps, None);
    assert_eq!(prog.processed_duration_secs(), None);
}

#[test]
fn test_prc_02_progress_partial_updates() {
    let mut prog = ProcessingProgress::default();
    prog.update_from_line("frame=10");
    assert_eq!(prog.frame, Some(10));
    assert_eq!(prog.fps, None);
}

#[test]
fn test_prc_03_progress_malformed_lines_ignored() {
    let mut prog = ProcessingProgress::default();
    assert!(!prog.update_from_line("not_a_key_value"));
    assert!(!prog.update_from_line("="));
    assert!(!prog.update_from_line("frame=not_a_number"));
    assert_eq!(prog.frame, None);
}

#[test]
fn test_prc_04_progress_end_event() {
    let mut prog = ProcessingProgress::default();
    let snapshot_ready = prog.update_from_line("progress=end");
    assert!(snapshot_ready);
    assert_eq!(prog.progress_status, "end");
}

#[test]
fn test_prc_05_progress_microseconds_conversion() {
    let mut prog = ProcessingProgress::default();
    prog.update_from_line("out_time_us=60000000"); // 60 seconds
    assert_eq!(prog.processed_duration_secs(), Some(60.0));
}

#[test]
fn test_prc_06_progress_zero_microseconds() {
    let mut prog = ProcessingProgress::default();
    prog.update_from_line("out_time_us=0");
    assert_eq!(prog.processed_duration_secs(), Some(0.0));
}
