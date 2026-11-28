//! Gate 38.6 Real Media End-to-End Test Matrix (E2E-01..15).
//!
//! Executes real shell-free FFmpeg and FFprobe pipelines on synthetic fixtures,
//! validating the full lifecycle: Processing -> Verifying -> Atomic Finalization.

mod support;

use std::fs;
use std::sync::Arc;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use support::media_fixtures::*;
use tdm_core::db::Database;
use tdm_core::v2::capabilities::CollisionPolicy;
use tdm_core::v2::catalog::{AudioCodecFamily, VideoCodecFamily};
use tdm_core::v2::format::OutputContainer;
use tdm_core::v2::output::AudioExtractionProfile;
use tdm_core::v2::processing::pipeline::{MediaProcessingPipeline, ProcessingJobSpec};
use tdm_core::v2::processing::probe::FFprobeVerifier;

fn setup_pipeline_db(dir: &std::path::Path) -> Arc<Database> {
    let db_path = dir.join("pipeline_audit.sqlite");
    let db = Database::open(db_path).expect("Failed to initialize test db");
    // Insert download task row
    db.with_conn(|conn| {
        for i in 1..=20 {
            let id = format!("task-e2e-{:02}", i);
            conn.execute(
                "INSERT OR IGNORE INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at)
                 VALUES (?1, 'http://example.com/media', 'media.mp4', 'C:\\dummy\\media.mp4', 'C:\\dummy\\media.mp4.part', 1000, 1000, 'processing', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00')",
                [&id],
            )?;
        }
        Ok(())
    }).expect("Database seed failed");
    Arc::new(db)
}

#[tokio::test]
async fn test_e2e_01_remux_h264_aac_to_mp4_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline =
        MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db.clone());

    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a.m4a");
    let dest_final = dir.path().join("out_e2e_01.mp4");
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
    let published = pipeline
        .execute(
            "task-e2e-01",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-01 Remux pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());

    // Verify step audit records
    let audit_recorder = tdm_core::v2::processing::checkpoint::ProcessingAuditRecorder::new(db);
    let steps = audit_recorder.get_steps("task-e2e-01").unwrap();
    assert_eq!(steps.len(), 3);
    assert!(steps.iter().all(|s| s.status == "completed"));
}

#[tokio::test]
async fn test_e2e_02_remux_vp9_opus_to_webm_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let video = create_synthetic_vp9_video(dir.path(), "v.webm");
    let audio = create_synthetic_opus_audio(dir.path(), "a.opus");
    let dest_final = dir.path().join("out_e2e_02.webm");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::Remux {
        video_input: video,
        audio_input: Some(audio),
        container: OutputContainer::Webm,
        video_only: false,
        expected_vcodec: Some(VideoCodecFamily::Vp9),
        expected_acodec: Some(AudioCodecFamily::Opus),
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-02",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-02 WebM pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());
}

#[tokio::test]
async fn test_e2e_03_audio_extract_mp3_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let dest_final = dir.path().join("out_e2e_03.mp3");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::AudioExtract {
        input: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: Some(192),
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-03",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-03 Audio extraction pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());

    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier.probe(&dest_final, &cancel, None).await.unwrap();
    assert!(probe.primary_audio_codec().unwrap().contains("mp3"));
}

#[tokio::test]
async fn test_e2e_04_audio_extract_flac_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let dest_final = dir.path().join("out_e2e_04.flac");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::AudioExtract {
        input: combo,
        profile: AudioExtractionProfile::Flac,
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-04",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-04 FLAC extraction pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());
}

#[tokio::test]
async fn test_e2e_05_audio_extract_opus_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let dest_final = dir.path().join("out_e2e_05.opus");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::AudioExtract {
        input: combo,
        profile: AudioExtractionProfile::Opus {
            target_bitrate_kbps: 160,
        },
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: Some(160),
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-05",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-05 Opus extraction pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());
}

#[tokio::test]
async fn test_e2e_06_video_only_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let dest_final = dir.path().join("out_e2e_06_video_only.mp4");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::Remux {
        video_input: combo,
        audio_input: None,
        container: OutputContainer::Mp4,
        video_only: true,
        expected_vcodec: Some(VideoCodecFamily::H264),
        expected_acodec: None,
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-06",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-06 Video-only pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());
}

#[tokio::test]
async fn test_e2e_07_autorename_collision_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let dest_final = dir.path().join("duplicate.mp3");
    fs::write(&dest_final, b"existing file").unwrap();

    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::AudioExtract {
        input: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-07",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::AutoRename,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-07 AutoRename pipeline failed");

    let expected = dir.path().join("duplicate (1).mp3");
    assert_eq!(published, expected);
    assert!(expected.exists());
    assert_eq!(fs::read(&dest_final).unwrap(), b"existing file");
}

#[tokio::test]
async fn test_e2e_08_fail_collision_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let dest_final = dir.path().join("fail_target.mp3");
    fs::write(&dest_final, b"do not overwrite").unwrap();

    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::AudioExtract {
        input: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let res = pipeline
        .execute(
            "task-e2e-08",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Fail,
            &cancel,
            None,
            |_| {},
        )
        .await;

    assert!(res.is_err());
    assert_eq!(fs::read(&dest_final).unwrap(), b"do not overwrite");
}

#[tokio::test]
async fn test_e2e_09_corrupted_file_verification_failure() {
    let dir = tempdir().expect("tempdir failed");
    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let corrupted = dir.path().join("corrupted.mp4");
    fs::write(&corrupted, vec![0xFF; 256]).unwrap();

    let cancel = CancellationToken::new();
    let res = verifier.probe(&corrupted, &cancel, None).await;
    assert!(res.is_err(), "FFprobe must reject corrupted file");
}

#[tokio::test]
async fn test_e2e_10_truncated_header_verification_failure() {
    let dir = tempdir().expect("tempdir failed");
    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let truncated = dir.path().join("truncated.mp4");
    fs::write(&truncated, b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00").unwrap();

    let cancel = CancellationToken::new();
    let res = verifier.probe(&truncated, &cancel, None).await;
    assert!(res.is_err(), "FFprobe must reject truncated header");
}

#[tokio::test]
async fn test_e2e_11_cancellation_during_pipeline_cleans_up() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let dest_final = dir.path().join("cancelled_e2e.mp3");
    let staging = dir.path().join("staging");

    let cancel = CancellationToken::new();
    cancel.cancel(); // Pre-cancelled

    let spec = ProcessingJobSpec::AudioExtract {
        input: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
        expected_duration_secs: Some(2.0),
    };

    let res = pipeline
        .execute(
            "task-e2e-11",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await;

    assert!(res.is_err());
    assert_eq!(res.unwrap_err(), tdm_core::v2::V2Error::ProcessingCancelled);
    assert!(!dest_final.exists());
}

#[tokio::test]
async fn test_e2e_12_remux_mkv_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_mp3_audio(dir.path(), "a.mp3");
    let dest_final = dir.path().join("out_e2e_12.mkv");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::Remux {
        video_input: video,
        audio_input: Some(audio),
        container: OutputContainer::Mkv,
        video_only: false,
        expected_vcodec: Some(VideoCodecFamily::H264),
        expected_acodec: Some(AudioCodecFamily::Mp3),
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-12",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-12 MKV pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());
}

#[tokio::test]
async fn test_e2e_13_remux_ts_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let video = create_synthetic_h264_video(dir.path(), "v.mp4");
    let audio = create_synthetic_aac_audio(dir.path(), "a.m4a");
    let dest_final = dir.path().join("out_e2e_13.ts");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::Remux {
        video_input: video,
        audio_input: Some(audio),
        container: OutputContainer::Ts,
        video_only: false,
        expected_vcodec: Some(VideoCodecFamily::H264),
        expected_acodec: Some(AudioCodecFamily::Aac),
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-13",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-13 TS pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());
}

#[tokio::test]
async fn test_e2e_14_m4a_aac_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let aac = create_synthetic_aac_audio(dir.path(), "source.m4a");
    let dest_final = dir.path().join("out_e2e_14.m4a");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::AudioExtract {
        input: aac,
        profile: AudioExtractionProfile::M4a {
            target_bitrate_kbps: Some(192),
        },
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: false,
        custom_bitrate_kbps: None,
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let published = pipeline
        .execute(
            "task-e2e-14",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {},
        )
        .await
        .expect("E2E-14 M4A pipeline failed");

    assert_eq!(published, dest_final);
    assert!(dest_final.exists());
}

#[tokio::test]
async fn test_e2e_15_progress_reporting_during_e2e_pipeline() {
    let dir = tempdir().expect("tempdir failed");
    let db = setup_pipeline_db(dir.path());
    let pipeline = MediaProcessingPipeline::new(find_bundled_ffmpeg(), find_bundled_ffprobe(), db);

    let combo = create_synthetic_mp4_combo(dir.path(), "combo.mp4");
    let dest_final = dir.path().join("out_e2e_15.mp3");
    let staging = dir.path().join("staging");

    let spec = ProcessingJobSpec::AudioExtract {
        input: combo,
        profile: AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        source_codec: Some(AudioCodecFamily::Aac),
        allow_transcode: true,
        custom_bitrate_kbps: None,
        expected_duration_secs: Some(2.0),
    };

    let cancel = CancellationToken::new();
    let mut progress_count = 0;
    let published = pipeline
        .execute(
            "task-e2e-15",
            spec,
            &staging,
            &dest_final,
            CollisionPolicy::Overwrite,
            &cancel,
            None,
            |_| {
                progress_count += 1;
            },
        )
        .await
        .expect("E2E-15 Progress pipeline failed");

    assert!(published.exists());
    assert!(
        progress_count > 0,
        "Progress callback must be invoked during pipeline"
    );
}
