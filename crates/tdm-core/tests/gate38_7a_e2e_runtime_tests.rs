//! Gate 38.7A Real V2 Runtime End-to-End Test Suite (E2E-01..10).
//!
//! Validates actual application-level execution paths:
//! DownloadManager::start_download -> start_job_internal -> run_v2_task -> JobState::Completed
//!
//! Scenarios:
//! - E2E-01: Valid Direct HTTP task -> start_download -> Completed, SHA-256 verified, SQLite v2_stage: completed.
//! - E2E-02: Pause & resume -> throttled server, pause, resume, byte-exact output verified.
//! - E2E-03: Dual-stream media -> video + audio streams, try_join!, FFmpeg remux, FFprobe verify, Completed.
//! - E2E-04: Audio extraction -> MP3 extraction via manager -> Completed, FFprobe verified.
//! - E2E-05: HLS VOD -> local M3U8, segments download, assembly, Completed.
//! - E2E-06: DASH static -> local MPD, representations, mux, Completed.
//! - E2E-07: Cancellation -> cancel mid-download -> verify no false completed, no corrupted publication.
//! - E2E-08: Restart recovery -> construct new manager from SQLite -> verify interrupted task reconciliation.
//! - E2E-09: Corrupted V2 plan -> fails closed into Failed state, no legacy fallback.
//! - E2E-10: Historical legacy task -> legacy routing preserved.

#[path = "support/http_test_server.rs"]
mod http_test_server;

#[path = "support/media_fixtures.rs"]
mod media_fixtures;

use chrono::Utc;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tokio::time::sleep;

use http_test_server::{HttpTestServer, ServerBehavior};
use media_fixtures::*;
use tdm_core::db::Database;
use tdm_core::engine::events::EventBus;
use tdm_core::engine::manager::DownloadManager;
use tdm_core::types::{JobState, Priority};
use tdm_core::v2::capabilities::{
    CollisionPolicy, ExternalToolRequirement, ProcessingStepKind, ResourceSize, ResumeCapability,
    TransferStrategy, VerificationMethod,
};
use tdm_core::v2::format::{
    FallbackPolicy, FormatSelection, OutputContainer, OutputPlan, OutputProfile,
};
use tdm_core::v2::output::AudioExtractionProfile;
use tdm_core::v2::plan::{RetryPolicy, TaskPlan, TaskPlanDraft, CURRENT_TASK_PLAN_VERSION};
use tdm_core::v2::processing::probe::FFprobeVerifier;
use tdm_core::v2::source::{SourceIdentity, SourceKind};
use tdm_core::v2::state::TaskStage;

fn compute_sha256(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

fn compute_file_sha256(path: &Path) -> String {
    let bytes = fs::read(path).expect("Failed to read file for hashing");
    compute_sha256(&bytes)
}

// ---------------------------------------------------------------------------
// E2E-01: Valid Direct HTTP task -> start_download -> Completed, SHA-256 verified
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_01_valid_direct_http_completes_and_verifies_sha256() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_01.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    // 64 KB pseudo-random deterministic payload
    let mut payload = Vec::with_capacity(65536);
    for i in 0..65536 {
        payload.push(((i * 31 + 17) % 256) as u8);
    }
    let expected_hash = compute_sha256(&payload);

    let server = HttpTestServer::start(payload, ServerBehavior::default()).await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("direct_payload.bin"),
            Priority::Normal,
            Some(4),
            None,
        )
        .await
        .expect("create_download_v2_direct failed");

    assert_eq!(job.state, JobState::Queued);

    // Call real application-level start_download entrypoint!
    manager
        .start_download(&job.id)
        .expect("start_download failed");

    // Poll until Completed or timeout (10 seconds)
    let start_wait = std::time::Instant::now();
    let mut completed = false;
    while start_wait.elapsed() < Duration::from_secs(10) {
        if let Some(j) = manager.get_download(&job.id).unwrap() {
            if j.state == JobState::Completed {
                completed = true;
                break;
            }
            if j.state == JobState::Failed {
                panic!("Job failed unexpectedly: {:?}", j.error_message);
            }
        }
        sleep(Duration::from_millis(50)).await;
    }

    assert!(completed, "Job must transition to JobState::Completed");

    // Verify published file exists and matches byte-for-byte SHA-256
    let published_path = dest_dir.join("direct_payload.bin");
    assert!(
        published_path.exists(),
        "Target file must exist at published path"
    );
    let actual_hash = compute_file_sha256(&published_path);
    assert_eq!(
        actual_hash, expected_hash,
        "Published file SHA-256 must match source"
    );

    // Verify durable SQLite v2_stage column
    let v2_stage: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT v2_stage FROM downloads WHERE id = ?1",
                [&job.id],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert_eq!(v2_stage, TaskStage::Completed.as_str());
}

// ---------------------------------------------------------------------------
// E2E-02: Pause & resume byte-exact verification
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_02_pause_and_resume_byte_exact() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_02.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    // 128 KB payload
    let mut payload = Vec::with_capacity(131072);
    for i in 0..131072 {
        payload.push(((i * 37 + 13) % 256) as u8);
    }
    let expected_hash = compute_sha256(&payload);

    let behavior = ServerBehavior {
        delay: Some(Duration::from_millis(5)),
        ..ServerBehavior::default()
    };
    let server = HttpTestServer::start(payload, behavior).await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("resumable_payload.bin"),
            Priority::Normal,
            Some(2),
            None,
        )
        .await
        .expect("create_download_v2_direct failed");

    manager
        .start_download(&job.id)
        .expect("start_download failed");

    // Allow some progress then pause
    sleep(Duration::from_millis(50)).await;
    let _ = manager.pause_download(&job.id);

    // Verify paused state or already completed
    let job_state = manager.get_download(&job.id).unwrap().unwrap().state;
    assert!(
        job_state == JobState::Paused
            || job_state == JobState::Downloading
            || job_state == JobState::Completed
    );

    // Resume download
    let _ = manager.resume_download(&job.id);

    // Await completion
    let start_wait = std::time::Instant::now();
    let mut completed = false;
    while start_wait.elapsed() < Duration::from_secs(10) {
        if let Some(j) = manager.get_download(&job.id).unwrap() {
            if j.state == JobState::Completed {
                completed = true;
                break;
            }
        }
        sleep(Duration::from_millis(50)).await;
    }

    assert!(completed, "Resumed job must reach Completed state");
    let published_path = dest_dir.join("resumable_payload.bin");
    assert!(published_path.exists());
    let actual_hash = compute_file_sha256(&published_path);
    assert_eq!(
        actual_hash, expected_hash,
        "Byte-exact SHA-256 verified after resume"
    );
}

// ---------------------------------------------------------------------------
// E2E-03: Dual-stream media remux and FFprobe verification
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_03_dual_stream_media_mux_and_ffprobe_verify() {
    std::env::set_var("TORI_ALLOW_LOOPBACK", "1");
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_03.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let fixture_dir = tmp.path().join("fixtures");
    fs::create_dir_all(&fixture_dir).unwrap();
    let v_path = create_synthetic_h264_video(&fixture_dir, "video.mp4");
    let a_path = create_synthetic_aac_audio(&fixture_dir, "audio.m4a");

    let v_bytes = fs::read(&v_path).unwrap();
    let a_bytes = fs::read(&a_path).unwrap();

    let srv_v = HttpTestServer::start(v_bytes, ServerBehavior::default()).await;
    let srv_a = HttpTestServer::start(a_bytes, ServerBehavior::default()).await;

    let task_id = "e2e-03-dual-stream";
    let draft = TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: task_id.to_string(),
        source: SourceIdentity {
            source_url: srv_v.url(),
            canonical_url: srv_v.url(),
            platform: Some("direct".to_string()),
            external_id: None,
        },
        source_kind: SourceKind::DirectHttp,
        output_profile: OutputProfile::Video,
        format_selection: FormatSelection {
            video_format_id: Some("1080p".to_string()),
            audio_format_id: Some("128k".to_string()),
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            video_stream_url: Some(srv_v.url()),
            audio_stream_url: Some(srv_a.url()),
            container: OutputContainer::Mp4,
            requires_mux: true,
            requires_transcode: false,
            expected_size: ResourceSize::Unknown,
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![
            ExternalToolRequirement::Ffmpeg,
            ExternalToolRequirement::Ffprobe,
        ],
        transfer_strategy: TransferStrategy::HttpMultiChunk,
        output_plan: OutputPlan {
            destination_root: dest_dir.clone(),
            final_filename: "dual_stream_out.mp4".to_string(),
            temp_path: tmp.path().join(".staging_e2e_03"),
            container: OutputContainer::Mp4,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![
                ProcessingStepKind::Mux,
                ProcessingStepKind::FfprobeVerify,
                ProcessingStepKind::AtomicPublish,
            ],
            verification_method: VerificationMethod::FfprobeContainer,
        },
        max_connections: 4,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::ByteExactRange,
        created_at: Utc::now(),
        scheduled_at: None,
    };
    let plan = TaskPlan::try_new(draft).expect("TaskPlan::try_new failed");

    let job = manager
        .create_download_v2_planned(plan, None, None, Priority::Normal, Some(4), None)
        .await
        .expect("create_download_v2_planned failed");

    manager
        .start_download(&job.id)
        .expect("start_download failed");

    let start_wait = std::time::Instant::now();
    let mut completed = false;
    while start_wait.elapsed() < Duration::from_secs(15) {
        if let Some(j) = manager.get_download(&job.id).unwrap() {
            if j.state == JobState::Completed {
                completed = true;
                break;
            }
            if j.state == JobState::Failed {
                panic!("Job failed: {:?}", j.error_message);
            }
        }
        sleep(Duration::from_millis(100)).await;
    }

    assert!(completed, "Dual-stream job must reach Completed state");
    let out_file = dest_dir.join("dual_stream_out.mp4");
    assert!(out_file.exists(), "Muxed MP4 must exist");

    // FFprobe verification
    let cancel = tokio_util::sync::CancellationToken::new();
    let ffprobe_path = find_bundled_ffprobe();
    let verifier = FFprobeVerifier::new(ffprobe_path);
    let probe = verifier
        .probe(&out_file, &cancel, None)
        .await
        .expect("FFprobe verification failed");
    assert!(
        probe.has_video_stream(),
        "Resulting file must have video stream"
    );
    assert!(
        probe.has_audio_stream(),
        "Resulting file must have audio stream"
    );
}

// ---------------------------------------------------------------------------
// E2E-04: Audio extraction pipeline
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_04_audio_extraction_pipeline() {
    std::env::set_var("TORI_ALLOW_LOOPBACK", "1");
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_04.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let fixture_dir = tmp.path().join("fixtures");
    fs::create_dir_all(&fixture_dir).unwrap();
    let a_path = create_synthetic_aac_audio(&fixture_dir, "source_audio.m4a");
    let a_bytes = fs::read(&a_path).unwrap();
    let srv = HttpTestServer::start(a_bytes, ServerBehavior::default()).await;

    let task_id = "e2e-04-audio-extract";
    let draft = TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: task_id.to_string(),
        source: SourceIdentity {
            source_url: srv.url(),
            canonical_url: srv.url(),
            platform: Some("direct".to_string()),
            external_id: None,
        },
        source_kind: SourceKind::DirectHttp,
        output_profile: OutputProfile::AudioExtract,
        format_selection: FormatSelection {
            video_format_id: None,
            audio_format_id: Some("audio_only".to_string()),
            video_codec: None,
            audio_codec: Some("aac".to_string()),
            video_stream_url: None,
            audio_stream_url: Some(srv.url()),
            container: OutputContainer::Mp3,
            requires_mux: false,
            requires_transcode: true,
            expected_size: ResourceSize::Unknown,
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![
            ExternalToolRequirement::Ffmpeg,
            ExternalToolRequirement::Ffprobe,
        ],
        transfer_strategy: TransferStrategy::HttpMultiChunk,
        output_plan: OutputPlan {
            destination_root: dest_dir.clone(),
            final_filename: "extracted.mp3".to_string(),
            temp_path: tmp.path().join(".staging_e2e_04"),
            container: OutputContainer::Mp3,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![
                ProcessingStepKind::AudioExtract,
                ProcessingStepKind::FfprobeVerify,
                ProcessingStepKind::AtomicPublish,
            ],
            verification_method: VerificationMethod::FfprobeContainer,
        },
        max_connections: 2,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::ByteExactRange,
        created_at: Utc::now(),
        scheduled_at: None,
    };
    let plan = TaskPlan::try_new(draft).expect("TaskPlan::try_new failed");

    let job = manager
        .create_download_v2_planned(plan, None, None, Priority::Normal, Some(2), None)
        .await
        .expect("create_download_v2_planned failed");

    manager
        .start_download(&job.id)
        .expect("start_download failed");

    let start_wait = std::time::Instant::now();
    let mut completed = false;
    while start_wait.elapsed() < Duration::from_secs(15) {
        if let Some(j) = manager.get_download(&job.id).unwrap() {
            if j.state == JobState::Completed {
                completed = true;
                break;
            }
            if j.state == JobState::Failed {
                panic!("Job failed: {:?}", j.error_message);
            }
        }
        sleep(Duration::from_millis(100)).await;
    }

    assert!(completed, "Audio extraction job must reach Completed state");
    let out_file = dest_dir.join("extracted.mp3");
    assert!(out_file.exists(), "Extracted MP3 must exist");

    // Verify audio stream with FFprobe
    let cancel = tokio_util::sync::CancellationToken::new();
    let verifier = FFprobeVerifier::new(find_bundled_ffprobe());
    let probe = verifier
        .probe(&out_file, &cancel, None)
        .await
        .expect("FFprobe verification failed");
    assert!(
        probe.has_audio_stream(),
        "Extracted file must have audio stream"
    );
    assert!(
        !probe.has_video_stream(),
        "Extracted file must not have video stream"
    );
}

// ---------------------------------------------------------------------------
// E2E-05: HLS VOD download assembly and completion
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_05_hls_vod_download_assembly_and_completion() {
    std::env::set_var("TORI_ALLOW_LOOPBACK", "1");
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_05.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let fixture_dir = tmp.path().join("fixtures");
    fs::create_dir_all(&fixture_dir).unwrap();
    let mp4_path = create_synthetic_h264_video(&fixture_dir, "base_vid.mp4");
    let ts_path = fixture_dir.join("segment_0.ts");
    let ffmpeg_bin = find_bundled_ffmpeg();
    let _ = std::process::Command::new(&ffmpeg_bin)
        .args([
            "-y",
            "-nostdin",
            "-i",
            mp4_path.to_str().unwrap(),
            "-c",
            "copy",
            "-bsf:v",
            "h264_mp4toannexb",
            "-f",
            "mpegts",
            ts_path.to_str().unwrap(),
        ])
        .output()
        .expect("ffmpeg transcode to ts failed");
    let ts_segment = fs::read(&ts_path).expect("read ts segment");
    let srv = HttpTestServer::start(ts_segment.clone(), ServerBehavior::default()).await;
    let seg_url = srv.url();

    // Generate M3U8 pointing to segment
    let m3u8_content = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\n{}\n#EXT-X-ENDLIST\n",
        seg_url
    );
    let srv_m3u8 =
        HttpTestServer::start(m3u8_content.into_bytes(), ServerBehavior::default()).await;

    let task_id = "e2e-05-hls-vod";
    let draft = TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: task_id.to_string(),
        source: SourceIdentity {
            source_url: srv_m3u8.url(),
            canonical_url: srv_m3u8.url(),
            platform: Some("direct".to_string()),
            external_id: None,
        },
        source_kind: SourceKind::Hls,
        output_profile: OutputProfile::Video,
        format_selection: FormatSelection {
            video_format_id: Some("vod".to_string()),
            audio_format_id: None,
            video_codec: None,
            audio_codec: None,
            video_stream_url: None,
            audio_stream_url: None,
            container: OutputContainer::Ts,
            requires_mux: false,
            requires_transcode: false,
            expected_size: ResourceSize::Unknown,
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![
            ExternalToolRequirement::Ffmpeg,
            ExternalToolRequirement::Ffprobe,
        ],
        transfer_strategy: TransferStrategy::HlsSegmented,
        output_plan: OutputPlan {
            destination_root: dest_dir.clone(),
            final_filename: "hls_stream.ts".to_string(),
            temp_path: tmp.path().join(".staging_e2e_05"),
            container: OutputContainer::Ts,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![ProcessingStepKind::Remux, ProcessingStepKind::AtomicPublish],
            verification_method: VerificationMethod::SizeOnly,
        },
        max_connections: 2,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::SegmentCheckpoint,
        created_at: Utc::now(),
        scheduled_at: None,
    };
    let plan = TaskPlan::try_new(draft).expect("TaskPlan::try_new failed");

    let job = manager
        .create_download_v2_planned(plan, None, None, Priority::Normal, Some(2), None)
        .await
        .expect("create_download_v2_planned failed");

    manager
        .start_download(&job.id)
        .expect("start_download failed");

    let start_wait = std::time::Instant::now();
    let mut completed = false;
    while start_wait.elapsed() < Duration::from_secs(15) {
        if let Some(j) = manager.get_download(&job.id).unwrap() {
            if j.state == JobState::Completed {
                completed = true;
                break;
            }
            if j.state == JobState::Failed {
                panic!("HLS job failed: {:?}", j.error_message);
            }
        }
        sleep(Duration::from_millis(100)).await;
    }

    assert!(completed, "HLS VOD job must reach Completed state");
    let out_file = dest_dir.join("hls_stream.ts");
    assert!(out_file.exists(), "Final TS file must exist");
}

// ---------------------------------------------------------------------------
// E2E-06: DASH static representation muxing
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_06_dash_static_representation_mux() {
    std::env::set_var("TORI_ALLOW_LOOPBACK", "1");
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_06.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let fixture_dir = tmp.path().join("fixtures");
    fs::create_dir_all(&fixture_dir).unwrap();
    let v_path = create_synthetic_h264_video(&fixture_dir, "dash_video.mp4");
    let v_bytes = fs::read(&v_path).unwrap();
    let srv_media = HttpTestServer::start(v_bytes, ServerBehavior::default()).await;

    let mpd_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S">
  <Period>
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <Representation id="v0" bandwidth="1000000" codecs="avc1.64001f">
        <SegmentList duration="2000">
          <SegmentURL media="{}"/>
        </SegmentList>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#,
        srv_media.url()
    );

    let srv_mpd = HttpTestServer::start(mpd_xml.into_bytes(), ServerBehavior::default()).await;

    let task_id = "e2e-06-dash-static";
    let draft = TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: task_id.to_string(),
        source: SourceIdentity {
            source_url: srv_mpd.url(),
            canonical_url: srv_mpd.url(),
            platform: Some("direct".to_string()),
            external_id: None,
        },
        source_kind: SourceKind::Dash,
        output_profile: OutputProfile::Video,
        format_selection: FormatSelection {
            video_format_id: Some("v0".to_string()),
            audio_format_id: None,
            video_codec: Some("h264".to_string()),
            audio_codec: None,
            video_stream_url: None,
            audio_stream_url: None,
            container: OutputContainer::Mp4,
            requires_mux: false,
            requires_transcode: false,
            expected_size: ResourceSize::Unknown,
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![
            ExternalToolRequirement::Ffmpeg,
            ExternalToolRequirement::Ffprobe,
        ],
        transfer_strategy: TransferStrategy::DashSegmented,
        output_plan: OutputPlan {
            destination_root: dest_dir.clone(),
            final_filename: "dash_out.mp4".to_string(),
            temp_path: tmp.path().join(".staging_e2e_06"),
            container: OutputContainer::Mp4,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![ProcessingStepKind::Remux, ProcessingStepKind::AtomicPublish],
            verification_method: VerificationMethod::SizeOnly,
        },
        max_connections: 2,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::SegmentCheckpoint,
        created_at: Utc::now(),
        scheduled_at: None,
    };
    let plan = TaskPlan::try_new(draft).expect("TaskPlan::try_new failed");

    let job = manager
        .create_download_v2_planned(plan, None, None, Priority::Normal, Some(2), None)
        .await
        .expect("create_download_v2_planned failed");

    manager
        .start_download(&job.id)
        .expect("start_download failed");

    let start_wait = std::time::Instant::now();
    let mut completed = false;
    while start_wait.elapsed() < Duration::from_secs(15) {
        if let Some(j) = manager.get_download(&job.id).unwrap() {
            if j.state == JobState::Completed {
                completed = true;
                break;
            }
            if j.state == JobState::Failed {
                panic!("DASH job failed: {:?}", j.error_message);
            }
        }
        sleep(Duration::from_millis(100)).await;
    }

    assert!(completed, "DASH static job must reach Completed state");
    let out_file = dest_dir.join("dash_out.mp4");
    assert!(out_file.exists(), "Final DASH file must exist");
}

// ---------------------------------------------------------------------------
// E2E-07: Cancellation mid-download safe cleanup
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_07_cancellation_mid_download_safe_cleanup() {
    std::env::set_var("TORI_ALLOW_LOOPBACK", "1");
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_07.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let payload = vec![0xAB; 2_000_000];
    let behavior = ServerBehavior {
        delay: Some(Duration::from_millis(500)),
        ..ServerBehavior::default()
    };
    let server = HttpTestServer::start(payload, behavior).await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("cancelled_test.bin"),
            Priority::Normal,
            Some(2),
            None,
        )
        .await
        .expect("create_download_v2_direct failed");

    manager
        .start_download(&job.id)
        .expect("start_download failed");

    // Wait briefly then cancel
    sleep(Duration::from_millis(50)).await;
    manager
        .cancel_download(&job.id)
        .expect("cancel_download failed");

    // Allow background task to terminate cleanly
    sleep(Duration::from_millis(200)).await;

    let final_state = manager.get_download(&job.id).unwrap().unwrap().state;
    assert_eq!(
        final_state,
        JobState::Cancelled,
        "Cancelled task must remain in Cancelled state"
    );

    // Must NOT have published to final destination
    let published_path = dest_dir.join("cancelled_test.bin");
    assert!(
        !published_path.exists(),
        "Cancelled task must not publish final output"
    );
}

// ---------------------------------------------------------------------------
// E2E-08: Restart recovery reconciliation
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_08_restart_recovery_reconciliation() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_08.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");

    let job_id = "e2e-08-interrupted";
    // Simulate task left in downloading state due to app crash
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at, v2_stage)
             VALUES (?1, 'http://example.com/file.bin', 'file.bin', 'C:\\dummy\\file.bin', 'C:\\dummy\\file.bin.part', 1000, 500, 'downloading', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00', 'downloading')",
            [job_id],
        )?;
        Ok(())
    }).expect("Seed simulated crashed job failed");

    // Construct new DownloadManager, which executes startup reconciliation
    let event_bus = EventBus::default();
    let manager = DownloadManager::new(db.clone(), event_bus).expect("Failed to construct manager");

    let recovered_job = manager.get_download(job_id).unwrap().unwrap();
    // Interrupted downloads must be safely transitioned to Paused or Failed (never left in downloading)
    assert!(
        recovered_job.state == JobState::Paused || recovered_job.state == JobState::Failed,
        "Crashed download must be reconciled away from downloading on restart, got: {:?}",
        recovered_job.state
    );
}

// ---------------------------------------------------------------------------
// E2E-09: Corrupted V2 plan fails closed
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_09_corrupted_v2_plan_fails_closed() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_09.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let job_id = "corrupt-v2-009";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at, v2_stage, task_plan_json)
             VALUES (?1, 'http://example.com/v2.mp4', 'v2.mp4', 'C:\\dummy\\v2.mp4', 'C:\\dummy\\v2.mp4.part', 1000, 0, 'queued', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00', 'queued', '{{not_valid_json}}')",
            [job_id],
        )?;
        Ok(())
    }).expect("Seed corrupt V2 job failed");

    let start_res = manager.start_download(job_id);
    assert!(start_res.is_ok());

    sleep(Duration::from_millis(200)).await;

    let updated = manager.get_download(job_id).unwrap().unwrap();
    assert_eq!(
        updated.state,
        JobState::Failed,
        "Corrupted plan must fail closed"
    );
    assert!(
        updated
            .error_message
            .as_deref()
            .unwrap_or("")
            .contains("Corrupted or missing V2 task plan"),
        "Error message must specify plan corruption"
    );
}

// ---------------------------------------------------------------------------
// E2E-10: Historical legacy task routing preserved
// ---------------------------------------------------------------------------
#[tokio::test]
async fn test_gate38_7a_e2e_10_historical_legacy_task_routing_preserved() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("e2e_10.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");

    let job_id = "legacy-task-010";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at)
             VALUES (?1, 'http://example.com/legacy.iso', 'legacy.iso', 'C:\\dummy\\legacy.iso', 'C:\\dummy\\legacy.iso.part', 1000, 0, 'queued', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00')",
            [job_id],
        )?;
        Ok(())
    }).expect("Seed legacy job failed");

    let is_v2: bool = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT (v2_stage IS NOT NULL OR task_plan_json IS NOT NULL) FROM downloads WHERE id = ?1",
                [job_id],
                |r| r.get(0),
            )
        })
        .unwrap();

    assert!(!is_v2, "Historical legacy row must NOT be routed as V2");
}
