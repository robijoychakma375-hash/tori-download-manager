use std::path::PathBuf;

use chrono::Utc;
use tdm_core::resolver::models::{
    DownloadCapability, FilesizeType, MediaMetadata, ResolvedMediaFormat,
};
use tdm_core::v2::{
    checked_combine_sizes, parse_output_container_strict, validate_codec_token,
    AudioExtractionProfile, AudioSelectionIntent, CollisionPolicy, DownloadTaskPlanner,
    ExternalToolRequirement, FallbackPolicy, FormatSelectionMode, FormatSelectionPolicy,
    FormatSelectionRequest, FormatSelectionResult, FormatSourceKind, LiveStatus, MediaResourceKind,
    MetadataStalenessStatus, NormalizedFormatCatalog, OutputContainer,
    OutputContainerDecisionEngine, OutputProfile, PlanRevision, RawFormatInput, ResourceSize,
    ResumeCapability, RetryPolicy, SelectionOrigin, SourceIdentity, StreamPairingEngine, TaskPlan,
    ToolCapabilitiesSnapshot, TransferStrategy, VideoSelectionIntent, MAX_CATALOG_FORMATS,
};

fn base_source(id: &str) -> SourceIdentity {
    SourceIdentity {
        source_url: format!("https://www.youtube.com/watch?v={}", id),
        canonical_url: format!("https://www.youtube.com/watch?v={}", id),
        platform: Some("youtube".to_string()),
        external_id: Some(id.to_string()),
    }
}

fn video_raw(
    id: &str,
    height: u32,
    fps: f64,
    vcodec: &str,
    ext: &str,
    size: ResourceSize,
) -> RawFormatInput {
    RawFormatInput {
        format_id: id.to_string(),
        source_kind: FormatSourceKind::YtDlp,
        extractor: "youtube".to_string(),
        has_video: true,
        has_audio: false,
        width: Some((height * 16) / 9),
        height: Some(height),
        fps: Some(fps),
        vcodec: Some(vcodec.to_string()),
        acodec: None,
        pixel_format: None,
        dynamic_range: None,
        video_bitrate_kbps: Some(f64::from(height) * 3.0),
        audio_bitrate_kbps: None,
        total_bitrate_kbps: Some(f64::from(height) * 3.0),
        sample_rate_hz: None,
        channels: None,
        channel_layout: None,
        language: None,
        is_descriptive_commentary: false,
        is_default_audio: false,
        container: ext.to_string(),
        protocol: "https".to_string(),
        size,
        audio_group_id: None,
        available: true,
        unavailable_reason: None,
        drm_protected: false,
        auth_required: false,
        expired: false,
        resume_capability: Some(ResumeCapability::SegmentCheckpoint),
        tool_dependencies: vec![
            ExternalToolRequirement::YtDlp,
            ExternalToolRequirement::Ffmpeg,
        ],
        format_note: None,
    }
}

fn audio_raw(
    id: &str,
    acodec: &str,
    ext: &str,
    bitrate: f64,
    lang: Option<&str>,
    size: ResourceSize,
) -> RawFormatInput {
    RawFormatInput {
        format_id: id.to_string(),
        source_kind: FormatSourceKind::YtDlp,
        extractor: "youtube".to_string(),
        has_video: false,
        has_audio: true,
        width: None,
        height: None,
        fps: None,
        vcodec: None,
        acodec: Some(acodec.to_string()),
        pixel_format: None,
        dynamic_range: None,
        video_bitrate_kbps: None,
        audio_bitrate_kbps: Some(bitrate),
        total_bitrate_kbps: Some(bitrate),
        sample_rate_hz: Some(48000),
        channels: Some(2),
        channel_layout: Some("stereo".to_string()),
        language: lang.map(ToString::to_string),
        is_descriptive_commentary: false,
        is_default_audio: true,
        container: ext.to_string(),
        protocol: "https".to_string(),
        size,
        audio_group_id: None,
        available: true,
        unavailable_reason: None,
        drm_protected: false,
        auth_required: false,
        expired: false,
        resume_capability: Some(ResumeCapability::SegmentCheckpoint),
        tool_dependencies: vec![ExternalToolRequirement::YtDlp],
        format_note: None,
    }
}

fn sample_request(
    mode: FormatSelectionMode,
    policy: FormatSelectionPolicy,
) -> FormatSelectionRequest {
    FormatSelectionRequest {
        task_id: "task-gate38-3-001".to_string(),
        mode,
        policy,
        destination_root: PathBuf::from(r"F:\TORI\virtual_out"),
        staging_root: PathBuf::from(r"F:\TORI\virtual_stage"),
        preferred_filename: Some("Demo Clip.mp4".to_string()),
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: Some(1),
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    }
}

fn make_catalog(
    id: &str,
    kind: MediaResourceKind,
    live: LiveStatus,
    drm: bool,
    inputs: &[RawFormatInput],
    tools: &ToolCapabilitiesSnapshot,
) -> NormalizedFormatCatalog {
    NormalizedFormatCatalog::build(
        format!("youtube:{}", id),
        base_source(id),
        kind,
        live,
        Some("Demo Clip".to_string()),
        Some(240.0),
        Utc::now(),
        Some("2026.08.31".to_string()),
        drm,
        Vec::new(),
        inputs,
        tools,
    )
    .unwrap()
}

// ============================================================================
// 13.7 FALLBACK AND IMMUTABLE TASKPLAN (PLAN-01 .. PLAN-10)
// ============================================================================

#[test]
fn plan_01_to_plan_09_strict_approved_immutable_staleness_revision_serde() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let cat_720 = make_catalog(
        "vid01",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        false,
        &[
            video_raw(
                "136",
                720,
                30.0,
                "avc1.64001F",
                "mp4",
                ResourceSize::Exact(22_000_000),
            ),
            audio_raw(
                "140",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                ResourceSize::Exact(3_400_000),
            ),
        ],
        &tools,
    );

    // PLAN-01 & PLAN-03: Strict exact 1080p MUST NOT silently downgrade to 720p!
    let strict_req = sample_request(
        FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::PreferredResolution {
                height: 1080,
                exact: true,
            },
            explicit_audio_format_id: None,
            requested_container: Some(OutputContainer::Mp4),
            video_only: false,
            allow_transcode: false,
        },
        FormatSelectionPolicy::default(),
    );
    let strict_res = DownloadTaskPlanner::plan(&cat_720, &strict_req, &tools).unwrap();
    assert!(matches!(
        strict_res,
        FormatSelectionResult::SelectionUnavailable(_)
    ));

    // PLAN-02: ApprovedPreset permits authorized fallback <= 1080p -> selects 720p transparently
    let approved_req = sample_request(
        FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::PreferredResolution {
                height: 1080,
                exact: true,
            },
            explicit_audio_format_id: None,
            requested_container: Some(OutputContainer::Mp4),
            video_only: false,
            allow_transcode: false,
        },
        FormatSelectionPolicy::approved_preset_default(),
    );
    let approved_res = DownloadTaskPlanner::plan(&cat_720, &approved_req, &tools).unwrap();
    let plan = match approved_res {
        FormatSelectionResult::Selected(p) => p,
        other => panic!("expected Selected via ApprovedFallback, got {:?}", other),
    };
    assert_eq!(plan.selection_origin(), SelectionOrigin::ApprovedFallback);
    assert!(plan.explanation().used_approved_fallback);

    // PLAN-04 & PLAN-06: Immutable TaskPlan preserves exact source IDs (`136`, `140`) & rejects tampered JSON
    assert_eq!(
        plan.task_plan()
            .format_selection()
            .video_format_id
            .as_deref(),
        Some("136")
    );
    assert_eq!(
        plan.task_plan()
            .format_selection()
            .audio_format_id
            .as_deref(),
        Some("140")
    );
    assert_eq!(
        plan.task_plan().format_selection().container,
        OutputContainer::Mp4
    );

    let json = serde_json::to_string(plan.task_plan()).unwrap();
    let roundtrip: TaskPlan = serde_json::from_str(&json).unwrap();
    assert_eq!(&roundtrip, plan.task_plan()); // PLAN-09

    // Tampered TaskPlan JSON with CLI injection format_id MUST fail deserialization validation!
    let tampered = json.replace("\"136\"", "\"--exec=calc\"");
    assert!(serde_json::from_str::<TaskPlan>(&tampered).is_err());

    // PLAN-05: Invalid pair rejected (missing audio ID)
    let bad_pair_req = sample_request(
        FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::ExactFormat {
                source_format_id: "136".to_string(),
            },
            explicit_audio_format_id: Some("missing_999".to_string()),
            requested_container: Some(OutputContainer::Mp4),
            video_only: false,
            allow_transcode: false,
        },
        FormatSelectionPolicy::default(),
    );
    assert!(DownloadTaskPlanner::plan(&cat_720, &bad_pair_req, &tools).is_err());

    // PLAN-07: Stale metadata detection (StillAvailable -> CharacteristicsChanged -> FormatRemoved)
    let still_ok = DownloadTaskPlanner::evaluate_metadata_staleness(&plan, &cat_720, &tools);
    assert_eq!(still_ok.status, MetadataStalenessStatus::StillAvailable);
    assert!(!still_ok.reselection_required);

    let cat_changed = make_catalog(
        "vid01",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        false,
        &[
            video_raw(
                "136",
                480,
                30.0,
                "avc1.64001F",
                "mp4",
                ResourceSize::Exact(10_000_000),
            ),
            audio_raw(
                "140",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                ResourceSize::Exact(3_400_000),
            ),
        ],
        &tools,
    );
    let changed_rep = DownloadTaskPlanner::evaluate_metadata_staleness(&plan, &cat_changed, &tools);
    assert!(matches!(
        changed_rep.status,
        MetadataStalenessStatus::CharacteristicsChanged { .. }
    ));
    assert!(changed_rep.reselection_required);

    let cat_removed = make_catalog(
        "vid01",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        false,
        &[
            video_raw(
                "135",
                480,
                30.0,
                "avc1.64001F",
                "mp4",
                ResourceSize::Exact(10_000_000),
            ),
            audio_raw(
                "140",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                ResourceSize::Exact(3_400_000),
            ),
        ],
        &tools,
    );
    let removed_rep = DownloadTaskPlanner::evaluate_metadata_staleness(&plan, &cat_removed, &tools);
    assert!(matches!(
        removed_rep.status,
        MetadataStalenessStatus::FormatRemoved { .. }
    ));
    assert!(removed_rep.reselection_required);
    assert_eq!(
        plan.task_plan()
            .format_selection()
            .video_format_id
            .as_deref(),
        Some("136")
    );

    // PLAN-08: Safe plan revision leaves original plan untouched
    let orig_retries = plan.task_plan().retry_policy().max_retries;
    let revised = plan
        .revise_safely(PlanRevision {
            retry_policy: Some(RetryPolicy {
                max_retries: 8,
                ..Default::default()
            }),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(plan.task_plan().retry_policy().max_retries, orig_retries);
    assert_eq!(revised.task_plan().retry_policy().max_retries, 8);
    assert_eq!(
        revised.task_plan().format_selection(),
        plan.task_plan().format_selection()
    );

    // Full ValidatedSelectionPlan serialization roundtrip (PLAN-09)
    let full_json = serde_json::to_string(&*plan).unwrap();
    let full_back: tdm_core::v2::ValidatedSelectionPlan = serde_json::from_str(&full_json).unwrap();
    assert_eq!(full_back.task_plan(), plan.task_plan());
}

#[test]
fn plan_10_legacy_compatibility_playlist_mix_and_live_rules() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();

    // 1. Legacy v1.0.9 MediaMetadata -> NormalizedFormatCatalog bridge (`PLAN-10`)
    let legacy = MediaMetadata {
        source_url: "https://www.youtube.com/watch?v=legacy12345".to_string(),
        webpage_url: "https://www.youtube.com/watch?v=legacy12345".to_string(),
        site_name: "YouTube".to_string(),
        title: "Legacy Video".to_string(),
        media_id: "legacy12345".to_string(),
        duration_seconds: Some(150.0),
        thumbnail_url: None,
        extractor: "youtube".to_string(),
        formats: vec![
            ResolvedMediaFormat {
                format_id: "137".to_string(),
                format_note: Some("1080p".to_string()),
                width: Some(1920),
                height: Some(1080),
                resolution_label: "1080p".to_string(),
                fps: Some(30.0),
                vcodec: Some("avc1.640028".to_string()),
                acodec: None,
                container: "mp4".to_string(),
                protocol: "https".to_string(),
                bitrate_kbps: Some(3000.0),
                has_video: true,
                has_audio: false,
                filesize: Some(45_000_000),
                filesize_approx: None,
                filesize_type: FilesizeType::Exact,
                requires_merge: true,
                merge_audio_format_id: Some("140".to_string()),
                audio_channels: None,
                sample_rate: None,
                download_capability: DownloadCapability::ManagedExtractor,
                unavailable_reason: None,
                direct_stream_url: None,
                http_headers: None,
            },
            ResolvedMediaFormat {
                format_id: "140".to_string(),
                format_note: Some("medium".to_string()),
                width: None,
                height: None,
                resolution_label: "128k".to_string(),
                fps: None,
                vcodec: None,
                acodec: Some("mp4a.40.2".to_string()),
                container: "m4a".to_string(),
                protocol: "https".to_string(),
                bitrate_kbps: Some(128.0),
                has_video: false,
                has_audio: true,
                filesize: Some(3_000_000),
                filesize_approx: None,
                filesize_type: FilesizeType::Exact,
                requires_merge: false,
                merge_audio_format_id: None,
                audio_channels: Some(2),
                sample_rate: Some(44100),
                download_capability: DownloadCapability::ManagedExtractor,
                unavailable_reason: None,
                direct_stream_url: None,
                http_headers: None,
            },
        ],
        is_direct_media: false,
        is_cached: Some(false),
    };
    let bridged = DownloadTaskPlanner::catalog_from_legacy_metadata(&legacy, &tools).unwrap();
    assert_eq!(bridged.formats.len(), 2);

    // 2. Playlist item-by-item policy planning (Phase 10): heterogeneous items planned individually!
    let item1 = make_catalog(
        "pl_item_1",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        false,
        &[
            video_raw(
                "137",
                1080,
                30.0,
                "avc1",
                "mp4",
                ResourceSize::Exact(50_000_000),
            ),
            audio_raw(
                "140",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                ResourceSize::Exact(3_000_000),
            ),
        ],
        &tools,
    );
    let item2 = make_catalog(
        "pl_item_2",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        false,
        &[
            video_raw(
                "247",
                720,
                30.0,
                "vp9",
                "webm",
                ResourceSize::Exact(20_000_000),
            ),
            audio_raw(
                "251",
                "opus",
                "webm",
                160.0,
                Some("en"),
                ResourceSize::Exact(3_500_000),
            ),
        ],
        &tools,
    );
    let pl_req = sample_request(
        FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::BestQuality,
            explicit_audio_format_id: None,
            requested_container: None,
            video_only: false,
            allow_transcode: false,
        },
        FormatSelectionPolicy::default(),
    );
    let pl_plan =
        DownloadTaskPlanner::plan_playlist_items(&[item1.clone(), item2.clone()], &pl_req, &tools)
            .unwrap();
    assert_eq!(pl_plan.selected_count, 2);

    // Playlist MUST reject binding one fixed ExactFormat ID across all items!
    let bad_pl_req = sample_request(
        FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::ExactFormat {
                source_format_id: "137".to_string(),
            },
            explicit_audio_format_id: None,
            requested_container: None,
            video_only: false,
            allow_transcode: false,
        },
        FormatSelectionPolicy::default(),
    );
    assert!(
        DownloadTaskPlanner::plan_playlist_items(&[item1, item2], &bad_pl_req, &tools).is_err()
    );

    // 3. DynamicMixRadio blocked unless explicit current-video consent set (Phase 10)
    let mix_cat = make_catalog(
        "mix_vid_1",
        MediaResourceKind::DynamicMixRadio,
        LiveStatus::Vod,
        false,
        &[
            video_raw(
                "137",
                1080,
                30.0,
                "avc1",
                "mp4",
                ResourceSize::Exact(40_000_000),
            ),
            audio_raw(
                "140",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                ResourceSize::Exact(3_000_000),
            ),
        ],
        &tools,
    );
    let mix_blocked = DownloadTaskPlanner::plan(&mix_cat, &pl_req, &tools).unwrap();
    assert!(matches!(
        mix_blocked,
        FormatSelectionResult::Unsupported { .. }
    ));

    let mut mix_current_req = pl_req.clone();
    mix_current_req.allow_current_video_for_mix = true;
    let mix_ok = DownloadTaskPlanner::plan(&mix_cat, &mix_current_req, &tools).unwrap();
    assert!(matches!(mix_ok, FormatSelectionResult::Selected(_)));

    // 4. Live stream honesty: LiveNow NEVER claims ByteExactRange; Upcoming rejected!
    let mut live_v = video_raw("live_720", 720, 30.0, "avc1", "ts", ResourceSize::Unknown);
    live_v.source_kind = FormatSourceKind::LiveStream;
    live_v.has_audio = true;
    live_v.acodec = Some("mp4a.40.2".to_string());
    live_v.resume_capability = Some(ResumeCapability::NotSupported);
    let live_cat = make_catalog(
        "live_now_1",
        MediaResourceKind::LiveStream,
        LiveStatus::LiveNow,
        false,
        &[live_v],
        &tools,
    );
    let live_res = DownloadTaskPlanner::plan(&live_cat, &pl_req, &tools).unwrap();
    match live_res {
        FormatSelectionResult::Selected(p) => {
            assert_eq!(
                p.task_plan().transfer_strategy(),
                TransferStrategy::LiveCapture
            );
            assert_eq!(p.task_plan().output_profile(), OutputProfile::LiveCapture);
            assert_ne!(
                p.task_plan().resume_capability(),
                ResumeCapability::ByteExactRange
            );
        }
        other => panic!("expected LiveCapture plan, got {:?}", other),
    }

    let upcoming_cat = make_catalog(
        "upcoming_1",
        MediaResourceKind::LiveStream,
        LiveStatus::Upcoming,
        false,
        &[],
        &tools,
    );
    assert!(matches!(
        DownloadTaskPlanner::plan(&upcoming_cat, &pl_req, &tools).unwrap(),
        FormatSelectionResult::Unsupported { .. }
    ));
}

// ============================================================================
// 13.8 SECURITY TESTS (SEC3-01 .. SEC3-10)
// ============================================================================

#[test]
fn sec3_01_to_sec3_10_comprehensive_security_controls() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let good_cat = make_catalog(
        "sec_vid",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        false,
        &[
            video_raw(
                "137",
                1080,
                30.0,
                "avc1",
                "mp4",
                ResourceSize::Exact(40_000_000),
            ),
            audio_raw(
                "140",
                "mp4a.40.2",
                "m4a",
                128.0,
                Some("en"),
                ResourceSize::Exact(3_000_000),
            ),
        ],
        &tools,
    );

    // SEC3-01: Malicious format IDs rejected
    for bad_id in [
        "--exec=calc",
        "-f",
        "idx:0",
        "index:1",
        "row:2",
        "137;whoami",
        "137\ncalc",
        &"a".repeat(200),
    ] {
        let req = sample_request(
            FormatSelectionMode::Video {
                video_intent: VideoSelectionIntent::ExactFormat {
                    source_format_id: bad_id.to_string(),
                },
                explicit_audio_format_id: None,
                requested_container: Some(OutputContainer::Mp4),
                video_only: false,
                allow_transcode: false,
            },
            FormatSelectionPolicy::default(),
        );
        assert!(
            DownloadTaskPlanner::plan(&good_cat, &req, &tools).is_err(),
            "malicious format_id '{}' must be rejected",
            bad_id
        );
    }

    // SEC3-02: CLI argument injection & malicious titles never enter FFmpeg args
    let evil_title = "$(calc.exe) & rm -rf / ; --output \"C:\\pwn.mp4\"";
    let safe_name = OutputContainerDecisionEngine::build_safe_output_filename(
        None,
        Some(evil_title),
        &OutputContainer::Mp3,
    )
    .unwrap();
    assert!(safe_name.ends_with(".mp3"));
    assert!(!safe_name.contains('\\'));
    assert!(!safe_name.contains('/'));
    assert!(!safe_name.contains('"'));
    let mp3_plan = OutputContainerDecisionEngine::evaluate_audio_extraction(
        good_cat.find_by_source_id("140").unwrap(),
        &AudioExtractionProfile::mp3_default(),
        Some(120.0),
        true,
        &tools,
    )
    .unwrap();
    assert!(mp3_plan
        .processing_plan
        .ffmpeg_arg_template
        .contains(&"--".to_string()));
    assert!(!mp3_plan
        .processing_plan
        .ffmpeg_arg_template
        .iter()
        .any(|a| a.contains("calc")));

    // SEC3-03: Invalid codec & container rejected
    assert!(validate_codec_token("--codec=evil", "vcodec").is_err());
    assert!(validate_codec_token("avc1;rm", "vcodec").is_err());
    assert!(parse_output_container_strict("../../evil").is_err());
    assert!(parse_output_container_strict("-mp4").is_err());
    assert!(parse_output_container_strict("exe").is_err());

    // SEC3-04: Path traversal & reserved names rejected in planning
    for bad_name in [
        "../../evil.mp4",
        r"C:\Windows\evil.mp4",
        "CON.mp4",
        "foo:ads.mp4",
        "x\u{202E}4pm.exe",
    ] {
        let mut req = sample_request(
            FormatSelectionMode::AudioExtract {
                audio_intent: AudioSelectionIntent::BestAudio,
                profile: AudioExtractionProfile::mp3_default(),
                allow_transcode: true,
            },
            FormatSelectionPolicy::default(),
        );
        req.preferred_filename = Some(bad_name.to_string());
        assert!(
            DownloadTaskPlanner::plan(&good_cat, &req, &tools).is_err(),
            "path traversal / unsafe filename '{}' must fail",
            bad_name
        );
    }

    // SEC3-05: Cross-resource pairing rejected
    let other_cat = make_catalog(
        "other_vid",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        false,
        &[audio_raw(
            "140",
            "mp4a.40.2",
            "m4a",
            128.0,
            Some("en"),
            ResourceSize::Exact(3_000_000),
        )],
        &tools,
    );
    assert!(StreamPairingEngine::pair_explicit_entries(
        good_cat.find_by_source_id("137").unwrap(),
        Some(other_cat.find_by_source_id("140").unwrap()),
        Some(&OutputContainer::Mp4),
        false,
        &tools,
    )
    .is_err());

    // SEC3-06: Oversized metadata bounded cleanly
    let oversized: Vec<RawFormatInput> = (0..2_600u32)
        .map(|i| {
            video_raw(
                &format!("f{}", i),
                720,
                30.0,
                "avc1",
                "mp4",
                ResourceSize::Unknown,
            )
        })
        .collect();
    let bounded = make_catalog(
        "big",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        false,
        &oversized,
        &tools,
    );
    assert_eq!(bounded.formats.len(), MAX_CATALOG_FORMATS);
    assert!(bounded.stats.truncated_by_bound);

    // SEC3-07: Credential redaction in metadata & embedded URL creds rejected in TaskPlan
    let mut cred_cat = good_cat.clone();
    cred_cat.source.source_url =
        "https://alice:supersecret@example.com/watch?v=sec_vid".to_string();
    let cred_req = sample_request(
        FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::BestQuality,
            explicit_audio_format_id: None,
            requested_container: Some(OutputContainer::Mp4),
            video_only: false,
            allow_transcode: false,
        },
        FormatSelectionPolicy::default(),
    );
    assert!(DownloadTaskPlanner::plan(&cred_cat, &cred_req, &tools).is_err());

    let redacted_title = tdm_core::v2::sanitize_metadata_text(
        "Track https://cdn.example.com/v.mp4?token=SECRET123&sig=XYZ",
        256,
    );
    assert!(!redacted_title.contains("SECRET123"));
    assert!(!redacted_title.contains("XYZ"));

    // SEC3-08: Size arithmetic overflow rejected cleanly (never wraps!)
    assert!(checked_combine_sizes(
        ResourceSize::Exact(u64::MAX - 5),
        ResourceSize::Exact(100),
        true,
    )
    .is_err());

    // SEC3-09: Untrusted tool capability rejected for FFmpeg operations
    let untrusted = ToolCapabilitiesSnapshot::untrusted_ffmpeg();
    let untrusted_out = OutputContainerDecisionEngine::evaluate_video_output(
        good_cat.find_by_source_id("137").unwrap(),
        Some(good_cat.find_by_source_id("140").unwrap()),
        &OutputContainer::Mp4,
        true,
        &untrusted,
    )
    .unwrap();
    assert!(!untrusted_out.processing_plan.executable_with_current_tools);
    assert_eq!(
        untrusted_out.decision,
        tdm_core::v2::ProcessingDecisionKind::Unsupported
    );

    // SEC3-10: DRM classification strictly enforced across planner
    let drm_cat = make_catalog(
        "drm_vid",
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        true,
        &[video_raw(
            "137",
            1080,
            30.0,
            "avc1",
            "mp4",
            ResourceSize::Unknown,
        )],
        &tools,
    );
    let drm_res = DownloadTaskPlanner::plan(&drm_cat, &cred_req, &tools).unwrap();
    assert!(matches!(drm_res, FormatSelectionResult::Unsupported { .. }));
    assert_eq!(
        FallbackPolicy::StrictPrompt,
        FormatSelectionPolicy::default().fallback_policy
    );
}

#[test]
fn gate38_3_ytdlp_json_direct_file_and_audio_extract_end_to_end() {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();

    // 1. Rich yt-dlp JSON normalization (`asr`, `audio_channels`, `dynamic_range`, `language_preference`, commentary)
    let ytdlp_json = serde_json::json!({
        "id": "ytJson383",
        "title": "Rich Media Sample",
        "extractor": "youtube",
        "duration": 185.0,
        "formats": [
            {
                "format_id": "315",
                "vcodec": "vp9",
                "acodec": "none",
                "width": 3840,
                "height": 2160,
                "fps": 60.0,
                "ext": "webm",
                "protocol": "https",
                "vbr": 18000.0,
                "dynamic_range": "HDR10",
                "filesize": 420000000u64
            },
            {
                "format_id": "251-desc",
                "vcodec": "none",
                "acodec": "opus",
                "abr": 160.0,
                "asr": 48000,
                "audio_channels": 2,
                "language": "en",
                "format_note": "English descriptive commentary",
                "ext": "webm",
                "protocol": "https",
                "filesize": 3800000u64
            },
            {
                "format_id": "251-main",
                "vcodec": "none",
                "acodec": "opus",
                "abr": 160.0,
                "asr": 48000,
                "audio_channels": 2,
                "language": "en",
                "language_preference": 10,
                "ext": "webm",
                "protocol": "https",
                "filesize": 3700000u64
            }
        ]
    });
    let yt_cat = NormalizedFormatCatalog::from_ytdlp_json(
        &ytdlp_json,
        base_source("ytJson383"),
        MediaResourceKind::SingleVideo,
        LiveStatus::Vod,
        Some("2026.08.31".to_string()),
        &tools,
    )
    .unwrap();
    assert_eq!(yt_cat.formats.len(), 3);
    assert!(
        yt_cat
            .find_by_source_id("251-desc")
            .unwrap()
            .audio
            .as_ref()
            .unwrap()
            .is_descriptive_commentary
    );

    // 2. End-to-end AudioExtract TaskPlan (MP3 conversion plan + .mp3 extension + FLAC lossy warning)
    let mp3_req = sample_request(
        FormatSelectionMode::AudioExtract {
            audio_intent: AudioSelectionIntent::BestAudio,
            profile: AudioExtractionProfile::Mp3 {
                target_bitrate_kbps: 192,
            },
            allow_transcode: true,
        },
        FormatSelectionPolicy::default(),
    );
    let mp3_res = DownloadTaskPlanner::plan(&yt_cat, &mp3_req, &tools).unwrap();
    match mp3_res {
        FormatSelectionResult::Selected(p) => {
            assert_eq!(p.task_plan().output_profile(), OutputProfile::AudioExtract);
            assert_eq!(
                p.task_plan().format_selection().container,
                OutputContainer::Mp3
            );
            assert_eq!(p.task_plan().output_plan().final_filename, "Demo Clip.mp3");
            assert_eq!(
                p.task_plan().format_selection().audio_format_id.as_deref(),
                Some("251-main")
            );
            assert!(p.task_plan().format_selection().requires_transcode);
        }
        other => panic!("expected MP3 TaskPlan Selected, got {:?}", other),
    }

    let flac_req = sample_request(
        FormatSelectionMode::AudioExtract {
            audio_intent: AudioSelectionIntent::BestAudio,
            profile: AudioExtractionProfile::Flac,
            allow_transcode: true,
        },
        FormatSelectionPolicy::default(),
    );
    let flac_res = DownloadTaskPlanner::plan(&yt_cat, &flac_req, &tools).unwrap();
    match flac_res {
        FormatSelectionResult::Selected(p) => {
            let ext = p.audio_extraction().unwrap();
            assert!(ext.source_was_lossy);
            assert!(!ext.claims_lossless_source_quality);
            assert!(ext.lossy_to_lossless_warning.is_some());
            assert_eq!(p.task_plan().output_plan().final_filename, "Demo Clip.flac");
            assert_eq!(
                p.task_plan().format_selection().expected_size,
                ResourceSize::Unknown
            );
        }
        other => panic!("expected FLAC TaskPlan Selected, got {:?}", other),
    }

    // 3. End-to-end DirectFile TaskPlan (ByteExactRange -> HttpMultiChunk)
    let mut direct_raw = video_raw(
        "direct_iso",
        1080,
        30.0,
        "avc1",
        "mp4",
        ResourceSize::Exact(100_000_000),
    );
    direct_raw.source_kind = FormatSourceKind::DirectHttp;
    direct_raw.has_video = false;
    direct_raw.has_audio = false;
    direct_raw.vcodec = None;
    direct_raw.height = None;
    direct_raw.width = None;
    direct_raw.fps = None;
    direct_raw.container = "iso".to_string();
    direct_raw.resume_capability = Some(ResumeCapability::ByteExactRange);
    direct_raw.tool_dependencies = Vec::new();
    let direct_cat = make_catalog(
        "direct01",
        MediaResourceKind::DirectFile,
        LiveStatus::Vod,
        false,
        &[direct_raw],
        &tools,
    );
    let mut direct_req = sample_request(
        FormatSelectionMode::DirectFile,
        FormatSelectionPolicy::default(),
    );
    direct_req.preferred_filename = Some("ubuntu.iso".to_string());
    direct_req.max_connections = Some(8);
    let direct_res = DownloadTaskPlanner::plan(&direct_cat, &direct_req, &tools).unwrap();
    match direct_res {
        FormatSelectionResult::Selected(p) => {
            assert_eq!(
                p.task_plan().transfer_strategy(),
                TransferStrategy::HttpMultiChunk
            );
            assert_eq!(
                p.task_plan().resume_capability(),
                ResumeCapability::ByteExactRange
            );
            assert_eq!(p.task_plan().max_connections(), 8);
            assert_eq!(p.task_plan().output_plan().final_filename, "ubuntu.iso");
        }
        other => panic!("expected DirectFile Selected, got {:?}", other),
    }
}

#[tokio::test]
async fn gate38_3_trusted_coordinator_probe_handles_missing_tools_cleanly() {
    let coord = tdm_core::tools::activation::ToolUsageCoordinator::new();
    // Point bundled override to an empty nonexistent directory; verifies non-panic trust handling.
    coord.set_bundled_override_dir(Some(PathBuf::from(r"F:\TORI\nonexistent_tools_probe_dir")));
    let cancel = tokio_util::sync::CancellationToken::new();
    let snap = ToolCapabilitiesSnapshot::probe_from_trusted_coordinator(&coord, &cancel).await;
    // Any resolved tool from system fallback MUST be marked untrusted and NOT executable!
    if snap.ffmpeg_trust == tdm_core::v2::ToolTrustOrigin::SystemUntrusted {
        assert!(!snap.is_tool_trusted_and_available(ExternalToolRequirement::Ffmpeg));
    }
}
