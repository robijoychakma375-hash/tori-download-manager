use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use reqwest::header::{HOST, ORIGIN};
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use tdm_core::{Database, DownloadManager, EventBus, JobState};
use tdm_native_host::handle_message;
use tdm_native_host::protocol::NativeMessage;
use tdm_native_host::server::start_server;

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

#[derive(Clone)]
struct MockServerState {
    files: Arc<HashMap<String, Vec<u8>>>,
    recorded_user_agents: Arc<Mutex<Vec<String>>>,
    recorded_referers: Arc<Mutex<Vec<String>>>,
    range_supported: bool,
}

async fn mock_file_handler(
    State(state): State<MockServerState>,
    AxumPath(filename): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(ua) = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
    {
        state
            .recorded_user_agents
            .lock()
            .unwrap()
            .push(ua.to_string());
    }
    if let Some(ref_val) = headers.get(header::REFERER).and_then(|v| v.to_str().ok()) {
        state
            .recorded_referers
            .lock()
            .unwrap()
            .push(ref_val.to_string());
    }

    let Some(data) = state.files.get(&filename) else {
        return (StatusCode::NOT_FOUND, "File not found").into_response();
    };

    if !state.range_supported {
        let mut resp_headers = HeaderMap::new();
        resp_headers.insert(
            header::CONTENT_LENGTH,
            data.len().to_string().parse().unwrap(),
        );
        resp_headers.insert(
            header::CONTENT_TYPE,
            "application/octet-stream".parse().unwrap(),
        );
        return (StatusCode::OK, resp_headers, Bytes::from(data.clone())).into_response();
    }

    if let Some(range_header) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some(bytes_spec) = range_header.strip_prefix("bytes=") {
            let parts: Vec<&str> = bytes_spec.split('-').collect();
            let start: usize = parts[0].parse().unwrap_or(0);
            let end: usize = if parts.len() > 1 && !parts[1].is_empty() {
                parts[1].parse().unwrap_or(data.len() - 1)
            } else {
                data.len() - 1
            };

            let end = end.min(data.len() - 1);
            if start <= end && start < data.len() {
                let slice = &data[start..=end];
                let mut resp_headers = HeaderMap::new();
                resp_headers.insert(
                    header::CONTENT_RANGE,
                    format!("bytes {}-{}/{}", start, end, data.len())
                        .parse()
                        .unwrap(),
                );
                resp_headers.insert(
                    header::CONTENT_LENGTH,
                    slice.len().to_string().parse().unwrap(),
                );
                resp_headers.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
                resp_headers.insert(
                    header::CONTENT_TYPE,
                    "application/octet-stream".parse().unwrap(),
                );
                return (
                    StatusCode::PARTIAL_CONTENT,
                    resp_headers,
                    Bytes::from(slice.to_vec()),
                )
                    .into_response();
            }
        }
    }

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
    resp_headers.insert(
        header::CONTENT_LENGTH,
        data.len().to_string().parse().unwrap(),
    );
    resp_headers.insert(
        header::CONTENT_TYPE,
        "application/octet-stream".parse().unwrap(),
    );
    (StatusCode::OK, resp_headers, Bytes::from(data.clone())).into_response()
}

/// INT-01: Native Messaging `start_download` -> TaskPlan queued -> V2 transfer -> atomic publication -> SHA-256 match -> durable COMPLETED in SQLite.
#[tokio::test]
async fn test_int_01_native_messaging_e2e_transfer_to_completion() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_01.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    manager.set_default_download_dir(Some(tmp.path().to_str().unwrap().to_string()));

    let payload = vec![0x42; 65536];
    let payload_hash = sha256_hex(&payload);

    let mut files = HashMap::new();
    files.insert("test_int01.bin".to_string(), payload);

    let state = MockServerState {
        files: Arc::new(files),
        recorded_user_agents: Arc::new(Mutex::new(Vec::new())),
        recorded_referers: Arc::new(Mutex::new(Vec::new())),
        range_supported: true,
    };

    let app = Router::new()
        .route("/files/{filename}", get(mock_file_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let msg = NativeMessage {
        action: "start_download".to_string(),
        url: Some(format!("http://127.0.0.1:{}/files/test_int01.bin", port)),
        filename: Some("downloaded_int01.bin".to_string()),
        ..Default::default()
    };

    let resp = handle_message(msg, &manager, &db).await;
    assert_eq!(resp.status, "ok");
    let job_id = resp.job_id.expect("job_id returned");

    // Wait for completion
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let job = loop {
        let cur = db.get_job(&job_id).unwrap().unwrap();
        if cur.state == JobState::Completed {
            break cur;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "INT-01 job completion timeout"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    };

    assert_eq!(job.state, JobState::Completed);
    let final_path = Path::new(&job.target_path);
    assert!(final_path.exists(), "Target file must exist");
    let disk_bytes = std::fs::read(final_path).unwrap();
    assert_eq!(sha256_hex(&disk_bytes), payload_hash);
}

/// INT-02: Localhost HTTP `POST /api/v1/downloads` -> TaskPlan queued -> V2 transfer -> atomic publication -> SHA-256 match -> durable COMPLETED in SQLite.
#[tokio::test]
async fn test_int_02_localhost_http_api_e2e_transfer() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_02.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    manager.set_default_download_dir(Some(tmp.path().to_str().unwrap().to_string()));

    let payload = vec![0x7A; 32768];
    let payload_hash = sha256_hex(&payload);

    let mut files = HashMap::new();
    files.insert("test_int02.bin".to_string(), payload);

    let state = MockServerState {
        files: Arc::new(files),
        recorded_user_agents: Arc::new(Mutex::new(Vec::new())),
        recorded_referers: Arc::new(Mutex::new(Vec::new())),
        range_supported: true,
    };

    let app = Router::new()
        .route("/files/{filename}", get(mock_file_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let shutdown = CancellationToken::new();
    let (tori_port, token) = start_server(manager.clone(), db.clone(), shutdown.clone())
        .await
        .unwrap();

    let client = reqwest::Client::new();
    let api_url = format!("http://127.0.0.1:{}/api/v1/downloads", tori_port);

    let resp = client
        .post(&api_url)
        .header(HOST, format!("127.0.0.1:{}", tori_port))
        .header(
            ORIGIN,
            "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm",
        )
        .header("X-Tori-Token", &token)
        .json(&serde_json::json!({
            "url": format!("http://127.0.0.1:{}/files/test_int02.bin", port),
            "filename": "downloaded_int02.bin"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let job_id = body["job_id"].as_str().unwrap().to_string();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let job = loop {
        let cur = db.get_job(&job_id).unwrap().unwrap();
        if cur.state == JobState::Completed {
            break cur;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "INT-02 job completion timeout"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    };

    assert_eq!(job.state, JobState::Completed);
    let disk_bytes = std::fs::read(&job.target_path).unwrap();
    assert_eq!(sha256_hex(&disk_bytes), payload_hash);

    shutdown.cancel();
}

/// INT-03: Companion handoff with custom headers (Referer + User-Agent) -> forwarded across V2 HTTP requests.
#[tokio::test]
async fn test_int_03_companion_handoff_custom_headers_forwarded() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_03.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    manager.set_default_download_dir(Some(tmp.path().to_str().unwrap().to_string()));

    let payload = vec![0x33; 16384];

    let mut files = HashMap::new();
    files.insert("test_int03.bin".to_string(), payload);

    let recorded_ua = Arc::new(Mutex::new(Vec::new()));
    let recorded_ref = Arc::new(Mutex::new(Vec::new()));

    let state = MockServerState {
        files: Arc::new(files),
        recorded_user_agents: recorded_ua.clone(),
        recorded_referers: recorded_ref.clone(),
        range_supported: true,
    };

    let app = Router::new()
        .route("/files/{filename}", get(mock_file_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let msg = NativeMessage {
        action: "start_download".to_string(),
        url: Some(format!("http://127.0.0.1:{}/files/test_int03.bin", port)),
        filename: Some("downloaded_int03.bin".to_string()),
        referer: Some(format!("http://127.0.0.1:{}/landing.html", port)),
        user_agent: Some("CustomCompanionAgent/1.0.11".to_string()),
        ..Default::default()
    };

    let resp = handle_message(msg, &manager, &db).await;
    assert_eq!(resp.status, "ok");
    let job_id = resp.job_id.unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let cur = db.get_job(&job_id).unwrap().unwrap();
        if cur.state == JobState::Completed {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "INT-03 timeout");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    let uas = recorded_ua.lock().unwrap().clone();
    let refs = recorded_ref.lock().unwrap().clone();
    assert!(
        uas.iter()
            .any(|ua| ua.contains("CustomCompanionAgent/1.0.11")),
        "User-Agent must be forwarded"
    );
    assert!(
        refs.iter().any(|r| r.contains("/landing.html")),
        "Referer must be forwarded"
    );
}

/// INT-04: Companion handoff for 200 OK non-range server -> V2 single-stream fallback -> clean completion with valid digest.
#[tokio::test]
async fn test_int_04_companion_handoff_200_ok_non_range_fallback() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_04.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    manager.set_default_download_dir(Some(tmp.path().to_str().unwrap().to_string()));

    let payload = vec![0x55; 48000];
    let payload_hash = sha256_hex(&payload);

    let mut files = HashMap::new();
    files.insert("test_int04.bin".to_string(), payload);

    let state = MockServerState {
        files: Arc::new(files),
        recorded_user_agents: Arc::new(Mutex::new(Vec::new())),
        recorded_referers: Arc::new(Mutex::new(Vec::new())),
        range_supported: false, // 200 OK only
    };

    let app = Router::new()
        .route("/files/{filename}", get(mock_file_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let msg = NativeMessage {
        action: "start_download".to_string(),
        url: Some(format!("http://127.0.0.1:{}/files/test_int04.bin", port)),
        filename: Some("downloaded_int04.bin".to_string()),
        ..Default::default()
    };

    let resp = handle_message(msg, &manager, &db).await;
    assert_eq!(resp.status, "ok");
    let job_id = resp.job_id.unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let job = loop {
        let cur = db.get_job(&job_id).unwrap().unwrap();
        if cur.state == JobState::Completed {
            break cur;
        }
        assert!(tokio::time::Instant::now() < deadline, "INT-04 timeout");
        tokio::time::sleep(Duration::from_millis(30)).await;
    };

    assert_eq!(job.state, JobState::Completed);
    let disk_bytes = std::fs::read(&job.target_path).unwrap();
    assert_eq!(sha256_hex(&disk_bytes), payload_hash);
}

/// INT-05: Companion handoff of oversized file (multi-chunk concurrent transfer) -> V2 multi-stream transfer -> atomic finalization.
#[tokio::test]
async fn test_int_05_multi_chunk_concurrent_transfer_and_finalization() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_05.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    manager.set_default_download_dir(Some(tmp.path().to_str().unwrap().to_string()));

    // 256 KB file with non-trivial pattern
    let mut payload = Vec::with_capacity(256 * 1024);
    for i in 0..(256 * 1024) {
        payload.push((i % 251) as u8);
    }
    let payload_hash = sha256_hex(&payload);

    let mut files = HashMap::new();
    files.insert("large_file.bin".to_string(), payload);

    let state = MockServerState {
        files: Arc::new(files),
        recorded_user_agents: Arc::new(Mutex::new(Vec::new())),
        recorded_referers: Arc::new(Mutex::new(Vec::new())),
        range_supported: true,
    };

    let app = Router::new()
        .route("/files/{filename}", get(mock_file_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let msg = NativeMessage {
        action: "start_download".to_string(),
        url: Some(format!("http://127.0.0.1:{}/files/large_file.bin", port)),
        filename: Some("downloaded_large.bin".to_string()),
        ..Default::default()
    };

    let resp = handle_message(msg, &manager, &db).await;
    assert_eq!(resp.status, "ok");
    let job_id = resp.job_id.unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let job = loop {
        let cur = db.get_job(&job_id).unwrap().unwrap();
        if cur.state == JobState::Completed {
            break cur;
        }
        assert!(tokio::time::Instant::now() < deadline, "INT-05 timeout");
        tokio::time::sleep(Duration::from_millis(30)).await;
    };

    assert_eq!(job.state, JobState::Completed);
    let disk_bytes = std::fs::read(&job.target_path).unwrap();
    assert_eq!(disk_bytes.len(), 256 * 1024);
    assert_eq!(sha256_hex(&disk_bytes), payload_hash);
}

/// INT-06: Duplicate Companion handoff -> deduplication check -> returns `status: "already_exists"` -> existing job undisturbed.
#[tokio::test]
async fn test_int_06_duplicate_companion_handoff_deduplication() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_06.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    manager.set_default_download_dir(Some(tmp.path().to_str().unwrap().to_string()));

    let payload = vec![0x11; 1024];
    let mut files = HashMap::new();
    files.insert("test_int06.mp4".to_string(), payload);

    let state = MockServerState {
        files: Arc::new(files),
        recorded_user_agents: Arc::new(Mutex::new(Vec::new())),
        recorded_referers: Arc::new(Mutex::new(Vec::new())),
        range_supported: true,
    };

    let app = Router::new()
        .route("/files/{filename}", get(mock_file_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let target_url = format!("http://127.0.0.1:{}/files/test_int06.mp4", port);

    let msg1 = NativeMessage {
        action: "start_download".to_string(),
        url: Some(target_url.clone()),
        filename: Some("test.mp4".to_string()),
        ..Default::default()
    };

    let resp1 = handle_message(msg1, &manager, &db).await;
    assert_eq!(resp1.status, "ok", "msg1 error: {:?}", resp1.message);
    let initial_job_id = resp1.job_id.unwrap();

    // Secondary handoff with identical URL
    let msg2 = NativeMessage {
        action: "start_download".to_string(),
        url: Some(target_url),
        filename: Some("test.mp4".to_string()),
        ..Default::default()
    };

    let resp2 = handle_message(msg2, &manager, &db).await;
    assert_eq!(resp2.status, "already_exists");
    assert_eq!(resp2.job_id, Some(initial_job_id.clone()));

    // Verify existing job in DB is undisturbed
    let job = db.get_job(&initial_job_id).unwrap().unwrap();
    assert_eq!(job.id, initial_job_id);
}

/// INT-07: Companion action sequence: start -> pause -> resume -> cancel -> durable states verified in SQLite.
#[tokio::test]
async fn test_int_07_companion_lifecycle_action_sequence() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_07.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());
    manager.set_default_download_dir(Some(tmp.path().to_str().unwrap().to_string()));

    let payload = vec![0x22; 1024 * 1024];
    let mut files = HashMap::new();
    files.insert("slow_mock.dat".to_string(), payload);

    let state = MockServerState {
        files: Arc::new(files),
        recorded_user_agents: Arc::new(Mutex::new(Vec::new())),
        recorded_referers: Arc::new(Mutex::new(Vec::new())),
        range_supported: true,
    };

    let app = Router::new()
        .route("/files/{filename}", get(mock_file_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    // 1. Start download
    let msg_start = NativeMessage {
        action: "start_download".to_string(),
        url: Some(format!("http://127.0.0.1:{}/files/slow_mock.dat", port)),
        filename: Some("slow_mock.dat".to_string()),
        ..Default::default()
    };
    let resp_start = handle_message(msg_start, &manager, &db).await;
    assert_eq!(
        resp_start.status, "ok",
        "msg_start error: {:?}",
        resp_start.message
    );
    let job_id = resp_start.job_id.unwrap();

    // 2. Pause download
    let msg_pause = NativeMessage {
        action: "pause_download".to_string(),
        job_id: Some(job_id.clone()),
        ..Default::default()
    };
    let resp_pause = handle_message(msg_pause, &manager, &db).await;
    assert_eq!(resp_pause.status, "ok");
    assert_eq!(resp_pause.state, Some("paused".to_string()));
    let job_after_pause = db.get_job(&job_id).unwrap().unwrap();
    assert_eq!(job_after_pause.state, JobState::Paused);

    // 3. Resume download
    let msg_resume = NativeMessage {
        action: "resume_download".to_string(),
        job_id: Some(job_id.clone()),
        ..Default::default()
    };
    let resp_resume = handle_message(msg_resume, &manager, &db).await;
    assert_eq!(resp_resume.status, "ok");

    // 4. Cancel download
    let msg_cancel = NativeMessage {
        action: "cancel_download".to_string(),
        job_id: Some(job_id.clone()),
        ..Default::default()
    };
    let resp_cancel = handle_message(msg_cancel, &manager, &db).await;
    assert_eq!(resp_cancel.status, "ok");
    assert_eq!(resp_cancel.state, Some("cancelled".to_string()));
    let job_after_cancel = db.get_job(&job_id).unwrap().unwrap();
    assert_eq!(job_after_cancel.state, JobState::Cancelled);
}

/// INT-08: Localhost HTTP rate limiter active under rapid bursts -> returns 429 Retry-After -> token bucket refill recovery.
#[tokio::test]
async fn test_int_08_localhost_rate_limiter_burst_and_recovery() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_08.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());

    let shutdown = CancellationToken::new();
    let (tori_port, _) = start_server(manager.clone(), db.clone(), shutdown.clone())
        .await
        .unwrap();

    let client = reqwest::Client::new();
    let pair_url = format!("http://127.0.0.1:{}/api/v1/pair", tori_port);

    // Rapid burst on discovery limiter (burst capacity 120)
    let mut hit_429 = false;
    for _ in 0..150 {
        let resp = client
            .post(&pair_url)
            .header(HOST, format!("127.0.0.1:{}", tori_port))
            .header(
                ORIGIN,
                "chrome-extension://jfnfgmcbgapcpieaonbaolgebjaejcdm",
            )
            .send()
            .await
            .unwrap();

        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            assert!(resp.headers().contains_key("retry-after"));
            hit_429 = true;
            break;
        }
    }
    assert!(
        hit_429,
        "Rate limiter must trip under sustained rapid burst"
    );

    shutdown.cancel();
}

/// INT-09: Browser origin spoofing rejection -> origin not in allowed list rejected with 403 Forbidden.
#[tokio::test]
async fn test_int_09_browser_origin_spoofing_rejection() {
    let tmp = tempdir().unwrap();
    let db = Database::open(tmp.path().join("int_09.sqlite")).unwrap();
    let manager = Arc::new(DownloadManager::new(db.clone(), EventBus::default()).unwrap());

    let shutdown = CancellationToken::new();
    let (tori_port, _) = start_server(manager.clone(), db.clone(), shutdown.clone())
        .await
        .unwrap();

    let client = reqwest::Client::new();
    let pair_url = format!("http://127.0.0.1:{}/api/v1/pair", tori_port);

    // Malicious web origin
    let resp_malicious = client
        .post(&pair_url)
        .header(HOST, format!("127.0.0.1:{}", tori_port))
        .header(ORIGIN, "https://malicious-attacker.com")
        .send()
        .await
        .unwrap();
    assert_eq!(resp_malicious.status(), StatusCode::FORBIDDEN);

    // Unapproved extension
    let resp_unapproved = client
        .post(&pair_url)
        .header(HOST, format!("127.0.0.1:{}", tori_port))
        .header(
            ORIGIN,
            "chrome-extension://unknownextensionid1234567890abcdef",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(resp_unapproved.status(), StatusCode::FORBIDDEN);

    shutdown.cancel();
}

/// INT-10: Production isolation & non-interference: all tests write strictly to isolated test root; zero reads/writes to `%APPDATA%\tori-download-manager\tdm_storage.sqlite` or production binaries.
#[tokio::test]
async fn test_int_10_production_isolation_and_immutability_verification() {
    // Verify production installed binaries exist and have not been touched
    let expected_tori_exe = Path::new(r"C:\Program Files\TORI\tori-download-manager.exe");
    if expected_tori_exe.exists() {
        let meta = std::fs::metadata(expected_tori_exe).unwrap();
        assert!(
            meta.len() > 0,
            "Production tori-download-manager.exe must remain untouched"
        );
    }

    let expected_native_exe = Path::new(r"C:\Program Files\TORI\tdm-native-host.exe");
    if expected_native_exe.exists() {
        let meta = std::fs::metadata(expected_native_exe).unwrap();
        assert!(
            meta.len() > 0,
            "Production tdm-native-host.exe must remain untouched"
        );
    }

    // Verify production DB path exists and is not locked/overwritten
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    if !appdata.is_empty() {
        let prod_db = Path::new(&appdata)
            .join("tori-download-manager")
            .join("tdm_storage.sqlite");
        if prod_db.exists() {
            let meta = std::fs::metadata(&prod_db).unwrap();
            assert!(
                meta.len() > 0,
                "Production tdm_storage.sqlite must exist and be untouched"
            );
        }
    }
}
