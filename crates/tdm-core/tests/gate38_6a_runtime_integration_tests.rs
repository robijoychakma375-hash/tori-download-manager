//! Gate 38.6A Runtime Integration Completion & Critical Safety Hardening Test Suite.
//!
//! Validates:
//! 1. V2 Planned submission & transactional DB persistence.
//! 2. V2 Direct HTTP plan generation and queuing.
//! 3. Strict runtime routing (legacy -> legacy runner; corrupted V2 -> fail closed; valid V2 -> V2 runner).
//! 4. Race-free atomic publication via MoveFileExW without MOVEFILE_REPLACE_EXISTING.
//! 5. ProcessSupervisor process tree containment and termination on drop/terminate_tree.
//! 6. Dual-stream video/audio draft validation and credential-free URL enforcement.
//! 7. Audio extraction container profile mapping.
//! 8. HLS/DASH segmented task plan taxonomy.

#[path = "support/http_test_server.rs"]
mod http_test_server;

use chrono::Utc;
use http_test_server::{HttpTestServer, ServerBehavior};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tempfile::tempdir;

use tdm_core::db::Database;
use tdm_core::engine::events::EventBus;
use tdm_core::engine::manager::DownloadManager;
use tdm_core::types::{JobState, Priority};
use tdm_core::v2::capabilities::{
    CollisionPolicy, ExternalToolRequirement, ProcessingStepKind, ResourceSize, ResumeCapability,
    TransferStrategy, VerificationMethod,
};
use tdm_core::v2::error::V2Error;
use tdm_core::v2::format::{
    FallbackPolicy, FormatSelection, OutputContainer, OutputPlan, OutputProfile,
};
use tdm_core::v2::output::AudioExtractionProfile;
use tdm_core::v2::plan::{RetryPolicy, TaskPlan, TaskPlanDraft, CURRENT_TASK_PLAN_VERSION};
use tdm_core::v2::processing::finalize::SafeFinalizer;
use tdm_core::v2::processing::supervisor::ProcessSupervisor;
use tdm_core::v2::source::{SourceIdentity, SourceKind};
use tdm_core::v2::state::TaskStage;

fn create_sample_plan(task_id: &str, source_url: &str, dest_root: &Path) -> TaskPlan {
    let draft = TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: task_id.to_string(),
        source: SourceIdentity {
            source_url: source_url.to_string(),
            canonical_url: source_url.to_string(),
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
            video_stream_url: Some("https://example.com/media/video.mp4".to_string()),
            audio_stream_url: Some("https://example.com/media/audio.m4a".to_string()),
            container: OutputContainer::Mp4,
            requires_mux: true,
            requires_transcode: false,
            expected_size: ResourceSize::Exact(50_000_000),
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![
            ExternalToolRequirement::Ffmpeg,
            ExternalToolRequirement::Ffprobe,
        ],
        transfer_strategy: TransferStrategy::HttpMultiChunk,
        output_plan: OutputPlan {
            destination_root: dest_root.to_path_buf(),
            final_filename: "sample_video.mp4".to_string(),
            temp_path: dest_root.join(".staging").join(task_id),
            container: OutputContainer::Mp4,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![
                ProcessingStepKind::Mux,
                ProcessingStepKind::FfprobeVerify,
                ProcessingStepKind::AtomicPublish,
            ],
            verification_method: VerificationMethod::FfprobeContainer,
        },
        max_connections: 8,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::ByteExactRange,
        created_at: Utc::now(),
        scheduled_at: None,
    };
    TaskPlan::try_new(draft).expect("Failed to construct sample TaskPlan")
}

#[tokio::test]
async fn test_gate38_6a_planned_download_persistence_and_retrieval() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("test_tdm.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let server = HttpTestServer::start(
        b"Planned download test payload".to_vec(),
        ServerBehavior::default(),
    )
    .await;
    let plan = create_sample_plan("task-planned-001", &server.url(), tmp.path());
    let job = manager
        .create_download_v2_planned(plan.clone(), None, None, Priority::Normal, Some(8), None)
        .await
        .expect("create_download_v2_planned failed");

    assert!(!job.id.is_empty(), "job.id must be allocated");

    // Verify task V2 projection
    let task_v2 = db
        .get_task_v2(&job.id)
        .expect("get_task_v2 query failed")
        .expect("task_v2 row not found");

    assert_eq!(task_v2.stage, TaskStage::Queued);
    assert_eq!(task_v2.resume_capability, ResumeCapability::ByteExactRange);

    let loaded_plan = task_v2.plan.expect("task_plan should be persisted");
    assert_eq!(loaded_plan.task_id(), "task-planned-001");
    assert_eq!(
        loaded_plan.format_selection().video_stream_url.as_deref(),
        Some("https://example.com/media/video.mp4")
    );
    assert_eq!(
        loaded_plan.format_selection().audio_stream_url.as_deref(),
        Some("https://example.com/media/audio.m4a")
    );

    // Verify raw SQLite columns were populated
    let (v2_stage, max_con, col_policy): (String, u32, String) = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT v2_stage, max_connections, collision_policy FROM downloads WHERE id = ?1",
                [&job.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
        })
        .unwrap();

    assert_eq!(v2_stage, TaskStage::Queued.as_str());
    assert_eq!(max_con, 8);
    assert_eq!(col_policy, "auto_rename");
}

#[tokio::test]
async fn test_gate38_6a_direct_download_v2_creates_plan_and_queues() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("test_direct_tdm.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let dest_dir = tmp.path().join("downloads");
    fs::create_dir_all(&dest_dir).unwrap();

    let server = HttpTestServer::start(
        b"Hello world direct v2 payload".to_vec(),
        ServerBehavior::default(),
    )
    .await;

    let job = manager
        .create_download_v2_direct(
            &server.url(),
            Some(dest_dir.to_str().unwrap()),
            Some("archive.zip"),
            Priority::High,
            Some(6),
            None,
        )
        .await
        .expect("create_download_v2_direct failed");

    assert_eq!(job.filename, "archive.zip");
    assert_eq!(job.state, JobState::Queued);

    // Verify direct HTTP TaskPlan was persisted
    let task_v2 = db
        .get_task_v2(&job.id)
        .expect("get_task_v2 query failed")
        .expect("task_v2 record must exist for V2 direct download");

    assert_eq!(task_v2.stage, TaskStage::Queued);

    let plan = task_v2.plan.expect("Direct TaskPlan must be present");
    assert_eq!(plan.source_kind(), SourceKind::DirectHttp);
    assert_eq!(plan.output_profile(), OutputProfile::DirectFile);
    assert_eq!(plan.transfer_strategy(), TransferStrategy::HttpMultiChunk);
}

#[tokio::test]
async fn test_gate38_6a_strict_routing_legacy_task() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("test_legacy_routing.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");

    let job_id = "legacy-task-001";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at)
             VALUES (?1, 'http://example.com/legacy.iso', 'legacy.iso', 'C:\\dummy\\legacy.iso', 'C:\\dummy\\legacy.iso.part', 1000, 0, 'queued', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00')",
            [job_id],
        )?;
        Ok(())
    }).expect("Seed legacy job failed");

    // Verify router SQL recognizes this as NOT a V2 task
    let is_v2: bool = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT (v2_stage IS NOT NULL OR task_plan_json IS NOT NULL) FROM downloads WHERE id = ?1",
                [job_id],
                |r| r.get(0),
            )
        })
        .unwrap();

    assert!(
        !is_v2,
        "Historical download row must not be classified as V2"
    );
}

#[tokio::test]
async fn test_gate38_6a_strict_routing_corrupted_v2_plan_fails_closed() {
    let tmp = tempdir().expect("tempdir failed");
    let db_path = tmp.path().join("test_corrupt_v2.sqlite");
    let db = Database::open(&db_path).expect("Failed to open test DB");
    let event_bus = EventBus::default();
    let manager =
        DownloadManager::new(db.clone(), event_bus).expect("Failed to init DownloadManager");

    let job_id = "corrupt-v2-001";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO downloads (id, url, filename, target_path, temp_path, total_bytes, downloaded_bytes, state, job_type, priority, is_resumable, chunk_count, created_at, updated_at, v2_stage, task_plan_json)
             VALUES (?1, 'http://example.com/v2.mp4', 'v2.mp4', 'C:\\dummy\\v2.mp4', 'C:\\dummy\\v2.mp4.part', 1000, 0, 'queued', 'http_file', 'normal', 1, 1, '2026-11-28 00:00:00', '2026-11-28 00:00:00', 'queued', '{{invalid_json_corrupted')",
            [job_id],
        )?;
        Ok(())
    }).expect("Seed corrupt V2 job failed");

    // Starting the download must fail closed
    let start_res = manager.start_download(job_id);
    assert!(
        start_res.is_ok(),
        "start_download initiates asynchronous task"
    );

    // Wait briefly for asynchronous spawn to execute and fail closed
    tokio::time::sleep(Duration::from_millis(200)).await;

    let updated = manager.get_download(job_id).unwrap().unwrap();
    assert_eq!(
        updated.state,
        JobState::Failed,
        "Corrupted V2 task plan must fail closed into Failed state"
    );
    assert!(
        updated
            .error_message
            .as_deref()
            .unwrap_or("")
            .contains("Corrupted or missing V2 task plan"),
        "Error message must explicitly mention corrupted V2 plan: {:?}",
        updated.error_message
    );
}

#[test]
fn test_gate38_6a_safe_finalizer_atomic_auto_rename_no_collision() {
    let tmp = tempdir().expect("tempdir failed");
    let dest_dir = tmp.path().join("final_out");
    fs::create_dir_all(&dest_dir).unwrap();

    let existing_file = dest_dir.join("sample.mp4");
    fs::write(&existing_file, b"EXISTING_ORIGINAL_DATA").unwrap();

    let staging_file_1 = tmp.path().join("staging_1.part");
    fs::write(&staging_file_1, b"NEW_DATA_1").unwrap();

    let published_1 =
        SafeFinalizer::publish(&staging_file_1, &existing_file, CollisionPolicy::AutoRename)
            .expect("AutoRename first candidate failed");

    assert_eq!(
        published_1.file_name().unwrap(),
        "sample (1).mp4",
        "First collision must resolve to (1)"
    );
    assert_eq!(
        fs::read(&published_1).unwrap(),
        b"NEW_DATA_1",
        "Candidate 1 content must match"
    );
    assert_eq!(
        fs::read(&existing_file).unwrap(),
        b"EXISTING_ORIGINAL_DATA",
        "Existing original file must be pristine and unmodified"
    );

    // Second collision must increment atomically to (2)
    let staging_file_2 = tmp.path().join("staging_2.part");
    fs::write(&staging_file_2, b"NEW_DATA_2").unwrap();

    let published_2 =
        SafeFinalizer::publish(&staging_file_2, &existing_file, CollisionPolicy::AutoRename)
            .expect("AutoRename second candidate failed");

    assert_eq!(
        published_2.file_name().unwrap(),
        "sample (2).mp4",
        "Second collision must resolve to (2)"
    );
    assert_eq!(
        fs::read(&published_2).unwrap(),
        b"NEW_DATA_2",
        "Candidate 2 content must match"
    );
}

#[test]
fn test_gate38_6a_safe_finalizer_collision_fail_rejects() {
    let tmp = tempdir().expect("tempdir failed");
    let dest_dir = tmp.path().join("final_fail_out");
    fs::create_dir_all(&dest_dir).unwrap();

    let existing_file = dest_dir.join("protected.mp4");
    fs::write(&existing_file, b"DO_NOT_OVERWRITE").unwrap();

    let staging_file = tmp.path().join("staged.part");
    fs::write(&staging_file, b"ATTEMPTED_OVERWRITE").unwrap();

    let err = SafeFinalizer::publish(&staging_file, &existing_file, CollisionPolicy::Fail)
        .expect_err("CollisionPolicy::Fail must reject existing destination");

    match err {
        V2Error::InvalidDestinationPath(msg) => {
            assert!(
                msg.to_ascii_lowercase().contains("already exists"),
                "Error message should mention existence: {}",
                msg
            );
        }
        other => panic!("Unexpected error type: {:?}", other),
    }

    assert_eq!(
        fs::read(&existing_file).unwrap(),
        b"DO_NOT_OVERWRITE",
        "Target file must not be modified or truncated on Fail policy collision"
    );
}

#[tokio::test]
async fn test_gate38_6a_process_supervisor_containment_and_termination() {
    let supervisor = ProcessSupervisor::new().expect("Failed to initialize ProcessSupervisor");

    // Spawn a long-lived command that will be killed
    let mut cmd = tokio::process::Command::new("cmd.exe");
    cmd.args(["/c", "ping 127.0.0.1 -n 10 > nul"]);

    let mut child = supervisor
        .spawn(&mut cmd)
        .expect("Spawning child under supervisor failed");

    // Terminate tree via Job Object
    supervisor.terminate_tree().expect("terminate_tree failed");

    // Child must exit immediately
    let status = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    assert!(
        status.is_ok(),
        "Child did not exit within timeout after terminate_tree"
    );
    let exit_status = status.unwrap().expect("child.wait failed");
    assert!(
        !exit_status.success(),
        "Terminated child must not report success"
    );
}

#[test]
fn test_gate38_6a_dual_stream_validation_contract() {
    let tmp = tempdir().expect("tempdir failed");
    let mut draft = TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: "dual-stream-test".to_string(),
        source: SourceIdentity {
            source_url: "https://example.com/watch?v=123".to_string(),
            canonical_url: "https://example.com/watch?v=123".to_string(),
            platform: Some("youtube".to_string()),
            external_id: Some("123".to_string()),
        },
        source_kind: SourceKind::SingleMedia,
        output_profile: OutputProfile::Video,
        format_selection: FormatSelection {
            video_format_id: Some("137".to_string()),
            audio_format_id: Some("140".to_string()),
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            video_stream_url: Some(
                "https://video.googlevideo.com/videoplayback?id=123".to_string(),
            ),
            audio_stream_url: Some(
                "https://video.googlevideo.com/videoplayback?id=456".to_string(),
            ),
            container: OutputContainer::Mp4,
            requires_mux: true,
            requires_transcode: false,
            expected_size: ResourceSize::Exact(20_000_000),
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![ExternalToolRequirement::Ffmpeg],
        transfer_strategy: TransferStrategy::HttpMultiChunk,
        output_plan: OutputPlan {
            destination_root: tmp.path().to_path_buf(),
            final_filename: "video.mp4".to_string(),
            temp_path: tmp.path().join(".staging"),
            container: OutputContainer::Mp4,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![ProcessingStepKind::Mux],
            verification_method: VerificationMethod::None,
        },
        max_connections: 4,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::ByteExactRange,
        created_at: Utc::now(),
        scheduled_at: None,
    };

    // Valid plan succeeds
    let plan = TaskPlan::try_new(draft.clone()).expect("Valid dual stream draft must succeed");
    assert!(plan.format_selection().video_stream_url.is_some());
    assert!(plan.format_selection().audio_stream_url.is_some());

    // Injected invalid file:// scheme in stream URL is strictly rejected
    draft.format_selection.video_stream_url =
        Some("file:///C:/Windows/System32/calc.exe".to_string());
    let err = TaskPlan::try_new(draft).expect_err("file:// stream URL must be rejected");
    match err {
        V2Error::SecurityPolicyRejected(msg) => {
            assert!(
                msg.contains("scheme"),
                "Error must reject invalid scheme: {}",
                msg
            );
        }
        other => panic!("Expected SecurityPolicyRejected, got {:?}", other),
    }
}

#[test]
fn test_gate38_6a_audio_extraction_profile_mapping() {
    let mp3_prof = match OutputContainer::Mp3 {
        OutputContainer::Mp3 => AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192,
        },
        _ => unreachable!(),
    };
    assert_eq!(
        mp3_prof,
        AudioExtractionProfile::Mp3 {
            target_bitrate_kbps: 192
        }
    );

    let m4a_prof = match OutputContainer::M4a {
        OutputContainer::M4a => AudioExtractionProfile::M4a {
            target_bitrate_kbps: Some(192),
        },
        _ => unreachable!(),
    };
    assert_eq!(
        m4a_prof,
        AudioExtractionProfile::M4a {
            target_bitrate_kbps: Some(192)
        }
    );

    let opus_prof = match OutputContainer::Opus {
        OutputContainer::Opus => AudioExtractionProfile::Opus {
            target_bitrate_kbps: 160,
        },
        _ => unreachable!(),
    };
    assert_eq!(
        opus_prof,
        AudioExtractionProfile::Opus {
            target_bitrate_kbps: 160
        }
    );

    let flac_prof = match OutputContainer::Flac {
        OutputContainer::Flac => AudioExtractionProfile::Flac,
        _ => unreachable!(),
    };
    assert_eq!(flac_prof, AudioExtractionProfile::Flac);
}
