//! Gate 38.1 — Domain Models (DOM-01..08), 14-Stage State Machine (STM-01..10),
//! and Progress Model Foundation (PRG-01..05) Test Suite.

use chrono::{Duration as ChronoDuration, Utc};
use std::path::PathBuf;
use tempfile::tempdir;

use tdm_core::v2::{
    is_edge_allowed, validate_transition, CollisionPolicy, DownloadTaskV2, ExternalToolRequirement,
    FailureCategory, FailureInfo, FallbackPolicy, FormatSelection, OutputContainer, OutputPlan,
    OutputProfile, PlanRevision, ProcessingStepKind, ProgressStreamGuard, ResourceSize,
    ResumeCapability, RetryPolicy, RunId, SizeAccuracy, SourceIdentity, SourceKind, StageStatus,
    TaskPlan, TaskPlanDraft, TaskProgressEventV2, TaskStage, TransferStrategy, TransitionGuards,
    TransitionRequest, UserIntent, V2Error, VerificationMethod, CURRENT_TASK_PLAN_VERSION,
    PROGRESS_EVENT_V2_VERSION,
};
use tdm_core::{DownloadJob, JobState, JobType, Priority};

fn sample_valid_draft(root: &std::path::Path) -> TaskPlanDraft {
    TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: "task-v2-001".to_string(),
        source: SourceIdentity {
            source_url: "https://cdn.example.com/videos/demo.mp4".to_string(),
            canonical_url: "https://cdn.example.com/videos/demo.mp4".to_string(),
            platform: Some("direct".to_string()),
            external_id: None,
        },
        source_kind: SourceKind::DirectHttp,
        output_profile: OutputProfile::DirectFile,
        format_selection: FormatSelection {
            video_format_id: None,
            audio_format_id: None,
            video_codec: None,
            audio_codec: None,
            video_stream_url: None,
            audio_stream_url: None,
            container: OutputContainer::Mp4,
            requires_mux: false,
            requires_transcode: false,
            expected_size: ResourceSize::Exact(10 * 1024 * 1024),
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![],
        transfer_strategy: TransferStrategy::HttpMultiChunk,
        output_plan: OutputPlan {
            destination_root: root.to_path_buf(),
            final_filename: "demo.mp4".to_string(),
            temp_path: root.join(".staging").join("task-v2-001"),
            container: OutputContainer::Mp4,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![ProcessingStepKind::AtomicPublish],
            verification_method: VerificationMethod::ContiguousChunks,
        },
        max_connections: 8,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::ByteExactRange,
        created_at: Utc::now(),
        scheduled_at: None,
    }
}

fn sample_media_mux_draft(root: &std::path::Path) -> TaskPlanDraft {
    TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: "task-v2-media-1080p".to_string(),
        source: SourceIdentity {
            source_url: "https://www.youtube.com/watch?v=jNQXAC9IVRw".to_string(),
            canonical_url: "https://www.youtube.com/watch?v=jNQXAC9IVRw".to_string(),
            platform: Some("youtube".to_string()),
            external_id: Some("jNQXAC9IVRw".to_string()),
        },
        source_kind: SourceKind::SingleMedia,
        output_profile: OutputProfile::Video,
        format_selection: FormatSelection {
            video_format_id: Some("137".to_string()),
            audio_format_id: Some("140".to_string()),
            video_codec: Some("avc1.640028".to_string()),
            audio_codec: Some("mp4a.40.2".to_string()),
            video_stream_url: None,
            audio_stream_url: None,
            container: OutputContainer::Mp4,
            requires_mux: true,
            requires_transcode: false,
            expected_size: ResourceSize::Estimated(25 * 1024 * 1024),
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![
            ExternalToolRequirement::YtDlp,
            ExternalToolRequirement::Ffmpeg,
            ExternalToolRequirement::Ffprobe,
        ],
        transfer_strategy: TransferStrategy::YtDlpManaged,
        output_plan: OutputPlan {
            destination_root: root.to_path_buf(),
            final_filename: "sample_1080p.mp4".to_string(),
            temp_path: root.join(".staging").join("task-v2-media-1080p"),
            container: OutputContainer::Mp4,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![
                ProcessingStepKind::Mux,
                ProcessingStepKind::FfprobeVerify,
                ProcessingStepKind::AtomicPublish,
            ],
            verification_method: VerificationMethod::FfprobeContainer,
        },
        max_connections: 1,
        retry_policy: RetryPolicy::default(),
        resume_capability: ResumeCapability::SegmentCheckpoint,
        created_at: Utc::now(),
        scheduled_at: None,
    }
}

// =========================================================================
// DOMAIN TESTS (DOM-01 .. DOM-08)
// =========================================================================

#[test]
fn dom_01_valid_task_creation() {
    let dir = tempdir().unwrap();
    let plan = TaskPlan::try_new(sample_valid_draft(dir.path())).expect("valid direct plan");
    let task = DownloadTaskV2::from_plan(plan, UserIntent::DirectFile).expect("valid task");
    assert_eq!(task.id.as_str(), "task-v2-001");
    assert_eq!(task.stage, TaskStage::Created);
    assert_eq!(task.run_id, RunId::INITIAL);
    assert_eq!(task.resume_capability, ResumeCapability::ByteExactRange);
    assert_eq!(task.compatibility_version, 2);

    let media_plan =
        TaskPlan::try_new(sample_media_mux_draft(dir.path())).expect("valid media mux plan");
    let media_task = DownloadTaskV2::from_plan(media_plan, UserIntent::VideoDownload).unwrap();
    assert_eq!(media_task.source_kind, SourceKind::SingleMedia);
    assert_eq!(
        media_task.resume_capability,
        ResumeCapability::SegmentCheckpoint
    );
}

#[test]
fn dom_02_invalid_task_rejection() {
    let dir = tempdir().unwrap();

    // 1. Unsupported scheme
    let mut bad_scheme = sample_valid_draft(dir.path());
    bad_scheme.source.source_url = "file:///C:/Windows/win.ini".to_string();
    assert!(matches!(
        TaskPlan::try_new(bad_scheme),
        Err(V2Error::SecurityPolicyRejected(_))
    ));

    // 2. Embedded credentials forbidden in persistent TaskPlan
    let mut embedded_creds = sample_valid_draft(dir.path());
    embedded_creds.source.source_url =
        "https://alice:supersecret@cdn.example.com/a.mp4".to_string();
    assert!(matches!(
        TaskPlan::try_new(embedded_creds),
        Err(V2Error::SecurityPolicyRejected(_))
    ));

    // 3. Unsupported direct source kind (DynamicMixRadio / Playlist / Unsupported)
    let mut bad_kind = sample_valid_draft(dir.path());
    bad_kind.source_kind = SourceKind::DynamicMixRadio;
    assert!(matches!(
        TaskPlan::try_new(bad_kind),
        Err(V2Error::UnsupportedResource(_))
    ));

    // 4. Invalid concurrency (> max or 0)
    let mut bad_conn = sample_valid_draft(dir.path());
    bad_conn.max_connections = 0;
    assert!(TaskPlan::try_new(bad_conn).is_err());

    let mut over_conn = sample_media_mux_draft(dir.path());
    over_conn.max_connections = 4; // YtDlpManaged allows max 1
    assert!(TaskPlan::try_new(over_conn).is_err());

    // 5. Missing required format IDs for YtDlpManaged
    let mut no_fmt = sample_media_mux_draft(dir.path());
    no_fmt.format_selection.video_format_id = None;
    no_fmt.format_selection.audio_format_id = None;
    assert!(TaskPlan::try_new(no_fmt).is_err());

    // 6. Synthetic UI index rejected as format_id
    let mut idx_fmt = sample_media_mux_draft(dir.path());
    idx_fmt.format_selection.video_format_id = Some("idx:0".to_string());
    assert!(TaskPlan::try_new(idx_fmt).is_err());

    // 7. Missing FFmpeg tool dependency when muxing required
    let mut missing_ffmpeg = sample_media_mux_draft(dir.path());
    missing_ffmpeg.required_tools = vec![
        ExternalToolRequirement::YtDlp,
        ExternalToolRequirement::Ffprobe,
    ];
    assert!(TaskPlan::try_new(missing_ffmpeg).is_err());

    // 8. Incompatible container/codec without transcode (H.264 into WebM)
    let mut bad_codec = sample_media_mux_draft(dir.path());
    bad_codec.format_selection.container = OutputContainer::Webm;
    bad_codec.output_plan.container = OutputContainer::Webm;
    bad_codec.format_selection.video_codec = Some("avc1.640028".to_string());
    assert!(TaskPlan::try_new(bad_codec).is_err());

    // 9. Dishonest resume strategy (claiming ByteExactRange for YtDlpManaged)
    let mut bad_resume = sample_media_mux_draft(dir.path());
    bad_resume.resume_capability = ResumeCapability::ByteExactRange;
    assert!(TaskPlan::try_new(bad_resume).is_err());
}

#[test]
fn dom_03_resource_type_representation() {
    assert!(SourceKind::DirectHttp.is_directly_downloadable());
    assert!(SourceKind::SingleMedia.is_directly_downloadable());
    assert!(SourceKind::Hls.is_directly_downloadable());
    assert!(SourceKind::Dash.is_directly_downloadable());
    assert!(SourceKind::LiveStream.is_directly_downloadable());
    assert!(SourceKind::Torrent.is_directly_downloadable());

    assert!(!SourceKind::Playlist.is_directly_downloadable());
    assert!(!SourceKind::DynamicMixRadio.is_directly_downloadable());
    assert!(!SourceKind::Unsupported.is_directly_downloadable());

    assert_eq!(
        SourceKind::DirectHttp.to_legacy_job_type(),
        Some(JobType::HttpFile)
    );
    assert_eq!(SourceKind::DynamicMixRadio.to_legacy_job_type(), None);
    assert_eq!(
        SourceKind::from_legacy_job_type(JobType::DashVod),
        SourceKind::Dash
    );
}

#[test]
fn dom_04_exact_estimated_unknown_size() {
    let exact = ResourceSize::Exact(4096);
    assert_eq!(exact.accuracy(), SizeAccuracy::Exact);
    assert_eq!(exact.bytes(), Some(4096));
    assert_eq!(exact.exact_bytes(), Some(4096));
    assert!(!exact.is_unknown());

    let est = ResourceSize::Estimated(1024);
    assert_eq!(est.accuracy(), SizeAccuracy::Estimated);
    assert_eq!(est.bytes(), Some(1024));
    assert_eq!(est.exact_bytes(), None);

    let unk = ResourceSize::Unknown;
    assert_eq!(unk.accuracy(), SizeAccuracy::Unknown);
    assert_eq!(unk.bytes(), None); // Never falsely 0
    assert_eq!(unk.exact_bytes(), None);
    assert!(unk.is_unknown());
}

#[test]
fn dom_05_resume_capability_mapping() {
    assert!(ResumeCapability::ByteExactRange.supports_byte_range());
    assert!(ResumeCapability::ByteExactRange.supports_pause_resume());

    assert!(!ResumeCapability::SegmentCheckpoint.supports_byte_range());
    assert!(ResumeCapability::SegmentCheckpoint.supports_pause_resume());

    assert!(!ResumeCapability::RestartOnly.supports_byte_range());
    assert!(!ResumeCapability::RestartOnly.supports_pause_resume());

    assert!(!ResumeCapability::NotSupported.supports_byte_range());
    assert!(!ResumeCapability::NotSupported.supports_pause_resume());

    assert_eq!(
        TransferStrategy::HttpMultiChunk.default_resume_capability(),
        ResumeCapability::ByteExactRange
    );
    assert_eq!(
        TransferStrategy::YtDlpManaged.default_resume_capability(),
        ResumeCapability::SegmentCheckpoint
    );
    assert_eq!(
        TransferStrategy::HlsSegmented.default_resume_capability(),
        ResumeCapability::SegmentCheckpoint
    );
    assert_eq!(
        TransferStrategy::LiveCapture.default_resume_capability(),
        ResumeCapability::RestartOnly
    );
}

#[test]
fn dom_06_invalid_destination_rejection() {
    let dir = tempdir().unwrap();

    // Path traversal in destination root
    let mut trav = sample_valid_draft(dir.path());
    trav.output_plan.destination_root = PathBuf::from(r"C:\Downloads\..\Windows");
    assert!(matches!(
        TaskPlan::try_new(trav),
        Err(V2Error::InvalidDestinationPath(_))
    ));

    // UNC destination root
    let mut unc = sample_valid_draft(dir.path());
    unc.output_plan.destination_root = PathBuf::from(r"\\attacker\share\out");
    assert!(matches!(
        TaskPlan::try_new(unc),
        Err(V2Error::InvalidDestinationPath(_))
    ));

    // Windows reserved device name in filename
    let mut reserved = sample_valid_draft(dir.path());
    reserved.output_plan.final_filename = "CON.mp4".to_string();
    assert!(matches!(
        TaskPlan::try_new(reserved),
        Err(V2Error::InvalidDestinationPath(_))
    ));

    // temp_path identical to final_path
    let mut same_temp = sample_valid_draft(dir.path());
    same_temp.output_plan.temp_path = dir.path().join("demo.mp4");
    assert!(TaskPlan::try_new(same_temp).is_err());
}

#[test]
fn dom_07_task_plan_immutability() {
    let dir = tempdir().unwrap();
    let original = TaskPlan::try_new(sample_valid_draft(dir.path())).unwrap();
    assert_eq!(original.max_connections(), 8);

    // Controlled revision creates a NEW validated plan without mutating original
    let revised = original
        .revise(PlanRevision {
            max_connections: Some(4),
            ..Default::default()
        })
        .expect("valid revision");
    assert_eq!(original.max_connections(), 8);
    assert_eq!(revised.max_connections(), 4);

    // Invalid revision rejected while original remains intact
    assert!(original
        .revise(PlanRevision {
            max_connections: Some(99),
            ..Default::default()
        })
        .is_err());
    assert_eq!(original.max_connections(), 8);

    // Tampered serialized JSON MUST fail validation on deserialize
    let mut json_val = serde_json::to_value(&original).unwrap();
    json_val["max_connections"] = serde_json::json!(200);
    let tampered = serde_json::from_value::<TaskPlan>(json_val);
    assert!(
        tampered.is_err(),
        "Deserializing a tampered TaskPlan must fail validation"
    );
}

#[test]
fn dom_08_serialization_compatibility() {
    let dir = tempdir().unwrap();
    let plan = TaskPlan::try_new(sample_media_mux_draft(dir.path())).unwrap();
    let task = DownloadTaskV2::from_plan(plan.clone(), UserIntent::VideoDownload).unwrap();

    let plan_json = serde_json::to_string(&plan).unwrap();
    let plan_back: TaskPlan = serde_json::from_str(&plan_json).unwrap();
    assert_eq!(plan, plan_back);

    let task_json = serde_json::to_string(&task).unwrap();
    let task_back: DownloadTaskV2 = serde_json::from_str(&task_json).unwrap();
    assert_eq!(task, task_back);
}

// =========================================================================
// STATE-MACHINE TESTS (STM-01 .. STM-10)
// =========================================================================

#[test]
fn stm_01_valid_transition_matrix() {
    let dir = tempdir().unwrap();
    let plan = TaskPlan::try_new(sample_media_mux_draft(dir.path())).unwrap();
    let mut task = DownloadTaskV2::from_plan(plan, UserIntent::VideoDownload).unwrap();

    let stages = [
        (TaskStage::Discovering, TransitionGuards::default()),
        (TaskStage::Ready, TransitionGuards::default()),
        (TaskStage::Queued, TransitionGuards::default()),
        (TaskStage::Resolving, TransitionGuards::default()),
        (TaskStage::Downloading, TransitionGuards::default()),
        (TaskStage::Processing, TransitionGuards::default()),
        (TaskStage::Verifying, TransitionGuards::default()),
        (TaskStage::Finalizing, TransitionGuards::default()),
        (
            TaskStage::Completed,
            TransitionGuards {
                verification_passed: true,
                output_published: true,
                ..Default::default()
            },
        ),
    ];

    for (next_stage, guards) in stages {
        let run = task.run_id;
        let receipt = task
            .transition_to(next_stage, run, guards, None)
            .unwrap_or_else(|e| panic!("Expected transition to {} to succeed: {}", next_stage, e));
        assert_eq!(receipt.to, next_stage);
        assert_eq!(task.stage, next_stage);
    }
}

#[test]
fn stm_02_invalid_transition_rejection() {
    // Verify illegal edges across all 14x14 combinations are rejected by validate_transition.
    let mut allowed_count = 0usize;
    let mut rejected_count = 0usize;
    for &from in &TaskStage::ALL {
        for &to in &TaskStage::ALL {
            if !is_edge_allowed(from, to) {
                let res = validate_transition(TransitionRequest {
                    from,
                    to,
                    active_run_id: RunId::INITIAL,
                    incoming_run_id: RunId::INITIAL,
                    guards: TransitionGuards {
                        resume_capability: Some(ResumeCapability::ByteExactRange),
                        verification_passed: true,
                        output_published: true,
                        explicit_user_action: true,
                        requires_processing: false,
                    },
                });
                assert!(
                    matches!(res, Err(V2Error::InvalidStateTransition { .. })),
                    "Illegal edge {} -> {} was unexpectedly accepted",
                    from,
                    to
                );
                rejected_count += 1;
            } else {
                allowed_count += 1;
            }
        }
    }
    assert!(allowed_count > 20 && rejected_count > 100);
}

#[test]
fn stm_03_terminal_state_invariants() {
    // COMPLETED has zero outbound edges even with all guards true
    for &to in &TaskStage::ALL {
        assert!(!is_edge_allowed(TaskStage::Completed, to));
    }

    // FAILED and CANCELED cannot auto-restart without explicit_user_action
    for terminal in [TaskStage::Failed, TaskStage::Canceled] {
        let auto_restart = validate_transition(TransitionRequest {
            from: terminal,
            to: TaskStage::Queued,
            active_run_id: RunId::INITIAL,
            incoming_run_id: RunId::INITIAL,
            guards: TransitionGuards {
                explicit_user_action: false,
                ..Default::default()
            },
        });
        assert!(auto_restart.is_err());

        let manual_restart = validate_transition(TransitionRequest {
            from: terminal,
            to: TaskStage::Queued,
            active_run_id: RunId::INITIAL,
            incoming_run_id: RunId::INITIAL,
            guards: TransitionGuards {
                explicit_user_action: true,
                ..Default::default()
            },
        })
        .expect("explicit user retry/restart allowed");
        assert!(manual_restart.incremented_run);
        assert_eq!(manual_restart.run_id.value(), 2);
    }
}

#[test]
fn stm_04_pause_resume_correctness() {
    // Non-resumable active download cannot enter PAUSED
    let bad_pause = validate_transition(TransitionRequest {
        from: TaskStage::Downloading,
        to: TaskStage::Paused,
        active_run_id: RunId::INITIAL,
        incoming_run_id: RunId::INITIAL,
        guards: TransitionGuards {
            resume_capability: Some(ResumeCapability::RestartOnly),
            ..Default::default()
        },
    });
    assert!(bad_pause.is_err());

    // Resumable task pauses and resumes with incremented RunId
    let paused = validate_transition(TransitionRequest {
        from: TaskStage::Downloading,
        to: TaskStage::Paused,
        active_run_id: RunId::INITIAL,
        incoming_run_id: RunId::INITIAL,
        guards: TransitionGuards {
            resume_capability: Some(ResumeCapability::ByteExactRange),
            ..Default::default()
        },
    })
    .unwrap();
    assert_eq!(paused.to, TaskStage::Paused);

    let resumed = validate_transition(TransitionRequest {
        from: TaskStage::Paused,
        to: TaskStage::Downloading,
        active_run_id: paused.run_id,
        incoming_run_id: paused.run_id,
        guards: TransitionGuards {
            resume_capability: Some(ResumeCapability::ByteExactRange),
            ..Default::default()
        },
    })
    .unwrap();
    assert!(resumed.incremented_run);
    assert_eq!(resumed.run_id.value(), 2);
}

#[test]
fn stm_05_cancellation_safety() {
    for &stage in &TaskStage::ALL {
        if stage.is_cancelable() && stage != TaskStage::Finalizing {
            assert!(
                is_edge_allowed(stage, TaskStage::Canceled),
                "Cancelable stage {} should allow -> CANCELED",
                stage
            );
        }
    }
    // Completed cannot be canceled
    assert!(!is_edge_allowed(TaskStage::Completed, TaskStage::Canceled));
}

#[test]
fn stm_06_retry_behavior() {
    let dir = tempdir().unwrap();
    let plan = TaskPlan::try_new(sample_valid_draft(dir.path())).unwrap();
    let mut task = DownloadTaskV2::from_plan(plan, UserIntent::DirectFile).unwrap();

    let run = task.run_id;
    task.transition_to(TaskStage::Queued, run, TransitionGuards::default(), None)
        .unwrap();
    task.transition_to(TaskStage::Resolving, run, TransitionGuards::default(), None)
        .unwrap();
    task.transition_to(
        TaskStage::Downloading,
        run,
        TransitionGuards::default(),
        None,
    )
    .unwrap();

    let rate_limit_err = FailureInfo::new(
        FailureCategory::ServerRateLimiting,
        "HTTP 429 rate limited",
        Some(TaskStage::Downloading),
    );
    task.transition_to(
        TaskStage::RetryWait,
        run,
        TransitionGuards::default(),
        Some(rate_limit_err),
    )
    .unwrap();
    assert_eq!(task.retry_count, 1);

    task.transition_to(TaskStage::Resolving, run, TransitionGuards::default(), None)
        .unwrap();
    task.transition_to(
        TaskStage::Downloading,
        run,
        TransitionGuards::default(),
        None,
    )
    .unwrap();
}

#[test]
fn stm_07_stale_run_rejection() {
    let dir = tempdir().unwrap();
    let plan = TaskPlan::try_new(sample_valid_draft(dir.path())).unwrap();
    let mut task = DownloadTaskV2::from_plan(plan, UserIntent::DirectFile).unwrap();

    // Advance to Downloading -> Paused -> Resolving (RunId advances from 1 to 2)
    task.transition_to(
        TaskStage::Queued,
        RunId::INITIAL,
        TransitionGuards::default(),
        None,
    )
    .unwrap();
    task.transition_to(
        TaskStage::Resolving,
        RunId::INITIAL,
        TransitionGuards::default(),
        None,
    )
    .unwrap();
    task.transition_to(
        TaskStage::Downloading,
        RunId::INITIAL,
        TransitionGuards::default(),
        None,
    )
    .unwrap();
    task.transition_to(
        TaskStage::Paused,
        RunId::INITIAL,
        TransitionGuards::default(),
        None,
    )
    .unwrap();
    task.transition_to(
        TaskStage::Resolving,
        RunId::INITIAL,
        TransitionGuards::default(),
        None,
    )
    .unwrap();
    assert_eq!(task.run_id.value(), 2);

    // Late async failure event from run-1 MUST be rejected!
    let stale_err = task.transition_to(
        TaskStage::Failed,
        RunId::INITIAL,
        TransitionGuards::default(),
        Some(FailureInfo::new(
            FailureCategory::NetworkTimeout,
            "stale socket closed",
            Some(TaskStage::Downloading),
        )),
    );
    assert!(matches!(
        stale_err,
        Err(V2Error::StaleRunRejected {
            incoming: 1,
            active: 2
        })
    ));
    assert_eq!(task.stage, TaskStage::Resolving);
}

#[test]
fn stm_08_legacy_state_projection() {
    // All 14 V2 stages project deterministically into v1.0.9 JobState for Companion v1.0.11
    assert_eq!(
        TaskStage::Created.to_legacy_job_state(false),
        JobState::Queued
    );
    assert_eq!(
        TaskStage::Queued.to_legacy_job_state(true),
        JobState::Scheduled
    );
    assert_eq!(
        TaskStage::Resolving.to_legacy_job_state(false),
        JobState::Probing
    );
    assert_eq!(
        TaskStage::Downloading.to_legacy_job_state(false),
        JobState::Downloading
    );
    assert_eq!(
        TaskStage::RetryWait.to_legacy_job_state(false),
        JobState::Downloading
    );
    assert_eq!(
        TaskStage::Processing.to_legacy_job_state(false),
        JobState::Verifying
    );
    assert_eq!(
        TaskStage::Verifying.to_legacy_job_state(false),
        JobState::Verifying
    );
    assert_eq!(
        TaskStage::Finalizing.to_legacy_job_state(false),
        JobState::Verifying
    );
    assert_eq!(
        TaskStage::Paused.to_legacy_job_state(false),
        JobState::Paused
    );
    assert_eq!(
        TaskStage::Completed.to_legacy_job_state(false),
        JobState::Completed
    );
    assert_eq!(
        TaskStage::Failed.to_legacy_job_state(false),
        JobState::Failed
    );
    assert_eq!(
        TaskStage::Canceled.to_legacy_job_state(false),
        JobState::Cancelled
    );

    // Historical failed legacy row MUST NOT be reclassified as resumable
    let legacy_failed = DownloadJob {
        id: "legacy-fail-1".to_string(),
        url: "https://example.com/archive.zip".to_string(),
        resolved_url: None,
        filename: "archive.zip".to_string(),
        target_path: r"C:\Temp\archive.zip".to_string(),
        temp_path: r"C:\Temp\archive.zip.tdm-part".to_string(),
        total_bytes: Some(1_000_000),
        downloaded_bytes: 500_000,
        state: JobState::Failed,
        job_type: JobType::HttpFile,
        priority: Priority::Normal,
        etag: None,
        last_modified: None,
        is_resumable: true,
        chunk_count: 4,
        error_message: Some("HTTP 403".to_string()),
        created_at: Utc::now() - ChronoDuration::hours(2),
        updated_at: Utc::now() - ChronoDuration::hours(1),
        thumbnail_url: None,
        referer: None,
        user_agent: None,
        scheduled_at: None,
    };
    let projected = DownloadTaskV2::from_legacy_job(&legacy_failed).unwrap();
    assert_eq!(projected.stage, TaskStage::Failed);
    assert_eq!(projected.resume_capability, ResumeCapability::RestartOnly);
    assert!(projected.plan.is_none());
}

#[test]
fn stm_09_no_premature_completed() {
    // Missing verification_passed or output_published -> PrematureCompletion error
    let no_verify = validate_transition(TransitionRequest {
        from: TaskStage::Finalizing,
        to: TaskStage::Completed,
        active_run_id: RunId::INITIAL,
        incoming_run_id: RunId::INITIAL,
        guards: TransitionGuards {
            verification_passed: false,
            output_published: true,
            ..Default::default()
        },
    });
    assert!(matches!(no_verify, Err(V2Error::PrematureCompletion(_))));

    let no_publish = validate_transition(TransitionRequest {
        from: TaskStage::Finalizing,
        to: TaskStage::Completed,
        active_run_id: RunId::INITIAL,
        incoming_run_id: RunId::INITIAL,
        guards: TransitionGuards {
            verification_passed: true,
            output_published: false,
            ..Default::default()
        },
    });
    assert!(matches!(no_publish, Err(V2Error::PrematureCompletion(_))));

    // Skipping PROCESSING when required is blocked
    let skip_proc = validate_transition(TransitionRequest {
        from: TaskStage::Downloading,
        to: TaskStage::Verifying,
        active_run_id: RunId::INITIAL,
        incoming_run_id: RunId::INITIAL,
        guards: TransitionGuards {
            requires_processing: true,
            ..Default::default()
        },
    });
    assert!(skip_proc.is_err());
}

#[test]
fn stm_10_crash_recovery_state_mapping() {
    assert_eq!(
        TaskStage::Downloading.reconcile_after_crash(),
        TaskStage::Paused
    );
    assert_eq!(
        TaskStage::Resolving.reconcile_after_crash(),
        TaskStage::Paused
    );
    assert_eq!(
        TaskStage::RetryWait.reconcile_after_crash(),
        TaskStage::Paused
    );

    // Interrupted post-transfer stages NEVER reconcile to COMPLETED
    assert_eq!(
        TaskStage::Processing.reconcile_after_crash(),
        TaskStage::Failed
    );
    assert_eq!(
        TaskStage::Verifying.reconcile_after_crash(),
        TaskStage::Failed
    );
    assert_eq!(
        TaskStage::Finalizing.reconcile_after_crash(),
        TaskStage::Failed
    );
    assert_eq!(
        TaskStage::Completed.reconcile_after_crash(),
        TaskStage::Completed
    );
}

// =========================================================================
// PROGRESS-MODEL TESTS (PRG-01 .. PRG-05)
// =========================================================================

fn make_progress_event(
    seq: u64,
    run_id: RunId,
    stage: TaskStage,
    downloaded: u64,
    total: Option<u64>,
    bps: u64,
    ts: u64,
) -> TaskProgressEventV2 {
    TaskProgressEventV2 {
        event_version: PROGRESS_EVENT_V2_VERSION,
        task_id: "task-p-1".to_string(),
        run_id,
        seq,
        stage,
        stage_status: StageStatus::Active,
        stage_label: stage.default_label().to_string(),
        timestamp_ms: ts,
        downloaded_bytes: downloaded,
        total_bytes: total,
        instantaneous_bps: bps,
        smoothed_bps: bps,
        eta_seconds: TaskProgressEventV2::compute_safe_eta(downloaded, total, bps),
        completed_units: Some(1),
        total_units: Some(4),
        retry_count: 0,
        max_retries: 5,
        processing_percent: None,
        overall_percent: TaskProgressEventV2::compute_safe_overall_percent(
            stage, downloaded, total,
        ),
        error: None,
    }
}

#[test]
fn prg_01_monotonic_event_sequence() {
    let mut guard = ProgressStreamGuard::new("task-p-1", RunId::INITIAL);
    let e1 = make_progress_event(
        1,
        RunId::INITIAL,
        TaskStage::Downloading,
        1024,
        Some(10_240),
        2048,
        1000,
    );
    let e2 = make_progress_event(
        2,
        RunId::INITIAL,
        TaskStage::Downloading,
        4096,
        Some(10_240),
        2048,
        1500,
    );
    guard.accept(&e1).unwrap();
    guard.accept(&e2).unwrap();
    assert_eq!(guard.last_seq(), 2);

    // Duplicate seq rejected
    assert!(guard.accept(&e2).is_err());
    // Backward seq rejected
    let dup = make_progress_event(
        1,
        RunId::INITIAL,
        TaskStage::Downloading,
        5000,
        Some(10_240),
        2048,
        2000,
    );
    assert!(guard.accept(&dup).is_err());
    // Backward timestamp rejected
    let back_ts = make_progress_event(
        3,
        RunId::INITIAL,
        TaskStage::Downloading,
        6000,
        Some(10_240),
        2048,
        1200,
    );
    assert!(guard.accept(&back_ts).is_err());
}

#[test]
fn prg_02_unknown_total_represented_correctly() {
    let ev = make_progress_event(
        1,
        RunId::INITIAL,
        TaskStage::Downloading,
        65_536,
        None,
        32_768,
        1000,
    );
    assert_eq!(ev.total_bytes, None);
    assert_eq!(ev.overall_percent, None);
    assert_eq!(ev.eta_seconds, None);
    ev.validate().expect("unknown total event valid");

    // Encoding unknown total as 0 with downloaded > 0 MUST fail validation
    let mut bad_zero = ev.clone();
    bad_zero.total_bytes = Some(0);
    assert!(bad_zero.validate().is_err());

    // Fabricating 0.0% for unknown total MUST fail validation
    let mut bad_pct = ev;
    bad_pct.overall_percent = Some(0.0);
    assert!(bad_pct.validate().is_err());
}

#[test]
fn prg_03_safe_eta_absence() {
    assert_eq!(
        TaskProgressEventV2::compute_safe_eta(1000, None, 50_000),
        None
    );
    assert_eq!(
        TaskProgressEventV2::compute_safe_eta(1000, Some(10_000), 500),
        None // below MIN_ETA_THROUGHPUT_BPS
    );
    assert_eq!(
        TaskProgressEventV2::compute_safe_eta(10_000, Some(10_000), 50_000),
        None
    );
    assert_eq!(
        TaskProgressEventV2::compute_safe_eta(2048, Some(10_240), 2048),
        Some(4)
    );
    // Saturating math on huge values never panics
    assert_eq!(
        TaskProgressEventV2::compute_safe_eta(u64::MAX, Some(100), 2048),
        None
    );
}

#[test]
fn prg_04_stale_attempt_rejection() {
    let mut guard = ProgressStreamGuard::new("task-p-1", RunId::INITIAL);
    let e1 = make_progress_event(
        1,
        RunId::INITIAL,
        TaskStage::Downloading,
        1000,
        Some(5000),
        2048,
        1000,
    );
    guard.accept(&e1).unwrap();

    guard.advance_run(RunId::INITIAL.next()).unwrap();
    assert_eq!(guard.active_run_id().value(), 2);

    let stale = make_progress_event(
        2,
        RunId::INITIAL,
        TaskStage::Downloading,
        2000,
        Some(5000),
        2048,
        2000,
    );
    assert!(matches!(
        guard.accept(&stale),
        Err(V2Error::StaleRunRejected {
            incoming: 1,
            active: 2
        })
    ));

    let fresh = make_progress_event(
        2,
        RunId::new(2).unwrap(),
        TaskStage::Downloading,
        2000,
        Some(5000),
        2048,
        2000,
    );
    guard.accept(&fresh).unwrap();
}

#[test]
fn prg_05_no_premature_100_percent() {
    // Even when downloaded == total, non-completed stages cap at 99.9%
    for stage in [
        TaskStage::Downloading,
        TaskStage::Processing,
        TaskStage::Verifying,
        TaskStage::Finalizing,
    ] {
        let pct = TaskProgressEventV2::compute_safe_overall_percent(stage, 10_000, Some(10_000));
        assert!(pct.unwrap() < 100.0);

        let mut forged =
            make_progress_event(1, RunId::INITIAL, stage, 10_000, Some(10_000), 2048, 1000);
        forged.overall_percent = Some(100.0);
        assert!(matches!(
            forged.validate(),
            Err(V2Error::PrematureCompletion(_))
        ));
    }

    // Only Completed reports 100.0%
    let done = make_progress_event(
        2,
        RunId::INITIAL,
        TaskStage::Completed,
        10_000,
        Some(10_000),
        0,
        2000,
    );
    assert_eq!(done.overall_percent, Some(100.0));
    done.validate().expect("completed 100% valid");
}
