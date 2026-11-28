//! Gate 38.4 Phase 22 — Backend & IPC Contract Integration Tests
//!
//! Exercises the real Rust V2 input controller, discovery coordinator, catalog builder,
//! format planner, authoritative runtime execution capability evaluator, isolated direct HTTP
//! download manager (with wired per-download `max_connections`, custom filename, queue &
//! scheduling persistence), and legacy compatibility using strictly isolated temporary
//! directories and local loopback mock servers.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tdm_core::v2::{
    AudioExtractionProfile, AudioSelectionIntent, CollisionPolicy, DiscoveryOptions,
    DiscoveryStatus, DownloadInputController, DownloadTaskPlanner, ExternalToolRequirement,
    FormatPlanWithCapability, FormatSelectionMode, FormatSelectionPolicy, FormatSelectionRequest,
    FormatSelectionResult, FormatSourceKind, InputAmbiguity, LiveStatus, MediaDiscoveryCoordinator,
    MediaResourceKind, NormalizedFormatCatalog, OutputContainer, OutputContainerDecisionEngine,
    RawFormatInput, RecommendedInputAction, ResourceSize, ResumeCapability, RetryPolicy,
    RuntimeExecutionCapability, SourceIdentity, SourceKind, ToolCapabilitiesSnapshot,
    UrlSecurityPolicy, VideoSelectionIntent,
};
use tdm_core::{Database, DownloadManager, EventBus, JobState, Priority};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct IsolatedDir {
    path: PathBuf,
}

impl IsolatedDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{}_{}", prefix, uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).expect("create isolated dir");
        Self { path }
    }
}

impl Drop for IsolatedDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Starts a deterministic local HTTP server serving a 512 KiB range-capable binary payload
/// at `/files/ubuntu-24.04.iso` and a delayed endpoint at `/slow/file.zip`.
async fn spawn_local_http_fixture_server() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback http server");
    let addr = listener.local_addr().unwrap();
    let payload: Arc<Vec<u8>> = Arc::new((0..(512 * 1024)).map(|i| (i % 251) as u8).collect());

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let data = Arc::clone(&payload);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");

                if path.starts_with("/slow/") {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }

                let total = data.len();
                let range_header = req.lines().find_map(|l| {
                    let lower = l.to_ascii_lowercase();
                    lower
                        .strip_prefix("range:")
                        .map(|_| l.split_once(':').unwrap().1.trim().to_string())
                });

                if method == "HEAD" {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nContent-Disposition: attachment; filename=\"ubuntu-24.04.iso\"\r\nETag: \"v38-4-iso\"\r\nConnection: close\r\n\r\n",
                        total
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    return;
                }

                if let Some(range) = range_header {
                    if let Some(spec) = range.strip_prefix("bytes=") {
                        if let Some((s_str, e_str)) = spec.split_once('-') {
                            let start: usize = s_str.parse().unwrap_or(0);
                            let end: usize =
                                e_str.parse::<usize>().unwrap_or(total - 1).min(total - 1);
                            if start <= end && end < total {
                                let slice = &data[start..=end];
                                let header = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nContent-Disposition: attachment; filename=\"ubuntu-24.04.iso\"\r\nETag: \"v38-4-iso\"\r\nConnection: close\r\n\r\n",
                                    slice.len(),
                                    start,
                                    end,
                                    total
                                );
                                let _ = socket.write_all(header.as_bytes()).await;
                                let _ = socket.write_all(slice).await;
                                return;
                            }
                        }
                    }
                }

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nContent-Disposition: attachment; filename=\"ubuntu-24.04.iso\"\r\nETag: \"v38-4-iso\"\r\nConnection: close\r\n\r\n",
                    total
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(&data).await;
            });
        }
    });

    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

fn build_live_catalog() -> NormalizedFormatCatalog {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let source = SourceIdentity {
        source_url: "https://www.youtube.com/watch?v=live12345".to_string(),
        canonical_url: "https://www.youtube.com/watch?v=live12345".to_string(),
        platform: Some("youtube".to_string()),
        external_id: Some("live12345".to_string()),
    };
    let raw = vec![RawFormatInput {
        format_id: "live-720".to_string(),
        source_kind: FormatSourceKind::LiveStream,
        extractor: "youtube".to_string(),
        has_video: true,
        has_audio: true,
        width: Some(1280),
        height: Some(720),
        fps: Some(30.0),
        vcodec: Some("avc1.4d401f".to_string()),
        acodec: Some("mp4a.40.2".to_string()),
        pixel_format: Some("yuv420p".to_string()),
        dynamic_range: Some("SDR".to_string()),
        video_bitrate_kbps: Some(2500.0),
        audio_bitrate_kbps: Some(128.0),
        total_bitrate_kbps: Some(2628.0),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        channel_layout: Some("stereo".to_string()),
        language: Some("en".to_string()),
        is_descriptive_commentary: false,
        is_default_audio: true,
        container: "ts".to_string(),
        protocol: "https".to_string(),
        size: ResourceSize::Unknown,
        audio_group_id: None,
        available: true,
        unavailable_reason: None,
        drm_protected: false,
        auth_required: false,
        expired: false,
        resume_capability: Some(ResumeCapability::RestartOnly),
        tool_dependencies: vec![ExternalToolRequirement::YtDlp],
        format_note: Some("720p".to_string()),
    }];
    NormalizedFormatCatalog::build(
        "yt:live12345".to_string(),
        source,
        MediaResourceKind::LiveStream,
        LiveStatus::LiveNow,
        Some("Synthetic Live Stream".to_string()),
        None,
        Utc::now(),
        Some("2026.08.31".to_string()),
        false,
        Vec::new(),
        &raw,
        &tools,
    )
    .expect("build live catalog")
}

fn build_mixed_av_catalog(
    resource_kind: MediaResourceKind,
    source_kind: FormatSourceKind,
    drm: bool,
) -> NormalizedFormatCatalog {
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let source = SourceIdentity {
        source_url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string(),
        canonical_url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string(),
        platform: Some("youtube".to_string()),
        external_id: Some("dQw4w9WgXcQ".to_string()),
    };

    let raw_formats = vec![
        RawFormatInput {
            format_id: "137".to_string(),
            source_kind,
            extractor: "youtube".to_string(),
            has_video: true,
            has_audio: false,
            width: Some(1920),
            height: Some(1080),
            fps: Some(60.0),
            vcodec: Some("avc1.64002a".to_string()),
            acodec: None,
            pixel_format: Some("yuv420p".to_string()),
            dynamic_range: Some("SDR".to_string()),
            video_bitrate_kbps: Some(4500.0),
            audio_bitrate_kbps: None,
            total_bitrate_kbps: Some(4500.0),
            sample_rate_hz: None,
            channels: None,
            channel_layout: None,
            language: None,
            is_descriptive_commentary: false,
            is_default_audio: false,
            container: "mp4".to_string(),
            protocol: "https".to_string(),
            size: ResourceSize::Exact(120_000_000),
            audio_group_id: None,
            available: true,
            unavailable_reason: None,
            drm_protected: drm,
            auth_required: false,
            expired: false,
            resume_capability: Some(ResumeCapability::SegmentCheckpoint),
            tool_dependencies: vec![ExternalToolRequirement::YtDlp],
            format_note: Some("1080p60".to_string()),
        },
        RawFormatInput {
            format_id: "140".to_string(),
            source_kind,
            extractor: "youtube".to_string(),
            has_video: false,
            has_audio: true,
            width: None,
            height: None,
            fps: None,
            vcodec: None,
            acodec: Some("mp4a.40.2".to_string()),
            pixel_format: None,
            dynamic_range: None,
            video_bitrate_kbps: None,
            audio_bitrate_kbps: Some(128.0),
            total_bitrate_kbps: Some(128.0),
            sample_rate_hz: Some(44100),
            channels: Some(2),
            channel_layout: Some("stereo".to_string()),
            language: Some("en".to_string()),
            is_descriptive_commentary: false,
            is_default_audio: true,
            container: "m4a".to_string(),
            protocol: "https".to_string(),
            size: ResourceSize::Exact(4_800_000),
            audio_group_id: None,
            available: true,
            unavailable_reason: None,
            drm_protected: drm,
            auth_required: false,
            expired: false,
            resume_capability: Some(ResumeCapability::SegmentCheckpoint),
            tool_dependencies: vec![ExternalToolRequirement::YtDlp],
            format_note: Some("medium".to_string()),
        },
        RawFormatInput {
            format_id: "251".to_string(),
            source_kind,
            extractor: "youtube".to_string(),
            has_video: false,
            has_audio: true,
            width: None,
            height: None,
            fps: None,
            vcodec: None,
            acodec: Some("opus".to_string()),
            pixel_format: None,
            dynamic_range: None,
            video_bitrate_kbps: None,
            audio_bitrate_kbps: Some(160.0),
            total_bitrate_kbps: Some(160.0),
            sample_rate_hz: Some(48000),
            channels: Some(2),
            channel_layout: Some("stereo".to_string()),
            language: Some("es".to_string()),
            is_descriptive_commentary: false,
            is_default_audio: false,
            container: "webm".to_string(),
            protocol: "https".to_string(),
            size: ResourceSize::Estimated(5_600_000),
            audio_group_id: None,
            available: true,
            unavailable_reason: None,
            drm_protected: drm,
            auth_required: false,
            expired: false,
            resume_capability: Some(ResumeCapability::SegmentCheckpoint),
            tool_dependencies: vec![ExternalToolRequirement::YtDlp],
            format_note: Some("high".to_string()),
        },
    ];

    NormalizedFormatCatalog::build(
        "yt:dQw4w9WgXcQ".to_string(),
        source,
        resource_kind,
        LiveStatus::Vod,
        Some("Synthetic Sample Video".to_string()),
        Some(212.0),
        Utc::now(),
        Some("2026.08.31".to_string()),
        drm,
        Vec::new(),
        &raw_formats,
        &tools,
    )
    .expect("build mixed A/V catalog")
}

#[test]
fn test_p22_01_input_classification_and_youtube_variants() {
    // 1. Direct HTTP file
    let direct = DownloadInputController::validate_and_classify(
        "https://releases.example.com/24.04/ubuntu-24.04.iso",
        UrlSecurityPolicy::Production,
    )
    .expect("classify direct url");
    assert_eq!(direct.preliminary_kind, SourceKind::DirectHttp);
    assert_eq!(
        direct.recommended_action,
        RecommendedInputAction::DownloadDirectly
    );

    // 2. YouTube Dynamic Mix/Radio -> NEVER expands batch, recommends DownloadCurrentVideo
    let mix = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ&start_radio=1",
        UrlSecurityPolicy::Production,
    )
    .expect("classify mix");
    assert_eq!(mix.preliminary_kind, SourceKind::DynamicMixRadio);
    assert_eq!(
        mix.recommended_action,
        RecommendedInputAction::DownloadCurrentVideo
    );
    assert_eq!(
        mix.youtube
            .as_ref()
            .and_then(|y| y.single_video_canonical_url.as_deref()),
        Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
    );

    // 3. Ambiguous video + standard playlist -> PromptVideoOrPlaylist
    let both = DownloadInputController::validate_and_classify(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL6B3937A5D230E335",
        UrlSecurityPolicy::Production,
    )
    .expect("classify video+playlist");
    assert_eq!(
        both.recommended_action,
        RecommendedInputAction::PromptVideoOrPlaylist
    );
    assert!(matches!(
        both.ambiguity,
        InputAmbiguity::VideoAndPlaylist { .. }
    ));

    // 4. Dangerous schemes & SSRF & embedded credentials rejected
    for bad in [
        "javascript:alert(1)",
        "file:///C:/Windows/System32/cmd.exe",
        "https://user:secret@example.com/file.zip",
        "http://169.254.169.254/latest/meta-data/",
        "--exec=calc.exe",
    ] {
        assert!(
            DownloadInputController::validate_and_classify(bad, UrlSecurityPolicy::Production)
                .is_err(),
            "unsafe URL '{}' must be rejected",
            bad
        );
    }
}

#[tokio::test]
async fn test_p22_02_discovery_start_cancel_and_catalog_build() {
    let (base_url, server) = spawn_local_http_fixture_server().await;
    let coordinator = Arc::new(MediaDiscoveryCoordinator::new(None));

    // 1. Direct HTTP discovery against local loopback mock server
    let opts = DiscoveryOptions {
        policy: UrlSecurityPolicy::IsolatedLoopbackTest,
        timeout: Duration::from_secs(5),
        probe_timeout: Duration::from_secs(5),
        session_key: Some("gate38_4_session".to_string()),
        ..Default::default()
    };
    let result = coordinator
        .discover(
            &format!("{}/files/ubuntu-24.04.iso", base_url),
            opts.clone(),
        )
        .await;
    assert_eq!(result.status, DiscoveryStatus::Ready);
    assert_eq!(result.resource_kind, MediaResourceKind::DirectFile);
    assert_eq!(
        result.capabilities.resume_capability,
        ResumeCapability::ByteExactRange
    );

    // 2. Build catalog from real discovery output
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let catalog = NormalizedFormatCatalog::from_discovery_result(&result, &tools)
        .expect("build catalog from direct discovery");
    assert_eq!(catalog.resource_kind, MediaResourceKind::DirectFile);
    assert_eq!(catalog.formats.len(), 1);
    assert_eq!(catalog.formats[0].size, ResourceSize::Exact(512 * 1024));

    // 3. Cancellation of an in-flight slow request + stale generation handling
    let coord_clone = Arc::clone(&coordinator);
    let slow_url = format!("{}/slow/file.zip", base_url);
    let slow_opts = DiscoveryOptions {
        policy: UrlSecurityPolicy::IsolatedLoopbackTest,
        timeout: Duration::from_secs(10),
        probe_timeout: Duration::from_secs(10),
        session_key: Some("cancel_session".to_string()),
        ..Default::default()
    };
    let handle = tokio::spawn(async move { coord_clone.discover(&slow_url, slow_opts).await });
    tokio::time::sleep(Duration::from_millis(80)).await;
    // Supersede by issuing a newer discovery in the same session!
    let fast_res = coordinator
        .discover(
            &format!("{}/files/ubuntu-24.04.iso", base_url),
            DiscoveryOptions {
                session_key: Some("cancel_session".to_string()),
                ..opts
            },
        )
        .await;
    assert_eq!(fast_res.status, DiscoveryStatus::Ready);
    assert!(!fast_res.is_stale);

    let slow_res = handle.await.expect("join slow discovery");
    assert!(
        slow_res.status == DiscoveryStatus::Cancelled || slow_res.is_stale,
        "superseded slow discovery must be cancelled or marked stale (got {:?}, stale={})",
        slow_res.status,
        slow_res.is_stale
    );

    server.abort();
}

#[test]
fn test_p22_03_planning_invalid_format_unsupported_output_and_double_extension_fix() {
    let dir = IsolatedDir::new("tori_p22_plan");
    let staging = dir.path.join("staging");
    let tools = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let catalog = build_mixed_av_catalog(
        MediaResourceKind::SingleVideo,
        FormatSourceKind::YtDlp,
        false,
    );

    // 1. Invalid / CLI-injected format ID rejected cleanly
    let bad_req = FormatSelectionRequest {
        task_id: "task-bad-fmt".to_string(),
        mode: FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::ExactFormat {
                source_format_id: "--exec".to_string(),
            },
            explicit_audio_format_id: None,
            requested_container: Some(OutputContainer::Mp4),
            video_only: false,
            allow_transcode: false,
        },
        policy: FormatSelectionPolicy::default(),
        destination_root: dir.path.clone(),
        staging_root: staging.clone(),
        preferred_filename: None,
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: None,
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    };
    assert!(DownloadTaskPlanner::plan(&catalog, &bad_req, &tools).is_err());

    // 2. Exact unavailable resolution under StrictPrompt -> SelectionUnavailable (NO silent downgrade!)
    let unavail_req = FormatSelectionRequest {
        task_id: "task-unavail-4k".to_string(),
        mode: FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::PreferredResolution {
                height: 2160,
                exact: true,
            },
            explicit_audio_format_id: None,
            requested_container: Some(OutputContainer::Mp4),
            video_only: false,
            allow_transcode: false,
        },
        policy: FormatSelectionPolicy::default(),
        destination_root: dir.path.clone(),
        staging_root: staging.clone(),
        preferred_filename: None,
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: None,
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    };
    let unavail_assessed =
        DownloadTaskPlanner::plan_with_capability(&catalog, &unavail_req, &tools).unwrap();
    assert!(matches!(
        unavail_assessed.result,
        FormatSelectionResult::SelectionUnavailable(_)
    ));
    assert_eq!(
        unavail_assessed.execution.capability,
        RuntimeExecutionCapability::Unsupported
    );
    assert!(!unavail_assessed.execution.can_start_now);

    // 3. Incompatible container without allow_transcode (H.264 -> WebM) -> Unsupported
    let bad_container_req = FormatSelectionRequest {
        task_id: "task-bad-webm".to_string(),
        mode: FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::ExactFormat {
                source_format_id: "137".to_string(),
            },
            explicit_audio_format_id: Some("140".to_string()),
            requested_container: Some(OutputContainer::Webm),
            video_only: false,
            allow_transcode: false,
        },
        policy: FormatSelectionPolicy::default(),
        destination_root: dir.path.clone(),
        staging_root: staging.clone(),
        preferred_filename: None,
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: None,
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    };
    let res_webm = DownloadTaskPlanner::plan_with_capability(&catalog, &bad_container_req, &tools);
    assert!(
        res_webm.is_err()
            || matches!(
                res_webm.as_ref().unwrap().result,
                FormatSelectionResult::Unsupported { .. }
            )
    );

    // 4. Double-extension prevention: `ubuntu.iso` MUST NEVER become `ubuntu.iso.iso` or `ubuntu.iso.bin`!
    let iso_same = OutputContainerDecisionEngine::build_safe_output_filename(
        Some("ubuntu.iso"),
        Some("ubuntu.iso"),
        &OutputContainer::RawDirect("iso".to_string()),
    )
    .expect("raw direct same ext");
    assert_eq!(iso_same, "ubuntu.iso");

    let iso_bin = OutputContainerDecisionEngine::build_safe_output_filename(
        Some("ubuntu.iso"),
        Some("ubuntu.iso"),
        &OutputContainer::RawDirect("bin".to_string()),
    )
    .expect("raw direct generic bin container");
    assert_eq!(iso_bin, "ubuntu.iso");

    // Switching video `.mp4` filename to Audio MP3 produces `.mp3`, never `.mp4.mp3`.
    let mp3_name = OutputContainerDecisionEngine::build_safe_output_filename(
        Some("My Favorite Song.mp4"),
        None,
        &OutputContainer::Mp3,
    )
    .expect("mp3 extension update");
    assert_eq!(mp3_name, "My Favorite Song.mp3");
}

#[test]
fn test_p22_04_authoritative_runtime_execution_capability_all_five_states() {
    let dir = IsolatedDir::new("tori_p22_cap");
    let staging = dir.path.join("staging");
    let tools_ok = ToolCapabilitiesSnapshot::verified_bundled_defaults();
    let tools_missing_ff = ToolCapabilitiesSnapshot::without_ffmpeg();

    // Build DirectFile catalog
    let direct_cat = NormalizedFormatCatalog::build(
        "direct:iso".to_string(),
        SourceIdentity {
            source_url: "https://releases.example.com/ubuntu-24.04.iso".to_string(),
            canonical_url: "https://releases.example.com/ubuntu-24.04.iso".to_string(),
            platform: Some("direct".to_string()),
            external_id: None,
        },
        MediaResourceKind::DirectFile,
        LiveStatus::Vod,
        Some("ubuntu-24.04.iso".to_string()),
        None,
        Utc::now(),
        Some("direct_http".to_string()),
        false,
        Vec::new(),
        &[RawFormatInput {
            format_id: "direct_http".to_string(),
            source_kind: FormatSourceKind::DirectHttp,
            extractor: "direct_http".to_string(),
            has_video: false,
            has_audio: false,
            width: None,
            height: None,
            fps: None,
            vcodec: None,
            acodec: None,
            pixel_format: None,
            dynamic_range: None,
            video_bitrate_kbps: None,
            audio_bitrate_kbps: None,
            total_bitrate_kbps: None,
            sample_rate_hz: None,
            channels: None,
            channel_layout: None,
            language: None,
            is_descriptive_commentary: false,
            is_default_audio: false,
            container: "iso".to_string(),
            protocol: "https".to_string(),
            size: ResourceSize::Exact(5_000_000_000),
            audio_group_id: None,
            available: true,
            unavailable_reason: None,
            drm_protected: false,
            auth_required: false,
            expired: false,
            resume_capability: Some(ResumeCapability::ByteExactRange),
            tool_dependencies: Vec::new(),
            format_note: None,
        }],
        &tools_ok,
    )
    .unwrap();

    // State 1: EXECUTABLE_NOW (immediate DirectFile HTTP Range)
    let direct_now = FormatSelectionRequest {
        task_id: "cap-direct-now".to_string(),
        mode: FormatSelectionMode::DirectFile,
        policy: FormatSelectionPolicy::default(),
        destination_root: dir.path.clone(),
        staging_root: staging.clone(),
        preferred_filename: Some("ubuntu-24.04.iso".to_string()),
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: Some(8),
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    };
    let r1 =
        DownloadTaskPlanner::plan_with_capability(&direct_cat, &direct_now, &tools_ok).unwrap();
    assert_eq!(
        r1.execution.capability,
        RuntimeExecutionCapability::ExecutableNow
    );
    assert!(r1.execution.can_start_now);
    assert!(r1.execution.can_queue);
    assert!(r1.execution.can_schedule);
    assert!(r1.execution.supports_custom_connections);
    assert_eq!(r1.execution.max_supported_connections, 32);

    // State 2: QUEUEABLE_FOR_SUPPORTED_RUNTIME (scheduled DirectFile)
    let mut direct_sched = direct_now.clone();
    direct_sched.task_id = "cap-direct-sched".to_string();
    direct_sched.scheduled_at = Some(Utc::now() + chrono::Duration::hours(2));
    let r2 =
        DownloadTaskPlanner::plan_with_capability(&direct_cat, &direct_sched, &tools_ok).unwrap();
    assert_eq!(
        r2.execution.capability,
        RuntimeExecutionCapability::QueueableForSupportedRuntime
    );
    assert!(!r2.execution.can_start_now);
    assert!(r2.execution.can_queue);
    assert!(r2.execution.can_schedule);

    // State 3: REQUIRES_FUTURE_ENGINE (Mixed A/V Video mux & MP3 AudioExtract)
    let media_cat = build_mixed_av_catalog(
        MediaResourceKind::SingleVideo,
        FormatSourceKind::YtDlp,
        false,
    );
    let video_req = FormatSelectionRequest {
        task_id: "cap-video-mux".to_string(),
        mode: FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::ExactFormat {
                source_format_id: "137".to_string(),
            },
            explicit_audio_format_id: Some("140".to_string()),
            requested_container: Some(OutputContainer::Mp4),
            video_only: false,
            allow_transcode: false,
        },
        policy: FormatSelectionPolicy::default(),
        destination_root: dir.path.clone(),
        staging_root: staging.clone(),
        preferred_filename: None,
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: None,
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    };
    let r3 = DownloadTaskPlanner::plan_with_capability(&media_cat, &video_req, &tools_ok).unwrap();
    // In Gate 38.6, Mixed A/V Video mux & MP3 AudioExtract are EXECUTABLE_NOW on v2_media_processing_engine!
    assert_eq!(
        r3.execution.capability,
        RuntimeExecutionCapability::ExecutableNow
    );
    assert!(r3.execution.can_start_now);
    assert!(r3.execution.can_queue);
    assert!(r3.execution.can_schedule);
    assert_eq!(
        r3.execution.runtime_adapter.as_deref(),
        Some("v2_media_processing_engine")
    );

    let mp3_req = FormatSelectionRequest {
        task_id: "cap-audio-mp3".to_string(),
        mode: FormatSelectionMode::AudioExtract {
            audio_intent: AudioSelectionIntent::BestAudio,
            profile: AudioExtractionProfile::Mp3 {
                target_bitrate_kbps: 192,
            },
            allow_transcode: true,
        },
        policy: FormatSelectionPolicy::default(),
        destination_root: dir.path.clone(),
        staging_root: staging.clone(),
        preferred_filename: None,
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: None,
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    };
    let r3_mp3 =
        DownloadTaskPlanner::plan_with_capability(&media_cat, &mp3_req, &tools_ok).unwrap();
    assert_eq!(
        r3_mp3.execution.capability,
        RuntimeExecutionCapability::ExecutableNow
    );
    assert!(r3_mp3.execution.can_start_now);
    assert_eq!(
        r3_mp3.execution.runtime_adapter.as_deref(),
        Some("v2_media_processing_engine")
    );

    // State 3: REQUIRES_FUTURE_ENGINE (tested via LiveCapture, target gate Gate 38.7)
    let live_cat = build_live_catalog();
    let live_req = FormatSelectionRequest {
        task_id: "cap-live".to_string(),
        mode: FormatSelectionMode::Video {
            video_intent: VideoSelectionIntent::BestQuality,
            explicit_audio_format_id: None,
            requested_container: None,
            video_only: false,
            allow_transcode: false,
        },
        policy: FormatSelectionPolicy::default(),
        destination_root: dir.path.clone(),
        staging_root: staging.clone(),
        preferred_filename: None,
        collision_policy: CollisionPolicy::AutoRename,
        existing_destination_filenames: Vec::new(),
        max_connections: None,
        retry_policy: RetryPolicy::default(),
        scheduled_at: None,
        allow_current_video_for_mix: false,
    };
    let r_future =
        DownloadTaskPlanner::plan_with_capability(&live_cat, &live_req, &tools_ok).unwrap();
    assert_eq!(
        r_future.execution.capability,
        RuntimeExecutionCapability::RequiresFutureEngine
    );
    assert!(!r_future.execution.can_start_now);
    assert!(!r_future.execution.can_queue);
    assert!(!r_future.execution.can_schedule);
    assert_eq!(r_future.execution.target_gate.as_deref(), Some("Gate 38.7"));

    // State 4: REQUIRES_TOOL (evaluate already-planned mux plan when FFmpeg later goes missing)
    if let FormatSelectionResult::Selected(ref plan) = r3.result {
        let r4 = DownloadTaskPlanner::assess_runtime_execution_capability(plan, &tools_missing_ff);
        assert_eq!(r4.capability, RuntimeExecutionCapability::RequiresTool);
        assert!(r4.missing_tools.contains(&ExternalToolRequirement::Ffmpeg));
        assert!(!r4.can_start_now);
    } else {
        panic!("expected Selected plan for r3");
    }

    // State 5: UNSUPPORTED (DRM-protected catalog)
    let drm_cat = build_mixed_av_catalog(
        MediaResourceKind::SingleVideo,
        FormatSourceKind::YtDlp,
        true,
    );
    let r5 = DownloadTaskPlanner::plan_with_capability(&drm_cat, &video_req, &tools_ok).unwrap();
    assert_eq!(
        r5.execution.capability,
        RuntimeExecutionCapability::Unsupported
    );
    assert!(!r5.execution.can_start_now);

    // Verify full serde JSON roundtrip of FormatPlanWithCapability (IPC contract check)
    let json = serde_json::to_string(&r3).expect("serialize FormatPlanWithCapability");
    let decoded: FormatPlanWithCapability =
        serde_json::from_str(&json).expect("deserialize FormatPlanWithCapability");
    assert_eq!(
        decoded.execution.capability,
        RuntimeExecutionCapability::ExecutableNow
    );
}

#[tokio::test]
async fn test_p22_05_direct_http_task_creation_wired_connections_queue_schedule_and_legacy_compat()
{
    let (base_url, server) = spawn_local_http_fixture_server().await;
    let iso_dir = IsolatedDir::new("tori_p22_db");
    let dl_dir = iso_dir.path.join("downloads");
    fs::create_dir_all(&dl_dir).unwrap();

    let db_path = iso_dir.path.join("isolated_gate38_4.sqlite");
    let db = Database::open(&db_path).expect("open isolated sqlite");
    let bus = EventBus::default();
    let manager = DownloadManager::new(db.clone(), bus).expect("create manager");

    let file_url = format!("{}/files/ubuntu-24.04.iso", base_url);

    // 1. Direct V2 creation with explicit max_connections=4, custom filename, queued (not started)
    let queued_job = manager
        .create_download_v2_direct(
            &file_url,
            Some(dl_dir.to_str().unwrap()),
            Some("custom-ubuntu.iso"),
            Priority::High,
            Some(4),
            None,
        )
        .await
        .expect("create v2 direct queued job");
    assert_eq!(queued_job.filename, "custom-ubuntu.iso");
    assert_eq!(queued_job.state, JobState::Queued);
    assert_eq!(queued_job.priority, Priority::High);
    assert!(
        queued_job.chunk_count >= 1 && queued_job.chunk_count <= 4,
        "chunk_count {} should respect max_connections=4",
        queued_job.chunk_count
    );
    assert_eq!(
        db.get_setting(&format!("job_max_connections:{}", queued_job.id))
            .unwrap()
            .as_deref(),
        Some("4")
    );

    // 2. Scheduled Direct V2 creation persists future scheduled_at cleanly
    let future_time = Utc::now() + chrono::Duration::hours(3);
    let sched_job = manager
        .create_download_v2_direct(
            &file_url,
            Some(dl_dir.to_str().unwrap()),
            Some("scheduled-ubuntu.iso"),
            Priority::Normal,
            Some(2),
            Some(future_time),
        )
        .await
        .expect("create v2 direct scheduled job");
    assert_eq!(sched_job.state, JobState::Scheduled);
    assert!(sched_job.scheduled_at.is_some());

    // 3. Reschedule API (no window.prompt!) updates & clears schedule cleanly
    let new_time = Utc::now() + chrono::Duration::hours(5);
    manager
        .reschedule_download(&sched_job.id, Some(new_time))
        .expect("reschedule to new time");
    let reloaded = db.get_job(&sched_job.id).unwrap().unwrap();
    assert_eq!(reloaded.state, JobState::Scheduled);

    manager
        .reschedule_download(&sched_job.id, None)
        .expect("clear schedule -> queued");
    let cleared = db.get_job(&sched_job.id).unwrap().unwrap();
    assert_ne!(cleared.state, JobState::Scheduled);

    // 4. Legacy `create_download_to_destination` stays 100% compatible
    let legacy_job = manager
        .create_download_to_destination(
            &file_url,
            Some(dl_dir.to_str().unwrap()),
            Priority::Normal,
            None,
            None,
            None,
        )
        .await
        .expect("legacy direct creation remains functional");
    assert_eq!(legacy_job.filename, "ubuntu-24.04.iso");
    assert_eq!(db.list_jobs().unwrap().len(), 3);

    server.abort();
}
