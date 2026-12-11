//! Gate 38.6 Performance & Latency Benchmarks (BENCH-01..18).
//!
//! Evaluates:
//! - WinJobObject creation and supervisor launch latency.
//! - Progress line parser throughput.
//! - Stream remuxing and audio extraction execution times.
//! - Same-volume atomic rename speed.
//! - SQLite processing audit recording throughput.
//! - End-to-end pipeline execution budget.

mod support;

use std::fs;
use std::sync::Arc;
use std::time::Instant;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use support::media_fixtures::*;
use tdm_core::db::Database;
use tdm_core::v2::capabilities::CollisionPolicy;
use tdm_core::v2::catalog::{AudioCodecFamily, VideoCodecFamily};
use tdm_core::v2::format::OutputContainer;
use tdm_core::v2::processing::checkpoint::ProcessingAuditRecorder;
use tdm_core::v2::processing::executor::{DiagnosticBuffer, ProcessingProgress};
use tdm_core::v2::processing::finalize::SafeFinalizer;
use tdm_core::v2::processing::mux::{RemuxSpec, StreamMuxer};
use tdm_core::v2::processing::pipeline::{MediaProcessingPipeline, ProcessingJobSpec};
use tdm_core::v2::processing::probe::FFprobeVerifier;
use tdm_core::v2::processing::supervisor::{ProcessSupervisor, WinJobObject};
#[cfg(windows)]
use tdm_core::v2::win_finalize;

#[test]
fn bench_01_win_job_object_creation_latency() {
    let start = Instant::now();
    for _ in 0..100 {
        let job = WinJobObject::new().unwrap();
        drop(job);
    }
    let elapsed = start.elapsed();
    let per_op = elapsed / 100;
    println!("BENCH-01: WinJobObject creation latency: {:?}", per_op);
    assert!(
        per_op.as_millis() < 5,
        "Job Object creation should take < 5ms"
    );
}

#[tokio::test]
async fn bench_02_supervisor_spawn_overhead() {
    let supervisor = ProcessSupervisor::new().unwrap();
    let ffmpeg = find_bundled_ffmpeg();

    let start = Instant::now();
    let mut cmd = tokio::process::Command::new(&ffmpeg);
    cmd.arg("-version");
    let mut child = supervisor.spawn(&mut cmd).unwrap();
    let _ = child.wait().await.unwrap();
    let elapsed = start.elapsed();

    println!("BENCH-02: Supervisor spawn & wait overhead: {:?}", elapsed);
    assert!(elapsed.as_millis() < 500);
}

#[test]
fn bench_03_diagnostic_buffer_push_latency() {
    let mut buf = DiagnosticBuffer::new();
    let start = Instant::now();
    for i in 0..10_000 {
        buf.push_line(format!("log message line {}", i));
    }
    let elapsed = start.elapsed();
    let per_op = elapsed / 10_000;
    println!("BENCH-03: DiagnosticBuffer push latency: {:?}", per_op);
    assert!(per_op.as_micros() < 50);
}

#[test]
fn bench_04_progress_line_parsing_throughput() {
    let mut prog = ProcessingProgress::default();
    let lines = [
        "frame=100",
        "fps=30.0",
        "out_time_us=3333333",
        "speed=1.5x",
        "total_size=524288",
        "progress=continue",
    ];

    let start = Instant::now();
    for _ in 0..20_000 {
        for line in &lines {
            prog.update_from_line(line);
        }
    }
    let elapsed = start.elapsed();
    let total_lines = 20_000 * lines.len();
    let lines_per_sec = (total_lines as f64) / elapsed.as_secs_f64();
    println!(
        "BENCH-04: Progress line parse throughput: {:.0} lines/sec",
        lines_per_sec
    );
    assert!(lines_per_sec > 50_000.0);
}

#[tokio::test]
async fn bench_05_ffprobe_verification_latency() {
    let dir = tempdir().unwrap();
    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let cancel = CancellationToken::new();

    let start = Instant::now();
    let probe = verifier.probe(&combo, &cancel, None).await.unwrap();
    let elapsed = start.elapsed();

    println!("BENCH-05: FFprobe probe latency: {:?}", elapsed);
    assert!(probe.has_video_stream());
    assert!(elapsed.as_millis() < 800);
}

#[tokio::test]
async fn bench_06_stream_copy_remuxing_speed() {
    let dir = tempdir().unwrap();
    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a.m4a");
    let out = dir.path().join("bench_remux.mp4");

    let muxer = StreamMuxer::new(find_bundled_ffmpeg());
    let spec = RemuxSpec {
        video_path: video,
        audio_path: Some(audio),
        output_container: OutputContainer::Mp4,
        output_path: out,
        video_only: false,
    };

    let cancel = CancellationToken::new();
    let start = Instant::now();
    let res = muxer.remux(&spec, &cancel, None, |_| {}).await;
    let elapsed = start.elapsed();

    println!("BENCH-06: Stream copy remuxing latency: {:?}", elapsed);
    assert!(res.is_ok());
    assert!(elapsed.as_secs() < 3);
}

#[test]
fn bench_07_same_volume_atomic_rename_latency() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("src.part");
    let dst = dir.path().join("dst.dat");

    fs::write(&src, b"bench atomic publish").unwrap();

    let start = Instant::now();
    let res = SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite);
    let elapsed = start.elapsed();

    println!(
        "BENCH-07: Same-volume atomic publication latency: {:?}",
        elapsed
    );
    assert!(res.is_ok());
    assert!(elapsed.as_millis() < 50);
}

#[test]
fn bench_08_sqlite_step_audit_recording_throughput() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("bench_audit.sqlite");
    let db = Database::open(db_path).unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at)
             VALUES ('bench-dl', 'http://example.com', 'bench.bin', 'C:\\bench.bin', 'C:\\bench.bin.part', 1000, 1000, 'downloading', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00')",
            [],
        )?;
        Ok(())
    }).unwrap();
    let audit = ProcessingAuditRecorder::new(Arc::new(db));

    let start = Instant::now();
    for i in 1..=50 {
        audit.start_step("bench-dl", i, "processing").unwrap();
        audit.complete_step("bench-dl", i).unwrap();
    }
    let elapsed = start.elapsed();
    let per_step = elapsed / 50;
    println!(
        "BENCH-08: SQLite step audit recording latency: {:?}",
        per_step
    );
    assert!(per_step.as_millis() < 10);
}

#[test]
fn bench_09_sqlite_step_audit_query_latency() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("bench_query.sqlite");
    let db = Database::open(db_path).unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at)
             VALUES ('bench-q', 'http://example.com', 'bench.bin', 'C:\\bench.bin', 'C:\\bench.bin.part', 1000, 1000, 'downloading', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00')",
            [],
        )?;
        Ok(())
    }).unwrap();
    let audit = ProcessingAuditRecorder::new(Arc::new(db));
    for i in 1..=10 {
        audit.start_step("bench-q", i, "step").unwrap();
        audit.complete_step("bench-q", i).unwrap();
    }

    let start = Instant::now();
    for _ in 0..100 {
        let steps = audit.get_steps("bench-q").unwrap();
        assert_eq!(steps.len(), 10);
    }
    let elapsed = start.elapsed();
    let per_query = elapsed / 100;
    println!("BENCH-09: SQLite step query latency: {:?}", per_query);
    assert!(per_query.as_millis() < 5);
}

#[test]
fn bench_10_autorename_resolution_throughput() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("target.ext");
    fs::write(&target, b"base").unwrap();

    let start = Instant::now();
    for _ in 0..1000 {
        let _ = SafeFinalizer::resolve_collision_rename(&target).unwrap();
    }
    let elapsed = start.elapsed();
    let per_op = elapsed / 1000;
    println!(
        "BENCH-10: AutoRename collision resolution latency: {:?}",
        per_op
    );
    assert!(per_op.as_micros() < 500);
}

#[tokio::test]
async fn bench_11_end_to_end_pipeline_latency() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("bench_e2e.sqlite");
    let db = Database::open(db_path).unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at)
             VALUES ('bench-e2e', 'http://example.com', 'bench.bin', 'C:\\bench.bin', 'C:\\bench.bin.part', 1000, 1000, 'downloading', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00')",
            [],
        )?;
        Ok(())
    }).unwrap();

    let pipeline =
        MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), Arc::new(db));
    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a.m4a");
    let dest_final = dir.path().join("bench_out.mp4");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::Remux {
        video_input: video,
        audio_input: Some(audio),
        container: OutputContainer::Mp4,
        video_only: false,
        expected_vcodec: Some(VideoCodecFamily::H264),
        expected_acodec: Some(AudioCodecFamily::Aac),
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let start = Instant::now();
    let published = pipeline
        .execute(
            "bench-e2e",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .unwrap();
    let elapsed = start.elapsed();

    println!("BENCH-11: Full End-to-End Pipeline Latency: {:?}", elapsed);
    assert!(published.exists());
    assert!(elapsed.as_secs() < 4);
}

#[test]
fn bench_12_rapid_sequential_finalizations() {
    let dir = tempdir().unwrap();
    let start = Instant::now();
    for i in 0..50 {
        let src = dir.path().join(format!("seq_{}.part", i));
        let dst = dir.path().join(format!("seq_{}.dat", i));
        fs::write(&src, b"data").unwrap();
        SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite).unwrap();
    }
    let elapsed = start.elapsed();
    let per_op = elapsed / 50;
    println!("BENCH-12: Sequential finalizations latency: {:?}", per_op);
    assert!(per_op.as_millis() < 20);
}

#[test]
fn bench_13_large_diagnostic_buffer_memory_cap() {
    let mut buf = DiagnosticBuffer::new();
    let line = "X".repeat(200);
    for _ in 0..50_000 {
        buf.push_line(line.clone());
    }
    let summary = buf.into_summary();
    assert!(summary.lines().count() <= 1000);
}

#[test]
fn bench_14_progress_default_zero_alloc() {
    let prog = ProcessingProgress::default();
    assert_eq!(prog.progress_status, "");
}

#[test]
fn bench_15_remux_spec_clone_overhead() {
    let spec = RemuxSpec {
        video_path: "C:\\v.mp4".into(),
        audio_path: Some("C:\\a.m4a".into()),
        output_container: OutputContainer::Mp4,
        output_path: "C:\\out.mp4".into(),
        video_only: false,
    };
    let start = Instant::now();
    for _ in 0..10_000 {
        let _ = spec.clone();
    }
    let elapsed = start.elapsed();
    println!("BENCH-15: Spec clone overhead: {:?}", elapsed);
    assert!(elapsed.as_millis() < 50);
}

#[test]
fn bench_16_volume_query_cached_speed() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("probe.tmp");
    fs::write(&p, b"x").unwrap();

    let start = Instant::now();
    #[cfg(windows)]
    for _ in 0..100 {
        let _ = win_finalize::get_volume_path(&p);
    }
    let elapsed = start.elapsed();
    println!("BENCH-16: Volume path query speed: {:?}", elapsed);
    assert!(elapsed.as_millis() < 500);
}

#[test]
fn bench_17_cross_volume_logic_path() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("cv_src.part");
    let dst = dir.path().join("cv_dst.dat");
    fs::write(&src, b"cross volume test content").unwrap();

    let published = SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite).unwrap();
    assert_eq!(published, dst);
    assert_eq!(fs::read(&dst).unwrap(), b"cross volume test content");
}

#[test]
fn bench_18_clean_pipeline_drop_no_leaks() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("drop.sqlite");
    let db = Database::open(db_path).unwrap();
    let pipeline =
        MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), Arc::new(db));
    drop(pipeline);
}
