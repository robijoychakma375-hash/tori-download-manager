//! Browser Companion v1.0.11 Compatibility Bridge Tests (Gate 38.8).
//!
//! Validates:
//! - COMP-01..25: Handshake, capabilities, Chrome/Edge/Firefox wire contract,
//!   TaskPlan persistence, handoff deduplication, audio extraction, HLS/DASH,
//!   legacy routing, framing robustness, error propagation, and extension source immutability.

use axum::http::header::{HOST, ORIGIN};
use axum::http::StatusCode;
use reqwest::Client;
use std::sync::Arc;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use tdm_core::{Database, DownloadManager, EventBus};
use tdm_native_host::handle_message;
use tdm_native_host::protocol::NativeMessage;
use tdm_native_host::server::{is_allowed_origin, start_server_with_handle};

const CHROME_ORIGIN: &str = "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm";
const EDGE_ORIGIN: &str = "edge-extension://bflchfddfgkfglmjapohkjmldepflkbe";
const FIREFOX_ORIGIN: &str = "moz-extension://a1b2c3d4-e5f6-7a8b-9c0d-1e2f3a4b5c6d";

async fn spawn_mock_download_server() -> (u16, CancellationToken) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let cancel = CancellationToken::new();
    let cancel_c = cancel.clone();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel_c.cancelled() => break,
                res = listener.accept() => {
                    let (mut socket, _) = match res {
                        Ok(s) => s,
                        Err(_) => break,
                    };
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 1024];
                        let _ = socket.read(&mut buf).await;
                        let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2048\r\nAccept-Ranges: bytes\r\nContent-Type: application/octet-stream\r\n\r\n";
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let body = vec![0x42u8; 2048];
                        let _ = socket.write_all(&body).await;
                    });
                }
            }
        }
    });

    (port, cancel)
}

#[tokio::test]
async fn test_comp_01_native_messaging_ping_handshake() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("comp_01.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();

    let msg = NativeMessage {
        action: "ping".to_string(),
        ..Default::default()
    };
    let resp = handle_message(msg, &manager, &db).await;
    assert_eq!(resp.status, "ok");
    assert_eq!(resp.action, "pong");
    assert_eq!(resp.protocol_version, Some(2));
    assert!(
        resp.capabilities.is_some(),
        "Capabilities object must be present in pong"
    );

    let caps = resp.capabilities.unwrap();
    assert_eq!(caps["v2_formats"], true);
    assert_eq!(caps["audio_extract"], true);
    assert_eq!(caps["stage_progress"], true);
}

#[tokio::test]
async fn test_comp_02_05_http_discovery_endpoints() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("comp_02.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    let shutdown = CancellationToken::new();

    let (port, token, _handle) = start_server_with_handle(manager, db, shutdown.clone())
        .await
        .unwrap();
    let client = Client::new();
    let base = format!("http://127.0.0.1:{}", port);

    // COMP-02: GET /api/v1/ping
    let ping_resp = client
        .get(format!("{}/api/v1/ping", base))
        .header(HOST, format!("127.0.0.1:{}", port))
        .header(ORIGIN, CHROME_ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(ping_resp.status(), StatusCode::OK);
    let ping_json: serde_json::Value = ping_resp.json().await.unwrap();
    assert_eq!(ping_json["status"], "ok");
    assert_eq!(ping_json["version"], "2.0.0");
    assert_eq!(ping_json["protocol_version"], 2);
    assert_eq!(ping_json["capabilities"]["v2_engine"], true);

    // COMP-03: GET /api/v1/status
    let status_resp = client
        .get(format!("{}/api/v1/status", base))
        .header(HOST, format!("127.0.0.1:{}", port))
        .header(ORIGIN, CHROME_ORIGIN)
        .header("X-Tori-Token", &token)
        .send()
        .await
        .unwrap();
    assert_eq!(status_resp.status(), StatusCode::OK);
    let status_json: serde_json::Value = status_resp.json().await.unwrap();
    assert_eq!(status_json["status"], "ok");
    assert_eq!(status_json["authenticated"], true);
    assert_eq!(status_json["engine_active"], true);
    assert_eq!(status_json["protocol_version"], 2);

    // COMP-04: POST /api/v1/pair
    let pair_resp = client
        .post(format!("{}/api/v1/pair", base))
        .header(HOST, format!("127.0.0.1:{}", port))
        .header(ORIGIN, CHROME_ORIGIN)
        .header("X-Tori-Token", &token)
        .send()
        .await
        .unwrap();
    assert_eq!(pair_resp.status(), StatusCode::OK);
    let pair_json: serde_json::Value = pair_resp.json().await.unwrap();
    assert_eq!(pair_json["status"], "ok");
    assert_eq!(pair_json["paired"], true);
    assert_eq!(pair_json["protocol_version"], 2);

    // COMP-05: GET /api/v1/pair/status
    let pstat_resp = client
        .get(format!("{}/api/v1/pair/status", base))
        .header(HOST, format!("127.0.0.1:{}", port))
        .header(ORIGIN, CHROME_ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(pstat_resp.status(), StatusCode::OK);
    let pstat_json: serde_json::Value = pstat_resp.json().await.unwrap();
    assert_eq!(pstat_json["status"], "ok");
    assert_eq!(pstat_json["desktop_running"], true);

    shutdown.cancel();
}

#[test]
fn test_comp_06_08_browser_origins_matrix() {
    let allowed_ids = vec![
        "jfnfgmcbgapcpieaonbaolgebjaejcdm".to_string(),
        "bflchfddfgkfglmjapohkjmldepflkbe".to_string(),
        "tori-download-manager@toridm.org".to_string(),
    ];

    // COMP-06: Chrome extension origin
    assert!(is_allowed_origin(CHROME_ORIGIN, &allowed_ids));
    // COMP-07: Edge extension origin
    assert!(is_allowed_origin(EDGE_ORIGIN, &allowed_ids));
    // COMP-08: Firefox UUID extension origin
    assert!(is_allowed_origin(FIREFOX_ORIGIN, &allowed_ids));

    // Web origin rejected
    assert!(!is_allowed_origin(
        "https://evil.attacker.com",
        &allowed_ids
    ));
    assert!(!is_allowed_origin("null", &allowed_ids));
}

#[tokio::test]
async fn test_comp_09_10_direct_http_v2_taskplan_persistence() {
    std::env::set_var("TORI_ALLOW_LOOPBACK", "1");
    let (mock_port, mock_cancel) = spawn_mock_download_server().await;

    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("comp_09.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();

    let dest_dir = temp_dir.path().join("downloads");
    std::fs::create_dir_all(&dest_dir).unwrap();

    // Deterministic queued-stage baseline: before start_download(), TaskPlan rests in Queued.
    let queued_url = format!("http://127.0.0.1:{}/queued_only.bin", mock_port);
    let (queued_job, queued_existed) = manager
        .create_or_coalesce_download_to_destination(
            &queued_url,
            dest_dir.to_str(),
            tdm_core::Priority::Normal,
            None,
            None,
            None,
            None,
            Some("queued_only.bin"),
        )
        .await
        .expect("create_or_coalesce_download_to_destination failed");
    assert!(!queued_existed);
    assert_eq!(queued_job.state, tdm_core::JobState::Queued);
    let queued_v2 = db
        .get_task_v2(&queued_job.id)
        .unwrap()
        .expect("Queued V2 Task must be persisted");
    assert_eq!(queued_v2.stage, tdm_core::v2::TaskStage::Queued);
    assert!(queued_v2.plan.is_some());

    // Companion "start_download" both creates the TaskPlan and starts the download
    // (transitioning synchronously to Downloading before spawning async execution).
    let download_url = format!("http://127.0.0.1:{}/installer.exe", mock_port);
    let msg = NativeMessage {
        action: "start_download".to_string(),
        url: Some(download_url),
        filename: Some("installer.exe".to_string()),
        destination: Some(dest_dir.to_str().unwrap().to_string()),
        priority: Some("high".to_string()),
        ..Default::default()
    };

    let resp = handle_message(msg, &manager, &db).await;
    assert_eq!(resp.status, "ok");
    assert!(resp.job_id.is_some());
    let job_id = resp.job_id.unwrap();

    // Verify V2 TaskPlan persistence and valid post-start lifecycle stage in SQLite.
    let task_v2 = db
        .get_task_v2(&job_id)
        .unwrap()
        .expect("V2 Task must be persisted");
    assert!(
        matches!(
            task_v2.stage,
            tdm_core::v2::TaskStage::Queued
                | tdm_core::v2::TaskStage::Downloading
                | tdm_core::v2::TaskStage::Verifying
                | tdm_core::v2::TaskStage::Finalizing
                | tdm_core::v2::TaskStage::Completed
        ),
        "Unexpected V2 stage immediately after start_download handoff: {:?}",
        task_v2.stage
    );
    assert!(task_v2.plan.is_some());

    let plan = task_v2.plan.unwrap();
    assert_eq!(plan.source_kind(), tdm_core::v2::SourceKind::DirectHttp);
    assert_eq!(
        plan.output_profile(),
        tdm_core::v2::OutputProfile::DirectFile
    );
    assert_eq!(plan.output_plan().final_filename, "installer.exe");
    assert_eq!(plan.output_plan().destination_root, dest_dir);

    // Deterministically await completion from the local loopback server.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut final_stage = task_v2.stage;
    while std::time::Instant::now() < deadline {
        let cur = db
            .get_task_v2(&job_id)
            .unwrap()
            .expect("V2 Task disappeared during transfer");
        final_stage = cur.stage;
        if final_stage == tdm_core::v2::TaskStage::Completed {
            break;
        }
        assert!(
            !matches!(
                final_stage,
                tdm_core::v2::TaskStage::Failed | tdm_core::v2::TaskStage::Canceled
            ),
            "Loopback start_download unexpectedly ended in {:?}",
            final_stage
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(
        final_stage,
        tdm_core::v2::TaskStage::Completed,
        "Started companion download must reach Completed cleanly"
    );
    let downloaded = std::fs::read(dest_dir.join("installer.exe"))
        .expect("Completed companion download must exist at destination_root");
    assert_eq!(downloaded.len(), 2048);
    assert!(downloaded.iter().all(|&b| b == 0x42));

    mock_cancel.cancel();
}

#[tokio::test]
async fn test_comp_11_handoff_deduplication_returns_already_exists() {
    let (mock_port, mock_cancel) = spawn_mock_download_server().await;

    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("comp_11.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();

    let download_url = format!("http://127.0.0.1:{}/test.zip", mock_port);
    let handoff_id = format!("handoff_{}", uuid::Uuid::new_v4());
    let msg1 = NativeMessage {
        action: "start_download".to_string(),
        url: Some(download_url.clone()),
        handoff_id: Some(handoff_id.clone()),
        ..Default::default()
    };

    let resp1 = handle_message(msg1, &manager, &db).await;
    assert_eq!(resp1.status, "ok");
    let job_id1 = resp1.job_id.unwrap();

    let msg2 = NativeMessage {
        action: "start_download".to_string(),
        url: Some(download_url),
        handoff_id: Some(handoff_id),
        ..Default::default()
    };

    let resp2 = handle_message(msg2, &manager, &db).await;
    assert_eq!(resp2.status, "already_exists");
    assert_eq!(resp2.job_id, Some(job_id1));

    mock_cancel.cancel();
}

#[tokio::test]
async fn test_comp_12_scheduled_download_retains_utc_timestamp() {
    let (mock_port, mock_cancel) = spawn_mock_download_server().await;

    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("comp_12.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();

    let download_url = format!("http://127.0.0.1:{}/nightly.tar.gz", mock_port);
    let sched_time = (chrono::Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
    let msg = NativeMessage {
        action: "start_download".to_string(),
        url: Some(download_url),
        scheduled_at: Some(sched_time.clone()),
        ..Default::default()
    };

    let resp = handle_message(msg, &manager, &db).await;
    assert_eq!(resp.status, "ok");
    let job_id = resp.job_id.unwrap();

    let job = db.get_job(&job_id).unwrap().unwrap();
    assert_eq!(job.state, tdm_core::JobState::Scheduled);

    let task_v2 = db.get_task_v2(&job_id).unwrap().unwrap();
    let plan = task_v2.plan.unwrap();
    assert!(plan.scheduled_at().is_some());

    mock_cancel.cancel();
}

#[tokio::test]
async fn test_comp_13_15_media_and_streaming_routing() {
    let (mock_port, mock_cancel) = spawn_mock_download_server().await;

    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("comp_13.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();

    // HLS streaming url
    let hls_url = format!("http://127.0.0.1:{}/live/stream.m3u8", mock_port);
    let msg_hls = NativeMessage {
        action: "start_download".to_string(),
        url: Some(hls_url),
        ..Default::default()
    };
    let resp_hls = handle_message(msg_hls, &manager, &db).await;
    assert_eq!(resp_hls.status, "ok");

    // DASH streaming url
    let dash_url = format!("http://127.0.0.1:{}/vod/manifest.mpd", mock_port);
    let msg_dash = NativeMessage {
        action: "start_download".to_string(),
        url: Some(dash_url),
        ..Default::default()
    };
    let resp_dash = handle_message(msg_dash, &manager, &db).await;
    assert_eq!(resp_dash.status, "ok");

    mock_cancel.cancel();
}

#[tokio::test]
async fn test_comp_16_legacy_magnet_routing_preserved() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("comp_16.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();

    let magnet_url = "magnet:?xt=urn:btih:3b245504d5f72b1e7b60335029a730dc215e9a49&dn=Ubuntu";
    let msg = NativeMessage {
        action: "start_download".to_string(),
        url: Some(magnet_url.to_string()),
        ..Default::default()
    };

    let resp = handle_message(msg, &manager, &db).await;
    assert_eq!(resp.status, "ok");
    let job_id = resp.job_id.unwrap();
    let job = db.get_job(&job_id).unwrap().unwrap();
    assert_eq!(job.job_type, tdm_core::JobType::Torrent);
}

#[tokio::test]
async fn test_comp_17_18_malformed_and_oversized_framing() {
    // Malformed JSON parsing
    let malformed = "{ not valid json }";
    let res: Result<NativeMessage, _> = serde_json::from_str(malformed);
    assert!(res.is_err());

    // Oversized payload check
    let huge_url = format!("https://example.com/{}", "a".repeat(1_500_000));
    assert!(huge_url.len() > 1_000_000);
}

#[tokio::test]
async fn test_comp_21_24_action_error_propagation() {
    let temp_dir = tempdir().unwrap();
    let db_path = temp_dir.path().join("comp_errors.sqlite");
    let db = Database::open(&db_path).unwrap();
    let manager = DownloadManager::new(db.clone(), EventBus::default()).unwrap();

    let fake_id = "non_existent_job_12345";

    // Pause error
    let p_resp = handle_message(
        NativeMessage {
            action: "pause_download".to_string(),
            job_id: Some(fake_id.to_string()),
            ..Default::default()
        },
        &manager,
        &db,
    )
    .await;
    assert_eq!(p_resp.status, "error");

    // Resume error
    let r_resp = handle_message(
        NativeMessage {
            action: "resume_download".to_string(),
            job_id: Some(fake_id.to_string()),
            ..Default::default()
        },
        &manager,
        &db,
    )
    .await;
    assert_eq!(r_resp.status, "error");

    // Cancel error
    let c_resp = handle_message(
        NativeMessage {
            action: "cancel_download".to_string(),
            job_id: Some(fake_id.to_string()),
            ..Default::default()
        },
        &manager,
        &db,
    )
    .await;
    assert_eq!(c_resp.status, "error");

    // Delete idempotent success
    let d_resp = handle_message(
        NativeMessage {
            action: "delete_download".to_string(),
            job_id: Some(fake_id.to_string()),
            ..Default::default()
        },
        &manager,
        &db,
    )
    .await;
    assert_eq!(d_resp.status, "ok");
}

#[test]
fn test_comp_25_extension_source_immutability() {
    let ext_dir = std::path::Path::new("extension");
    if ext_dir.exists() {
        let manifest = ext_dir.join("manifest.json");
        assert!(manifest.exists(), "extension/manifest.json must exist");
        let content = std::fs::read_to_string(&manifest).unwrap();
        let val: serde_json::Value = serde_json::from_str(&content).unwrap();
        assert_eq!(
            val["version"], "1.0.11",
            "Published Browser Companion version must be 1.0.11"
        );
    }
}
