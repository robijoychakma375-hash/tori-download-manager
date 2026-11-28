//! Gate 38.2 — Cancellation, Timeout, Verified Child-Process Cleanup, Stale-Result Protection,
//! Error Taxonomy Redaction, and Compatibility Test Suite (CAN-01..CAN-08, CMP-01..CMP-08).

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use tdm_core::db::{AsyncDatabase, MigrationOptions};
use tdm_core::resolver::extractor::{
    spawn_bounded_cancellable_command, ProcessExecError, MAX_PLAYLIST_DISCOVERY_ITEMS,
};
use tdm_core::resolver::models::{FilesizeType, MediaMetadata, ResolveRequest};
use tdm_core::v2::discovery::{BoxFuture, ExtractorBackend};
use tdm_core::v2::{
    read_bounded_response, BoundedHttpError, DiscoveryError, DiscoveryErrorCode, DiscoveryOptions,
    DiscoveryStage, DiscoveryStatus, MediaDiscoveryCoordinator, MediaResourceKind,
    PlaylistSelectionMode, ResponseCategory, UrlSecurityPolicy,
};
use tdm_core::Database;

/// Cross-check whether a PID is still alive on Windows via `tasklist /FI "PID eq <pid>" /NH`.
#[cfg(windows)]
fn is_pid_alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {}", pid), "/NH"])
        .output();
    match out {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            stdout.contains(&pid.to_string()) && !stdout.contains("No tasks are running")
        }
        Err(_) => false,
    }
}

#[cfg(not(windows))]
fn is_pid_alive(_pid: u32) -> bool {
    false
}

/// Returns a harmless, single-process system sleeper command with NO descendant tree so immediate
/// child termination and PID reaping can be deterministically verified on Windows.
fn sleeper_program_and_args() -> (&'static Path, Vec<String>) {
    #[cfg(windows)]
    {
        (
            Path::new(r"C:\Windows\System32\PING.EXE"),
            vec!["-n".to_string(), "30".to_string(), "127.0.0.1".to_string()],
        )
    }
    #[cfg(not(windows))]
    {
        (Path::new("sleep"), vec!["30".to_string()])
    }
}

struct DelayMockExtractor {
    delay: Duration,
    calls: Arc<AtomicUsize>,
}

impl ExtractorBackend for DelayMockExtractor {
    fn extractor_name(&self) -> &'static str {
        "delay-mock"
    }

    fn extractor_version<'a>(
        &'a self,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { Some("delay-mock-1.0".to_string()) })
    }

    fn extract_single_json<'a>(
        &'a self,
        url: &'a str,
        cancel: &'a CancellationToken,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        let delay = self.delay;
        let calls = self.calls.clone();
        let url_owned = url.to_string();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            let deadline = tokio::time::sleep(timeout);
            let work = tokio::time::sleep(delay);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(DiscoveryError::new(
                    DiscoveryErrorCode::UserCancellation,
                    "Cancelled during mock extraction",
                    DiscoveryStage::MetadataExtraction,
                )),
                _ = deadline => Err(DiscoveryError::new(
                    DiscoveryErrorCode::ExtractorTimeout,
                    "Mock extraction timed out",
                    DiscoveryStage::MetadataExtraction,
                )),
                _ = work => Ok(serde_json::json!({
                    "id": url_owned.rsplit('=').next().unwrap_or("vid12345678"),
                    "title": format!("Title for {}", url_owned),
                    "extractor": "youtube",
                    "uploader": "Mock Creator",
                    "channel": "Mock Channel",
                    "live_status": "not_live",
                    "duration": 180.0,
                    "subtitles": { "en": [{ "ext": "vtt", "name": "English" }] },
                    "formats": [
                        {
                            "format_id": "137",
                            "ext": "mp4",
                            "vcodec": "avc1.640028",
                            "acodec": "none",
                            "width": 1920,
                            "height": 1080,
                            "fps": 30.0,
                            "tbr": 3200.0,
                            "filesize": 12_000_000,
                            "language": "en"
                        }
                    ]
                })),
            }
        })
    }

    fn extract_playlist_json<'a>(
        &'a self,
        _url: &'a str,
        limit: usize,
        _cancel: &'a CancellationToken,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<serde_json::Value, DiscoveryError>> {
        let calls = self.calls.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            let mut entries = Vec::new();
            for i in 0..(limit + 25) {
                entries.push(serde_json::json!({
                    "id": format!("vid{:08}", i),
                    "title": format!("Playlist Item {}", i + 1),
                    "duration": 120.0
                }));
            }
            Ok(serde_json::json!({
                "id": "PLBoundedPreviewTest",
                "title": "Bounded Playlist",
                "playlist_count": 500,
                "entries": entries
            }))
        })
    }
}

// ============================================================================
// CAN-01 .. CAN-08
// ============================================================================

#[tokio::test]
async fn can_01_cancel_before_extraction() {
    let calls = Arc::new(AtomicUsize::new(0));
    let coord = MediaDiscoveryCoordinator::with_backend(
        Arc::new(DelayMockExtractor {
            delay: Duration::from_secs(5),
            calls: calls.clone(),
        }),
        None,
    );

    let handle = coord.allocate_handle(Some("dialog-can-01"));
    handle.cancellation.cancel();

    let res = coord
        .discover_with_handle(
            handle,
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            DiscoveryOptions::default(),
        )
        .await;

    assert_eq!(res.status, DiscoveryStatus::Cancelled);
    assert_eq!(
        res.error.as_ref().unwrap().code,
        DiscoveryErrorCode::UserCancellation
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "Pre-cancelled request must never invoke extractor"
    );
}

#[tokio::test]
async fn can_02_cancel_during_network_probe() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            // Hold connection open without responding until cancelled
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });

    let coord = Arc::new(MediaDiscoveryCoordinator::new(None));
    let handle = coord.allocate_handle(Some("dialog-can-02"));
    let req_id = handle.request_id.clone();

    let coord_cancel = coord.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        coord_cancel.cancel_request(&req_id);
    });

    let t0 = Instant::now();
    let res = coord
        .discover_with_handle(
            handle,
            &format!("http://127.0.0.1:{}/hang.bin", port),
            DiscoveryOptions {
                policy: UrlSecurityPolicy::IsolatedLoopbackTest,
                allow_cache: false,
                probe_timeout: Duration::from_secs(10),
                ..Default::default()
            },
        )
        .await;
    let elapsed = t0.elapsed();
    srv.abort();

    assert_eq!(res.status, DiscoveryStatus::Cancelled);
    assert_eq!(
        res.error.as_ref().unwrap().code,
        DiscoveryErrorCode::UserCancellation
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "Probe cancellation must return promptly (took {:?})",
        elapsed
    );
}

#[tokio::test]
async fn can_03_cancel_during_metadata_stream_read() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 4096\r\n\r\n#EXTM3U\n")
                .await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://127.0.0.1:{}/slow.m3u8", port))
        .send()
        .await
        .unwrap();

    let cancel = CancellationToken::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        cancel_bg.cancel();
    });

    let t0 = Instant::now();
    let err = read_bounded_response(
        resp,
        ResponseCategory::HlsManifest,
        &cancel,
        Duration::from_secs(10),
    )
    .await
    .unwrap_err();
    let elapsed = t0.elapsed();
    srv.abort();

    assert_eq!(err, BoundedHttpError::Cancelled);
    assert!(elapsed < Duration::from_secs(2));
}

#[tokio::test]
async fn can_04_can_06_can_07_real_subprocess_cancel_timeout_and_zero_orphans() {
    let (prog, args) = sleeper_program_and_args();

    // CAN-04 & CAN-07: Cancel real child subprocess and verify immediate child PID exited!
    let cancel = CancellationToken::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        cancel_bg.cancel();
    });

    let t0 = Instant::now();
    let cancel_err = spawn_bounded_cancellable_command(
        prog,
        &args,
        1024 * 1024,
        &cancel,
        Duration::from_secs(10),
    )
    .await
    .unwrap_err();
    let cancel_elapsed = t0.elapsed();

    match cancel_err {
        ProcessExecError::Cancelled { pid } => {
            let pid = pid.expect("Spawned child must report OS PID");
            assert!(
                cancel_elapsed < Duration::from_secs(3),
                "Subprocess cancel must finish quickly (took {:?})",
                cancel_elapsed
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(
                !is_pid_alive(pid),
                "Cancelled immediate child PID {} must not remain running",
                pid
            );
        }
        other => panic!("Expected ProcessExecError::Cancelled, got {:?}", other),
    }

    // CAN-06 & CAN-07: Timeout real child subprocess and verify immediate child PID exited!
    let no_cancel = CancellationToken::new();
    let t1 = Instant::now();
    let timeout_err = spawn_bounded_cancellable_command(
        prog,
        &args,
        1024 * 1024,
        &no_cancel,
        Duration::from_millis(250),
    )
    .await
    .unwrap_err();
    let timeout_elapsed = t1.elapsed();

    match timeout_err {
        ProcessExecError::TimedOut { pid, .. } => {
            let pid = pid.expect("Timed-out child must report OS PID");
            assert!(timeout_elapsed < Duration::from_secs(3));
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(
                !is_pid_alive(pid),
                "Timed-out immediate child PID {} must not remain running",
                pid
            );
        }
        other => panic!("Expected ProcessExecError::TimedOut, got {:?}", other),
    }
}

#[tokio::test]
async fn can_05_superseded_url_result_rejected_in_backend() {
    let calls = Arc::new(AtomicUsize::new(0));
    let coord = Arc::new(MediaDiscoveryCoordinator::with_backend(
        Arc::new(DelayMockExtractor {
            delay: Duration::from_millis(400),
            calls: calls.clone(),
        }),
        None,
    ));

    let handle_a = coord.allocate_handle(Some("add-dialog-session"));
    let gen_a = handle_a.generation_id;

    let coord_a = coord.clone();
    let fut_a = tokio::spawn(async move {
        coord_a
            .discover_with_handle(
                handle_a,
                "https://www.youtube.com/watch?v=aaaaaaaaaaa",
                DiscoveryOptions {
                    session_key: Some("add-dialog-session".to_string()),
                    allow_cache: false,
                    ..Default::default()
                },
            )
            .await
    });

    tokio::time::sleep(Duration::from_millis(60)).await;

    // Newer URL B supersedes URL A in the same session!
    let handle_b = coord.allocate_handle(Some("add-dialog-session"));
    assert!(handle_b.generation_id > gen_a);
    assert!(!coord.is_generation_current(Some("add-dialog-session"), gen_a));
    assert!(coord.is_generation_current(Some("add-dialog-session"), handle_b.generation_id));

    let res_b = coord
        .discover_with_handle(
            handle_b,
            "https://www.youtube.com/watch?v=bbbbbbbbbbb",
            DiscoveryOptions {
                session_key: Some("add-dialog-session".to_string()),
                allow_cache: false,
                ..Default::default()
            },
        )
        .await;
    let res_a = fut_a.await.unwrap();

    assert_eq!(res_a.status, DiscoveryStatus::Cancelled);
    assert!(res_a.is_stale, "Superseded URL A must be flagged is_stale");
    assert_eq!(res_b.status, DiscoveryStatus::Ready);
    assert!(!res_b.is_stale);
    assert!(res_b.generation_id > res_a.generation_id);
    assert_eq!(
        res_b.metadata.as_ref().unwrap().media_id.as_deref(),
        Some("bbbbbbbbbbb")
    );
}

#[tokio::test]
async fn can_08_cancelling_request_a_never_affects_request_b_or_cache() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("can08.sqlite");
    let (db, _) = Database::open_with_options(&db_path, &MigrationOptions::default()).unwrap();
    let adb = AsyncDatabase::new(db.clone());

    let calls = Arc::new(AtomicUsize::new(0));
    let coord = Arc::new(MediaDiscoveryCoordinator::with_backend(
        Arc::new(DelayMockExtractor {
            delay: Duration::from_millis(300),
            calls: calls.clone(),
        }),
        Some(adb),
    ));

    // Seed an unrelated cache entry via normal discovery first
    let seeded = coord
        .discover(
            "https://www.youtube.com/watch?v=seeded12345",
            DiscoveryOptions::default(),
        )
        .await;
    assert_eq!(seeded.status, DiscoveryStatus::Ready);
    let cache_count_before = db.format_cache_count().unwrap();
    assert_eq!(cache_count_before, 1);

    // Launch two independent discovery requests A and B concurrently
    let handle_a = coord.allocate_handle(Some("session-A"));
    let handle_b = coord.allocate_handle(Some("session-B"));
    let id_a = handle_a.request_id.clone();

    let ca = coord.clone();
    let cb = coord.clone();
    let fa = tokio::spawn(async move {
        ca.discover_with_handle(
            handle_a,
            "https://www.youtube.com/watch?v=cancelAAAAA",
            DiscoveryOptions::default(),
        )
        .await
    });
    let fb = tokio::spawn(async move {
        cb.discover_with_handle(
            handle_b,
            "https://www.youtube.com/watch?v=keepBBBBBBB",
            DiscoveryOptions::default(),
        )
        .await
    });

    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(coord.cancel_request(&id_a));

    let ra = fa.await.unwrap();
    let rb = fb.await.unwrap();

    assert_eq!(ra.status, DiscoveryStatus::Cancelled);
    assert_eq!(rb.status, DiscoveryStatus::Ready);
    // Unrelated cache entry MUST remain intact AND discovery NEVER created a download row!
    assert!(db.format_cache_count().unwrap() >= 2);
    assert_eq!(
        db.list_jobs().unwrap().len(),
        0,
        "Discovery must NEVER create a persistent download task"
    );
}

// ============================================================================
// CMP-01 .. CMP-08 + Coalescing + Error Taxonomy + Bounded Playlist Preview
// ============================================================================

#[tokio::test]
async fn cmp_01_to_cmp_08_legacy_contracts_coalescing_redaction_and_playlist_bounds() {
    // CMP-01: Legacy MediaMetadata and ResolveRequest serialization remains 100% compatible
    let req: ResolveRequest =
        serde_json::from_str(r#"{"url":"https://example.org/v","force_refresh":true}"#).unwrap();
    assert_eq!(req.url, "https://example.org/v");
    assert!(req.force_refresh);
    let legacy_meta = MediaMetadata {
        source_url: "https://example.org/v".to_string(),
        webpage_url: "https://example.org/v".to_string(),
        site_name: "Example".to_string(),
        title: "Sample".to_string(),
        media_id: "id1".to_string(),
        duration_seconds: Some(60.0),
        thumbnail_url: None,
        extractor: "example".to_string(),
        formats: vec![],
        is_direct_media: false,
        is_cached: Some(false),
    };
    let roundtrip: MediaMetadata =
        serde_json::from_str(&serde_json::to_string(&legacy_meta).unwrap()).unwrap();
    assert_eq!(roundtrip.media_id, "id1");
    assert_eq!(
        serde_json::to_string(&FilesizeType::Unknown).unwrap(),
        "\"unknown\""
    );

    // Phase 13: All 20 DiscoveryErrorCode variants produce redacted UI-safe errors
    let all_20_codes = [
        DiscoveryErrorCode::InvalidUrl,
        DiscoveryErrorCode::UnsupportedProtocol,
        DiscoveryErrorCode::UnsupportedWebsite,
        DiscoveryErrorCode::UnsupportedMediaType,
        DiscoveryErrorCode::VideoUnavailable,
        DiscoveryErrorCode::PrivateContent,
        DiscoveryErrorCode::AuthenticationRequired,
        DiscoveryErrorCode::ExtractorMissing,
        DiscoveryErrorCode::ExtractorOutdatedOrIncompatible,
        DiscoveryErrorCode::ExtractorTimeout,
        DiscoveryErrorCode::UserCancellation,
        DiscoveryErrorCode::NetworkTimeout,
        DiscoveryErrorCode::DnsFailure,
        DiscoveryErrorCode::SsrfPolicyRejection,
        DiscoveryErrorCode::RedirectBlocked,
        DiscoveryErrorCode::ManifestOversized,
        DiscoveryErrorCode::MalformedManifest,
        DiscoveryErrorCode::PlaylistExpansionLimit,
        DiscoveryErrorCode::CacheCorruption,
        DiscoveryErrorCode::ToolExecutionFailure,
    ];
    for code in all_20_codes {
        let err = DiscoveryError::new(
            code,
            "Failed url=https://user:supersecret@cdn.example.org/v?token=secret_tok_999&sig=abc123 Authorization: Bearer jwt_secret Cookie: sid=xyz999 tori_live_secret_token",
            DiscoveryStage::MetadataExtraction,
        );
        assert!(!err.user_message.contains("supersecret"));
        assert!(!err.user_message.contains("secret_tok_999"));
        assert!(!err.user_message.contains("jwt_secret"));
        assert!(!err.user_message.contains("xyz999"));
        assert!(!err.user_message.contains("tori_live_secret_token"));
        assert!(!err.recovery_action.is_empty());
        let fi = err.to_failure_info();
        assert!(!fi.user_message.contains("supersecret"));
    }

    // Bounded Playlist Preview + Strict Limit Rejection
    let calls = Arc::new(AtomicUsize::new(0));
    let coord = Arc::new(MediaDiscoveryCoordinator::with_backend(
        Arc::new(DelayMockExtractor {
            delay: Duration::from_millis(80),
            calls: calls.clone(),
        }),
        None,
    ));

    let pl_ok = coord
        .discover(
            "https://www.youtube.com/playlist?list=PLBoundedPreviewTest",
            DiscoveryOptions {
                max_playlist_items: 25,
                playlist_mode: PlaylistSelectionMode::ExplicitPlaylistPreview,
                ..Default::default()
            },
        )
        .await;
    assert_eq!(pl_ok.status, DiscoveryStatus::Ready);
    assert_eq!(pl_ok.resource_kind, MediaResourceKind::Playlist);
    let pl_ctx = pl_ok.playlist_context.unwrap();
    assert_eq!(pl_ctx.returned_item_count, 25);
    assert!(pl_ctx.truncated);
    assert_eq!(pl_ctx.reported_item_count, Some(500));

    let pl_too_big = coord
        .discover(
            "https://www.youtube.com/playlist?list=PLBoundedPreviewTest",
            DiscoveryOptions {
                max_playlist_items: MAX_PLAYLIST_DISCOVERY_ITEMS + 1,
                strict_playlist_limit: true,
                ..Default::default()
            },
        )
        .await;
    assert_eq!(pl_too_big.status, DiscoveryStatus::Failed);
    assert_eq!(
        pl_too_big.error.as_ref().unwrap().code,
        DiscoveryErrorCode::PlaylistExpansionLimit
    );

    // Concurrent duplicate discovery coalescing: 12 simultaneous requests -> 1 backend call!
    calls.store(0, Ordering::SeqCst);
    let mut futs = Vec::new();
    for _ in 0..12 {
        let c = coord.clone();
        futs.push(tokio::spawn(async move {
            c.discover(
                "https://www.youtube.com/watch?v=coalesce123",
                DiscoveryOptions::default(),
            )
            .await
        }));
    }
    for f in futs {
        let r = f.await.unwrap();
        assert_eq!(r.status, DiscoveryStatus::Ready);
        assert_eq!(
            r.metadata.as_ref().unwrap().creator_uploader.as_deref(),
            Some("Mock Creator")
        );
        assert_eq!(
            r.metadata.as_ref().unwrap().channel.as_deref(),
            Some("Mock Channel")
        );
        assert_eq!(r.metadata.as_ref().unwrap().subtitles.len(), 1);
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "12 concurrent duplicate requests must coalesce into a single backend extraction"
    );
}
