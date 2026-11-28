//! Gate 38.2 — Input Controller & YouTube Source Classification Test Suite
//! Covers INP-01..INP-08 and YT-01..YT-10 strictly locally without external network traffic.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio_util::sync::CancellationToken;

use tdm_core::v2::discovery::{BoxFuture, ExtractorBackend};
use tdm_core::v2::{
    CollisionPolicy, DiscoveryError, DiscoveryOptions, DiscoveryStatus, DownloadInputController,
    DownloadTaskV2, DuplicateCheckContext, DuplicateMatchKind, ExternalToolRequirement,
    FallbackPolicy, FormatSelection, InputAmbiguity, InputValidationError,
    MediaDiscoveryCoordinator, MediaResourceKind, OutputContainer, OutputPlan, OutputProfile,
    ProcessingStepKind, RecommendedInputAction, ResourceSize, RetryPolicy, SourceIdentity,
    SourceKind, TaskPlan, TaskPlanDraft, TransferStrategy, UrlSecurityPolicy, UserIntent,
    VerificationMethod, YoutubeListKind, CURRENT_TASK_PLAN_VERSION,
};

#[allow(clippy::too_many_arguments)]
fn build_sample_task(
    task_id: &str,
    canonical_url: &str,
    platform: Option<&str>,
    external_id: Option<&str>,
    source_kind: SourceKind,
    intent: UserIntent,
    container: OutputContainer,
    scheduled_at: Option<chrono::DateTime<Utc>>,
) -> DownloadTaskV2 {
    let dir = std::env::temp_dir().join("tori_g38_2_dup_tests");
    let _ = std::fs::create_dir_all(&dir);
    let profile = match intent {
        UserIntent::AudioExtraction => OutputProfile::AudioExtract,
        UserIntent::DirectFile => OutputProfile::DirectFile,
        _ => OutputProfile::Video,
    };
    let strategy = match source_kind {
        SourceKind::DirectHttp => TransferStrategy::HttpMultiChunk,
        SourceKind::LiveStream => TransferStrategy::LiveCapture,
        _ => TransferStrategy::YtDlpManaged,
    };
    let effective_kind = if source_kind == SourceKind::Playlist {
        SourceKind::SingleMedia
    } else {
        source_kind
    };
    let plan = TaskPlan::try_new(TaskPlanDraft {
        plan_version: CURRENT_TASK_PLAN_VERSION,
        task_id: task_id.to_string(),
        source: SourceIdentity {
            source_url: canonical_url.to_string(),
            canonical_url: canonical_url.to_string(),
            platform: platform.map(ToString::to_string),
            external_id: external_id.map(ToString::to_string),
        },
        source_kind: effective_kind,
        output_profile: profile,
        format_selection: FormatSelection {
            video_format_id: if intent == UserIntent::AudioExtraction {
                None
            } else {
                Some("137".to_string())
            },
            audio_format_id: Some("140".to_string()),
            video_codec: None,
            audio_codec: None,
            video_stream_url: None,
            audio_stream_url: None,
            container: container.clone(),
            requires_mux: false,
            requires_transcode: false,
            expected_size: ResourceSize::Unknown,
            fallback_policy: FallbackPolicy::StrictPrompt,
        },
        required_tools: vec![ExternalToolRequirement::YtDlp],
        transfer_strategy: strategy,
        output_plan: OutputPlan {
            destination_root: dir.clone(),
            final_filename: format!("sample.{}", container.extension()),
            temp_path: dir.join(".staging").join(task_id),
            container,
            collision_policy: CollisionPolicy::AutoRename,
            processing_steps: vec![ProcessingStepKind::AtomicPublish],
            verification_method: VerificationMethod::SizeOnly,
        },
        max_connections: 1,
        retry_policy: RetryPolicy::default(),
        resume_capability: strategy.default_resume_capability(),
        created_at: Utc::now(),
        scheduled_at,
    })
    .unwrap();
    let mut task = DownloadTaskV2::from_plan(plan, intent).unwrap();
    task.source_kind = source_kind;
    task
}

// ============================================================================
// INP-01 .. INP-08
// ============================================================================

#[test]
fn inp_01_valid_https_url() {
    let res = DownloadInputController::validate_and_classify(
        "  https://cdn.example.org/releases/archive-v2.tar.gz?mirror=1  ",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::DirectHttp);
    assert_eq!(
        res.recommended_action,
        RecommendedInputAction::DownloadDirectly
    );
    assert!(res.is_direct_extension_hint);
    assert!(res.has_stable_identity);
    assert_eq!(res.ambiguity, InputAmbiguity::None);
    assert_eq!(
        res.source_url,
        "https://cdn.example.org/releases/archive-v2.tar.gz?mirror=1"
    );
}

#[test]
fn inp_02_invalid_and_unsupported_schemes() {
    let bad_schemes = [
        "javascript:alert(1)",
        "file:///C:/Windows/System32/cmd.exe",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
        "ftp://files.example.org/test.bin",
        "customapp://launch?arg=1",
    ];
    for raw in bad_schemes {
        let err =
            DownloadInputController::validate_and_classify(raw, UrlSecurityPolicy::Production)
                .unwrap_err();
        assert!(
            matches!(err, InputValidationError::UnsupportedProtocol { .. }),
            "Expected UnsupportedProtocol for '{}', got {:?}",
            raw,
            err
        );
    }

    // CLI argument injection & control characters & embedded credentials
    assert!(matches!(
        DownloadInputController::validate_and_classify(
            "--exec=calc.exe",
            UrlSecurityPolicy::Production
        ),
        Err(InputValidationError::ArgumentOrShellInjection(_))
    ));
    assert!(matches!(
        DownloadInputController::validate_and_classify(
            "https://example.org/a\r\n--flag",
            UrlSecurityPolicy::Production
        ),
        Err(InputValidationError::ArgumentOrShellInjection(_))
    ));
    assert!(matches!(
        DownloadInputController::validate_and_classify(
            "https://alice:supersecret@example.org/file.mp4",
            UrlSecurityPolicy::Production
        ),
        Err(InputValidationError::EmbeddedCredentialsNotAllowed)
    ));
    assert!(matches!(
        DownloadInputController::validate_and_classify("   ", UrlSecurityPolicy::Production),
        Err(InputValidationError::EmptyInput)
    ));
}

#[test]
fn inp_03_unicode_and_percent_encoded_url_handling() {
    let raw = "https://cdn.example.org/media/%E6%97%A5%E6%9C%AC%E8%AA%9E/clip_caf%C3%A9.mp4?lang=jp&title=%E6%B5%8B%E8%AF%95";
    let res =
        DownloadInputController::validate_and_classify(raw, UrlSecurityPolicy::Production).unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::DirectHttp);
    assert!(res.is_direct_extension_hint);
    assert!(res
        .preserved_query_params
        .iter()
        .any(|(k, v)| k == "lang" && v == "jp"));
    assert!(res
        .preserved_query_params
        .iter()
        .any(|(k, v)| k == "title" && v == "测试"));

    // Raw Unicode path (non-ASCII UTF-8) normalizes without crashing or dropping semantics
    let raw_utf8 = "https://example.org/downloads/ভিডিও-ফাইল.mp4";
    let res_utf8 =
        DownloadInputController::validate_and_classify(raw_utf8, UrlSecurityPolicy::Production)
            .unwrap();
    assert_eq!(res_utf8.preliminary_kind, SourceKind::DirectHttp);
    assert!(res_utf8
        .canonical_url
        .starts_with("https://example.org/downloads/"));
}

#[test]
fn inp_04_stable_resource_identity() {
    let a = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42s&feature=share",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    let b = DownloadInputController::validate_and_classify(
        "https://youtu.be/dQw4w9WgXcQ?si=trackingtoken",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    let c = DownloadInputController::validate_and_classify(
        "https://m.youtube.com/shorts/dQw4w9WgXcQ",
        UrlSecurityPolicy::Production,
    )
    .unwrap();

    assert_eq!(a.identity.platform.as_deref(), Some("youtube"));
    assert_eq!(a.identity.external_id.as_deref(), Some("dQw4w9WgXcQ"));
    assert_eq!(a.stable_resource_key(), b.stable_resource_key());
    assert_eq!(b.stable_resource_key(), c.stable_resource_key());
    assert_eq!(
        a.canonical_url,
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
    );
}

#[test]
fn inp_05_same_resource_different_output_intent_not_conflated() {
    let input = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        UrlSecurityPolicy::Production,
    )
    .unwrap();

    let existing_video_mp4 = build_sample_task(
        "task-video-mp4",
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        Some("youtube"),
        Some("dQw4w9WgXcQ"),
        SourceKind::SingleMedia,
        UserIntent::VideoDownload,
        OutputContainer::Mp4,
        None,
    );

    // 1. Audio extraction of the SAME video must NOT be flagged as duplicate
    let audio_check = DownloadInputController::check_duplicate(
        &input,
        std::slice::from_ref(&existing_video_mp4),
        &DuplicateCheckContext {
            intent: Some(UserIntent::AudioExtraction),
            output_container: Some(OutputContainer::Mp3),
            ..Default::default()
        },
    );
    assert!(!audio_check.is_duplicate);
    assert_eq!(
        audio_check.kind,
        DuplicateMatchKind::NoConflictDifferentIntent
    );

    // 2. Same video in MKV container vs existing MP4 must NOT be flagged as duplicate
    let mkv_check = DownloadInputController::check_duplicate(
        &input,
        std::slice::from_ref(&existing_video_mp4),
        &DuplicateCheckContext {
            intent: Some(UserIntent::VideoDownload),
            output_container: Some(OutputContainer::Mkv),
            ..Default::default()
        },
    );
    assert!(!mkv_check.is_duplicate);
    assert_eq!(
        mkv_check.kind,
        DuplicateMatchKind::NoConflictDifferentOutputFormat
    );

    // 3. Scheduled download of the same video must NOT be flagged as duplicate
    let sched_check = DownloadInputController::check_duplicate(
        &input,
        std::slice::from_ref(&existing_video_mp4),
        &DuplicateCheckContext {
            intent: Some(UserIntent::VideoDownload),
            output_container: Some(OutputContainer::Mp4),
            scheduled_at: Some(Utc::now() + chrono::Duration::hours(2)),
            ..Default::default()
        },
    );
    assert!(!sched_check.is_duplicate);
    assert_eq!(
        sched_check.kind,
        DuplicateMatchKind::NoConflictScheduledTask
    );

    // 4. Live capture must NEVER be flagged as duplicate
    let live_check = DownloadInputController::check_duplicate(
        &input,
        std::slice::from_ref(&existing_video_mp4),
        &DuplicateCheckContext {
            intent: Some(UserIntent::LiveCapture),
            is_live_capture: true,
            ..Default::default()
        },
    );
    assert!(!live_check.is_duplicate);
    assert_eq!(live_check.kind, DuplicateMatchKind::NoConflictLiveCapture);
}

#[test]
fn inp_06_ambiguous_video_plus_playlist_context() {
    let res = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL1234567890abcdef&index=4",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::SingleMedia);
    assert_eq!(
        res.recommended_action,
        RecommendedInputAction::PromptVideoOrPlaylist
    );
    match &res.ambiguity {
        InputAmbiguity::VideoAndPlaylist {
            video_id,
            playlist_id,
            video_canonical_url,
            playlist_canonical_url,
        } => {
            assert_eq!(video_id, "dQw4w9WgXcQ");
            assert_eq!(playlist_id, "PL1234567890abcdef");
            assert_eq!(
                video_canonical_url,
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
            );
            assert_eq!(
                playlist_canonical_url,
                "https://www.youtube.com/playlist?list=PL1234567890abcdef"
            );
        }
        other => panic!("Expected VideoAndPlaylist ambiguity, got {:?}", other),
    }
    let yt = res.youtube.unwrap();
    assert!(yt.requires_disambiguation);
    assert_eq!(yt.playlist_index, Some(4));
    assert_eq!(yt.playlist_kind, Some(YoutubeListKind::StandardPlaylist));
}

#[test]
fn inp_07_duplicate_detection_read_only_and_non_conflating() {
    let input = DownloadInputController::validate_and_classify(
        "https://youtu.be/dQw4w9WgXcQ",
        UrlSecurityPolicy::Production,
    )
    .unwrap();

    let single_task = build_sample_task(
        "task-single",
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        Some("youtube"),
        Some("dQw4w9WgXcQ"),
        SourceKind::SingleMedia,
        UserIntent::VideoDownload,
        OutputContainer::Mp4,
        None,
    );
    let playlist_task = build_sample_task(
        "task-pl",
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        Some("youtube"),
        Some("dQw4w9WgXcQ"),
        SourceKind::Playlist,
        UserIntent::VideoDownload,
        OutputContainer::Mp4,
        None,
    );

    // Exact match on single video
    let dup = DownloadInputController::check_duplicate(
        &input,
        std::slice::from_ref(&single_task),
        &DuplicateCheckContext {
            intent: Some(UserIntent::VideoDownload),
            output_container: Some(OutputContainer::Mp4),
            ..Default::default()
        },
    );
    assert!(dup.is_duplicate);
    assert_eq!(dup.kind, DuplicateMatchKind::ExactResourceMatch);
    assert_eq!(dup.matched_task_ids, vec!["task-single".to_string()]);

    // Playlist task with same ID must NOT conflate with single video check
    let pl_vs_single = DownloadInputController::check_duplicate(
        &input,
        std::slice::from_ref(&playlist_task),
        &DuplicateCheckContext {
            intent: Some(UserIntent::VideoDownload),
            output_container: Some(OutputContainer::Mp4),
            treat_as_playlist: false,
            ..Default::default()
        },
    );
    assert!(!pl_vs_single.is_duplicate);
    assert_eq!(
        pl_vs_single.kind,
        DuplicateMatchKind::NoConflictDifferentResourceKind
    );
}

#[test]
fn inp_08_unsafe_local_and_private_url_rejection() {
    let blocked = [
        "http://localhost/secret.mp4",
        "http://127.0.0.1:8080/internal",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1/admin",
        "http://192.168.1.50/nas.mkv",
        "http://172.16.0.9/video.mp4",
        "http://[::1]:9000/test",
        "http://[::ffff:127.0.0.1]/mapped",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://printer.local/status",
    ];
    for url in blocked {
        let err =
            DownloadInputController::validate_and_classify(url, UrlSecurityPolicy::Production)
                .unwrap_err();
        assert!(
            matches!(err, InputValidationError::UnsafeLocalOrPrivateTarget(_)),
            "Expected UnsafeLocalOrPrivateTarget for '{}', got {:?}",
            url,
            err
        );
    }

    // Even under IsolatedLoopbackTest, cloud metadata and RFC 1918 remain strictly blocked!
    assert!(matches!(
        DownloadInputController::validate_and_classify(
            "http://169.254.169.254/latest/meta-data/",
            UrlSecurityPolicy::IsolatedLoopbackTest
        ),
        Err(InputValidationError::UnsafeLocalOrPrivateTarget(_))
    ));
    assert!(matches!(
        DownloadInputController::validate_and_classify(
            "http://10.0.0.5/private.bin",
            UrlSecurityPolicy::IsolatedLoopbackTest
        ),
        Err(InputValidationError::UnsafeLocalOrPrivateTarget(_))
    ));
}

// ============================================================================
// YT-01 .. YT-10
// ============================================================================

#[test]
fn yt_01_standard_watch_url() {
    let res = DownloadInputController::validate_and_classify(
        "https://m.youtube.com/watch?v=abcDEF123_-&t=1m35s",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::SingleMedia);
    assert_eq!(
        res.recommended_action,
        RecommendedInputAction::DownloadDirectly
    );
    let yt = res.youtube.unwrap();
    assert_eq!(yt.video_id.as_deref(), Some("abcDEF123_-"));
    assert_eq!(yt.start_time_secs, Some(95));
    assert!(yt.is_mobile);
    assert!(!yt.is_shorts);
    assert!(!yt.is_live_path);
    assert!(!yt.requires_disambiguation);
}

#[test]
fn yt_02_shortened_youtu_be_url() {
    let res = DownloadInputController::validate_and_classify(
        "https://youtu.be/9bZkp7q19f0?t=120",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::SingleMedia);
    assert_eq!(
        res.canonical_url,
        "https://www.youtube.com/watch?v=9bZkp7q19f0"
    );
    let yt = res.youtube.unwrap();
    assert_eq!(yt.video_id.as_deref(), Some("9bZkp7q19f0"));
    assert_eq!(yt.start_time_secs, Some(120));
}

#[test]
fn yt_03_shorts_url() {
    let res = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/shorts/aqz-KE-bpKQ?feature=share",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::SingleMedia);
    let yt = res.youtube.unwrap();
    assert!(yt.is_shorts);
    assert_eq!(yt.video_id.as_deref(), Some("aqz-KE-bpKQ"));
    assert_eq!(
        yt.single_video_canonical_url.as_deref(),
        Some("https://www.youtube.com/watch?v=aqz-KE-bpKQ")
    );
}

#[test]
fn yt_04_live_path_url_does_not_assume_live_now() {
    let res = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/live/jfKfPfyJRdk?si=abc",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    // Crucial: `/live/<id>` must NOT prematurely mark SourceKind::LiveStream locally.
    assert_eq!(res.preliminary_kind, SourceKind::SingleMedia);
    assert!(res.live_hint_unconfirmed);
    let yt = res.youtube.unwrap();
    assert!(yt.is_live_path);
    assert_eq!(yt.video_id.as_deref(), Some("jfKfPfyJRdk"));
}

#[test]
fn yt_05_standard_playlist() {
    let res = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/playlist?list=PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::Playlist);
    assert_eq!(
        res.recommended_action,
        RecommendedInputAction::InspectPlaylist
    );
    assert_eq!(res.ambiguity, InputAmbiguity::None);
    let yt = res.youtube.unwrap();
    assert_eq!(yt.playlist_kind, Some(YoutubeListKind::StandardPlaylist));
    assert!(yt.video_id.is_none());
    assert_eq!(
        yt.playlist_id.as_deref(),
        Some("PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj")
    );
}

#[test]
fn yt_06_dynamic_mix_radio_distinct_from_standard_playlist() {
    let res = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/playlist?list=RDMMabcDEF123_-",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::DynamicMixRadio);
    assert_ne!(res.preliminary_kind, SourceKind::Playlist);
    let yt = res.youtube.unwrap();
    assert_eq!(yt.playlist_kind, Some(YoutubeListKind::DynamicMixRadio));

    // start_radio=1 with a list triggers DynamicMixRadio as well
    let radio_flag = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ&start_radio=1",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(radio_flag.preliminary_kind, SourceKind::DynamicMixRadio);
    assert_eq!(
        radio_flag.recommended_action,
        RecommendedInputAction::DownloadCurrentVideo
    );
}

#[test]
fn yt_07_video_with_mix_context_recommends_download_current_video() {
    let raw = "https://www.youtube.com/watch?v=kJQP7kiw5Fk&list=RDAMVMkJQP7kiw5Fk&index=2";
    let res =
        DownloadInputController::validate_and_classify(raw, UrlSecurityPolicy::Production).unwrap();
    assert_eq!(res.preliminary_kind, SourceKind::DynamicMixRadio);
    assert_eq!(
        res.recommended_action,
        RecommendedInputAction::DownloadCurrentVideo
    );
    // Original source URL preserved non-destructively alongside single-video canonical URL
    assert_eq!(res.source_url, raw);
    assert_eq!(
        res.canonical_url,
        "https://www.youtube.com/watch?v=kJQP7kiw5Fk"
    );
    let yt = res.youtube.unwrap();
    assert_eq!(yt.video_id.as_deref(), Some("kJQP7kiw5Fk"));
    assert_eq!(yt.playlist_id.as_deref(), Some("RDAMVMkJQP7kiw5Fk"));
    assert_eq!(yt.playlist_kind, Some(YoutubeListKind::DynamicMixRadio));
}

#[test]
fn yt_08_playlist_ambiguity_preserves_both_identities() {
    let res = DownloadInputController::validate_and_classify(
        "https://youtu.be/kJQP7kiw5Fk?list=OLAK5uy_n0123456789abcdef",
        UrlSecurityPolicy::Production,
    )
    .unwrap();
    assert_eq!(
        res.recommended_action,
        RecommendedInputAction::PromptVideoOrPlaylist
    );
    assert!(matches!(
        res.ambiguity,
        InputAmbiguity::VideoAndPlaylist { .. }
    ));
    let yt = res.youtube.unwrap();
    assert_eq!(yt.video_id.as_deref(), Some("kJQP7kiw5Fk"));
    assert_eq!(yt.playlist_id.as_deref(), Some("OLAK5uy_n0123456789abcdef"));
    assert!(yt.requires_disambiguation);
}

#[test]
fn yt_09_invalid_video_id_rejected() {
    let invalid_urls = [
        "https://www.youtube.com/watch?v=short",
        "https://www.youtube.com/watch?v=waytoolongvideoid12345",
        "https://www.youtube.com/watch?v=bad$char!id",
        "https://www.youtube.com/watch?v=",
        "https://youtu.be/bad",
        "https://www.youtube.com/shorts/invalid",
    ];
    for url in invalid_urls {
        let err =
            DownloadInputController::validate_and_classify(url, UrlSecurityPolicy::Production)
                .unwrap_err();
        assert!(
            matches!(err, InputValidationError::InvalidYoutubeVideoId(_)),
            "Expected InvalidYoutubeVideoId for '{}', got {:?}",
            url,
            err
        );
    }
}

struct CountingExtractor {
    single_calls: Arc<AtomicUsize>,
    playlist_calls: Arc<AtomicUsize>,
}

impl ExtractorBackend for CountingExtractor {
    fn extractor_name(&self) -> &'static str {
        "mock-yt-dlp"
    }

    fn extractor_version<'a>(
        &'a self,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { Some("mock-2026.03.17".to_string()) })
    }

    fn extract_single_json<'a>(
        &'a self,
        _url: &'a str,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        self.single_calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(serde_json::json!({
                "id": "dQw4w9WgXcQ",
                "title": "Synthetic Single Video",
                "extractor": "youtube",
                "live_status": "not_live",
                "duration": 212.0,
                "formats": [
                    {
                        "format_id": "137",
                        "ext": "mp4",
                        "vcodec": "avc1.640028",
                        "acodec": "none",
                        "width": 1920,
                        "height": 1080,
                        "filesize": 42000000
                    },
                    {
                        "format_id": "140",
                        "ext": "m4a",
                        "vcodec": "none",
                        "acodec": "mp4a.40.2",
                        "abr": 128.0,
                        "filesize": 3200000
                    }
                ]
            }))
        })
    }

    fn extract_playlist_json<'a>(
        &'a self,
        _url: &'a str,
        _limit: usize,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        self.playlist_calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(serde_json::json!({
                "id": "PL1234567890abcdef",
                "title": "Should Not Be Auto-Expanded",
                "entries": []
            }))
        })
    }
}

#[tokio::test]
async fn yt_10_no_automatic_playlist_expansion_for_ambiguous_or_mix_urls() {
    let single_calls = Arc::new(AtomicUsize::new(0));
    let playlist_calls = Arc::new(AtomicUsize::new(0));
    let coord = MediaDiscoveryCoordinator::with_backend(
        Arc::new(CountingExtractor {
            single_calls: single_calls.clone(),
            playlist_calls: playlist_calls.clone(),
        }),
        None,
    );

    // 1. Ambiguous video + standard playlist -> MUST NOT call extract_playlist_json
    let ambig = coord
        .discover(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL1234567890abcdef",
            DiscoveryOptions::default(),
        )
        .await;
    assert_eq!(ambig.status, DiscoveryStatus::RequiresDisambiguation);
    assert_eq!(
        ambig.recommended_action,
        RecommendedInputAction::PromptVideoOrPlaylist
    );
    assert!(ambig.capabilities.requires_user_disambiguation);
    assert_eq!(playlist_calls.load(Ordering::SeqCst), 0);
    assert_eq!(single_calls.load(Ordering::SeqCst), 1);

    // 2. Dynamic Mix/Radio with current video -> MUST NOT call extract_playlist_json
    let mix = coord
        .discover(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ&start_radio=1",
            DiscoveryOptions::default(),
        )
        .await;
    assert_eq!(mix.status, DiscoveryStatus::Ready);
    assert_eq!(mix.resource_kind, MediaResourceKind::DynamicMixRadio);
    assert_eq!(
        mix.recommended_action,
        RecommendedInputAction::DownloadCurrentVideo
    );
    assert!(mix.capabilities.can_download_current_video_only);
    assert_eq!(
        playlist_calls.load(Ordering::SeqCst),
        0,
        "Mix/Radio must NEVER invoke playlist enumeration"
    );
    assert_eq!(single_calls.load(Ordering::SeqCst), 2);
}
